use super::{
    Action, Container, Enrollment, Health, MAX_CONTAINERS, Outcome, Report, State, Status,
    exact_id, policy_digest, valid_image, valid_name,
};
use axum::{
    body::Bytes,
    http::{Method, Request, StatusCode},
};
use http_body_util::{BodyExt, Empty, Limited};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{net::UnixStream, task::JoinSet, time::timeout};

const API: &str = "v1.44";
const LIST_BUDGET: Duration = Duration::from_secs(12);
const READ_BUDGET: Duration = Duration::from_secs(7);
const ACTION_BUDGET: Duration = Duration::from_secs(20);
const LIST_BYTES: usize = 2 * 1024 * 1024;
const INSPECT_BYTES: usize = 512 * 1024;
const PROBE_BYTES: usize = 128 * 1024;
const INSPECT_CONCURRENCY: usize = 6;

#[derive(Clone, Serialize, PartialEq, Eq)]
struct SocketIdentity {
    device: u64,
    inode: u64,
}

fn io_status(error: io::Error) -> Status {
    if error.kind() == io::ErrorKind::PermissionDenied {
        Status::PermissionDenied
    } else {
        Status::Unavailable
    }
}

impl SocketIdentity {
    fn read(path: &Path) -> Result<Self, Status> {
        let metadata = fs::metadata(path).map_err(io_status)?;
        if !metadata.file_type().is_socket() {
            return Err(Status::Unavailable);
        }
        Ok(Self {
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    }
}

#[derive(Clone)]
struct Endpoint {
    path: PathBuf,
    identity: SocketIdentity,
}

impl Endpoint {
    fn unchanged(&self) -> Result<(), Status> {
        if SocketIdentity::read(&self.path)? != self.identity {
            return Err(Status::Unavailable);
        }
        Ok(())
    }

    async fn request(
        &self,
        method: Method,
        path: String,
        limit: usize,
    ) -> Result<(StatusCode, Bytes), Status> {
        self.unchanged()?;
        let stream = UnixStream::connect(&self.path).await.map_err(io_status)?;
        self.unchanged()?;
        let (mut sender, connection) = http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|_| Status::Unavailable)?;
        let mut driver = JoinSet::new();
        driver.spawn(connection);
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", "localhost")
            .header("connection", "close")
            .body(Empty::<Bytes>::new())
            .map_err(|_| Status::Malformed)?;
        let response = sender.send_request(request).await.map_err(|error| {
            if error.is_parse() {
                Status::Malformed
            } else {
                Status::Unavailable
            }
        })?;
        let code = response.status();
        let body = if code == StatusCode::OK {
            Limited::new(response.into_body(), limit)
                .collect()
                .await
                .map_err(|_| Status::Malformed)?
                .to_bytes()
        } else {
            Bytes::new()
        };
        Ok((code, body))
    }

    async fn get<T: DeserializeOwned>(
        &self,
        path: String,
        limit: usize,
    ) -> Result<Option<T>, Status> {
        let (code, body) = self.request(Method::GET, path, limit).await?;
        match code {
            StatusCode::OK => serde_json::from_slice(&body)
                .map(Some)
                .map_err(|_| Status::Malformed),
            StatusCode::NOT_FOUND => Ok(None),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(Status::PermissionDenied),
            _ => Err(Status::Unavailable),
        }
    }
}

#[derive(Deserialize)]
struct ApiVersions {
    #[serde(rename = "ApiVersion")]
    maximum: String,
    #[serde(rename = "MinAPIVersion")]
    minimum: String,
}

fn api_version(s: &str) -> Result<(u32, u32), Status> {
    let (major, minor) = s.split_once('.').ok_or(Status::Malformed)?;
    Ok((
        major.parse().map_err(|_| Status::Malformed)?,
        minor.parse().map_err(|_| Status::Malformed)?,
    ))
}

#[derive(Deserialize)]
struct EngineInfo {
    #[serde(rename = "ID")]
    id: String,
}

fn valid_engine_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b":-_".contains(&c))
}

#[derive(Clone)]
struct Engine {
    endpoint: Endpoint,
    id: String,
}

impl Engine {
    async fn open(socket: &Path) -> Result<Self, Status> {
        let endpoint = Endpoint {
            path: socket.into(),
            identity: SocketIdentity::read(socket)?,
        };
        let version: ApiVersions = endpoint
            .get("/version".into(), PROBE_BYTES)
            .await?
            .ok_or(Status::UnsupportedEngine)?;
        let minimum = api_version(&version.minimum)?;
        let maximum = api_version(&version.maximum)?;
        if !((minimum..=maximum).contains(&(1, 44))) {
            return Err(Status::UnsupportedEngine);
        }
        let id = Self::engine_id(&endpoint).await?;
        Ok(Self { endpoint, id })
    }

    async fn engine_id(endpoint: &Endpoint) -> Result<String, Status> {
        let info: EngineInfo = endpoint
            .get(format!("/{API}/info"), PROBE_BYTES)
            .await?
            .ok_or(Status::UnsupportedEngine)?;
        if !valid_engine_id(&info.id) {
            return Err(Status::Malformed);
        }
        Ok(info.id)
    }

    async fn current(&self) -> Result<(), Status> {
        if Self::engine_id(&self.endpoint).await? != self.id {
            return Err(Status::Unavailable);
        }
        self.endpoint.unchanged()
    }

    async fn inspect(
        &self,
        id: &str,
        node: &str,
        policy: &str,
    ) -> Result<Option<Container>, Status> {
        let raw: Inspection = match self
            .endpoint
            .get(format!("/{API}/containers/{id}/json"), INSPECT_BYTES)
            .await?
        {
            Some(raw) => raw,
            None => return Ok(None),
        };
        if raw.id != id {
            return Ok(None);
        }
        let mut row = raw.project();
        let identity = (
            "docker-v1",
            node,
            &self.id,
            &self.endpoint.identity,
            policy,
            &row.id,
            &row.name,
            &row.image_id,
            row.state,
            &row.created_at,
            &row.started_at,
            &row.finished_at,
        );
        row.revision = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&identity).expect("serializable Docker revision"))
        );
        if !row.valid() {
            return Err(Status::Malformed);
        }
        Ok(Some(row))
    }

    async fn id_is_shadowed(&self, id: &str) -> Result<bool, Status> {
        // The Docker API also resolves names. Decline a literal ID-shaped name before a write.
        let path = format!(
            "/{API}/containers/json?all=1&filters=%7B%22name%22%3A%5B%22%5E%2F%3F{id}%24%22%5D%7D"
        );
        let rows: Vec<Listed> = self
            .endpoint
            .get(path, LIST_BYTES)
            .await?
            .ok_or(Status::Unavailable)?;
        Ok(!rows.is_empty())
    }
}

#[derive(Deserialize)]
struct Listed {
    #[serde(rename = "Id")]
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Inspection {
    id: String,
    name: String,
    image: String,
    state: ObservedState,
    created: String,
    config: ImageReference,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ImageReference {
    image: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ObservedState {
    status: String,
    started_at: String,
    finished_at: String,
    health: Option<ObservedHealth>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ObservedHealth {
    status: String,
}

impl Inspection {
    fn project(self) -> Container {
        const ZERO: &str = "0001-01-01T00:00:00Z";
        let name = self.name.strip_prefix('/').unwrap_or(&self.name);
        let state = match self.state.status.as_str() {
            "created" => State::Created,
            "running" => State::Running,
            "paused" => State::Paused,
            "restarting" => State::Restarting,
            "removing" => State::Removing,
            "exited" => State::Exited,
            "dead" => State::Dead,
            _ => State::Other,
        };
        let health = self.state.health.and_then(|h| match h.status.as_str() {
            "starting" => Some(Health::Starting),
            "healthy" => Some(Health::Healthy),
            "unhealthy" => Some(Health::Unhealthy),
            _ => None,
        });
        Container {
            id: self.id,
            name: valid_name(name).then(|| name.into()),
            image: valid_image(&self.config.image).then_some(self.config.image),
            image_id: self.image,
            state,
            created_at: self.created,
            started_at: (self.state.started_at != ZERO).then_some(self.state.started_at),
            finished_at: (self.state.finished_at != ZERO).then_some(self.state.finished_at),
            health,
            revision: String::new(),
            actions: Vec::new(),
        }
    }
}

pub(super) async fn inventory(policy: &Enrollment, node: &str) -> Report {
    match timeout(LIST_BUDGET, read_inventory(policy, node)).await {
        Ok(Ok(report)) => report,
        Ok(Err(status)) => Report::unavailable(status),
        Err(_) => Report::unavailable(Status::Unavailable),
    }
}

async fn read_inventory(policy: &Enrollment, node: &str) -> Result<Report, Status> {
    let engine = Engine::open(&policy.socket).await?;
    let limit = MAX_CONTAINERS + 1;
    let listed: Vec<Listed> = engine
        .endpoint
        .get(
            format!("/{API}/containers/json?all=1&limit={limit}"),
            LIST_BYTES,
        )
        .await?
        .ok_or(Status::UnsupportedEngine)?;
    if listed.len() > limit || listed.iter().any(|row| !exact_id(&row.id)) {
        return Err(Status::Malformed);
    }
    let truncated = listed.len() == limit;
    let mut report = Report {
        status: Status::Ready,
        containers: Vec::new(),
        truncated,
        partial: false,
    };
    let mut tasks = JoinSet::new();
    let fingerprint = policy_digest(policy);
    let mut rows = listed.into_iter().take(MAX_CONTAINERS).enumerate();
    let mut containers = Vec::with_capacity(rows.len());
    loop {
        for (index, listed) in rows.by_ref().take(INSPECT_CONCURRENCY - tasks.len()) {
            let (engine, node, fingerprint) =
                (engine.clone(), node.to_owned(), fingerprint.clone());
            tasks.spawn(
                async move { (index, engine.inspect(&listed.id, &node, &fingerprint).await) },
            );
        }
        match tasks.join_next().await {
            Some(result) => {
                let (index, container) = result.map_err(|_| Status::Unavailable)?;
                if let Some(mut container) = container? {
                    container.actions = policy.actions(&container.id, container.state);
                    containers.push((index, container));
                } else {
                    report.partial = true;
                }
            }
            None => break,
        }
    }
    engine.current().await?;
    containers.sort_by_key(|(index, _)| *index);
    report.containers = containers
        .into_iter()
        .map(|(_, container)| container)
        .collect();
    if !report.valid() {
        return Err(Status::Malformed);
    }
    Ok(report)
}

pub(super) async fn act(
    policy: &Enrollment,
    node: &str,
    id: &str,
    revision: &str,
    action: Action,
    current: impl FnOnce() -> bool,
) -> Outcome {
    if !policy
        .control
        .iter()
        .any(|grant| grant.id == id && grant.actions.contains(&action))
    {
        return Outcome::Refused;
    }
    let fingerprint = policy_digest(policy);
    let Ok(Ok((engine, Some(before)))) = timeout(READ_BUDGET, async {
        let engine = Engine::open(&policy.socket).await?;
        if engine.id_is_shadowed(id).await? {
            return Err(Status::Unavailable);
        }
        let before = engine.inspect(id, node, &fingerprint).await?;
        Ok((engine, before))
    })
    .await
    else {
        return Outcome::Refused;
    };
    if before.revision != revision || !before.state.allows(action) || !current() {
        return Outcome::Refused;
    }
    let verb = match action {
        Action::Start => "start",
        Action::Stop => "stop",
        Action::Restart => "restart",
    };
    match timeout(
        ACTION_BUDGET,
        engine
            .endpoint
            .request(Method::POST, format!("/{API}/containers/{id}/{verb}"), 0),
    )
    .await
    {
        Ok(Ok((StatusCode::NO_CONTENT, _))) => {}
        Ok(Ok((
            StatusCode::NOT_FOUND
            | StatusCode::NOT_MODIFIED
            | StatusCode::UNAUTHORIZED
            | StatusCode::FORBIDDEN,
            _,
        ))) => return Outcome::Refused,
        _ => return Outcome::Unknown,
    }
    let Ok(Ok(Some(after))) = timeout(READ_BUDGET, async {
        engine.current().await?;
        engine.inspect(id, node, &fingerprint).await
    })
    .await
    else {
        return Outcome::Unknown;
    };
    if after.verified(action, &before) {
        Outcome::Verified
    } else {
        Outcome::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(state: &str, started: &str, finished: &str) -> Container {
        serde_json::from_value::<Inspection>(json!({
            "Id": "a".repeat(64), "Name": "/exact-container", "Image": format!("sha256:{}", "b".repeat(64)),
            "Created": "2026-01-01T12:00:00Z",
            "State": { "Status": state, "StartedAt": started, "FinishedAt": finished, "Health": {
                "Status":"unhealthy", "Log": [{"Output":"PRIVATE_HEALTH_OUTPUT"}]
            }},
            "Config": {
                "Image": "user:PRIVATE_REGISTRY_PASSWORD@registry.example/image:tag",
                "Cmd": ["PRIVATE_COMMAND"], "Env": ["PRIVATE_ENV"], "Labels": {"name": "PRIVATE_LABEL"}
            },
            "Mounts": [{"Source":"PRIVATE_PATH"}]
        })).unwrap().project()
    }

    #[test]
    fn inspected_projection_omits_private_values_and_lifecycle_verification_is_exact() {
        const ZERO: &str = "0001-01-01T00:00:00Z";
        const START: &str = "2026-01-01T12:00:05.123456789Z";
        const FINISH: &str = "2026-01-01T12:00:12Z";
        let created = row("created", ZERO, ZERO);
        let running = row("running", START, ZERO);
        let exited = row("exited", START, FINISH);
        let paused = row("paused", START, ZERO);
        let projected = serde_json::to_string(&running).unwrap();
        assert!(!projected.contains("PRIVATE_"));
        assert_eq!(running.name.as_deref(), Some("exact-container"));
        assert_eq!(running.health, Some(Health::Unhealthy));
        assert!(running.image.is_none());
        assert!(running.verified(Action::Start, &created));
        assert!(!running.verified(Action::Restart, &running));
        assert!(!exited.verified(Action::Start, &created));
        assert!(exited.verified(Action::Stop, &running));
        assert!(!exited.verified(Action::Stop, &exited));
        assert!(!paused.verified(Action::Stop, &running));
        let mut replacement = row("running", START, ZERO);
        replacement.id = "c".repeat(64);
        assert!(!replacement.verified(Action::Start, &created));
    }
}
