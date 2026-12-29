mod http_health;
pub(crate) mod messaging_activation;
pub(crate) mod product_config;
pub(crate) mod workboard_install;

#[cfg(target_os = "linux")]
pub(crate) async fn hindsight_ready(port: u16) -> bool {
    let Ok(Ok(stream)) = timeout(
        PORT_PROBE_TIMEOUT,
        TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)),
    )
    .await
    else {
        return false;
    };
    timeout(
        HTTP_HEALTH_TIMEOUT,
        http_health::responds(stream, port, http_health::Probe::Hindsight),
    )
    .await
    .unwrap_or(false)
}

use crate::disk::{self, Enrollment};
use crate::docker;
use crate::hermes::{self, Discovery, Root};
use crate::skillstore_backup::{self, Call as BackupCall};
use crate::skillstore_install::{self, InstallPolicy, Operation as InstallOperation};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::Arc,
};

pub fn valid(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    id: String,
    #[serde(default)]
    resource: Vec<Resource>,
    #[serde(default)]
    hermes_root: Vec<Root>,
    skillstore_install: Option<InstallPolicy>,
    messaging_install_observation: Option<crate::messaging_artifact::ObservationPolicy>,
    workboard_ssh_install: Option<crate::messaging_artifact::ObservationPolicy>,
    messaging_activation: Option<messaging_activation::Grant>,
    #[serde(default)]
    product_config:
        std::collections::HashMap<crate::product_settings::Product, product_config::Grant>,
    #[serde(default)]
    remote_install: std::collections::HashMap<
        crate::messaging_artifact::NativeProduct,
        crate::messaging_artifact::ObservationPolicy,
    >,
    #[serde(default)]
    native_install: std::collections::HashMap<
        crate::messaging_artifact::NativeProduct,
        crate::messaging_artifact::ObservationPolicy,
    >,
    #[serde(default)]
    hermes_skillstore_plugin: Vec<crate::hermes_skillstore_plugin::Enrollment>,
    #[serde(default)]
    skillstore_backup: Vec<skillstore_backup::Enrollment>,
    #[serde(default)]
    storage: Vec<Enrollment>,
    docker: Option<docker::Enrollment>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Resource {
    id: String,
    kind: Kind,
    path: Option<PathBuf>,
    unit: Option<String>,
    #[serde(default)]
    control: bool,
    cli: Option<PathBuf>,
    port: Option<u16>,
    #[serde(default)]
    agents: Vec<String>,
    display_name: Option<String>,
    hermes_plugins: Option<crate::hermes_plugins::Enrollment>,
    #[serde(default)]
    messaging_web_health: bool,
    #[serde(default)]
    hindsight_health: bool,
    mcp_transport: Option<McpTransport>,
}
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Manager,
    Home,
    Hermes,
    OpenClaw,
    Messaging,
    Router,
    Workboard,
    Gateway,
    Harness,
    Forge,
    Skillstore,
    Hindsight,
    Mcp,
}
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum McpTransport {
    Stdio,
    StreamableHttp,
    Sse,
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
pub enum Request {
    Inventory {
        node: String,
    },
    Storage {
        node: String,
    },
    Docker {
        node: String,
        request: docker::Operation,
    },
    DiscoverHermes {
        node: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        review: Option<hermes::Review>,
    },
    HermesPlugins {
        node: String,
        resource: String,
        request: crate::hermes_plugins::Operation,
    },
    SkillstoreInstall {
        node: String,
        request: InstallOperation,
    },
    WorkboardInstall {
        node: String,
        request: workboard_install::Operation,
    },
    ProductConfig {
        node: String,
        product: crate::product_settings::Product,
        request: product_config::Operation,
    },
    RemoteInstall {
        node: String,
        product: crate::messaging_artifact::NativeProduct,
        request: workboard_install::Operation,
    },
    MessagingActivation {
        node: String,
        request: messaging_activation::Operation,
    },
    HermesSkillstorePlugin {
        node: String,
        profile: hermes::Review,
        request: crate::hermes_skillstore_plugin::Operation,
    },
    SkillstoreBackup {
        node: String,
        request: BackupCall,
    },
    Act {
        node: String,
        id: String,
        action: Action,
        revision: String,
    },
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub node: String,
    pub resources: Vec<Item>,
    pub outcome: Option<Outcome>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub id: String,
    pub kind: Kind,
    pub presence: Presence,
    pub actions: Vec<Action>,
    pub unit: Option<String>,
    pub service: Option<Service>,
    pub listening: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub messaging_web_responded: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hindsight_ready: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_transport: Option<McpTransport>,
    pub revision: String,
    pub agents: Vec<String>,
}
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Presence {
    Present,
    Missing,
    Unavailable,
    Unconfigured,
}
impl Resource {
    fn presence(&self) -> Presence {
        let Some(p) = &self.path else {
            return Presence::Unconfigured;
        };
        let marker = match self.kind {
            Kind::Home => p.join("soulsteads.json"),
            Kind::Hermes => p.join("config.yaml"),
            Kind::OpenClaw => p.join("openclaw.json"),
            _ => p.clone(),
        };
        match fs::symlink_metadata(marker) {
            Ok(m) if m.is_file() || self.kind == Kind::Skillstore && m.is_dir() => {
                Presence::Present
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Presence::Missing,
            _ => Presence::Unavailable,
        }
    }
}
use sha2::{Digest, Sha256};
use std::process::Stdio;
use tokio::{
    net::TcpStream,
    process::Command,
    task::JoinSet,
    time::{Duration, timeout},
};

pub(crate) const MAX_INVENTORY_RESOURCES: usize = 128;
const INVENTORY_CONCURRENCY: usize = 16;
const OBSERVE_TIMEOUT: Duration = Duration::from_secs(3);
const PORT_PROBE_TIMEOUT: Duration = Duration::from_millis(500);
const HTTP_HEALTH_TIMEOUT: Duration = Duration::from_millis(500);
pub(crate) const INVENTORY_PROBE_BUDGET: Duration = OBSERVE_TIMEOUT
    .saturating_add(PORT_PROBE_TIMEOUT)
    .saturating_add(HTTP_HEALTH_TIMEOUT)
    .saturating_mul(MAX_INVENTORY_RESOURCES.div_ceil(INVENTORY_CONCURRENCY) as u32);

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Start,
    Stop,
    Restart,
    Check,
}
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Passed,
    Failed,
    Verified,
    Unknown,
    Refused,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Service {
    pub state: String,
    pub sub: String,
    pub pid: u32,
    pub restarts: u64,
    pub invocation: String,
    pub unit_file_state: Option<String>,
    pub uptime_seconds: Option<u64>,
    #[serde(skip)]
    active_since_us: Option<u64>,
}

// Compare systemd's monotonic timestamp only with the clock on the same node.
fn monotonic_us() -> Option<u64> {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime writes one timespec to this valid exclusive pointer.
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) } != 0 {
        return None;
    }
    u64::try_from(time.tv_sec)
        .ok()?
        .checked_mul(1_000_000)?
        .checked_add(u64::try_from(time.tv_nsec).ok()? / 1_000)
}
pub(crate) fn systemctl_program() -> &'static str {
    #[cfg(feature = "activation-fixture")]
    {
        option_env!("MANAGER_ACTIVATION_FIXTURE_SYSTEMCTL").unwrap_or("/usr/bin/systemctl")
    }
    #[cfg(not(feature = "activation-fixture"))]
    {
        "/usr/bin/systemctl"
    }
}
fn systemctl() -> Command {
    let mut cmd = Command::new(systemctl_program());
    cmd.args(["--user", "--no-pager", "--no-ask-password"])
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    cmd
}
async fn observe(unit: &str) -> Option<Service> {
    let out = timeout(
        OBSERVE_TIMEOUT,
        systemctl()
            .args([
                "show",
                "--all",
                "-p",
                "Id,LoadState,ActiveState,SubState,InvocationID,MainPID,NRestarts,UnitFileState,ActiveEnterTimestampMonotonic",
                "--",
                unit,
            ])
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    let field = |name: &str| text.lines().find_map(|s| s.strip_prefix(name));
    if field("LoadState=")? != "loaded" || field("Id=")? != unit {
        return None;
    }
    Some(Service {
        state: field("ActiveState=")?.into(),
        sub: field("SubState=")?.into(),
        pid: field("MainPID=")?.parse().ok()?,
        restarts: field("NRestarts=")?.parse().ok()?,
        invocation: field("InvocationID=")?.into(),
        unit_file_state: field("UnitFileState=")
            .filter(|v| !v.is_empty())
            .map(str::to_owned),
        active_since_us: field("ActiveEnterTimestampMonotonic=").and_then(|v| v.parse().ok()),
        uptime_seconds: None,
    })
}
impl Service {
    fn uptime_at(&self, now: u64) -> Option<u64> {
        if !self.running() {
            return None;
        }
        let since = self.active_since_us.filter(|t| *t != 0)?;
        Some(now.checked_sub(since)? / 1_000_000)
    }

    fn running(&self) -> bool {
        self.state == "active"
            && self.sub == "running"
            && self.pid > 0
            && self.invocation.len() == 32
    }
}
impl Resource {
    async fn inspect(&self, policy: &str) -> Item {
        let presence = self.presence();
        let mut actions = vec![];
        if self.cli.is_some() && presence == Presence::Present {
            actions.push(Action::Check);
        }
        let service = match self.unit.as_deref() {
            Some(u) => observe(u).await,
            None => None,
        };
        if self.control
            && let Some(s) = &service
        {
            if s.running() {
                actions.extend([Action::Stop, Action::Restart]);
            } else if matches!(s.state.as_str(), "inactive" | "failed") && s.pid == 0 {
                actions.push(Action::Start);
            }
        }
        let probe = match self.kind {
            Kind::Messaging if self.messaging_web_health => Some(http_health::Probe::Messaging),
            Kind::Hindsight if self.hindsight_health => Some(http_health::Probe::Hindsight),
            _ => None,
        };
        let (listening, responded) = if let Some(port) = self.port {
            let stream = timeout(
                PORT_PROBE_TIMEOUT,
                TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)),
            )
            .await;
            let listening = matches!(stream, Ok(Ok(_)));
            let responded = if let Some(probe) = probe {
                Some(match stream {
                    Ok(Ok(stream)) => timeout(
                        HTTP_HEALTH_TIMEOUT,
                        http_health::responds(stream, port, probe),
                    )
                    .await
                    .unwrap_or(false),
                    _ => false,
                })
            } else {
                None
            };
            (Some(listening), responded)
        } else {
            (None, None)
        };
        let mut item = Item {
            id: self.id.clone(),
            kind: self.kind,
            presence,
            actions,
            unit: self.unit.clone(),
            service,
            listening,
            messaging_web_responded: None,
            hindsight_ready: None,
            mcp_transport: self.mcp_transport,
            revision: String::new(),
            agents: self.agents.clone(),
        };
        let mut hash = Sha256::new();
        hash.update(policy);
        hash.update(serde_json::to_vec(&item).unwrap());
        item.revision = format!("{:x}", hash.finalize());
        // Endpoint response is display evidence, not authority to control a unit.
        match probe {
            Some(http_health::Probe::Messaging) => item.messaging_web_responded = responded,
            Some(http_health::Probe::Hindsight) => item.hindsight_ready = responded,
            None => {}
        }
        // Elapsed time is display data, not a change to action authority.
        if let Some(service) = &mut item.service {
            service.uptime_seconds = monotonic_us().and_then(|now| service.uptime_at(now));
        }
        item
    }
    fn checker(&self) -> Option<Command> {
        let path = self.path.as_ref()?;
        let mut cmd = Command::new(self.cli.as_ref()?);
        cmd.env_clear()
            .env("PATH", "/usr/local/bin:/usr/bin:/bin")
            .env("HOME", std::env::var_os("HOME")?)
            .current_dir("/");
        match self.kind {
            Kind::Home => cmd.args(["verify", "--no-credential-check"]).arg(path),
            Kind::Hermes => cmd.env("HERMES_HOME", path).args(["config", "check"]),
            Kind::OpenClaw => cmd
                .env("OPENCLAW_CONFIG_READONLY", "1")
                .env("OPENCLAW_STATE_DIR", path)
                .env("OPENCLAW_CONFIG_PATH", path.join("openclaw.json"))
                .args(["config", "validate"]),
            Kind::Messaging => cmd.args(["--check-config", "--config"]).arg(path),
            Kind::Router => cmd.arg("--check-config").arg(path),
            _ => return None,
        };
        Some(cmd)
    }
    async fn execute(&self, before: &Item, action: Action) -> Outcome {
        let mut cmd = match action {
            Action::Check => match self.checker() {
                Some(c) => c,
                None => return Outcome::Refused,
            },
            _ => {
                let mut c = systemctl();
                c.args([
                    match action {
                        Action::Start => "start",
                        Action::Stop => "stop",
                        Action::Restart => "restart",
                        _ => unreachable!(),
                    },
                    "--",
                    self.unit.as_deref().unwrap(),
                ]);
                c
            }
        };
        let done = timeout(
            Duration::from_secs(20),
            cmd.kill_on_drop(true)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status(),
        )
        .await;
        let Ok(Ok(status)) = done else {
            return Outcome::Unknown;
        };
        if !status.success() {
            return Outcome::Failed;
        }
        if action == Action::Check {
            return Outcome::Passed;
        }
        let Some(after) = observe(self.unit.as_deref().unwrap()).await else {
            return Outcome::Unknown;
        };
        let verified = if action == Action::Stop {
            after.state == "inactive" && after.pid == 0
        } else {
            after.running() && after.invocation != before.service.as_ref().unwrap().invocation
        };
        if verified {
            Outcome::Verified
        } else {
            Outcome::Unknown
        }
    }
}

pub(crate) fn validate_plan(text: &str, node: &str) -> Result<()> {
    let policy: Policy =
        toml::from_str(text).map_err(|_| anyhow::anyhow!("invalid generated policy"))?;
    validate(&policy, node)
}

fn parse_policy(text: &str, node: &str) -> Result<Policy> {
    let policy: Policy =
        toml::from_str(text).map_err(|_| anyhow::anyhow!("invalid node policy"))?;
    validate(&policy, node)?;
    Ok(policy)
}

fn open_regular_file(path: &Path, name: &str) -> Result<fs::File> {
    // A FIFO without a writer must not block before its type can be checked.
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    ensure!(file.metadata()?.is_file(), "{name} must be a regular file");
    Ok(file)
}

pub(crate) fn read_regular_file(path: &Path, name: &str) -> Result<String> {
    let mut text = String::new();
    open_regular_file(path, name)?.read_to_string(&mut text)?;
    Ok(text)
}

pub(crate) fn policy_ids(file: &Path, node: &str) -> Result<HashSet<String>> {
    policy_text_ids(&read_regular_file(file, "node policy")?, node)
}

pub(crate) fn policy_text_ids(text: &str, node: &str) -> Result<HashSet<String>> {
    let policy = parse_policy(text, node)?;
    Ok(policy.resource.into_iter().map(|r| r.id).collect())
}

/// Offline-only administrative inventory: validate the existing policy
/// schema, but do not admit effect-bearing or executable/provider grants.
/// No path is opened and no resource is probed here.
pub(crate) fn offline_admin_inventory_ids(text: &str, node: &str) -> Result<HashSet<String>> {
    let policy: Policy =
        toml::from_str(text).map_err(|_| anyhow::anyhow!("invalid node policy"))?;
    ensure!(
        policy.hermes_root.is_empty()
            && policy.skillstore_install.is_none()
            && policy.messaging_install_observation.is_none()
            && policy.workboard_ssh_install.is_none()
            && policy.messaging_activation.is_none()
            && policy.product_config.is_empty()
            && policy.remote_install.is_empty()
            && policy.native_install.is_empty()
            && policy.hermes_skillstore_plugin.is_empty()
            && policy.skillstore_backup.is_empty()
            && policy.storage.is_empty()
            && policy.docker.is_none()
            && policy.resource.iter().all(|resource| !resource.control
                && resource.cli.is_none()
                && resource.hermes_plugins.is_none()),
        "administrative offline inventory does not admit unqualified resource grants"
    );
    validate(&policy, node)?;
    Ok(policy
        .resource
        .into_iter()
        .map(|resource| resource.id)
        .collect())
}

pub(crate) fn hermes_skillstore_plugin(
    file: &Path,
    node: &str,
    profile: &hermes::Review,
    request: &crate::hermes_skillstore_plugin::Operation,
) -> crate::hermes_skillstore_plugin::Reply {
    use crate::hermes_skillstore_plugin::{self as plugin, Outcome, Reply};
    let run = || -> Result<_> {
        let mut handle = open_regular_file(file, "node policy")?;
        let stat = rustix::fs::fstat(&handle)?;
        ensure!(stat.st_uid == crate::policy_edit::owner_uid() && stat.st_mode & 0o077 == 0);
        if matches!(request, plugin::Operation::Confirm { .. }) {
            handle.try_lock()?;
        }
        let mut text = String::new();
        (&mut handle).take(1024 * 1024).read_to_string(&mut text)?;
        let policy = parse_policy(&text, node)?;
        let grant = policy
            .hermes_skillstore_plugin
            .iter()
            .find(|g| g.root == profile.root && g.profile == profile.profile)
            .ok_or_else(|| anyhow::anyhow!("not enrolled"))?;
        let root = policy
            .hermes_root
            .iter()
            .find(|r| r.id == grant.root)
            .ok_or_else(|| anyhow::anyhow!("unknown root"))?;
        let expected = hermes::profile_path(&root.path, &profile.profile);
        ensure!(
            policy
                .resource
                .iter()
                .filter(|r| r.kind == Kind::Hermes && r.path.as_ref() == Some(&expected))
                .count()
                == 1
        );
        let retained = hermes::retained_profile(&policy.hermes_root, profile)?;
        plugin::run(grant, &retained, &text, request, || {
            ensure!(read_regular_file(file, "node policy")? == text);
            Ok(())
        })
    };
    match run() {
        Ok((outcome, revision)) => Reply::new(node, profile, outcome, revision),
        Err(_) => Reply::new(node, profile, Outcome::Unavailable, None),
    }
}

pub(crate) fn discover_hermes(
    file: &Path,
    node: &str,
    review: Option<&hermes::Review>,
) -> Result<Discovery> {
    ensure!(
        review.is_none_or(hermes::Review::is_valid),
        "invalid Hermes review selection"
    );
    let text = read_regular_file(file, "node policy")?;
    let policy = parse_policy(&text, node)?;
    let profiles = policy
        .resource
        .iter()
        .filter_map(|r| {
            if r.kind != Kind::Hermes {
                return None;
            }
            Some((r.id.as_str(), r.path.as_deref()?, r.display_name.as_deref()))
        })
        .collect::<Vec<_>>();
    let ids = policy.resource.iter().map(|r| r.id.as_str()).collect();
    let result = hermes::discover(node, &policy.hermes_root, &profiles, &ids, review);
    ensure!(
        read_regular_file(file, "node policy")? == text,
        "node policy changed during discovery"
    );
    Ok(result)
}

pub(crate) fn storage(file: &Path, node: &str) -> Result<disk::Reply> {
    let text = read_regular_file(file, "node policy")?;
    let policy = parse_policy(&text, node)?;
    let reply = disk::observe(node, &policy.storage);
    ensure!(
        read_regular_file(file, "node policy")? == text,
        "node policy changed during storage check"
    );
    Ok(reply)
}

pub(crate) async fn containers(
    file: &Path,
    node: &str,
    request: docker::Operation,
) -> docker::Reply {
    let effect = matches!(request, docker::Operation::Act { .. });
    let policy = std::path::absolute(file)
        .map_err(anyhow::Error::from)
        .and_then(|path| crate::policy_edit::RetainedPolicy::for_operation(&path, effect))
        .and_then(|retained| Ok((parse_policy(&retained.text, node)?.docker, retained)));
    match policy {
        Ok((enrollment, retained)) => {
            docker::dispatch(node, Ok(enrollment), request, || retained.recheck().is_ok()).await
        }
        Err(error) => docker::dispatch(node, Err(error), request, || false).await,
    }
}

fn validate(policy: &Policy, node: &str) -> Result<()> {
    ensure!(
        valid(node) && policy.id == node && policy.resource.len() <= MAX_INVENTORY_RESOURCES,
        "invalid node"
    );
    hermes::validate_roots(&policy.hermes_root)?;
    disk::validate(&policy.storage)?;
    if let Some(docker) = &policy.docker {
        docker.validate()?;
    }
    skillstore_backup::validate(&policy.skillstore_backup, &policy.hermes_root)?;
    let mut plugin_profiles = HashSet::new();
    ensure!(policy.hermes_skillstore_plugin.len() <= 32);
    for entry in &policy.hermes_skillstore_plugin {
        ensure!(entry.valid() && plugin_profiles.insert((&entry.root, &entry.profile)));
        let root = policy
            .hermes_root
            .iter()
            .find(|r| r.id == entry.root)
            .ok_or_else(|| anyhow::anyhow!("unknown Hermes plugin root"))?;
        ensure!(!entry.artifact.starts_with(&root.path) && !root.path.starts_with(&entry.artifact));
    }
    if let Some(install) = &policy.skillstore_install {
        skillstore_install::validate(install)?;
    }
    if let Some(observation) = &policy.messaging_install_observation {
        observation.validate()?;
    }
    if let Some(observation) = &policy.workboard_ssh_install {
        observation.validate()?;
    }
    if let Some(grant) = &policy.messaging_activation {
        grant.validate()?;
    }
    for grant in policy.product_config.values() {
        grant.validate()?;
    }
    for (product, grant) in &policy.remote_install {
        ensure!(
            *product != crate::messaging_artifact::NativeProduct::Workboard,
            "use workboard_ssh_install for Workboard"
        );
        grant.validate()?;
    }
    for (product, grant) in &policy.native_install {
        ensure!(
            *product != crate::messaging_artifact::NativeProduct::Messaging,
            "use the existing messaging_install_observation grant for Messaging"
        );
        grant.validate()?;
    }
    let mut ids = HashSet::new();
    let mut units = HashSet::new();
    for r in &policy.resource {
        if let Some(grant) = &r.hermes_plugins {
            ensure!(
                r.kind == Kind::Hermes,
                "plugin grant needs a Hermes resource"
            );
            let path = r
                .path
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("plugin grant needs a Hermes profile path"))?;
            grant.validate(&policy.hermes_root, path, r.cli.as_deref())?;
        }
        ensure!(
            r.display_name
                .as_deref()
                .is_none_or(|label| r.kind == Kind::Hermes
                    && r.path.is_some()
                    && hermes::valid_label(label)),
            "invalid Hermes display name"
        );
        ensure!(
            valid(&r.id)
                && ids.insert(&r.id)
                && (r.path.is_some()
                    || r.unit.is_some()
                    || r.port.is_some()
                    || r.kind == Kind::Mcp)
                && r.port != Some(0)
                && r.path.as_ref().is_none_or(|p| p.is_absolute())
                && r.agents.len() <= 32
                && r.agents.iter().all(|s| valid(s)),
            "invalid resource"
        );
        ensure!(
            !r.messaging_web_health || r.kind == Kind::Messaging && r.port.is_some(),
            "Messaging web health needs a messaging resource and port"
        );
        ensure!(
            !r.hindsight_health || r.kind == Kind::Hindsight && r.port.is_some(),
            "Hindsight health needs a hindsight resource and port"
        );
        if r.kind == Kind::Mcp {
            ensure!(
                r.mcp_transport.is_some()
                    && r.path.is_none()
                    && r.cli.is_none()
                    && !r.control
                    && (r.mcp_transport != Some(McpTransport::Stdio) || r.port.is_none()),
                "MCP registration needs a transport and permits only read-only observations"
            );
        } else {
            ensure!(
                r.mcp_transport.is_none(),
                "MCP transport needs an MCP resource"
            );
        }
        if r.kind == Kind::Manager {
            ensure!(
                r.port.is_some()
                    && r.unit.is_none()
                    && r.path.is_none()
                    && r.cli.is_none()
                    && r.agents.is_empty(),
                "manager only supports a port probe"
            );
        }
        if let Some(u) = &r.unit {
            ensure!(
                units.insert(u)
                    && u.strip_suffix(".service").is_some_and(|s| !s.is_empty()
                        && s.len() < 200
                        && s.as_bytes()[0].is_ascii_alphanumeric()
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._@-".contains(&b))),
                "invalid unit"
            );
        } else {
            ensure!(!r.control, "control needs a unit");
        }
        if let Some(c) = &r.cli {
            ensure!(
                c.is_absolute() && r.checker().is_some(),
                "unsupported check"
            );
        }
    }
    Ok(())
}

/// Local Manager grant only; the SSH operation uses a distinct policy field.
fn native_grant(
    policy: &Policy,
    product: crate::messaging_artifact::NativeProduct,
) -> Option<&crate::messaging_artifact::ObservationPolicy> {
    use crate::messaging_artifact::NativeProduct;
    if product == NativeProduct::Messaging {
        policy.messaging_install_observation.as_ref()
    } else {
        policy.native_install.get(&product)
    }
}

pub(crate) fn native_install_status(
    file: &Path,
    node: &str,
    product: crate::messaging_artifact::NativeProduct,
) -> Result<crate::messaging_artifact::Status> {
    use crate::messaging_artifact::{Observation, Status};
    crate::policy_edit::with_install_policy(file, false, |text| {
        let policy = parse_policy(text, node)?;
        Ok(match native_grant(&policy, product) {
            Some(grant) => crate::messaging_artifact::observe(product, grant),
            None => Status::new(product, Observation::NotEnrolled, None),
        })
    })
}

pub(crate) struct NativeReview {
    policy_revision: String,
    pub(crate) binding: crate::messaging_artifact::InstallBinding,
}

pub(crate) fn review_local_native_install(
    file: &Path,
    node: &str,
    product: crate::messaging_artifact::NativeProduct,
) -> Result<NativeReview> {
    use sha2::{Digest, Sha256};
    let retained = crate::policy_edit::RetainedPolicy::backup(file)?;
    let policy = parse_policy(&retained.text, node)?;
    let grant = native_grant(&policy, product)
        .ok_or_else(|| anyhow::anyhow!("native installation not enrolled"))?;
    let binding = crate::messaging_artifact::review_install(product, grant)?;
    retained.recheck()?;
    Ok(NativeReview {
        policy_revision: format!("{:x}", Sha256::digest(retained.text.as_bytes())),
        binding,
    })
}

pub(crate) fn confirm_local_native_install(
    file: &Path,
    node: &str,
    product: crate::messaging_artifact::NativeProduct,
    review: &NativeReview,
    active_owner: impl FnOnce() -> Result<()>,
) -> Result<()> {
    use sha2::{Digest, Sha256};
    let retained = crate::policy_edit::RetainedPolicy::for_operation(file, true)?;
    ensure!(
        format!("{:x}", Sha256::digest(retained.text.as_bytes())) == review.policy_revision,
        "native install policy changed since review"
    );
    let policy = parse_policy(&retained.text, node)?;
    let grant = native_grant(&policy, product)
        .ok_or_else(|| anyhow::anyhow!("native installation not enrolled"))?;
    crate::messaging_artifact::confirm_install(product, grant, &review.binding, || {
        retained.recheck()?;
        active_owner()
    })
}

pub(crate) fn skillstore_install(
    file: &Path,
    node: &str,
    request: InstallOperation,
) -> Result<skillstore_install::Reply> {
    crate::policy_edit::with_install_policy(
        file,
        matches!(request, InstallOperation::Confirm { .. }),
        |text| {
            let policy = parse_policy(text, node)?;
            let install = policy
                .skillstore_install
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("Skillstore installation is not enrolled"))?;
            skillstore_install::dispatch(node, install, request)
        },
    )
}

pub(crate) async fn skillstore_backup(
    file: &Path,
    node: &str,
    request: BackupCall,
) -> skillstore_backup::Reply {
    use skillstore_backup::{Failure, Reply, Response};
    let response = if !valid(node) || !request.valid() {
        Response::Failure {
            failure: Failure::Rejected,
        }
    } else {
        match crate::policy_edit::RetainedPolicy::backup(file)
            .and_then(|retained| Ok((parse_policy(&retained.text, node)?, retained)))
        {
            Ok((policy, retained)) => {
                skillstore_backup::run(
                    node,
                    &retained,
                    &policy.hermes_root,
                    &policy.skillstore_backup,
                    request,
                )
                .await
            }
            Err(_) => Response::Failure {
                failure: Failure::Unavailable,
            },
        }
    };
    Reply {
        node: node.into(),
        response,
    }
}

async fn inventory_probes<T, F>(probes: impl IntoIterator<Item = F>) -> Result<Vec<T>>
where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let mut probes = probes.into_iter().enumerate().fuse();
    let mut running = JoinSet::new();
    let mut items = Vec::new();
    loop {
        while running.len() < INVENTORY_CONCURRENCY {
            let Some((index, probe)) = probes.next() else {
                break;
            };
            items.push(None);
            running.spawn(async move { (index, probe.await) });
        }
        let Some(done) = running.join_next().await else {
            break;
        };
        let (index, item) = done?;
        items[index] = Some(item);
    }
    Ok(items.into_iter().map(Option::unwrap).collect())
}

pub(crate) async fn hermes_plugins(
    file: &Path,
    node: &str,
    resource: &str,
    operation: crate::hermes_plugins::Operation,
) -> crate::hermes_plugins::Reply {
    use crate::hermes_plugins::{Outcome, Reply};
    let Ok(path) = std::path::absolute(file) else {
        return Reply::empty(node, resource, Outcome::Unavailable);
    };
    let Ok(retained) = crate::policy_edit::RetainedPolicy::for_operation(&path, operation.effect())
    else {
        return Reply::empty(node, resource, Outcome::Unavailable);
    };
    let Ok(policy) = parse_policy(&retained.text, node) else {
        return Reply::empty(node, resource, Outcome::Unavailable);
    };
    if !operation.valid() || !valid(resource) {
        return Reply::empty(node, resource, Outcome::Refused);
    }
    let Some(item) = policy
        .resource
        .into_iter()
        .find(|item| item.id == resource && item.kind == Kind::Hermes)
    else {
        return Reply::empty(node, resource, Outcome::NotEnrolled);
    };
    let (Some(home), Some(enrollment)) = (item.path, item.hermes_plugins) else {
        return Reply::empty(node, resource, Outcome::NotEnrolled);
    };
    crate::hermes_plugins::run(
        crate::hermes_plugins::Target {
            node,
            resource,
            home: &home,
            cli: item.cli,
            enrollment,
            roots: &policy.hermes_root,
            policy: &retained,
        },
        operation,
    )
    .await
}

pub async fn dispatch(file: &Path, request: Request) -> Result<Reply> {
    let mut handle = open_regular_file(file, "node policy")?;
    if matches!(request, Request::Act { .. }) {
        handle.try_lock()?;
    }
    let mut text = String::new();
    handle.read_to_string(&mut text)?;
    let node = match &request {
        Request::Inventory { node } | Request::Act { node, .. } => node.clone(),
        Request::Storage { .. }
        | Request::Docker { .. }
        | Request::DiscoverHermes { .. }
        | Request::HermesPlugins { .. }
        | Request::SkillstoreInstall { .. }
        | Request::HermesSkillstorePlugin { .. }
        | Request::SkillstoreBackup { .. }
        | Request::WorkboardInstall { .. }
        | Request::RemoteInstall { .. }
        | Request::MessagingActivation { .. }
        | Request::ProductConfig { .. } => {
            anyhow::bail!("expected an inventory or service request")
        }
    };
    let policy = parse_policy(&text, &node)?;
    let mut resources = Vec::new();
    let mut outcome = None;
    match request {
        Request::Inventory { .. } => {
            let text: Arc<str> = text.into();
            resources = inventory_probes(policy.resource.into_iter().map(|resource| {
                let text = text.clone();
                async move { resource.inspect(&text).await }
            }))
            .await?;
        }
        Request::Storage { .. }
        | Request::Docker { .. }
        | Request::DiscoverHermes { .. }
        | Request::HermesPlugins { .. }
        | Request::SkillstoreInstall { .. }
        | Request::HermesSkillstorePlugin { .. }
        | Request::SkillstoreBackup { .. }
        | Request::WorkboardInstall { .. }
        | Request::RemoteInstall { .. }
        | Request::MessagingActivation { .. }
        | Request::ProductConfig { .. } => unreachable!(),
        Request::Act {
            id,
            action,
            revision,
            ..
        } => {
            let r = policy
                .resource
                .iter()
                .find(|r| r.id == id)
                .ok_or_else(|| anyhow::anyhow!("unknown resource"))?;
            let item = r.inspect(&text).await;
            outcome = Some(
                if revision != item.revision
                    || !item.actions.contains(&action)
                    || read_regular_file(file, "node policy")? != text
                {
                    Outcome::Refused
                } else {
                    r.execute(&item, action).await
                },
            );
        }
    }
    Ok(Reply {
        node,
        resources,
        outcome,
    })
}

#[test]
fn uptime_requires_a_running_unit_and_a_plausible_monotonic_timestamp() {
    let mut service = Service {
        state: "active".into(),
        sub: "running".into(),
        pid: 12,
        restarts: 0,
        invocation: "1".repeat(32),
        unit_file_state: None,
        active_since_us: Some(100),
        uptime_seconds: None,
    };
    assert_eq!(service.uptime_at(99), None);
    assert_eq!(service.uptime_at(100), Some(0));
    assert_eq!(service.uptime_at(2_000_099), Some(1));
    service.active_since_us = Some(0);
    assert_eq!(service.uptime_at(3_000_000), None);
    service.active_since_us = None;
    assert_eq!(service.uptime_at(3_000_000), None);
    service.active_since_us = Some(100);
    for state in ["inactive", "failed", "activating"] {
        service.state = state.into();
        assert_eq!(service.uptime_at(3_000_000), None);
    }
}

#[tokio::test]
async fn inventory_probes_refill_within_the_limit_and_preserve_input_order() {
    use std::{cell::Cell, future::poll_fn, pin::pin, task::Poll};
    use tokio::sync::oneshot;

    const LIMIT: usize = 16;
    let scheduled = Cell::new(0);
    let (last_finished, release_first) = oneshot::channel();
    let (mut last_finished, mut release_first) = (Some(last_finished), Some(release_first));
    let mut inventory = pin!(inventory_probes((0..=LIMIT).map(|index| {
        scheduled.set(scheduled.get() + 1);
        let wait = if index == 0 {
            release_first.take()
        } else {
            None
        };
        let release = if index == LIMIT {
            last_finished.take()
        } else {
            None
        };
        async move {
            // The queued probe must complete before the first probe can finish.
            if let Some(wait) = wait {
                wait.await.unwrap();
            }
            if let Some(release) = release {
                release.send(()).unwrap();
            }
            index
        }
    })));

    poll_fn(|cx| {
        assert!(inventory.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    assert_eq!(scheduled.get(), LIMIT);
    let items = timeout(Duration::from_secs(2), inventory)
        .await
        .expect("a queued probe should not wait for the first probe")
        .unwrap();
    assert_eq!(items, (0..=LIMIT).collect::<Vec<_>>());
}
