//! Internal SQLite model compiled only by the opt-in synthetic test target.
//! No production account, HTTP, transport, Vault, or installation entry point.

use anyhow::{Result, anyhow, ensure};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use std::{
    fs::{self, OpenOptions},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::PathBuf,
    time::Duration,
};
use tempfile::TempDir;
use uuid::Uuid;

const SCHEMA: &str = "
PRAGMA user_version=1;
CREATE TABLE fixture (slot INTEGER PRIMARY KEY CHECK(slot=1), generation TEXT NOT NULL);
CREATE TABLE teams (id TEXT PRIMARY KEY, label TEXT NOT NULL);
CREATE TABLE users (id TEXT PRIMARY KEY, label TEXT NOT NULL);
CREATE TABLE memberships (
  team TEXT NOT NULL REFERENCES teams(id), user TEXT NOT NULL REFERENCES users(id),
  role TEXT NOT NULL CHECK(role IN ('owner','reader')),
  active INTEGER NOT NULL CHECK(active IN (0,1)), revision INTEGER NOT NULL CHECK(revision>0),
  PRIMARY KEY(team,user)
);
CREATE TABLE bootstrap (
  slot INTEGER PRIMARY KEY CHECK(slot=1), team TEXT NOT NULL, user TEXT NOT NULL,
  FOREIGN KEY(team,user) REFERENCES memberships(team,user)
);
CREATE TABLE machines (
  team TEXT NOT NULL REFERENCES teams(id), id TEXT NOT NULL UNIQUE, label TEXT NOT NULL,
  PRIMARY KEY(team,id)
);
CREATE TABLE assignments (
  team TEXT NOT NULL, user TEXT NOT NULL, machine TEXT NOT NULL,
  PRIMARY KEY(team,user,machine),
  FOREIGN KEY(team,user) REFERENCES memberships(team,user),
  FOREIGN KEY(team,machine) REFERENCES machines(team,id)
);
";

macro_rules! opaque_id {
    ($name:ident) => {
        #[derive(Clone, Copy, PartialEq, Eq)]
        struct $name(Uuid);
        impl $name {
            fn new() -> Self {
                Self(Uuid::new_v4())
            }
            fn db(self) -> String {
                self.0.to_string()
            }
        }
    };
}
opaque_id!(TeamId);
opaque_id!(UserId);
opaque_id!(MachineId);

/// Only issued by the isolated fixture enrollment functions. Not serializable,
/// not a credential format, and never accepted from a request or display name.
struct FixtureIdentity {
    generation: Uuid,
    user: UserId,
}
struct HostFixtureAuthority {
    identity: FixtureIdentity,
    team: TeamId,
}
struct Principal {
    generation: Uuid,
    team: TeamId,
    user: UserId,
    revision: i64,
}
#[derive(PartialEq, Eq)]
struct Metadata {
    id: MachineId,
    label: String,
}

/// Always owns a newly allocated disposable directory. The store never
/// accepts a caller-supplied product directory or existing Manager database.
struct Fixture {
    _directory: TempDir,
    path: PathBuf,
}
impl Fixture {
    fn new() -> Result<Self> {
        let directory = tempfile::Builder::new()
            .prefix("manager-m1-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()?;
        let root = directory.path().canonicalize()?;
        let fixture = Self {
            _directory: directory,
            path: root.join("metadata.sqlite3"),
        };
        fixture.check_directory()?;
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&fixture.path)?;
        let mut db = fixture.connection()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(SCHEMA)?;
        tx.execute(
            "INSERT INTO fixture(slot,generation) VALUES(1,?)",
            [Uuid::new_v4().to_string()],
        )?;
        tx.commit()?;
        Ok(fixture)
    }
    fn check_directory(&self) -> Result<()> {
        let directory = self
            .path
            .parent()
            .ok_or_else(|| anyhow!("no fixture parent"))?;
        // SAFETY: geteuid has no arguments and does not mutate state.
        let uid = unsafe { libc::geteuid() };
        for (i, parent) in directory.ancestors().enumerate() {
            let meta = fs::symlink_metadata(parent)?;
            ensure!(
                meta.is_dir() && (meta.uid() == uid || meta.uid() == 0),
                "unsafe fixture ancestor"
            );
            if i == 0 {
                ensure!(
                    meta.uid() == uid && meta.mode() & 0o077 == 0,
                    "fixture directory must be private"
                );
            } else {
                ensure!(
                    meta.mode() & 0o022 == 0 || (meta.uid() == 0 && meta.mode() & 0o1000 != 0),
                    "unsafe writable ancestor"
                );
            }
        }
        Ok(())
    }
    fn check_file(&self) -> Result<()> {
        self.check_directory()?;
        let meta = fs::symlink_metadata(&self.path)?;
        // SAFETY: geteuid has no arguments and does not mutate state.
        let uid = unsafe { libc::geteuid() };
        ensure!(
            meta.is_file() && meta.uid() == uid && meta.nlink() == 1 && meta.mode() & 0o077 == 0,
            "invalid fixture database"
        );
        // No WAL or recovered journal is in this pilot's admission contract.
        for suffix in ["-journal", "-wal", "-shm"] {
            let auxiliary = self
                .path
                .with_file_name(format!("metadata.sqlite3{suffix}"));
            match fs::symlink_metadata(auxiliary) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                _ => anyhow::bail!("unexpected database auxiliary file"),
            }
        }
        Ok(())
    }
    fn connection(&self) -> Result<Connection> {
        self.check_file()?;
        let db = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.busy_timeout(Duration::from_secs(2))?;
        db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF; PRAGMA journal_mode=DELETE; PRAGMA temp_store=MEMORY; PRAGMA synchronous=FULL;")?;
        Ok(db)
    }
    fn open(&self) -> Result<Store> {
        let db = self.connection()?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        ensure!(version == 1, "unsupported fixture schema");
        let integrity: String = db.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
        ensure!(integrity == "ok", "invalid fixture database");
        let foreign_key_error = db.prepare("PRAGMA foreign_key_check")?.exists([])?;
        ensure!(!foreign_key_error, "invalid fixture foreign key");
        let generation: String =
            db.query_row("SELECT generation FROM fixture WHERE slot=1", [], |r| {
                r.get(0)
            })?;
        Ok(Store {
            db,
            generation: Uuid::parse_str(&generation)?,
        })
    }
}
struct Store {
    db: Connection,
    generation: Uuid,
}
fn label(input: &str) -> Result<&str> {
    ensure!(
        !input.trim().is_empty() && input.len() <= 96 && !input.chars().any(char::is_control),
        "invalid fixture label"
    );
    Ok(input)
}
impl Store {
    fn bootstrap(
        &mut self,
        team_label: &str,
        owner_label: &str,
    ) -> Result<Option<HostFixtureAuthority>> {
        let team_label = label(team_label)?;
        let owner_label = label(owner_label)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx
            .prepare("SELECT 1 FROM bootstrap WHERE slot=1")?
            .exists([])?
        {
            return Ok(None);
        }
        let team = TeamId::new();
        let user = UserId::new();
        tx.execute(
            "INSERT INTO teams(id,label) VALUES(?,?)",
            params![team.db(), team_label],
        )?;
        tx.execute(
            "INSERT INTO users(id,label) VALUES(?,?)",
            params![user.db(), owner_label],
        )?;
        tx.execute(
            "INSERT INTO memberships VALUES(?,?,'owner',1,1)",
            params![team.db(), user.db()],
        )?;
        tx.execute(
            "INSERT INTO bootstrap VALUES(1,?,?)",
            params![team.db(), user.db()],
        )?;
        tx.commit()?;
        Ok(Some(HostFixtureAuthority {
            identity: FixtureIdentity {
                generation: self.generation,
                user,
            },
            team,
        }))
    }
    fn check_host(&self, host: &HostFixtureAuthority) -> Result<()> {
        ensure!(host.identity.generation == self.generation, "denied");
        ensure!(self.db.prepare("SELECT 1 FROM bootstrap b JOIN memberships m ON b.team=m.team AND b.user=m.user WHERE b.slot=1 AND b.team=? AND b.user=? AND m.active=1 AND m.role='owner'")?.exists(params![host.team.db(),host.identity.user.db()])?, "denied");
        Ok(())
    }
    fn create_team(
        &mut self,
        host: &HostFixtureAuthority,
        team_label: &str,
        owner_label: &str,
    ) -> Result<(TeamId, FixtureIdentity)> {
        self.check_host(host)?;
        let team = TeamId::new();
        let user = UserId::new();
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO teams VALUES(?,?)",
            params![team.db(), label(team_label)?],
        )?;
        tx.execute(
            "INSERT INTO users VALUES(?,?)",
            params![user.db(), label(owner_label)?],
        )?;
        tx.execute(
            "INSERT INTO memberships VALUES(?,?,'owner',1,1)",
            params![team.db(), user.db()],
        )?;
        tx.commit()?;
        Ok((
            team,
            FixtureIdentity {
                generation: self.generation,
                user,
            },
        ))
    }
    fn invite(
        &mut self,
        host: &HostFixtureAuthority,
        team: TeamId,
        user_label: &str,
    ) -> Result<FixtureIdentity> {
        self.check_host(host)?;
        let user = UserId::new();
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO users VALUES(?,?)",
            params![user.db(), label(user_label)?],
        )?;
        tx.execute(
            "INSERT INTO memberships VALUES(?,?,'reader',1,1)",
            params![team.db(), user.db()],
        )?;
        tx.commit()?;
        Ok(FixtureIdentity {
            generation: self.generation,
            user,
        })
    }
    fn add_membership(
        &mut self,
        host: &HostFixtureAuthority,
        team: TeamId,
        identity: &FixtureIdentity,
    ) -> Result<()> {
        self.check_host(host)?;
        ensure!(identity.generation == self.generation, "denied");
        // Tombstones remain. A repeat invitation must not revive stale authority.
        self.db.execute(
            "INSERT INTO memberships VALUES(?,?,'reader',1,1)",
            params![team.db(), identity.user.db()],
        )?;
        Ok(())
    }
    fn add_machine(
        &mut self,
        host: &HostFixtureAuthority,
        team: TeamId,
        machine_label: &str,
    ) -> Result<MachineId> {
        self.check_host(host)?;
        let machine = MachineId::new();
        self.db.execute(
            "INSERT INTO machines VALUES(?,?,?)",
            params![team.db(), machine.db(), label(machine_label)?],
        )?;
        Ok(machine)
    }
    fn grant(
        &mut self,
        host: &HostFixtureAuthority,
        team: TeamId,
        identity: &FixtureIdentity,
        machine: MachineId,
    ) -> Result<()> {
        self.check_host(host)?;
        ensure!(identity.generation == self.generation, "denied");
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure!(
            tx.execute(
                "UPDATE memberships SET revision=revision+1 WHERE team=? AND user=? AND active=1",
                params![team.db(), identity.user.db()]
            )? == 1,
            "denied"
        );
        // The two composite foreign keys reject cross-team machine/identity IDs.
        tx.execute(
            "INSERT INTO assignments VALUES(?,?,?)",
            params![team.db(), identity.user.db(), machine.db()],
        )?;
        tx.commit()?;
        Ok(())
    }
    fn revoke(
        &mut self,
        host: &HostFixtureAuthority,
        team: TeamId,
        identity: &FixtureIdentity,
    ) -> Result<()> {
        self.check_host(host)?;
        ensure!(identity.generation == self.generation, "denied");
        ensure!(self.db.execute("UPDATE memberships SET active=0,revision=revision+1 WHERE team=? AND user=? AND active=1 AND role='reader'",params![team.db(),identity.user.db()])?==1,"denied");
        Ok(())
    }
    fn principal(&self, identity: &FixtureIdentity, team: TeamId) -> Result<Principal> {
        ensure!(identity.generation == self.generation, "denied");
        let revision = self
            .db
            .query_row(
                "SELECT revision FROM memberships WHERE team=? AND user=? AND active=1",
                params![team.db(), identity.user.db()],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| anyhow!("denied"))?;
        Ok(Principal {
            generation: self.generation,
            team,
            user: identity.user,
            revision,
        })
    }
    fn metadata(&mut self, principal: &Principal, id: Option<MachineId>) -> Result<Vec<Metadata>> {
        ensure!(principal.generation == self.generation, "denied");
        let tx = self.db.transaction()?;
        // Check and read within one SQLite snapshot; revocation closes future
        // operations, not a read already admitted in an earlier snapshot.
        ensure!(
            tx.prepare(
                "SELECT 1 FROM memberships WHERE team=? AND user=? AND active=1 AND revision=?"
            )?
            .exists(params![
                principal.team.db(),
                principal.user.db(),
                principal.revision
            ])?,
            "denied"
        );
        let wanted = id.map(MachineId::db);
        let result = {
            let mut stmt=tx.prepare("SELECT m.id,m.label FROM assignments a JOIN machines m ON a.team=m.team AND a.machine=m.id WHERE a.team=?1 AND a.user=?2 AND (?3 IS NULL OR m.id=?3) ORDER BY m.id LIMIT 129")?;
            let rows = stmt.query_map(
                params![principal.team.db(), principal.user.db(), wanted],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )?;
            let mut result = Vec::new();
            for row in rows {
                let (id, label) = row?;
                ensure!(result.len() < 128, "fixture projection exceeds limit");
                result.push(Metadata {
                    id: MachineId(Uuid::parse_str(&id)?),
                    label,
                });
            }
            result
        };
        tx.commit()?;
        Ok(result)
    }
}

#[test]
fn bootstrap_is_atomic_and_never_reissues() -> Result<()> {
    let fixture = Fixture::new()?;
    let a = fixture.open()?;
    let b = fixture.open()?;
    let start = std::sync::Arc::new(std::sync::Barrier::new(2));
    let compete = |mut store: Store, start: std::sync::Arc<std::sync::Barrier>| {
        std::thread::spawn(move || {
            start.wait();
            store.bootstrap("team", "owner").map(|r| r.is_some())
        })
    };
    let t1 = compete(a, start.clone());
    let t2 = compete(b, start);
    assert_ne!(t1.join().unwrap()?, t2.join().unwrap()?);
    let mut db = fixture.open()?;
    assert!(db.bootstrap("again", "owner")?.is_none());
    let count: i64 = db
        .db
        .query_row("SELECT count(*) FROM memberships", [], |r| r.get(0))?;
    assert_eq!(count, 1);
    Ok(())
}

#[test]
fn explicit_assignments_are_tenant_scoped_even_with_equal_labels() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut db = fixture.open()?;
    let host = db.bootstrap("same", "owner")?.unwrap();
    let (other, other_owner) = db.create_team(&host, "same", "owner")?;
    let team = host.team;
    let a = db.invite(&host, team, "reader")?;
    let b = db.invite(&host, other, "reader")?;
    let ma = db.add_machine(&host, team, "machine")?;
    let mb = db.add_machine(&host, other, "machine")?;
    let pa = db.principal(&a, team)?;
    assert!(db.metadata(&pa, None)?.is_empty());
    assert!(db.principal(&a, other).is_err());
    assert!(db.principal(&other_owner, team).is_err());
    assert!(db.grant(&host, team, &a, mb).is_err());
    // Failed grant rolls back the revision as well as the assignment.
    assert!(db.metadata(&pa, None)?.is_empty());
    db.grant(&host, team, &a, ma)?;
    db.grant(&host, other, &b, mb)?;
    assert!(db.metadata(&pa, None).is_err());
    let pa = db.principal(&a, team)?;
    let pb = db.principal(&b, other)?;
    let ar = db.metadata(&pa, None)?;
    let br = db.metadata(&pb, None)?;
    assert!(ar.len() == 1 && ar[0].id == ma && ar[0].label == "machine");
    assert!(br.len() == 1 && br[0].id == mb && br[0].label == "machine");
    assert!(db.metadata(&pa, Some(mb))?.is_empty());
    assert!(db.metadata(&pa, Some(MachineId::new()))?.is_empty());
    assert!(db.metadata(&pb, Some(ma))?.is_empty());
    // Membership of both teams must be explicitly created, and does not confer assignments.
    db.add_membership(&host, other, &a)?;
    let other_pa = db.principal(&a, other)?;
    assert!(db.metadata(&other_pa, None)?.is_empty());
    assert_eq!(db.metadata(&pa, None)?.len(), 1);
    Ok(())
}

#[test]
fn stale_principal_and_revoked_membership_stay_denied_after_reopen() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut db = fixture.open()?;
    let host = db.bootstrap("team", "owner")?.unwrap();
    let team = host.team;
    let user = db.invite(&host, team, "reader")?;
    let machine = db.add_machine(&host, team, "host")?;
    db.grant(&host, team, &user, machine)?;
    let p = db.principal(&user, team)?;
    assert_eq!(db.metadata(&p, None)?.len(), 1);
    db.revoke(&host, team, &user)?;
    assert!(db.metadata(&p, None).is_err());
    assert!(db.principal(&user, team).is_err());
    assert!(db.add_membership(&host, team, &user).is_err());
    assert!(db.grant(&host, team, &user, machine).is_err());
    assert!(db.revoke(&host, team, &host.identity).is_err());
    drop(db);
    let mut reopened = fixture.open()?;
    assert!(reopened.metadata(&p, None).is_err());
    assert!(reopened.add_membership(&host, team, &user).is_err());
    assert!(reopened.principal(&user, team).is_err());
    assert!(reopened.bootstrap("new", "owner")?.is_none());
    Ok(())
}

#[test]
fn identity_from_another_fixture_is_not_admitted() -> Result<()> {
    let first = Fixture::new()?;
    let second = Fixture::new()?;
    let mut a = first.open()?;
    let mut b = second.open()?;
    let owner_a = a.bootstrap("same", "owner")?.unwrap();
    let owner_b = b.bootstrap("same", "owner")?.unwrap();
    let p = a.principal(&owner_a.identity, owner_a.team)?;
    assert!(b.metadata(&p, None).is_err());
    assert!(b.principal(&owner_a.identity, owner_b.team).is_err());
    assert!(b.invite(&owner_a, owner_b.team, "reader").is_err());
    Ok(())
}

#[test]
fn invalid_fixture_paths_schema_and_membership_transaction_fail_closed() -> Result<()> {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new()?;
    let mut db = fixture.open()?;
    let host = db.bootstrap("team", "owner")?.unwrap();
    let count = |db: &Store| {
        db.db
            .query_row("SELECT count(*) FROM users", [], |r| r.get::<_, i64>(0))
    };
    let before = count(&db)?;
    assert!(db.invite(&host, TeamId::new(), "reader").is_err());
    assert_eq!(count(&db)?, before);
    drop(db);
    let path = &fixture.path;
    fs::set_permissions(path, fs::Permissions::from_mode(0o644))?;
    assert!(fixture.open().is_err());
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    let linked = path.with_file_name("hard-link");
    fs::hard_link(path, &linked)?;
    assert!(fixture.open().is_err());
    fs::remove_file(linked)?;
    let saved = path.with_file_name("saved");
    fs::rename(path, &saved)?;
    symlink(&saved, path)?;
    assert!(fixture.open().is_err());
    fs::remove_file(path)?;
    fs::rename(saved, path)?;
    let auxiliary = path.with_file_name("metadata.sqlite3-journal");
    OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&auxiliary)?;
    assert!(fixture.open().is_err());
    fs::remove_file(auxiliary)?;
    let db = fixture.open()?;
    db.db.execute_batch("PRAGMA user_version=99;")?;
    drop(db);
    assert!(fixture.open().is_err());
    Ok(())
}

#[cfg(feature = "team-control-plane-pilot")]
mod control_plane;
