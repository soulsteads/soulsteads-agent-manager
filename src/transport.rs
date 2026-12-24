mod backup;
mod docker;
use crate::hermes::{Discovery, Review};
use crate::node::{
    INVENTORY_PROBE_BUDGET, MAX_INVENTORY_RESOURCES, Reply, Request, read_regular_file, valid,
};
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SshTarget {
    pub host: String,
    pub user: String,
    pub port: u16,
    pub host_key: String,
}

impl SshTarget {
    fn valid(&self) -> bool {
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
    pub(crate) fn host_fingerprint(&self) -> Option<String> {
        use base64::{
            Engine,
            engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
        };
        let (_, key) = self.host_key.split_once(' ')?;
        let key = STANDARD
            .decode(key)
            .or_else(|_| STANDARD_NO_PAD.decode(key))
            .ok()?;
        Some(format!(
            "SHA256:{}",
            STANDARD_NO_PAD.encode(Sha256::digest(key))
        ))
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
impl Fleet {
    pub fn load(root: &Path) -> Result<Self> {
        let file = read_regular_file(&root.join("fleet.toml"), "fleet.toml")?;
        let fleet: Self =
            toml::from_str(&file).map_err(|_| anyhow::anyhow!("invalid fleet.toml"))?;
        let mut seen = HashSet::new();
        ensure!(
            (1..=64).contains(&fleet.machine.len()),
            "expected 1–64 machines"
        );
        for m in &fleet.machine {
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
        ensure!(fleet.app.len() <= 128, "too many applications");
        let mut launch_targets = HashSet::new();
        for app in &fleet.app {
            ensure!(
                seen.contains(&app.node)
                    && valid(&app.resource)
                    && !app.name.trim().is_empty()
                    && app.name.len() <= 64,
                "invalid app binding"
            );
            app.endpoint()?;
            if app.vault_launch.is_some() || app.has_legacy_launch() {
                let fields = app.launch_fields();
                ensure!(
                    fields.is_some_and(|(product, _, socket)| {
                        app.launch_port(product).is_some()
                            && socket.is_none_or(valid_launch_socket)
                    })
                        && !app.embed
                        && fleet.machine.iter().any(|m| m.id == app.node && m.local.is_some())
                        && launch_targets.insert((&app.node, &app.resource))
                        && fleet.app.iter().filter(|other| other.node == app.node
                            && other.resource == app.resource).count() == 1,
                    "Vault launch needs one explicit key and one non-embedded local product binding; when set, the socket must be an absolute launch.sock path"
                );
            }
        }
        Ok(fleet)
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
        root: &Path,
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
                root,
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
    pub async fn hermes_skillstore_plugin(
        &self,
        root: &Path,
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
            .exchange(root, access, req, Duration::from_secs(12))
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
        root: &Path,
        access: Access<'_>,
        req: Request,
        deadline: Duration,
    ) -> Result<Vec<u8>> {
        #[cfg(feature = "vault")]
        if let Some(target) = &self.vault_ssh {
            return crate::vault::ssh_exchange(root, access, &self.id, target, req, deadline).await;
        }
        #[cfg(not(feature = "vault"))]
        self.admit_effect(access)?;
        let mut cmd = if let Some(file) = &self.local {
            let mut cmd = Command::new(std::env::current_exe()?);
            cmd.arg("node").arg(file);
            cmd
        } else {
            let mut cmd = Command::new("/usr/bin/ssh");
            cmd.arg("-F").arg(root.join("ssh_config")).args([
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

    pub async fn call(&self, root: &Path, access: Access<'_>, req: Request) -> Result<Reply> {
        let inventory = matches!(req, Request::Inventory { .. });
        let bytes = self
            .exchange(root, access, req, rpc_timeout(inventory))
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

    pub async fn storage(&self, root: &Path, access: Access<'_>) -> Result<crate::disk::Reply> {
        let budget = Duration::from_secs(if self.ssh.is_some() { 9 } else { 3 });
        let request = Request::Storage {
            node: self.id.clone(),
        };
        let bytes = self.exchange(root, access, request, budget).await?;
        let reply: crate::disk::Reply = serde_json::from_slice(&bytes)?;
        ensure!(reply.valid_for(&self.id), "invalid storage response");
        Ok(reply)
    }

    pub async fn hermes_plugins(
        &self,
        root: &Path,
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
            .exchange(root, access, request, Duration::from_secs(24))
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
        root: &Path,
        access: Access<'_>,
        review: Option<Review>,
    ) -> Result<Discovery> {
        let req = Request::DiscoverHermes {
            node: self.id.clone(),
            review: review.clone(),
        };
        let bytes = self
            .exchange(root, access, req, Duration::from_secs(12))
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
    #[serde(default, skip_serializing)]
    vault_launch: Option<VaultLaunch>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VaultLaunch {
    product: LaunchProduct,
    credential: uuid::Uuid,
    socket: PathBuf,
}

#[derive(Clone, Copy, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LaunchProduct {
    Router,
    Skillstore,
    Workboard,
    Messaging,
}

impl LaunchProduct {
    fn landing(self) -> &'static str {
        match self {
            Self::Router => "/dashboard",
            Self::Skillstore | Self::Workboard | Self::Messaging => "/",
        }
    }

    #[cfg(feature = "vault")]
    pub(crate) fn issue_path(self) -> &'static str {
        match self {
            Self::Router => "/dashboard/login/manager/issue",
            Self::Skillstore | Self::Workboard => "/login/manager/issue",
            Self::Messaging => "/workspace/login/manager/issue",
        }
    }

    #[cfg(feature = "vault")]
    pub(crate) fn redeem_path(self) -> &'static str {
        match self {
            Self::Router => "/dashboard/login/manager/redeem",
            Self::Skillstore | Self::Workboard => "/login/manager/redeem",
            Self::Messaging => "/workspace/login/manager/redeem",
        }
    }

    #[cfg(feature = "vault")]
    pub(crate) fn accepts_key(self, key: &str) -> bool {
        let urlsafe = |value: &str, len: usize| {
            value.len() == len
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        };
        match self {
            Self::Router => urlsafe(key, 43),
            Self::Messaging => key.strip_prefix("swk_").is_some_and(|key| urlsafe(key, 43)),
            Self::Skillstore => key.strip_prefix("sks_").is_some_and(|key| urlsafe(key, 32)),
            Self::Workboard => key
                .strip_prefix("wb_")
                .or_else(|| key.strip_prefix("wbv_"))
                .is_some_and(|key| {
                    key.len() == 64 && key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                }),
        }
    }
}

fn valid_launch_socket(path: &Path) -> bool {
    path.is_absolute()
        && path.file_name().is_some_and(|name| name == "launch.sock")
        && !path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
}
impl Integration {
    fn has_legacy_launch(&self) -> bool {
        self.router_dashboard_key.is_some() || self.router_dashboard_socket.is_some()
    }

    pub(crate) fn launch_fields(&self) -> Option<(LaunchProduct, uuid::Uuid, Option<&Path>)> {
        if let Some(binding) = &self.vault_launch {
            return (!self.has_legacy_launch()).then_some((
                binding.product,
                binding.credential,
                Some(&binding.socket),
            ));
        }
        Some((
            LaunchProduct::Router,
            self.router_dashboard_key?,
            self.router_dashboard_socket.as_deref(),
        ))
    }

    #[cfg(feature = "vault")]
    pub(crate) fn launch(
        &self,
        loopback_console: bool,
    ) -> Option<(LaunchProduct, uuid::Uuid, &Path, u16)> {
        // New application bindings only trust a browser on the local console.
        // A reverse proxy does not change which machine owns browser loopback.
        if !loopback_console && self.vault_launch.is_some() {
            return None;
        }
        let (product, id, socket) = self.launch_fields()?;
        Some((
            product,
            id,
            socket.filter(|path| valid_launch_socket(path))?,
            self.launch_port(product)?,
        ))
    }

    fn launch_port(&self, product: LaunchProduct) -> Option<u16> {
        let url = self.endpoint().ok()?;
        (url.scheme() == "http"
            && url.host_str() == Some("127.0.0.1")
            && url.path() == product.landing())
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
            vault_launch: None,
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
            vault_launch: None,
        };
        assert_eq!(binding.launch_port(LaunchProduct::Router), port, "{url}");
    }
}

#[test]
fn vault_launch_accepts_only_one_explicit_local_product_binding() {
    use std::os::unix::fs::PermissionsExt as _;

    let root = tempfile::tempdir().unwrap();
    std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let path = root.path().join("fleet.toml");
    for (product, url, machine, extras, ok) in [
        (
            "skillstore",
            "http://127.0.0.1:4001/",
            "local = '/fixture/node.toml'",
            "",
            true,
        ),
        (
            "workboard",
            "http://127.0.0.1:4002/",
            "local = '/fixture/node.toml'",
            "",
            true,
        ),
        (
            "messaging",
            "http://127.0.0.1:4003/",
            "local = '/fixture/node.toml'",
            "",
            true,
        ),
        (
            "unknown",
            "http://127.0.0.1:4004/",
            "local = '/fixture/node.toml'",
            "",
            false,
        ),
        (
            "workboard",
            "http://localhost:4002/",
            "local = '/fixture/node.toml'",
            "",
            false,
        ),
        (
            "messaging",
            "http://127.0.0.1:4003/chat",
            "local = '/fixture/node.toml'",
            "",
            false,
        ),
        (
            "skillstore",
            "http://127.0.0.1:4001/",
            "ssh = 'fixture-host'",
            "",
            false,
        ),
        (
            "workboard",
            "http://127.0.0.1:4002/",
            "local = '/fixture/node.toml'",
            "embed = true",
            false,
        ),
        (
            "workboard",
            "http://127.0.0.1:4002/",
            "local = '/fixture/node.toml'",
            "router_dashboard_key = '00000000-0000-0000-0000-000000000000'",
            false,
        ),
        (
            "workboard",
            "http://127.0.0.1:4002/",
            "local = '/fixture/node.toml'",
            "[[app]]\nnode = 'fixture'\nresource = 'console'\nname = 'Duplicate'\nurl = 'http://127.0.0.1:4002/'",
            false,
        ),
    ] {
        std::fs::write(
            &path,
            format!("[[machine]]\nid = 'fixture'\n{machine}\n[[app]]\nnode = 'fixture'\nresource = 'console'\nname = 'Console'\nurl = '{url}'\nvault_launch = {{ product = '{product}', credential = '00000000-0000-0000-0000-000000000000', socket = '/fixture/private/launch.sock' }}\n{extras}\n"),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let result = Fleet::load(root.path());
        assert_eq!(result.is_ok(), ok, "{product} {url} {machine} {extras}");
        if let Ok(fleet) = result {
            let json = serde_json::to_value(&fleet.app[0]).unwrap();
            assert!(json.get("vault_launch").is_none());
            assert!(!json.to_string().contains("launch.sock"));
        }
    }
}
