//! Offline placement of the exact first-party Skillstore plugin. This never
//! invokes Hermes, changes settings, or grants the plugin permission to run.
use anyhow::{Result, ensure};
use rustix::{
    fd::{AsFd, OwnedFd},
    fs::{self as at, AtFlags, FileType, Mode, OFlags, Stat},
    io::Errno,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
#[cfg(target_os = "linux")]
use std::io::Write;
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};
use yaml_rust2::{Yaml, YamlLoader};

use crate::{
    hermes::{RetainedProfile, Review, approved_root},
    policy_edit::owner_uid,
};

pub const VERSION: &str = "v0.3.0";
const FILES: [(&str, &str); 2] = [
    (
        "plugin.yaml",
        "f44fb03b84880b0396f25229f9f7eb7dd174d5132ac361e02b67b79ae6605fb5",
    ),
    (
        "__init__.py",
        "80eca20b362594077c49c0ed36fbbeecc57ad1d95db0d1ff1403444bc7c0cbf1",
    ),
];
const MAX_FILE: u64 = 128 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Enrollment {
    pub root: String,
    pub profile: String,
    pub artifact: PathBuf,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    Preview {},
    Confirm { revision: String },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Ready,
    Installed,
    Present,
    Unavailable,
    Changed,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub node: String,
    pub root: String,
    pub profile: String,
    pub version: String,
    pub revision: Option<String>,
    pub outcome: Outcome,
}

impl Reply {
    pub fn new(node: &str, profile: &Review, outcome: Outcome, revision: Option<String>) -> Self {
        Self {
            node: node.into(),
            root: profile.root.clone(),
            profile: profile.profile.clone(),
            version: VERSION.into(),
            revision,
            outcome,
        }
    }

    pub fn validate(&self, node: &str, profile: &Review, preview: bool) -> bool {
        self.node == node
            && self.root == profile.root
            && self.profile == profile.profile
            && self.version == VERSION
            && self.revision.is_some() == (self.outcome == Outcome::Ready)
            && (preview || self.outcome != Outcome::Ready)
            && (!preview || self.outcome != Outcome::Installed)
            && self
                .revision
                .as_deref()
                .is_none_or(crate::transport::valid_revision)
    }
}

impl Enrollment {
    pub fn valid(&self) -> bool {
        Review {
            root: self.root.clone(),
            profile: self.profile.clone(),
        }
        .is_valid()
            && approved_root(&self.artifact)
    }
}

fn same(a: &Stat, b: &Stat) -> bool {
    a.st_dev == b.st_dev && a.st_ino == b.st_ino
}
fn owner(stat: &Stat) -> bool {
    stat.st_uid == owner_uid() && stat.st_mode & 0o022 == 0
}
fn directory(parent: impl AsFd, name: &str) -> Result<OwnedFd> {
    Ok(at::openat(
        parent,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?)
}
fn source(path: &Path) -> Result<OwnedFd> {
    let mut fd = directory(at::CWD, "/")?;
    for part in path.to_str().unwrap_or("").split('/').skip(1) {
        fd = directory(&fd, part)?;
        let stat = at::fstat(&fd)?;
        ensure!(
            owner(&stat)
                || (stat.st_uid == 0 && (stat.st_mode & 0o022 == 0 || stat.st_mode & 0o1000 != 0))
        );
    }
    ensure!(owner(&at::fstat(&fd)?));
    Ok(fd)
}
fn read(dir: impl AsFd, name: &str) -> Result<Vec<u8>> {
    let handle = at::openat(
        &dir,
        name,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let stat = at::fstat(&handle)?;
    ensure!(
        owner(&stat)
            && FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile
            && stat.st_nlink == 1
    );
    let file = File::from(handle);
    let mut data = Vec::new();
    (&file).take(MAX_FILE + 1).read_to_end(&mut data)?;
    let after = at::fstat(&file)?;
    ensure!(
        data.len() as u64 <= MAX_FILE
            && same(&after, &at::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?)
            && (stat.st_mtime, stat.st_mtime_nsec, stat.st_size)
                == (after.st_mtime, after.st_mtime_nsec, after.st_size)
    );
    Ok(data)
}
fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn disabled(bytes: &[u8]) -> Result<()> {
    // Read only, never print the settings. An explicit disable is required to
    // avoid implicit activation in Hermes versions with different defaults.
    let docs = YamlLoader::load_from_str(std::str::from_utf8(bytes)?)?;
    ensure!(docs.len() == 1);
    let plugins = docs[0]["plugins"]
        .as_hash()
        .ok_or_else(|| anyhow::anyhow!("missing plugin settings"))?;
    let get = |key: &str| plugins.get(&Yaml::String(key.to_string()));
    let is_skillstore = |x: &Yaml| x.as_str().is_some_and(|s| s == "skillstore");
    ensure!(
        get("disabled")
            .and_then(Yaml::as_vec)
            .is_some_and(|v| v.iter().all(|x| x.as_str().is_some()) && v.iter().any(is_skillstore))
    );
    ensure!(
        get("enabled").is_none_or(|y| y
            .as_vec()
            .is_some_and(
                |v| v.iter().all(|x| x.as_str().is_some()) && !v.iter().any(is_skillstore)
            ))
    );
    ensure!(get("entries").is_none_or(|y| {
        y.as_hash()
            .is_some_and(|entries| !entries.contains_key(&Yaml::String("skillstore".into())))
    }));
    Ok(())
}

fn plugin_slot(dir: impl AsFd) -> Result<Option<OwnedFd>> {
    match at::statat(&dir, "skillstore", AtFlags::SYMLINK_NOFOLLOW) {
        Err(Errno::NOENT) => Ok(None),
        Ok(_) => Ok(Some(directory(dir, "skillstore")?)),
        Err(e) => Err(e.into()),
    }
}

pub fn run(
    enrollment: &Enrollment,
    profile: &RetainedProfile,
    policy: &str,
    op: &Operation,
    recheck_policy: impl FnOnce() -> Result<()>,
) -> Result<(Outcome, Option<String>)> {
    ensure!(cfg!(target_os = "linux"));
    let home = profile.directory_fd()?;
    let cfg = read(&home, "config.yaml")?;
    disabled(&cfg)?;
    let plugins = directory(&home, "plugins")?;
    let slot_stat = at::fstat(&plugins)?;
    ensure!(owner(&slot_stat));
    if let Some(installed) = plugin_slot(&plugins)? {
        ensure!(owner(&at::fstat(&installed)?));
        for (name, expected) in FILES {
            ensure!(digest(&read(&installed, name)?) == expected);
        }
        return Ok((Outcome::Present, None));
    }

    let stage = source(&enrollment.artifact)?;
    let bytes = FILES
        .iter()
        .map(|(name, hash)| {
            let data = read(&stage, name)?;
            ensure!(digest(&data) == *hash);
            Ok(data)
        })
        .collect::<Result<Vec<_>>>()?;
    // Only these exact release bytes can be copied. Changes to unrelated config
    // also invalidate preview, but the config contents never leave the node.
    let revision = crate::skillstore_backup::framed_hash(
        "hermes-skillstore-plugin-v1",
        &[
            VERSION,
            &profile.revision(),
            &digest(policy.as_bytes()),
            &digest(&cfg),
            &format!("{}/{}", slot_stat.st_dev, slot_stat.st_ino),
        ],
    );
    let Operation::Confirm { revision: expected } = op else {
        return Ok((Outcome::Ready, Some(revision)));
    };
    if expected != &revision {
        return Ok((Outcome::Changed, None));
    }
    publish(&plugins, &bytes, || {
        recheck_policy()?;
        profile.recheck()?;
        ensure!(same(
            &slot_stat,
            &at::statat(&home, "plugins", AtFlags::SYMLINK_NOFOLLOW)?
        ));
        ensure!(read(&home, "config.yaml")? == cfg);
        Ok(())
    })?;
    profile.recheck()?;
    ensure!(same(
        &slot_stat,
        &at::statat(&home, "plugins", AtFlags::SYMLINK_NOFOLLOW)?
    ));
    ensure!(read(&home, "config.yaml")? == cfg);
    let installed =
        plugin_slot(&plugins)?.ok_or_else(|| anyhow::anyhow!("missing installed plugin"))?;
    for (name, expected) in FILES {
        ensure!(digest(&read(&installed, name)?) == expected);
    }
    Ok((Outcome::Installed, None))
}

#[cfg(target_os = "linux")]
fn publish(dir: &OwnedFd, bytes: &[Vec<u8>], recheck: impl FnOnce() -> Result<()>) -> Result<()> {
    let name = format!(".manager-skillstore-{}", uuid::Uuid::new_v4());
    at::mkdirat(dir, name.as_str(), Mode::from_bits_truncate(0o700))?;
    let result = (|| {
        let staged = directory(dir, &name)?;
        for ((file, _), data) in FILES.iter().zip(bytes) {
            let fd = at::openat(
                &staged,
                *file,
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::from_bits_truncate(0o600),
            )?;
            let mut f = File::from(fd);
            f.write_all(data)?;
            f.sync_all()?;
        }
        File::from(rustix::io::dup(&staged)?).sync_all()?;
        recheck()?;
        at::renameat_with(
            dir,
            name.as_str(),
            dir,
            "skillstore",
            at::RenameFlags::NOREPLACE,
        )?;
        File::from(rustix::io::dup(dir)?).sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        if let Ok(staged) = directory(dir, &name) {
            for (file, _) in FILES {
                let _ = at::unlinkat(&staged, file, AtFlags::empty());
            }
            let _ = at::unlinkat(dir, name.as_str(), AtFlags::REMOVEDIR);
        }
    }
    result
}

#[cfg(not(target_os = "linux"))]
fn publish(_: &OwnedFd, _: &[Vec<u8>], _: impl FnOnce() -> Result<()>) -> Result<()> {
    anyhow::bail!("unsupported node")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_explicit_disabled_unconfigured_skillstore() {
        assert!(
            disabled(b"plugins:\n  disabled: [other, skillstore]\n  enabled: [other]\n").is_ok()
        );
        for input in [
            "plugins: {}",
            "plugins: {disabled: [other]}",
            "plugins: {disabled: [skillstore], enabled: [skillstore]}",
            "plugins: {disabled: [skillstore], entries: {skillstore: {settings: {}}}}",
            "plugins: {disabled: skillstore}",
        ] {
            assert!(disabled(input.as_bytes()).is_err(), "{input}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn stale_staging_is_discarded_and_existing_plugin_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let fd = directory(at::CWD, dir.path().to_str().unwrap()).unwrap();
        let bytes = [b"fixture manifest".to_vec(), b"fixture source".to_vec()];
        assert!(publish(&fd, &bytes, || anyhow::bail!("changed")).is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        publish(&fd, &bytes, || Ok(())).unwrap();
        let new = [b"other manifest".to_vec(), b"other source".to_vec()];
        assert!(publish(&fd, &new, || Ok(())).is_err());
        assert_eq!(
            std::fs::read(dir.path().join("skillstore/__init__.py")).unwrap(),
            bytes[1]
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
