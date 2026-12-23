//! Owner setup for the loopback web console. The private host API key remains
//! independently available to trusted local CLI clients.
use anyhow::{Result, ensure};
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use subtle::ConstantTimeEq;
use uuid::Uuid;

const ACCOUNT: &str = "owner-account.json";
const SETUP_REQUIRED: &str = "owner-setup-required";
const ENROLLMENT_REQUIRED: &str = "owner-enrollment-required";
const ENROLLMENT_RECORD: &str = "owner-enrollment.json";
const ENROLLMENT_LOCK: &str = "owner-enrollment.lock";
const ENROLLMENT_TTL: u64 = 30 * 60;
const TTL: Duration = Duration::from_secs(60 * 60 * 8);
pub(crate) const SESSION_PREFIX: &str = "owner.";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Account {
    username: String,
    hash: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Setup {
    Legacy,
    Required,
    Enrollment,
    Account,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Credentials {
    pub username: String,
    pub password: Option<String>,
    #[serde(default)]
    pub generate: bool,
}

pub(crate) fn private_root(root: &Path) -> Result<()> {
    let meta = root.symlink_metadata()?;
    ensure!(
        meta.is_dir() && meta.uid() == crate::policy_edit::owner_uid() && meta.mode() & 0o077 == 0,
        "use an owned private manager directory (0700)"
    );
    Ok(())
}

fn open_private(root: &Path, name: &str) -> Result<Option<fs::File>> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(root.join(name))
    {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let meta = file.metadata()?;
    ensure!(
        meta.is_file()
            && meta.uid() == crate::policy_edit::owner_uid()
            && meta.mode() & 0o077 == 0
            && meta.nlink() == 1
            && meta.len() <= 4096,
        "invalid private owner state"
    );
    Ok(Some(file))
}

pub(crate) fn account(root: &Path) -> Result<Option<Account>> {
    let Some(file) = open_private(root, ACCOUNT)? else {
        return Ok(None);
    };
    let value: Account = serde_json::from_reader(file.take(4097))?;
    ensure!(
        valid_username(&value.username) && PasswordHash::new(&value.hash).is_ok(),
        "invalid private owner state"
    );
    Ok(Some(value))
}

pub(crate) fn setup(root: &Path) -> Result<Setup> {
    Ok(if account(root)?.is_some() {
        Setup::Account
    } else if open_private(root, ENROLLMENT_REQUIRED)?.is_some()
        || open_private(root, ENROLLMENT_RECORD)?.is_some()
    {
        // Missing or expired enrollment proof never falls back to API-key setup.
        Setup::Enrollment
    } else if open_private(root, SETUP_REQUIRED)?.is_some() {
        Setup::Required
    } else {
        Setup::Legacy
    })
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Enrollment {
    digest: [u8; 32],
    issued_at: u64,
    expires_at: u64,
}

fn unix_seconds() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

// Serialize host issuance, terminal setup and browser account publication
// across processes. The private directory is still owned by the OS operator.
fn enrollment_lock(root: &Path) -> Result<fs::File> {
    private_root(root)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(root.join(ENROLLMENT_LOCK))?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file()
            && meta.uid() == crate::policy_edit::owner_uid()
            && meta.mode() & 0o077 == 0
            && meta.nlink() == 1,
        "invalid private owner state"
    );
    file.lock()?;
    Ok(file)
}

/// Explicit host-only issuance/reissue, never available after owner creation.
/// Only the verifier and deadline are persisted, not the displayed code.
pub(crate) fn issue_enrollment(root: &Path) -> Result<String> {
    let _lock = enrollment_lock(root)?;
    ensure!(account(root)?.is_none(), "owner account already exists");
    if open_private(root, ENROLLMENT_REQUIRED)?.is_none() {
        let marker = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(root.join(ENROLLMENT_REQUIRED))?;
        marker.sync_all()?;
        fs::File::open(root)?.sync_all()?;
    }
    let code = Uuid::new_v4().simple().to_string();
    let now = unix_seconds()?;
    let record = Enrollment {
        digest: Sha256::digest(code.as_bytes()).into(),
        issued_at: now,
        expires_at: now
            .checked_add(ENROLLMENT_TTL)
            .ok_or_else(|| anyhow::anyhow!("invalid clock"))?,
    };
    let mut temp = tempfile::Builder::new()
        .prefix(".owner-enrollment-")
        .tempfile_in(root)?;
    temp.write_all(&serde_json::to_vec(&record)?)?;
    temp.as_file().sync_all()?;
    temp.persist(root.join(ENROLLMENT_RECORD))
        .map_err(|_| anyhow::anyhow!("could not publish enrollment proof"))?;
    fs::File::open(root)?.sync_all()?;
    Ok(code)
}

fn valid_enrollment(root: &Path, proof: &str) -> Result<bool> {
    if proof.len() != 32 || !proof.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(false);
    }
    let Some(file) = open_private(root, ENROLLMENT_RECORD)? else {
        return Ok(false);
    };
    let record: Enrollment = serde_json::from_reader(file.take(4097))?;
    let now = unix_seconds()?;
    let digest: [u8; 32] = Sha256::digest(proof.as_bytes()).into();
    Ok(
        record.expires_at.checked_sub(record.issued_at) == Some(ENROLLMENT_TTL)
            && now >= record.issued_at
            && now < record.expires_at
            && bool::from(record.digest.ct_eq(&digest)),
    )
}

#[derive(Debug)]
pub(crate) enum BrowserSetupError {
    Unavailable,
    Unauthorized,
    AccountExists,
    InvalidCredentials,
}

pub(crate) fn setup_browser_account(
    root: &Path,
    credentials: &Credentials,
    legacy_key_valid: bool,
    proof: &str,
) -> std::result::Result<Option<String>, BrowserSetupError> {
    let _lock = enrollment_lock(root).map_err(|_| BrowserSetupError::Unavailable)?;
    let mode = setup(root).map_err(|_| BrowserSetupError::Unavailable)?;
    match mode {
        Setup::Account => return Err(BrowserSetupError::AccountExists),
        Setup::Enrollment => {
            if !valid_enrollment(root, proof).map_err(|_| BrowserSetupError::Unavailable)? {
                return Err(BrowserSetupError::Unauthorized);
            }
        }
        Setup::Required | Setup::Legacy => {
            if !legacy_key_valid {
                return Err(BrowserSetupError::Unauthorized);
            }
        }
    }
    // The existing durable create-once owner record is authoritative even if
    // publication succeeds and the response is lost.
    setup_account_locked(root, credentials).map_err(|_| BrowserSetupError::InvalidCredentials)
}

fn valid_username(name: &str) -> bool {
    (1..=48).contains(&name.len())
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn generated_password() -> String {
    Uuid::new_v4().simple().to_string()
}

pub(crate) fn setup_account(root: &Path, credentials: &Credentials) -> Result<Option<String>> {
    let _lock = enrollment_lock(root)?;
    setup_account_locked(root, credentials)
}

fn setup_account_locked(root: &Path, credentials: &Credentials) -> Result<Option<String>> {
    private_root(root)?;
    ensure!(account(root)?.is_none(), "owner account already exists");
    ensure!(valid_username(&credentials.username), "invalid username");
    ensure!(
        credentials.generate != credentials.password.is_some(),
        "choose either a password or password generation"
    );
    let generated = credentials.generate.then(generated_password);
    let password = generated
        .as_deref()
        .or(credentials.password.as_deref())
        .unwrap();
    ensure!(
        (15..=512).contains(&password.len()) && password.chars().count() >= 15,
        "password must be at least 15 characters and at most 512 bytes"
    );
    let salt = SaltString::encode_b64(Uuid::new_v4().as_bytes())
        .map_err(|_| anyhow::anyhow!("could not generate password salt"))?;
    let hash = Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|_| anyhow::anyhow!("password hashing failed"))?
        .to_string();
    let record = Account {
        username: credentials.username.clone(),
        hash,
    };
    let mut temp = tempfile::Builder::new()
        .prefix(".owner-account-")
        .tempfile_in(root)?;
    temp.write_all(&serde_json::to_vec(&record)?)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(root.join(ACCOUNT))
        .map_err(|_| anyhow::anyhow!("could not publish the new owner account"))?;
    fs::File::open(root)?.sync_all()?;
    // The durable account is the one-time-use boundary. Cleanup is best effort:
    // a lost cleanup cannot authorize a second account.
    if fs::remove_file(root.join(ENROLLMENT_RECORD)).is_ok() {
        let _ = fs::File::open(root).and_then(|directory| directory.sync_all());
    }
    Ok(generated)
}

pub(crate) fn verify(root: &Path, username: &str, password: &str) -> Result<bool> {
    let Some(account) = account(root)? else {
        return Ok(false);
    };
    if password.len() > 512 || username.len() > 48 {
        return Ok(false);
    }
    let hash = PasswordHash::new(&account.hash)
        .map_err(|_| anyhow::anyhow!("invalid owner password hash"))?;
    let valid_password = Argon2::default()
        .verify_password(password.as_bytes(), &hash)
        .is_ok();
    Ok(valid_password && bool::from(username.as_bytes().ct_eq(account.username.as_bytes())))
}

#[derive(Default)]
pub(crate) struct Sessions(std::collections::HashMap<String, (Instant, Setup)>);

impl Sessions {
    pub(crate) fn issue(&mut self, mode: Setup) -> String {
        debug_assert!(matches!(mode, Setup::Account | Setup::Legacy));
        let now = Instant::now();
        self.0.retain(|_, (expiry, _)| *expiry > now);
        if self.0.len() >= 32
            && let Some(oldest) = self
                .0
                .iter()
                .min_by_key(|(_, (expiry, _))| *expiry)
                .map(|(key, _)| key.clone())
        {
            self.0.remove(&oldest);
        }
        let token = format!(
            "{SESSION_PREFIX}{}{}",
            Uuid::new_v4().simple(),
            Uuid::new_v4().simple()
        );
        self.0.insert(token.clone(), (now + TTL, mode));
        token
    }
    pub(crate) fn active(&self, token: &str, mode: Setup) -> bool {
        self.0
            .get(token)
            .is_some_and(|(expiry, issued_mode)| *issued_mode == mode && *expiry > Instant::now())
    }
    pub(crate) fn revoke(&mut self, token: &str) {
        self.0.remove(token);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_record_is_created_once_and_preserves_the_first_account() {
        let root = tempfile::tempdir().unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let first = Credentials {
            username: "operator".into(),
            password: Some("a synthetic passphrase for the fixture".into()),
            generate: false,
        };
        let second = Credentials {
            username: "second".into(),
            password: None,
            generate: true,
        };
        assert!(matches!(setup(root.path()).unwrap(), Setup::Legacy));
        assert!(setup_account(root.path(), &first).unwrap().is_none());
        assert!(matches!(setup(root.path()).unwrap(), Setup::Account));
        assert!(setup_account(root.path(), &second).is_err());
        assert!(verify(root.path(), "operator", first.password.as_deref().unwrap()).unwrap());
        assert_eq!(
            root.path().join(ACCOUNT).metadata().unwrap().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn enrolled_setup_is_separate_from_api_key_and_reissue_invalidates_old_proof() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
        let creds = Credentials {
            username: "owner".into(),
            password: None,
            generate: true,
        };
        let first = issue_enrollment(root).unwrap();
        assert!(matches!(setup(root).unwrap(), Setup::Enrollment));
        let second = issue_enrollment(root).unwrap();
        assert_ne!(first, second);
        assert!(
            !fs::read_to_string(root.join(ENROLLMENT_RECORD))
                .unwrap()
                .contains(&second)
        );
        assert_eq!(
            root.join(ENROLLMENT_RECORD).metadata().unwrap().mode() & 0o777,
            0o600
        );
        for proof in ["", first.as_str()] {
            assert!(matches!(
                setup_browser_account(root, &creds, true, proof),
                Err(BrowserSetupError::Unauthorized)
            ));
        }
        assert!(account(root).unwrap().is_none());
        let mut record: Enrollment =
            serde_json::from_reader(fs::File::open(root.join(ENROLLMENT_RECORD)).unwrap()).unwrap();
        record.expires_at = unix_seconds().unwrap().saturating_sub(1);
        record.issued_at = record.expires_at.saturating_sub(ENROLLMENT_TTL);
        fs::write(
            root.join(ENROLLMENT_RECORD),
            serde_json::to_vec(&record).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            setup_browser_account(root, &creds, true, &second),
            Err(BrowserSetupError::Unauthorized)
        ));
        assert!(matches!(setup(root).unwrap(), Setup::Enrollment));
        let code = issue_enrollment(root).unwrap();
        let password = setup_browser_account(root, &creds, false, &code)
            .unwrap()
            .unwrap();
        assert!(verify(root, "owner", &password).unwrap());
        assert!(!root.join(ENROLLMENT_RECORD).exists());
        assert!(matches!(
            setup_browser_account(root, &creds, true, &code),
            Err(BrowserSetupError::AccountExists)
        ));
        assert!(issue_enrollment(root).is_err());
    }

    #[test]
    fn enrollment_requires_one_owner_and_missing_proof_cannot_restore_api_key_setup() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
        let code = issue_enrollment(root).unwrap();
        fs::remove_file(root.join(ENROLLMENT_RECORD)).unwrap();
        let creds = Credentials {
            username: "owner".into(),
            password: None,
            generate: true,
        };
        assert!(matches!(setup(root).unwrap(), Setup::Enrollment));
        assert!(matches!(
            setup_browser_account(root, &creds, true, &code),
            Err(BrowserSetupError::Unauthorized)
        ));
        let code = issue_enrollment(root).unwrap();
        std::thread::scope(|scope| {
            let attempt = || setup_browser_account(root, &creds, false, &code);
            let a = scope.spawn(attempt);
            let b = scope.spawn(attempt);
            let results = [a.join().unwrap(), b.join().unwrap()];
            assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
            assert_eq!(
                results
                    .iter()
                    .filter(|r| matches!(r, Err(BrowserSetupError::AccountExists)))
                    .count(),
                1
            );
        });
    }

    #[test]
    fn sessions_keep_their_sign_in_mode_and_absolute_deadline() {
        let mut sessions = Sessions::default();
        let legacy = sessions.issue(Setup::Legacy);
        let expiry = sessions.0[&legacy].0;
        assert!(sessions.active(&legacy, Setup::Legacy));
        assert!(!sessions.active(&legacy, Setup::Account));
        assert!(!sessions.active(&legacy, Setup::Required));
        assert_eq!(sessions.0[&legacy].0, expiry);
        sessions.0.get_mut(&legacy).unwrap().0 = Instant::now();
        assert!(!sessions.active(&legacy, Setup::Legacy));
    }

    #[test]
    fn sessions_can_be_revoked_and_the_live_set_is_bounded() {
        let mut sessions = Sessions::default();
        let first = sessions.issue(Setup::Account);
        assert!(sessions.active(&first, Setup::Account));
        sessions.revoke(&first);
        assert!(!sessions.active(&first, Setup::Account));
        for _ in 0..40 {
            sessions.issue(Setup::Account);
        }
        assert_eq!(sessions.0.len(), 32);
    }
}
