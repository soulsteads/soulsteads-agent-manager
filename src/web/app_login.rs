use super::{App, Code, Fleet, VaultSession};
use axum::{
    Extension, Json,
    extract::{Path, State},
};
use serde_json::{Value, json};

pub(super) fn csp(fleet: &Fleet, direct_console: bool) -> anyhow::Result<axum::http::HeaderValue> {
    let mut policy = "default-src 'self'; frame-src https: http://127.0.0.1:* http://localhost:*; frame-ancestors 'none'; object-src 'none'; base-uri 'none'; form-action 'none'; connect-src 'self'".to_owned();
    if cfg!(feature = "vault") && direct_console {
        let ports: std::collections::BTreeSet<_> = fleet
            .app
            .iter()
            .filter(|app| app.router_dashboard_key.is_some())
            .filter_map(crate::transport::Integration::router_launch_port)
            .collect();
        for port in ports {
            policy.push_str(&format!(" http://127.0.0.1:{port}"));
        }
    }
    Ok(policy.parse()?)
}

pub(super) async fn list(State(app): State<App>) -> Json<Value> {
    Json(json!(
        app.fleet
            .app
            .iter()
            .map(|binding| {
                let mut item = json!(binding);
                if cfg!(feature = "vault")
                    && app.direct_console
                    && binding.router_dashboard_key.is_some()
                    && binding.launch_socket().is_some()
                {
                    item["vault_login"] = json!(true);
                }
                item
            })
            .collect::<Vec<_>>()
    ))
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
        // Vault-backed Router launches are defined only for the direct local console.
        if !app.direct_console {
            return Err(Code::NOT_FOUND);
        }
        let integration = app
            .fleet
            .app
            .iter()
            .find(|item| {
                item.node == node
                    && item.resource == resource
                    && item.router_dashboard_key.is_some()
            })
            .ok_or(Code::NOT_FOUND)?;
        let id = integration.router_dashboard_key.ok_or(Code::NOT_FOUND)?;
        let port = integration.router_launch_port().ok_or(Code::NOT_FOUND)?;
        let socket = integration.launch_socket().ok_or(Code::NOT_FOUND)?;
        let token = session.0.ok_or(Code::LOCKED)?;
        let _permit = app
            .app_launches
            .try_acquire()
            .map_err(|_| Code::TOO_MANY_REQUESTS)?;
        let vault = app.clone();
        let auth =
            tokio::task::spawn_blocking(move || vault.vault.router_operator_key(Some(token), id))
                .await
                .map_err(|_| Code::SERVICE_UNAVAILABLE)?
                .map_err(super::vault_error)?;
        if !app.vault.session_active(token) {
            return Err(Code::LOCKED);
        }
        let ticket = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            exchange(socket, port, auth),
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
            Request::post("/dashboard/login/manager/issue")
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
