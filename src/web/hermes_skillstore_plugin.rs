use super::{App, VaultSession, node_error};
use crate::{
    hermes::Review,
    hermes_skillstore_plugin::{Operation, Reply},
    node::valid,
    transport::valid_revision,
};
use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    http::StatusCode as Code,
    routing::get,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

type Scope = (String, String, String);

#[derive(Default)]
pub(super) struct Reviews(Mutex<HashMap<Uuid, ReviewTicket>>);

struct ReviewTicket {
    scope: Scope,
    revision: String,
    vault_session: Option<Uuid>,
    issued: Instant,
}

#[derive(Serialize)]
struct PreviewReply {
    #[serde(flatten)]
    reply: Reply,
    review: Option<Uuid>,
}

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route(
            "/api/hermes-skillstore-plugin/{node}/{root}/{profile}",
            get(preview).post(confirm),
        )
        .layer(DefaultBodyLimit::max(1024))
}

async fn preview(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    Path(scope): Path<Scope>,
) -> Result<Json<PreviewReply>, Code> {
    let binding = session.0.clone();
    let Json(mut reply) = run(app.clone(), session, scope.clone(), Operation::Preview {}).await?;
    let review = if let Some(revision) = reply.revision.take() {
        let mut entries = app
            .plugin_reviews
            .0
            .lock()
            .map_err(|_| Code::INTERNAL_SERVER_ERROR)?;
        entries.retain(|_, ticket| ticket.issued.elapsed() < Duration::from_secs(300));
        if entries.len() >= 32 {
            return Err(Code::TOO_MANY_REQUESTS);
        }
        let id = Uuid::new_v4();
        entries.insert(
            id,
            ReviewTicket {
                scope,
                revision,
                vault_session: binding,
                issued: Instant::now(),
            },
        );
        Some(id)
    } else {
        None
    };
    Ok(Json(PreviewReply { reply, review }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Confirmation {
    review: Uuid,
}

async fn confirm(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    Path(scope): Path<Scope>,
    Json(body): Json<Confirmation>,
) -> Result<Json<Reply>, Code> {
    let revision = {
        let mut entries = app
            .plugin_reviews
            .0
            .lock()
            .map_err(|_| Code::INTERNAL_SERVER_ERROR)?;
        let review = entries.get(&body.review).ok_or(Code::CONFLICT)?;
        if review.scope != scope
            || review.vault_session != session.0
            || review.issued.elapsed() >= Duration::from_secs(300)
            || !valid_revision(&review.revision)
        {
            return Err(Code::CONFLICT);
        }
        entries.remove(&body.review).ok_or(Code::CONFLICT)?.revision
    };
    run(app, session, scope, Operation::Confirm { revision }).await
}

async fn run(
    app: App,
    session: VaultSession,
    (node, root, profile): Scope,
    op: Operation,
) -> Result<Json<Reply>, Code> {
    let profile = Review { root, profile };
    if !valid(&node) || !profile.is_valid() {
        return Err(Code::BAD_REQUEST);
    }
    let machine = app
        .fleet
        .machine
        .iter()
        .find(|machine| machine.id == node)
        .ok_or(Code::NOT_FOUND)?;
    if matches!(op, Operation::Confirm { .. }) {
        machine
            .admit_effect(app.access(session))
            .map_err(|_| Code::FORBIDDEN)?;
    }
    let _permit = app
        .install_readers
        .try_acquire()
        .map_err(|_| Code::TOO_MANY_REQUESTS)?;
    machine
        .hermes_skillstore_plugin(&app.root, app.access(session), profile, op)
        .await
        .map(Json)
        .map_err(node_error)
}
