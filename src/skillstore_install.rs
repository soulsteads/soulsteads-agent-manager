use anyhow::{Context, Result, bail, ensure};
use rustix::{
    fs::{self as at, AtFlags, CWD, FileType, Mode, OFlags, Stat},
    io::Errno,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env,
    ffi::OsStr,
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write},
    os::{fd::AsRawFd, unix::process::CommandExt},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

use crate::user_service::systemd_literal as platform_systemd_literal;

mod upgrade;
use upgrade::{backup_verified, inspect_previous, stopped_service, upgrade};

const UNIT: &str = "soulsteads-agent-skillstore.service";
const RECEIPT: &str = "skillstore-install.json";
const COMPLETE_RECEIPT: &str = "skillstore-install-verified.json";
const BACKUP: &str = "skillstore-previous-executable";
const MAX_ARTIFACT: u64 = 128 * 1024 * 1024;
const MAX_METADATA: u64 = 16 * 1024;
const MAX_DEPTH: usize = 32;
const MAX_UNIT_ENTRIES: usize = 512;
const CHILD_TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstallPolicy {
    pub artifact: PathBuf,
    pub artifact_sha256: String,
    pub replaces_sha256: Option<String>,
    pub executable: PathBuf,
    pub registry: PathBuf,
    pub reviewer: String,
    pub state: PathBuf,
}

#[derive(Debug, Serialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum Operation {
    Status,
    Preview,
    Confirm { revision: String, ticket: Uuid },
    Readback { ticket: Uuid },
}

impl<'de> Deserialize<'de> for Operation {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // A Serde internally tagged unit variant silently accepts extra
        // fields even with deny_unknown_fields. Parse empty struct variants.
        #[derive(Deserialize)]
        #[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
        enum Request {
            Status {},
            Preview {},
            Confirm { revision: String, ticket: Uuid },
            Readback { ticket: Uuid },
        }
        Ok(match Request::deserialize(deserializer)? {
            Request::Status {} => Self::Status,
            Request::Preview {} => Self::Preview,
            Request::Confirm { revision, ticket } => Self::Confirm { revision, ticket },
            Request::Readback { ticket } => Self::Readback { ticket },
        })
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Ready,
    Verified,
    Refused,
    Conflict,
    Unknown,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub node: String,
    pub artifact_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces_sha256: Option<String>,
    pub revision: Option<String>,
    pub ticket: Option<Uuid>,
    pub outcome: Outcome,
    pub executable_verified: bool,
    pub registry_initialized: bool,
    pub unit_present: bool,
}

fn hex(value: &str, count: usize) -> bool {
    value.len() == count
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn physical_path(path: &Path) -> bool {
    let Some(value) = path.to_str() else {
        return false;
    };
    value.len() <= 4096
        && value.starts_with('/')
        && value[1..].split('/').count() <= MAX_DEPTH
        && value[1..]
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && !value.chars().any(char::is_control)
}

fn disjoint(paths: &[&Path]) -> bool {
    paths.iter().enumerate().all(|(index, path)| {
        paths[..index]
            .iter()
            .all(|other| !path.starts_with(other) && !other.starts_with(path))
    })
}

pub fn validate(policy: &InstallPolicy) -> Result<()> {
    let paths = [
        policy.artifact.as_path(),
        policy.executable.as_path(),
        policy.registry.as_path(),
        policy.state.as_path(),
    ];
    ensure!(
        paths.iter().all(|path| physical_path(path)) && disjoint(&paths),
        "invalid Skillstore installer paths"
    );
    ensure!(
        hex(&policy.artifact_sha256, 64)
            && policy
                .replaces_sha256
                .as_deref()
                .is_none_or(|pin| hex(pin, 64) && pin != policy.artifact_sha256),
        "invalid Skillstore artifact digest"
    );
    ensure!(
        (1..=128).contains(&policy.reviewer.len())
            && policy.reviewer.as_bytes()[0].is_ascii_alphanumeric()
            && policy
                .reviewer
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._:@-".contains(&byte)),
        "invalid Skillstore reviewer"
    );
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Identity {
    device: u64,
    inode: u64,
    owner: u32,
    mode: u32,
}

// rustix Stat follows the platform ABI. macOS narrow/signed fields and
// Linux fields use this single stable width in the on-disk receipt.
#[allow(clippy::unnecessary_cast)]
impl From<&Stat> for Identity {
    fn from(stat: &Stat) -> Self {
        Self {
            device: stat.st_dev as u64,
            inode: stat.st_ino as u64,
            owner: stat.st_uid,
            mode: stat.st_mode as u32,
        }
    }
}

fn stable(before: &Stat, after: &Stat) -> bool {
    Identity::from(before) == Identity::from(after)
        && before.st_nlink == after.st_nlink
        && before.st_size == after.st_size
        && (
            before.st_mtime,
            before.st_mtime_nsec,
            before.st_ctime,
            before.st_ctime_nsec,
        ) == (
            after.st_mtime,
            after.st_mtime_nsec,
            after.st_ctime,
            after.st_ctime_nsec,
        )
}

fn file_type(stat: &Stat) -> FileType {
    FileType::from_raw_mode(stat.st_mode)
}

fn dir_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

fn owner_anchor(stat: &Stat, uid: u32) -> bool {
    stat.st_uid == uid && stat.st_mode & 0o022 == 0
}

#[allow(clippy::unnecessary_cast)]
fn private(stat: &Stat, uid: u32, mode: u32) -> bool {
    stat.st_uid == uid && (stat.st_mode as u32 & 0o7777) == mode
}

fn safe_ancestor(stat: &Stat, uid: u32) -> bool {
    (stat.st_uid == 0 || stat.st_uid == uid)
        && (stat.st_mode & 0o022 == 0 || (stat.st_uid == 0 && stat.st_mode & 0o1000 != 0))
}

struct Directory {
    file: File,
    chain: Vec<Identity>,
    missing: usize,
}

impl Directory {
    /// Retains the nearest physical directory and records every traversed inode.
    fn walk(path: &Path, uid: u32, allow_missing: bool) -> Result<Self> {
        let mut file = File::from(at::openat(CWD, "/", dir_flags(), Mode::empty())?);
        let anchor = at::fstat(&file)?;
        ensure!(safe_ancestor(&anchor, uid), "unsafe directory anchor");
        let mut chain = vec![Identity::from(&anchor)];
        let mut names = path.components().skip(1);
        for part in names.by_ref() {
            let Component::Normal(name) = part else {
                bail!("invalid physical directory");
            };
            match at::openat(&file, name, dir_flags(), Mode::empty()) {
                Ok(next) => file = File::from(next),
                Err(Errno::NOENT) if allow_missing => {
                    return Ok(Self {
                        file,
                        chain,
                        missing: names.count() + 1,
                    });
                }
                Err(error) => return Err(error.into()),
            }
            let stat = at::fstat(&file)?;
            ensure!(safe_ancestor(&stat, uid), "unsafe directory ancestor");
            let id = Identity::from(&stat);
            ensure!(
                !chain
                    .iter()
                    .any(|ancestor| ancestor.device == id.device && ancestor.inode == id.inode),
                "directory aliases are unavailable"
            );
            chain.push(id);
        }
        Ok(Self {
            file,
            chain,
            missing: 0,
        })
    }

    fn owned(path: &Path, uid: u32, require_private: bool, allow_missing: bool) -> Result<Self> {
        let dir = Self::walk(path, uid, allow_missing)?;
        let stat = at::fstat(&dir.file)?;
        ensure!(
            if require_private {
                private(&stat, uid, 0o700)
            } else {
                owner_anchor(&stat, uid)
            },
            "unsafe owner-controlled directory"
        );
        Ok(dir)
    }

    fn at(&self, name: &OsStr) -> Result<Option<Stat>> {
        if self.missing > 0 {
            return Ok(None);
        }
        match at::statat(&self.file, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => Ok(Some(stat)),
            Err(Errno::NOENT) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}

fn parent(path: &Path) -> &Path {
    path.parent().expect("validated absolute path")
}

fn leaf(path: &Path) -> &OsStr {
    path.file_name().expect("validated absolute path")
}

struct Layout<'a> {
    policy: &'a InstallPolicy,
    uid: u32,
    home: PathBuf,
    config: PathBuf,
    unit: PathBuf,
}

impl<'a> Layout<'a> {
    fn current(policy: &'a InstallPolicy) -> Result<Self> {
        let home = PathBuf::from(env::var_os("HOME").context("owner HOME is required")?);
        let config = env::var_os("XDG_CONFIG_HOME")
            .filter(|value| !value.is_empty())
            .map_or_else(|| home.join(".config"), PathBuf::from);
        Self::new(policy, home, config)
    }

    fn new(policy: &'a InstallPolicy, home: PathBuf, config: PathBuf) -> Result<Self> {
        validate(policy)?;
        let uid = unsafe { libc::geteuid() };
        ensure!(
            cfg!(target_os = "linux") && uid != 0,
            "a Linux service owner is required"
        );
        let unit = config.join("systemd/user").join(UNIT);
        ensure!(
            physical_path(&home)
                && physical_path(&config)
                && physical_path(&unit)
                && disjoint(&[
                    &policy.artifact,
                    &policy.executable,
                    &policy.registry,
                    &policy.state,
                    &unit
                ]),
            "unsafe owner service paths"
        );
        // Privilege comes only from the node account and its current environment.
        Directory::owned(&home, uid, false, false)?;
        Ok(Self {
            policy,
            uid,
            home,
            config,
            unit,
        })
    }

    fn binding(&self, node: &str, state: &Directory) -> String {
        let mut fields = json!([
            "skillstore-install/v1",
            node,
            self.uid,
            self.policy.artifact,
            self.policy.artifact_sha256,
            self.policy.executable,
            self.policy.registry,
            self.policy.reviewer,
            self.policy.state,
            self.home,
            self.config,
            self.unit,
            state.chain,
        ]);
        if let Some(pin) = &self.policy.replaces_sha256 {
            fields.as_array_mut().unwrap().push(json!(pin));
        }
        digest(&serde_json::to_vec(&fields).expect("validated paths are UTF-8"))
    }

    fn unit_bytes(&self) -> Vec<u8> {
        // Deliberately verify the inert user-unit contract independently of child stdout.
        // Validated Manager paths are a strict subset of the shared literal
        // ExecStart contract. Product grants and inert unit text remain local.
        let exec = platform_systemd_literal::systemd_exec_start(
            self.policy.executable.to_str().unwrap(),
            &[
                "--store",
                self.policy.registry.to_str().unwrap(),
                "serve",
                "--host",
                "127.0.0.1",
                "--port",
                "8765",
                "--private-read",
            ],
        )
        .expect("validated physical paths and fixed literal arguments");
        format!(
            "[Unit]\nDescription=Soulsteads Agent Skillstore private registry listener\nAfter=network.target\n\n[Service]\nType=simple\nExecStart={}\nRestart=on-failure\nRestartSec=5s\nNoNewPrivileges=true\nPrivateTmp=true\n\n[Install]\nWantedBy=default.target\n",
            exec
        ).into_bytes()
    }
}

fn open_regular(directory: &File, name: &OsStr) -> Result<(File, Stat)> {
    let file = File::from(at::openat(
        directory,
        name,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    let stat = at::fstat(&file)?;
    ensure!(
        file_type(&stat) == FileType::RegularFile && stat.st_nlink == 1,
        "expected one regular file"
    );
    Ok((file, stat))
}

fn still_bound(parent: &File, name: &OsStr, file: &File, initial: &Stat) -> Result<()> {
    ensure!(
        stable(initial, &at::fstat(file)?)
            && stable(
                initial,
                &at::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)?
            ),
        "file changed during verification"
    );
    Ok(())
}

fn read_private(directory: &File, name: &OsStr, uid: u32) -> Result<(Vec<u8>, Identity)> {
    let (mut file, stat) = open_regular(directory, name)?;
    ensure!(private(&stat, uid, 0o600), "unsafe private file");
    let mut bytes = Vec::new();
    (&mut file).take(MAX_METADATA + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_METADATA,
        "private metadata too large"
    );
    still_bound(directory, name, &file, &stat)?;
    Ok((bytes, Identity::from(&stat)))
}

fn private_audit_start(directory: &File, uid: u32) -> Result<Vec<u8>> {
    let name = OsStr::new("audit.jsonl");
    let (file, stat) = open_regular(directory, name)?;
    ensure!(private(&stat, uid, 0o600), "unsafe registry audit");
    let mut first = Vec::new();
    BufReader::new(file.take(MAX_METADATA + 1)).read_until(b'\n', &mut first)?;
    ensure!(
        first.ends_with(b"\n") && first.len() as u64 <= MAX_METADATA,
        "invalid registry audit start"
    );
    let current = at::statat(directory, name, AtFlags::SYMLINK_NOFOLLOW)?;
    ensure!(
        Identity::from(&stat) == Identity::from(&current),
        "registry audit identity changed"
    );
    Ok(first)
}

fn copy_hash(input: &mut File, mut output: impl Write) -> Result<String> {
    let mut hash = Sha256::new();
    let mut count = 0;
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let len = input.read(&mut buffer)?;
        if len == 0 {
            break;
        }
        count += len as u64;
        ensure!(count <= MAX_ARTIFACT, "artifact exceeds size limit");
        if count == len as u64 {
            ensure!(
                buffer[..len].starts_with(b"\x7fELF"),
                "a native ELF artifact is required"
            );
        }
        output.write_all(&buffer[..len])?;
        hash.update(&buffer[..len]);
    }
    ensure!(count > 0, "artifact is empty");
    Ok(format!("{:x}", hash.finalize()))
}

fn inspect_executable(
    directory: &Directory,
    path: &Path,
    pin: &str,
    uid: u32,
    installed: bool,
) -> Result<(File, Stat)> {
    let name = leaf(path);
    let (mut file, stat) = open_regular(&directory.file, name)?;
    ensure!(
        stat.st_size > 0
            && stat.st_size as u64 <= MAX_ARTIFACT
            && stat.st_uid == uid
            && if installed {
                private(&stat, uid, 0o700)
            } else {
                stat.st_mode & 0o7000 == 0 && stat.st_mode & 0o022 == 0 && stat.st_mode & 0o100 != 0
            },
        "unsafe Skillstore executable"
    );
    ensure!(
        copy_hash(&mut file, io::sink())? == pin,
        "Skillstore artifact digest differs"
    );
    still_bound(&directory.file, name, &file, &stat)?;
    Ok((file, stat))
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RegistryIdentity {
    root: Identity,
    config_sha256: String,
}

fn registry_identity(
    parent: &Directory,
    path: &Path,
    uid: u32,
    reviewer: &str,
    pristine: bool,
) -> Result<RegistryIdentity> {
    let name = leaf(path);
    let directory = File::from(at::openat(&parent.file, name, dir_flags(), Mode::empty())?);
    let stat = at::fstat(&directory)?;
    ensure!(private(&stat, uid, 0o700), "unsafe Skillstore registry");
    let (bytes, _) = read_private(&directory, OsStr::new("store.json"), uid)?;
    let config: Value = serde_json::from_slice(&bytes)?;
    let policy =
        json!({"reviewers":[reviewer],"allow_self_review":false,"allow_agent_review":false});
    ensure!(
        config["format"] == 1
            && config["policy"] == policy
            && config["store_id"]
                .as_str()
                .and_then(|id| id.strip_prefix("store-"))
                .is_some_and(|id| hex(id, 12))
            && config["created_at"]
                .as_str()
                .is_some_and(|at| at.len() == 20),
        "invalid initialized registry metadata"
    );
    let mut audit: Value = serde_json::from_slice(&private_audit_start(&directory, uid)?)?;
    let checksum = audit
        .as_object_mut()
        .context("invalid registry audit")?
        .remove("hash");
    ensure!(
        checksum == Some(json!(digest(&serde_json::to_vec(&audit)?)))
            && audit["seq"] == 0
            && audit["action"] == "store.init"
            && audit["subject"] == "store"
            && audit["actor_kind"] == "human"
            && audit["authenticated"] == false
            && audit["at"] == config["created_at"]
            && audit["prev"] == "0".repeat(64)
            && audit["details"] == json!({"reviewers":[reviewer]}),
        "invalid registry initialization event"
    );
    for child in ["skills", "proposals"] {
        let dir = at::openat(&directory, child, dir_flags(), Mode::empty())?;
        ensure!(
            private(&at::fstat(&dir)?, uid, 0o700),
            "unsafe registry collection"
        );
        if pristine {
            ensure!(
                at::Dir::read_from(&dir)?.all(|entry| entry
                    .is_ok_and(|entry| matches!(entry.file_name().to_bytes(), b"." | b".."))),
                "unexpected registry collection contents"
            );
        }
    }
    let (lock, _) = read_private(&directory, OsStr::new(".lock"), uid)?;
    ensure!(lock.is_empty(), "unexpected registry lock contents");
    if pristine {
        let mut count = 0;
        for entry in at::Dir::read_from(&directory)? {
            match entry?.file_name().to_bytes() {
                b"." | b".." => continue,
                b"skills" | b"proposals" | b"store.json" | b"audit.jsonl" | b".lock" => count += 1,
                _ => bail!("unexpected initial registry contents"),
            }
        }
        ensure!(count == 5, "incomplete initial registry");
    }
    ensure!(
        Identity::from(&stat)
            == Identity::from(&at::statat(&parent.file, name, AtFlags::SYMLINK_NOFOLLOW)?),
        "registry identity changed"
    );
    Ok(RegistryIdentity {
        root: Identity::from(&stat),
        config_sha256: digest(&bytes),
    })
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Installed {
    executable: Identity,
    registry: RegistryIdentity,
    unit: Identity,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    schema: u8,
    binding: String,
    ticket: Uuid,
    revision: String,
    installed: Option<Installed>,
}

#[derive(Default)]
struct Stages {
    executable: Option<Identity>,
    registry: Option<RegistryIdentity>,
    unit: Option<Identity>,
}

impl Stages {
    fn installed(&self, expected: &Installed) -> bool {
        self.executable == Some(expected.executable)
            && self.registry.as_ref() == Some(&expected.registry)
            && self.unit == Some(expected.unit)
    }

    fn reply(
        &self,
        node: &str,
        layout: &Layout,
        outcome: Outcome,
        ticket: Option<Uuid>,
        revision: Option<String>,
    ) -> Reply {
        Reply {
            node: node.into(),
            artifact_sha256: layout.policy.artifact_sha256.clone(),
            replaces_sha256: layout.policy.replaces_sha256.clone(),
            revision,
            ticket,
            outcome,
            executable_verified: self.executable.is_some(),
            registry_initialized: self.registry.is_some(),
            unit_present: self.unit.is_some(),
        }
    }
}

struct Targets {
    executable: Directory,
    registry: Directory,
    unit: Directory,
}

impl Targets {
    fn open(layout: &Layout) -> Result<Self> {
        Ok(Self {
            executable: Directory::owned(
                parent(&layout.policy.executable),
                layout.uid,
                true,
                false,
            )?,
            registry: Directory::owned(parent(&layout.policy.registry), layout.uid, true, false)?,
            unit: Directory::owned(parent(&layout.unit), layout.uid, false, true)?,
        })
    }

    fn pristine(&self, layout: &Layout) -> Result<bool> {
        Ok(self
            .executable
            .at(leaf(&layout.policy.executable))?
            .is_none()
            && self.registry.at(leaf(&layout.policy.registry))?.is_none()
            && self.unit_unclaimed(layout)?)
    }

    fn unit_unclaimed(&self, layout: &Layout) -> Result<bool> {
        if self.unit.missing > 0 {
            return Ok(true);
        }
        Ok(self.unit.at(leaf(&layout.unit))?.is_none() && self.unit_aux_clear(layout)?)
    }

    fn unit_aux_clear(&self, layout: &Layout) -> Result<bool> {
        let drop_in = format!("{UNIT}.d");
        if self.unit.at(OsStr::new(&drop_in))?.is_some() {
            return Ok(false);
        }
        // A dangling activation link predating the installer must not become
        // effective merely because this command adds the definition.
        for (index, entry) in at::Dir::read_from(&self.unit.file)?.enumerate() {
            ensure!(
                index < MAX_UNIT_ENTRIES,
                "user unit directory exceeds inspection limit"
            );
            let entry = entry?;
            let name = entry.file_name();
            let bytes = name.to_bytes();
            if !bytes.ends_with(b".wants") && !bytes.ends_with(b".requires") {
                continue;
            }
            let dependency = match at::openat(&self.unit.file, name, dir_flags(), Mode::empty()) {
                Ok(directory) => directory,
                Err(Errno::LOOP | Errno::NOTDIR) => return Ok(false),
                Err(error) => return Err(error.into()),
            };
            if !owner_anchor(&at::fstat(&dependency)?, layout.uid) {
                return Ok(false);
            }
            match at::statat(&dependency, UNIT, AtFlags::SYMLINK_NOFOLLOW) {
                Err(Errno::NOENT) => {}
                Ok(_) => return Ok(false),
                Err(error) => return Err(error.into()),
            }
        }
        Ok(true)
    }

    fn identity(&self) -> Value {
        json!([
            self.executable.chain,
            self.registry.chain,
            self.unit.chain,
            self.unit.missing
        ])
    }

    fn same_authority(&self, old: &Self, unit_may_exist: bool) -> bool {
        self.executable.chain == old.executable.chain
            && self.registry.chain == old.registry.chain
            && if unit_may_exist {
                self.unit.chain.starts_with(&old.unit.chain)
            } else {
                self.unit.chain == old.unit.chain && self.unit.missing == old.unit.missing
            }
    }

    fn stages(&self, layout: &Layout) -> Stages {
        let policy = layout.policy;
        Stages {
            executable: inspect_executable(
                &self.executable,
                &policy.executable,
                &policy.artifact_sha256,
                layout.uid,
                true,
            )
            .ok()
            .map(|(_, stat)| Identity::from(&stat)),
            registry: registry_identity(
                &self.registry,
                &policy.registry,
                layout.uid,
                &policy.reviewer,
                false,
            )
            .ok(),
            unit: if self.unit.missing == 0 {
                read_private(&self.unit.file, leaf(&layout.unit), layout.uid)
                    .ok()
                    .and_then(|(body, id)| (body == layout.unit_bytes()).then_some(id))
            } else {
                None
            },
        }
    }
}

struct Artifact {
    parent: Directory,
    file: File,
    stat: Stat,
}

impl Artifact {
    fn open(layout: &Layout) -> Result<Self> {
        let policy = layout.policy;
        let parent = Directory::owned(parent(&policy.artifact), layout.uid, true, false)?;
        let (file, stat) = inspect_executable(
            &parent,
            &policy.artifact,
            &policy.artifact_sha256,
            layout.uid,
            false,
        )?;
        Ok(Self { parent, file, stat })
    }

    fn revision(&self, targets: &Targets, binding: &str) -> Result<String> {
        let stat = &self.stat;
        Ok(digest(&serde_json::to_vec(&json!([
            binding,
            targets.identity(),
            self.parent.chain,
            Identity::from(stat),
            stat.st_size,
            stat.st_mtime,
            stat.st_mtime_nsec,
            stat.st_ctime,
            stat.st_ctime_nsec,
        ]))?))
    }
}

fn read_receipt(state: &Directory, uid: u32) -> Result<Option<Receipt>> {
    fn one(state: &Directory, uid: u32, name: &str) -> Result<Option<Receipt>> {
        let name = OsStr::new(name);
        if state.at(name)?.is_none() {
            return Ok(None);
        }
        let (bytes, _) = read_private(&state.file, name, uid)?;
        let receipt: Receipt = serde_json::from_slice(&bytes)?;
        ensure!(
            receipt.schema == 1
                && !receipt.ticket.is_nil()
                && hex(&receipt.binding, 64)
                && hex(&receipt.revision, 64),
            "unrecognized Skillstore installer receipt"
        );
        Ok(Some(receipt))
    }
    let admission = one(state, uid, RECEIPT)?;
    let completion = one(state, uid, COMPLETE_RECEIPT)?;
    if let Some(reserved) = &admission {
        ensure!(
            reserved.installed.is_none(),
            "invalid installation admission"
        );
    }
    match (admission, completion) {
        (reserved, None) => Ok(reserved),
        (Some(reserved), Some(done))
            if done.installed.is_some()
                && (reserved.ticket, &reserved.revision, &reserved.binding)
                    == (done.ticket, &done.revision, &done.binding) =>
        {
            Ok(Some(done))
        }
        _ => bail!("installation completion does not match admission"),
    }
}

fn new_file(directory: &File, name: &OsStr) -> Result<File> {
    Ok(File::from(at::openat(
        directory,
        name,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_bits_retain(0o600),
    )?))
}

fn publish_receipt(state: &Directory, receipt: &Receipt) -> Result<()> {
    let bytes = serde_json::to_vec(receipt)?;
    let destination = if receipt.installed.is_some() {
        COMPLETE_RECEIPT
    } else {
        RECEIPT
    };
    let stage = format!(".install-{}.tmp", Uuid::new_v4());
    let mut file = new_file(&state.file, OsStr::new(&stage))?;
    let result = (|| {
        at::fchmod(&file, Mode::from_bits_retain(0o600))?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        at::linkat(
            &state.file,
            stage.as_str(),
            &state.file,
            destination,
            AtFlags::empty(),
        )?;
        at::unlinkat(&state.file, stage.as_str(), AtFlags::empty())?;
        state.file.sync_all()?;
        Result::<()>::Ok(())
    })();
    if result.is_err() {
        // The final receipt, if present, is never removed on an uncertain write.
        let _ = at::unlinkat(&state.file, stage.as_str(), AtFlags::empty());
    }
    result
}

fn install_executable(layout: &Layout, target: &Directory, artifact: &mut Artifact) -> Result<()> {
    let policy = layout.policy;
    let source = Directory::owned(parent(&policy.artifact), layout.uid, true, false)?;
    ensure!(
        source.chain == artifact.parent.chain,
        "artifact parent changed before copy"
    );
    still_bound(
        &source.file,
        leaf(&policy.artifact),
        &artifact.file,
        &artifact.stat,
    )?;
    artifact.file.seek(SeekFrom::Start(0))?;
    let stage = format!(".skillstore-{}.tmp", Uuid::new_v4());
    let mut output = new_file(&target.file, OsStr::new(&stage))?;
    let result = (|| {
        ensure!(
            copy_hash(&mut artifact.file, &mut output)? == policy.artifact_sha256,
            "artifact changed before copy"
        );
        still_bound(
            &source.file,
            leaf(&policy.artifact),
            &artifact.file,
            &artifact.stat,
        )?;
        at::fchmod(&output, Mode::from_bits_retain(0o700))?;
        output.sync_all()?;
        at::linkat(
            &target.file,
            stage.as_str(),
            &target.file,
            leaf(&policy.executable),
            AtFlags::empty(),
        )?;
        at::unlinkat(&target.file, stage.as_str(), AtFlags::empty())?;
        target.file.sync_all()?;
        Result::<()>::Ok(())
    })();
    if result.is_err() {
        let _ = at::unlinkat(&target.file, stage.as_str(), AtFlags::empty());
    }
    result
}

fn invoke(layout: &Layout, executable: &File, directory: &Path, args: &[&OsStr]) -> Result<()> {
    // The executable fd pins the bytes through exec. The fixed original argv[0]
    // is also what the real CLI uses to construct the inert systemd definition.
    let mut child = Command::new(format!("/proc/self/fd/{}", executable.as_raw_fd()))
        .arg0(&layout.policy.executable)
        .args(args)
        .env_clear()
        .env("HOME", &layout.home)
        .env("XDG_CONFIG_HOME", &layout.config)
        .current_dir(directory)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let deadline = Instant::now() + CHILD_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                ensure!(
                    status.success(),
                    "Skillstore command did not finish successfully"
                );
                return Ok(());
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(15)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                bail!("Skillstore command completion was uncertain");
            }
        }
    }
}

fn apply(layout: &Layout, targets: &Targets, artifact: &mut Artifact) -> Result<Installed> {
    let policy = layout.policy;
    ensure!(
        Targets::open(layout)?.same_authority(targets, false) && targets.pristine(layout)?,
        "install destinations changed before publication"
    );
    install_executable(layout, &targets.executable, artifact)?;
    let (program, stat) = inspect_executable(
        &targets.executable,
        &policy.executable,
        &policy.artifact_sha256,
        layout.uid,
        true,
    )?;

    // The upstream init command can initialize an existing empty directory.
    // Make that directory ourselves, exclusively, after the durable receipt.
    at::mkdirat(
        &targets.registry.file,
        leaf(&policy.registry),
        Mode::from_bits_retain(0o700),
    )?;
    let registry = File::from(at::openat(
        &targets.registry.file,
        leaf(&policy.registry),
        dir_flags(),
        Mode::empty(),
    )?);
    at::fchmod(&registry, Mode::from_bits_retain(0o700))?;
    registry.sync_all()?;
    targets.registry.file.sync_all()?;
    let identity = Identity::from(&at::fstat(&registry)?);
    let registry_parent = PathBuf::from(format!(
        "/proc/self/fd/{}",
        targets.registry.file.as_raw_fd()
    ));
    // Prefix './' to keep a directory name beginning with '-' out of option parsing.
    let registry_name = Path::new(".").join(leaf(&policy.registry));
    invoke(
        layout,
        &program,
        &registry_parent,
        &[
            OsStr::new("init"),
            registry_name.as_os_str(),
            OsStr::new("--reviewer"),
            OsStr::new(&policy.reviewer),
        ],
    )?;
    let confirmed = registry_identity(
        &targets.registry,
        &policy.registry,
        layout.uid,
        &policy.reviewer,
        true,
    )?;
    ensure!(
        confirmed.root == identity,
        "registry binding changed during initialization"
    );
    let ready = Targets::open(layout)?;
    ensure!(
        ready.same_authority(targets, false)
            && ready
                .registry
                .at(leaf(&policy.registry))?
                .as_ref()
                .map(Identity::from)
                == Some(identity)
            && ready.unit_unclaimed(layout)?,
        "service definition destination changed before publication"
    );
    still_bound(
        &targets.executable.file,
        leaf(&policy.executable),
        &program,
        &stat,
    )?;
    invoke(
        layout,
        &program,
        Path::new("/"),
        &[
            OsStr::new("--store"),
            policy.registry.as_os_str(),
            OsStr::new("service"),
            OsStr::new("install"),
            OsStr::new("--user"),
        ],
    )?;

    let current = Targets::open(layout)?;
    ensure!(
        current.same_authority(targets, true),
        "install destination was rebound"
    );
    still_bound(
        &current.executable.file,
        leaf(&policy.executable),
        &program,
        &stat,
    )?;
    let checked_registry = registry_identity(
        &current.registry,
        &policy.registry,
        layout.uid,
        &policy.reviewer,
        true,
    )?;
    ensure!(
        checked_registry == confirmed,
        "initialized registry changed"
    );
    let (unit, unit_id) = read_private(&current.unit.file, leaf(&layout.unit), layout.uid)?;
    ensure!(
        unit == layout.unit_bytes() && current.unit_aux_clear(layout)?,
        "installed user unit differs"
    );
    Ok(Installed {
        executable: Identity::from(&stat),
        registry: confirmed,
        unit: unit_id,
    })
}

pub fn dispatch(node: &str, policy: &InstallPolicy, operation: Operation) -> Result<Reply> {
    ensure!(crate::node::valid(node), "invalid installer node");
    let request_ticket = match &operation {
        Operation::Confirm { ticket, .. } | Operation::Readback { ticket } => Some(*ticket),
        _ => None,
    };
    validate(policy)?;
    let layout = match Layout::current(policy) {
        Ok(layout) => layout,
        Err(_) => {
            return Ok(Reply {
                node: node.into(),
                artifact_sha256: policy.artifact_sha256.clone(),
                replaces_sha256: policy.replaces_sha256.clone(),
                revision: None,
                ticket: request_ticket,
                outcome: Outcome::Refused,
                executable_verified: false,
                registry_initialized: false,
                unit_present: false,
            });
        }
    };
    dispatch_in(node, &layout, operation)
        .map_err(|_| anyhow::anyhow!("Skillstore installation is unavailable"))
}

fn dispatch_in(node: &str, layout: &Layout, operation: Operation) -> Result<Reply> {
    dispatch_with_service_check(node, layout, operation, stopped_service)
}

struct StateLock<'a>(&'a File);

impl Drop for StateLock<'_> {
    fn drop(&mut self) {
        // Another thread may have just forked a child that still holds a copy
        // of this close-on-exec descriptor. End admission when the operation
        // completes, rather than waiting for that unrelated child to exec.
        let _ = self.0.unlock();
    }
}

fn dispatch_with_service_check(
    node: &str,
    layout: &Layout,
    operation: Operation,
    check_stopped: impl Fn(&Layout) -> bool,
) -> Result<Reply> {
    let ticket = match &operation {
        Operation::Confirm { ticket, .. } | Operation::Readback { ticket } => Some(*ticket),
        _ => None,
    };
    let empty = Stages::default();
    let state = match Directory::owned(&layout.policy.state, layout.uid, true, false) {
        Ok(state) => state,
        Err(_) => {
            let outcome = if matches!(operation, Operation::Readback { .. }) {
                Outcome::Unknown
            } else {
                Outcome::Refused
            };
            return Ok(empty.reply(node, layout, outcome, ticket, None));
        }
    };
    // flock the existing directory, so all read paths and an empty preview
    // are wholly inert and all independent helper processes share admission.
    let locked = if matches!(operation, Operation::Confirm { .. }) {
        state.file.try_lock()
    } else {
        state.file.try_lock_shared()
    };
    if locked.is_err() {
        return Ok(empty.reply(node, layout, Outcome::Unknown, ticket, None));
    }
    let _lock = StateLock(&state.file);
    let binding = layout.binding(node, &state);
    match read_receipt(&state, layout.uid) {
        Ok(Some(receipt)) => {
            let wrong_ticket = ticket.is_some_and(|ticket| ticket != receipt.ticket);
            if matches!(operation, Operation::Readback { .. })
                && (wrong_ticket || receipt.binding != binding)
            {
                return Ok(empty.reply(node, layout, Outcome::Unknown, ticket, None));
            }
            let stages = Targets::open(layout)
                .ok()
                .map_or_else(Stages::default, |targets| targets.stages(layout));
            let wrong_revision = matches!(&operation, Operation::Confirm { revision, .. } if revision != &receipt.revision);
            let outcome = if receipt.binding != binding || wrong_ticket || wrong_revision {
                Outcome::Conflict
            } else {
                match &receipt.installed {
                    Some(expected)
                        if stages.installed(expected) && backup_verified(layout, &state) =>
                    {
                        Outcome::Verified
                    }
                    Some(_) => Outcome::Conflict,
                    None => Outcome::Unknown,
                }
            };
            return Ok(stages.reply(node, layout, outcome, ticket, None));
        }
        Err(_) => return Ok(empty.reply(node, layout, Outcome::Unknown, ticket, None)),
        Ok(None) => {}
    }
    if matches!(operation, Operation::Readback { .. }) {
        return Ok(empty.reply(node, layout, Outcome::Unknown, ticket, None));
    }
    let targets = match Targets::open(layout) {
        Ok(targets) => targets,
        Err(_) => return Ok(empty.reply(node, layout, Outcome::Refused, ticket, None)),
    };
    let previous = if let Some(pin) = &layout.policy.replaces_sha256 {
        match inspect_previous(layout, &targets, pin) {
            Ok(old) if state.at(OsStr::new(BACKUP))?.is_none() && check_stopped(layout) => {
                Some(old)
            }
            _ => {
                return Ok(targets.stages(layout).reply(
                    node,
                    layout,
                    Outcome::Conflict,
                    ticket,
                    None,
                ));
            }
        }
    } else {
        if !targets.pristine(layout)? {
            return Ok(targets
                .stages(layout)
                .reply(node, layout, Outcome::Conflict, ticket, None));
        }
        None
    };
    let mut artifact = match Artifact::open(layout) {
        Ok(artifact) => artifact,
        Err(_) => return Ok(empty.reply(node, layout, Outcome::Refused, ticket, None)),
    };
    let mut revision = artifact.revision(&targets, &binding)?;
    if let Some(old) = &previous {
        revision = digest(&serde_json::to_vec(&json!([revision, old.inspectable()]))?);
    }
    match operation {
        Operation::Status => Ok(empty.reply(node, layout, Outcome::Ready, None, None)),
        Operation::Preview => Ok(empty.reply(node, layout, Outcome::Ready, None, Some(revision))),
        Operation::Confirm {
            revision: expected,
            ticket,
        } => {
            if !hex(&expected, 64) || ticket.is_nil() {
                return Ok(empty.reply(node, layout, Outcome::Refused, Some(ticket), None));
            }
            if expected != revision {
                return Ok(empty.reply(node, layout, Outcome::Conflict, Some(ticket), None));
            }
            let mut receipt = Receipt {
                schema: 1,
                binding,
                ticket,
                revision,
                installed: None,
            };
            publish_receipt(&state, &receipt)?;
            let result = match previous {
                Some(mut old) => upgrade(
                    layout,
                    &state,
                    &targets,
                    &mut artifact,
                    &mut old,
                    &check_stopped,
                ),
                None => apply(layout, &targets, &mut artifact),
            };
            if let Ok(verified) = result {
                ensure!(
                    Directory::owned(&layout.policy.state, layout.uid, true, false)?.chain
                        == state.chain,
                    "receipt directory changed during installation"
                );
                receipt.installed = Some(verified);
                publish_receipt(&state, &receipt)?;
            }
            let stages = Targets::open(layout)
                .ok()
                .map_or_else(Stages::default, |targets| targets.stages(layout));
            let outcome = if receipt.installed.as_ref().is_some_and(|expected| {
                stages.installed(expected) && backup_verified(layout, &state)
            }) {
                Outcome::Verified
            } else {
                Outcome::Unknown
            };
            Ok(stages.reply(node, layout, outcome, Some(ticket), None))
        }
        Operation::Readback { .. } => unreachable!(),
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::upgrade::stopped_unit;
    use super::*;
    use std::{
        fs,
        os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink},
        sync::{Arc, Barrier},
    };

    // Test artifacts only. Preserve the original local fixture and also admit
    // the standalone ELF in the published Linux AMD64 Rust preview bundle.
    const ORIGINAL_PIN: &str = "a78a49bb2b6e2c946dbbb927e72782def44eff815496448775325e71516d08c4";

    const PUBLISHED_PIN: &str = "cf6a6ad821f03e8bf6290c7c21ea326bbd0fe8268504c8320064c10e95c9f1cf";

    struct Fixture {
        root: tempfile::TempDir,
        home: PathBuf,
        config: PathBuf,
        policy: InstallPolicy,
    }

    fn unit_directory(unit: &Path) {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent(unit))
            .unwrap();
    }

    fn directory(path: &Path) {
        fs::create_dir(path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    fn file(path: &Path, bytes: &[u8], mode: u32) {
        fs::write(path, bytes).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    impl Fixture {
        fn new(executable: &Path) -> Self {
            // Honor a secure TMPDIR. Developer checkouts may be group-writable;
            // their private tempdirs cannot anchor a real installer policy.
            let chosen = env::temp_dir();
            let uid = unsafe { libc::geteuid() };
            let scratch = if Directory::walk(&chosen, uid, false).is_ok() {
                chosen
            } else {
                PathBuf::from("/tmp")
            };
            let root = crate::paths::private_fixture_builder()
                .tempdir_in(scratch)
                .unwrap();
            let base = root.path();
            for name in ["stage", "bin", "registries", "state", "home"] {
                directory(&base.join(name));
            }
            let home = base.join("home");
            let config = home.join(".config with space");
            let artifact = base.join("stage/soulsteads-skillstore");
            let bytes = fs::read(executable).unwrap();
            file(&artifact, &bytes, 0o500);
            let policy = InstallPolicy {
                artifact,
                artifact_sha256: digest(&bytes),
                replaces_sha256: None,
                executable: base.join("bin/Skillstore $fixture%\""),
                registry: base.join("registries/-private registry"),
                reviewer: "test-reviewer".into(),
                state: base.join("state"),
            };
            Self {
                root,
                home,
                config,
                policy,
            }
        }

        fn layout(&self) -> Layout<'_> {
            Layout::new(&self.policy, self.home.clone(), self.config.clone()).unwrap()
        }

        fn invoke(&self, operation: Operation) -> Reply {
            dispatch_in("local-machine", &self.layout(), operation).unwrap()
        }

        fn preview(&self) -> String {
            let reply = self.invoke(Operation::Preview);
            assert_eq!(reply.outcome, Outcome::Ready);
            assert!(reply.ticket.is_none());
            let revision = reply.revision.unwrap();
            assert!(hex(&revision, 64));
            revision
        }

        fn confirm(&self, revision: &str, ticket: Uuid) -> Reply {
            let reply = self.invoke(Operation::Confirm {
                revision: revision.into(),
                ticket,
            });
            assert_eq!(reply.ticket, Some(ticket));
            assert_eq!(reply.artifact_sha256, self.policy.artifact_sha256);
            assert!(
                !serde_json::to_string(&reply)
                    .unwrap()
                    .contains(self.root.path().to_str().unwrap())
            );
            reply
        }

        fn receipt(&self) -> PathBuf {
            self.policy.state.join(RECEIPT)
        }

        fn untouched(&self) {
            assert!(!self.policy.executable.exists());
            assert!(!self.policy.registry.exists());
            assert!(!self.config.exists());
            assert_eq!(fs::read_dir(&self.policy.state).unwrap().count(), 0);
        }
    }

    fn harmless() -> Fixture {
        Fixture::new(Path::new("/usr/bin/false"))
    }

    #[test]
    fn completed_admission_unlocks_even_with_a_retained_descriptor() {
        let fixture = harmless();
        let state = File::open(&fixture.policy.state).unwrap();
        let copied_for_child = state.try_clone().unwrap();
        let separate_request = File::open(&fixture.policy.state).unwrap();
        state.try_lock().unwrap();
        let guard = StateLock(&state);
        assert!(separate_request.try_lock().is_err());
        drop(guard);
        drop(state);
        separate_request.try_lock().unwrap();
        drop(copied_for_child);
    }

    #[test]
    fn shared_literal_exec_start_preserves_entire_inert_unit_for_admitted_paths() {
        fn legacy(policy: &InstallPolicy) -> Vec<u8> {
            let args = [
                policy.executable.to_str().unwrap(),
                "--store",
                policy.registry.to_str().unwrap(),
                "serve",
                "--host",
                "127.0.0.1",
                "--port",
                "8765",
                "--private-read",
            ]
            .map(|arg| {
                format!(
                    "\"{}\"",
                    arg.replace('\\', "\\\\")
                        .replace('"', "\\\"")
                        .replace('$', "$$")
                        .replace('%', "%%")
                )
            });
            format!(
                "[Unit]\nDescription=Soulsteads Agent Skillstore private registry listener\nAfter=network.target\n\n[Service]\nType=simple\nExecStart={}\nRestart=on-failure\nRestartSec=5s\nNoNewPrivileges=true\nPrivateTmp=true\n\n[Install]\nWantedBy=default.target\n",
                args.join(" "),
            ).into_bytes()
        }
        let mut fixture = harmless();
        let original_executable = fixture.policy.executable.clone();
        let original_registry = fixture.policy.registry.clone();
        assert_eq!(fixture.layout().unit_bytes(), legacy(&fixture.policy));
        // No executable or registry is created and no service manager is touched.
        for name in [
            "ordinary",
            "white space",
            "quotes\" and '",
            "back\\slash",
            "$HOME%N",
            "semi;colon",
            "unicode-é-雪",
            "leading-",
        ] {
            fixture.policy.executable = fixture.root.path().join("bin").join(name);
            fixture.policy.registry = fixture.root.path().join("registries").join(name);
            validate(&fixture.policy).unwrap();
            assert_eq!(fixture.layout().unit_bytes(), legacy(&fixture.policy));
        }
        fixture.policy.executable = original_executable;
        fixture.policy.registry = original_registry;
        fixture.untouched();
    }

    #[test]
    fn typed_contract_rejects_extra_fields_and_invalid_paths() {
        let mut fixture = harmless();
        validate(&fixture.policy).unwrap();
        let malformed = [
            json!({"operation":"status","path":"/unapproved"}),
            json!({"operation":"confirm","revision":"aa","ticket":Uuid::new_v4(),"argv":[]}),
            json!({"operation":"readback","ticket":"bad"}),
        ];
        for request in malformed {
            assert!(serde_json::from_value::<Operation>(request).is_err());
        }
        let valid = serde_json::from_value::<Operation>(json!({"operation":"preview"})).unwrap();
        assert!(matches!(valid, Operation::Preview));
        let original = fixture.policy.registry.clone();
        for invalid in [
            fixture.policy.state.join("bad"),
            PathBuf::from("relative/path"),
            PathBuf::from("/bad//path"),
            PathBuf::from("/bad/./path"),
            PathBuf::from("/bad/../path"),
            PathBuf::from("/bad/path\n"),
        ] {
            fixture.policy.registry = invalid;
            assert!(validate(&fixture.policy).is_err());
        }
        fixture.policy.registry = original;
        fixture.policy.artifact_sha256 = "A".repeat(64);
        assert!(validate(&fixture.policy).is_err());
        fixture.policy.artifact_sha256 = "a".repeat(64);
        fixture.policy.reviewer = "--other".into();
        assert!(validate(&fixture.policy).is_err());
        fixture.untouched();
    }

    #[test]
    fn preview_and_readback_are_inert_and_wrong_digest_refuses() {
        let mut fixture = harmless();
        let preview = fixture.preview();
        assert_eq!(fixture.preview(), preview);
        assert_eq!(fixture.invoke(Operation::Status).outcome, Outcome::Ready);
        assert!(fixture.invoke(Operation::Status).revision.is_none());
        let unknown = Uuid::new_v4();
        let readback = fixture.invoke(Operation::Readback { ticket: unknown });
        assert_eq!(readback.outcome, Outcome::Unknown);
        assert_eq!(readback.ticket, Some(unknown));
        fixture.untouched();
        fixture.policy.artifact_sha256 = "0".repeat(64);
        let refused = fixture.confirm(&preview, Uuid::new_v4());
        assert_eq!(refused.outcome, Outcome::Refused);
        assert!(refused.revision.is_none());
        fixture.untouched();
    }

    #[test]
    fn replacement_changes_revision_even_for_identical_artifact_and_no_effect() {
        let fixture = harmless();
        let first = fixture.preview();
        let artifact = &fixture.policy.artifact;
        let hold = artifact.with_extension("held");
        fs::rename(artifact, &hold).unwrap();
        file(artifact, &fs::read(hold).unwrap(), 0o500);
        let second = fixture.preview();
        assert_ne!(first, second);
        assert_eq!(
            fixture.confirm(&first, Uuid::new_v4()).outcome,
            Outcome::Conflict
        );
        fixture.untouched();
        let base = parent(&fixture.policy.registry);
        fs::rename(base, base.with_extension("held")).unwrap();
        directory(base);
        let third = fixture.preview();
        assert_ne!(second, third);
        assert_eq!(
            fixture.confirm(&second, Uuid::new_v4()).outcome,
            Outcome::Conflict
        );
        fixture.untouched();
    }

    #[test]
    fn unsafe_path_components_and_artifact_types_do_not_reach_an_effect() {
        let mut fixture = harmless();
        let real = fixture.policy.artifact.clone();
        fixture.policy.artifact = real.with_extension("link");
        symlink(&real, &fixture.policy.artifact).unwrap();
        assert_eq!(fixture.invoke(Operation::Preview).outcome, Outcome::Refused);
        fs::remove_file(&fixture.policy.artifact).unwrap();
        fixture.policy.artifact = real.with_extension("fifo");
        at::mkfifoat(CWD, &fixture.policy.artifact, Mode::from_bits_retain(0o700)).unwrap();
        assert_eq!(fixture.invoke(Operation::Preview).outcome, Outcome::Refused);
        fixture.policy.artifact = real;
        let unsafe_parent = fixture.root.path().join("unsafe-parent");
        symlink(parent(&fixture.policy.registry), &unsafe_parent).unwrap();
        fixture.policy.registry = unsafe_parent.join("new");
        assert_eq!(fixture.invoke(Operation::Preview).outcome, Outcome::Refused);
        fixture.untouched();
    }

    #[test]
    fn prior_destination_or_unit_configuration_conflicts_without_overwriting() {
        let fixture = harmless();
        let revision = fixture.preview();
        directory(&fixture.policy.registry);
        assert_eq!(
            fixture.confirm(&revision, Uuid::new_v4()).outcome,
            Outcome::Conflict
        );
        assert_eq!(fs::read_dir(&fixture.policy.registry).unwrap().count(), 0);
        fs::remove_dir(&fixture.policy.registry).unwrap();
        file(&fixture.policy.executable, b"other installation", 0o600);
        assert_eq!(
            fixture.invoke(Operation::Preview).outcome,
            Outcome::Conflict
        );
        assert_eq!(
            fs::read(&fixture.policy.executable).unwrap(),
            b"other installation"
        );
        fs::remove_file(&fixture.policy.executable).unwrap();
        let path = fixture.layout().unit;
        unit_directory(&path);
        file(&path, b"other unit", 0o600);
        assert_eq!(
            fixture.invoke(Operation::Preview).outcome,
            Outcome::Conflict
        );
        assert_eq!(fs::read(&path).unwrap(), b"other unit");
        fs::remove_file(&path).unwrap();
        let enabled = parent(&path).join("default.target.wants");
        directory(&enabled);
        symlink(&path, enabled.join(UNIT)).unwrap();
        assert_eq!(
            fixture.invoke(Operation::Preview).outcome,
            Outcome::Conflict
        );
        assert_eq!(fs::read_link(enabled.join(UNIT)).unwrap(), path);
        assert_eq!(fs::read_dir(&fixture.policy.state).unwrap().count(), 0);
        assert!(!fixture.policy.executable.exists() && !fixture.policy.registry.exists());
    }

    #[test]
    fn pending_ticket_survives_restart_and_blocks_new_effects() {
        let fixture = harmless();
        let revision = fixture.preview();
        let ticket = Uuid::new_v4();
        let layout = fixture.layout();
        let state = Directory::owned(&fixture.policy.state, layout.uid, true, false).unwrap();
        state.file.try_lock().unwrap();
        let guard = StateLock(&state.file);
        let copied_for_child = state.file.try_clone().unwrap();
        let pending = Receipt {
            schema: 1,
            binding: layout.binding("local-machine", &state),
            ticket,
            revision: revision.clone(),
            installed: None,
        };
        publish_receipt(&state, &pending).unwrap();
        assert_eq!(fixture.confirm(&revision, ticket).outcome, Outcome::Unknown);
        assert_eq!(fixture.invoke(Operation::Preview).outcome, Outcome::Unknown);
        // A concurrent child may retain the descriptor until exec.
        drop(guard);
        drop(state);
        let on_disk = fs::read(fixture.receipt()).unwrap();
        assert_eq!(
            fixture.invoke(Operation::Readback { ticket }).outcome,
            Outcome::Unknown
        );
        assert_eq!(fixture.confirm(&revision, ticket).outcome, Outcome::Unknown);
        assert_eq!(
            fixture.confirm(&revision, Uuid::new_v4()).outcome,
            Outcome::Conflict
        );
        drop(copied_for_child);
        assert_eq!(fs::read(fixture.receipt()).unwrap(), on_disk);
        assert!(
            !fixture.policy.executable.exists()
                && !fixture.policy.registry.exists()
                && !fixture.config.exists()
        );
    }

    #[test]
    fn installed_child_failure_leaves_exact_partial_readback_without_replay() {
        let fixture = harmless();
        let revision = fixture.preview();
        let ticket = Uuid::new_v4();
        let partial = fixture.confirm(&revision, ticket);
        assert_eq!(partial.outcome, Outcome::Unknown);
        assert!(
            partial.executable_verified && !partial.registry_initialized && !partial.unit_present
        );
        assert!(fixture.policy.registry.is_dir());
        assert_eq!(fs::read_dir(&fixture.policy.registry).unwrap().count(), 0);
        assert!(!fixture.config.exists());
        let receipt = fs::read(fixture.receipt()).unwrap();
        let executable = fs::metadata(&fixture.policy.executable).unwrap().ino();
        assert!(
            serde_json::from_slice::<Receipt>(&receipt)
                .unwrap()
                .installed
                .is_none()
        );
        for operation in [
            Operation::Readback { ticket },
            Operation::Confirm {
                revision: revision.clone(),
                ticket,
            },
        ] {
            let readback = fixture.invoke(operation);
            assert_eq!(readback.outcome, Outcome::Unknown);
            assert!(readback.executable_verified);
            assert_eq!(readback.ticket, Some(ticket));
        }
        assert_eq!(
            fixture.confirm(&revision, Uuid::new_v4()).outcome,
            Outcome::Conflict
        );
        assert_eq!(fs::read(fixture.receipt()).unwrap(), receipt);
        assert_eq!(
            fs::metadata(&fixture.policy.executable).unwrap().ino(),
            executable
        );
        assert!(!fixture.config.exists());
    }

    fn upgrade_fixture() -> Fixture {
        let mut f = harmless();
        let prior = fs::read("/usr/bin/true").unwrap();
        file(&f.policy.executable, &prior, 0o700);
        f.policy.replaces_sha256 = Some(digest(&prior));
        directory(&f.policy.registry);
        for child in ["skills", "proposals"] {
            directory(&f.policy.registry.join(child));
        }
        let at = "2026-01-01T00:00:00Z";
        let reviewer = &f.policy.reviewer;
        let json = json!({"format":1,"store_id":"store-0123456789ab","created_at":at,
            "policy":{"reviewers":[reviewer],"allow_self_review":false,"allow_agent_review":false}});
        file(
            &f.policy.registry.join("store.json"),
            &serde_json::to_vec(&json).unwrap(),
            0o600,
        );
        let mut event = json!({"seq":0,"action":"store.init","subject":"store","actor_kind":"human",
            "authenticated":false,"at":at,"prev":"0".repeat(64),"details":{"reviewers":[reviewer]}});
        event["hash"] = json!(digest(&serde_json::to_vec(&event).unwrap()));
        let audit = format!("{}\n", event);
        file(
            &f.policy.registry.join("audit.jsonl"),
            audit.as_bytes(),
            0o600,
        );
        file(&f.policy.registry.join(".lock"), b"", 0o600);
        file(
            &f.policy.registry.join("skills/local-state"),
            b"retain me",
            0o600,
        );
        let layout = f.layout();
        unit_directory(&layout.unit);
        file(&layout.unit, &layout.unit_bytes(), 0o600);
        f
    }

    #[test]
    fn upgrade_verifies_pinned_bytes_and_preserves_registry_and_inactive_unit() {
        let f = upgrade_fixture();
        let layout = f.layout();
        let call =
            |op| dispatch_with_service_check("local-machine", &layout, op, |_| true).unwrap();
        let preview = call(Operation::Preview);
        assert_eq!(preview.outcome, Outcome::Ready);
        assert_eq!(
            preview.replaces_sha256.as_ref(),
            f.policy.replaces_sha256.as_ref()
        );
        assert_eq!(fs::read_dir(&f.policy.state).unwrap().count(), 0);
        let revision = preview.revision.unwrap();
        let ticket = Uuid::new_v4();
        let done = call(Operation::Confirm { revision, ticket });
        assert_eq!(done.outcome, Outcome::Verified);
        assert_eq!(
            call(Operation::Readback { ticket }).outcome,
            Outcome::Verified
        );
        assert_eq!(
            fs::read(&f.policy.executable).unwrap(),
            fs::read(&f.policy.artifact).unwrap()
        );
        let backup = f.policy.state.join(BACKUP);
        assert_eq!(
            fs::read(&backup).unwrap(),
            fs::read("/usr/bin/true").unwrap()
        );
        assert_eq!(fs::metadata(&backup).unwrap().mode() & 0o777, 0o600);
        assert_eq!(fs::read(&layout.unit).unwrap(), layout.unit_bytes());
        assert_eq!(
            fs::read(f.policy.registry.join("skills/local-state")).unwrap(),
            b"retain me"
        );
        fs::remove_file(backup).unwrap();
        assert_eq!(
            call(Operation::Readback { ticket }).outcome,
            Outcome::Conflict
        );
    }

    #[test]
    fn upgrade_requires_locally_stopped_service_and_rechecks_before_replacement() {
        use std::cell::Cell;
        let f = upgrade_fixture();
        let layout = f.layout();
        let run = |op, stopped| {
            dispatch_with_service_check("local-machine", &layout, op, |_| stopped).unwrap()
        };
        assert_eq!(run(Operation::Preview, false).outcome, Outcome::Conflict);
        let revision = run(Operation::Preview, true).revision.unwrap();
        let ticket = Uuid::new_v4();
        let checks = Cell::new(0);
        let result = dispatch_with_service_check(
            "local-machine",
            &layout,
            Operation::Confirm { revision, ticket },
            |_| {
                checks.set(checks.get() + 1);
                checks.get() == 1
            },
        )
        .unwrap();
        assert_eq!(checks.get(), 2);
        assert_eq!(result.outcome, Outcome::Unknown);
        assert_eq!(
            fs::read(&f.policy.executable).unwrap(),
            fs::read("/usr/bin/true").unwrap()
        );
        assert_eq!(
            run(Operation::Readback { ticket }, true).outcome,
            Outcome::Unknown
        );
    }

    #[test]
    fn stopped_user_unit_requires_exact_complete_observation() {
        let unit = Path::new("/owner/.config/systemd/user").join(UNIT);
        let observation = format!(
            "Id={UNIT}\nLoadState=loaded\nActiveState=inactive\nSubState=dead\nMainPID=0\nControlPID=0\nJob=0\nFragmentPath={}\nDropInPaths=\nNeedDaemonReload=no\n",
            unit.display()
        );
        assert!(stopped_unit(&observation, &unit));
        for (a, b) in [
            ("inactive", "active"),
            ("Job=0", "Job=11"),
            ("MainPID=0", "MainPID=123"),
            ("NeedDaemonReload=no", "NeedDaemonReload=yes"),
            ("DropInPaths=", "DropInPaths=/usr/override.conf"),
        ] {
            assert!(!stopped_unit(&observation.replace(a, b), &unit));
        }
        assert!(!stopped_unit(&observation, &unit.with_extension("other")));
    }

    #[test]
    #[ignore = "requires exact pinned native artifact and a disposable Linux user namespace"]
    fn real_pinned_install_is_verified_inert_and_reopenable() {
        let raw = PathBuf::from(
            env::var_os("SAM_TEST_SKILLSTORE_ARTIFACT").expect("set pinned artifact path"),
        );
        let fixture = Fixture::new(&raw);
        assert!(
            matches!(
                fixture.policy.artifact_sha256.as_str(),
                ORIGINAL_PIN | PUBLISHED_PIN
            ),
            "expected the original test fixture or the pinned Linux AMD64 Rust preview"
        );
        let ticket = Uuid::new_v4();
        let revision = fixture.preview();
        fixture.untouched();
        let waiting = Arc::new(Barrier::new(2));
        let replies = thread::scope(|scope| {
            let run = || {
                waiting.wait();
                fixture.confirm(&revision, ticket)
            };
            let first = scope.spawn(run);
            let second = scope.spawn(run);
            [first.join().unwrap(), second.join().unwrap()]
        });
        assert!(
            replies
                .iter()
                .any(|reply| reply.outcome == Outcome::Verified),
            "{replies:?}"
        );
        assert!(
            replies
                .iter()
                .all(|reply| matches!(reply.outcome, Outcome::Verified | Outcome::Unknown))
        );
        let layout = fixture.layout();
        let readback = fixture.invoke(Operation::Readback { ticket });
        assert_eq!(readback.outcome, Outcome::Verified);
        assert!(
            readback.executable_verified && readback.registry_initialized && readback.unit_present
        );
        assert_eq!(fixture.invoke(Operation::Status).outcome, Outcome::Verified);
        assert_eq!(
            fixture.invoke(Operation::Preview).outcome,
            Outcome::Verified
        );
        assert_eq!(
            fixture.confirm(&revision, ticket).outcome,
            Outcome::Verified
        );
        assert_eq!(
            fixture.confirm(&"a".repeat(64), ticket).outcome,
            Outcome::Conflict
        );
        let wrong = fixture.invoke(Operation::Readback {
            ticket: Uuid::new_v4(),
        });
        assert_eq!(wrong.outcome, Outcome::Unknown);
        assert!(!wrong.executable_verified && !wrong.unit_present);
        assert_eq!(fs::read(&layout.unit).unwrap(), layout.unit_bytes());
        for (path, mode) in [
            (&fixture.policy.executable, 0o700),
            (&layout.unit, 0o600),
            (&fixture.policy.registry, 0o700),
            (&fixture.receipt(), 0o600),
        ] {
            assert_eq!(fs::metadata(path).unwrap().mode() & 0o777, mode);
        }
        assert!(!parent(&layout.unit).join("default.target.wants").exists());
        assert!(!fixture.policy.registry.join("tokens.json").exists());
        assert_eq!(fs::read_dir(parent(&layout.unit)).unwrap().count(), 1);
        assert_eq!(fs::read_dir(&fixture.policy.state).unwrap().count(), 2);
        assert!(fixture.policy.state.join(COMPLETE_RECEIPT).is_file());
        // Exact bytes copied over an unrelated unit are not this installation.
        let replacement = layout.unit.with_extension("temporary");
        file(&replacement, &layout.unit_bytes(), 0o600);
        fs::rename(replacement, &layout.unit).unwrap();
        let drift = fixture.invoke(Operation::Readback { ticket });
        assert_eq!(drift.outcome, Outcome::Conflict);
        assert!(drift.unit_present);
    }
}
