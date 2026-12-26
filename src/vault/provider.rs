use super::enabled::{Error, Kind, Secret};
use age::secrecy::{ExposeSecret, SecretString};
use anyhow::{Context, Result as ConfigResult, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read},
    net::{IpAddr, SocketAddr},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    process::Command,
    sync::watch,
    task::{JoinHandle, JoinSet},
    time::timeout,
};
use url::Url;
use uuid::Uuid;

const CLI_VERSION: &str = "2026.11.2";
const CLI_LINUX_AMD64: &str = "35b8adf1738aae8a3887513617855cd6fde7396770e073b1d85018fd52edad26";
const MAX_OUTPUT: u64 = 96 * 1024;
const MAX_CA_BYTES: u64 = 256 * 1024;
const MAX_CLI_BYTES: u64 = 256 * 1024 * 1024;
const MAX_PROVIDER_ITEMS: usize = 64;
const COMMAND_TIME: Duration = Duration::from_secs(10);
const CONNECTION_TIME: Duration = Duration::from_secs(300);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Enrollments {
    provider: Vec<Policy>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Policy {
    pub id: String,
    pub label: String,
    kind: ProviderKind,
    pub origin: String,
    address: IpAddr,
    account_id: Uuid,
    cli: PathBuf,
    cli_sha256: String,
    ca_file: Option<PathBuf>,
    #[serde(default)]
    item: Vec<Enrollment>,
    #[serde(skip)]
    authority: String,
    #[serde(skip)]
    destination: Option<SocketAddr>,
    #[serde(skip)]
    stamp: String,
    #[serde(skip)]
    ca: Option<Vec<u8>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ProviderKind {
    Vaultwarden,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Enrollment {
    id: Uuid,
    kind: Kind,
}

pub(super) fn load(root: &Path) -> ConfigResult<Vec<Policy>> {
    let state = root.join("vault-providers.toml");
    if matches!(state.symlink_metadata(), Err(error) if error.kind() == ErrorKind::NotFound) {
        return Ok(Vec::new());
    }
    let file = checked_file(&state, 64 * 1024, false)?;
    ensure!(
        file.metadata()?.mode() & 0o077 == 0,
        "vault provider policy must be private"
    );
    let contents = read_bounded(file, 64 * 1024)?;
    let mut config: Enrollments = toml::from_str(std::str::from_utf8(&contents)?)
        .map_err(|_| anyhow::anyhow!("invalid vault provider policy"))?;
    ensure!(config.provider.len() <= 4, "too many vault providers");
    let mut seen = HashSet::new();
    for provider in &mut config.provider {
        provider.validate()?;
        ensure!(
            seen.insert(provider.id.clone()),
            "duplicate vault provider id"
        );
    }
    Ok(config.provider)
}

impl Policy {
    fn validate(&mut self) -> ConfigResult<()> {
        ensure!(
            matches!(self.kind, ProviderKind::Vaultwarden),
            "unsupported vault provider"
        );
        let url = Url::parse(&self.origin).context("invalid vault provider origin")?;
        ensure!(
            crate::node::valid(&self.id)
                && crate::vault::enabled::valid_label(&self.label)
                && url.scheme() == "https"
                && matches!(url.host(), Some(url::Host::Domain(_)))
                && url.origin().ascii_serialization() == self.origin
                && url.username().is_empty()
                && url.password().is_none()
                && url.path() == "/"
                && !self.account_id.is_nil()
                && !self.address.is_unspecified()
                && !self.address.is_multicast()
                && self.cli_sha256 == CLI_LINUX_AMD64,
            "invalid vault provider identity"
        );
        let host = url.host_str().context("missing Vaultwarden hostname")?;
        let port = url
            .port_or_known_default()
            .context("missing Vaultwarden port")?;
        self.authority = format!("{host}:{port}");
        self.destination = Some(SocketAddr::new(self.address, port));
        ensure!(
            self.item.len() <= MAX_PROVIDER_ITEMS,
            "too many approved provider items"
        );
        let mut items = HashSet::new();
        ensure!(
            self.item
                .iter()
                .all(|entry| !entry.id.is_nil() && items.insert(entry.id)),
            "invalid or duplicate provider item enrollment"
        );
        let cli = checked_file(&self.cli, MAX_CLI_BYTES, true)?;
        let mut digest = Sha256::new();
        std::io::copy(&mut cli.take(MAX_CLI_BYTES + 1), &mut digest)?;
        ensure!(
            format!("{:x}", digest.finalize()) == self.cli_sha256,
            "unapproved Bitwarden executable bytes"
        );
        self.ca = self
            .ca_file
            .as_deref()
            .map(|path| {
                checked_file(path, MAX_CA_BYTES, false)
                    .and_then(|file| read_bounded(file, MAX_CA_BYTES))
            })
            .transpose()?;
        let ca_hash = Sha256::digest(self.ca.as_deref().unwrap_or_default());
        self.stamp = format!(
            "{:x}",
            Sha256::digest(format!(
                "vaultwarden\0{}\0{}\0{}\0{}\0{}\0{ca_hash:x}",
                self.id, self.origin, self.account_id, self.address, self.cli_sha256
            ))
        );
        Ok(())
    }

    pub fn permits(&self, id: Uuid, kind: Kind) -> bool {
        self.item
            .iter()
            .any(|item| item.id == id && item.kind == kind)
    }

    pub fn matches(&self, stamp: &str, item: Uuid, kind: Kind) -> bool {
        self.stamp == stamp && self.permits(item, kind)
    }

    pub fn stamp(&self) -> &str {
        &self.stamp
    }
}

fn checked_file(path: &Path, limit: u64, execute: bool) -> ConfigResult<File> {
    ensure!(
        path.is_absolute()
            && !path
                .components()
                .any(|part| matches!(part, Component::ParentDir | Component::CurDir)),
        "expected an absolute physical provider path"
    );
    // SAFETY: geteuid takes no arguments and returns the effective process UID.
    let owner = unsafe { libc::geteuid() };
    for parent in path.ancestors().skip(1) {
        let meta = parent.symlink_metadata()?;
        ensure!(
            meta.is_dir() && (meta.uid() == owner || meta.uid() == 0) && meta.mode() & 0o022 == 0,
            "provider paths require trusted, non-writable parent directories"
        );
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file()
            && (meta.uid() == owner || meta.uid() == 0)
            && meta.mode() & 0o022 == 0
            && (1..=limit).contains(&meta.len())
            && (!execute || meta.mode() & 0o100 != 0),
        "provider file has unsafe ownership, permissions or size"
    );
    Ok(file)
}

fn read_bounded(file: File, limit: u64) -> ConfigResult<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "provider file exceeds limit");
    Ok(bytes)
}

pub(super) struct Runtime {
    path: PathBuf,
    owner: u32,
}

impl Runtime {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub fn prepare(root: &Path, enabled: bool) -> ConfigResult<Option<Self>> {
        use std::os::unix::{ffi::OsStrExt, fs::DirBuilderExt};
        let memory = Path::new("/dev/shm");
        let mount = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(memory)?;
        ensure!(
            rustix::fs::fstatfs(&mount)?.f_type == 0x0102_1994,
            "vault provider requires a physical tmpfs runtime at /dev/shm"
        );
        // SAFETY: geteuid takes no arguments and returns the effective process UID.
        let owner = unsafe { libc::geteuid() };
        let meta = mount.metadata()?;
        ensure!(
            (meta.uid() == 0 || meta.uid() == owner)
                && (meta.mode() & 0o022 == 0 || meta.mode() & 0o1000 != 0),
            "untrusted vault provider runtime mount"
        );
        let digest = Sha256::digest(root.as_os_str().as_bytes());
        let path = memory.join(format!("soulsteads-vault-{owner}-{digest:x}"));
        let runtime = Self { path, owner };
        if enabled {
            match fs::DirBuilder::new().mode(0o700).create(&runtime.path) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error.into()),
            }
        } else if matches!(runtime.path.symlink_metadata(), Err(error) if error.kind() == ErrorKind::NotFound)
        {
            return Ok(None);
        }
        runtime.check()?;
        // The Manager state directory is locked before this code runs. The
        // exact state-path hash isolates profiles of other Manager instances.
        for entry in runtime.path.read_dir()? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(suffix) = name.to_str().and_then(|text| text.strip_prefix("profile-")) else {
                continue;
            };
            if Uuid::parse_str(suffix).is_err() {
                continue;
            }
            let meta = entry.path().symlink_metadata()?;
            ensure!(
                meta.is_dir() && meta.uid() == owner && meta.mode() & 0o077 == 0,
                "unsafe abandoned vault provider runtime directory"
            );
            fs::remove_dir_all(entry.path())?;
        }
        if !enabled {
            let _ = fs::remove_dir(&runtime.path);
            return Ok(None);
        }
        Ok(Some(runtime))
    }

    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    pub fn prepare(_: &Path, _: bool) -> ConfigResult<Option<Self>> {
        Ok(None)
    }

    fn check(&self) -> ConfigResult<()> {
        let directory = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(&self.path)?;
        let meta = directory.metadata()?;
        ensure!(
            meta.uid() == self.owner && meta.mode() & 0o077 == 0,
            "unsafe private vault provider runtime directory"
        );
        #[cfg(target_os = "linux")]
        ensure!(
            rustix::fs::fstatfs(&directory)?.f_type == 0x0102_1994,
            "vault provider runtime is not memory backed"
        );
        Ok(())
    }

    fn session_home(&self) -> Result<tempfile::TempDir, Error> {
        self.check().map_err(|_| Error::ProviderUnavailable)?;
        let name = format!("profile-{}", Uuid::new_v4());
        tempfile::Builder::new()
            .prefix(&name)
            .rand_bytes(0)
            .tempdir_in(&self.path)
            .map_err(|_| Error::ProviderUnavailable)
    }
}

struct Proxy {
    url: String,
    task: JoinHandle<()>,
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[cfg(test)]
#[tokio::test]
async fn loopback_proxy_url_carries_the_live_authentication() {
    let mut policy: Policy = toml::from_str(
        r#"
id = "fixture"
label = "Fixture"
kind = "vaultwarden"
origin = "https://vault.example"
address = "127.0.0.1"
account_id = "11111111-2222-4333-8444-555555555555"
cli = "/fixture/cli"
cli_sha256 = "unused"
"#,
    )
    .expect("valid fixture shape");
    policy.authority = "vault.example:443".into();
    policy.destination = Some(SocketAddr::from(([127, 0, 0, 1], 9)));
    let (_stop, stop) = watch::channel(());
    let Ok(proxy) = Proxy::open(&policy, stop).await else {
        panic!("open loopback proxy");
    };
    let url = Url::parse(&proxy.url).expect("valid proxy URL");
    assert_eq!(url.scheme(), "http");
    assert_eq!(url.host_str(), Some("127.0.0.1"));
    assert_eq!(url.username(), "manager");
    let password = url.password().expect("runtime proxy password");
    assert_eq!(password.len(), 32);
    let authorization = STANDARD.encode(format!("{}:{password}", url.username()));
    let mut client = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, url.port().unwrap()))
        .await
        .expect("connect to fixture proxy");
    client
        .write_all(format!("CONNECT vault.example:443 HTTP/1.1\r\nProxy-Authorization: Basic {authorization}\r\n\r\n").as_bytes())
        .await
        .expect("send CONNECT");
    let expected = b"HTTP/1.1 200 Connection established\r\n\r\n";
    let mut actual = vec![0; expected.len()];
    timeout(Duration::from_secs(2), client.read_exact(&mut actual))
        .await
        .expect("proxy replied")
        .expect("read CONNECT response");
    assert_eq!(actual, expected);
    // Close without sending a TLS record; no upstream connection is attempted.
}

impl Proxy {
    async fn open(policy: &Policy, mut stop: watch::Receiver<()>) -> Result<Self, Error> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|_| Error::ProviderUnavailable)?;
        let port = listener
            .local_addr()
            .map_err(|_| Error::ProviderUnavailable)?
            .port();
        let token = Uuid::new_v4().simple().to_string();
        let mut url = Url::parse(&format!("http://127.0.0.1:{port}"))
            .map_err(|_| Error::ProviderUnavailable)?;
        url.set_username("manager")
            .map_err(|_| Error::ProviderUnavailable)?;
        url.set_password(Some(&token))
            .map_err(|_| Error::ProviderUnavailable)?;
        let authorizer = format!("Basic {}", STANDARD.encode(format!("manager:{token}")));
        let allowed = policy.authority.clone();
        let destination = policy.destination.ok_or(Error::ProviderUnavailable)?;
        let task = tokio::spawn(async move {
            let mut tunnels = JoinSet::new();
            loop {
                tokio::select! {
                    biased;
                    _ = stop.changed() => break,
                    Some(_) = tunnels.join_next(), if !tunnels.is_empty() => {},
                    stream = listener.accept() => {
                        let Ok((stream, _)) = stream else { break };
                        if tunnels.len() < 8 {
                            let allowed = allowed.clone();
                            let authorizer = authorizer.clone();
                            tunnels.spawn(async move { let _ = timeout(COMMAND_TIME, tunnel(stream, destination, &allowed, &authorizer)).await; });
                        }
                    }
                }
            }
        });
        Ok(Self {
            url: url.into(),
            task,
        })
    }
}

async fn tunnel(
    mut incoming: TcpStream,
    destination: SocketAddr,
    allowed: &str,
    authorizer: &str,
) -> std::io::Result<()> {
    let mut header = Vec::new();
    loop {
        if header.len() >= 4096 {
            return Ok(());
        }
        header.push(incoming.read_u8().await?);
        if header.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let Ok(header) = std::str::from_utf8(&header) else {
        return Ok(());
    };
    let mut lines = header.split("\r\n");
    let Some((request, _)) = lines.next().and_then(|line| line.rsplit_once(' ')) else {
        return Ok(());
    };
    let mut authorization = lines
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.eq_ignore_ascii_case("proxy-authorization"));
    if request.strip_prefix("CONNECT ") != Some(allowed)
        || !authorization.next().is_some_and(|(_, value)| {
            bool::from(value.trim().as_bytes().ct_eq(authorizer.as_bytes()))
        })
        || authorization.next().is_some()
    {
        return incoming
            .write_all(b"HTTP/1.1 403 Forbidden\r\nConnection: close\r\nContent-Length: 0\r\n\r\n")
            .await;
    }
    incoming
        .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
        .await?;
    let mut tls_header = [0_u8; 6];
    incoming.read_exact(&mut tls_header).await?;
    let record_bytes = u16::from_be_bytes([tls_header[3], tls_header[4]]);
    if tls_header[0] != 0x16
        || tls_header[1] != 3
        || tls_header[2] > 3
        || !(4..=16_384).contains(&record_bytes)
        || tls_header[5] != 1
    {
        return Ok(());
    }
    let mut target = TcpStream::connect(destination).await?;
    target.write_all(&tls_header).await?;
    tokio::io::copy_bidirectional(&mut incoming, &mut target).await?;
    Ok(())
}

pub(super) struct Connection {
    dir: tempfile::TempDir,
    expires: Instant,
    session: SecretString,
    stop: watch::Receiver<()>,
    proxy: Proxy,
    cli: PathBuf,
    cli_identity: FileIdentity,
    origin: String,
    account: Uuid,
    ca: bool,
}

#[derive(PartialEq, Eq)]
struct FileIdentity {
    file: u64,
    device: u64,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl FileIdentity {
    fn read(file: &File) -> std::io::Result<Self> {
        let metadata = file.metadata()?;
        Ok(Self {
            file: metadata.ino(),
            device: metadata.dev(),
            size: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CliStatus {
    server_url: Option<String>,
    user_id: Option<Uuid>,
    status: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CliItemIdentity {
    id: Uuid,
    deleted_date: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CliItem {
    #[serde(rename = "type")]
    kind: u8,
    #[serde(default)]
    reprompt: u8,
    login: Option<Login>,
    ssh_key: Option<SshKey>,
}

#[derive(Deserialize)]
struct Login {
    password: Option<Secret>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SshKey {
    private_key: Secret,
}

impl Connection {
    pub fn remaining(&self) -> Option<u64> {
        if self.stop.has_changed().is_err() || Instant::now() >= self.expires {
            return None;
        }
        Some(
            self.expires
                .saturating_duration_since(Instant::now())
                .as_secs(),
        )
    }

    pub async fn open(
        runtime: &Runtime,
        policy: &Policy,
        mut stop: watch::Receiver<()>,
        deadline: Instant,
        client_secret: Secret,
        passphrase: Secret,
    ) -> Result<Self, Error> {
        let secret = client_secret.0.expose_secret();
        let password = passphrase.0.expose_secret();
        if !(12..=512).contains(&secret.len())
            || !(1..=1024).contains(&password.len())
            || secret.chars().any(char::is_control)
            || password.as_bytes().contains(&0)
        {
            return Err(Error::Invalid);
        }
        let dir = runtime.session_home()?;
        fs::create_dir(dir.path().join("profile")).map_err(|_| Error::ProviderUnavailable)?;
        if let Some(ca) = &policy.ca {
            use std::io::Write;
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(dir.path().join("provider-ca.pem"))?
                .write_all(ca)?;
        }
        let proxy = Proxy::open(policy, stop.clone()).await?;
        let cli_path = policy.cli.clone();
        let cli_hash = policy.cli_sha256.clone();
        let verified = tokio::task::spawn_blocking(move || -> ConfigResult<FileIdentity> {
            let file = checked_file(&cli_path, MAX_CLI_BYTES, true)?;
            let before = FileIdentity::read(&file)?;
            let mut digest = Sha256::new();
            std::io::copy(&mut (&file).take(MAX_CLI_BYTES + 1), &mut digest)?;
            ensure!(
                format!("{:x}", digest.finalize()) == cli_hash,
                "provider executable changed"
            );
            ensure!(
                FileIdentity::read(&file)? == before,
                "provider executable changed during verification"
            );
            Ok(before)
        })
        .await
        .map_err(|_| Error::ProviderUnavailable)?;
        let cli_identity = verified.map_err(|_| Error::ProviderUnavailable)?;
        let mut result = Self {
            dir,
            expires: deadline.min(Instant::now() + CONNECTION_TIME),
            session: SecretString::from(String::new()),
            stop: stop.clone(),
            proxy,
            cli: policy.cli.clone(),
            cli_identity,
            origin: policy.origin.clone(),
            account: policy.account_id,
            ca: policy.ca.is_some(),
        };
        tokio::select! {
            biased;
            _ = stop.changed() => return Err(Error::Locked),
            status = async {
                let version = result.command(&["--version"], &[], false, true).await?.successful()?;
                if trim(version.expose_secret().as_bytes()) != CLI_VERSION.as_bytes() { return Err(Error::ProviderUnavailable); }
                result.command(&["config", "server", &result.origin], &[], false, true).await?.successful()?;
                result.verify_server(true).await?;
                let client = format!("user.{}", result.account);
                let login = result.command(&["login", "--apikey"], &[("BW_CLIENTID", client.as_str()), ("BW_CLIENTSECRET", secret)], false, false).await?;
                if !login.success { return Err(login.login_error()); }
                result.verify_status("locked", false).await?;
                let unlock = result.command(&["unlock", "--passwordenv", "MANAGER_BW_PASSWORD", "--raw"], &[("MANAGER_BW_PASSWORD", password)], false, false).await?;
                if !unlock.success {
                    let wrong_password = b"Invalid master password";
                    let reason = if unlock.stderr.windows(wrong_password.len()).chain(unlock.stdout.windows(wrong_password.len())).any(|part| part == wrong_password) {
                        Error::Rejected
                    } else {
                        Error::ProviderUnavailable
                    };
                    return Err(reason);
                }
                let token = std::str::from_utf8(trim(&unlock.stdout)).map_err(|_| Error::ProviderUnavailable)?;
                if !(32..=256).contains(&token.len()) || !token.bytes().all(|character| character.is_ascii_graphic()) { return Err(Error::ProviderUnavailable); }
                result.session = SecretString::from(token.to_owned());
                result.verify_status("unlocked", true).await
            } => status?,
        }
        Ok(result)
    }

    pub async fn read(&self, policy: &Policy, item: Uuid, kind: Kind) -> Result<Secret, Error> {
        if !policy.permits(item, kind) {
            return Err(Error::ProviderPolicy);
        }
        self.verify_server(false).await?;
        self.verify_status("unlocked", true).await?;
        self.command(&["sync"], &[], true, false)
            .await?
            .successful()?;
        let read = self
            .command(&["get", "item", &item.to_string()], &[], true, false)
            .await?;
        if !read.success {
            // The pinned CLI uses this exact response only after a successful sync.
            return if trim(&read.stderr) == b"Not found." {
                Err(Error::ProviderAbsent)
            } else {
                Err(Error::ProviderUnavailable)
            };
        }
        let identity: CliItemIdentity =
            serde_json::from_slice(&read.stdout).map_err(|_| Error::ProviderUnavailable)?;
        if identity.id != item {
            return Err(Error::ProviderPolicy);
        }
        if identity.deleted_date.is_some() {
            return Err(Error::ProviderAbsent);
        }
        let item_data: CliItem =
            serde_json::from_slice(&read.stdout).map_err(|_| Error::ProviderUnavailable)?;
        if item_data.reprompt != 0 {
            return Err(Error::Invalid);
        }
        match (kind, item_data.kind) {
            (Kind::ApiSecret, 1) => item_data
                .login
                .and_then(|login| login.password)
                .ok_or(Error::Invalid),
            (Kind::SshPrivateKey, 5) => item_data
                .ssh_key
                .map(|key| key.private_key)
                .ok_or(Error::Invalid),
            _ => Err(Error::Invalid),
        }
    }

    pub async fn logout(&self) {
        let _ = self.command(&["logout"], &[], true, false).await;
    }

    async fn verify_server(&self, bootstrap: bool) -> Result<(), Error> {
        let configured = self
            .command(&["config", "server"], &[], false, bootstrap)
            .await?
            .successful()?;
        if trim(configured.expose_secret().as_bytes()) != self.origin.as_bytes() {
            return Err(Error::ProviderPolicy);
        }
        Ok(())
    }

    async fn verify_status(&self, expected: &str, with_session: bool) -> Result<(), Error> {
        let status = self
            .command(&["status"], &[], with_session, false)
            .await?
            .successful()?;
        let status: CliStatus =
            serde_json::from_str(status.expose_secret()).map_err(|_| Error::ProviderUnavailable)?;
        if status.server_url.as_deref() != Some(&self.origin)
            || status.user_id != Some(self.account)
        {
            return Err(Error::ProviderPolicy);
        }
        if status.status != expected {
            return Err(Error::ProviderUnavailable);
        }
        Ok(())
    }

    async fn command(
        &self,
        args: &[&str],
        extra: &[(&str, &str)],
        with_session: bool,
        bootstrap: bool,
    ) -> Result<CliOutput, Error> {
        let budget = self
            .expires
            .saturating_duration_since(Instant::now())
            .min(COMMAND_TIME);
        let mut stopped = self.stop.clone();
        if budget.is_zero() || stopped.has_changed().is_err() {
            return Err(Error::ProviderUnavailable);
        }
        let registered =
            checked_file(&self.cli, MAX_CLI_BYTES, true).map_err(|_| Error::ProviderUnavailable)?;
        if FileIdentity::read(&registered).map_err(|_| Error::ProviderUnavailable)?
            != self.cli_identity
        {
            return Err(Error::ProviderPolicy);
        }
        let mut command = Command::new(&self.cli);
        command
            .current_dir(self.dir.path())
            .env_clear()
            .env("HOME", self.dir.path())
            .env("TMPDIR", self.dir.path())
            .env("LANG", "C.UTF-8")
            .env("BITWARDENCLI_APPDATA_DIR", self.dir.path().join("profile"))
            .env("BW_NOINTERACTION", "true")
            .env(
                "https_proxy",
                if bootstrap {
                    "http://127.0.0.1:1"
                } else {
                    &self.proxy.url
                },
            )
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if self.ca {
            command.env(
                "NODE_EXTRA_CA_CERTS",
                self.dir.path().join("provider-ca.pem"),
            );
        }
        if with_session {
            command.env("BW_SESSION", self.session.expose_secret());
        }
        command.envs(extra.iter().copied());
        super::ssh::watch_parent(&mut command);
        let mut process = command.spawn().map_err(|_| Error::ProviderUnavailable)?;
        let mut stdout = process
            .stdout
            .take()
            .ok_or(Error::ProviderUnavailable)?
            .take(MAX_OUTPUT + 1);
        let mut stderr = process
            .stderr
            .take()
            .ok_or(Error::ProviderUnavailable)?
            .take(MAX_OUTPUT + 1);
        let mut out = CliOutput {
            success: false,
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        tokio::select! {
            biased;
            _ = stopped.changed() => Err(Error::Locked),
            result = timeout(budget, async {
                tokio::try_join!(stdout.read_to_end(&mut out.stdout), stderr.read_to_end(&mut out.stderr))?;
                if out.stdout.len() as u64 > MAX_OUTPUT || out.stderr.len() as u64 > MAX_OUTPUT { return Ok::<_, std::io::Error>(false); }
                out.success = process.wait().await?.success();
                Ok(true)
            }) => match result {
                Ok(Ok(true)) => Ok(out),
                _ => Err(Error::ProviderUnavailable),
            },
        }
    }
}

struct CliOutput {
    success: bool,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl CliOutput {
    fn successful(self) -> Result<SecretString, Error> {
        if !self.success {
            return Err(Error::ProviderUnavailable);
        }
        std::str::from_utf8(&self.stdout)
            .map(|text| SecretString::from(text.to_owned()))
            .map_err(|_| Error::ProviderUnavailable)
    }

    fn login_error(&self) -> Error {
        let incorrect = b"client_id or client_secret is incorrect";
        if self
            .stdout
            .windows(incorrect.len())
            .chain(self.stderr.windows(incorrect.len()))
            .any(|part| part == incorrect)
        {
            Error::Rejected
        } else {
            Error::ProviderUnavailable
        }
    }
}

impl Drop for CliOutput {
    fn drop(&mut self) {
        use age::secrecy::zeroize::Zeroize;
        self.stdout.zeroize();
        self.stderr.zeroize();
    }
}

fn trim(bytes: &[u8]) -> &[u8] {
    bytes.trim_ascii()
}
