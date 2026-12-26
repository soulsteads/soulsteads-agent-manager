mod backup;
mod docker;
use crate::hermes::{Discovery, Review};
use crate::node::{
    INVENTORY_PROBE_BUDGET, MAX_INVENTORY_RESOURCES, Reply, Request, read_regular_file, valid,
};
use crate::paths::ManagerPaths;
use crate::skillstore_install::{
    Operation as InstallOperation, Outcome as InstallOutcome, Reply as InstallReply,
};
use crate::vault::{Access, SshRefusal};
use anyhow::{Result, ensure};
pub(crate) use backup::{
    NotDispatched as BackupNotDispatched, Route as BackupRoute, guard_backup_child,
};
use serde::Deserialize;
#[cfg(feature = "vault")]
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
    time::timeout,
};

const SSH_CONNECT_TIMEOUT_SECS: u64 = 5;

fn rpc_timeout(inventory: bool) -> Duration {
    if inventory {
        // Allow time beyond the probe and SSH handshake budgets for startup and reply I/O.
        INVENTORY_PROBE_BUDGET + Duration::from_secs(SSH_CONNECT_TIMEOUT_SECS + 7)
    } else {
        Duration::from_secs(32)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fleet {
    pub machine: Vec<Machine>,
    #[serde(default)]
    pub app: Vec<Integration>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Machine {
    pub id: String,
    pub hostname: Option<String>,
    pub local: Option<PathBuf>,
    pub ssh: Option<String>,
    #[serde(default)]
    pub group: String,
    pub vault_ssh: Option<SshTarget>,
}

#[derive(Clone, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SshTarget {
    pub host: String,
    pub user: String,
    pub port: u16,
    pub host_key: String,
}

impl SshTarget {
    pub(crate) fn canonical_host(host: &str) -> String {
        host.parse::<std::net::IpAddr>()
            .map(|ip| ip.to_string())
            .unwrap_or_else(|_| host.to_ascii_lowercase())
    }

    pub(crate) fn valid(&self) -> bool {
        let host = &self.host;
        self.port != 0
            && valid(&self.user)
            && !self.user.starts_with('-')
            && !host.is_empty()
            && host.len() <= 253
            && !host.starts_with('-')
            && (host.parse::<std::net::IpAddr>().is_ok()
                || host.split('.').all(|part| {
                    !part.is_empty()
                        && part.len() <= 63
                        && part
                            .as_bytes()
                            .first()
                            .is_some_and(u8::is_ascii_alphanumeric)
                        && part
                            .as_bytes()
                            .last()
                            .is_some_and(u8::is_ascii_alphanumeric)
                        && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                }))
            && valid_public_key(&self.host_key)
    }

    #[cfg(feature = "vault")]
    pub(crate) fn digest(&self, machine: &str) -> String {
        format!(
            "{:x}",
            Sha256::digest(format!(
                "{machine}\0{}\0{}\0{}\0{}",
                self.host, self.port, self.user, self.host_key
            ))
        )
    }

    #[cfg(feature = "vault")]
    fn decoded_host_key(&self) -> Option<(&str, Vec<u8>)> {
        use base64::{
            Engine,
            engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
        };
        let (declared, key) = self.host_key.split_once(' ')?;
        let bytes = STANDARD
            .decode(key)
            .or_else(|_| STANDARD_NO_PAD.decode(key))
            .ok()?;
        Some((declared, bytes))
    }

    #[cfg(feature = "vault")]
    pub(crate) fn parsed_host_fingerprint(&self) -> Option<String> {
        if !valid_public_key(&self.host_key) {
            return None;
        }
        let (declared, key) = self.decoded_host_key()?;
        // Parse the entire binary key, not just its Base64 and algorithm header.
        let parsed = ssh_key::PublicKey::from_bytes(&key).ok()?;
        // The parser canonicalizes RSA signature aliases, so also verify the
        // serialized key matches the original encoding used for the host pin.
        if parsed.algorithm().as_str() != declared || parsed.to_bytes().ok()? != key {
            return None;
        }
        Some(parsed.fingerprint(ssh_key::HashAlg::Sha256).to_string())
    }

    #[cfg(feature = "vault")]
    pub(crate) fn host_fingerprint(&self) -> Option<String> {
        use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
        self.parsed_host_fingerprint().or_else(|| {
            // Legacy manual fleet.toml registrations keep their original behavior.
            // Persisted web enrollments must pass parsed_host_fingerprint on load.
            let (_, key) = self.decoded_host_key()?;
            Some(format!(
                "SHA256:{}",
                STANDARD_NO_PAD.encode(Sha256::digest(key))
            ))
        })
    }
}

pub(crate) fn valid_public_key(key: &str) -> bool {
    let mut parts = key.split(' ');
    let (Some(kind), Some(bytes), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    matches!(
        kind,
        "ssh-ed25519"
            | "ssh-rsa"
            | "ecdsa-sha2-nistp256"
            | "ecdsa-sha2-nistp384"
            | "ecdsa-sha2-nistp521"
    ) && (32..=4096).contains(&bytes.len())
        && bytes
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='))
}
/// Static metadata only; intentionally excludes transport-capable machines.
pub(crate) struct OfflineAdminInventory {
    pub local: Vec<(String, PathBuf)>,
    pub app: Vec<Integration>,
}

impl Fleet {
    pub fn load(paths: &ManagerPaths) -> Result<Self> {
        let file = read_regular_file(&paths.config().join("fleet.toml"), "fleet.toml")?;
        let mut fleet: Self =
            toml::from_str(&file).map_err(|_| anyhow::anyhow!("invalid fleet.toml"))?;
        for entry in crate::enrollment::read(paths.state())? {
            fleet.add_enrollment(&entry)?;
        }
        fleet.validate()?;
        Ok(fleet)
    }

    /// Parse the admitted static inventory, without importing service-owned
    /// SSH registrations or returning a transport-capable system configuration.
    pub(crate) fn offline_admin_inventory(text: &str) -> Result<OfflineAdminInventory> {
        let fleet: Self =
            toml::from_str(text).map_err(|_| anyhow::anyhow!("invalid fleet.toml"))?;
        fleet.validate()?;
        ensure!(
            fleet.machine.iter().all(|machine| machine.local.is_some()
                && machine.ssh.is_none()
                && machine.vault_ssh.is_none()),
            "administrative offline inventory does not admit SSH"
        );
        ensure!(
            fleet
                .app
                .iter()
                .all(|app| app.router_dashboard_key.is_none()
                    && app.router_dashboard_socket.is_none()),
            "administrative offline inventory does not admit Vault launch"
        );
        Ok(OfflineAdminInventory {
            local: fleet
                .machine
                .into_iter()
                .map(|machine| {
                    let local = machine
                        .local
                        .ok_or_else(|| anyhow::anyhow!("local policy required"))?;
                    Ok((machine.id, local))
                })
                .collect::<Result<_>>()?,
            app: fleet.app,
        })
    }

    pub(crate) fn add_enrollment(&mut self, entry: &crate::enrollment::Enrollment) -> Result<()> {
        entry.validate()?;
        ensure!(self.machine.len() < 64, "too many machines");
        let host = SshTarget::canonical_host(&entry.target.host);
        ensure!(
            self.machine.iter().all(|machine| machine.id != entry.id
                && machine.vault_ssh.as_ref().is_none_or(|target| {
                    SshTarget::canonical_host(&target.host) != host
                        || target.port != entry.target.port
                        || target.user != entry.target.user
                })),
            "machine ID or Vault SSH destination already registered"
        );
        self.machine.push(Machine {
            id: entry.id.clone(),
            hostname: Some(entry.target.host.clone()),
            local: None,
            ssh: Some(entry.id.clone()),
            group: entry.group.clone(),
            vault_ssh: Some(entry.target.clone()),
        });
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        let mut seen = HashSet::new();
        ensure!(
            (1..=64).contains(&self.machine.len()),
            "expected 1–64 machines"
        );
        for m in &self.machine {
            ensure!(
                valid(&m.id) && seen.insert(&m.id) && (m.group.is_empty() || valid(&m.group)),
                "invalid machine ID or group"
            );
            match (&m.local, &m.ssh) {
                (Some(p), None) if p.is_absolute() => {}
                (None, Some(alias)) if valid(alias) => {}
                _ => anyhow::bail!("set one absolute local policy or SSH alias"),
            }
            if let Some(target) = &m.vault_ssh {
                ensure!(
                    m.ssh.is_some() && target.valid(),
                    "invalid vault SSH target for {}",
                    m.id
                );
                #[cfg(feature = "vault")]
                ensure!(
                    target.host_fingerprint().is_some(),
                    "invalid vault SSH host key for {}",
                    m.id
                );
            }
        }
        ensure!(self.app.len() <= 128, "too many applications");
        let mut launch_targets = HashSet::new();
        for app in &self.app {
            ensure!(
                seen.contains(&app.node)
                    && valid(&app.resource)
                    && !app.name.trim().is_empty()
                    && app.name.len() <= 64,
                "invalid app binding"
            );
            app.endpoint()?;
            if app.router_dashboard_key.is_some() || app.router_dashboard_socket.is_some() {
                ensure!(
                    app.router_dashboard_key.is_some()
                        && (app.router_dashboard_socket.is_none() || app.launch_socket().is_some())
                        && app.router_launch_port().is_some()
                        && !app.embed
                        && self.machine.iter().any(|m| m.id == app.node && m.local.is_some())
                        && launch_targets.insert((&app.node, &app.resource))
                        && self.app.iter().filter(|other| other.node == app.node
                            && other.resource == app.resource).count() == 1,
                    "Router key launch needs a Vault key and one non-embedded local dashboard binding; when set, the socket must be an absolute launch.sock path"
                );
            }
        }
        Ok(())
    }
}
impl Machine {
    pub(crate) fn admit_effect(&self, access: Access<'_>) -> std::result::Result<(), SshRefusal> {
        let Some(target) = &self.vault_ssh else {
            return Ok(());
        };
        #[cfg(feature = "vault")]
        return access
            .vault
            .permits_ssh(access.session, &self.id, target)
            .map_err(Into::into);
        #[cfg(not(feature = "vault"))]
        {
            let _ = (access, target);
            Err(SshRefusal::Disabled)
        }
    }

    pub async fn skillstore_install(
        &self,
        paths: &ManagerPaths,
        access: Access<'_>,
        request: InstallOperation,
    ) -> Result<InstallReply> {
        let preview = matches!(request, InstallOperation::Preview);
        let (ticket, deadline) = match &request {
            InstallOperation::Confirm { ticket, .. } => (Some(*ticket), Duration::from_secs(65)),
            InstallOperation::Readback { ticket } => (Some(*ticket), Duration::from_secs(12)),
            _ => (None, Duration::from_secs(12)),
        };
        let bytes = self
            .exchange(
                paths,
                access,
                Request::SkillstoreInstall {
                    node: self.id.clone(),
                    request,
                },
                deadline,
            )
            .await?;
        let reply: InstallReply = serde_json::from_slice(&bytes)?;
        ensure!(
            reply.node == self.id
                && reply.ticket == ticket
                && valid_revision(&reply.artifact_sha256)
                && reply
                    .replaces_sha256
                    .as_deref()
                    .is_none_or(|pin| valid_revision(pin) && pin != reply.artifact_sha256)
                && (reply.revision.is_some()
                    == (preview && reply.outcome == InstallOutcome::Ready))
                && reply.revision.as_deref().is_none_or(valid_revision)
                && (ticket.is_none() || reply.outcome != InstallOutcome::Ready)
                && (reply.outcome != InstallOutcome::Verified
                    || (reply.executable_verified
                        && reply.registry_initialized
                        && reply.unit_present)),
            "wrong Skillstore installation reply"
        );
        Ok(reply)
    }

    pub(crate) async fn workboard_install(
        &self,
        paths: &ManagerPaths,
        access: Access<'_>,
        request: crate::node::workboard_install::Operation,
    ) -> Result<crate::node::workboard_install::Outcome> {
        use crate::node::workboard_install::{Operation, Reply};
        ensure!(
            (self.ssh.is_some() || self.vault_ssh.is_some()) && self.local.is_none(),
            "expected an enrolled SSH host"
        );
        let deadline = if matches!(request, Operation::Confirm { .. }) {
            self.admit_effect(access)?;
            Duration::from_secs(65)
        } else {
            Duration::from_secs(12)
        };
        let bytes = self
            .exchange(
                paths,
                access,
                Request::WorkboardInstall {
                    node: self.id.clone(),
                    request: request.clone(),
                },
                deadline,
            )
            .await?;
        let reply: Reply = serde_json::from_slice(&bytes)?;
        ensure!(
            reply.valid_for(&self.id, &request),
            "wrong Workboard installation reply"
        );
        Ok(reply.result)
    }

    pub async fn hermes_skillstore_plugin(
        &self,
        paths: &ManagerPaths,
        access: Access<'_>,
        profile: Review,
        request: crate::hermes_skillstore_plugin::Operation,
    ) -> Result<crate::hermes_skillstore_plugin::Reply> {
        let preview = matches!(
            request,
            crate::hermes_skillstore_plugin::Operation::Preview {}
        );
        let req = Request::HermesSkillstorePlugin {
            node: self.id.clone(),
            profile: profile.clone(),
            request,
        };
        let bytes = self
            .exchange(paths, access, req, Duration::from_secs(12))
            .await?;
        let reply: crate::hermes_skillstore_plugin::Reply = serde_json::from_slice(&bytes)?;
        ensure!(
            reply.validate(&self.id, &profile, preview),
            "wrong Hermes profile plugin response"
        );
        Ok(reply)
    }

    async fn exchange(
        &self,
        paths: &ManagerPaths,
        access: Access<'_>,
        req: Request,
        deadline: Duration,
    ) -> Result<Vec<u8>> {
        #[cfg(feature = "vault")]
        if let Some(target) = &self.vault_ssh {
            return crate::vault::ssh_exchange(
                paths.state(),
                access,
                &self.id,
                target,
                req,
                deadline,
            )
            .await;
        }
        #[cfg(not(feature = "vault"))]
        self.admit_effect(access)?;
        let mut cmd = if let Some(file) = &self.local {
            let mut cmd = Command::new(std::env::current_exe()?);
            cmd.arg("node").arg(file);
            cmd
        } else {
            let mut cmd = Command::new("/usr/bin/ssh");
            cmd.arg("-F").arg(paths.config().join("ssh_config")).args([
                "-T",
                "-oBatchMode=yes",
                "-oForwardAgent=no",
                "-oForwardX11=no",
                "-oClearAllForwardings=yes",
                "-oStrictHostKeyChecking=yes",
                "-oUpdateHostKeys=no",
                &format!("-oConnectTimeout={SSH_CONNECT_TIMEOUT_SECS}"),
                "-oControlPath=none",
                "-oIdentitiesOnly=yes",
                "--",
                self.ssh.as_deref().unwrap(),
                "soulsteads-manager-node",
            ]);
            cmd
        };
        exchange_child(spawn_exchange(&mut cmd)?, req, deadline).await
    }

    pub async fn call(
        &self,
        paths: &ManagerPaths,
        access: Access<'_>,
        req: Request,
    ) -> Result<Reply> {
        let inventory = matches!(req, Request::Inventory { .. });
        let bytes = self
            .exchange(paths, access, req, rpc_timeout(inventory))
            .await?;
        let reply: Reply = serde_json::from_slice(&bytes)?;
        ensure!(
            reply.node == self.id
                && reply.outcome.is_none() == inventory
                && (if inventory {
                    (1..=MAX_INVENTORY_RESOURCES).contains(&reply.resources.len())
                } else {
                    reply.resources.is_empty()
                }),
            "wrong response"
        );
        let mut ids = HashSet::new();
        for r in &reply.resources {
            ensure!(
                valid(&r.id)
                    && ids.insert(&r.id)
                    && r.revision.len() == 64
                    && r.revision.bytes().all(|b| b.is_ascii_hexdigit()),
                "invalid resource"
            );
        }
        Ok(reply)
    }

    pub async fn storage(
        &self,
        paths: &ManagerPaths,
        access: Access<'_>,
    ) -> Result<crate::disk::Reply> {
        let budget = Duration::from_secs(if self.ssh.is_some() { 9 } else { 3 });
        let request = Request::Storage {
            node: self.id.clone(),
        };
        let bytes = self.exchange(paths, access, request, budget).await?;
        let reply: crate::disk::Reply = serde_json::from_slice(&bytes)?;
        ensure!(reply.valid_for(&self.id), "invalid storage response");
        Ok(reply)
    }

    pub async fn hermes_plugins(
        &self,
        paths: &ManagerPaths,
        access: Access<'_>,
        resource: &str,
        operation: crate::hermes_plugins::Operation,
    ) -> Result<crate::hermes_plugins::Reply> {
        if operation.effect() {
            self.admit_effect(access)?;
        }
        let request = Request::HermesPlugins {
            node: self.id.clone(),
            resource: resource.to_owned(),
            request: operation.clone(),
        };
        let bytes = self
            .exchange(paths, access, request, Duration::from_secs(24))
            .await?;
        let reply: crate::hermes_plugins::Reply = serde_json::from_slice(&bytes)?;
        ensure!(
            reply.valid_for(&self.id, resource, &operation),
            "invalid plugin response"
        );
        Ok(reply)
    }

    pub async fn discover_hermes(
        &self,
        paths: &ManagerPaths,
        access: Access<'_>,
        review: Option<Review>,
    ) -> Result<Discovery> {
        let req = Request::DiscoverHermes {
            node: self.id.clone(),
            review: review.clone(),
        };
        let bytes = self
            .exchange(paths, access, req, Duration::from_secs(12))
            .await?;
        let reply: Discovery = serde_json::from_slice(&bytes)?;
        ensure!(
            reply.validate(&self.id, review.as_ref()),
            "wrong Hermes discovery response"
        );
        Ok(reply)
    }
}

pub(crate) fn spawn_exchange(cmd: &mut Command) -> std::io::Result<Child> {
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
}

#[derive(Debug)]
struct NodeFailed;

impl std::fmt::Display for NodeFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("node failed")
    }
}

impl std::error::Error for NodeFailed {}

#[derive(Debug)]
struct NodeReplyTooLarge;

impl std::fmt::Display for NodeReplyTooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("node response too large")
    }
}

impl std::error::Error for NodeReplyTooLarge {}

pub(crate) async fn exchange_child(
    mut child: Child,
    req: Request,
    deadline: Duration,
) -> Result<Vec<u8>> {
    let limit = if matches!(req, Request::SkillstoreBackup { .. }) {
        crate::skillstore_backup::MAX_REPLY
    } else {
        524288
    };
    timeout(deadline, async {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(&req)?)
            .await?;
        let mut bytes = Vec::new();
        child
            .stdout
            .take()
            .unwrap()
            .take((limit + 1) as u64)
            .read_to_end(&mut bytes)
            .await?;
        ensure!(bytes.len() <= limit, NodeReplyTooLarge);
        ensure!(child.wait().await?.success(), NodeFailed);
        Ok(bytes)
    })
    .await?
}
pub(crate) fn valid_revision(revision: &str) -> bool {
    revision.len() == 64
        && revision
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Integration {
    pub node: String,
    pub resource: String,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub embed: bool,
    #[serde(default, skip_serializing)]
    pub router_dashboard_key: Option<uuid::Uuid>,
    #[serde(default, skip_serializing)]
    pub router_dashboard_socket: Option<PathBuf>,
}
impl Integration {
    pub(crate) fn launch_socket(&self) -> Option<&Path> {
        let path = self.router_dashboard_socket.as_deref()?;
        (path.is_absolute()
            && path.file_name().is_some_and(|name| name == "launch.sock")
            && !path
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir)))
        .then_some(path)
    }

    pub(crate) fn router_launch_port(&self) -> Option<u16> {
        let url = self.endpoint().ok()?;
        (url.scheme() == "http"
            && url.host_str() == Some("127.0.0.1")
            && url.path() == "/dashboard")
            .then(|| url.port().filter(|port| *port != 0))
            .flatten()
    }
    pub fn endpoint(&self) -> Result<url::Url> {
        let u = url::Url::parse(&self.url).map_err(|_| anyhow::anyhow!("invalid app URL"))?;
        ensure!(
            self.url.len() <= 1024
                && u.as_str() == self.url
                && u.username().is_empty()
                && u.password().is_none()
                && u.query().is_none()
                && u.fragment().is_none()
                && (u.scheme() == "https"
                    || u.scheme() == "http"
                        && matches!(u.host_str(), Some("127.0.0.1" | "localhost"))),
            "use canonical HTTPS or loopback app URLs without credentials, queries or fragments"
        );
        Ok(u)
    }
}
#[test]
fn inventory_rpc_deadline_covers_full_probe_and_ssh_budgets() {
    let deadline = rpc_timeout(true);
    assert!(
        deadline > INVENTORY_PROBE_BUDGET + Duration::from_secs(SSH_CONNECT_TIMEOUT_SECS),
        "inventory deadline {deadline:?} cannot cover the probes and SSH"
    );
    assert!(deadline <= Duration::from_secs(45));
    assert_eq!(rpc_timeout(false), Duration::from_secs(32));
}

#[test]
fn only_direct_trusted_destinations() {
    for (url, ok) in [
        ("http://127.0.0.1:3420/chat", true),
        ("https://chat.example/", true),
        ("https://someone@chat.example/", false),
        ("http://chat.example/", false),
        ("https://chat.example/?access=hidden", false),
        ("javascript:void(0)", false),
    ] {
        let app = Integration {
            url: url.into(),
            node: "east".into(),
            resource: "chat".into(),
            name: "chat".into(),
            embed: true,
            router_dashboard_key: None,
            router_dashboard_socket: None,
        };
        assert_eq!(app.endpoint().is_ok(), ok);
    }
}

#[test]
fn router_launch_targets_only_the_canonical_local_dashboard() {
    for (url, port) in [
        ("http://127.0.0.1:4012/dashboard", Some(4012)),
        ("http://127.0.0.1:80/dashboard", None),
        ("http://localhost:4012/dashboard", None),
        ("https://127.0.0.1:4012/dashboard", None),
        ("http://127.0.0.1:4012/dashboard?key=1", None),
        ("http://127.0.0.1:4012/dashboard/", None),
        ("http://127.0.0.1:4012/dashboard#key", None),
        ("https://example.test/dashboard", None),
    ] {
        let binding = Integration {
            url: url.into(),
            node: "local".into(),
            resource: "router".into(),
            name: "Router".into(),
            embed: false,
            router_dashboard_key: Some(uuid::Uuid::nil()),
            router_dashboard_socket: None,
        };
        assert_eq!(binding.router_launch_port(), port, "{url}");
    }
}
