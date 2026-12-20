use super::{
    Command, Error, Kind, MAX_RECORDS, Result, Secret, Session, Snapshot, Vault, inspect_secret,
    now, record, seal_record, split_key, valid_label,
};
use crate::vault::provider::{Connection as ProviderConnection, Policy};
use age::secrecy::ExposeSecret;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::sync::watch;
use uuid::Uuid;

const REVIEW_TIME: Duration = Duration::from_secs(45);

pub(super) struct SessionState {
    alive: watch::Sender<()>,
    connections: HashMap<String, Arc<ProviderConnection>>,
    review: Option<Review>,
}

impl SessionState {
    pub fn new() -> Self {
        Self {
            alive: watch::channel(()).0,
            connections: HashMap::new(),
            review: None,
        }
    }

    pub fn expire(&mut self) {
        self.connections
            .retain(|_, connection| connection.remaining().is_some());
        if self.review.as_ref().is_some_and(|review| {
            review.expires <= Instant::now() || !self.connections.contains_key(&review.provider)
        }) {
            self.review = None;
        }
    }

    fn connection(&mut self, provider: &str) -> Result<Arc<ProviderConnection>> {
        self.expire();
        self.connections
            .get(provider)
            .cloned()
            .ok_or(Error::ProviderUnavailable)
    }
}

#[derive(Serialize)]
pub(crate) struct ProviderCard {
    id: String,
    label: String,
    origin: String,
    state: &'static str,
    expires_in_seconds: Option<u64>,
}

#[derive(Serialize)]
pub(crate) struct ProviderSource {
    provider: String,
    item_suffix: String,
    refreshed_ms: i64,
    state: &'static str,
}

#[derive(Serialize)]
pub(crate) struct ProviderReview {
    id: Uuid,
    operation: &'static str,
    provider: String,
    item_suffix: String,
    kind: Kind,
    fingerprint: Option<String>,
    expires_in_seconds: u64,
}

struct Review {
    id: Uuid,
    provider: String,
    stamp: String,
    item: Uuid,
    kind: Kind,
    value_change: [u8; 32],
    fingerprint: Option<String>,
    local: Option<(Uuid, Uuid)>,
    expires: Instant,
}

#[derive(Clone)]
pub(super) struct Link {
    provider: String,
    stamp: String,
    item: Uuid,
    refreshed: i64,
    revoked: bool,
}

fn schema_version(db: &Connection) -> Result<i64> {
    Ok(db.query_row("PRAGMA user_version", [], |row| row.get(0))?)
}

fn activate_schema(db: &Connection) -> Result<()> {
    if schema_version(db)? == 1 {
        db.execute_batch("CREATE TABLE provider_imports (
            id TEXT PRIMARY KEY NOT NULL REFERENCES records(id) ON DELETE CASCADE,
            provider TEXT NOT NULL, stamp TEXT NOT NULL, item TEXT NOT NULL, refreshed INTEGER NOT NULL,
            revoked INTEGER NOT NULL CHECK(revoked IN (0,1)), UNIQUE(provider,stamp,item));
            PRAGMA user_version=2;")?;
    }
    Ok(())
}

pub(super) fn link(db: &Connection, id: &str) -> Result<Option<Link>> {
    if schema_version(db)? < 2 {
        return Ok(None);
    }
    let raw: Option<(String, String, String, i64, bool)> = db
        .query_row(
            "SELECT provider,stamp,item,refreshed,revoked FROM provider_imports WHERE id=?",
            [id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .optional()?;
    raw.map(|(provider, stamp, item, refreshed, revoked)| {
        Ok(Link {
            provider,
            stamp,
            item: Uuid::parse_str(&item).map_err(|_| Error::Fault)?,
            refreshed,
            revoked,
        })
    })
    .transpose()
}

fn suffix(id: Uuid) -> String {
    id.simple().to_string()[24..].to_owned()
}

fn value_digest(value: &Secret) -> [u8; 32] {
    Sha256::digest(value.0.expose_secret().as_bytes()).into()
}

impl Vault {
    fn provider_policy(&self, id: &str) -> Result<&Policy> {
        self.providers
            .iter()
            .find(|provider| provider.id == id)
            .ok_or(Error::ProviderPolicy)
    }

    pub(super) fn check_provider_use(&self, db: &Connection, id: &str, kind: Kind) -> Result<()> {
        self.provider_use_allowed(db, id, kind)?
            .then_some(())
            .ok_or(Error::Missing)
    }

    pub(super) fn provider_use_allowed(
        &self,
        db: &Connection,
        id: &str,
        kind: Kind,
    ) -> Result<bool> {
        Ok(link(db, id)?.is_none_or(|source| {
            !source.revoked
                && self
                    .provider_policy(&source.provider)
                    .is_ok_and(|policy| policy.matches(&source.stamp, source.item, kind))
        }))
    }

    pub(super) fn project_provider_state(
        &self,
        db: &Connection,
        active: &mut Session,
        snapshot: &mut Snapshot,
    ) -> Result<()> {
        active.provider.expire();
        snapshot.providers = self
            .providers
            .iter()
            .map(|provider| {
                let expires = active
                    .provider
                    .connections
                    .get(&provider.id)
                    .and_then(|connection| connection.remaining());
                ProviderCard {
                    id: provider.id.clone(),
                    label: provider.label.clone(),
                    origin: provider.origin.clone(),
                    state: if self.provider_runtime.is_none() {
                        "unavailable"
                    } else if expires.is_some() {
                        "connected"
                    } else {
                        "disconnected"
                    },
                    expires_in_seconds: expires,
                }
            })
            .collect();
        snapshot.review = active
            .provider
            .review
            .as_ref()
            .map(|review| ProviderReview {
                id: review.id,
                operation: if review.local.is_some() {
                    "refresh"
                } else {
                    "import"
                },
                provider: review.provider.clone(),
                item_suffix: suffix(review.item),
                kind: review.kind,
                fingerprint: review.fingerprint.clone(),
                expires_in_seconds: review
                    .expires
                    .saturating_duration_since(Instant::now())
                    .as_secs(),
            });
        if schema_version(db)? < 2 {
            return Ok(());
        }
        for record in &mut snapshot.records {
            if let Some(source) = link(db, &record.id)? {
                let state = if source.revoked {
                    "revoked"
                } else if self
                    .provider_policy(&source.provider)
                    .is_ok_and(|policy| policy.matches(&source.stamp, source.item, record.kind))
                {
                    "active"
                } else {
                    "policy_changed"
                };
                record.source = Some(ProviderSource {
                    provider: source.provider,
                    item_suffix: suffix(source.item),
                    refreshed_ms: source.refreshed,
                    state,
                });
            }
        }
        Ok(())
    }

    pub(super) fn provider_edit(&self, token: Option<Uuid>, operation: Command) -> Result<()> {
        {
            let mut state = self.session()?;
            Self::allowed(&mut state, token)?;
        }
        // The web route runs serialized edits on the blocking pool. The Session
        // lock is never held during CLI, SSH validation or network operations.
        let runtime = tokio::runtime::Handle::current();
        match operation {
            Command::ConnectProvider {
                provider,
                client_secret,
                passphrase,
            } => {
                let policy = self.provider_policy(&provider)?;
                let (live, expiry) = {
                    let mut state = self.session()?;
                    let active = Self::allowed(&mut state, token)?;
                    active.provider.expire();
                    if active.provider.connections.contains_key(&provider) {
                        return Err(Error::Conflict);
                    }
                    (active.provider.alive.subscribe(), active.expires)
                };
                let provider_runtime = self
                    .provider_runtime
                    .as_ref()
                    .ok_or(Error::ProviderUnavailable)?;
                let connected = runtime.block_on(ProviderConnection::open(
                    provider_runtime,
                    policy,
                    live,
                    expiry,
                    client_secret,
                    passphrase,
                ))?;
                let mut state = self.session()?;
                let active = Self::allowed(&mut state, token)?;
                active
                    .provider
                    .connections
                    .insert(provider, Arc::new(connected));
            }
            Command::DisconnectProvider { provider } => {
                let removed = {
                    let mut state = self.session()?;
                    let active = Self::allowed(&mut state, token)?;
                    if active
                        .provider
                        .review
                        .as_ref()
                        .is_some_and(|review| review.provider == provider)
                    {
                        active.provider.review = None;
                    }
                    active.provider.connections.remove(&provider)
                };
                if let Some(connection) = removed {
                    runtime.block_on(connection.logout());
                }
            }
            Command::InspectProviderItem {
                provider,
                item_id,
                kind,
            } => {
                let policy = self.provider_policy(&provider)?;
                self.review_provider_item(token, policy, item_id, kind, None)?;
            }
            Command::InspectProviderRefresh { id, revision } => {
                let db = self.connection(false)?.ok_or(Error::Locked)?;
                let record = record(&db, id, revision)?;
                let source = link(&db, &record.id)?.ok_or(Error::ProviderPolicy)?;
                let policy = self.provider_policy(&source.provider)?;
                if source.revoked || !policy.matches(&source.stamp, source.item, record.kind) {
                    return Err(Error::ProviderPolicy);
                }
                self.review_provider_item(
                    token,
                    policy,
                    source.item,
                    record.kind,
                    Some((id, revision)),
                )?;
            }
            Command::ApproveProviderImport { review, label } => {
                if !valid_label(&label) {
                    return Err(Error::Invalid);
                }
                self.accept_provider_review(token, review, Some(label.trim()))?;
            }
            Command::ApproveProviderRefresh { review } => {
                self.accept_provider_review(token, review, None)?
            }
            Command::RevokeProviderImport { id, revision } => {
                self.revoke_provider_copy(token, id, revision)?;
            }
            _ => return Err(Error::Invalid),
        }
        Ok(())
    }

    fn review_provider_item(
        &self,
        token: Option<Uuid>,
        policy: &Policy,
        item: Uuid,
        kind: Kind,
        local: Option<(Uuid, Uuid)>,
    ) -> Result<()> {
        let connection = {
            let mut state = self.session()?;
            let active = Self::allowed(&mut state, token)?;
            active.provider.review = None;
            active.provider.connection(&policy.id)?
        };
        let value = self.read_provider_item(token, &connection, policy, item, kind)?;
        let fingerprint = inspect_secret(kind, &value)?.map(|key| key.fingerprint);
        let mut state = self.session()?;
        let active = Self::allowed(&mut state, token)?;
        if connection.remaining().is_none() {
            return Err(Error::ProviderUnavailable);
        }
        active.provider.review = Some(Review {
            id: Uuid::new_v4(),
            provider: policy.id.clone(),
            stamp: policy.stamp().to_owned(),
            item,
            kind,
            value_change: value_digest(&value),
            fingerprint,
            local,
            expires: Instant::now() + REVIEW_TIME,
        });
        Ok(())
    }

    fn read_provider_item(
        &self,
        token: Option<Uuid>,
        connection: &ProviderConnection,
        policy: &Policy,
        item: Uuid,
        kind: Kind,
    ) -> Result<Secret> {
        let result =
            tokio::runtime::Handle::current().block_on(connection.read(policy, item, kind));
        if matches!(result, Err(Error::ProviderAbsent | Error::Invalid)) {
            let db = self.connection(false)?.ok_or(Error::Fault)?;
            if schema_version(&db)? >= 2 {
                let matched: Option<(String, String)> = db
                    .query_row(
                        "SELECT r.id,r.revision FROM provider_imports p JOIN records r ON r.id=p.id
                     WHERE p.provider=? AND p.stamp=? AND p.item=? AND p.revoked=0 AND r.kind=?",
                        params![policy.id, policy.stamp(), item.to_string(), kind.db()],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?;
                if let Some((id, revision)) = matched {
                    let id = Uuid::parse_str(&id).map_err(|_| Error::Fault)?;
                    let revision = Uuid::parse_str(&revision).map_err(|_| Error::Fault)?;
                    let machines = self.revoke_provider_copy(token, id, revision)?;
                    return Err(Error::ProviderRevoked { id, machines });
                }
            }
        }
        result
    }

    fn accept_provider_review(
        &self,
        token: Option<Uuid>,
        review_id: Uuid,
        new_label: Option<&str>,
    ) -> Result<()> {
        let (review, connection) = {
            let mut state = self.session()?;
            let active = Self::allowed(&mut state, token)?;
            active.provider.expire();
            let current = active
                .provider
                .review
                .as_ref()
                .filter(|review| review.id == review_id)
                .ok_or(Error::Conflict)?;
            if current.local.is_some() == new_label.is_some() {
                return Err(Error::Conflict);
            }
            let id = current.provider.clone();
            let connection = active.provider.connection(&id)?;
            (
                active.provider.review.take().ok_or(Error::Conflict)?,
                connection,
            )
        };
        let policy = self.provider_policy(&review.provider)?;
        if !policy.matches(&review.stamp, review.item, review.kind) {
            return Err(Error::ProviderPolicy);
        }
        let value =
            self.read_provider_item(token, &connection, policy, review.item, review.kind)?;
        if !bool::from(review.value_change.ct_eq(&value_digest(&value))) {
            return Err(Error::Conflict);
        }
        let (public, fingerprint) = split_key(inspect_secret(review.kind, &value)?);
        let mut state = self.session()?;
        let active = Self::allowed(&mut state, token)?;
        if connection.remaining().is_none() || review.expires <= Instant::now() {
            return Err(Error::Conflict);
        }
        let mut db = self.connection(false)?.ok_or(Error::Fault)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        activate_schema(&tx)?;
        let time = now()?;
        let id = if let Some((id, revision)) = review.local {
            let row = record(&tx, id, revision)?;
            let source = link(&tx, &row.id)?.ok_or(Error::Conflict)?;
            if source.revoked
                || source.provider != review.provider
                || source.item != review.item
                || source.stamp != review.stamp
            {
                return Err(Error::Conflict);
            }
            let ciphertext = seal_record(&active.identity, id, review.kind, &value)?;
            tx.execute("UPDATE records SET revision=?,updated_ms=?,fingerprint=?,public_key=?,ciphertext=? WHERE id=?",
                       params![Uuid::new_v4().to_string(), time, fingerprint, public, ciphertext, row.id])?;
            tx.execute(
                "UPDATE provider_imports SET refreshed=? WHERE id=?",
                params![time, row.id],
            )?;
            id
        } else {
            if tx.query_row("SELECT count(*) FROM records", [], |row| row.get::<_, i64>(0))? >= MAX_RECORDS
                || tx.query_row("SELECT EXISTS(SELECT 1 FROM provider_imports WHERE provider=? AND stamp=? AND item=?)",
                    params![review.provider, review.stamp, review.item.to_string()], |row| row.get::<_, bool>(0))? { return Err(Error::Conflict); }
            let id = Uuid::new_v4();
            let ciphertext = seal_record(&active.identity, id, review.kind, &value)?;
            tx.execute(
                "INSERT INTO records VALUES (?,?,?,?,?,?,?,?)",
                params![
                    id.to_string(),
                    Uuid::new_v4().to_string(),
                    review.kind.db(),
                    new_label.ok_or(Error::Invalid)?,
                    time,
                    fingerprint,
                    public,
                    ciphertext
                ],
            )?;
            tx.execute(
                "INSERT INTO provider_imports VALUES(?,?,?,?,?,0)",
                params![
                    id.to_string(),
                    review.provider,
                    review.stamp,
                    review.item.to_string(),
                    time
                ],
            )?;
            id
        };
        let invalidate = bound_machines(&tx, id)?;
        tx.commit()?;
        for machine in invalidate {
            active.grants.remove(&machine);
        }
        Ok(())
    }

    fn revoke_provider_copy(
        &self,
        token: Option<Uuid>,
        id: Uuid,
        revision: Uuid,
    ) -> Result<Vec<String>> {
        let mut state = self.session()?;
        let active = Self::allowed(&mut state, token)?;
        let mut db = self.connection(false)?.ok_or(Error::Fault)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let record = record(&tx, id, revision)?;
        let source = link(&tx, &record.id)?.ok_or(Error::ProviderPolicy)?;
        if source.revoked {
            return Err(Error::Conflict);
        }
        let invalidate = bound_machines(&tx, id)?;
        tx.execute("DELETE FROM ssh_bindings WHERE credential=?", [&record.id])?;
        tx.execute(
            "UPDATE provider_imports SET revoked=1 WHERE id=?",
            [&record.id],
        )?;
        tx.execute("UPDATE records SET revision=?,updated_ms=?,fingerprint=NULL,public_key=NULL,ciphertext=x'' WHERE id=?", params![Uuid::new_v4().to_string(), now()?, record.id])?;
        tx.commit()?;
        for machine in &invalidate {
            active.grants.remove(machine);
        }
        if active
            .provider
            .review
            .as_ref()
            .and_then(|review| review.local)
            .is_some_and(|(reviewed, _)| reviewed == id)
        {
            active.provider.review = None;
        }
        Ok(invalidate)
    }
}

fn bound_machines(db: &Connection, id: Uuid) -> Result<Vec<String>> {
    let mut query = db.prepare("SELECT machine FROM ssh_bindings WHERE credential=?")?;
    Ok(query
        .query_map([id.to_string()], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
