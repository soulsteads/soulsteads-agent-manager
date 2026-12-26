use super::{
    App, Code, Json, State, VaultSession, discard_undispatched, storage_error, vault_ssh_error,
};
use crate::docker::{self, Action, Outcome, Report};
use axum::{Extension, Router, extract::Path, routing::get};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::task::JoinSet;
use uuid::Uuid;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/api/containers", get(inventory))
        .route("/api/containers/{node}", axum::routing::post(act))
        .route("/api/containers/{node}/receipts/{ticket}", get(receipt))
        .route(
            "/containers.js",
            get(|| async {
                (
                    [("content-type", "text/javascript; charset=utf-8")],
                    include_str!("../../web/containers.js"),
                )
            }),
        )
        .route(
            "/containers.css",
            get(|| async {
                (
                    [("content-type", "text/css; charset=utf-8")],
                    include_str!("../../web/containers.css"),
                )
            }),
        )
}

#[derive(Serialize)]
struct MachineReport {
    node: String,
    group: String,
    transport: &'static str,
    vault_ssh: bool,
    report: Report,
}

async fn inventory(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
) -> Result<Json<Vec<MachineReport>>, Code> {
    let _permit = app
        .container_readers
        .try_acquire()
        .map_err(|_| Code::TOO_MANY_REQUESTS)?;
    let mut tasks = JoinSet::new();
    let mut indexes = 0..app.fleet.machine.len();
    let mut reports = Vec::with_capacity(indexes.len());
    const CONCURRENCY: usize = 16;
    loop {
        for index in indexes.by_ref().take(CONCURRENCY - tasks.len()) {
            let app = app.clone();
            tasks.spawn(async move {
                let machine = &app.fleet.machine[index];
                (
                    index,
                    MachineReport {
                        node: machine.id.clone(),
                        group: machine.group.clone(),
                        transport: if machine.ssh.is_some() {
                            "ssh"
                        } else {
                            "local"
                        },
                        vault_ssh: machine.vault_ssh.is_some(),
                        report: machine.containers(&app.paths, app.access(session)).await,
                    },
                )
            });
        }
        match tasks.join_next().await {
            Some(result) => reports.push(result.map_err(storage_error)?),
            None => break,
        }
    }
    reports.sort_by_key(|(index, _)| *index);
    Ok(Json(
        reports.into_iter().map(|(_, report)| report).collect(),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    id: String,
    revision: String,
    action: Action,
    ticket: Uuid,
}

async fn act(
    State(app): State<App>,
    Extension(session): Extension<VaultSession>,
    Path(node): Path<String>,
    Json(intent): Json<Intent>,
) -> Result<Json<Value>, Code> {
    if !docker::exact_id(&intent.id)
        || !docker::exact_id(&intent.revision)
        || intent.ticket.is_nil()
    {
        return Err(Code::BAD_REQUEST);
    }
    let index = app
        .fleet
        .machine
        .iter()
        .position(|m| m.id == node)
        .ok_or(Code::NOT_FOUND)?;
    app.fleet.machine[index]
        .admit_effect(app.access(session))
        .map_err(vault_ssh_error)?;
    if !app
        .journal
        .lock()
        .map_err(storage_error)?
        .begin_container(
            &node,
            &intent.id,
            &intent.revision,
            intent.action,
            intent.ticket,
        )
        .map_err(storage_error)?
    {
        return Err(Code::CONFLICT);
    }
    // Record the exact ticket even if the initiating browser leaves the page.
    tokio::spawn(async move {
        let ticket = intent.ticket;
        let result = app.fleet.machine[index]
            .act_container(
                &app.paths,
                app.access(session),
                intent.id,
                intent.revision,
                intent.action,
                ticket,
            )
            .await;
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(error) => {
                discard_undispatched(&app, ticket, &error)?;
                Outcome::Unknown
            }
        };
        let journal = app.journal.lock().map_err(storage_error)?;
        journal
            .finish(ticket, &json!(outcome))
            .map_err(storage_error)?;
        Ok(Json(
            journal
                .container_receipt(&node, ticket)
                .map_err(storage_error)?
                .ok_or(Code::INTERNAL_SERVER_ERROR)?,
        ))
    })
    .await
    .map_err(storage_error)?
}

async fn receipt(
    State(app): State<App>,
    Path((node, ticket)): Path<(String, Uuid)>,
) -> Result<Json<Value>, Code> {
    let receipt = app
        .journal
        .lock()
        .map_err(storage_error)?
        .container_receipt(&node, ticket)
        .map_err(storage_error)?;
    Ok(Json(receipt.ok_or(Code::NOT_FOUND)?))
}
