//! Offline policy staging. The active policy is opened only for reading.
use crate::{
    hermes::valid_label,
    node::{valid, validate_plan},
};
use anyhow::{Context, Result, ensure};
use clap::{ArgGroup, Args};
use rustix::{
    fd::OwnedFd,
    fs::{
        AtFlags, CWD, FileType, Mode, OFlags, Stat, fchmod, fstat, fsync, linkat, openat, statat,
        unlinkat,
    },
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs::File,
    io::{Read, Write},
    ops::Range,
    path::{Component, Path},
};
use toml::{Spanned, Value};
use uuid::Uuid;

const MAX_POLICY: u64 = 1024 * 1024;

pub(crate) fn owner_uid() -> u32 {
    // SAFETY: geteuid takes no arguments and does not touch Rust memory.
    unsafe { libc::geteuid() }
}

#[derive(Args)]
#[command(group(ArgGroup::new("operation").required(true).args(["display_name", "clear_display_name", "remove"])))]
pub struct Edit {
    #[arg(long)]
    display_name: Option<String>,
    #[arg(long)]
    clear_display_name: bool,
    #[arg(long)]
    remove: bool,
}

#[derive(Deserialize)]
struct SourceSpans {
    resource: Vec<Spanned<BTreeMap<String, Spanned<Value>>>>,
}

struct Location {
    dir: OwnedFd,
    name: OsString,
}

impl Location {
    fn open(path: &Path) -> Result<Self> {
        Self::physical(path, false)
    }

    fn physical(path: &Path, enforce_ancestors: bool) -> Result<Self> {
        let lexical: std::path::PathBuf = path.components().collect();
        ensure!(
            path.is_absolute() && lexical.as_os_str() == path.as_os_str(),
            "use an absolute physical file path"
        );
        let parent = path.parent().context("file needs a parent directory")?;
        let name = path.file_name().context("file name required")?.to_owned();
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut dir = openat(CWD, "/", flags, Mode::empty())?;
        for component in parent.components().skip(1) {
            let Component::Normal(part) = component else {
                anyhow::bail!("use a physical path");
            };
            dir = openat(&dir, part, flags, Mode::empty())
                .context("directory is inaccessible or aliased")?;
            if enforce_ancestors {
                let stat = fstat(&dir)?;
                ensure!(
                    (stat.st_uid == 0 || stat.st_uid == owner_uid())
                        && (stat.st_mode & 0o022 == 0
                            || (stat.st_uid == 0 && stat.st_mode & 0o1000 != 0)),
                    "unsafe policy directory"
                );
            }
        }
        let stat = fstat(&dir)?;
        ensure!(
            stat.st_uid == owner_uid() && stat.st_mode & 0o077 == 0,
            "use an owner-only directory"
        );
        Ok(Self { dir, name })
    }

    fn read(&self) -> Result<(Stat, String)> {
        let file = self.open_policy()?;
        self.read_file(&file, MAX_POLICY)
    }

    fn open_policy(&self) -> Result<File> {
        Ok(File::from(openat(
            &self.dir,
            &self.name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?))
    }

    fn read_file(&self, file: &File, max: u64) -> Result<(Stat, String)> {
        let stat = fstat(file)?;
        ensure!(
            FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile
                && stat.st_uid == owner_uid()
                && stat.st_mode & 0o077 == 0
                && stat.st_nlink == 1,
            "use a private owner-owned regular policy file without aliases"
        );
        let mut text = String::new();
        file.take(max + 1)
            .read_to_string(&mut text)
            .context("read UTF-8 policy")?;
        ensure!(
            text.len() as u64 <= max,
            "policy exceeds staging size limit"
        );
        let after = fstat(file)?;
        ensure!(
            unchanged(&stat, &after)
                && unchanged(
                    &stat,
                    &statat(&self.dir, &self.name, AtFlags::SYMLINK_NOFOLLOW)?
                ),
            "policy changed during read"
        );
        Ok((stat, text))
    }
}

pub(crate) struct OwnerFile {
    location: Location,
}

impl OwnerFile {
    pub(crate) fn new(path: &Path) -> Result<Self> {
        Ok(Self {
            location: Location::physical(path, true)?,
        })
    }

    pub(crate) fn read_only(&self) -> Result<File> {
        self.location.open_policy()
    }

    pub(crate) fn parent_revision(&self) -> Result<String> {
        let stat = fstat(&self.location.dir)?;
        Ok(format!("{}/{}/{}", stat.st_dev, stat.st_ino, stat.st_uid))
    }

    pub(crate) fn read_text(&self, max: u64) -> Result<String> {
        let (_, text) = self.location.read_file(&self.read_only()?, max)?;
        Ok(text)
    }
}

pub(crate) struct RetainedPolicy {
    path: std::path::PathBuf,
    file: File,
    stat: Stat,
    pub(crate) text: String,
}

impl RetainedPolicy {
    fn open(path: &Path, lock: Option<bool>) -> Result<Self> {
        let location = Location::physical(path, true)?;
        let file = location.open_policy()?;
        match lock {
            Some(true) => file.try_lock()?,
            Some(false) => file.try_lock_shared()?,
            None => {}
        }
        let (stat, text) = location.read_file(&file, MAX_POLICY)?;
        let retained = Self {
            path: path.into(),
            file,
            stat,
            text,
        };
        retained.recheck()?;
        Ok(retained)
    }

    pub(crate) fn backup(path: &Path) -> Result<Self> {
        Self::open(path, Some(false))
    }

    pub(crate) fn for_operation(path: &Path, effect: bool) -> Result<Self> {
        Self::open(path, effect.then_some(true))
    }

    pub(crate) fn recheck(&self) -> Result<()> {
        let active = Location::physical(&self.path, true)?;
        ensure!(
            unchanged(&self.stat, &fstat(&self.file)?)
                && unchanged(
                    &self.stat,
                    &statat(&active.dir, &active.name, AtFlags::SYMLINK_NOFOLLOW)?
                ),
            "policy changed during operation"
        );
        Ok(())
    }
}

pub(crate) fn with_install_policy<T>(
    path: &Path,
    lock: bool,
    operation: impl FnOnce(&str) -> Result<T>,
) -> Result<T> {
    let retained = RetainedPolicy::for_operation(path, lock)?;
    operation(&retained.text)
}

fn unchanged(a: &Stat, b: &Stat) -> bool {
    a.st_dev == b.st_dev
        && a.st_ino == b.st_ino
        && a.st_mode == b.st_mode
        && a.st_uid == b.st_uid
        && a.st_nlink == b.st_nlink
        && a.st_size == b.st_size
        && a.st_ctime == b.st_ctime
        && a.st_ctime_nsec == b.st_ctime_nsec
        && a.st_mtime == b.st_mtime
        && a.st_mtime_nsec == b.st_mtime_nsec
}

fn policy_hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

fn select(text: &str, node: &str, resource: &str) -> Result<(SourceSpans, usize)> {
    ensure!(
        valid(node) && valid(resource),
        "invalid machine or resource ID"
    );
    validate_plan(text, node)?;
    let spans: SourceSpans = toml::from_str(text).context("could not identify source spans")?;
    let index = spans
        .resource
        .iter()
        .position(|row| {
            row.get_ref().get("id").and_then(|id| id.get_ref().as_str()) == Some(resource)
        })
        .context("resource not registered in this policy")?;
    let entry = &spans.resource[index];
    let fields = entry.get_ref();
    ensure!(
        fields.get("kind").and_then(|kind| kind.get_ref().as_str()) == Some("hermes")
            && fields.contains_key("path"),
        "select an existing Hermes profile observation"
    );
    ensure!(
        !["unit", "cli", "port", "control"]
            .iter()
            .any(|key| fields.contains_key(*key)),
        "combined service or probe resources require manual policy review"
    );
    let header = text
        .get(entry.span())
        .context("invalid resource table span")?;
    ensure!(
        header.trim() == "[[resource]]",
        "use a standard [[resource]] table for a staged edit"
    );
    Ok((spans, index))
}

fn assignment(text: &str, key: &str, value: Range<usize>) -> Result<Range<usize>> {
    let body = &text[value.clone()];
    ensure!(
        !(body.contains('\n') && body.contains('#')),
        "review this multiline assignment manually to preserve its comments"
    );
    let prefix = &text[..value.start];
    let start = prefix.rfind('\n').map_or(0, |i| i + 1);
    let key_eq = text[start..value.start].trim();
    ensure!(
        key_eq.strip_suffix('=').is_some_and(|lhs| {
            let lhs = lhs.trim();
            lhs == key || lhs == format!("\"{key}\"") || lhs == format!("'{key}'")
        }),
        "resource has an unsupported assignment layout"
    );
    let after = text[value.end..].split('\n').next().unwrap_or("").trim();
    ensure!(
        after.is_empty() || after.starts_with('#'),
        "resource has an unsupported assignment tail"
    );
    Ok(start..value.end)
}

fn transform(text: &str, node: &str, resource: &str, edit: Edit) -> Result<String> {
    let (spans, index) = select(text, node, resource)?;
    let entry = &spans.resource[index];
    let fields = entry.get_ref();
    let mut expected: Value = toml::from_str(text)?;
    let resources = expected
        .as_table_mut()
        .unwrap()
        .get_mut("resource")
        .unwrap()
        .as_array_mut()
        .unwrap();
    let mut changes: Vec<(Range<usize>, String)> = Vec::new();
    if edit.remove {
        ensure!(
            resources.len() > 1,
            "cannot remove the only resource in a machine policy; register another observation first or retire the machine from Manager inventory"
        );
        resources.remove(index);
        changes.push((entry.span(), String::new()));
        for (key, value) in fields {
            changes.push((assignment(text, key, value.span())?, String::new()));
        }
    } else {
        let row = resources[index].as_table_mut().unwrap();
        let label = fields.get("display_name");
        if edit.clear_display_name {
            let label = label.context("this registration has no explicit display name")?;
            row.remove("display_name");
            changes.push((
                assignment(text, "display_name", label.span())?,
                String::new(),
            ));
        } else {
            let name = edit.display_name.context("select an operation")?;
            ensure!(valid_label(&name), "invalid Hermes display name");
            let quoted = serde_json::to_string(&name)?;
            row.insert("display_name".into(), Value::String(name));
            if let Some(label) = label {
                changes.push((label.span(), quoted));
            } else {
                let header_end = entry.span().end;
                let newline = text[header_end..]
                    .find('\n')
                    .context("resource header needs a line break")?
                    + header_end;
                let ending = if text.as_bytes()[newline - 1] == b'\r' {
                    "\r\n"
                } else {
                    "\n"
                };
                changes.push((
                    newline + 1..newline + 1,
                    format!("display_name = {quoted}{ending}"),
                ));
            }
        }
    }
    let mut staged = text.to_owned();
    changes.sort_by_key(|(range, _)| range.start);
    for (range, replacement) in changes.iter().rev() {
        staged.replace_range(range.clone(), replacement);
    }
    validate_plan(&staged, node)?;
    ensure!(
        toml::from_str::<Value>(&staged)? == expected,
        "staged policy has unexpected changes"
    );
    ensure!(staged != text, "requested edit makes no changes");
    Ok(staged)
}

pub fn inspect(node: &str, policy: &Path, resource: &str) -> Result<()> {
    let (_, text) = Location::open(policy)?.read()?;
    select(&text, node, resource)?;
    println!(
        "Machine: {node}\nResource: {resource}\nSource SHA-256: {}",
        policy_hash(&text)
    );
    Ok(())
}

pub fn stage(
    node: &str,
    policy: &Path,
    resource: &str,
    expected: &str,
    output: &Path,
    edit: Edit,
) -> Result<()> {
    ensure!(
        policy != output,
        "output must be a new path, separate from the active policy"
    );
    let (original, text) = Location::open(policy)?.read()?;
    ensure!(
        policy_hash(&text) == expected,
        "active policy differs from the expected SHA-256"
    );
    let staged = transform(&text, node, resource, edit)?;
    let destination = Location::open(output)?;
    let scratch = format!(".manager-stage-{}", Uuid::new_v4());
    let mut file = File::from(openat(
        &destination.dir,
        &scratch,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )?);
    let publish = (|| -> Result<()> {
        fchmod(&file, Mode::RUSR | Mode::WUSR)?;
        file.write_all(staged.as_bytes())?;
        file.sync_all()?;
        let (current, reread) = Location::open(policy)?.read()?;
        ensure!(
            unchanged(&original, &current) && text == reread,
            "active policy changed during staging"
        );
        let target_parent = fstat(&Location::open(output)?.dir)?;
        let bound_parent = fstat(&destination.dir)?;
        ensure!(
            (target_parent.st_dev, target_parent.st_ino)
                == (bound_parent.st_dev, bound_parent.st_ino),
            "staging directory changed during review"
        );
        ensure!(
            unchanged(
                &fstat(&file)?,
                &statat(&destination.dir, &scratch, AtFlags::SYMLINK_NOFOLLOW)?
            ),
            "temporary staging file changed during review"
        );
        linkat(
            &destination.dir,
            &scratch,
            &destination.dir,
            &destination.name,
            AtFlags::empty(),
        )
        .context("create new staged file (existing destinations are refused)")?;
        Ok(())
    })();
    let cleanup = unlinkat(&destination.dir, &scratch, AtFlags::empty());
    publish?;
    cleanup.context("staged file exists, but temporary link cleanup failed")?;
    fsync(&destination.dir)
        .context("staged file exists, but directory durability is unconfirmed")?;
    println!(
        "Validated staged policy for {node} / {resource}. Active policy was not modified.\nSource SHA-256: {expected}\nStaged SHA-256: {}",
        policy_hash(&staged)
    );
    Ok(())
}
