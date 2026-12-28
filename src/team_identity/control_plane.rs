//! Opt-in test-only control-plane projection. Never registered by Manager.
use super::*;
use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path as AxumPath, State},
    http::{HeaderMap, Method, Request, StatusCode, header},
    routing::get,
};
use http_body_util::{BodyExt, Empty};
use hyper_util::rt::TokioIo;
use rusqlite::Transaction;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex},
    time::Instant,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::oneshot,
    task::JoinHandle,
};

const M2_SCHEMA: &str = "
CREATE TABLE workspaces (
  team TEXT NOT NULL REFERENCES teams(id), id TEXT NOT NULL UNIQUE, label TEXT NOT NULL,
  PRIMARY KEY(team,id)
);
CREATE TABLE workspace_grants (
  team TEXT NOT NULL, user TEXT NOT NULL, workspace TEXT NOT NULL,
  PRIMARY KEY(team,user,workspace),
  FOREIGN KEY(team,user) REFERENCES memberships(team,user),
  FOREIGN KEY(team,workspace) REFERENCES workspaces(team,id)
);
CREATE TABLE workspace_machines (
  team TEXT NOT NULL, workspace TEXT NOT NULL, machine TEXT NOT NULL,
  PRIMARY KEY(team,workspace,machine), UNIQUE(team,machine),
  FOREIGN KEY(team,workspace) REFERENCES workspaces(team,id),
  FOREIGN KEY(team,machine) REFERENCES machines(team,id)
);
CREATE TABLE agents (
  team TEXT NOT NULL, workspace TEXT NOT NULL, machine TEXT NOT NULL, id TEXT NOT NULL UNIQUE,
  label TEXT NOT NULL, PRIMARY KEY(team,workspace,machine,id),
  FOREIGN KEY(team,workspace,machine) REFERENCES workspace_machines(team,workspace,machine)
);
CREATE TABLE agent_grants (
  team TEXT NOT NULL, user TEXT NOT NULL, workspace TEXT NOT NULL, machine TEXT NOT NULL, agent TEXT NOT NULL,
  PRIMARY KEY(team,user,workspace,machine,agent),
  FOREIGN KEY(team,user,workspace) REFERENCES workspace_grants(team,user,workspace),
  FOREIGN KEY(team,user,machine) REFERENCES assignments(team,user,machine),
  FOREIGN KEY(team,workspace,machine,agent) REFERENCES agents(team,workspace,machine,id)
);
CREATE TABLE observations (
  team TEXT NOT NULL, workspace TEXT NOT NULL, machine TEXT NOT NULL, agent TEXT NOT NULL, product TEXT NOT NULL,
  downloaded INTEGER NOT NULL CHECK(downloaded IN (0,1)),
  configured INTEGER NOT NULL CHECK(configured IN (0,1)),
  run_status TEXT NOT NULL CHECK(run_status IN ('unknown','stopped','running')),
  readiness TEXT NOT NULL CHECK(readiness IN ('not_checked','not_ready','ready')),
  observed_at_ms INTEGER NOT NULL CHECK(observed_at_ms>=0),
  checked_at_ms INTEGER,
  CHECK ((readiness='not_checked' AND checked_at_ms IS NULL) OR
         (readiness IN ('not_ready','ready') AND checked_at_ms IS NOT NULL AND checked_at_ms BETWEEN 0 AND observed_at_ms)),
  CHECK (readiness!='ready' OR (downloaded=1 AND configured=1 AND run_status='running')),
  PRIMARY KEY(team,workspace,machine,agent,product),
  FOREIGN KEY(team,workspace,machine,agent) REFERENCES agents(team,workspace,machine,id)
);
CREATE TABLE receipts (
  team TEXT NOT NULL, workspace TEXT NOT NULL, machine TEXT NOT NULL, agent TEXT NOT NULL, product TEXT NOT NULL,
  id TEXT NOT NULL UNIQUE, operation TEXT NOT NULL CHECK(operation IN ('install','configure','start','check')),
  outcome TEXT NOT NULL CHECK(outcome IN ('pending','unknown','observed_failed','observed_succeeded')),
  requested_at_ms INTEGER NOT NULL CHECK(requested_at_ms>=0), readback_at_ms INTEGER,
  CHECK ((outcome IN ('pending','unknown') AND readback_at_ms IS NULL) OR
         (outcome IN ('observed_failed','observed_succeeded') AND readback_at_ms IS NOT NULL AND readback_at_ms>=requested_at_ms)),
  PRIMARY KEY(team,workspace,machine,agent,product,id),
  FOREIGN KEY(team,workspace,machine,agent,product) REFERENCES observations(team,workspace,machine,agent,product)
);
";

#[derive(Clone)]
struct AgentScope {
    team: TeamId,
    workspace: String,
    machine: MachineId,
    agent: String,
}
impl AgentScope {
    fn workspace_path(&self) -> String {
        format!("/fixture/v1/workspaces/{}", self.workspace)
    }
    fn machine_path(&self) -> String {
        format!("{}/machines/{}", self.workspace_path(), self.machine.db())
    }
    fn agent_path(&self) -> String {
        format!("{}/agents/{}", self.machine_path(), self.agent)
    }
    fn history_path(&self) -> String {
        format!("{}/history", self.agent_path())
    }
}
fn fixture_scope(
    store: &mut Store,
    host: &HostFixtureAuthority,
    team: TeamId,
) -> Result<AgentScope> {
    store.check_host(host)?;
    let workspace = Uuid::new_v4().to_string();
    let agent = Uuid::new_v4().to_string();
    let machine = store.add_machine(host, team, "machine")?;
    let tx = store
        .db
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "INSERT INTO workspaces VALUES(?,?,'workspace')",
        params![team.db(), workspace],
    )?;
    tx.execute(
        "INSERT INTO workspace_machines VALUES(?,?,?)",
        params![team.db(), workspace, machine.db()],
    )?;
    tx.execute(
        "INSERT INTO agents VALUES(?,?,?,?,'agent')",
        params![team.db(), workspace, machine.db(), agent],
    )?;
    tx.commit()?;
    Ok(AgentScope {
        team,
        workspace,
        machine,
        agent,
    })
}

fn bump(tx: &Transaction<'_>, scope: &AgentScope, user: &FixtureIdentity) -> Result<()> {
    ensure!(
        tx.execute(
            "UPDATE memberships SET revision=revision+1 WHERE team=? AND user=? AND active=1",
            params![scope.team.db(), user.user.db()]
        )? == 1,
        "denied"
    );
    Ok(())
}
fn grant_workspace(
    store: &mut Store,
    host: &HostFixtureAuthority,
    user: &FixtureIdentity,
    scope: &AgentScope,
) -> Result<()> {
    store.check_host(host)?;
    ensure!(user.generation == store.generation, "denied");
    let tx = store
        .db
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    bump(&tx, scope, user)?;
    tx.execute(
        "INSERT INTO workspace_grants VALUES(?,?,?)",
        params![scope.team.db(), user.user.db(), scope.workspace],
    )?;
    tx.commit()?;
    Ok(())
}
fn grant_agent(
    store: &mut Store,
    host: &HostFixtureAuthority,
    user: &FixtureIdentity,
    scope: &AgentScope,
) -> Result<()> {
    store.check_host(host)?;
    ensure!(user.generation == store.generation, "denied");
    let tx = store
        .db
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    bump(&tx, scope, user)?;
    tx.execute(
        "INSERT INTO agent_grants VALUES(?,?,?,?,?)",
        params![
            scope.team.db(),
            user.user.db(),
            scope.workspace,
            scope.machine.db(),
            scope.agent
        ],
    )?;
    tx.commit()?;
    Ok(())
}
fn revoke_workspace(
    store: &mut Store,
    host: &HostFixtureAuthority,
    user: &FixtureIdentity,
    scope: &AgentScope,
) -> Result<()> {
    store.check_host(host)?;
    ensure!(user.generation == store.generation, "denied");
    let tx = store
        .db
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    bump(&tx, scope, user)?;
    // Remove child grants in the same transaction. Regranting workspace visibility
    // must not restore a prior machine or agent grant.
    tx.execute(
        "DELETE FROM agent_grants WHERE team=? AND user=? AND workspace=?",
        params![scope.team.db(), user.user.db(), scope.workspace],
    )?;
    tx.execute("DELETE FROM assignments WHERE team=?1 AND user=?2 AND machine IN (SELECT machine FROM workspace_machines WHERE team=?1 AND workspace=?3)",params![scope.team.db(),user.user.db(),scope.workspace])?;
    ensure!(
        tx.execute(
            "DELETE FROM workspace_grants WHERE team=? AND user=? AND workspace=?",
            params![scope.team.db(), user.user.db(), scope.workspace]
        )? == 1,
        "denied"
    );
    tx.commit()?;
    Ok(())
}

fn record_fixture_observations(store: &mut Store, scope: &AgentScope, offset: i64) -> Result<()> {
    let tx = store
        .db
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Intentionally distinct states: everything is synthetic observed metadata,
    // not an inferred success, action request, live probe or provider response.
    for (product, downloaded, configured, run_status, readiness, observed, checked) in [
        ("downloaded", 1, 0, "stopped", "not_checked", 1000, None),
        ("configured", 1, 1, "stopped", "not_checked", 1100, None),
        ("running", 1, 1, "running", "not_checked", 1200, None),
        (
            "failed-check",
            1,
            1,
            "running",
            "not_ready",
            1300,
            Some(1290),
        ),
        ("ready", 1, 1, "running", "ready", 1400, Some(1390)),
    ] {
        tx.execute(
            "INSERT INTO observations VALUES(?,?,?,?,?,?,?,?,?,?,?)",
            params![
                scope.team.db(),
                scope.workspace,
                scope.machine.db(),
                scope.agent,
                product,
                downloaded,
                configured,
                run_status,
                readiness,
                observed + offset,
                checked.map(|value| value + offset)
            ],
        )?;
    }
    for (product, operation, outcome, requested, readback) in [
        (
            "downloaded",
            "install",
            "observed_succeeded",
            900,
            Some(1000),
        ),
        (
            "configured",
            "configure",
            "observed_succeeded",
            1000,
            Some(1100),
        ),
        ("running", "start", "pending", 1100, None),
        ("running", "check", "unknown", 1250, None),
        ("failed-check", "check", "observed_failed", 1200, Some(1290)),
        ("ready", "check", "observed_succeeded", 1300, Some(1390)),
    ] {
        tx.execute(
            "INSERT INTO receipts VALUES(?,?,?,?,?,?,?,?,?,?)",
            params![
                scope.team.db(),
                scope.workspace,
                scope.machine.db(),
                scope.agent,
                product,
                Uuid::new_v4().to_string(),
                operation,
                outcome,
                requested + offset,
                readback.map(|value| value + offset)
            ],
        )?;
    }
    tx.commit()?;
    Ok(())
}

struct Session {
    principal: Principal,
    expires: Instant,
}
struct Plane {
    store: Mutex<Store>,
    sessions: Mutex<HashMap<String, Session>>,
}
type Shared = Arc<Plane>;
impl Plane {
    // Called only by the test harness with a fixture-issued identity object,
    // never by a route, asserted username, supplied tenant claim or real credential.
    fn issue(&self, identity: &FixtureIdentity, team: TeamId) -> Result<String> {
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| anyhow!("fixture session unavailable"))?;
        let store = self
            .store
            .lock()
            .map_err(|_| anyhow!("fixture store unavailable"))?;
        let principal = store.principal(identity, team)?;
        let token = Uuid::new_v4().simple().to_string();
        let now = Instant::now();
        sessions.retain(|_, s| s.expires > now);
        ensure!(sessions.len() < 32, "fixture session limit");
        sessions.insert(
            token.clone(),
            Session {
                principal,
                expires: now + Duration::from_secs(60),
            },
        );
        Ok(token)
    }

    fn read(
        &self,
        headers: &HeaderMap,
        query: impl FnOnce(&Transaction<'_>, &Principal) -> Result<Option<Value>>,
    ) -> Result<Json<Value>, StatusCode> {
        let token = headers
            .get(header::AUTHORIZATION)
            .and_then(|h| h.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .filter(|v| v.len() == 32)
            .ok_or(StatusCode::UNAUTHORIZED)?;
        let sessions = self
            .sessions
            .lock()
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        let session = sessions
            .get(token)
            .filter(|s| s.expires > Instant::now())
            .ok_or(StatusCode::UNAUTHORIZED)?;
        let mut store = self
            .store
            .lock()
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        let principal = &session.principal;
        if principal.generation != store.generation {
            return Err(StatusCode::UNAUTHORIZED);
        }
        let tx = store
            .db
            .transaction()
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        let active = tx
            .prepare(
                "SELECT 1 FROM memberships WHERE team=? AND user=? AND active=1 AND revision=?",
            )
            .and_then(|mut s| {
                s.exists(params![
                    principal.team.db(),
                    principal.user.db(),
                    principal.revision
                ])
            })
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        if !active {
            return Err(StatusCode::UNAUTHORIZED);
        }
        let payload = query(&tx, principal)
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
            .ok_or(StatusCode::NOT_FOUND)?;
        tx.commit().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        Ok(Json(payload))
    }
}
type HttpResult = Result<Json<Value>, StatusCode>;

fn valid_id(s: &str) -> bool {
    Uuid::parse_str(s).is_ok_and(|id| id.to_string() == s)
}
fn workspace_allowed(tx: &Transaction<'_>, p: &Principal, w: &str) -> Result<bool> {
    Ok(valid_id(w)
        && tx
            .prepare("SELECT 1 FROM workspace_grants WHERE team=? AND user=? AND workspace=?")?
            .exists(params![p.team.db(), p.user.db(), w])?)
}
fn machine_allowed(tx: &Transaction<'_>, p: &Principal, w: &str, m: &str) -> Result<bool> {
    Ok(valid_id(m)&&workspace_allowed(tx,p,w)?&&tx.prepare("SELECT 1 FROM workspace_machines wm JOIN assignments a ON a.team=wm.team AND a.machine=wm.machine WHERE wm.team=? AND a.user=? AND wm.workspace=? AND wm.machine=?")?.exists(params![p.team.db(),p.user.db(),w,m])?)
}
fn agent_allowed(tx: &Transaction<'_>, p: &Principal, w: &str, m: &str, a: &str) -> Result<bool> {
    Ok(valid_id(a)&&machine_allowed(tx,p,w,m)?&&tx.prepare("SELECT 1 FROM agent_grants WHERE team=? AND user=? AND workspace=? AND machine=? AND agent=?")?.exists(params![p.team.db(),p.user.db(),w,m,a])?)
}
fn bounded_rows<T>(rows: impl Iterator<Item = rusqlite::Result<T>>) -> Result<Vec<T>> {
    let mut result = Vec::new();
    for item in rows {
        ensure!(result.len() < 128, "fixture projection exceeds limit");
        result.push(item?);
    }
    Ok(result)
}
async fn list(State(plane): State<Shared>, headers: HeaderMap) -> HttpResult {
    plane.read(&headers,|tx,p|{
        let mut stmt=tx.prepare("SELECT w.id,w.label FROM workspaces w JOIN workspace_grants g ON g.team=w.team AND g.workspace=w.id WHERE w.team=? AND g.user=? ORDER BY w.id LIMIT 129")?;
        let rows=stmt.query_map(params![p.team.db(),p.user.db()],|r|Ok(json!({"id":r.get::<_,String>(0)?,"label":r.get::<_,String>(1)?})))?;
        Ok(Some(json!({"workspaces":bounded_rows(rows)?})))
    })
}
async fn workspace(
    State(plane): State<Shared>,
    headers: HeaderMap,
    AxumPath(w): AxumPath<String>,
) -> HttpResult {
    plane.read(&headers,|tx,p|{
        if !workspace_allowed(tx,p,&w)? {return Ok(None)}
        let mut stmt=tx.prepare("SELECT m.id,m.label FROM workspace_machines wm JOIN assignments a ON a.team=wm.team AND a.machine=wm.machine JOIN machines m ON m.team=wm.team AND m.id=wm.machine WHERE wm.team=? AND a.user=? AND wm.workspace=? ORDER BY m.id LIMIT 129")?;
        let rows=stmt.query_map(params![p.team.db(),p.user.db(),w],|r|Ok(json!({"id":r.get::<_,String>(0)?,"label":r.get::<_,String>(1)?})))?;
        Ok(Some(json!({"id":w,"machines":bounded_rows(rows)?})))
    })
}
async fn machine(
    State(plane): State<Shared>,
    headers: HeaderMap,
    AxumPath((w, m)): AxumPath<(String, String)>,
) -> HttpResult {
    plane.read(&headers,|tx,p|{
        if !machine_allowed(tx,p,&w,&m)? {return Ok(None)}
        let mut stmt=tx.prepare("SELECT a.id,a.label FROM agents a JOIN agent_grants g ON g.team=a.team AND g.workspace=a.workspace AND g.machine=a.machine AND g.agent=a.id WHERE a.team=? AND g.user=? AND a.workspace=? AND a.machine=? ORDER BY a.id LIMIT 129")?;
        let rows=stmt.query_map(params![p.team.db(),p.user.db(),w,m],|r|Ok(json!({"id":r.get::<_,String>(0)?,"label":r.get::<_,String>(1)?})))?;
        Ok(Some(json!({"id":m,"agents":bounded_rows(rows)?})))
    })
}
async fn agent(
    State(plane): State<Shared>,
    headers: HeaderMap,
    AxumPath((w, m, a)): AxumPath<(String, String, String)>,
) -> HttpResult {
    plane.read(&headers,|tx,p|{
        if !agent_allowed(tx,p,&w,&m,&a)? {return Ok(None)}
        let mut stmt=tx.prepare("SELECT product,downloaded,configured,run_status,readiness,observed_at_ms,checked_at_ms FROM observations WHERE team=? AND workspace=? AND machine=? AND agent=? ORDER BY product LIMIT 129")?;
        let rows=stmt.query_map(params![p.team.db(),w,m,a],|r|Ok(json!({"product":r.get::<_,String>(0)?,"downloaded":r.get::<_,bool>(1)?,"configured":r.get::<_,bool>(2)?,"run_status":r.get::<_,String>(3)?,"readiness":r.get::<_,String>(4)?,"observed_at_ms":r.get::<_,i64>(5)?,"checked_at_ms":r.get::<_,Option<i64>>(6)?,"provenance":"synthetic_fixture"})))?;
        Ok(Some(json!({"id":a,"products":bounded_rows(rows)?})))
    })
}
async fn history(
    State(plane): State<Shared>,
    headers: HeaderMap,
    AxumPath((w, m, a)): AxumPath<(String, String, String)>,
) -> HttpResult {
    plane.read(&headers,|tx,p|{
        if !agent_allowed(tx,p,&w,&m,&a)? {return Ok(None)}
        let mut stmt=tx.prepare("SELECT id,product,operation,outcome,requested_at_ms,readback_at_ms FROM receipts WHERE team=? AND workspace=? AND machine=? AND agent=? ORDER BY requested_at_ms,id LIMIT 129")?;
        let rows=stmt.query_map(params![p.team.db(),w,m,a],|r|Ok(json!({"id":r.get::<_,String>(0)?,"product":r.get::<_,String>(1)?,"operation":r.get::<_,String>(2)?,"outcome":r.get::<_,String>(3)?,"requested_at_ms":r.get::<_,i64>(4)?,"readback_at_ms":r.get::<_,Option<i64>>(5)?,"provenance":"synthetic_fixture"})))?;
        Ok(Some(json!({"receipts":bounded_rows(rows)?})))
    })
}

fn router(plane: Shared) -> Router {
    Router::new()
        .route("/fixture/v1/workspaces", get(list))
        .route("/fixture/v1/workspaces/{w}", get(workspace))
        .route("/fixture/v1/workspaces/{w}/machines/{m}", get(machine))
        .route(
            "/fixture/v1/workspaces/{w}/machines/{m}/agents/{a}",
            get(agent),
        )
        .route(
            "/fixture/v1/workspaces/{w}/machines/{m}/agents/{a}/history",
            get(history),
        )
        .with_state(plane)
}

struct Harness {
    addr: SocketAddr,
    shutdown: Option<oneshot::Sender<()>>,
    task: JoinHandle<std::io::Result<()>>,
    plane: Shared,
    host: HostFixtureAuthority,
    alice: FixtureIdentity,
    bob: FixtureIdentity,
    a: AgentScope,
    b: AgentScope,
    _fixture: Fixture,
}
impl Harness {
    async fn start() -> Result<Self> {
        let fixture = Fixture::new()?;
        let mut store = fixture.open()?;
        store.db.execute_batch(M2_SCHEMA)?;
        let host = store.bootstrap("same-team", "host")?.unwrap();
        let (other, _) = store.create_team(&host, "same-team", "other owner")?;
        let alice = store.invite(&host, host.team, "Alice")?;
        let bob = store.invite(&host, other, "Bob")?;
        let a = fixture_scope(&mut store, &host, host.team)?;
        let b = fixture_scope(&mut store, &host, other)?;
        for (identity, scope, offset) in [(&alice, &a, 0), (&bob, &b, 10_000)] {
            grant_workspace(&mut store, &host, identity, scope)?;
            store.grant(&host, scope.team, identity, scope.machine)?;
            grant_agent(&mut store, &host, identity, scope)?;
            record_fixture_observations(&mut store, scope, offset)?;
        }
        let plane = Arc::new(Plane {
            store: Mutex::new(store),
            sessions: Mutex::new(HashMap::new()),
        });
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let addr = listener.local_addr()?;
        let (shutdown, rx) = oneshot::channel();
        let app = router(plane.clone());
        let task = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = rx.await;
                })
                .await
        });
        Ok(Self {
            addr,
            shutdown: Some(shutdown),
            task,
            plane,
            host,
            alice,
            bob,
            a,
            b,
            _fixture: fixture,
        })
    }
    async fn request(
        &self,
        method: Method,
        path: &str,
        token: Option<&str>,
    ) -> Result<(StatusCode, Bytes)> {
        // Actual HTTP/1 over the ephemeral local listener; no configurable
        // destination, external networking, browser, or host service.
        let socket = TcpStream::connect(self.addr).await?;
        let (mut sender, connection) =
            hyper::client::conn::http1::handshake(TokioIo::new(socket)).await?;
        let conn = tokio::spawn(connection);
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, self.addr.to_string())
            .header(header::CONNECTION, "close");
        // A caller-provided identity assertion has no authorization meaning.
        req = req
            .header("x-team-id", self.b.team.db())
            .header("x-user", "Bob");
        if let Some(token) = token {
            req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let response = tokio::time::timeout(
            Duration::from_secs(5),
            sender.send_request(req.body(Empty::<Bytes>::new())?),
        )
        .await??;
        let status = response.status();
        let bytes = tokio::time::timeout(Duration::from_secs(5), response.into_body().collect())
            .await??
            .to_bytes();
        drop(sender);
        tokio::time::timeout(Duration::from_secs(5), conn).await???;
        Ok((status, bytes))
    }
    async fn get(&self, path: &str, token: Option<&str>) -> Result<(StatusCode, Bytes)> {
        self.request(Method::GET, path, token).await
    }
    async fn json(&self, path: &str, token: &str) -> Result<Value> {
        let (status, body) = self.get(path, Some(token)).await?;
        ensure!(status == StatusCode::OK, "expected HTTP 200, got {status}");
        Ok(serde_json::from_slice(&body)?)
    }
    async fn stop(mut self) -> Result<()> {
        self.shutdown
            .take()
            .unwrap()
            .send(())
            .map_err(|_| anyhow!("fixture already stopped"))?;
        tokio::time::timeout(Duration::from_secs(5), &mut self.task).await???;
        Ok(())
    }
}
impl Drop for Harness {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[tokio::test]
async fn actual_http_two_named_sessions_isolate_list_detail_history_and_direct_ids() -> Result<()> {
    let h = Harness::start().await?;
    let alice = h.plane.issue(&h.alice, h.a.team)?;
    let bob = h.plane.issue(&h.bob, h.b.team)?;
    let path = "/fixture/v1/workspaces";
    let list_a = h.json(path, &alice).await?;
    let list_b = h.json(path, &bob).await?;
    assert_eq!(
        list_a,
        json!({"workspaces":[{"id":h.a.workspace,"label":"workspace"}]})
    );
    assert_eq!(
        list_b,
        json!({"workspaces":[{"id":h.b.workspace,"label":"workspace"}]})
    );
    for (token, own, other) in [(&alice, &h.a, &h.b), (&bob, &h.b, &h.a)] {
        let ws = h.json(&own.workspace_path(), token).await?;
        assert_eq!(
            ws["machines"],
            json!([{"id":own.machine.db(),"label":"machine"}])
        );
        let machine = h.json(&own.machine_path(), token).await?;
        assert_eq!(machine["agents"], json!([{"id":own.agent,"label":"agent"}]));
        assert_eq!(
            h.json(&own.agent_path(), token).await?["products"]
                .as_array()
                .unwrap()
                .len(),
            5
        );
        assert_eq!(
            h.json(&own.history_path(), token).await?["receipts"]
                .as_array()
                .unwrap()
                .len(),
            6
        );
        for denied in [
            other.workspace_path(),
            other.machine_path(),
            other.agent_path(),
            other.history_path(),
            format!("{}/agents/{}", own.machine_path(), other.agent),
        ] {
            let actual = h.get(&denied, Some(token)).await?;
            assert_eq!(actual.0, StatusCode::NOT_FOUND);
            assert!(actual.1.is_empty());
        }
        let nonexistent = h
            .get(
                &format!("{}/agents/{}", own.machine_path(), Uuid::new_v4()),
                Some(token),
            )
            .await?;
        assert_eq!(nonexistent, (StatusCode::NOT_FOUND, Bytes::new()));
    }
    for token in [
        None,
        Some("invalid"),
        Some("00000000000000000000000000000000"),
    ] {
        assert_eq!(h.get(path, token).await?.0, StatusCode::UNAUTHORIZED);
    }
    assert!(h.plane.issue(&h.alice, h.b.team).is_err());
    let a_observations = h.json(&h.a.agent_path(), &alice).await?;
    let b_observations = h.json(&h.b.agent_path(), &bob).await?;
    assert!(
        a_observations["products"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["observed_at_ms"].as_i64().unwrap() < 10_000)
    );
    assert!(
        b_observations["products"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["observed_at_ms"].as_i64().unwrap() > 10_000)
    );
    let a_history = h.json(&h.a.history_path(), &alice).await?;
    let b_history = h.json(&h.b.history_path(), &bob).await?;
    let ids = |data: &Value| {
        data["receipts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap().to_owned())
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert!(ids(&a_history).is_disjoint(&ids(&b_history)));
    assert!(
        a_history["receipts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["requested_at_ms"].as_i64().unwrap() < 10_000)
    );
    assert!(
        b_history["receipts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["requested_at_ms"].as_i64().unwrap() > 10_000)
    );
    assert_eq!(
        h.request(Method::POST, &h.a.agent_path(), Some(&alice))
            .await?
            .0,
        StatusCode::METHOD_NOT_ALLOWED
    );
    assert_eq!(h.json(&h.a.history_path(), &alice).await?, a_history);
    assert_eq!(h.json(&h.b.history_path(), &bob).await?, b_history);
    h.stop().await
}

#[tokio::test]
async fn actual_http_readiness_and_receipts_require_explicit_fixture_observation() -> Result<()> {
    let h = Harness::start().await?;
    let alice = h.plane.issue(&h.alice, h.a.team)?;
    let data = h.json(&h.a.agent_path(), &alice).await?;
    let rows = data["products"].as_array().unwrap();
    let product = |name: &str| rows.iter().find(|r| r["product"] == name).unwrap();
    assert_eq!(product("downloaded")["downloaded"], true);
    assert_eq!(product("downloaded")["configured"], false);
    assert_eq!(product("configured")["configured"], true);
    assert_eq!(product("configured")["run_status"], "stopped");
    assert_eq!(product("running")["run_status"], "running");
    assert_eq!(product("running")["readiness"], "not_checked");
    assert!(product("running")["checked_at_ms"].is_null());
    assert_eq!(product("failed-check")["readiness"], "not_ready");
    assert_eq!(product("failed-check")["checked_at_ms"], 1290);
    assert_eq!(product("ready")["readiness"], "ready");
    assert_eq!(product("ready")["observed_at_ms"], 1400);
    assert_eq!(product("ready")["checked_at_ms"], 1390);
    assert!(rows.iter().all(|r| r["provenance"] == "synthetic_fixture"));
    let history = h.json(&h.a.history_path(), &alice).await?;
    let receipts = history["receipts"].as_array().unwrap();
    assert!(receipts.iter().any(|r| r["product"] == "downloaded"
        && r["outcome"] == "observed_succeeded"
        && r["readback_at_ms"] == 1000));
    assert!(
        receipts
            .iter()
            .any(|r| r["outcome"] == "pending" && r["readback_at_ms"].is_null())
    );
    assert!(
        receipts
            .iter()
            .any(|r| r["outcome"] == "unknown" && r["readback_at_ms"].is_null())
    );
    assert!(
        receipts
            .iter()
            .any(|r| r["outcome"] == "observed_failed" && r["readback_at_ms"] == 1290)
    );
    assert!(
        receipts
            .iter()
            .all(|r| r["provenance"] == "synthetic_fixture")
    );
    // DB constraints refuse unsupported 'ready' and unobserved success.
    {
        let store = h.plane.store.lock().unwrap();
        assert!(
            store
                .db
                .execute(
                    "UPDATE observations SET readiness='ready' WHERE team=? AND product='running'",
                    [h.a.team.db()]
                )
                .is_err()
        );
        assert!(store.db.execute("UPDATE receipts SET outcome='observed_succeeded' WHERE team=? AND outcome='unknown'",[h.a.team.db()]).is_err());
    }
    assert_eq!(h.json(&h.a.agent_path(), &alice).await?, data);
    assert_eq!(h.json(&h.a.history_path(), &alice).await?, history);
    h.stop().await
}

#[tokio::test]
async fn actual_http_revoke_regrant_and_stale_session_never_revive_child_grants() -> Result<()> {
    let h = Harness::start().await?;
    let alice = h.plane.issue(&h.alice, h.a.team)?;
    let bob = h.plane.issue(&h.bob, h.b.team)?;
    let paths = [
        "/fixture/v1/workspaces".to_owned(),
        h.a.workspace_path(),
        h.a.machine_path(),
        h.a.agent_path(),
        h.a.history_path(),
    ];
    {
        let mut store = h.plane.store.lock().unwrap();
        revoke_workspace(&mut store, &h.host, &h.alice, &h.a)?;
        let prior_revision = store.principal(&h.alice, h.a.team)?.revision;
        // Invalid cross-team grant against the existing membership rolls back.
        let wrong = AgentScope {
            team: h.a.team,
            ..h.b.clone()
        };
        assert!(grant_workspace(&mut store, &h.host, &h.alice, &wrong).is_err());
        assert_eq!(
            store.principal(&h.alice, h.a.team)?.revision,
            prior_revision
        );
    }
    for path in &paths {
        assert_eq!(h.get(path, Some(&alice)).await?.0, StatusCode::UNAUTHORIZED);
    }
    let revoked = h.plane.issue(&h.alice, h.a.team)?;
    assert_eq!(h.json(&paths[0], &revoked).await?, json!({"workspaces":[]}));
    for path in &paths[1..] {
        assert_eq!(h.get(path, Some(&revoked)).await?.0, StatusCode::NOT_FOUND);
    }
    {
        let mut store = h.plane.store.lock().unwrap();
        grant_workspace(&mut store, &h.host, &h.alice, &h.a)?;
        assert!(grant_agent(&mut store, &h.host, &h.alice, &h.a).is_err());
    }
    let workspace_only = h.plane.issue(&h.alice, h.a.team)?;
    assert_eq!(
        h.json(&paths[1], &workspace_only).await?["machines"],
        json!([])
    );
    for path in &paths[2..] {
        assert_eq!(
            h.get(path, Some(&workspace_only)).await?.0,
            StatusCode::NOT_FOUND
        );
    }
    {
        let mut store = h.plane.store.lock().unwrap();
        store.grant(&h.host, h.a.team, &h.alice, h.a.machine)?;
    }
    let machine_only = h.plane.issue(&h.alice, h.a.team)?;
    assert_eq!(h.json(&paths[2], &machine_only).await?["agents"], json!([]));
    for path in &paths[3..] {
        assert_eq!(
            h.get(path, Some(&machine_only)).await?.0,
            StatusCode::NOT_FOUND
        );
    }
    {
        let mut store = h.plane.store.lock().unwrap();
        grant_agent(&mut store, &h.host, &h.alice, &h.a)?;
    }
    let regranted = h.plane.issue(&h.alice, h.a.team)?;
    for token in [&alice, &revoked, &workspace_only, &machine_only] {
        for path in &paths {
            assert_eq!(h.get(path, Some(token)).await?.0, StatusCode::UNAUTHORIZED);
        }
    }
    assert_eq!(
        h.json(&paths[4], &regranted).await?["receipts"]
            .as_array()
            .unwrap()
            .len(),
        6
    );
    assert_eq!(
        h.json(&h.b.history_path(), &bob).await?["receipts"]
            .as_array()
            .unwrap()
            .len(),
        6
    );
    {
        let mut sessions = h.plane.sessions.lock().unwrap();
        sessions.get_mut(&regranted).unwrap().expires = Instant::now();
    }
    for path in &paths {
        assert_eq!(
            h.get(path, Some(&regranted)).await?.0,
            StatusCode::UNAUTHORIZED
        );
    }
    // A still-live freshly issued session must also be denied after membership revocation.
    let before_membership_revoke = h.plane.issue(&h.alice, h.a.team)?;
    assert_eq!(
        h.json(&paths[4], &before_membership_revoke).await?["receipts"]
            .as_array()
            .unwrap()
            .len(),
        6
    );
    // Membership revocation remains a tombstone and cannot be restored by a grant.
    {
        let mut store = h.plane.store.lock().unwrap();
        store.revoke(&h.host, h.a.team, &h.alice)?;
        assert!(store.add_membership(&h.host, h.a.team, &h.alice).is_err());
        assert!(grant_workspace(&mut store, &h.host, &h.alice, &h.a).is_err());
    }
    assert!(h.plane.issue(&h.alice, h.a.team).is_err());
    for path in &paths {
        assert_eq!(
            h.get(path, Some(&before_membership_revoke)).await?.0,
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        h.json(&h.b.history_path(), &bob).await?["receipts"]
            .as_array()
            .unwrap()
            .len(),
        6
    );
    h.stop().await
}
