mod app_login;
mod containers;
mod hermes_skillstore_plugin;
mod skillstore_backup;
use crate::{
    disk::{MachineReport, Sample, Store as StorageStore},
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

struct Manager {
    paths: ManagerPaths,
    fleet: Fleet,
    host: String,
    origin: String,
    auth: String,
    csp: axum::http::HeaderValue,
    direct_console: bool,
    #[cfg(feature = "vault")]
    app_launches: Semaphore,
    owner_sessions: std::sync::Mutex<owner::Sessions>,
    owner_auth_pending: Arc<Semaphore>,
    owner_auth_last: std::sync::Mutex<Option<std::time::Instant>>,
    readers: Semaphore,
    container_readers: Semaphore,
    discovery_readers: Semaphore,
    install_readers: Arc<Semaphore>,
    native_reviews: std::sync::Mutex<std::collections::HashMap<uuid::Uuid, PendingNativeReview>>,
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

enum NativeReview {
    Local(crate::node::NativeReview),
    WorkboardSsh {
        revision: String,
        vault_session: Option<uuid::Uuid>,
        install_directory: String,
    },
}

enum NativeTarget<'a> {
    Local(PathBuf),
    WorkboardSsh(&'a Machine),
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

fn native_owner(app: &App, headers: &axum::http::HeaderMap) -> Result<String, Code> {
    let token = owner_token(headers).ok_or(Code::UNAUTHORIZED)?;
    let setup = owner::setup(app.paths.state()).map_err(storage_error)?;
    if !session_active(app, token, setup) {
        return Err(Code::UNAUTHORIZED);
    }
    Ok(token.to_owned())
}

fn native_owner_hash(token: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(token.as_bytes()))
}

fn native_target<'a>(
    app: &'a App,
    node: &str,
    product: NativeProduct,
) -> Result<NativeTarget<'a>, Code> {
    let machine = app
        .fleet
        .machine
        .iter()
        .find(|m| m.id == node)
        .ok_or(Code::NOT_FOUND)?;
    if machine.ssh.is_some() || machine.vault_ssh.is_some() {
        return if product == NativeProduct::Workboard {
            Ok(NativeTarget::WorkboardSsh(machine))
        } else {
            Err(Code::FORBIDDEN)
        };
    }
    machine
        .local
        .clone()
        .map(NativeTarget::Local)
        .ok_or(Code::FORBIDDEN)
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
        NativeTarget::WorkboardSsh(machine) => {
            let _permit = permit;
            let result = machine
                .workboard_install(&app.paths, app.access(session), WorkboardOperation::Preview)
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
                NativeReview::WorkboardSsh {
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
    if let NativeReview::WorkboardSsh {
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
        if let (
            NativeTarget::WorkboardSsh(machine),
            NativeReview::WorkboardSsh { vault_session, .. },
        ) = (&target, &expected.review)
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
            NativeTarget::WorkboardSsh(_),
            NativeReview::WorkboardSsh {
                revision,
                install_directory,
                ..
            },
        ) => {
            // Finish one bounded dispatch even if the browser disconnects.
            let outcome = tokio::spawn(async move {
                let _permit = permit;
                if verify_owner(&app).is_err() {
                    return "unconfirmed";
                }
                let Ok(NativeTarget::WorkboardSsh(machine)) = native_target(&app, &node, product)
                else {
                    return "unconfirmed";
                };
                if matches!(
                    machine
                        .workboard_install(
                            &app.paths,
                            app.access(session),
                            WorkboardOperation::Confirm {
                                revision: revision.clone()
                            }
                        )
                        .await,
                    Ok(WorkboardOutcome::Installed { .. })
                ) {
                    return "installed";
                }
                // Never repeat a mutation or use another grant's current status
                // to infer this result. Check only the original target binding.
                if verify_owner(&app).is_ok()
                    && matches!(
                        machine
                            .workboard_install(
                                &app.paths,
                                app.access(session),
                                WorkboardOperation::Reconcile { revision }
                            )
                            .await,
                        Ok(WorkboardOutcome::Reconciled { .. })
                    )
                {
                    return "receipt_matches";
                }
                "unconfirmed"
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
        NativeTarget::WorkboardSsh(machine) => {
            let _permit = permit;
            match machine
                .workboard_install(&app.paths, app.access(session), WorkboardOperation::Status)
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
async fn owner_status(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Value>, Code> {
    let setup = owner::setup(app.paths.state()).map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    let mut result = json!({"mode": setup});
    if let Some(token) = owner_token(&headers) {
        result["session_active"] = json!(session_active(&app, token, setup));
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
    let proof = headers
        .get("authorization")
        .and_then(|header| header.to_str().ok())
        .and_then(|header| header.strip_prefix("Bearer "))
        .filter(|proof| proof.len() <= 128)
        .unwrap_or_default()
        .to_owned();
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
    Json(credentials): Json<OwnerLogin>,
) -> Result<Json<Value>, Code> {
    let slot = owner_auth_slot(&app, true)?;
    let root = app.paths.state().to_path_buf();
    let valid = tokio::task::spawn_blocking(move || {
        let _keep_slot = slot;
        owner::verify(&root, &credentials.username, &credentials.password)
    })
    .await
    .map_err(|_| Code::SERVICE_UNAVAILABLE)?
    .map_err(|_| Code::SERVICE_UNAVAILABLE)?;
    if !valid {
        return Err(Code::UNAUTHORIZED);
    }
    issue_session(&app, owner::Setup::Account)
}

async fn legacy_login(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
) -> Result<Json<Value>, Code> {
    if !legacy_bearer(&app, &headers) {
        return Err(Code::UNAUTHORIZED);
    }
    if owner::setup(app.paths.state()).map_err(|_| Code::SERVICE_UNAVAILABLE)?
        != owner::Setup::Legacy
    {
        return Err(Code::CONFLICT);
    }
    issue_session(&app, owner::Setup::Legacy)
}

fn issue_session(app: &App, mode: owner::Setup) -> Result<Json<Value>, Code> {
    let token = app
        .owner_sessions
        .lock()
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?
        .issue(mode);
    Ok(Json(json!({"session": token})))
}

fn session_active(app: &App, token: &str, mode: owner::Setup) -> bool {
    app.owner_sessions
        .lock()
        .is_ok_and(|sessions| sessions.active(token, mode))
}

async fn owner_logout(State(app): State<App>, headers: axum::http::HeaderMap) -> Code {
    if let Some(token) = owner_token(&headers)
        && let Ok(mut sessions) = app.owner_sessions.lock()
    {
        sessions.revoke(token);
    }
    Code::NO_CONTENT
}

fn owner_token(headers: &axum::http::HeaderMap) -> Option<&str> {
    headers
        .get("authorization")?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .filter(|token| token.starts_with(owner::SESSION_PREFIX))
}

fn legacy_bearer(app: &App, headers: &axum::http::HeaderMap) -> bool {
    headers
        .get("authorization")
        .is_some_and(|v| bool::from(app.auth.as_bytes().ct_eq(v.as_bytes())))
}

async fn gate(State(app): State<App>, mut req: Request, next: Next) -> Response {
    let h = req.headers();
    let same_origin = h.get("origin").is_some_and(|v| v == app.origin.as_str());
    let path = req.uri().path();
    let owner_public = matches!(
        (req.method().as_str(), path),
        ("GET", "/api/owner")
            | (
                "POST",
                "/api/owner/setup" | "/api/owner/login" | "/api/owner/legacy-login"
            )
    );
    let owner_session = owner_token(h).is_some_and(|token| {
        owner::setup(app.paths.state()).is_ok_and(|mode| session_active(&app, token, mode))
    });
    let protected_write = !matches!(req.method().as_str(), "GET" | "HEAD")
        && (owner_session
            || path.starts_with("/api/owner/")
            || path == "/api/vault"
            || path.starts_with("/api/skillstore-backup/")
            || path.starts_with("/api/messaging-install/")
            || path.starts_with("/api/native-install/")
            || path.starts_with("/api/containers/")
            || path.starts_with("/api/app-login/")
            || path == "/api/machine-enrollments");
    // Fetch metadata identifies browser requests without changing the existing
    // Origin requirement for trusted host-key API callers.
    let browser = h.contains_key("sec-fetch-site");
    let legacy_allowed = legacy_bearer(&app, h)
        && (!browser || matches!(owner::setup(app.paths.state()), Ok(owner::Setup::Legacy)));

    let mut session = None;
    let mut res = if h.get("host").is_none_or(|v| v != app.host.as_str())
        || ((h.contains_key("origin") || protected_write) && !same_origin)
    {
        Code::FORBIDDEN.into_response()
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
async fn storage_overview(State(app): State<App>) -> Result<Json<Vec<MachineReport>>, Code> {
    let mut store = app.storage.lock().map_err(storage_error)?;
    app.fleet
        .machine
        .iter()
        .map(|machine| store.report(machine))
        .collect::<Result<_>>()
        .map(Json)
        .map_err(storage_error)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StorageCheck {}

async fn storage_check(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    axum::extract::Path(node): axum::extract::Path<String>,
    Json(StorageCheck {}): Json<StorageCheck>,
) -> Result<Json<MachineReport>, Response> {
    let (index, machine) = app
        .fleet
        .machine
        .iter()
        .enumerate()
        .find(|(_, machine)| machine.id == node)
        .ok_or_else(|| Code::NOT_FOUND.into_response())?;
    let access = app.access(session);
    machine.admit_effect(access).map_err(storage_vault_denial)?;
    let _machine = app.storage_nodes[index]
        .try_acquire()
        .map_err(|_| Code::TOO_MANY_REQUESTS.into_response())?;
    let _permit = app
        .storage_checks
        .try_acquire()
        .map_err(|_| Code::TOO_MANY_REQUESTS.into_response())?;
    let reply = match machine.storage(&app.paths, access).await {
        Ok(reply) => Some(reply),
        Err(error) => {
            if let Some(refusal) = error.downcast_ref::<SshRefusal>() {
                return Err(storage_vault_denial(*refusal));
            }
            None
        }
    };
    let unavailable = || Code::INTERNAL_SERVER_ERROR.into_response();
    let mut store = app.storage.lock().map_err(|_| unavailable())?;
    store
        .record(&node, reply, &app.fleet)
        .map_err(|_| unavailable())?;
    Ok(Json(store.report(machine).map_err(|_| unavailable())?))
}

fn storage_vault_denial(refusal: SshRefusal) -> Response {
    let mut response = vault_ssh_error(refusal).into_response();
    response.headers_mut().insert(
        "x-manager-vault-ssh",
        axum::http::HeaderValue::from_static("unavailable"),
    );
    response
}

async fn storage_history(
    State(app): State<App>,
    axum::extract::Path((node, volume)): axum::extract::Path<(String, String)>,
) -> Result<Json<Vec<Sample>>, Code> {
    if !app.fleet.machine.iter().any(|machine| machine.id == node) || !crate::node::valid(&volume) {
        return Err(Code::NOT_FOUND);
    }
    app.storage
        .lock()
        .map_err(storage_error)?
        .history(&node, &volume)
        .map_err(storage_error)?
        .map(Json)
        .ok_or(Code::NOT_FOUND)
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
    let direct_console = public.is_none();
    let console = match public {
        Some(public) => public,
        None => console_url(listener.local_addr()?.port()),
    };
    check_origins(&fleet, &console)?;
    let host = console_host(&console);
    let app = Arc::new(Manager {
        csp: app_login::csp(&fleet, direct_console)?,
        direct_console,
        #[cfg(feature = "vault")]
        app_launches: Semaphore::new(2),
        journal: std::sync::Mutex::new(crate::journal::Journal::open(paths.state())?),
        storage: std::sync::Mutex::new(StorageStore::new(paths.state())),
        storage_checks: Semaphore::new(8),
        storage_nodes: fleet.machine.iter().map(|_| Semaphore::new(1)).collect(),
        vault: Vault::configured(&paths)?,
        #[cfg(feature = "vault")]
        vault_edits: Arc::new(Semaphore::new(1)),
        paths,
        fleet,
        host: host.to_owned(),
        origin: console.origin().ascii_serialization(),
        auth: format!("Bearer {key}"),
        owner_sessions: Default::default(),
        owner_auth_pending: Arc::new(Semaphore::new(1)),
        owner_auth_last: Default::default(),
        readers: Semaphore::new(2),
        container_readers: Semaphore::new(2),
        discovery_readers: Semaphore::new(2),
        install_readers: Arc::new(Semaphore::new(2)),
        native_reviews: std::sync::Mutex::new(std::collections::HashMap::new()),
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
        .route("/api/owner/legacy-login", post(legacy_login))
        .route("/api/owner/logout", post(owner_logout))
        .layer(DefaultBodyLimit::max(4096));
    let router = Router::new()
        .merge(owner_api)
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
            "/software.js",
            get(|| async {
                (
                    [("content-type", "text/javascript; charset=utf-8")],
                    include_str!("../web/software.js"),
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
        .route("/api/apps", get(app_login::list))
        .route("/api/app-login/{node}/{resource}", post(app_login::issue))
        .route("/api/fleet", get(inventory))
        .route("/api/storage", get(storage_overview))
        .route("/api/storage/{node}", axum::routing::post(storage_check))
        .route("/api/storage/{node}/{volume}/history", get(storage_history))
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
            "/api/native-install/{node}/{product}/cancel",
            post(native_install_cancel),
        )
        .route("/api/act", axum::routing::post(act))
        .route("/api/history", get(history))
        .merge(vault_api)
        .merge(enrollment_api)
        .merge(containers::routes())
        .merge(skillstore_backup::routes())
        .merge(hermes_skillstore_plugin::routes())
        .layer(DefaultBodyLimit::max(4096))
        .layer(middleware::from_fn_with_state(app.clone(), gate))
        .with_state(app);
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
        crate::enrollment::save(&app.paths, entry).map_err(storage_error)
    })
    .await
    .map_err(storage_error)??;
    if !ready {
        return Err(Code::CONFLICT);
    }
    Ok((
        Code::CREATED,
        Json(json!({
            "id": id, "hostname": host, "status": "restart_required"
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
