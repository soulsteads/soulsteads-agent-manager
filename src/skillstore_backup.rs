//! Fixed Hermes connector protocol. Only the owner node opens the credential.
use crate::{
    hermes::{self, Root},
    node::valid,
    policy_edit::{OwnerFile, RetainedPolicy},
    transport::valid_revision,
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::File,
    net::IpAddr,
    os::fd::AsRawFd,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::timeout,
};
use url::{Host, Position, Url};
use uuid::Uuid;

pub(crate) const MAX_REQUEST: usize = 16 * 1024;
pub(crate) const MAX_REPLY: usize = 80 * 1024;
const CONNECTOR_WIRE: usize = 64 * 1024;
pub(crate) const MAX_SELECTION: usize = 32;
const MAX_PACKAGE_BYTES: u64 = 20 * 1024 * 1024;
const MAX_REVISION: u64 = (1 << 53) - 1;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Profile {
    pub(crate) root: String,
    pub(crate) profile: String,
}

impl Profile {
    pub(crate) fn valid(&self) -> bool {
        self.review().is_valid()
    }

    fn review(&self) -> hermes::Review {
        hermes::Review {
            root: self.root.clone(),
            profile: self.profile.clone(),
        }
    }

    fn path(&self, roots: &[Root]) -> Option<PathBuf> {
        let root = roots.iter().find(|root| root.id == self.root)?;
        Some(hermes::profile_path(&root.path, &self.profile))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Target {
    pub(crate) profile: Profile,
    pub(crate) destination: String,
}

impl Target {
    pub(crate) fn valid(&self) -> bool {
        self.profile.valid() && valid(&self.destination)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Enrollment {
    root: String,
    profile: String,
    destination: String,
    binding_id: Uuid,
    executable: PathBuf,
    executable_sha256: String,
    registry: String,
    store_id: String,
    owner: String,
    credential_file: PathBuf,
}

impl Enrollment {
    fn profile(&self) -> Profile {
        Profile {
            root: self.root.clone(),
            profile: self.profile.clone(),
        }
    }

    fn revision(&self, node: &str, source: &Path, credential_parent: &str) -> String {
        framed_hash(
            "manager-skillstore-backup-binding-v1",
            &[
                node,
                &self.binding_id.to_string(),
                &self.root,
                &self.profile,
                &self.destination,
                source.to_str().unwrap_or_default(),
                &self.registry,
                &self.store_id,
                &self.owner,
                self.credential_file.to_str().unwrap_or_default(),
                credential_parent,
                self.executable.to_str().unwrap_or_default(),
                &self.executable_sha256,
            ],
        )
    }
}

pub(crate) fn validate(enrollments: &[Enrollment], roots: &[Root]) -> Result<()> {
    ensure!(
        enrollments.len() <= 128,
        "too many Skillstore backup enrollments"
    );
    let mut ids = HashSet::new();
    let mut tickets = HashSet::new();
    let mut owners = std::collections::HashMap::new();
    for row in enrollments {
        let profile = row.profile();
        let source = profile.path(roots);
        ensure!(
            profile.valid()
                && valid(&row.destination)
                && !row.binding_id.is_nil()
                && ids.insert((profile.clone(), &row.destination))
                && tickets.insert(row.binding_id)
                && valid_revision(&row.executable_sha256)
                && physical_path(&row.executable)
                && physical_path(&row.credential_file)
                && row.executable != row.credential_file
                && source.is_some_and(|source| {
                    !row.credential_file.starts_with(&source)
                        && !row.executable.starts_with(&source)
                })
                && canonical_registry(&row.registry)
                && row
                    .store_id
                    .strip_prefix("store-")
                    .is_some_and(|s| hex(s, 12))
                && (1..=128).contains(&row.owner.len())
                && row
                    .owner
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._:@-".contains(&b)),
            "invalid Skillstore backup enrollment"
        );
        ensure!(
            owners
                .insert((&row.store_id, &row.owner), profile.clone())
                .is_none_or(|prior| prior == profile),
            "a Skillstore owner must not be shared by distinct profiles"
        );
    }
    Ok(())
}

fn canonical_registry(value: &str) -> bool {
    if value.len() > 2048
        || !value.bytes().all(|b| (b'!'..=b'~').contains(&b))
        || value.contains(['?', '#', '\\'])
        || value.ends_with('/')
    {
        return false;
    }
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    let local = match url.host() {
        Some(Host::Ipv4(ip)) => IpAddr::V4(ip).is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    };
    let canonical = if url.path() == "/" {
        &url[..Position::AfterPort]
    } else {
        url.as_str()
    };
    canonical == value
        && (url.scheme() == "https" || (url.scheme() == "http" && local))
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && !url.path().contains("//")
        && (url.path() == "/" || url.path()[1..].split('/').all(registry_segment))
        && url.port() != Some(0)
        && url.host_str().is_some_and(|host| {
            !matches!(url.host(), Some(Host::Domain(_)))
                || host.len() <= 253
                    && host.split('.').all(|label| {
                        !label.is_empty()
                            && label.len() <= 63
                            && !label.starts_with('-')
                            && !label.ends_with('-')
                            && label
                                .bytes()
                                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                    })
        })
}

fn registry_segment(segment: &str) -> bool {
    let mut bytes = segment.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let hex = |byte: Option<u8>| byte.and_then(|b| char::from(b).to_digit(16));
            let (Some(high), Some(low)) = (hex(bytes.next()), hex(bytes.next())) else {
                return false;
            };
            let decoded = ((high << 4) + low) as u8;
            if decoded < b' ' || matches!(decoded, 127 | b'/' | b'\\') {
                return false;
            }
        } else if !(byte.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@".contains(&byte)) {
            return false;
        }
    }
    !segment.is_empty()
}

fn physical_path(path: &Path) -> bool {
    path.is_absolute()
        && path.file_name().is_some()
        && path.components().collect::<PathBuf>().as_os_str() == path.as_os_str()
        && path
            .to_str()
            .is_some_and(|s| s.len() <= 4096 && !s.chars().any(char::is_control))
}

pub(crate) fn framed_hash(domain: &str, fields: &[&str]) -> String {
    let mut hash = Sha256::new();
    hash.update(domain.as_bytes());
    hash.update([0]);
    for field in fields {
        hash.update((field.len() as u32).to_be_bytes());
        hash.update(field.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

fn hex(value: &str, size: usize) -> bool {
    value.len() == size
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn name(value: &str) -> bool {
    value.len() <= 64
        && value.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

fn digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(valid_revision)
}

fn relative_path(value: &str) -> bool {
    value.len() <= 192
        && value.split('/').all(|part| {
            (1..=64).contains(&part.len())
                && part.as_bytes()[0].is_ascii_alphanumeric()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(&b))
        })
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Candidate {
    pub(crate) candidate_id: String,
    pub(crate) name: String,
    pub(crate) digest: String,
}

pub(crate) fn valid_selection(items: &[Candidate]) -> bool {
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    (1..=MAX_SELECTION).contains(&items.len())
        && items.iter().all(|item| {
            valid_revision(&item.candidate_id)
                && name(&item.name)
                && digest(&item.digest)
                && ids.insert(&item.candidate_id)
                && names.insert(&item.name)
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Status {
    Eligible,
    InvalidSkill,
    UnsupportedEntry,
    DuplicateName,
    AlreadyBackedUp,
    Conflict,
    Unconfirmed,
    Saved,
    Confirmed,
    SourceChanged,
    Pending,
    Refused,
}

impl Status {
    pub(crate) fn covered(self) -> bool {
        matches!(self, Self::AlreadyBackedUp | Self::Saved | Self::Confirmed)
    }

    fn revision_valid(self, initial: Option<u64>, head: Option<u64>) -> bool {
        if head.is_some_and(|rev| rev > MAX_REVISION)
            || initial.is_some_and(|rev| rev != 1 || head.is_none_or(|head| head < rev))
        {
            return false;
        }
        match self {
            Self::Eligible => initial.is_none() && head == Some(0),
            Self::Saved => initial == Some(1) && head == Some(1),
            Self::AlreadyBackedUp | Self::Confirmed | Self::Conflict => initial == Some(1),
            Self::Unconfirmed => true,
            _ => initial.is_none() && head.is_none(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PreviewItem {
    pub(crate) candidate_id: String,
    pub(crate) name: Option<String>,
    pub(crate) relative_path: Option<String>,
    pub(crate) digest: Option<String>,
    pub(crate) file_count: Option<u64>,
    pub(crate) total_bytes: Option<u64>,
    pub(crate) status: Status,
    pub(crate) initial_revision: Option<u64>,
    pub(crate) head_revision: Option<u64>,
}

impl PreviewItem {
    fn valid(&self) -> bool {
        valid_revision(&self.candidate_id)
            && self.name.as_deref().is_none_or(name)
            && self.digest.as_deref().is_none_or(digest)
            && self.relative_path.as_deref().is_none_or(relative_path)
            && self.file_count.is_none_or(|count| count <= 500)
            && self
                .total_bytes
                .is_none_or(|bytes| bytes <= MAX_PACKAGE_BYTES)
            && matches!(
                self.status,
                Status::Eligible
                    | Status::InvalidSkill
                    | Status::UnsupportedEntry
                    | Status::DuplicateName
                    | Status::AlreadyBackedUp
                    | Status::Conflict
                    | Status::Unconfirmed
            )
            && self
                .status
                .revision_valid(self.initial_revision, self.head_revision)
            && (!matches!(
                self.status,
                Status::Eligible | Status::AlreadyBackedUp | Status::Conflict
            ) || (self.name.is_some()
                && self.digest.is_some()
                && self.file_count.is_some_and(|count| count > 0)
                && self.total_bytes.is_some_and(|bytes| bytes > 0)))
    }

    pub(crate) fn eligible(&self) -> Option<Candidate> {
        if self.status != Status::Eligible {
            return None;
        }
        Some(Candidate {
            candidate_id: self.candidate_id.clone(),
            name: self.name.clone()?,
            digest: self.digest.clone()?,
        })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ItemResult {
    pub(crate) candidate_id: String,
    pub(crate) name: String,
    pub(crate) digest: String,
    pub(crate) status: Status,
    pub(crate) initial_revision: Option<u64>,
    pub(crate) head_revision: Option<u64>,
}

impl ItemResult {
    pub(crate) fn candidate(&self) -> Candidate {
        Candidate {
            candidate_id: self.candidate_id.clone(),
            name: self.name.clone(),
            digest: self.digest.clone(),
        }
    }

    pub(crate) fn with_status(candidate: Candidate, status: Status) -> Self {
        Self {
            candidate_id: candidate.candidate_id,
            name: candidate.name,
            digest: candidate.digest,
            status,
            initial_revision: None,
            head_revision: None,
        }
    }

    pub(crate) fn verified_absent(&self) -> bool {
        self.status == Status::Unconfirmed && self.head_revision == Some(0)
    }

    fn valid(&self, candidate: &Candidate, reading: bool) -> bool {
        self.candidate() == *candidate
            && self
                .status
                .revision_valid(self.initial_revision, self.head_revision)
            && if reading {
                matches!(
                    self.status,
                    Status::Confirmed | Status::Conflict | Status::Unconfirmed
                )
            } else {
                matches!(
                    self.status,
                    Status::Saved
                        | Status::AlreadyBackedUp
                        | Status::Confirmed
                        | Status::Conflict
                        | Status::SourceChanged
                        | Status::InvalidSkill
                        | Status::DuplicateName
                        | Status::Unconfirmed
                )
            }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Revision {
    pub(crate) binding: String,
    pub(crate) source: String,
    pub(crate) scope: String,
}

impl Revision {
    fn valid(&self) -> bool {
        [&self.binding, &self.source, &self.scope]
            .into_iter()
            .all(|s| valid_revision(s))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Call {
    Destinations {
        profile: Profile,
    },
    Preview {
        target: Target,
    },
    Authorize {
        target: Target,
        revision: Revision,
    },
    Confirm {
        target: Target,
        revision: Revision,
        selection: Vec<Candidate>,
    },
    Readback {
        target: Target,
        revision: Revision,
        selection: Vec<Candidate>,
    },
}

impl Call {
    pub(crate) fn valid(&self) -> bool {
        match self {
            Self::Destinations { profile } => profile.valid(),
            Self::Preview { target } => target.valid(),
            Self::Authorize { target, revision } => target.valid() && revision.valid(),
            Self::Confirm {
                target,
                revision,
                selection,
            }
            | Self::Readback {
                target,
                revision,
                selection,
            } => target.valid() && revision.valid() && valid_selection(selection),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Failure {
    NoEnrollment,
    BindingChanged,
    Rejected,
    Unavailable,
    Denied,
    Unknown,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Response {
    Destinations {
        profile: Profile,
        destinations: Vec<String>,
    },
    Preview {
        target: Target,
        revision: Revision,
        items: Vec<PreviewItem>,
    },
    Authorized {
        target: Target,
        revision: Revision,
    },
    Results {
        target: Target,
        revision: Revision,
        items: Vec<ItemResult>,
    },
    Failure {
        failure: Failure,
    },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reply {
    pub(crate) node: String,
    pub(crate) response: Response,
}

impl Reply {
    pub(crate) fn validate(&self, node: &str, call: &Call) -> bool {
        self.node == node
            && match (&self.response, call) {
                (Response::Failure { .. }, _) => true,
                (
                    Response::Destinations {
                        profile,
                        destinations,
                    },
                    Call::Destinations { profile: wanted },
                ) => {
                    let mut seen = HashSet::new();
                    profile == wanted
                        && destinations.len() <= 128
                        && destinations.iter().all(|id| valid(id) && seen.insert(id))
                }
                (
                    Response::Preview {
                        target,
                        revision,
                        items,
                    },
                    Call::Preview { target: wanted },
                ) => target == wanted && revision.valid() && valid_preview(items),
                (
                    Response::Authorized { target, revision },
                    Call::Authorize {
                        target: wanted,
                        revision: frozen,
                    },
                ) => target == wanted && revision == frozen,
                (
                    Response::Results {
                        target,
                        revision,
                        items,
                    },
                    Call::Confirm {
                        target: wanted,
                        revision: frozen,
                        selection,
                    }
                    | Call::Readback {
                        target: wanted,
                        revision: frozen,
                        selection,
                    },
                ) => {
                    target == wanted
                        && revision == frozen
                        && valid_results(items, selection, matches!(call, Call::Readback { .. }))
                }
                _ => false,
            }
    }
}

fn valid_preview(items: &[PreviewItem]) -> bool {
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    let paths = items
        .iter()
        .filter_map(|item| item.relative_path.as_deref());
    items.len() <= 128
        && paths.is_sorted_by(|a, b| a < b)
        && items.iter().all(|item| {
            item.valid()
                && ids.insert(&item.candidate_id)
                && (item.status != Status::Eligible || names.insert(&item.name))
        })
}

fn valid_results(items: &[ItemResult], selection: &[Candidate], reading: bool) -> bool {
    items.len() == selection.len()
        && items
            .iter()
            .zip(selection)
            .all(|(i, s)| i.valid(s, reading))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConnectorReply<T> {
    schema: u8,
    status: String,
    scope_revision: String,
    items: Vec<T>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConnectorFailure {
    schema: u8,
    status: String,
}

struct Executable(File);

impl Executable {
    #[cfg(target_os = "linux")]
    fn open(path: &Path, pin: &str) -> Result<Self> {
        use rustix::fs::{MemfdFlags, Mode, SealFlags, fchmod, fcntl_add_seals, memfd_create};
        use std::io::Read;

        const LIMIT: u64 = 256 * 1024 * 1024;
        let path = OwnerFile::new(path)?;
        let file = path.read_only()?;
        let metadata = file.metadata()?;
        ensure!(
            metadata.is_file()
                && metadata.nlink() == 1
                && metadata.uid() == crate::policy_edit::owner_uid()
                && metadata.mode() & 0o6022 == 0
                && metadata.mode() & 0o100 != 0
                && (4..=LIMIT).contains(&metadata.len()),
            "unsafe native connector"
        );

        // Never execute a reviewed path out of a mutable directory. Hash the
        // sealed image that exec will use, rather than hashing a separate file.
        let flags = MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING;
        let mut image = File::from(memfd_create("manager-skillstore", flags)?);
        let copied = std::io::copy(&mut (&file).take(LIMIT + 1), &mut image)?;
        ensure!(
            copied == metadata.len()
                && executable_identity(&metadata) == executable_identity(&file.metadata()?)
                && executable_identity(&metadata)
                    == executable_identity(&path.read_only()?.metadata()?),
            "native connector changed during capture"
        );
        fchmod(&image, Mode::RUSR | Mode::XUSR)?;
        fcntl_add_seals(
            &image,
            SealFlags::WRITE | SealFlags::SHRINK | SealFlags::GROW | SealFlags::SEAL,
        )?;
        let mut sealed = File::open(format!("/proc/self/fd/{}", image.as_raw_fd()))?;
        drop(image);

        let mut magic = [0; 4];
        sealed.read_exact(&mut magic)?;
        ensure!(
            magic == *b"\x7fELF",
            "backup requires the pinned native ELF connector"
        );
        let mut hash = Sha256::new();
        hash.update(magic);
        std::io::copy(&mut &sealed, &mut hash)?;
        ensure!(
            format!("{:x}", hash.finalize()) == pin,
            "native connector pin changed"
        );
        Ok(Self(sealed))
    }

    #[cfg(not(target_os = "linux"))]
    fn open(_: &Path, _: &str) -> Result<Self> {
        anyhow::bail!("native backup connector launch requires Linux");
    }

    fn command(&self) -> Command {
        let mut command = Command::new(format!(
            "/proc/{}/fd/{}",
            std::process::id(),
            self.0.as_raw_fd()
        ));
        command
            .args(["tracked", "bootstrap-hermes"])
            .env_clear()
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        crate::transport::guard_backup_child(&mut command);
        command
    }
}

#[cfg(target_os = "linux")]
fn executable_identity(m: &std::fs::Metadata) -> (u64, u64, i64, i64, u64, u32) {
    (
        m.dev(),
        m.ino(),
        m.ctime(),
        m.ctime_nsec(),
        m.len(),
        m.mode(),
    )
}

async fn connector(command: &mut Command, body: &[u8]) -> std::result::Result<Vec<u8>, Failure> {
    if body.len() > CONNECTOR_WIRE {
        return Err(Failure::Rejected);
    }
    let mut child = command.spawn().map_err(|_| Failure::Unavailable)?;
    let Exchange { success, bytes } = timeout(Duration::from_secs(47), async {
        child.stdin.take().unwrap().write_all(body).await?;
        let mut bytes = Vec::new();
        child
            .stdout
            .take()
            .unwrap()
            .take((CONNECTOR_WIRE + 1) as u64)
            .read_to_end(&mut bytes)
            .await?;
        ensure!(
            bytes.len() <= CONNECTOR_WIRE,
            "connector reply exceeds bound"
        );
        Ok::<_, anyhow::Error>(Exchange {
            success: child.wait().await?.success(),
            bytes,
        })
    })
    .await
    .map_err(|_| Failure::Unknown)?
    .map_err(|_| Failure::Unknown)?;
    if success {
        return Ok(bytes);
    }
    let failure: ConnectorFailure = serde_json::from_slice(&bytes).map_err(|_| Failure::Unknown)?;
    if failure.schema != 1 {
        return Err(Failure::Unknown);
    }
    Err(match failure.status.as_str() {
        "scope_changed" | "unsafe_source" => Failure::BindingChanged,
        "permission_denied" | "registry_identity_mismatch" | "unsafe_credential" => Failure::Denied,
        "invalid_request" | "inventory_limit" => Failure::Rejected,
        _ => Failure::Unknown,
    })
}

struct Exchange {
    success: bool,
    bytes: Vec<u8>,
}

#[derive(Serialize)]
struct Credential<'a> {
    kind: &'static str,
    path: &'a Path,
}

#[derive(Serialize)]
struct ConnectorRequest<'a> {
    schema: u8,
    operation: &'static str,
    profile: &'a Path,
    registry: &'a str,
    store_id: &'a str,
    owner: &'a str,
    credential: Credential<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scope_revision: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selection: Option<&'a [Candidate]>,
}

pub(crate) async fn run(
    node: &str,
    policy: &RetainedPolicy,
    roots: &[Root],
    enrollments: &[Enrollment],
    call: Call,
) -> Response {
    match execute(node, policy, roots, enrollments, call).await {
        Ok(reply) => reply,
        Err(failure) => Response::Failure { failure },
    }
}

async fn execute(
    node: &str,
    policy: &RetainedPolicy,
    roots: &[Root],
    enrollments: &[Enrollment],
    call: Call,
) -> std::result::Result<Response, Failure> {
    let (target, operation, frozen, selection) = match call {
        Call::Destinations { profile } => {
            hermes::retained_profile(roots, &profile.review())
                .map_err(|_| Failure::NoEnrollment)?
                .recheck()
                .map_err(|_| Failure::BindingChanged)?;
            policy.recheck().map_err(|_| Failure::BindingChanged)?;
            let mut destinations: Vec<_> = enrollments
                .iter()
                .filter(|row| row.profile() == profile)
                .map(|row| row.destination.clone())
                .collect();
            destinations.sort_unstable();
            return Ok(Response::Destinations {
                profile,
                destinations,
            });
        }
        Call::Preview { target } => (target, "preview", None, None),
        Call::Authorize { target, revision } => (target, "authorize", Some(revision), None),
        Call::Confirm {
            target,
            revision,
            selection,
        } => (target, "confirm", Some(revision), Some(selection)),
        Call::Readback {
            target,
            revision,
            selection,
        } => (target, "readback", Some(revision), Some(selection)),
    };
    let enrollment = enrollments
        .iter()
        .find(|entry| entry.profile() == target.profile && entry.destination == target.destination)
        .ok_or(Failure::NoEnrollment)?;
    let source = target.profile.path(roots).ok_or(Failure::NoEnrollment)?;
    let credential = OwnerFile::new(&enrollment.credential_file).map_err(|_| Failure::Denied)?;
    let checked = credential.read_only().map_err(|_| Failure::Denied)?;
    let meta = checked.metadata().map_err(|_| Failure::Denied)?;
    if !meta.is_file()
        || !matches!(meta.mode() & 0o7777, 0o400 | 0o600)
        || meta.nlink() != 1
        || meta.len() > 4096
        || meta.uid() != crate::policy_edit::owner_uid()
    {
        return Err(Failure::Denied);
    }
    drop(checked);
    let credential_parent = credential.parent_revision().map_err(|_| Failure::Denied)?;
    let binding = enrollment.revision(node, &source, &credential_parent);
    let check_credential_parent = || {
        let parent = OwnerFile::new(&enrollment.credential_file)
            .and_then(|file| file.parent_revision())
            .map_err(|_| Failure::BindingChanged)?;
        if parent != credential_parent {
            return Err(Failure::BindingChanged);
        }
        Ok(())
    };
    if frozen.as_ref().is_some_and(|old| old.binding != binding) {
        return Err(Failure::BindingChanged);
    }
    let physical = if operation == "readback" {
        None
    } else {
        Some(
            hermes::retained_profile(roots, &target.profile.review())
                .map_err(|_| Failure::BindingChanged)?,
        )
    };
    let source_revision = physical.as_ref().map(hermes::RetainedProfile::revision);
    if let (Some(expected), Some(current)) = (&frozen, &source_revision)
        && &expected.source != current
    {
        return Err(Failure::BindingChanged);
    }
    if operation == "authorize" {
        physical
            .unwrap()
            .recheck()
            .map_err(|_| Failure::BindingChanged)?;
        policy.recheck().map_err(|_| Failure::BindingChanged)?;
        check_credential_parent()?;
        return Ok(Response::Authorized {
            target,
            revision: frozen.unwrap(),
        });
    }
    let executable = Executable::open(&enrollment.executable, &enrollment.executable_sha256)
        .map_err(|_| Failure::Unavailable)?;
    let mut command = executable.command();
    let request = ConnectorRequest {
        schema: 1,
        operation,
        profile: &source,
        registry: &enrollment.registry,
        store_id: &enrollment.store_id,
        owner: &enrollment.owner,
        credential: Credential {
            kind: "file",
            path: &enrollment.credential_file,
        },
        scope_revision: frozen.as_ref().map(|old| old.scope.as_str()),
        selection: selection.as_deref(),
    };
    if let Some(physical) = &physical {
        physical.recheck().map_err(|_| Failure::BindingChanged)?;
    }
    policy.recheck().map_err(|_| Failure::BindingChanged)?;
    check_credential_parent()?;
    let body = serde_json::to_vec(&request).map_err(|_| Failure::Rejected)?;
    let bytes = tokio::select! {
        result = connector(&mut command, &body) => result?,
        () = output_closed() => return Err(Failure::Unknown),
    };
    let after = if operation == "confirm" {
        Failure::Unknown
    } else {
        Failure::BindingChanged
    };
    policy.recheck().map_err(|_| after)?;
    check_credential_parent().map_err(|_| after)?;
    if let (Some(frozen), Some(selection)) = (frozen, selection) {
        let result: ConnectorReply<ItemResult> =
            serde_json::from_slice(&bytes).map_err(|_| Failure::Unknown)?;
        if result.schema != 1
            || result.status != "complete"
            || result.scope_revision != frozen.scope
            || !valid_results(&result.items, &selection, operation == "readback")
        {
            return Err(Failure::Unknown);
        }
        Ok(Response::Results {
            target,
            revision: frozen,
            items: result.items,
        })
    } else {
        physical
            .unwrap()
            .recheck()
            .map_err(|_| Failure::BindingChanged)?;
        let result: ConnectorReply<PreviewItem> =
            serde_json::from_slice(&bytes).map_err(|_| Failure::Unavailable)?;
        if result.schema != 1
            || result.status
                != if result.items.is_empty() {
                    "empty"
                } else {
                    "ready"
                }
            || !valid_revision(&result.scope_revision)
            || !valid_preview(&result.items)
        {
            return Err(Failure::Unavailable);
        }
        Ok(Response::Preview {
            target,
            revision: Revision {
                binding,
                source: source_revision.unwrap(),
                scope: result.scope_revision,
            },
            items: result.items,
        })
    }
}

// A lost local parent or SSH channel cannot leave a helper running its
// connector until the entire deadline. Write-only pipes signal POLLERR
// when their readers disappear, without adding bytes to the reply stream.
async fn output_closed() {
    let mut interval = tokio::time::interval(Duration::from_millis(100));
    loop {
        interval.tick().await;
        let mut output = libc::pollfd {
            fd: libc::STDOUT_FILENO,
            events: libc::POLLHUP | libc::POLLERR,
            revents: 0,
        };
        // SAFETY: poll reads and updates exactly this one initialized descriptor.
        if unsafe { libc::poll(&mut output, 1, 0) } > 0
            && output.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0
        {
            return;
        }
    }
}
