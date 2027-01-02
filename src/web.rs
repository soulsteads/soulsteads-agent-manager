mod app_login;
mod containers;
mod desktop;
mod docker_settings;
mod hermes_skillstore_plugin;
mod product_config;
mod product_storage;
mod skillstore_backup;
mod storage;
mod team;
mod widgets;
use crate::{
    disk::Store as StorageStore,
    identity::factors::{Engine, Manage, Verify},
    messaging_artifact::NativeProduct,
    node::{
        Request as NodeRequest,
        workboard_install::{Operation as WorkboardOperation, Outcome as WorkboardOutcome},
    },
    owner,
    paths::ManagerPaths,
    skillstore_install::{
        Operation as InstallOperation, Outcome as InstallOutcome, Reply as InstallReply,
    },
    transport::{Fleet, Machine, valid_revision},
    vault::{self, SshRefusal, Vault},
};
use anyhow::{Context, Result, ensure};
use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::StatusCode as Code,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use std::{fs, net::Ipv4Addr, os::unix::fs::MetadataExt, path::PathBuf, sync::Arc};
use subtle::ConstantTimeEq;
use tokio::{net::TcpListener, sync::Semaphore, task::JoinSet};
use url::{Position, Url};

// Each request keeps one fleet snapshot, even across awaits. Enrollment only
// appends machines, so existing indexes and per-machine limits stay stable.
struct Manager {
    fleet: Arc<Fleet>,
    shared: Arc<Shared>,
}

impl std::ops::Deref for Manager {
    type Target = Shared;

    fn deref(&self) -> &Shared {
        &self.shared
    }
}

#[derive(Clone)]
struct Server(Arc<Shared>);

impl axum::extract::FromRef<Server> for App {
    fn from_ref(server: &Server) -> Self {
        let shared = server.0.clone();
        let fleet = shared.fleet_snapshot();
        Arc::new(Manager { fleet, shared })
    }
}

impl Shared {
    fn fleet_snapshot(&self) -> Arc<Fleet> {
        self.current_fleet
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

struct Shared {
    tailnet: crate::tailnet::Listeners,
    factors: Engine,
    team: Option<crate::identity::Service>,
    paths: ManagerPaths,
    current_fleet: std::sync::Mutex<Arc<Fleet>>,
    host: String,
    origin: String,
    auth: String,
    csp: axum::http::HeaderValue,
    direct_console: bool,
    #[cfg(feature = "vault")]
    app_launches: Semaphore,
    local_registration: Option<crate::local_registration::Registration>,
    local_port: u16,
    owner_sessions: std::sync::Mutex<owner::Sessions>,
    owner_auth_pending: Arc<Semaphore>,
    owner_auth_last: std::sync::Mutex<Option<std::time::Instant>>,
    readers: Semaphore,
    container_readers: Semaphore,
    discovery_readers: Semaphore,
    install_readers: Arc<Semaphore>,
    native_reviews: std::sync::Mutex<std::collections::HashMap<uuid::Uuid, PendingNativeReview>>,
    activation_reviews:
        std::sync::Mutex<std::collections::HashMap<uuid::Uuid, PendingActivationReview>>,
    product_reviews:
        std::sync::Mutex<std::collections::HashMap<uuid::Uuid, product_config::Pending>>,
    storage_reviews: crate::config_reviews::Reviews<String, product_storage::Pending>,
    backup: skillstore_backup::BackupState,
    plugin_reviews: hermes_skillstore_plugin::Reviews,
    journal: std::sync::Mutex<crate::journal::Journal>,
    storage: std::sync::Mutex<StorageStore>,
    storage_checks: Semaphore,
    storage_nodes: Vec<Semaphore>,
    vault: Vault,
    #[cfg(feature = "vault")]
    vault_edits: Arc<Semaphore>,
}

#[derive(Clone, Copy)]
struct VaultSession(Option<uuid::Uuid>);

impl Manager {
    fn access(&self, session: VaultSession) -> vault::Access<'_> {
        vault::Access::new(&self.vault, session.0)
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct InstallConfirmation {
    revision: String,
    ticket: uuid::Uuid,
}

struct PendingNativeReview {
    owner_hash: String,
    node: String,
    expires: std::time::Instant,
    product: NativeProduct,
    review: NativeReview,
}

struct PendingActivationReview {
    owner_hash: String,
    node: String,
    current: crate::native_candidate::MessagingVersion,
    target: crate::native_candidate::MessagingVersion,
    unit: String,
    revision: String,
    vault_session: Option<uuid::Uuid>,
    expires: std::time::Instant,
}

enum NativeReview {
    Local(crate::node::NativeReview),
    Ssh {
        revision: String,
        vault_session: Option<uuid::Uuid>,
        install_directory: String,
    },
}

enum NativeTarget<'a> {
    Local(PathBuf),
    Ssh(&'a Machine),
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct NativePreview {}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct NativeConfirmation {
    ticket: uuid::Uuid,
    release: String,
}

fn native_owner(app: &App, headers: &axum::http::HeaderMap) -> Result<owner::Session, Code> {
    // The gate already checked the actual method and write Origin. Recheck
    // the same session before and after long-running product operations.
    let desktop = desktop::request(app, headers, "GET")?;
    let token = desktop::credential(headers, desktop.as_ref()).ok_or(Code::UNAUTHORIZED)?;
    let setup = owner::setup(app.paths.state()).map_err(storage_error)?;
    if !session_active(app, &token, setup) {
        return Err(Code::UNAUTHORIZED);
    }
    Ok(token)
}

#[cfg(feature = "vault")]
async fn while_host_setup_owner<T>(
    active: impl Fn() -> bool,
    work: impl std::future::Future<Output = T>,
) -> Result<T, Code> {
    if !active() {
        return Err(Code::UNAUTHORIZED);
    }
    let revoked = async {
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            if !active() {
                return;
            }
        }
    };
    tokio::select! {
        biased;
        () = revoked => Err(Code::UNAUTHORIZED),
        value = work => if active() { Ok(value) } else { Err(Code::UNAUTHORIZED) },
    }
}

#[cfg(all(test, feature = "vault"))]
#[tokio::test]
async fn host_setup_drops_pending_work_when_the_owner_signs_out() {
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };
    use std::time::Duration;

    struct DropWitness(Arc<AtomicBool>);
    impl Drop for DropWitness {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    let sessions = Mutex::new(owner::Sessions::default());
    let token = sessions
        .lock()
        .unwrap()
        .issue(owner::Setup::Account, owner::Transport::Browser);
    let active = || {
        sessions
            .lock()
            .unwrap()
            .active(&token, owner::Setup::Account)
    };
    assert_eq!(while_host_setup_owner(active, async { 7 }).await, Ok(7));
    let (started, wait) = tokio::sync::oneshot::channel();
    let dropped = Arc::new(AtomicBool::new(false));
    let work = while_host_setup_owner(active, async {
        let _witness = DropWitness(dropped.clone());
        started.send(()).unwrap();
        std::future::pending::<()>().await;
    });
    let logout = async {
        wait.await.unwrap();
        sessions.lock().unwrap().revoke(&token);
    };
    let (outcome, ()) =
        tokio::time::timeout(Duration::from_secs(2), async { tokio::join!(work, logout) })
            .await
            .unwrap();
    assert_eq!(outcome, Err(Code::UNAUTHORIZED));
    assert!(dropped.load(Ordering::SeqCst));
    assert_eq!(
        while_host_setup_owner(active, async {
            panic!("revoked work started");
        })
        .await,
        Err(Code::UNAUTHORIZED)
    );
}

fn native_owner_hash(token: &owner::Session) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(token.token.as_bytes()))
}

fn native_target<'a>(
    app: &'a App,
    node: &str,
    _product: NativeProduct,
) -> Result<NativeTarget<'a>, Code> {
    let machine = app
        .fleet
        .machine
        .iter()
        .find(|m| m.id == node)
        .ok_or(Code::NOT_FOUND)?;
    if machine.ssh.is_some() || machine.vault_ssh.is_some() {
        return Ok(NativeTarget::Ssh(machine));
    }
    machine
        .local
        .clone()
        .map(NativeTarget::Local)
        .ok_or(Code::FORBIDDEN)
}

async fn remote_native_operation(
    machine: &Machine,
    app: &App,
    session: VaultSession,
    product: NativeProduct,
    operation: WorkboardOperation,
) -> Result<WorkboardOutcome> {
    if product == NativeProduct::Workboard {
        machine
            .workboard_install(&app.paths, app.access(session), operation)
            .await
    } else {
        machine
            .remote_install(&app.paths, app.access(session), product, operation)
            .await
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ActivationPreview {
    target: crate::native_candidate::MessagingVersion,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ActivationConfirmation {
    ticket: uuid::Uuid,
    target: crate::native_candidate::MessagingVersion,
}

async fn messaging_activation_status(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(node): axum::extract::Path<String>,
) -> Result<Json<crate::node::messaging_activation::Outcome>, Code> {
    native_owner(&app, &headers)?;
    let NativeTarget::Ssh(machine) = native_target(&app, &node, NativeProduct::Messaging)? else {
        return Err(Code::FORBIDDEN);
    };
    let _permit = app
        .install_readers
        .clone()
        .try_acquire_owned()
        .map_err(|_| Code::TOO_MANY_REQUESTS)?;
    machine
        .messaging_activation(
            &app.paths,
            app.access(session),
            crate::node::messaging_activation::Operation::Status,
        )
        .await
        .map(Json)
        .map_err(node_error)
}

async fn messaging_activation_preview(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(node): axum::extract::Path<String>,
    Json(input): Json<ActivationPreview>,
) -> Result<Json<Value>, Code> {
    use crate::node::messaging_activation::{Operation, Outcome};
    let token = native_owner(&app, &headers)?;
    let NativeTarget::Ssh(machine) = native_target(&app, &node, NativeProduct::Messaging)? else {
        return Err(Code::FORBIDDEN);
    };
    let vault_session = machine.vault_ssh.as_ref().and(session.0);
    let _permit = app
        .install_readers
        .clone()
        .try_acquire_owned()
        .map_err(|_| Code::TOO_MANY_REQUESTS)?;
    let result = machine
        .messaging_activation(
            &app.paths,
            app.access(session),
            Operation::Preview {
                target: input.target,
            },
        )
        .await
        .map_err(node_error)?;
    let Outcome::Ready {
        current,
        target,
        unit,
        service_state,
        revision,
    } = result
    else {
        return Err(Code::BAD_GATEWAY);
    };
    native_owner(&app, &headers)?;
    let owner_hash = native_owner_hash(&token);
    let mut reviews = app.activation_reviews.lock().map_err(storage_error)?;
    let now = std::time::Instant::now();
    reviews.retain(|_, review| {
        review.expires > now && (review.owner_hash != owner_hash || review.node != node)
    });
    if reviews.len() >= 32 {
        return Err(Code::TOO_MANY_REQUESTS);
    }
    let ticket = uuid::Uuid::new_v4();
    reviews.insert(
        ticket,
        PendingActivationReview {
            owner_hash,
            node,
            current,
            target,
            unit: unit.clone(),
            revision,
            vault_session,
            expires: now + std::time::Duration::from_secs(300),
        },
    );
    Ok(Json(
        json!({"ticket":ticket, "current":current, "target":target, "unit":unit, "service_state":service_state}),
    ))
}

async fn messaging_activation_confirm(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(node): axum::extract::Path<String>,
    Json(input): Json<ActivationConfirmation>,
) -> Result<Json<Value>, Code> {
    use crate::node::messaging_activation::{Operation, Outcome};
    let token = native_owner(&app, &headers)?;
    let NativeTarget::Ssh(machine) = native_target(&app, &node, NativeProduct::Messaging)? else {
        return Err(Code::FORBIDDEN);
    };
    let vault_session = machine.vault_ssh.as_ref().and(session.0);
    let permit = app
        .install_readers
        .clone()
        .try_acquire_owned()
        .map_err(|_| Code::TOO_MANY_REQUESTS)?;
    let pending = {
        let mut reviews = app.activation_reviews.lock().map_err(storage_error)?;
        let now = std::time::Instant::now();
        reviews.retain(|_, review| review.expires > now);
        let expected = reviews.get(&input.ticket).ok_or(Code::CONFLICT)?;
        if expected.node != node
            || expected.target != input.target
            || expected.owner_hash != native_owner_hash(&token)
            || expected.vault_session != vault_session
        {
            return Err(Code::CONFLICT);
        }
        reviews.remove(&input.ticket).ok_or(Code::CONFLICT)?
    };
    native_owner(&app, &headers)?;
    crate::activation_audit::record(
        app.paths.state(),
        input.ticket,
        &node,
        pending.current,
        pending.target,
        &pending.unit,
        &pending.revision,
        "browser",
        "requested",
    )
    .map_err(storage_error)?;
    let outcome = tokio::spawn(async move {
        let _permit = permit;
        let authorized = owner::setup(app.paths.state())
            .is_ok_and(|mode| session_active(&app, &token, mode))
            && std::time::Instant::now() < pending.expires;
        let result = if authorized {
            match native_target(&app, &node, NativeProduct::Messaging) {
                Ok(NativeTarget::Ssh(machine)) => {
                    machine
                        .messaging_activation(
                            &app.paths,
                            app.access(session),
                            Operation::Confirm {
                                target: pending.target,
                                revision: pending.revision.clone(),
                            },
                        )
                        .await
                }
                _ => Err(anyhow::anyhow!("target unavailable")),
            }
        } else {
            Err(anyhow::anyhow!("owner session ended"))
        };
        let outcome = if matches!(result, Ok(Outcome::Activated { .. })) {
            "activated"
        } else {
            "unconfirmed"
        };
        if crate::activation_audit::record(
            app.paths.state(),
            input.ticket,
            &node,
            pending.current,
            pending.target,
            &pending.unit,
            &pending.revision,
            "browser",
            outcome,
        )
        .is_err()
        {
            "unconfirmed"
        } else {
            outcome
        }
    })
    .await
    .map_err(storage_error)?;
    Ok(Json(json!({"outcome":outcome})))
}

async fn messaging_activation_audit(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Vec<crate::activation_audit::Entry>>, Code> {
    native_owner(&app, &headers)?;
    crate::activation_audit::read(app.paths.state())
        .map(Json)
        .map_err(storage_error)
}

async fn messaging_install_preview(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(node): axum::extract::Path<String>,
    Json(_): Json<NativePreview>,
) -> Result<Json<Value>, Code> {
    native_install_preview_inner(app, session, headers, node, NativeProduct::Messaging).await
}

async fn native_install_preview(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    headers: axum::http::HeaderMap,
    axum::extract::Path((node, product)): axum::extract::Path<(String, NativeProduct)>,
    Json(_): Json<NativePreview>,
) -> Result<Json<Value>, Code> {
    native_install_preview_inner(app, session, headers, node, product).await
}

async fn native_install_preview_inner(
    app: App,
    session: VaultSession,
    headers: axum::http::HeaderMap,
    node: String,
    product: NativeProduct,
) -> Result<Json<Value>, Code> {
    let owner = native_owner(&app, &headers)?;
    let owner_hash = native_owner_hash(&owner);
    let target = native_target(&app, &node, product)?;
    let permit = app
        .install_readers
        .clone()
        .try_acquire_owned()
        .map_err(|_| Code::TOO_MANY_REQUESTS)?;
    let (review, sha) = match target {
        NativeTarget::Local(policy) => {
            let node = node.clone();
            let review = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                crate::node::review_local_native_install(&policy, &node, product)
            })
            .await
            .map_err(storage_error)?
            .map_err(|_| Code::CONFLICT)?;
            let sha = review.binding.archive_sha256.clone();
            (NativeReview::Local(review), sha)
        }
        NativeTarget::Ssh(machine) => {
            let _permit = permit;
            let result = remote_native_operation(
                machine,
                &app,
                session,
                product,
                WorkboardOperation::Preview,
            )
            .await
            .map_err(node_error)?;
            let WorkboardOutcome::Ready {
                revision,
                archive_sha256,
                install_directory,
            } = result
            else {
                return Err(Code::BAD_GATEWAY);
            };
            let vault_session = machine.vault_ssh.as_ref().and(session.0);
            (
                NativeReview::Ssh {
                    revision,
                    vault_session,
                    install_directory,
                },
                archive_sha256,
            )
        }
    };
    native_owner(&app, &headers)?;
    let mut reviews = app.native_reviews.lock().map_err(storage_error)?;
    let now = std::time::Instant::now();
    reviews.retain(|_, pending| {
        pending.expires > now
            && (pending.owner_hash != owner_hash
                || pending.node != node
                || pending.product != product)
    });
    if reviews.len() >= 32 {
        return Err(Code::TOO_MANY_REQUESTS);
    }
    let ticket = uuid::Uuid::new_v4();
    let mut response =
        json!({"ticket": ticket, "release":product.version(), "archive_sha256": sha});
    if let NativeReview::Ssh {
        install_directory, ..
    } = &review
    {
        response["install_directory"] = json!(install_directory);
    }
    reviews.insert(
        ticket,
        PendingNativeReview {
            owner_hash,
            node,
            product,
            expires: now + std::time::Duration::from_secs(300),
            review,
        },
    );
    Ok(Json(response))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct NativeCancel {
    ticket: uuid::Uuid,
}

async fn messaging_install_cancel(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(node): axum::extract::Path<String>,
    Json(cancel): Json<NativeCancel>,
) -> Result<Json<Value>, Code> {
    native_install_cancel_inner(app, headers, node, NativeProduct::Messaging, cancel).await
}

async fn native_install_cancel(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    axum::extract::Path((node, product)): axum::extract::Path<(String, NativeProduct)>,
    Json(cancel): Json<NativeCancel>,
) -> Result<Json<Value>, Code> {
    native_install_cancel_inner(app, headers, node, product, cancel).await
}

async fn native_install_cancel_inner(
    app: App,
    headers: axum::http::HeaderMap,
    node: String,
    product: NativeProduct,
    cancel: NativeCancel,
) -> Result<Json<Value>, Code> {
    let token = native_owner(&app, &headers)?;
    native_target(&app, &node, product)?;
    let mut reviews = app.native_reviews.lock().map_err(storage_error)?;
    let expected = reviews.get(&cancel.ticket).ok_or(Code::CONFLICT)?;
    if expected.node != node
        || expected.product != product
        || expected.owner_hash != native_owner_hash(&token)
    {
        return Err(Code::CONFLICT);
    }
    reviews.remove(&cancel.ticket);
    Ok(Json(json!({"outcome":"canceled"})))
}

async fn messaging_install_reconcile(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(node): axum::extract::Path<String>,
    Json(input): Json<NativeCancel>,
) -> Result<Json<Value>, Code> {
    native_install_reconcile_inner(app, session, headers, node, NativeProduct::Messaging, input)
        .await
}
async fn native_install_reconcile(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    headers: axum::http::HeaderMap,
    axum::extract::Path((node, product)): axum::extract::Path<(String, NativeProduct)>,
    Json(input): Json<NativeCancel>,
) -> Result<Json<Value>, Code> {
    native_install_reconcile_inner(app, session, headers, node, product, input).await
}
async fn native_install_reconcile_inner(
    app: App,
    session: VaultSession,
    headers: axum::http::HeaderMap,
    node: String,
    product: NativeProduct,
    input: NativeCancel,
) -> Result<Json<Value>, Code> {
    native_owner(&app, &headers)?;
    let revision =
        crate::remote_audit::reviewed_revision(app.paths.state(), input.ticket, &node, product)
            .map_err(|_| Code::CONFLICT)?;
    let NativeTarget::Ssh(machine) = native_target(&app, &node, product)? else {
        return Err(Code::FORBIDDEN);
    };
    let _permit = app
        .install_readers
        .clone()
        .try_acquire_owned()
        .map_err(|_| Code::TOO_MANY_REQUESTS)?;
    let verified = matches!(
        remote_native_operation(
            machine,
            &app,
            session,
            product,
            WorkboardOperation::Reconcile {
                revision: revision.clone()
            }
        )
        .await,
        Ok(WorkboardOutcome::Reconciled { .. })
    );
    native_owner(&app, &headers)?;
    if verified
        && crate::remote_audit::record(
            app.paths.state(),
            input.ticket,
            &node,
            product,
            &revision,
            "browser",
            "receipt_matches",
        )
        .is_ok()
    {
        Ok(Json(json!({"outcome":"receipt_matches"})))
    } else {
        Ok(Json(json!({"outcome":"unconfirmed"})))
    }
}

async fn messaging_install_confirm(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(node): axum::extract::Path<String>,
    Json(confirm): Json<NativeConfirmation>,
) -> Result<Json<Value>, Code> {
    native_install_confirm_inner(
        app,
        session,
        headers,
        node,
        NativeProduct::Messaging,
        confirm,
    )
    .await
}

async fn native_install_confirm(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    headers: axum::http::HeaderMap,
    axum::extract::Path((node, product)): axum::extract::Path<(String, NativeProduct)>,
    Json(confirm): Json<NativeConfirmation>,
) -> Result<Json<Value>, Code> {
    native_install_confirm_inner(app, session, headers, node, product, confirm).await
}

async fn native_install_confirm_inner(
    app: App,
    session: VaultSession,
    headers: axum::http::HeaderMap,
    node: String,
    product: NativeProduct,
    confirm: NativeConfirmation,
) -> Result<Json<Value>, Code> {
    let token = native_owner(&app, &headers)?;
    if confirm.release != product.version() || confirm.ticket.is_nil() {
        return Err(Code::BAD_REQUEST);
    }
    let target = native_target(&app, &node, product)?;
    let permit = app
        .install_readers
        .clone()
        .try_acquire_owned()
        .map_err(|_| Code::TOO_MANY_REQUESTS)?;
    let pending = {
        let mut reviews = app.native_reviews.lock().map_err(storage_error)?;
        let now = std::time::Instant::now();
        reviews.retain(|_, pending| pending.expires > now);
        let expected = reviews.get(&confirm.ticket).ok_or(Code::CONFLICT)?;
        if expected.node != node
            || expected.product != product
            || expected.owner_hash != native_owner_hash(&token)
        {
            return Err(Code::CONFLICT);
        }
        if let (NativeTarget::Ssh(machine), NativeReview::Ssh { vault_session, .. }) =
            (&target, &expected.review)
            && *vault_session != machine.vault_ssh.as_ref().and(session.0)
        {
            return Err(Code::CONFLICT);
        }
        // Consume exactly once before dispatch. A lost response never reuses it.
        reviews.remove(&confirm.ticket).ok_or(Code::CONFLICT)?
    };
    let expires = pending.expires;
    let verify_owner = move |app: &App| -> Result<()> {
        ensure!(
            owner::setup(app.paths.state()).is_ok_and(|mode| session_active(app, &token, mode)),
            "owner session ended"
        );
        ensure!(
            std::time::Instant::now() < expires,
            "native install review expired"
        );
        Ok(())
    };
    let (outcome, install_directory) = match (target, pending.review) {
        (NativeTarget::Local(policy), NativeReview::Local(review)) => {
            let installed = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                crate::node::confirm_local_native_install(&policy, &node, product, &review, || {
                    verify_owner(&app)
                })
            })
            .await
            .map_err(storage_error)?
            .is_ok();
            (
                if installed {
                    "installed"
                } else {
                    "unconfirmed"
                },
                None,
            )
        }
        (
            NativeTarget::Ssh(_),
            NativeReview::Ssh {
                revision,
                install_directory,
                ..
            },
        ) => {
            verify_owner(&app).map_err(|_| Code::UNAUTHORIZED)?;
            crate::remote_audit::record(
                app.paths.state(),
                confirm.ticket,
                &node,
                product,
                &revision,
                "browser",
                "requested",
            )
            .map_err(storage_error)?;
            // Finish one bounded dispatch and its audit even if the browser disconnects.
            let outcome = tokio::spawn(async move {
                let _permit = permit;
                let outcome = if verify_owner(&app).is_err() {
                    "unconfirmed"
                } else if let Ok(NativeTarget::Ssh(machine)) = native_target(&app, &node, product) {
                    if matches!(
                        remote_native_operation(
                            machine,
                            &app,
                            session,
                            product,
                            WorkboardOperation::Confirm {
                                revision: revision.clone()
                            }
                        )
                        .await,
                        Ok(WorkboardOutcome::Installed { .. })
                    ) {
                        "installed"
                    } else if verify_owner(&app).is_ok()
                        && matches!(
                            remote_native_operation(
                                machine,
                                &app,
                                session,
                                product,
                                WorkboardOperation::Reconcile {
                                    revision: revision.clone()
                                }
                            )
                            .await,
                            Ok(WorkboardOutcome::Reconciled { .. })
                        )
                    {
                        "receipt_matches"
                    } else {
                        "unconfirmed"
                    }
                } else {
                    "unconfirmed"
                };
                if crate::remote_audit::record(
                    app.paths.state(),
                    confirm.ticket,
                    &node,
                    product,
                    &revision,
                    "browser",
                    outcome,
                )
                .is_err()
                {
                    "unconfirmed"
                } else {
                    outcome
                }
            })
            .await
            .map_err(storage_error)?;
            (outcome, Some(install_directory))
        }
        _ => return Err(Code::CONFLICT),
    };
    let mut response = json!({"outcome": outcome});
    if let Some(directory) = install_directory {
        response["install_directory"] = json!(directory);
    }
    Ok(Json(response))
}

async fn messaging_install_status(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    axum::extract::Path(node): axum::extract::Path<String>,
) -> Result<Json<crate::messaging_artifact::StatusView>, Code> {
    native_install_status_inner(app, session, node, NativeProduct::Messaging).await
}

async fn native_install_status(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    axum::extract::Path((node, product)): axum::extract::Path<(String, NativeProduct)>,
) -> Result<Json<crate::messaging_artifact::StatusView>, Code> {
    native_install_status_inner(app, session, node, product).await
}

async fn native_install_status_inner(
    app: App,
    session: VaultSession,
    node: String,
    product: NativeProduct,
) -> Result<Json<crate::messaging_artifact::StatusView>, Code> {
    let target = native_target(&app, &node, product)?;
    let permit = app
        .install_readers
        .clone()
        .try_acquire_owned()
        .map_err(|_| Code::TOO_MANY_REQUESTS)?;
    match target {
        NativeTarget::Local(policy) => tokio::task::spawn_blocking(move || {
            let _permit = permit;
            crate::node::native_install_status(&policy, &node, product)
        })
        .await
        .map_err(storage_error)?
        .map(|status| Json(status.view()))
        .map_err(node_error),
        NativeTarget::Ssh(machine) => {
            let _permit = permit;
            match remote_native_operation(
                machine,
                &app,
                session,
                product,
                WorkboardOperation::Status,
            )
            .await
            .map_err(node_error)?
            {
                WorkboardOutcome::Status { status } => Ok(Json(status.view())),
                _ => Err(Code::BAD_GATEWAY),
            }
        }
    }
}

async fn install_status(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    axum::extract::Path(node): axum::extract::Path<String>,
) -> Result<Json<InstallReply>, Code> {
    read_install(&app, session, &node, InstallOperation::Status).await
}

async fn install_preview(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    axum::extract::Path(node): axum::extract::Path<String>,
) -> Result<Json<InstallReply>, Code> {
    read_install(&app, session, &node, InstallOperation::Preview).await
}

async fn install_readback(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    axum::extract::Path((node, ticket)): axum::extract::Path<(String, uuid::Uuid)>,
) -> Result<Json<InstallReply>, Code> {
    let reply = read_install(&app, session, &node, InstallOperation::Readback { ticket }).await?;
    if reply.outcome == InstallOutcome::Verified {
        app.journal
            .lock()
            .map_err(storage_error)?
            .verify_install(&node, ticket)
            .map_err(storage_error)?;
    }
    Ok(reply)
}

async fn install_latest(
    State(app): State<App>,
    axum::extract::Path(node): axum::extract::Path<String>,
) -> Result<Json<Option<Value>>, Code> {
    if !app.fleet.machine.iter().any(|m| m.id == node) {
        return Err(Code::NOT_FOUND);
    }
    Ok(Json(
        app.journal
            .lock()
            .map_err(storage_error)?
            .latest_install(&node)
            .map_err(storage_error)?,
    ))
}

async fn read_install(
    app: &App,
    session: VaultSession,
    node: &str,
    request: InstallOperation,
) -> Result<Json<InstallReply>, Code> {
    let machine = app
        .fleet
        .machine
        .iter()
        .find(|m| m.id == node)
        .ok_or(Code::NOT_FOUND)?;
    let _permit = app
        .install_readers
        .try_acquire()
        .map_err(|_| Code::TOO_MANY_REQUESTS)?;
    machine
        .skillstore_install(&app.paths, app.access(session), request)
        .await
        .map(Json)
        .map_err(node_error)
}

async fn install_confirm(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    axum::extract::Path(node): axum::extract::Path<String>,
    Json(i): Json<InstallConfirmation>,
) -> Result<Json<InstallReply>, Code> {
    if i.ticket.is_nil() || !valid_revision(&i.revision) {
        return Err(Code::BAD_REQUEST);
    }
    let index = app
        .fleet
        .machine
        .iter()
        .position(|m| m.id == node)
        .ok_or(Code::NOT_FOUND)?;
    let permit = app
        .install_readers
        .clone()
        .try_acquire_owned()
        .map_err(|_| Code::TOO_MANY_REQUESTS)?;
    let preview = app.fleet.machine[index]
        .skillstore_install(&app.paths, app.access(session), InstallOperation::Preview)
        .await
        .map_err(node_error)?;
    if preview.outcome != InstallOutcome::Ready
        || preview.revision.as_deref() != Some(i.revision.as_str())
    {
        return Err(Code::CONFLICT);
    }
    app.fleet.machine[index]
        .admit_effect(app.access(session))
        .map_err(vault_ssh_error)?;
    if !app
        .journal
        .lock()
        .map_err(storage_error)?
        .begin_install(&node, &i.revision, i.ticket)
        .map_err(storage_error)?
    {
        return Err(Code::CONFLICT);
    }
    // Keep the bounded exact-ticket call alive if the browser loses its connection.
    tokio::spawn(async move {
        let _permit = permit;
        let result = app.fleet.machine[index]
            .skillstore_install(
                &app.paths,
                app.access(session),
                InstallOperation::Confirm {
                    revision: i.revision,
                    ticket: i.ticket,
                },
            )
            .await
            .and_then(|reply| {
                ensure!(
                    reply.outcome != InstallOutcome::Verified
                        || (reply.artifact_sha256 == preview.artifact_sha256
                            && reply.replaces_sha256 == preview.replaces_sha256),
                    "verified installation differs from the reviewed artifact"
                );
                Ok(reply)
            });
        let outcome = match &result {
            Ok(reply) => serde_json::to_value(&reply.outcome).map_err(storage_error)?,
            Err(error) => {
                discard_undispatched(&app, i.ticket, error)?;
                json!("unknown")
            }
        };
        app.journal
            .lock()
            .map_err(storage_error)?
            .finish(i.ticket, &outcome)
            .map_err(storage_error)?;
        result.map(Json).map_err(node_error)
    })
    .await
    .map_err(storage_error)?
}
type App = Arc<Manager>;
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenSetup {
    ticket: String,
}

async fn open_setup(
    State(app): State<App>,
    axum::Form(form): axum::Form<OpenSetup>,
) -> Result<Response, Code> {
    let registration = app.local_registration.as_ref().ok_or(Code::NOT_FOUND)?;
    let grant = registration
        .exchange(&form.ticket)
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?
        .ok_or(Code::UNAUTHORIZED)?;
    if grant.len() != 64 || !grant.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Code::SERVICE_UNAVAILABLE);
    }
    let page = include_str!("../web/local-setup.html").replace("GRANT_PLACEHOLDER", &grant);
    Ok(axum::response::Html(page).into_response())
}

async fn owner_status(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Value>, Code> {
    let setup = owner::setup(app.paths.state()).map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    let mut result = json!({"mode": setup});
    if app.factors.supported() {
        result["webauthn"] = json!(true);
    }
    if app.team.is_some() && setup == owner::Setup::Account {
        result["team_access"] = json!(true);
    }
    if setup == owner::Setup::Enrollment
        && app.local_registration.as_ref().is_some_and(|r| r.pending())
    {
        result["local_setup_available"] = json!(true);
    }
    let desktop = desktop::request(&app, &headers, "GET")?;
    if let Some(token) = desktop::credential(&headers, desktop.as_ref()) {
        result["session_active"] = json!(session_active(&app, &token, setup));
    } else if !headers.contains_key("authorization")
        && let Some((token, binding)) = desktop.and_then(|request| request.resume())
    {
        let session = owner::Session {
            token: token.to_owned(),
            transport: owner::Transport::Desktop,
        };
        if session_active(&app, &session, setup) {
            result["desktop_binding"] = json!(binding);
        }
    }
    Ok(Json(result))
}

fn owner_auth_slot(app: &App, throttle: bool) -> Result<tokio::sync::OwnedSemaphorePermit, Code> {
    let permit = app
        .owner_auth_pending
        .clone()
        .try_acquire_owned()
        .map_err(|_| Code::TOO_MANY_REQUESTS)?;
    if !throttle {
        return Ok(permit);
    }
    let mut last = app
        .owner_auth_last
        .lock()
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    if last.is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(500)) {
        return Err(Code::TOO_MANY_REQUESTS);
    }
    *last = Some(std::time::Instant::now());
    Ok(permit)
}

async fn owner_setup(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    Json(credentials): Json<owner::Credentials>,
) -> Result<Json<Value>, Code> {
    let legacy_key_valid = legacy_bearer(&app, &headers);
    let bearer = headers
        .get("authorization")
        .and_then(|header| header.to_str().ok())
        .and_then(|header| header.strip_prefix("Bearer "))
        .filter(|proof| proof.len() <= 128)
        .unwrap_or_default();
    let proof = app
        .local_registration
        .as_ref()
        .and_then(|r| r.proof(bearer))
        .unwrap_or_else(|| bearer.to_owned());
    let slot = owner_auth_slot(&app, false)?;
    let root = app.paths.state().to_path_buf();
    let result = tokio::task::spawn_blocking(move || {
        let _keep_slot = slot;
        owner::setup_browser_account(&root, &credentials, legacy_key_valid, &proof)
    })
    .await
    .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    let password = result.map_err(|error| match error {
        owner::BrowserSetupError::Unauthorized => Code::UNAUTHORIZED,
        owner::BrowserSetupError::AccountExists => Code::CONFLICT,
        owner::BrowserSetupError::Unavailable => Code::SERVICE_UNAVAILABLE,
        owner::BrowserSetupError::InvalidCredentials => Code::BAD_REQUEST,
    })?;
    if let Some(registration) = &app.local_registration {
        registration.finish();
    }
    Ok(Json(json!({"generated_password": password})))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnerLogin {
    username: String,
    password: String,
}

async fn owner_login(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    Json(credentials): Json<OwnerLogin>,
) -> Result<Response, Code> {
    let slot = owner_auth_slot(&app, true)?;
    let root = app.paths.state().to_path_buf();
    let valid = tokio::task::spawn_blocking(move || {
        let _keep_slot = slot;
        owner::verify_binding(&root, &credentials.username, &credentials.password)
    })
    .await
    .map_err(|_| Code::SERVICE_UNAVAILABLE)?
    .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    let binding = valid.ok_or(Code::UNAUTHORIZED)?;
    if let Some(step) =
        owner::second_step(app.paths.state(), &app.factors, binding).map_err(Code::from)?
    {
        return Ok(Json(step).into_response());
    }
    issue_session(&app, &headers, owner::Setup::Account, Some(binding))
}

async fn owner_verify(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    Json(verify): Json<Verify>,
) -> Result<Response, Code> {
    let slot = owner_auth_slot(&app, matches!(verify, Verify::Passkey { .. }))?;
    let worker = app.clone();
    let verified = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        owner::verify_factor(worker.paths.state(), &worker.factors, verify)
    })
    .await
    .map_err(|_| Code::SERVICE_UNAVAILABLE)?
    .map_err(Code::from)?;
    match verified {
        owner::SignIn::Challenge(options) => Ok(Json(options).into_response()),
        owner::SignIn::Complete(binding) => {
            issue_session(&app, &headers, owner::Setup::Account, Some(binding))
        }
    }
}

fn recent_owner(app: &App, headers: &axum::http::HeaderMap) -> Result<[u8; 32], Code> {
    let desktop = desktop::request(app, headers, "POST")?;
    let token = desktop::credential(headers, desktop.as_ref()).ok_or(Code::UNAUTHORIZED)?;
    let sessions = app
        .owner_sessions
        .lock()
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    let binding = owner::binding(app.paths.state())
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?
        .ok_or(Code::UNAUTHORIZED)?;
    if !sessions.active_bound(&token, owner::Setup::Account, Some(binding)) {
        return Err(Code::UNAUTHORIZED);
    }
    if !sessions.recent(&token) {
        return Err(Code::CONFLICT);
    }
    Ok(binding)
}

async fn mfa_policy(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Value>, Code> {
    let token = native_owner(&app, &headers)?;
    if !session_active(&app, &token, owner::Setup::Account) {
        return Err(Code::UNAUTHORIZED);
    }
    let state = owner::mfa_state(app.paths.state()).map_err(Code::from)?;
    Ok(Json(json!(state)))
}

async fn change_mfa_policy(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    Json(state): Json<crate::identity::mfa_policy::State>,
) -> Result<Json<Value>, Code> {
    let binding = recent_owner(&app, &headers)?;
    let mut team = state.policy.clone();
    team.owner = false;
    if team != Default::default() {
        app.team
            .as_ref()
            .ok_or(Code::BAD_REQUEST)?
            .validate_policy(&state.policy)
            .await
            .map_err(Code::from)?;
    }
    if recent_owner(&app, &headers)? != binding {
        return Err(Code::UNAUTHORIZED);
    }
    let result = owner::save_mfa_policy(
        app.paths.state(),
        Some(binding),
        state.revision,
        state.policy,
    )
    .map_err(Code::from)?;
    Ok(Json(json!({"changed":result.revision!=state.revision})))
}

async fn owner_factors(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    Json(action): Json<Manage>,
) -> Result<Json<Value>, Code> {
    let desktop = desktop::request(&app, &headers, "POST")?;
    let token = desktop::credential(&headers, desktop.as_ref()).ok_or(Code::UNAUTHORIZED)?;
    let slot = owner_auth_slot(&app, false)?;
    tokio::task::spawn_blocking(move || {
        let _slot = slot;
        let sessions = app
            .owner_sessions
            .lock()
            .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
        let binding = owner::binding(app.paths.state())
            .map_err(|_| Code::SERVICE_UNAVAILABLE)?
            .ok_or(Code::UNAUTHORIZED)?;
        if !sessions.active_bound(&token, owner::Setup::Account, Some(binding)) {
            return Err(Code::UNAUTHORIZED);
        }
        if !matches!(action, Manage::Status) && !sessions.recent(&token) {
            return Err(Code::CONFLICT);
        }
        owner::manage_factor(app.paths.state(), &app.factors, binding, &token, action)
            .map(Json)
            .map_err(Code::from)
    })
    .await
    .map_err(|_| Code::SERVICE_UNAVAILABLE)?
}

async fn owner_change(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    Json(change): Json<owner::AccountChange>,
) -> Result<Json<Value>, Code> {
    let desktop = desktop::request(&app, &headers, "POST")?;
    let token = desktop::credential(&headers, desktop.as_ref()).ok_or(Code::UNAUTHORIZED)?;
    if !session_active(&app, &token, owner::Setup::Account) {
        return Err(Code::UNAUTHORIZED);
    }
    let slot = owner_auth_slot(&app, true)?;
    let root = app.paths.state().to_path_buf();
    tokio::task::spawn_blocking(move || {
        let _keep_slot = slot;
        owner::change_account(&root, &change)
    })
    .await
    .map_err(|_| Code::SERVICE_UNAVAILABLE)?
    .map_err(|_| Code::BAD_REQUEST)?;
    Ok(Json(json!({"changed": true})))
}

async fn legacy_login(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
) -> Result<Response, Code> {
    if !legacy_bearer(&app, &headers) {
        return Err(Code::UNAUTHORIZED);
    }
    if owner::setup(app.paths.state()).map_err(|_| Code::SERVICE_UNAVAILABLE)?
        != owner::Setup::Legacy
    {
        return Err(Code::CONFLICT);
    }
    issue_session(&app, &headers, owner::Setup::Legacy, None)
}

fn issue_session(
    app: &App,
    headers: &axum::http::HeaderMap,
    mode: owner::Setup,
    binding: Option<[u8; 32]>,
) -> Result<Response, Code> {
    let desktop = desktop::request(app, headers, "POST")?;
    let transport = if desktop.is_some() {
        owner::Transport::Desktop
    } else {
        owner::Transport::Browser
    };
    let session = app
        .owner_sessions
        .lock()
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?
        .issue_bound(mode, transport, binding);
    if let Some(request) = desktop {
        let (binding, cookie) = request
            .issue(&session.token, owner::TTL)
            .ok_or(Code::INTERNAL_SERVER_ERROR)?;
        return desktop::with_cookie(Json(json!({"session": binding})).into_response(), cookie);
    }
    Ok(Json(json!({"session": session.token})).into_response())
}

fn session_active(app: &App, token: &owner::Session, mode: owner::Setup) -> bool {
    app.owner_sessions.lock().is_ok_and(|sessions| {
        let binding = match mode {
            owner::Setup::Account => match owner::binding(app.paths.state()) {
                Ok(Some(binding)) => Some(binding),
                _ => return false,
            },
            _ => None,
        };
        sessions.active_bound(token, mode, binding)
    })
}

async fn owner_logout(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
) -> Result<Response, Code> {
    let desktop = desktop::request(&app, &headers, "POST")?;
    let response = Code::NO_CONTENT.into_response();
    if let Some(token) = desktop::credential(&headers, desktop.as_ref()) {
        app.owner_sessions
            .lock()
            .map_err(|_| Code::SERVICE_UNAVAILABLE)?
            .revoke(&token);
        let _ = app.storage_reviews.revoke(&native_owner_hash(&token));
        if let Some(request) = desktop {
            return desktop::with_cookie(response, request.clear());
        }
    }
    Ok(response)
}

fn legacy_bearer(app: &App, headers: &axum::http::HeaderMap) -> bool {
    headers
        .get("authorization")
        .is_some_and(|v| bool::from(app.auth.as_bytes().ct_eq(v.as_bytes())))
}

async fn tailnet(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    remote: Option<Extension<crate::tailnet::Remote>>,
    Json(action): Json<crate::tailnet::Action>,
) -> Result<Json<Value>, Code> {
    let token = native_owner(&app, &headers)?;
    if !session_active(&app, &token, owner::Setup::Account) {
        return Err(Code::UNAUTHORIZED);
    }
    let write = !matches!(action, crate::tailnet::Action::Status);
    if write && remote.is_some() {
        return Err(Code::FORBIDDEN);
    }
    let recent = recent_owner(&app, &headers);
    if write {
        recent?;
    }
    let interactive = remote.is_none() && recent.is_ok();
    let result = crate::tailnet::perform(app.paths.state(), action, interactive).await;
    if !session_active(&app, &token, owner::Setup::Account) {
        return Err(Code::UNAUTHORIZED);
    }
    let mut response = match result {
        Ok(reply) => reply,
        Err(error) => return Ok(Json(json!({"error":error.to_string()}))),
    };
    response["listeners"] = json!(app.tailnet.urls());
    response["can_manage"] = json!(remote.is_none());
    response["can_bind"] = json!(remote.is_none() && app.direct_console);
    Ok(Json(response))
}

async fn gate(State(app): State<App>, mut req: Request, next: Next) -> Response {
    let h = req.headers();
    let path = req.uri().path();
    let remote = req.extensions().get::<crate::tailnet::Remote>();
    let remote_origin = if let Some(tailnet) = remote {
        let Some(origin) = h
            .get("host")
            .and_then(|h| h.to_str().ok())
            .and_then(|h| tailnet.origin(h))
        else {
            return Code::FORBIDDEN.into_response();
        };
        let Some(axum::extract::ConnectInfo(peer)) = req
            .extensions()
            .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
            .copied()
        else {
            return Code::FORBIDDEN.into_response();
        };
        if h.contains_key("x-soulsteads-desktop")
            || legacy_bearer(&app, h)
            || matches!(
                path,
                "/api/owner/setup" | "/api/owner/legacy-login" | crate::local_registration::PATH
            )
            || !matches!(owner::setup(app.paths.state()), Ok(owner::Setup::Account))
            || !tailnet.permits(app.paths.state(), peer).await
        {
            return Code::FORBIDDEN.into_response();
        }
        Some(origin)
    } else {
        None
    };
    let same_origin = h
        .get("origin")
        .is_some_and(|v| v == remote_origin.as_deref().unwrap_or(&app.origin));
    let ui_entry = path == "/";
    // The team plane never accepts an owner or Vault session.
    let team_request = app.team.is_some()
        && req.method() == "POST"
        && matches!(path, "/api/team" | "/api/team/login" | "/api/team/verify");
    let product_request = app.team.as_ref().is_some_and(|s| s.has_products())
        && !app.direct_console
        && req.method() == "POST"
        && matches!(
            path,
            "/api/identity/workload"
                | "/api/identity/token"
                | "/api/identity/introspect"
                | "/api/identity/revoke"
        );
    let owner_public = matches!(
        (req.method().as_str(), path),
        ("GET", "/api/owner")
            | (
                "POST",
                "/api/owner/setup"
                    | "/api/owner/login"
                    | "/api/owner/legacy-login"
                    | "/api/owner/verify"
            )
    );
    let desktop = desktop::request(&app, h, req.method().as_str());
    let owner_session = desktop::credential(h, desktop.as_ref().ok().and_then(Option::as_ref))
        .is_some_and(|token| {
            owner::setup(app.paths.state()).is_ok_and(|mode| session_active(&app, &token, mode))
        });
    let protected_write = !matches!(req.method().as_str(), "GET" | "HEAD")
        && (owner_session
            || path.starts_with("/api/owner/")
            || path == "/api/widgets"
            || path == "/api/vault"
            || path.starts_with("/api/skillstore-backup/")
            || path.starts_with("/api/messaging-install/")
            || path.starts_with("/api/native-install/")
            || path.starts_with("/api/messaging-activation/")
            || path.starts_with("/api/product-config/")
            || path.starts_with("/api/containers/")
            || path.starts_with("/api/app-login/")
            || path == "/api/machine-enrollments"
            || path.starts_with("/api/settings"));
    // Fetch metadata identifies browser requests without changing the existing
    // Origin requirement for trusted host-key API callers.
    let browser = h.contains_key("sec-fetch-site");
    let legacy_allowed = !h.contains_key("x-soulsteads-desktop")
        && legacy_bearer(&app, h)
        && (!browser || matches!(owner::setup(app.paths.state()), Ok(owner::Setup::Legacy)));

    let local_open = req.method() == axum::http::Method::POST
        && req
            .uri()
            .path_and_query()
            .is_some_and(|p| p.as_str() == crate::local_registration::PATH)
        && owner::local_setup_pending(app.paths.state()).unwrap_or(false)
        && app.local_registration.as_ref().is_some_and(|r| r.pending())
        && crate::local_registration::permits_open(
            true,
            app.local_port,
            h.iter()
                .map(|(name, value)| (name.as_str(), value.as_bytes())),
        );
    let mut session = None;
    let mut res = if desktop.is_err()
        || (path == crate::local_registration::PATH && !local_open)
        || (!local_open
            && ((remote.is_none() && h.get("host").is_none_or(|v| v != app.host.as_str()))
                || ((h.contains_key("origin") || protected_write) && !same_origin)))
    {
        Code::FORBIDDEN.into_response()
    } else if product_request {
        if [
            "origin",
            "cookie",
            "authorization",
            "sec-fetch-site",
            "x-soulsteads-desktop",
            vault::SESSION_HEADER,
        ]
        .iter()
        .any(|k| h.contains_key(*k))
        {
            Code::FORBIDDEN.into_response()
        } else {
            next.run(req).await
        }
    } else if team_request {
        if !same_origin
            || h.contains_key(vault::SESSION_HEADER)
            || h.contains_key("x-soulsteads-desktop")
            || h.get_all("authorization").iter().count() > 1
        {
            Code::FORBIDDEN.into_response()
        } else {
            next.run(req).await
        }
    } else if path.starts_with("/api/") && !(owner_public || owner_session || legacy_allowed) {
        Code::UNAUTHORIZED.into_response()
    } else {
        session = h
            .get(vault::SESSION_HEADER)
            .and_then(|header| header.to_str().ok())
            .and_then(|text| uuid::Uuid::parse_str(text).ok());
        req.extensions_mut().insert(VaultSession(session));
        next.run(req).await
    };
    let headers = res.headers_mut();
    if ui_entry
        || headers
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("text/html"))
    {
        headers.insert(
            "x-soulsteads-product",
            axum::http::HeaderValue::from_static("manager"),
        );
    }
    if session.is_some_and(|token| !app.vault.session_active(token)) {
        headers.insert(
            vault::SESSION_STATUS_HEADER,
            axum::http::HeaderValue::from_static("ended"),
        );
    }
    headers.insert("cache-control", "no-store".parse().unwrap());
    headers.insert("referrer-policy", "no-referrer".parse().unwrap());
    headers.insert("x-content-type-options", "nosniff".parse().unwrap());
    headers.insert("content-security-policy", app.csp.clone());
    res
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsUpdate {
    name: String,
    revision: String,
    text: String,
}

async fn remote_node_plan(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    Json(input): Json<crate::pairing::Input>,
) -> Result<Json<crate::pairing::Plan>, Code> {
    native_owner(&app, &headers)?;
    crate::pairing::plan(&input)
        .map(Json)
        .map_err(|_| Code::BAD_REQUEST)
}
async fn remote_install_audit(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Vec<crate::remote_audit::Entry>>, Code> {
    native_owner(&app, &headers)?;
    crate::remote_audit::read(app.paths.state())
        .map(Json)
        .map_err(storage_error)
}
async fn settings_list(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Vec<String>>, Code> {
    native_owner(&app, &headers)?;
    crate::settings::list(&app.paths)
        .map(Json)
        .map_err(storage_error)
}
async fn settings_get(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(name): axum::extract::Path<String>,
) -> Result<Json<crate::settings::Document>, Code> {
    native_owner(&app, &headers)?;
    crate::settings::get(&app.paths, &name)
        .map(Json)
        .map_err(|_| Code::BAD_REQUEST)
}
async fn settings_component(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    Json(input): Json<crate::settings::ComponentInput>,
) -> Result<Json<Value>, (Code, Json<Value>)> {
    native_owner(&app, &headers)
        .map_err(|code| (code, Json(json!({"error": "Sign in again."}))))?;
    let origin = Url::parse(&app.origin).map_err(|_| {
        (
            Code::INTERNAL_SERVER_ERROR,
            Json(json!({"error": "Invalid console origin."})),
        )
    })?;
    crate::settings::add_component(&app.paths, &input, &origin)
        .map_err(|error| (Code::BAD_REQUEST, Json(json!({"error": error.to_string()}))))?;
    Ok(Json(json!({"saved": true})))
}
async fn settings_application(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    Json(input): Json<crate::settings::ApplicationInput>,
) -> Result<Json<Value>, (Code, Json<Value>)> {
    native_owner(&app, &headers)
        .map_err(|code| (code, Json(json!({"error": "Sign in again."}))))?;
    let origin = Url::parse(&app.origin).map_err(|_| {
        (
            Code::INTERNAL_SERVER_ERROR,
            Json(json!({"error": "Invalid console origin."})),
        )
    })?;
    crate::settings::add_application(&app.paths, &input, &origin)
        .map_err(|error| (Code::BAD_REQUEST, Json(json!({"error": error.to_string()}))))?;
    Ok(Json(json!({"saved": true})))
}
async fn settings_port_plan(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    axum::extract::Path(port): axum::extract::Path<u16>,
) -> Result<Json<crate::settings::PortPlan>, Code> {
    native_owner(&app, &headers)?;
    crate::settings::port_plan(port)
        .map(Json)
        .map_err(|_| Code::BAD_REQUEST)
}
async fn settings_save(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    Json(update): Json<SettingsUpdate>,
) -> Result<Json<Value>, (Code, Json<Value>)> {
    native_owner(&app, &headers)
        .map_err(|code| (code, Json(json!({"error": "Sign in again."}))))?;
    let origin = Url::parse(&app.origin).map_err(|_| {
        (
            Code::INTERNAL_SERVER_ERROR,
            Json(json!({"error": "Invalid console origin."})),
        )
    })?;
    crate::settings::save(
        &app.paths,
        &update.name,
        &update.revision,
        &update.text,
        &origin,
    )
    .map_err(|error| (Code::BAD_REQUEST, Json(json!({"error": error.to_string()}))))?;
    Ok(Json(json!({"saved": true})))
}
async fn inventory(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
) -> Result<Json<Vec<Value>>, Code> {
    let _permit = app
        .readers
        .try_acquire()
        .map_err(|_| Code::TOO_MANY_REQUESTS)?;
    let mut tasks = JoinSet::new();
    for i in 0..app.fleet.machine.len() {
        let app = app.clone();
        tasks.spawn(async move {
            let m = &app.fleet.machine[i];
            let reply = m
                .call(
                    &app.paths,
                    app.access(session),
                    NodeRequest::Inventory { node: m.id.clone() },
                )
                .await;
            let connection = m.vault_ssh.as_ref().map(|_| match &reply {
                Ok(_) => "connected",
                Err(error) => match error.downcast_ref::<SshRefusal>() {
                    #[cfg(not(feature = "vault"))]
                    Some(SshRefusal::Disabled) => "disabled",
                    #[cfg(feature = "vault")]
                    Some(SshRefusal::Locked) => "locked",
                    #[cfg(feature = "vault")]
                    Some(SshRefusal::Unapproved) => "unapproved",
                    _ => "unavailable",
                },
            });
            let mut report = json!({
                "id":m.id, "group":m.group,
                "hostname":m.hostname.as_deref().or_else(|| m.vault_ssh.as_ref().map(|target| target.host.as_str())),
                "transport":if m.ssh.is_some(){"ssh"}else{"local"},
                "online":reply.is_ok(),
                "resources":reply.map(|r|r.resources).unwrap_or_default()
            });
            if let Some(connection) = connection {
                report["vault_ssh"] = json!(true);
                report["vault_ssh_status"] = json!(connection);
            }
            (i, report)
        });
    }
    let mut out = vec![Value::Null; app.fleet.machine.len()];
    while let Some(row) = tasks.join_next().await {
        let (i, m) = row.map_err(|_| Code::INTERNAL_SERVER_ERROR)?;
        out[i] = m;
    }
    Ok(Json(out))
}
async fn list_hermes_plugins(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    axum::extract::Path((node, resource)): axum::extract::Path<(String, String)>,
) -> Result<Json<crate::hermes_plugins::Reply>, Code> {
    call_hermes_plugins(
        &app,
        session,
        &node,
        &resource,
        crate::hermes_plugins::Operation::List,
    )
    .await
}

async fn disable_hermes_plugin(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    axum::extract::Path((node, resource)): axum::extract::Path<(String, String)>,
    Json(operation): Json<crate::hermes_plugins::Operation>,
) -> Result<Json<crate::hermes_plugins::Reply>, Code> {
    if !operation.effect() {
        return Err(Code::BAD_REQUEST);
    }
    call_hermes_plugins(&app, session, &node, &resource, operation).await
}

async fn call_hermes_plugins(
    app: &App,
    session: VaultSession,
    node: &str,
    resource: &str,
    operation: crate::hermes_plugins::Operation,
) -> Result<Json<crate::hermes_plugins::Reply>, Code> {
    if !crate::node::valid(resource) || !operation.valid() {
        return Err(Code::BAD_REQUEST);
    }
    let machine = app
        .fleet
        .machine
        .iter()
        .find(|m| m.id == node)
        .ok_or(Code::NOT_FOUND)?;
    let _permit = app
        .discovery_readers
        .try_acquire()
        .map_err(|_| Code::TOO_MANY_REQUESTS)?;
    machine
        .hermes_plugins(&app.paths, app.access(session), resource, operation)
        .await
        .map(Json)
        .map_err(node_error)
}

async fn discover_hermes(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    axum::extract::Path(node): axum::extract::Path<String>,
) -> Result<Json<crate::hermes::Discovery>, Code> {
    read_hermes(&app, session, &node, None).await
}
async fn review_hermes(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    axum::extract::Path((node, root, profile)): axum::extract::Path<(String, String, String)>,
) -> Result<Json<crate::hermes::Discovery>, Code> {
    let review = crate::hermes::Review { root, profile };
    if !review.is_valid() {
        return Err(Code::BAD_REQUEST);
    }
    read_hermes(&app, session, &node, Some(review)).await
}
async fn read_hermes(
    app: &App,
    session: VaultSession,
    node: &str,
    review: Option<crate::hermes::Review>,
) -> Result<Json<crate::hermes::Discovery>, Code> {
    let machine = app
        .fleet
        .machine
        .iter()
        .find(|m| m.id == node)
        .ok_or(Code::NOT_FOUND)?;
    let _permit = app
        .discovery_readers
        .try_acquire()
        .map_err(|_| Code::TOO_MANY_REQUESTS)?;
    machine
        .discover_hermes(&app.paths, app.access(session), review)
        .await
        .map(Json)
        .map_err(node_error)
}
fn configuration(paths: &ManagerPaths) -> Result<(String, Fleet)> {
    let root = paths.state();
    ensure!(
        root.metadata()?.mode() & 0o077 == 0,
        "use a private manager directory (0700)"
    );
    let key = root.join("key");
    let meta = key.symlink_metadata()?;
    ensure!(
        meta.is_file() && meta.mode() & 0o077 == 0 && meta.len() <= 66,
        "use a private key file (0600)"
    );
    let key = fs::read_to_string(key)?;
    let key = key.trim_end();
    ensure!(
        key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()),
        "use 32 random bytes as hex"
    );
    let fleet = Fleet::load(paths)?;
    Ok((key.to_owned(), fleet))
}

fn console_url(port: u16) -> Url {
    Url::parse(&format!("http://{}:{port}", Ipv4Addr::LOCALHOST)).expect("valid loopback HTTP URL")
}

fn console_host(console: &Url) -> &str {
    &console[Position::BeforeHost..Position::AfterPort]
}

fn check_origins(fleet: &Fleet, console: &Url) -> Result<()> {
    let console_origin = console.origin();
    for integration in &fleet.app {
        ensure!(
            integration.endpoint()?.origin() != console_origin,
            "app needs a separate origin"
        );
    }
    Ok(())
}

pub fn check_fleet(root: PathBuf, port: u16) -> Result<()> {
    let paths = ManagerPaths::user(&root.canonicalize()?);
    check_fleet_paths(&paths, port)
}

fn check_fleet_paths(paths: &ManagerPaths, port: u16) -> Result<()> {
    let (_, fleet) = configuration(paths)?;
    Vault::check(paths)?;
    owner::setup(paths.state())?;
    check_origins(&fleet, &console_url(port))?;
    let mut local = 0;
    let mut resources = 0;
    for machine in &fleet.machine {
        if let Some(file) = &machine.local {
            let ids = crate::node::policy_ids(file, &machine.id)
                .with_context(|| format!("check local policy for {}", machine.id))?;
            for app in fleet.app.iter().filter(|app| app.node == machine.id) {
                ensure!(
                    ids.contains(&app.resource),
                    "unknown resource for local app on {}",
                    machine.id
                );
            }
            local += 1;
            resources += ids.len();
        }
    }
    println!(
        "Configuration valid. Local policies: {local}. Local resources: {resources}. App bindings: {}. SSH nodes not checked: {}.",
        fleet.app.len(),
        fleet.machine.len() - local
    );
    Ok(())
}

#[test]
fn separated_offline_inventory_uses_config_and_state_without_fallback() -> Result<()> {
    let (_dir, paths) = crate::paths::split_fixture()?;
    let config = paths.config();
    let state = paths.state();
    let node = config.join("node.toml");
    let fleet = format!("[[machine]]\nid='local'\nlocal='{}'\n", node.display());
    fs::write(
        &node,
        "id='local'\n[[resource]]\nid='console'\nkind='manager'\nport=7810\n",
    )?;
    fs::write(config.join("fleet.toml"), &fleet)?;
    crate::paths::private_fixture_file(&state.join("key"), "a".repeat(64).as_bytes())?;
    fs::write(state.join("fleet.toml"), "wrong config root")?;
    fs::write(config.join("key"), "wrong state root")?;
    fs::write(config.join("enrolled-machines.json"), "wrong state root")?;
    fs::write(state.join("vault-providers.toml"), "wrong config root")?;
    check_fleet_paths(&paths, 7810)?;
    assert_eq!(configuration(&paths)?.0, "a".repeat(64));
    assert_eq!(fs::read_to_string(config.join("fleet.toml"))?, fleet);
    assert_eq!(fs::read_to_string(config.join("key"))?, "wrong state root");
    assert!(!state.join("activity.db").exists());
    assert!(!state.join("storage.db").exists());
    assert!(!state.join("vault.db").exists());
    fs::remove_file(config.join("fleet.toml"))?;
    fs::write(state.join("fleet.toml"), &fleet)?;
    assert!(check_fleet_paths(&paths, 7810).is_err());
    fs::write(config.join("fleet.toml"), &fleet)?;
    fs::remove_file(state.join("key"))?;
    fs::remove_file(config.join("key"))?;
    crate::paths::private_fixture_file(&config.join("key"), "a".repeat(64).as_bytes())?;
    assert!(configuration(&paths).is_err());
    Ok(())
}

#[test]
fn public_console_requires_a_canonical_https_origin() {
    let https = public_console("https://manager.example.com").unwrap();
    assert_eq!(console_host(&https), "manager.example.com");
    assert_eq!(
        https.origin().ascii_serialization(),
        "https://manager.example.com"
    );
    for bad in [
        "http://manager.example.com",
        "https://user@manager.example.com",
        "https://manager.example.com/path",
        "https://manager.example.com?x=1",
        "https://manager.example.com#x",
        "https://manager.example.com:443",
        "https://manager.example.com/",
        " https://manager.example.com",
    ] {
        assert!(public_console(bad).is_err(), "accepted {bad}");
    }
}

fn public_console(raw: &str) -> Result<Url> {
    let url = Url::parse(raw)?;
    anyhow::ensure!(
        url.scheme() == "https" && url.origin().ascii_serialization() == raw,
        "SOULSTEADS_MANAGER_HTTPS_ORIGIN must be a canonical HTTPS origin without a trailing slash"
    );
    Ok(url)
}

pub(crate) fn settings_console(port: u16) -> Result<Url> {
    Ok(std::env::var_os("SOULSTEADS_MANAGER_HTTPS_ORIGIN")
        .map(|s| {
            let raw = s
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("HTTPS origin is not UTF-8"))?;
            public_console(raw)
        })
        .transpose()?
        .unwrap_or_else(|| console_url(port)))
}

pub async fn serve(root: PathBuf, port: u16) -> Result<()> {
    let public = std::env::var_os("SOULSTEADS_MANAGER_HTTPS_ORIGIN")
        .map(|s| {
            let raw = s
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("HTTPS origin is not UTF-8"))?;
            public_console(raw)
        })
        .transpose()?;
    let paths = ManagerPaths::user(&root.canonicalize()?);
    let (key, fleet) = configuration(&paths)?;
    owner::setup(paths.state())?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
    let actual_port = listener.local_addr()?.port();
    let local_registration = if public.is_none() && owner::local_setup_pending(paths.state())? {
        crate::local_registration::Registration::load(paths.state(), actual_port, "manager")?
    } else {
        None
    };
    let direct_console = public.is_none();
    let console = match public {
        Some(public) => public,
        None => console_url(listener.local_addr()?.port()),
    };
    check_origins(&fleet, &console)?;
    let host = console_host(&console);
    let team = crate::identity::Service::configured(paths.state())?;
    ensure!(
        !direct_console
            || !team
                .as_ref()
                .is_some_and(|s| s.has_products() || s.google_enabled()),
        "Google or managed product sign-in requires SOULSTEADS_MANAGER_HTTPS_ORIGIN"
    );
    if let Some(service) = &team {
        service.check_product_hosts(&console)?;
    }
    let journal = crate::journal::Journal::open(paths.state())?;
    let team_routes = if team.is_some() {
        journal.enable_teams()?;
        team::routes()
    } else {
        Router::new()
    };
    let app = Arc::new(Shared {
        tailnet: Default::default(),
        factors: Engine::new(paths.state(), &console),
        team,
        csp: app_login::csp(&fleet, direct_console)?,
        direct_console,
        #[cfg(feature = "vault")]
        app_launches: Semaphore::new(2),
        journal: std::sync::Mutex::new(journal),
        storage: std::sync::Mutex::new(StorageStore::new(paths.state())),
        storage_checks: Semaphore::new(8),
        storage_nodes: (0..crate::transport::MAX_MACHINES)
            .map(|_| Semaphore::new(1))
            .collect(),
        vault: Vault::configured(&paths)?,
        #[cfg(feature = "vault")]
        vault_edits: Arc::new(Semaphore::new(1)),
        paths,
        current_fleet: std::sync::Mutex::new(Arc::new(fleet)),
        host: host.to_owned(),
        origin: console.origin().ascii_serialization(),
        auth: format!("Bearer {key}"),
        local_registration,
        local_port: actual_port,
        owner_sessions: Default::default(),
        owner_auth_pending: Arc::new(Semaphore::new(1)),
        owner_auth_last: Default::default(),
        readers: Semaphore::new(2),
        container_readers: Semaphore::new(2),
        discovery_readers: Semaphore::new(2),
        install_readers: Arc::new(Semaphore::new(2)),
        native_reviews: std::sync::Mutex::new(std::collections::HashMap::new()),
        activation_reviews: std::sync::Mutex::new(std::collections::HashMap::new()),
        product_reviews: std::sync::Mutex::new(std::collections::HashMap::new()),
        storage_reviews: crate::config_reviews::Reviews::default(),
        backup: skillstore_backup::BackupState::new(),
        plugin_reviews: hermes_skillstore_plugin::Reviews::default(),
    });
    #[cfg(feature = "vault")]
    {
        let app = Arc::downgrade(&app);
        tokio::spawn(async move {
            let mut timer = tokio::time::interval(std::time::Duration::from_secs(1));
            loop {
                timer.tick().await;
                let Some(app) = app.upgrade() else { break };
                app.vault.expire();
            }
        });
    }
    let vault_api = Router::new()
        .route("/api/vault", get(vault_status).post(vault_edit))
        .layer(DefaultBodyLimit::max(100 * 1024));
    #[cfg(feature = "vault")]
    let enrollment_api = Router::new()
        .route("/api/machine-enrollments", post(enroll_machine))
        .layer(DefaultBodyLimit::max(8192));
    #[cfg(not(feature = "vault"))]
    let enrollment_api = Router::new();
    let owner_api = Router::new()
        .route("/api/owner", get(owner_status))
        .route("/api/owner/setup", post(owner_setup))
        .route("/api/owner/login", post(owner_login))
        .route(
            "/api/owner/mfa-policy",
            get(mfa_policy)
                .post(change_mfa_policy)
                .layer(DefaultBodyLimit::max(96 * 1024)),
        )
        .route(
            "/api/owner/verify",
            post(owner_verify).layer(DefaultBodyLimit::max(32 * 1024)),
        )
        .route(
            "/api/owner/factors",
            post(owner_factors).layer(DefaultBodyLimit::max(32 * 1024)),
        )
        .route("/api/owner/change", post(owner_change))
        .route("/api/owner/legacy-login", post(legacy_login))
        .route("/api/owner/logout", post(owner_logout))
        .layer(DefaultBodyLimit::max(4096));
    let router = Router::new()
        .route(
            "/request-id.js",
            get(|| async {
                (
                    [("content-type", "text/javascript; charset=utf-8")],
                    include_str!("../web/request-id.js"),
                )
            }),
        )
        .route("/api/tailnet", post(tailnet))
        .route(
            "/tailnet.js",
            get(|| async {
                (
                    [("content-type", "text/javascript; charset=utf-8")],
                    include_str!("../web/tailnet.js"),
                )
            }),
        )
        .route(
            "/factors.js",
            get(|| async {
                (
                    [("content-type", "text/javascript; charset=utf-8")],
                    include_str!("../web/factors.js"),
                )
            }),
        )
        .route(
            "/local-setup.js",
            get(|| async {
                (
                    [("content-type", "text/javascript; charset=utf-8")],
                    include_str!("../web/local-setup.js"),
                )
            }),
        )
        .route(
            crate::local_registration::PATH,
            post(open_setup).layer(DefaultBodyLimit::max(4096)),
        )
        .merge(owner_api)
        .merge(team_routes)
        .route(
            "/",
            get(|| async { axum::response::Html(include_str!("../web/index.html")) }),
        )
        .route(
            "/setup.js",
            get(|| async {
                (
                    [("content-type", "text/javascript; charset=utf-8")],
                    include_str!("../web/setup.js"),
                )
            }),
        )
        .route(
            "/settings-guided.js",
            get(|| async {
                (
                    [("content-type", "text/javascript; charset=utf-8")],
                    include_str!("../web/settings-guided.js"),
                )
            }),
        )
        .route(
            "/settings.js",
            get(|| async {
                (
                    [("content-type", "text/javascript; charset=utf-8")],
                    include_str!("../web/settings.js"),
                )
            }),
        )
        .route(
            "/software.js",
            get(|| async {
                (
                    [("content-type", "text/javascript; charset=utf-8")],
                    include_str!("../web/software.js"),
                )
            }),
        )
        .route(
            "/config-storage.js",
            get(|| async {
                (
                    [("content-type", "text/javascript; charset=utf-8")],
                    include_str!("../vendor/soulsteads-platform/config-storage.js"),
                )
            }),
        )
        .route(
            "/config-storage.css",
            get(|| async {
                (
                    [("content-type", "text/css; charset=utf-8")],
                    include_str!("../vendor/soulsteads-platform/config-storage.css"),
                )
            }),
        )
        .route(
            "/product-settings.js",
            get(|| async {
                (
                    [("content-type", "text/javascript; charset=utf-8")],
                    include_str!("../web/product-settings.js"),
                )
            }),
        )
        .route(
            "/manager.js",
            get(|| async {
                (
                    [("content-type", "text/javascript; charset=utf-8")],
                    include_str!("../web/manager.js"),
                )
            }),
        )
        .route(
            "/style.css",
            get(|| async {
                (
                    [("content-type", "text/css; charset=utf-8")],
                    include_str!("../web/style.css"),
                )
            }),
        )
        .route(
            "/storage.js",
            get(|| async {
                (
                    [("content-type", "text/javascript; charset=utf-8")],
                    include_str!("../web/storage.js"),
                )
            }),
        )
        .route(
            "/storage.css",
            get(|| async {
                (
                    [("content-type", "text/css; charset=utf-8")],
                    include_str!("../web/storage.css"),
                )
            }),
        )
        .route(
            "/vault.js",
            get(|| async {
                (
                    [("content-type", "text/javascript; charset=utf-8")],
                    include_str!("../web/vault.js"),
                )
            }),
        )
        .route(
            "/vault.css",
            get(|| async {
                (
                    [("content-type", "text/css; charset=utf-8")],
                    include_str!("../web/vault.css"),
                )
            }),
        )
        .route(
            "/vault-provider.js",
            get(|| async {
                (
                    [("content-type", "text/javascript; charset=utf-8")],
                    include_str!("../web/vault-provider.js"),
                )
            }),
        )
        .route(
            "/vault-provider.css",
            get(|| async {
                (
                    [("content-type", "text/css; charset=utf-8")],
                    include_str!("../web/vault-provider.css"),
                )
            }),
        )
        .route(
            "/skillstore-backup.js",
            get(|| async {
                (
                    [("content-type", "text/javascript; charset=utf-8")],
                    include_str!("../web/skillstore-backup.js"),
                )
            }),
        )
        .route(
            "/skillstore-backup.css",
            get(|| async {
                (
                    [("content-type", "text/css; charset=utf-8")],
                    include_str!("../web/skillstore-backup.css"),
                )
            }),
        )
        .route(
            "/mark.svg",
            get(|| async {
                (
                    [("content-type", "image/svg+xml")],
                    include_str!("../web/mark.svg"),
                )
            }),
        )
        .route(
            "/api/settings",
            get(settings_list)
                .post(settings_save)
                .layer(DefaultBodyLimit::max(1100 * 1024)),
        )
        .route("/api/settings/port/{port}", get(settings_port_plan))
        .route("/api/settings/component", post(settings_component))
        .route(
            "/api/settings/docker/{node}",
            post(docker_settings::configure),
        )
        .route("/api/settings/application", post(settings_application))
        .route("/api/settings/{name}", get(settings_get))
        .route("/api/remote-install-audit", get(remote_install_audit))
        .route(
            "/api/messaging-activation-audit",
            get(messaging_activation_audit),
        )
        .route(
            "/api/messaging-activation/{node}",
            get(messaging_activation_status),
        )
        .route(
            "/api/messaging-activation/{node}/preview",
            post(messaging_activation_preview),
        )
        .route(
            "/api/messaging-activation/{node}/confirm",
            post(messaging_activation_confirm),
        )
        .route(
            "/api/remote-node-plan",
            post(remote_node_plan).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/api/widgets",
            post(widgets::exchange).layer(DefaultBodyLimit::max(32768)),
        )
        .route(
            "/dashboard.js",
            get(|| async {
                (
                    [("content-type", "text/javascript; charset=utf-8")],
                    include_str!("../web/dashboard.js"),
                )
            }),
        )
        .route(
            "/dashboard.css",
            get(|| async {
                (
                    [("content-type", "text/css; charset=utf-8")],
                    include_str!("../web/dashboard.css"),
                )
            }),
        )
        .route("/api/apps", get(app_login::list))
        .route("/api/app-login/{node}/{resource}", post(app_login::issue))
        .route("/api/fleet", get(inventory))
        .route("/api/storage", get(storage::overview))
        .route("/api/storage/{node}", axum::routing::post(storage::check))
        .route(
            "/api/storage/{node}/{volume}/history",
            get(storage::history),
        )
        .route("/api/hermes/{node}", get(discover_hermes))
        .route(
            "/api/hermes-plugins/{node}/{resource}",
            get(list_hermes_plugins).post(disable_hermes_plugin),
        )
        .route("/api/hermes/{node}/{root}/{profile}", get(review_hermes))
        .route(
            "/api/skillstore-install/{node}",
            get(install_status).post(install_confirm),
        )
        .route(
            "/api/skillstore-install/{node}/preview",
            get(install_preview),
        )
        .route("/api/skillstore-install/{node}/latest", get(install_latest))
        .route(
            "/api/skillstore-install/{node}/receipts/{ticket}",
            get(install_readback),
        )
        .route(
            "/api/messaging-install/{node}",
            get(messaging_install_status),
        )
        .route(
            "/api/messaging-install/{node}/preview",
            post(messaging_install_preview),
        )
        .route(
            "/api/messaging-install/{node}/confirm",
            post(messaging_install_confirm),
        )
        .route(
            "/api/messaging-install/{node}/reconcile",
            post(messaging_install_reconcile),
        )
        .route(
            "/api/messaging-install/{node}/cancel",
            post(messaging_install_cancel),
        )
        .route(
            "/api/native-install/{node}/{product}",
            get(native_install_status),
        )
        .route(
            "/api/native-install/{node}/{product}/preview",
            post(native_install_preview),
        )
        .route(
            "/api/native-install/{node}/{product}/confirm",
            post(native_install_confirm),
        )
        .route(
            "/api/native-install/{node}/{product}/reconcile",
            post(native_install_reconcile),
        )
        .route(
            "/api/native-install/{node}/{product}/cancel",
            post(native_install_cancel),
        )
        .route("/api/act", axum::routing::post(act))
        .route("/api/history", get(history))
        .merge(vault_api)
        .merge(enrollment_api)
        .merge(product_config::routes())
        .merge(product_storage::routes())
        .merge(containers::routes())
        .merge(skillstore_backup::routes())
        .merge(hermes_skillstore_plugin::routes())
        .layer(DefaultBodyLimit::max(4096))
        .layer(middleware::from_fn_with_state(Server(app.clone()), gate))
        .with_state(Server(app.clone()));
    if direct_console {
        app.tailnet
            .watch(app.paths.state().to_owned(), actual_port, router.clone());
    }
    if app
        .team
        .as_ref()
        .is_some_and(|service| service.has_readers())
    {
        let manager = Arc::downgrade(&app);
        tokio::spawn(async move {
            let mut ticks = tokio::time::interval(std::time::Duration::from_secs(60));
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticks.tick().await;
                let Some(app) = manager.upgrade() else { break };
                if matches!(owner::setup(app.paths.state()), Ok(owner::Setup::Account))
                    && let Some(service) = &app.team
                    && service.sync_groups(&app.fleet_snapshot()).await.is_err()
                {
                    eprintln!("Directory refresh failed. Check team access and group readers.");
                }
            }
        });
    }
    println!("http://{host}");
    axum::serve(listener, router).await?;
    Ok(())
}

#[cfg(feature = "vault")]
async fn enroll_machine(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    Json(mut entry): Json<crate::enrollment::Enrollment>,
) -> Result<(Code, Json<Value>), Code> {
    let token = session.0.ok_or(Code::LOCKED)?;
    if !app.vault.session_active(token) {
        return Err(Code::LOCKED);
    }
    entry.normalize();
    entry.validate().map_err(|_| Code::BAD_REQUEST)?;
    let id = entry.id.clone();
    let host = entry.target.host.clone();
    let permit = app
        .vault_edits
        .clone()
        .try_acquire_owned()
        .map_err(|_| Code::TOO_MANY_REQUESTS)?;
    let ready = tokio::task::spawn_blocking(move || {
        let _keep_slot = permit;
        if !app.vault.session_active(token) {
            return Err(Code::LOCKED);
        }
        // Rebase on the latest snapshot under the Vault edit permit. Publish
        // only this reviewed entry, never unrelated edits to fleet.toml.
        let mut next = app.fleet_snapshot();
        if Arc::make_mut(&mut next).add_enrollment(&entry).is_err()
            || !crate::enrollment::save(&app.paths, entry).map_err(storage_error)?
        {
            return Ok(false);
        }
        *app.current_fleet.lock().unwrap_or_else(|e| e.into_inner()) = next;
        Ok(true)
    })
    .await
    .map_err(storage_error)??;
    if !ready {
        return Err(Code::CONFLICT);
    }
    Ok((
        Code::CREATED,
        Json(json!({
            "id": id, "hostname": host, "status": "saved"
        })),
    ))
}

#[cfg(feature = "vault")]
fn vault_error(error: vault::Error) -> Code {
    match error {
        vault::Error::Invalid => Code::BAD_REQUEST,
        vault::Error::Rejected => Code::UNPROCESSABLE_ENTITY,
        vault::Error::Conflict => Code::CONFLICT,
        vault::Error::Missing => Code::NOT_FOUND,
        vault::Error::Locked => Code::LOCKED,
        vault::Error::Fault => Code::INTERNAL_SERVER_ERROR,
        vault::Error::ProviderUnavailable => Code::SERVICE_UNAVAILABLE,
        vault::Error::ProviderPolicy => Code::FORBIDDEN,
        vault::Error::ProviderAbsent | vault::Error::ProviderRevoked { .. } => Code::NOT_FOUND,
    }
}

async fn vault_status(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
) -> Result<Json<vault::Snapshot>, Code> {
    #[cfg(feature = "vault")]
    return app
        .vault
        .snapshot(session.0, &app.fleet)
        .map(Json)
        .map_err(vault_error);
    #[cfg(not(feature = "vault"))]
    Ok(Json(app.vault.snapshot(session.0, &app.fleet)))
}

#[cfg(feature = "vault")]
async fn vault_edit(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    Extension(session): Extension<VaultSession>,
    request: Result<Json<vault::Command>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<vault::Snapshot>, Response> {
    let Json(request) = request.map_err(|rejection| rejection.status().into_response())?;
    if matches!(request, vault::Command::Lock {}) {
        return app
            .vault
            .execute(session.0, request, &app.fleet)
            .map(Json)
            .map_err(vault_edit_error);
    }
    let permit = app
        .vault_edits
        .clone()
        .try_acquire_owned()
        .map_err(|_| Code::TOO_MANY_REQUESTS.into_response())?;
    if let vault::Command::PrepareHost {
        machine,
        revision,
        credential_revision,
        host_fingerprint,
        setup_key,
        packages,
        workboard_service,
        docker,
    } = request
    {
        let _permit = permit;
        native_owner(&app, &headers).map_err(IntoResponse::into_response)?;
        let host = app
            .fleet
            .machine
            .iter()
            .find(|m| m.id == machine)
            .ok_or_else(|| Code::BAD_REQUEST.into_response())?;
        let target = host
            .vault_ssh
            .as_ref()
            .filter(|t| {
                t.user != "root" && t.parsed_host_fingerprint().as_ref() == Some(&host_fingerprint)
            })
            .ok_or_else(|| Code::BAD_REQUEST.into_response())?;
        let worker = app.clone();
        let node = machine.clone();
        let pin = target.clone();
        let (lease, public) = tokio::task::spawn_blocking(move || {
            worker.vault.setup_lease(
                session.0,
                &node,
                &pin,
                revision,
                credential_revision,
                setup_key,
            )
        })
        .await
        .map_err(|_| Code::INTERNAL_SERVER_ERROR.into_response())?
        .map_err(vault_edit_error)?;
        let expected: Vec<_> = packages
            .iter()
            .copied()
            .filter(|p| crate::host_setup::observe_binary(*p))
            .map(|p| serde_json::json!(p))
            .collect();
        let mut revoked = lease.revoke.clone();
        let owner_active = || native_owner(&app, &headers).is_ok();
        let bundle = while_host_setup_owner(owner_active, async {
            tokio::select! {
                _ = revoked.changed() => Err(Code::LOCKED),
                prepared = crate::host_setup::Bundle::prepare(&machine, public, packages, workboard_service, docker) =>
                    prepared.map_err(|_| Code::FAILED_DEPENDENCY),
            }
        })
        .await
        .map_err(IntoResponse::into_response)?
        .map_err(IntoResponse::into_response)?;
        // Once dispatch begins, cancellation cannot promise remote rollback.
        while_host_setup_owner(
            owner_active,
            vault::prepare_host(app.paths.state(), &machine, target, lease, bundle),
        )
        .await
        .map_err(|_| Code::BAD_GATEWAY.into_response())?
        .map_err(|_| Code::BAD_GATEWAY.into_response())?;
        let reply = while_host_setup_owner(
            owner_active,
            host.call(
                &app.paths,
                app.access(session),
                NodeRequest::Inventory {
                    node: machine.clone(),
                },
            ),
        )
        .await
        .map_err(|_| Code::GATEWAY_TIMEOUT.into_response())?
        .map_err(|_| Code::GATEWAY_TIMEOUT.into_response())?;
        if reply.resources.len() != expected.len()
            || !reply.resources.iter().all(|r| {
                r.actions.is_empty()
                    && r.unit.as_deref()
                        == (workboard_service && r.id == "workboard")
                            .then_some(crate::host_setup::WORKBOARD_UNIT)
                    && expected
                        .iter()
                        .any(|name| name == &r.id && name == &serde_json::json!(r.kind))
            })
        {
            return Err(Code::GATEWAY_TIMEOUT.into_response());
        }
        return app
            .vault
            .snapshot(session.0, &app.fleet)
            .map(Json)
            .map_err(vault_edit_error);
    }
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        app.vault
            .execute(session.0, request, &app.fleet)
            .map(Json)
            .map_err(vault_edit_error)
    })
    .await
    .map_err(|_| Code::INTERNAL_SERVER_ERROR.into_response())?
}

#[cfg(feature = "vault")]
fn vault_edit_error(error: vault::Error) -> Response {
    if let vault::Error::ProviderRevoked { id, machines } = error {
        let mut response = Code::NOT_FOUND.into_response();
        response.headers_mut().insert(
            "x-manager-vault-revoked-import",
            axum::http::HeaderValue::from_str(&id.to_string()).expect("UUID header"),
        );
        if !machines.is_empty()
            && machines.iter().all(|machine| crate::node::valid(machine))
            && let Ok(value) = axum::http::HeaderValue::from_str(&machines.join(","))
        {
            response
                .headers_mut()
                .insert("x-manager-vault-affected-machines", value);
        }
        return response;
    }
    vault_error(error).into_response()
}

#[cfg(not(feature = "vault"))]
async fn vault_edit() -> Code {
    Code::SERVICE_UNAVAILABLE
}
fn storage_error<T>(_: T) -> Code {
    Code::INTERNAL_SERVER_ERROR
}

fn vault_ssh_error(refusal: SshRefusal) -> Code {
    match refusal {
        #[cfg(not(feature = "vault"))]
        SshRefusal::Disabled => Code::SERVICE_UNAVAILABLE,
        #[cfg(feature = "vault")]
        SshRefusal::Locked | SshRefusal::Cancelled => Code::LOCKED,
        #[cfg(feature = "vault")]
        SshRefusal::Unapproved => Code::FORBIDDEN,
        #[cfg(feature = "vault")]
        SshRefusal::Unavailable => Code::SERVICE_UNAVAILABLE,
    }
}

fn node_error(error: anyhow::Error) -> Code {
    error
        .downcast::<SshRefusal>()
        .map(vault_ssh_error)
        .unwrap_or(Code::SERVICE_UNAVAILABLE)
}

fn discard_undispatched(app: &App, ticket: uuid::Uuid, error: &anyhow::Error) -> Result<(), Code> {
    if let Some(refusal) = error
        .downcast_ref::<SshRefusal>()
        .filter(|reason| reason.before_dispatch())
    {
        app.journal
            .lock()
            .map_err(storage_error)?
            .cancel_before_dispatch(ticket)
            .map_err(storage_error)?;
        return Err(vault_ssh_error(*refusal));
    }
    Ok(())
}
async fn history(State(app): State<App>) -> Result<Json<Vec<Value>>, Code> {
    Ok(Json(
        app.journal
            .lock()
            .map_err(storage_error)?
            .history()
            .map_err(storage_error)?,
    ))
}
async fn act(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    Json(i): Json<crate::journal::Intent>,
) -> Result<Json<Value>, Code> {
    if !crate::node::valid(&i.id)
        || i.revision.len() != 64
        || !i.revision.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return Err(Code::BAD_REQUEST);
    }
    let index = app
        .fleet
        .machine
        .iter()
        .position(|m| m.id == i.node)
        .ok_or(Code::NOT_FOUND)?;
    app.fleet.machine[index]
        .admit_effect(app.access(session))
        .map_err(vault_ssh_error)?;
    if !app
        .journal
        .lock()
        .map_err(storage_error)?
        .begin(&i)
        .map_err(storage_error)?
    {
        return Err(Code::CONFLICT);
    }
    // Once admitted, finish recording the outcome even if the browser disconnects.
    tokio::spawn(async move {
        let m = &app.fleet.machine[index];
        let result = m
            .call(
                &app.paths,
                app.access(session),
                NodeRequest::Act {
                    node: i.node,
                    id: i.id,
                    revision: i.revision,
                    action: i.action,
                },
            )
            .await;
        let outcome = match result {
            Ok(reply) => reply.outcome.unwrap_or(crate::node::Outcome::Unknown),
            Err(error) => {
                discard_undispatched(&app, i.ticket, &error)?;
                crate::node::Outcome::Unknown
            }
        };
        app.journal
            .lock()
            .map_err(storage_error)?
            .finish(i.ticket, &json!(outcome))
            .map_err(storage_error)?;
        Ok(Json(json!({"ticket":i.ticket,"outcome":outcome})))
    })
    .await
    .map_err(storage_error)?
}

#[test]
fn console_host_matches_browser_serialization() {
    for (port, host, origin) in [
        (80, "127.0.0.1", "http://127.0.0.1"),
        (7810, "127.0.0.1:7810", "http://127.0.0.1:7810"),
    ] {
        let console = console_url(port);
        assert_eq!(console_host(&console), host);
        assert_eq!(console.origin().ascii_serialization(), origin);
    }
}
