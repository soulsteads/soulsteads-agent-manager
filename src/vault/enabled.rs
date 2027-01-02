use super::{Snapshot, Status};
use crate::transport::{Fleet, SshTarget};
use age::{
    Identity, Recipient,
    secrecy::{ExposeSecret, SecretString},
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use subtle::ConstantTimeEq;
use tokio::sync::watch;
use uuid::Uuid;

const LIFETIME: Duration = Duration::from_secs(15 * 60);
const MAX_SECRET: usize = 16 * 1024;
const MAX_RECORDS: i64 = 128;
const MAX_BINDINGS: i64 = 64;
const MAX_CIPHERTEXT: i64 = 128 * 1024;
const WORK_FACTOR: u8 = 17;

pub(crate) enum Error {
    Invalid,
    Rejected,
    Conflict,
    Locked,
    Missing,
    Fault,
    ProviderUnavailable,
    ProviderPolicy,
    ProviderAbsent,
    ProviderRevoked { id: Uuid, machines: Vec<String> },
}

type Result<T> = std::result::Result<T, Error>;

impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
        Self::Fault
    }
}

impl From<std::io::Error> for Error {
    fn from(_: std::io::Error) -> Self {
        Self::Fault
    }
}

pub(crate) struct Secret(pub(super) SecretString);

impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: serde::Deserializer<'de>>(de: D) -> std::result::Result<Self, D::Error> {
        String::deserialize(de).map(|value| Self(SecretString::from(value)))
    }
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    ApiSecret,
    SshPrivateKey,
}

impl Kind {
    fn db(self) -> &'static str {
        match self {
            Self::ApiSecret => "api_secret",
            Self::SshPrivateKey => "ssh_private_key",
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Command {
    Initialize {
        passphrase: Secret,
    },
    Unlock {
        passphrase: Secret,
    },
    Lock {},
    Add {
        kind: Kind,
        label: String,
        secret: Secret,
    },
    GenerateSsh {
        label: String,
    },
    PrepareHost {
        machine: String,
        revision: Uuid,
        credential_revision: Uuid,
        host_fingerprint: String,
        setup_key: Secret,
        packages: Vec<crate::messaging_artifact::NativeProduct>,
        #[serde(default)]
        workboard_service: bool,
        #[serde(default)]
        docker: Option<crate::host_setup::DockerSocket>,
    },
    Rotate {
        id: Uuid,
        revision: Uuid,
        secret: Secret,
    },
    Delete {
        id: Uuid,
        revision: Uuid,
    },
    BindSsh {
        machine: String,
        id: Uuid,
        revision: Uuid,
    },
    UnbindSsh {
        machine: String,
        revision: Uuid,
    },
    ConnectProvider {
        provider: String,
        client_secret: Secret,
        passphrase: Secret,
    },
    DisconnectProvider {
        provider: String,
    },
    InspectProviderItem {
        provider: String,
        item_id: Uuid,
        kind: Kind,
    },
    ApproveProviderImport {
        review: Uuid,
        label: String,
    },
    InspectProviderRefresh {
        id: Uuid,
        revision: Uuid,
    },
    ApproveProviderRefresh {
        review: Uuid,
    },
    RevokeProviderImport {
        id: Uuid,
        revision: Uuid,
    },
}

#[derive(Serialize)]
pub(crate) struct Record {
    id: String,
    revision: String,
    kind: Kind,
    label: String,
    updated_ms: i64,
    fingerprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<ProviderSource>,
}

#[derive(Serialize)]
pub(crate) struct Target {
    machine: String,
    host: Option<String>,
    user: Option<String>,
    port: Option<u16>,
    host_fingerprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    helper_version: Option<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    packages: Vec<(crate::messaging_artifact::NativeProduct, &'static str)>,
    credential_id: Option<String>,
    revision: Option<String>,
    policy_changed: bool,
}

struct Session {
    token: Uuid,
    expires: Instant,
    identity: age::pq::Identity,
    grants: HashMap<String, watch::Sender<()>>,
    provider: providers::SessionState,
}

pub(crate) struct SshLease {
    pub key: SecretString,
    pub public_key: String,
    pub revoke: watch::Receiver<()>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordPayload {
    id: Uuid,
    kind: Kind,
    secret: Secret,
}

#[derive(Serialize)]
struct EncodedRecord<'a> {
    id: Uuid,
    kind: Kind,
    secret: &'a str,
}

pub(crate) struct Vault {
    path: PathBuf,
    session: Mutex<Option<Session>>,
    providers: Vec<super::provider::Policy>,
    provider_runtime: Option<super::provider::Runtime>,
}

mod providers;
use providers::ProviderSource;
pub(crate) use providers::{ProviderCard, ProviderReview};

impl Vault {
    fn new(root: &Path) -> Self {
        Self {
            path: root.join("vault.db"),
            session: Mutex::new(None),
            providers: Vec::new(),
            provider_runtime: None,
        }
    }

    pub fn configured(paths: &crate::paths::ManagerPaths) -> anyhow::Result<Self> {
        let mut vault = Self::new(paths.state());
        vault.providers = super::provider::load(paths.config())?;
        vault.provider_runtime =
            super::provider::Runtime::prepare(paths.state(), !vault.providers.is_empty())
                .ok()
                .flatten();
        Ok(vault)
    }

    pub fn check(paths: &crate::paths::ManagerPaths) -> anyhow::Result<()> {
        super::provider::load(paths.config()).map(|_| ())
    }

    fn connection(&self, create: bool) -> Result<Option<Connection>> {
        let metadata = match fs::symlink_metadata(&self.path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && !create => {
                return Ok(None);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                match OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&self.path)
                {
                    Ok(file) => file.metadata()?,
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                        fs::symlink_metadata(&self.path)?
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            Err(error) => return Err(error.into()),
        };
        // SAFETY: geteuid returns the process's effective user and takes no arguments.
        let owner = unsafe { libc::geteuid() };
        if !metadata.is_file()
            || metadata.uid() != owner
            || metadata.mode() & 0o077 != 0
            || metadata.nlink() != 1
        {
            return Err(Error::Fault);
        }
        let db = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.busy_timeout(Duration::from_millis(150))?;
        db.execute_batch(
            "PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF; PRAGMA secure_delete=ON;",
        )?;
        let version = db.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?;
        if !(0..=2).contains(&version) {
            return Err(Error::Fault);
        }
        Ok(Some(db))
    }

    fn wrapped(db: &Connection) -> Result<Option<Vec<u8>>> {
        let version = db.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?;
        if version == 0 {
            return Ok(None);
        }
        let bytes: Vec<u8> = db.query_row(
            "SELECT wrapped FROM identity WHERE singleton=1 AND length(wrapped) <= ?",
            [MAX_CIPHERTEXT],
            |row| row.get(0),
        )?;
        Ok(Some(bytes))
    }

    fn session(&self) -> Result<MutexGuard<'_, Option<Session>>> {
        let mut session = self.session.lock().map_err(|_| Error::Fault)?;
        if session
            .as_ref()
            .is_some_and(|item| item.expires <= Instant::now())
        {
            *session = None;
        }
        Ok(session)
    }

    pub fn expire(&self) {
        if let Ok(mut state) = self.session()
            && let Some(active) = state.as_mut()
        {
            active.provider.expire();
        }
    }

    pub fn session_active(&self, token: Uuid) -> bool {
        self.session()
            .is_ok_and(|mut state| Self::allowed(&mut state, Some(token)).is_ok())
    }

    fn allowed(session: &mut Option<Session>, token: Option<Uuid>) -> Result<&mut Session> {
        let token = token.ok_or(Error::Locked)?;
        session
            .as_mut()
            .filter(|session| bool::from(session.token.as_bytes().ct_eq(token.as_bytes())))
            .ok_or(Error::Locked)
    }

    pub fn snapshot(&self, token: Option<Uuid>, fleet: &Fleet) -> Result<Snapshot> {
        let db = self.connection(false)?;
        let mut session = self.session()?;
        let active = Self::allowed(&mut session, token).ok();
        let mut snapshot = Snapshot {
            status: if active.is_some() {
                Status::Unlocked
            } else if db
                .as_ref()
                .map(Self::wrapped)
                .transpose()?
                .flatten()
                .is_some()
            {
                Status::Locked
            } else {
                Status::Uninitialized
            },
            expires_in_seconds: active.map(|session| {
                session
                    .expires
                    .saturating_duration_since(Instant::now())
                    .as_secs()
            }),
            records: Vec::new(),
            targets: Vec::new(),
            session: None,
            providers: Vec::new(),
            review: None,
        };
        if let (Status::Unlocked, Some(db)) = (&snapshot.status, db) {
            let mut query = db.prepare("SELECT id, revision, kind, label, updated_ms, fingerprint FROM records ORDER BY label COLLATE NOCASE, id LIMIT ?")?;
            snapshot.records = query
                .query_map([MAX_RECORDS], record_row)?
                .collect::<rusqlite::Result<_>>()?;
            let active = Self::allowed(&mut session, token)?;
            self.project_provider_state(&db, active, &mut snapshot)?;
            let mut query = db.prepare("SELECT machine, credential, target, revision FROM ssh_bindings ORDER BY machine LIMIT ?")?;
            let mut bindings = query
                .query_map([MAX_BINDINGS], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        Binding {
                            id: row.get(1)?,
                            target: row.get(2)?,
                            revision: row.get(3)?,
                        },
                    ))
                })?
                .collect::<rusqlite::Result<HashMap<_, _>>>()?;
            for machine in &fleet.machine {
                let Some(target) = &machine.vault_ssh else {
                    continue;
                };
                let row = bindings.remove(&machine.id);
                let policy_changed = if let Some(binding) = &row {
                    binding.target != target.digest(&machine.id)
                        || !self.provider_use_allowed(&db, &binding.id, Kind::SshPrivateKey)?
                } else {
                    false
                };
                snapshot.targets.push(Target {
                    machine: machine.id.clone(),
                    host: Some(target.host.clone()),
                    port: Some(target.port),
                    user: Some(target.user.clone()),
                    packages: crate::host_setup::packages(),
                    helper_version: cfg!(target_os = "linux").then_some(crate::host_setup::VERSION),
                    host_fingerprint: Some(target.host_fingerprint().ok_or(Error::Fault)?),
                    credential_id: row.as_ref().map(|binding| binding.id.clone()),
                    revision: row.map(|binding| binding.revision),
                    policy_changed,
                });
            }
            snapshot
                .targets
                .extend(bindings.into_iter().map(|(machine, grant)| Target {
                    machine,
                    host: None,
                    port: None,
                    user: None,
                    helper_version: None,
                    packages: vec![],
                    host_fingerprint: None,
                    credential_id: Some(grant.id),
                    revision: Some(grant.revision),
                    policy_changed: true,
                }));
            snapshot
                .targets
                .sort_by(|left, right| left.machine.cmp(&right.machine));
        }
        Ok(snapshot)
    }

    fn open_session(&self, identity: age::pq::Identity) -> Result<Uuid> {
        let token = Uuid::new_v4();
        *self.session()? = Some(Session {
            token,
            expires: Instant::now() + LIFETIME,
            identity,
            grants: HashMap::new(),
            provider: providers::SessionState::new(),
        });
        Ok(token)
    }

    pub fn execute(
        &self,
        token: Option<Uuid>,
        operation: Command,
        fleet: &Fleet,
    ) -> Result<Snapshot> {
        let new_token = match operation {
            Command::Initialize { passphrase } => {
                if self
                    .connection(false)?
                    .as_ref()
                    .map(Self::wrapped)
                    .transpose()?
                    .flatten()
                    .is_some()
                {
                    return Err(Error::Conflict);
                }
                validate_passphrase(&passphrase)?;
                let identity = age::pq::Identity::generate();
                let mut recipient = age::scrypt::Recipient::new(passphrase.0);
                recipient.set_work_factor(WORK_FACTOR);
                let encoded = identity.to_string();
                let wrapped = seal(&recipient, |writer| {
                    writer.write_all(encoded.expose_secret().as_bytes())
                })?;
                let mut db = self.connection(true)?.ok_or(Error::Fault)?;
                let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
                if Self::wrapped(&tx)?.is_some() {
                    return Err(Error::Conflict);
                }
                tx.execute_batch("CREATE TABLE identity (singleton INTEGER PRIMARY KEY CHECK (singleton=1), wrapped BLOB NOT NULL);
                    CREATE TABLE records (id TEXT PRIMARY KEY NOT NULL, revision TEXT NOT NULL, kind TEXT NOT NULL CHECK (kind IN ('api_secret', 'ssh_private_key')),
                    label TEXT NOT NULL, updated_ms INTEGER NOT NULL, fingerprint TEXT, public_key TEXT, ciphertext BLOB NOT NULL);
                    CREATE TABLE ssh_bindings (machine TEXT PRIMARY KEY NOT NULL, target TEXT NOT NULL, revision TEXT NOT NULL,
                    credential TEXT NOT NULL REFERENCES records(id) ON DELETE RESTRICT);
                    PRAGMA user_version=1;")?;
                tx.execute("INSERT INTO identity VALUES (1, ?)", [wrapped])?;
                tx.commit()?;
                Some(self.open_session(identity)?)
            }
            Command::Unlock { passphrase } => {
                validate_passphrase(&passphrase).map_err(|_| Error::Rejected)?;
                let db = self.connection(false)?.ok_or(Error::Conflict)?;
                let wrapped = Self::wrapped(&db)?.ok_or(Error::Conflict)?;
                let mut recipient = age::scrypt::Identity::new(passphrase.0);
                recipient.set_max_work_factor(WORK_FACTOR);
                let mut input = decrypt(&wrapped, &recipient).map_err(|_| Error::Rejected)?;
                let mut identity = String::new();
                use std::io::Read;
                let read = (&mut input).take(4096).read_to_string(&mut identity);
                let identity = SecretString::from(identity);
                read.map_err(|_| Error::Rejected)?;
                let identity = identity
                    .expose_secret()
                    .parse()
                    .map_err(|_| Error::Rejected)?;
                Some(self.open_session(identity)?)
            }
            Command::Lock {} => {
                let mut session = self.session()?;
                Self::allowed(&mut session, token)?;
                *session = None;
                None
            }
            operation @ (Command::ConnectProvider { .. }
            | Command::DisconnectProvider { .. }
            | Command::InspectProviderItem { .. }
            | Command::ApproveProviderImport { .. }
            | Command::InspectProviderRefresh { .. }
            | Command::ApproveProviderRefresh { .. }
            | Command::RevokeProviderImport { .. }) => {
                self.provider_edit(token, operation)?;
                None
            }
            operation => {
                self.edit(token, operation, fleet)?;
                None
            }
        };
        let mut output = self.snapshot(new_token.or(token), fleet)?;
        output.session = new_token;
        Ok(output)
    }

    fn edit(&self, token: Option<Uuid>, operation: Command, fleet: &Fleet) -> Result<()> {
        {
            let mut state = self.session()?;
            Self::allowed(&mut state, token)?;
        }
        let mut db = self.connection(false)?.ok_or(Error::Fault)?;
        let operation = match operation {
            Command::GenerateSsh { label } => {
                let key =
                    ssh_key::PrivateKey::random(&mut rand_core::OsRng, ssh_key::Algorithm::Ed25519)
                        .map_err(|_| Error::Fault)?;
                let pem = key
                    .to_openssh(ssh_key::LineEnding::LF)
                    .map_err(|_| Error::Fault)?;
                Command::Add {
                    label,
                    kind: Kind::SshPrivateKey,
                    secret: Secret(SecretString::from(pem.to_string())),
                }
            }
            other => other,
        };
        let prepared_key = match &operation {
            Command::Add { kind, secret, .. } => inspect_secret(*kind, secret)?,
            Command::Rotate {
                id,
                revision,
                secret,
            } => {
                if providers::link(&db, &id.to_string())?.is_some() {
                    return Err(Error::Conflict);
                }
                inspect_secret(record(&db, *id, *revision)?.kind, secret)?
            }
            _ => None,
        };
        let mut state = self.session()?;
        let session = Self::allowed(&mut state, token)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut invalidate = Vec::new();
        match operation {
            Command::Add {
                kind,
                label,
                secret,
            } => {
                let label = label.trim();
                if !valid_label(label) {
                    return Err(Error::Invalid);
                }
                if tx.query_row("SELECT count(*) FROM records", [], |row| {
                    row.get::<_, i64>(0)
                })? >= MAX_RECORDS
                {
                    return Err(Error::Conflict);
                }
                let id = Uuid::new_v4();
                let (public, fingerprint) = split_key(prepared_key);
                let ciphertext = seal_record(&session.identity, id, kind, &secret)?;
                tx.execute(
                    "INSERT INTO records VALUES (?,?,?,?,?,?,?,?)",
                    params![
                        id.to_string(),
                        Uuid::new_v4().to_string(),
                        kind.db(),
                        label,
                        now()?,
                        fingerprint,
                        public,
                        ciphertext
                    ],
                )?;
            }
            Command::Rotate {
                id,
                revision,
                secret,
            } => {
                let current = record(&tx, id, revision)?;
                if providers::link(&tx, &id.to_string())?.is_some() {
                    return Err(Error::Conflict);
                }
                let (public, fingerprint) = split_key(prepared_key);
                let ciphertext = seal_record(&session.identity, id, current.kind, &secret)?;
                tx.execute("UPDATE records SET revision=?,updated_ms=?,fingerprint=?,public_key=?,ciphertext=? WHERE id=?", params![Uuid::new_v4().to_string(), now()?, fingerprint, public, ciphertext, id.to_string()])?;
                let mut query =
                    tx.prepare("SELECT machine FROM ssh_bindings WHERE credential=?")?;
                invalidate = query
                    .query_map([id.to_string()], |row| row.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
            }
            Command::Delete { id, revision } => {
                record(&tx, id, revision)?;
                if tx.query_row(
                    "SELECT EXISTS (SELECT 1 FROM ssh_bindings WHERE credential=?)",
                    [id.to_string()],
                    |row| row.get::<_, bool>(0),
                )? {
                    return Err(Error::Conflict);
                }
                tx.execute("DELETE FROM records WHERE id=?", [id.to_string()])?;
            }
            Command::BindSsh {
                machine,
                id,
                revision,
            } => {
                let target = fleet
                    .machine
                    .iter()
                    .find(|item| item.id == machine)
                    .and_then(|item| item.vault_ssh.as_ref())
                    .ok_or(Error::Missing)?;
                let credential = record(&tx, id, revision)?;
                self.check_provider_use(&tx, &credential.id, credential.kind)?;
                if credential.kind != Kind::SshPrivateKey {
                    return Err(Error::Invalid);
                }
                if binding(&tx, &machine)?.is_some() {
                    return Err(Error::Conflict);
                }
                if tx.query_row("SELECT count(*) FROM ssh_bindings", [], |row| {
                    row.get::<_, i64>(0)
                })? >= MAX_BINDINGS
                {
                    return Err(Error::Conflict);
                }
                tx.execute(
                    "INSERT INTO ssh_bindings VALUES (?,?,?,?)",
                    params![
                        machine,
                        target.digest(&machine),
                        Uuid::new_v4().to_string(),
                        id.to_string()
                    ],
                )?;
            }
            Command::UnbindSsh { machine, revision } => {
                if tx.execute(
                    "DELETE FROM ssh_bindings WHERE machine=? AND revision=?",
                    params![machine, revision.to_string()],
                )? != 1
                {
                    return Err(Error::Conflict);
                }
                invalidate.push(machine);
            }
            _ => return Err(Error::Invalid),
        }
        tx.commit()?;
        for machine in invalidate {
            session.grants.remove(&machine);
        }
        Ok(())
    }

    // Called only for an operator-pinned dashboard binding. Never serialize this
    // value to the Manager browser or let a request choose a credential ID.
    pub(crate) fn router_operator_key(
        &self,
        token: Option<Uuid>,
        id: Uuid,
    ) -> Result<axum::http::HeaderValue> {
        let mut state = self.session()?;
        let session = Self::allowed(&mut state, token)?;
        let db = self.connection(false)?.ok_or(Error::Missing)?;
        let id_text = id.to_string();
        let bytes: Vec<u8> = db.query_row(
            "SELECT ciphertext FROM records WHERE id=? AND kind='api_secret' AND length(ciphertext) <= ?",
            params![id_text, MAX_CIPHERTEXT], |row| row.get(0),
        ).optional()?.ok_or(Error::Missing)?;
        self.check_provider_use(&db, &id_text, Kind::ApiSecret)?;
        let payload: RecordPayload = serde_json::from_reader(decrypt(&bytes, &session.identity)?)
            .map_err(|_| Error::Fault)?;
        let key = payload.secret.0.expose_secret();
        if payload.id != id
            || payload.kind != Kind::ApiSecret
            || key.len() != 43
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        {
            return Err(Error::Rejected);
        }
        let mut value = [0_u8; 50];
        value[..7].copy_from_slice(b"Bearer ");
        value[7..].copy_from_slice(key.as_bytes());
        let header = axum::http::HeaderValue::from_bytes(&value);
        value.fill(0);
        let mut header = header.map_err(|_| Error::Rejected)?;
        header.set_sensitive(true);
        Ok(header)
    }

    pub(crate) fn setup_lease(
        &self,
        token: Option<Uuid>,
        machine: &str,
        target: &SshTarget,
        revision: Uuid,
        credential_revision: Uuid,
        setup_key: Secret,
    ) -> Result<(SshLease, String)> {
        let mut lease = self.ssh(token, machine, target)?;
        let db = self.connection(false)?.ok_or(Error::Missing)?;
        let grant = binding(&db, machine)?.ok_or(Error::Missing)?;
        if grant.revision != revision.to_string() || grant.target != target.digest(machine) {
            return Err(Error::Conflict);
        }
        record(
            &db,
            Uuid::parse_str(&grant.id).map_err(|_| Error::Fault)?,
            credential_revision,
        )?;
        let setup = inspect_secret(Kind::SshPrivateKey, &setup_key)?.ok_or(Error::Invalid)?;
        if setup.public == lease.public_key {
            return Err(Error::Invalid);
        }
        let dedicated = std::mem::replace(&mut lease.public_key, setup.public);
        lease.key = setup_key.0;
        Ok((lease, dedicated))
    }

    pub fn ssh(&self, token: Option<Uuid>, machine: &str, target: &SshTarget) -> Result<SshLease> {
        let mut state = self.session()?;
        let session = Self::allowed(&mut state, token)?;
        let db = self.connection(false)?.ok_or(Error::Fault)?;
        let grant = binding(&db, machine)?
            .filter(|binding| binding.target == target.digest(machine))
            .ok_or(Error::Missing)?;
        self.check_provider_use(&db, &grant.id, Kind::SshPrivateKey)?;
        let (public_key, ciphertext): (String, Vec<u8>) = db.query_row("SELECT public_key,ciphertext FROM records WHERE id=? AND kind='ssh_private_key' AND length(ciphertext) <= ?", params![grant.id, MAX_CIPHERTEXT], |row| Ok((row.get(0)?, row.get(1)?)))?;
        if !crate::transport::valid_public_key(&public_key) {
            return Err(Error::Fault);
        }
        let bytes = decrypt(&ciphertext, &session.identity)?;
        let payload: RecordPayload = serde_json::from_reader(bytes).map_err(|_| Error::Fault)?;
        if payload.id.to_string() != grant.id || payload.kind != Kind::SshPrivateKey {
            return Err(Error::Fault);
        }
        let revoke = session
            .grants
            .entry(machine.to_owned())
            .or_insert_with(|| watch::channel(()).0)
            .subscribe();
        Ok(SshLease {
            key: payload.secret.0,
            public_key,
            revoke,
        })
    }

    pub fn permits_ssh(
        &self,
        token: Option<Uuid>,
        machine: &str,
        target: &SshTarget,
    ) -> Result<()> {
        let mut state = self.session()?;
        Self::allowed(&mut state, token)?;
        let db = self.connection(false)?.ok_or(Error::Fault)?;
        let grant = binding(&db, machine)?
            .filter(|grant| grant.target == target.digest(machine))
            .ok_or(Error::Missing)?;
        self.check_provider_use(&db, &grant.id, Kind::SshPrivateKey)?;
        Ok(())
    }
}

struct Binding {
    id: String,
    target: String,
    revision: String,
}

fn binding(db: &Connection, machine: &str) -> Result<Option<Binding>> {
    Ok(db
        .query_row(
            "SELECT credential,target,revision FROM ssh_bindings WHERE machine=?",
            [machine],
            |row| {
                Ok(Binding {
                    id: row.get(0)?,
                    target: row.get(1)?,
                    revision: row.get(2)?,
                })
            },
        )
        .optional()?)
}

fn record_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Record> {
    let kind: String = row.get(2)?;
    let kind = match kind.as_str() {
        "api_secret" => Kind::ApiSecret,
        "ssh_private_key" => Kind::SshPrivateKey,
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    Ok(Record {
        id: row.get(0)?,
        revision: row.get(1)?,
        kind,
        label: row.get(3)?,
        updated_ms: row.get(4)?,
        fingerprint: row.get(5)?,
        source: None,
    })
}

fn record(db: &Connection, id: Uuid, revision: Uuid) -> Result<Record> {
    db.query_row("SELECT id, revision, kind, label, updated_ms, fingerprint FROM records WHERE id=? AND revision=?", params![id.to_string(), revision.to_string()], record_row).optional()?.ok_or(Error::Conflict)
}

fn now() -> Result<i64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::Fault)?
        .as_millis()
        .try_into()
        .map_err(|_| Error::Fault)
}

fn validate_passphrase(secret: &Secret) -> Result<()> {
    let value = secret.0.expose_secret();
    if !(12..=256).contains(&value.len()) || value.as_bytes().contains(&0) {
        return Err(Error::Invalid);
    }
    Ok(())
}

pub(super) fn valid_label(label: &str) -> bool {
    !label.trim().is_empty() && label.chars().count() <= 80 && !label.chars().any(char::is_control)
}

fn seal(
    recipient: &dyn Recipient,
    put: impl FnOnce(&mut dyn Write) -> std::io::Result<()>,
) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    let mut encrypted = age::Encryptor::with_recipients(std::iter::once(recipient))
        .map_err(|_| Error::Fault)?
        .wrap_output(&mut output)?;
    put(&mut encrypted)?;
    encrypted.finish()?;
    Ok(output)
}

fn decrypt<'a>(input: &'a [u8], identity: &dyn Identity) -> Result<impl std::io::Read + 'a> {
    age::Decryptor::new(input)
        .map_err(|_| Error::Fault)?
        .decrypt(std::iter::once(identity))
        .map_err(|_| Error::Fault)
}

fn seal_record(
    identity: &age::pq::Identity,
    id: Uuid,
    kind: Kind,
    secret: &Secret,
) -> Result<Vec<u8>> {
    seal(&identity.to_public(), |writer| {
        serde_json::to_writer(
            writer,
            &EncodedRecord {
                id,
                kind,
                secret: secret.0.expose_secret(),
            },
        )
        .map_err(std::io::Error::other)
    })
}

struct Key {
    public: String,
    fingerprint: String,
}

fn inspect_secret(kind: Kind, secret: &Secret) -> Result<Option<Key>> {
    let value = secret.0.expose_secret();
    if value.is_empty() || value.len() > MAX_SECRET || value.as_bytes().contains(&0) {
        return Err(Error::Invalid);
    }
    if kind == Kind::ApiSecret {
        return Ok(None);
    }
    let public = keygen(&["-y", "-P", "", "-f", "/dev/stdin"], value.as_bytes())?;
    let mut parts = public.split_whitespace();
    let (Some(algorithm), Some(key)) = (parts.next(), parts.next()) else {
        return Err(Error::Invalid);
    };
    let public = format!("{algorithm} {key}");
    if !crate::transport::valid_public_key(&public) {
        return Err(Error::Invalid);
    }
    let fingerprint = keygen(&["-lf", "-", "-E", "sha256"], public.as_bytes())?;
    let fingerprint = fingerprint
        .split_whitespace()
        .nth(1)
        .filter(|value| value.starts_with("SHA256:") && value.len() <= 60)
        .ok_or(Error::Invalid)?
        .to_owned();
    Ok(Some(Key {
        public,
        fingerprint,
    }))
}

fn split_key(key: Option<Key>) -> (Option<String>, Option<String>) {
    match key {
        Some(key) => (Some(key.public), Some(key.fingerprint)),
        None => (None, None),
    }
}

fn keygen(args: &[&str], value: &[u8]) -> Result<String> {
    use std::process::{Command, Stdio};
    let mut child = Command::new("/usr/bin/ssh-keygen")
        .args(args)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().ok_or(Error::Fault)?;
    let write = input.write_all(value).and_then(|()| input.write_all(b"\n"));
    drop(input);
    let output = child.wait_with_output()?;
    if write.is_err() || !output.status.success() || output.stdout.len() > 8192 {
        return Err(Error::Invalid);
    }
    String::from_utf8(output.stdout).map_err(|_| Error::Invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_vault_uses_separate_state_and_provider_paths() -> anyhow::Result<()> {
        let (_dir, paths) = crate::paths::split_fixture()?;
        std::fs::write(paths.state().join("vault-providers.toml"), "not config")?;
        Vault::check(&paths)?;
        let vault = Vault::configured(&paths)?;
        assert_eq!(vault.path, paths.state().join("vault.db"));
        assert!(vault.providers.is_empty());
        assert!(!vault.path.exists());
        assert!(!paths.config().join("vault.db").exists());
        // Invalid selected config cannot be rescued by a valid state decoy.
        std::fs::write(paths.state().join("vault-providers.toml"), "provider = []")?;
        crate::paths::private_fixture_file(
            &paths.config().join("vault-providers.toml"),
            b"invalid static policy",
        )?;
        assert!(Vault::check(&paths).is_err());
        Ok(())
    }

    #[test]
    fn requests_reject_unknown_secret_fields() {
        assert!(serde_json::from_str::<Command>(r#"{"op":"lock"}"#).is_ok());
        assert!(serde_json::from_str::<Command>(r#"{"op":"lock","extra":"fixture"}"#).is_err());
        assert!(serde_json::from_str::<Command>(r#"{"op":"add","kind":"api_secret","label":"Fixture","secret":"fixture","target":"blocked"}"#).is_err());
    }

    #[tokio::test]
    async fn expiry_drops_the_identity_and_revokes_existing_leases() {
        let root = tempfile::tempdir().unwrap();
        let vault = Vault::new(root.path());
        let token = vault
            .open_session(age::pq::Identity::generate())
            .ok()
            .unwrap();
        let mut receiver = {
            let mut state = vault.session().ok().unwrap();
            assert!(Vault::allowed(&mut state, None).is_err());
            assert!(Vault::allowed(&mut state, Some(Uuid::new_v4())).is_err());
            let session = Vault::allowed(&mut state, Some(token)).ok().unwrap();
            session.expires = Instant::now();
            let (sender, receiver) = watch::channel(());
            session.grants.insert("fixture".into(), sender);
            receiver
        };
        vault.expire();
        assert!(vault.session().ok().unwrap().is_none());
        assert!(receiver.changed().await.is_err());
        assert!(!vault.path.exists());
    }
}
