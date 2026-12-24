use super::{App, Code, Fleet, VaultSession};
use axum::{
    Extension, Json,
    extract::{Path, State},
};
use serde_json::{Value, json};

pub(super) fn csp(
    fleet: &Fleet,
    loopback_console: bool,
) -> anyhow::Result<axum::http::HeaderValue> {
    let policy = "default-src 'self'; frame-src https: http://127.0.0.1:* http://localhost:*; frame-ancestors 'none'; object-src 'none'; base-uri 'none'; form-action 'none'; connect-src 'self'".to_owned();
    #[cfg(not(feature = "vault"))]
    let _ = (fleet, loopback_console);
    #[cfg(feature = "vault")]
    let policy = {
        let mut policy = policy;
        let ports: std::collections::BTreeSet<_> = fleet
            .app
            .iter()
            .filter_map(|app| app.launch(loopback_console).map(|(_, _, _, port)| port))
            .collect();
        for port in ports {
            policy.push_str(&format!(" http://127.0.0.1:{port}"));
        }
        policy
    };
    Ok(policy.parse()?)
}

pub(super) async fn list(State(app): State<App>) -> Json<Value> {
    Json(json!(
        app.fleet
            .app
            .iter()
            .map(|binding| {
                let item = json!(binding);
                #[cfg(feature = "vault")]
                if let Some((product, _, _, _)) = binding.launch(app.loopback_console) {
                    let mut item = item;
                    item["vault_login"] = json!(true);
                    item["vault_login_path"] = json!(product.redeem_path());
                    item["vault_login_product"] = json!(product);
                    return item;
                }
                item
            })
            .collect::<Vec<_>>()
    ))
}

#[cfg(feature = "vault")]
pub(super) fn describe_vault(
    mut snapshot: crate::vault::Snapshot,
    fleet: &Fleet,
    loopback_console: bool,
) -> crate::vault::Snapshot {
    use crate::vault::{DashboardSignIn, Kind, Status};
    if !matches!(snapshot.status, Status::Unlocked) {
        return snapshot;
    }
    snapshot.dashboard_sign_ins = fleet
        .app
        .iter()
        .map(|binding| {
            let (state, credential_label) = match binding.launch_fields() {
                None => ("manual", None),
                Some((_, _, None)) => ("socket_required", None),
                Some(_) if binding.launch(loopback_console).is_none() => {
                    ("direct_console_required", None)
                }
                Some((_, id, Some(_))) => {
                    let id = id.to_string();
                    match snapshot.records.iter().find(|record| record.id == id) {
                        Some(record)
                            if record.kind == Kind::ApiSecret && record.source.is_none() =>
                        {
                            ("credential_linked", Some(record.label.clone()))
                        }
                        Some(record) if record.kind == Kind::ApiSecret => {
                            ("import_linked", Some(record.label.clone()))
                        }
                        Some(_) => ("wrong_credential_type", None),
                        None => ("missing_credential", None),
                    }
                }
            };
            DashboardSignIn {
                machine: binding.node.clone(),
                name: binding.name.clone(),
                state,
                credential_label,
            }
        })
        .collect();
    snapshot
}

pub(super) async fn issue(
    State(app): State<App>,
    Path((node, resource)): Path<(String, String)>,
    Extension(session): Extension<VaultSession>,
) -> Result<Json<Value>, Code> {
    #[cfg(not(feature = "vault"))]
    {
        let _ = (app, node, resource, session.0);
        Err(Code::NOT_FOUND)
    }
    #[cfg(feature = "vault")]
    {
        let (product, id, socket, port) = app
            .fleet
            .app
            .iter()
            .find(|item| item.node == node && item.resource == resource)
            .and_then(|item| item.launch(app.loopback_console))
            .ok_or(Code::NOT_FOUND)?;
        let token = session.0.ok_or(Code::LOCKED)?;
        let _permit = app
            .app_launches
            .try_acquire()
            .map_err(|_| Code::TOO_MANY_REQUESTS)?;
        let vault = app.clone();
        let auth = tokio::task::spawn_blocking(move || {
            vault.vault.dashboard_access_key(Some(token), id, product)
        })
        .await
        .map_err(|_| Code::SERVICE_UNAVAILABLE)?
        .map_err(super::vault_error)?;
        if !app.vault.session_active(token) {
            return Err(Code::LOCKED);
        }
        let ticket = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            exchange(socket, port, product.issue_path(), auth),
        )
        .await
        .map_err(|_| Code::BAD_GATEWAY)??;
        if !app.vault.session_active(token) {
            return Err(Code::LOCKED);
        }
        Ok(Json(json!({"ticket":ticket})))
    }
}

#[cfg(feature = "vault")]
async fn connect_issuer(path: &std::path::Path) -> Result<tokio::net::UnixStream, Code> {
    use std::{
        fs,
        os::unix::fs::{FileTypeExt, MetadataExt},
    };
    let bad = |_| Code::BAD_GATEWAY;
    // SAFETY: geteuid takes no arguments.
    let uid = unsafe { libc::geteuid() };
    let parent = path.parent().ok_or(Code::BAD_GATEWAY)?;
    // Validate from the root down. After each check, only root or our user
    // can replace that entry. Same-UID processes are inside the trust boundary.
    for dir in parent.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let meta = fs::symlink_metadata(dir).map_err(bad)?;
        let protected = meta.mode() & 0o022 == 0 || (meta.uid() == 0 && meta.mode() & 0o1000 != 0);
        if !meta.is_dir()
            || (meta.uid() != 0 && meta.uid() != uid)
            || !protected
            || (dir == parent && (meta.uid() != uid || meta.mode() & 0o077 != 0))
        {
            return Err(Code::BAD_GATEWAY);
        }
    }
    let meta = fs::symlink_metadata(path).map_err(bad)?;
    if !meta.file_type().is_socket() || meta.uid() != uid || meta.mode() & 0o777 != 0o600 {
        return Err(Code::BAD_GATEWAY);
    }
    let stream = tokio::net::UnixStream::connect(path).await.map_err(bad)?;
    if stream.peer_cred().map_err(bad)?.uid() != uid {
        return Err(Code::BAD_GATEWAY);
    }
    Ok(stream)
}

#[cfg(feature = "vault")]
async fn exchange(
    socket: &std::path::Path,
    port: u16,
    path: &'static str,
    auth: axum::http::HeaderValue,
) -> Result<String, Code> {
    use axum::http::{Request, header};
    use http_body_util::{BodyExt, Empty, Limited};
    use hyper::body::Bytes;
    use hyper_util::rt::TokioIo;
    let stream = connect_issuer(socket).await?;
    let (mut request, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|_| Code::BAD_GATEWAY)?;
    let task = tokio::spawn(connection);
    struct Abort(tokio::task::JoinHandle<Result<(), hyper::Error>>);
    impl Drop for Abort {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let _task = Abort(task);
    // The reusable credential travels only over the admitted Unix connection.
    // The browser port is a Host binding, never a fallback transport.
    let response = request
        .send_request(
            Request::post(path)
                .header(header::HOST, format!("127.0.0.1:{port}"))
                .header(header::AUTHORIZATION, auth)
                .header(header::CONNECTION, "close")
                .body(Empty::<Bytes>::new())
                .map_err(|_| Code::BAD_GATEWAY)?,
        )
        .await
        .map_err(|_| Code::BAD_GATEWAY)?;
    if response.status() != Code::OK {
        return Err(Code::BAD_GATEWAY);
    }
    let body = Limited::new(response.into_body(), 1024)
        .collect()
        .await
        .map_err(|_| Code::BAD_GATEWAY)?
        .to_bytes();
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Issued {
        ticket: String,
    }
    let issued: Issued = serde_json::from_slice(&body).map_err(|_| Code::BAD_GATEWAY)?;
    if issued.ticket.len() != 43
        || !issued
            .ticket
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    {
        return Err(Code::BAD_GATEWAY);
    }
    Ok(issued.ticket)
}
