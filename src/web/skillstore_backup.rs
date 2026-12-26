use super::{App, Manager, VaultSession, node_error, storage_error};
use crate::{
    journal::{BackupAttemptResult, BackupClaim, BackupReceipt, BackupSnapshot},
    node::valid,
    skillstore_backup::{
        Call, Candidate, Failure, MAX_SELECTION, PreviewItem, Profile, Response, Revision, Target,
        framed_hash,
    },
    transport::{BackupNotDispatched, BackupRoute, Machine, valid_revision},
    vault::SshRefusal,
};
use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, Path, State, rejection::JsonRejection},
    http::StatusCode as Code,
    response::{IntoResponse, Response as HttpResponse},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use uuid::Uuid;

const BACKUP_DISPOSITION: &str = "x-manager-backup-disposition";

fn disposition(code: Code, value: &'static str) -> HttpResponse {
    (code, [(BACKUP_DISPOSITION, value)]).into_response()
}

enum SubmitError {
    Uncertain(Code),
    BeforeAdmission(Code),
}

impl From<Code> for SubmitError {
    fn from(code: Code) -> Self {
        Self::Uncertain(code)
    }
}

impl IntoResponse for SubmitError {
    fn into_response(self) -> HttpResponse {
        match self {
            Self::Uncertain(code) => code.into_response(),
            Self::BeforeAdmission(code) => disposition(code, "not-admitted"),
        }
    }
}

const REVIEW_TTL: Duration = Duration::from_secs(300);
const MAX_REVIEWS: usize = 32;

pub(super) struct BackupState {
    reviews: Mutex<HashMap<Uuid, Review>>,
    submissions: Mutex<HashSet<Uuid>>,
    permits: Arc<Semaphore>,
}

impl BackupState {
    pub(super) fn new() -> Self {
        Self {
            reviews: Mutex::new(HashMap::new()),
            submissions: Mutex::new(HashSet::new()),
            permits: Arc::new(Semaphore::new(6)),
        }
    }

    fn permit(&self) -> Result<OwnedSemaphorePermit, Code> {
        self.permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| Code::TOO_MANY_REQUESTS)
    }

    fn claim_ticket(&self, ticket: Uuid) -> Result<ClaimedTicket<'_>, Code> {
        let mut submissions = self.submissions.lock().map_err(storage_error)?;
        if !submissions.insert(ticket) {
            return Err(Code::CONFLICT);
        }
        Ok(ClaimedTicket {
            submissions: &self.submissions,
            ticket,
        })
    }

    fn insert(&self, review: Review) -> Result<Uuid, Code> {
        let mut reviews = self.reviews.lock().map_err(storage_error)?;
        reviews.retain(|_, existing| existing.valid());
        if reviews.len() >= MAX_REVIEWS {
            return Err(Code::TOO_MANY_REQUESTS);
        }
        let id = Uuid::new_v4();
        reviews.insert(id, review);
        Ok(id)
    }
}

struct ClaimedTicket<'a> {
    submissions: &'a Mutex<HashSet<Uuid>>,
    ticket: Uuid,
}

impl Drop for ClaimedTicket<'_> {
    fn drop(&mut self) {
        if let Ok(mut submissions) = self.submissions.lock() {
            submissions.remove(&self.ticket);
        }
    }
}

#[derive(Clone)]
struct Review {
    node: String,
    target: Target,
    transport: String,
    revision: Revision,
    auth: Option<String>,
    deadline: Instant,
    eligible: Vec<Candidate>,
    retry: Option<(Uuid, i64)>,
}

impl Review {
    fn valid(&self) -> bool {
        Instant::now() < self.deadline
    }
}

#[derive(Serialize)]
struct Preview {
    review: Uuid,
    items: Vec<PreviewItem>,
}

#[derive(Serialize)]
struct Destinations {
    destinations: Vec<Destination>,
}

#[derive(Serialize)]
struct Destination {
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Initial {
    review: Uuid,
    ticket: Uuid,
    selected: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reapprove {
    review: Uuid,
    attempt: Uuid,
    selected: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}

type ProfilePath = (String, String, String);
type DestinationPath = (String, String, String, String);
type TicketPath = (String, String, String, String, Uuid);

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/api/skillstore-backup/{node}/{root}/{profile}", get(destinations))
        .route("/api/skillstore-backup/{node}/{root}/{profile}/{destination}/preview", get(preview))
        .route("/api/skillstore-backup/{node}/{root}/{profile}/{destination}", post(confirm))
        .route("/api/skillstore-backup/{node}/{root}/{profile}/{destination}/receipts/{ticket}", get(receipt))
        .route("/api/skillstore-backup/{node}/{root}/{profile}/{destination}/receipts/{ticket}/check", post(check))
        .route("/api/skillstore-backup/{node}/{root}/{profile}/{destination}/receipts/{ticket}/review", post(review_again))
        .route("/api/skillstore-backup/{node}/{root}/{profile}/{destination}/receipts/{ticket}/reapprove", post(reapprove))
        .layer(DefaultBodyLimit::max(8 * 1024))
}

fn target(root: String, profile: String, destination: String) -> Result<Target, Code> {
    let target = Target {
        profile: Profile { root, profile },
        destination,
    };
    if !target.valid() {
        return Err(Code::BAD_REQUEST);
    }
    Ok(target)
}

fn machine(app: &Manager, node: &str) -> Result<usize, Code> {
    if !valid(node) {
        return Err(Code::BAD_REQUEST);
    }
    app.fleet
        .machine
        .iter()
        .position(|m| m.id == node)
        .ok_or(Code::NOT_FOUND)
}

fn authorization(machine: &Machine, session: VaultSession) -> Option<String> {
    machine.vault_ssh.as_ref()?;
    session
        .0
        .map(|lease| framed_hash("manager-skillstore-backup-tab-v1", &[&lease.to_string()]))
}

fn failure_status(failure: Failure) -> Code {
    match failure {
        Failure::NoEnrollment => Code::NOT_FOUND,
        Failure::BindingChanged | Failure::Rejected => Code::CONFLICT,
        Failure::Denied => Code::FORBIDDEN,
        Failure::Unavailable | Failure::Unknown => Code::SERVICE_UNAVAILABLE,
    }
}

fn route(app: &Manager, index: usize, session: VaultSession) -> Result<BackupRoute, Code> {
    app.fleet.machine[index]
        .backup_route(&app.paths, app.access(session))
        .map_err(node_error)
}

async fn destinations(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    Path((node, root, profile)): Path<ProfilePath>,
) -> Result<Json<Destinations>, Code> {
    let profile = Profile { root, profile };
    if !profile.valid() {
        return Err(Code::BAD_REQUEST);
    }
    let index = machine(&app, &node)?;
    let _permit = app.backup.permit()?;
    let route = route(&app, index, session)?;
    match app.fleet.machine[index]
        .backup_call(
            &app.paths,
            app.access(session),
            &route,
            Call::Destinations { profile },
        )
        .await
        .map_err(node_error)?
    {
        Response::Destinations { destinations, .. } => Ok(Json(Destinations {
            destinations: destinations
                .into_iter()
                .map(|id| Destination { id })
                .collect(),
        })),
        Response::Failure { failure } => Err(failure_status(failure)),
        _ => Err(Code::SERVICE_UNAVAILABLE),
    }
}

async fn preview(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    Path((node, root, profile, destination)): Path<DestinationPath>,
) -> Result<Json<Preview>, Code> {
    let target = target(root, profile, destination)?;
    let index = machine(&app, &node)?;
    let _permit = app.backup.permit()?;
    let route = route(&app, index, session)?;
    let (revision, items) = previews(&app, index, session, &route, target.clone()).await?;
    let review = app.backup.insert(Review {
        node,
        target,
        transport: route.revision,
        revision,
        auth: authorization(&app.fleet.machine[index], session),
        deadline: Instant::now() + REVIEW_TTL,
        eligible: items.iter().filter_map(PreviewItem::eligible).collect(),
        retry: None,
    })?;
    Ok(Json(Preview { review, items }))
}

async fn previews(
    app: &Manager,
    index: usize,
    session: VaultSession,
    route: &BackupRoute,
    target: Target,
) -> Result<(Revision, Vec<PreviewItem>), Code> {
    match app.fleet.machine[index]
        .backup_call(
            &app.paths,
            app.access(session),
            route,
            Call::Preview { target },
        )
        .await
        .map_err(node_error)?
    {
        Response::Preview {
            revision, items, ..
        } => Ok((revision, items)),
        Response::Failure { failure } => Err(failure_status(failure)),
        _ => Err(Code::SERVICE_UNAVAILABLE),
    }
}

fn read_claim(
    app: &Manager,
    node: &str,
    target: &Target,
    ticket: Uuid,
) -> Result<BackupSnapshot, Code> {
    if !valid(node) || ticket.is_nil() {
        return Err(Code::BAD_REQUEST);
    }
    let receipt = app
        .journal
        .lock()
        .map_err(storage_error)?
        .backup_snapshot(ticket)
        .map_err(storage_error)?
        .ok_or(Code::NOT_FOUND)?;
    if receipt.claim.node != node || receipt.claim.target != *target {
        return Err(Code::NOT_FOUND);
    }
    Ok(receipt)
}

async fn receipt(
    State(app): State<App>,
    Path((node, root, profile, destination, ticket)): Path<TicketPath>,
) -> Result<Json<BackupReceipt>, HttpResponse> {
    let target = target(root, profile, destination).map_err(IntoResponse::into_response)?;
    let snapshot = read_claim(&app, &node, &target, ticket).map_err(|code| {
        if code == Code::NOT_FOUND {
            disposition(code, "receipt-absent")
        } else {
            code.into_response()
        }
    })?;
    Ok(Json(snapshot.receipt()))
}

async fn check(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    Path((node, root, profile, destination, ticket)): Path<TicketPath>,
    body: Result<Json<Empty>, JsonRejection>,
) -> Result<Json<BackupReceipt>, Code> {
    let Json(Empty {}) = body.map_err(|_| Code::BAD_REQUEST)?;
    let target = target(root, profile, destination)?;
    let before = read_claim(&app, &node, &target, ticket)?;
    let selection: Vec<_> = before.unresolved().map(|item| item.candidate()).collect();
    if before.pending() || selection.is_empty() {
        return Ok(Json(before.receipt()));
    }
    let _permit = app.backup.permit()?;
    let result = check_claim(&app, session, &before, selection).await;
    let journal = app.journal.lock().map_err(storage_error)?;
    match result {
        Ok((revision, items)) => journal
            .check_backup(&before, &revision, &items)
            .map_err(storage_error)?,
        Err(code) => {
            journal
                .invalidate_backup_check(&before)
                .map_err(storage_error)?;
            return Err(code);
        }
    }
    Ok(Json(
        journal
            .backup_snapshot(ticket)
            .map_err(storage_error)?
            .ok_or(Code::NOT_FOUND)?
            .receipt(),
    ))
}

async fn check_claim(
    app: &Manager,
    session: VaultSession,
    before: &BackupSnapshot,
    selection: Vec<Candidate>,
) -> Result<(Revision, Vec<crate::skillstore_backup::ItemResult>), Code> {
    let claim = &before.claim;
    let index = machine(app, &claim.node)?;
    let route = route(app, index, session)?;
    if route.revision != claim.transport {
        return Err(Code::CONFLICT);
    }
    let operation = Call::Readback {
        target: claim.target.clone(),
        revision: claim.revision.clone(),
        selection,
    };
    match app.fleet.machine[index]
        .backup_call(&app.paths, app.access(session), &route, operation)
        .await
        .map_err(node_error)?
    {
        Response::Results {
            revision, items, ..
        } => Ok((revision, items)),
        Response::Failure { failure } => Err(failure_status(failure)),
        _ => Err(Code::SERVICE_UNAVAILABLE),
    }
}

async fn review_again(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    Path((node, root, profile, destination, ticket)): Path<TicketPath>,
    body: Result<Json<Empty>, JsonRejection>,
) -> Result<Json<Preview>, Code> {
    let Json(Empty {}) = body.map_err(|_| Code::BAD_REQUEST)?;
    let target = target(root, profile, destination)?;
    let before = read_claim(&app, &node, &target, ticket)?;
    if !before.can_review_again() {
        return Err(Code::CONFLICT);
    }
    let _permit = app.backup.permit()?;
    let index = machine(&app, &node)?;
    let route = route(&app, index, session)?;
    if route.revision != before.claim.transport {
        return Err(Code::CONFLICT);
    }
    let (revision, items) = previews(&app, index, session, &route, target.clone()).await?;
    if !before.claim.revision.matches_verified(&revision) {
        return Err(Code::CONFLICT);
    }
    let mut exact = Vec::new();
    let mut eligible = Vec::new();
    for item in before.verified_absent() {
        let candidate = item.candidate();
        let expected = items
            .iter()
            .find(|row| row.eligible().as_ref() == Some(&candidate))
            .ok_or(Code::CONFLICT)?;
        exact.push(expected.clone());
        eligible.push(candidate);
    }
    let review = app.backup.insert(Review {
        node,
        target,
        transport: route.revision,
        revision,
        auth: authorization(&app.fleet.machine[index], session),
        deadline: Instant::now() + REVIEW_TTL,
        eligible,
        retry: Some((ticket, before.readback_generation)),
    })?;
    Ok(Json(Preview {
        review,
        items: exact,
    }))
}

async fn confirm(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    Path((node, root, profile, destination)): Path<DestinationPath>,
    body: Result<Json<Initial>, JsonRejection>,
) -> Result<Json<BackupReceipt>, SubmitError> {
    let Json(body) = body.map_err(|_| Code::BAD_REQUEST)?;
    let submission = Submission {
        node,
        target: target(root, profile, destination)?,
        review: body.review,
        selected: body.selected,
        ticket: body.ticket,
        attempt: body.ticket,
        retry: false,
    };
    submit(app, session, submission).await.map(Json)
}

async fn reapprove(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    Path((node, root, profile, destination, ticket)): Path<TicketPath>,
    body: Result<Json<Reapprove>, JsonRejection>,
) -> Result<Json<BackupReceipt>, SubmitError> {
    let Json(body) = body.map_err(|_| Code::BAD_REQUEST)?;
    if ticket == body.attempt {
        return Err(Code::BAD_REQUEST.into());
    }
    let submission = Submission {
        node,
        target: target(root, profile, destination)?,
        review: body.review,
        selected: body.selected,
        ticket,
        attempt: body.attempt,
        retry: true,
    };
    submit(app, session, submission).await.map(Json)
}

struct Submission {
    node: String,
    target: Target,
    review: Uuid,
    selected: Vec<String>,
    ticket: Uuid,
    attempt: Uuid,
    retry: bool,
}

async fn submit(
    app: App,
    session: VaultSession,
    submission: Submission,
) -> Result<BackupReceipt, SubmitError> {
    use SubmitError::BeforeAdmission;

    let ids: HashSet<_> = submission.selected.iter().map(String::as_str).collect();
    if !(1..=MAX_SELECTION).contains(&ids.len())
        || ids.len() != submission.selected.len()
        || !ids.iter().all(|id| valid_revision(id))
        || submission.ticket.is_nil()
        || submission.attempt.is_nil()
        || submission.review.is_nil()
    {
        return Err(Code::BAD_REQUEST.into());
    }
    let index = machine(&app, &submission.node)?;
    let (ticket_guard, review, selected) = {
        let mut reviews = app.backup.reviews.lock().map_err(storage_error)?;
        let review = reviews.get(&submission.review).ok_or(Code::CONFLICT)?;
        if review.node != submission.node
            || review.target != submission.target
            || review.auth != authorization(&app.fleet.machine[index], session)
            || review.retry.map(|(ticket, _)| ticket)
                != submission.retry.then_some(submission.ticket)
        {
            return Err(Code::CONFLICT.into());
        }
        let selected: Vec<_> = review
            .eligible
            .iter()
            .filter(|item| ids.contains(item.candidate_id.as_str()))
            .cloned()
            .collect();
        if selected.len() != ids.len()
            || (submission.retry && selected.len() != review.eligible.len())
        {
            return Err(Code::BAD_REQUEST.into());
        }
        // Only the request that owns this review may report definitive refusal.
        // An overlapping duplicate can't dismiss a ticket whose owner is about to admit it.
        let ticket = app.backup.claim_ticket(submission.ticket)?;
        let review = reviews.remove(&submission.review).expect("verified review");
        (ticket, review, selected)
    };
    if !review.valid() {
        return Err(BeforeAdmission(Code::CONFLICT));
    }
    let permit = app.backup.permit().map_err(BeforeAdmission)?;
    let current = route(&app, index, session).map_err(BeforeAdmission)?;
    if current.revision != review.transport {
        return Err(BeforeAdmission(Code::CONFLICT));
    }
    let authorize = Call::Authorize {
        target: review.target.clone(),
        revision: review.revision.clone(),
    };
    match app.fleet.machine[index]
        .backup_call(&app.paths, app.access(session), &current, authorize)
        .await
        .map_err(|error| BeforeAdmission(node_error(error)))?
    {
        Response::Authorized { .. } => {}
        Response::Failure { failure } => return Err(BeforeAdmission(failure_status(failure))),
        _ => return Err(BeforeAdmission(Code::SERVICE_UNAVAILABLE)),
    }
    let current = route(&app, index, session).map_err(BeforeAdmission)?;
    if current.revision != review.transport || !review.valid() {
        return Err(BeforeAdmission(Code::CONFLICT));
    }
    let claim = BackupClaim {
        ticket: submission.ticket,
        node: submission.node,
        target: review.target,
        transport: review.transport,
        transport_kind: if app.fleet.machine[index].ssh.is_some() {
            "ssh"
        } else {
            "local"
        }
        .into(),
        revision: review.revision,
    };
    {
        let journal = app.journal.lock().map_err(storage_error)?;
        let admitted = if let Some((ticket, generation)) = review.retry {
            let previous = journal
                .backup_snapshot(ticket)
                .map_err(storage_error)?
                .ok_or(BeforeAdmission(Code::NOT_FOUND))?;
            if previous.readback_generation != generation {
                return Err(BeforeAdmission(Code::CONFLICT));
            }
            journal.reapprove_backup(
                &previous,
                &claim.revision,
                submission.review,
                submission.attempt,
                &selected,
            )
        } else {
            journal.begin_backup(&claim, submission.review, &selected)
        }
        .map_err(storage_error)?;
        if !admitted {
            return Err(BeforeAdmission(Code::CONFLICT));
        }
    }
    // A concurrent request now sees the durable receipt, even if this socket goes away.
    drop(ticket_guard);
    // After admission the job belongs to the exact operation ticket, independent of this connection.
    tokio::spawn(async move {
        let _permit = permit;
        let operation = Call::Confirm {
            target: claim.target,
            revision: claim.revision,
            selection: selected,
        };
        let result = app.fleet.machine[index]
            .backup_call(&app.paths, app.access(session), &current, operation)
            .await;
        let outcome = match result {
            Ok(Response::Results { items, .. }) => BackupAttemptResult::Known(items),
            Ok(Response::Failure { failure }) if failure != Failure::Unknown => {
                BackupAttemptResult::Refused
            }
            Err(error)
                if error.is::<BackupNotDispatched>()
                    || error
                        .downcast_ref::<SshRefusal>()
                        .is_some_and(SshRefusal::before_dispatch) =>
            {
                BackupAttemptResult::Refused
            }
            _ => BackupAttemptResult::Unknown,
        };
        let journal = app.journal.lock().map_err(storage_error)?;
        journal
            .finish_backup(claim.ticket, submission.attempt, outcome)
            .map_err(storage_error)?;
        Ok::<_, Code>(
            journal
                .backup_snapshot(claim.ticket)
                .map_err(storage_error)?
                .ok_or(Code::NOT_FOUND)?
                .receipt(),
        )
    })
    .await
    .map_err(storage_error)?
    .map_err(SubmitError::from)
}
