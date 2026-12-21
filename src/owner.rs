//! Owner setup for the loopback web console. The private host API key remains
//! independently available to trusted local CLI clients.
use anyhow::{Result, ensure};
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use uuid::Uuid;

const ACCOUNT: &str = "owner-account.json";
const SETUP_REQUIRED: &str = "owner-setup-required";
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
    } else if open_private(root, SETUP_REQUIRED)?.is_some() {
        Setup::Required
    } else {
        Setup::Legacy
    })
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
