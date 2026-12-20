//! Owner-enrolled Docker Engine observations and exact lifecycle controls.
mod engine;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, path::PathBuf};
use uuid::Uuid;

const MAX_CONTAINERS: usize = 200;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Enrollment {
    socket: PathBuf,
    #[serde(default)]
    observe: bool,
    #[serde(default)]
    control: Vec<Grant>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    id: String,
    actions: Vec<Action>,
}

impl Enrollment {
    pub(crate) fn validate(&self) -> anyhow::Result<()> {
        let mut ids = HashSet::new();
        let path = self.socket.as_os_str().as_encoded_bytes();
        anyhow::ensure!(
            self.socket.is_absolute()
                && (2..=103).contains(&path.len())
                && !path.contains(&0)
                && (self.observe || self.control.is_empty())
                && self.control.len() <= MAX_CONTAINERS
                && self.control.iter().all(|grant| {
                    exact_id(&grant.id)
                        && ids.insert(&grant.id)
                        && !grant.actions.is_empty()
                        && unique_actions(&grant.actions)
                }),
            "invalid Docker enrollment"
        );
        Ok(())
    }

    fn actions(&self, id: &str, state: State) -> Vec<Action> {
        self.control
            .iter()
            .find(|grant| grant.id == id)
            .into_iter()
            .flat_map(|grant| grant.actions.iter().copied())
            .filter(|action| state.allows(*action))
            .collect()
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Action {
    Start,
    Stop,
    Restart,
}

impl Action {
    pub(crate) fn receipt_action(self) -> &'static str {
        match self {
            Self::Start => "container_start",
            Self::Stop => "container_stop",
            Self::Restart => "container_restart",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Outcome {
    Refused,
    Unknown,
    Verified,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Status {
    Ready,
    NotEnrolled,
    Unavailable,
    PermissionDenied,
    IncompatibleHelper,
    UnsupportedEngine,
    Malformed,
    PolicyUnavailable,
    AccessRequired,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum State {
    Created,
    Running,
    Paused,
    Restarting,
    Removing,
    Exited,
    Dead,
    Other,
}

impl State {
    fn allows(self, action: Action) -> bool {
        matches!(
            (self, action),
            (Self::Created | Self::Exited, Action::Start)
                | (Self::Running, Action::Stop | Action::Restart)
        )
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Health {
    Starting,
    Healthy,
    Unhealthy,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Container {
    id: String,
    name: Option<String>,
    image: Option<String>,
    image_id: String,
    state: State,
    created_at: String,
    started_at: Option<String>,
    finished_at: Option<String>,
    health: Option<Health>,
    revision: String,
    actions: Vec<Action>,
}

impl Container {
    fn valid(&self) -> bool {
        exact_id(&self.id)
            && self.name.as_deref().is_none_or(valid_name)
            && self.image.as_deref().is_none_or(valid_image)
            && self.image_id.strip_prefix("sha256:").is_some_and(exact_id)
            && valid_timestamp(&self.created_at)
            && self.started_at.as_deref().is_none_or(valid_timestamp)
            && self.finished_at.as_deref().is_none_or(valid_timestamp)
            && exact_id(&self.revision)
            && unique_actions(&self.actions)
            && self.actions.iter().all(|action| self.state.allows(*action))
    }

    fn verified(&self, action: Action, previous: &Self) -> bool {
        if self.id != previous.id {
            return false;
        }
        match action {
            Action::Start | Action::Restart => {
                self.state == State::Running
                    && self.started_at.is_some()
                    && self.started_at != previous.started_at
            }
            Action::Stop => {
                self.state == State::Exited
                    && self.finished_at.is_some()
                    && self.finished_at != previous.finished_at
            }
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Report {
    pub(crate) status: Status,
    containers: Vec<Container>,
    truncated: bool,
    partial: bool,
}

impl Report {
    pub(crate) fn unavailable(status: Status) -> Self {
        Self {
            status,
            containers: Vec::new(),
            truncated: false,
            partial: false,
        }
    }

    pub(crate) fn valid(&self) -> bool {
        if self.status != Status::Ready {
            return self.containers.is_empty() && !self.truncated && !self.partial;
        }
        let mut ids = HashSet::new();
        self.containers.len() <= MAX_CONTAINERS
            && self
                .containers
                .iter()
                .all(|c| c.valid() && ids.insert(&c.id))
    }
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Operation {
    Inventory {},
    Act {
        id: String,
        revision: String,
        action: Action,
        ticket: Uuid,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reply {
    pub(crate) node: String,
    pub(crate) response: Response,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Response {
    Inventory {
        report: Report,
    },
    Action {
        id: String,
        action: Action,
        ticket: Uuid,
        outcome: Outcome,
    },
}

pub(crate) async fn dispatch(
    node: &str,
    enrollment: anyhow::Result<Option<Enrollment>>,
    operation: Operation,
    current: impl FnOnce() -> bool,
) -> Reply {
    let enrollment = enrollment.map(|e| e.filter(|e| e.observe));
    let response = match operation {
        Operation::Inventory {} => {
            let report = match enrollment {
                Ok(Some(policy)) => engine::inventory(&policy, node).await,
                Ok(None) => Report::unavailable(Status::NotEnrolled),
                Err(_) => Report::unavailable(Status::PolicyUnavailable),
            };
            let report = if report.status != Status::PolicyUnavailable && !current() {
                Report::unavailable(Status::PolicyUnavailable)
            } else {
                report
            };
            Response::Inventory { report }
        }
        Operation::Act {
            id,
            revision,
            action,
            ticket,
        } => {
            let outcome = match enrollment {
                Ok(Some(policy)) if exact_id(&id) && exact_id(&revision) && !ticket.is_nil() => {
                    engine::act(&policy, node, &id, &revision, action, current).await
                }
                _ => Outcome::Refused,
            };
            Response::Action {
                id,
                action,
                ticket,
                outcome,
            }
        }
    };
    Reply {
        node: node.into(),
        response,
    }
}

pub(crate) fn exact_id(s: &str) -> bool {
    crate::transport::valid_revision(s)
}

fn unique_actions(actions: &[Action]) -> bool {
    actions.len() <= 3 && actions.iter().collect::<HashSet<_>>().len() == actions.len()
}

fn valid_name(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

fn valid_image(s: &str) -> bool {
    let reference = match s.split_once('@') {
        Some((name, digest)) if digest.strip_prefix("sha256:").is_some_and(exact_id) => name,
        Some(_) => return false,
        None => s,
    };
    s.len() <= 255
        && reference
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'[')
        && !reference.contains("//")
        && reference
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._:/-[]".contains(&c))
}

fn valid_timestamp(s: &str) -> bool {
    let b = s.as_bytes();
    (20..=30).contains(&b.len())
        && b.last() == Some(&b'Z')
        && [4, 7, 10, 13, 16]
            .into_iter()
            .zip(b"--T::")
            .all(|(i, separator)| b[i] == *separator)
        && b[..19]
            .iter()
            .enumerate()
            .all(|(i, c)| [4, 7, 10, 13, 16].contains(&i) || c.is_ascii_digit())
        && (b.len() == 20
            || (b.len() >= 22
                && b[19] == b'.'
                && b[20..b.len() - 1].iter().all(u8::is_ascii_digit)))
}

fn policy_digest(policy: &Enrollment) -> String {
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(policy).expect("serializable Docker policy"))
    )
}
