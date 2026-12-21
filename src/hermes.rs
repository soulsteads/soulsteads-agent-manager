//! Descriptor-bound onboarding. Only the profile presentation label is read.
use crate::node::{valid, validate_plan};
use anyhow::{Context, Result, ensure};
use rustix::{
    fd::{AsFd, OwnedFd},
    fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags, Stat, fstat, openat, statat},
    io::Errno,
};
use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write,
    io::Read,
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use yaml_rust2::{
    Yaml,
    parser::{Event, Parser},
    scanner::TScalarStyle,
};

pub const MAX_ROOTS: usize = 4;
pub const MAX_PROFILES: usize = 128;
const MAX_ENTRIES: usize = 512;
const MAX_METADATA: u64 = 8192;

const REBOUND: &str = "Hermes directory binding changed during inventory";

struct Directory {
    fd: OwnedFd,
    stat: Stat,
}

impl Directory {
    fn open(parent: impl AsFd, name: impl rustix::path::Arg) -> Result<Self> {
        let fd = openat(
            parent,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .context("expected a physical directory in Hermes inventory")?;
        let stat = fstat(&fd)?;
        Ok(Self { fd, stat })
    }

    fn open_checked(&self, name: &str, expected: &Stat) -> Result<Self> {
        let dir = Self::open(&self.fd, name)?;
        ensure!(same_inode(&dir.stat, expected), "{REBOUND}");
        Ok(dir)
    }

    fn entry(&self, name: &str) -> Result<Option<Stat>> {
        match statat(&self.fd, name, AtFlags::SYMLINK_NOFOLLOW) {
            Err(Errno::NOENT) => Ok(None),
            Err(e) => Err(e.into()),
            Ok(stat) => Ok(Some(stat)),
        }
    }

    fn marker(&self) -> Result<Option<Stat>> {
        let marker = self.entry("config.yaml")?;
        ensure!(
            marker
                .as_ref()
                .is_none_or(|s| file_type(s) == FileType::RegularFile),
            "expected a regular config.yaml marker in Hermes inventory"
        );
        Ok(marker)
    }

    fn label(&self) -> Option<String> {
        let snapshot = self.entry("profile.yaml").ok()??;
        if file_type(&snapshot) != FileType::RegularFile || snapshot.st_nlink != 1 {
            return None;
        }
        let fd = openat(
            &self.fd,
            "profile.yaml",
            OFlags::NONBLOCK | OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .ok()?;
        let bound = fstat(&fd).ok()?;
        if file_type(&bound) != FileType::RegularFile || !same_inode(&snapshot, &bound) {
            return None;
        }
        let mut file = std::fs::File::from(fd);
        let mut metadata = String::new();
        (&mut file)
            .take(MAX_METADATA + 1)
            .read_to_string(&mut metadata)
            .ok()?;
        let after = fstat(&file).ok()?;
        let current = self.entry("profile.yaml").ok()??;
        if metadata.len() as u64 > MAX_METADATA
            || !same_inode(&bound, &current)
            || !same_inode(&bound, &after)
            || after.st_nlink != 1
            || (bound.st_mtime, bound.st_mtime_nsec, bound.st_size)
                != (after.st_mtime, after.st_mtime_nsec, after.st_size)
        {
            return None;
        }
        parse_label(&metadata)
    }

    fn profiles(&self) -> Result<Option<Self>> {
        self.entry("profiles")?
            .map(|stat| self.open_checked("profiles", &stat))
            .transpose()
    }
}

fn same_inode(a: &Stat, b: &Stat) -> bool {
    (a.st_dev, a.st_ino) == (b.st_dev, b.st_ino)
}

fn file_type(stat: &Stat) -> FileType {
    FileType::from_raw_mode(stat.st_mode)
}

fn open_root(root: &Path) -> Result<Vec<Directory>> {
    let mut chain = vec![Directory::open(CWD, "/")?];
    for component in root.components().skip(1) {
        let Component::Normal(name) = component else {
            anyhow::bail!("use an absolute physical parent Hermes home without path aliases");
        };
        let dir = Directory::open(&chain.last().unwrap().fd, name)?;
        ensure!(
            !chain
                .iter()
                .any(|parent| same_inode(&parent.stat, &dir.stat)),
            "directory alias in Hermes inventory"
        );
        chain.push(dir);
    }
    Ok(chain)
}

struct Selection {
    /// Default uses the root descriptor rather than a child descriptor.
    dir: Option<Directory>,
    marker: Stat,
}

fn check_marker(dir: &Directory, expected: Option<&Stat>) -> Result<()> {
    match (dir.marker()?.as_ref(), expected) {
        (None, None) => Ok(()),
        (Some(actual), Some(expected)) if same_inode(actual, expected) => Ok(()),
        _ => anyhow::bail!("Hermes config.yaml marker changed during inventory"),
    }
}

fn check_binding(
    root: &Path,
    chain: &[Directory],
    named: Option<&Directory>,
    profiles: &BTreeMap<String, Selection>,
) -> Result<()> {
    // Start at the original absolute spelling, not just the retained root fd:
    // a renamed ancestor can leave all the retained descriptors usable.
    let current = open_root(root)?;
    ensure!(
        current.len() == chain.len()
            && current
                .iter()
                .zip(chain)
                .all(|(a, b)| same_inode(&a.stat, &b.stat)),
        "{REBOUND}"
    );
    let root_dir = current.last().unwrap();
    check_marker(root_dir, profiles.get("default").map(|p| &p.marker))?;
    match (root_dir.profiles()?, named) {
        (None, None) => Ok(()),
        (Some(dir), Some(original)) => {
            ensure!(same_inode(&dir.stat, &original.stat), "{REBOUND}");
            for (name, profile) in profiles {
                if let Some(original) = &profile.dir {
                    let current = dir.open_checked(name, &original.stat)?;
                    check_marker(&current, Some(&profile.marker))?;
                }
            }
            Ok(())
        }
        _ => anyhow::bail!("{REBOUND}"),
    }
}

pub(crate) fn approved_root(root: &Path) -> bool {
    let lexical: PathBuf = root.components().collect();
    root.is_absolute()
        && root != Path::new("/")
        && lexical.as_os_str() == root.as_os_str()
        && root
            .to_str()
            .is_some_and(|p| p.len() <= 512 && !p.chars().any(char::is_control))
        && !root
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name.eq_ignore_ascii_case("profiles"))
}

pub(crate) fn valid_label(s: &str) -> bool {
    !s.is_empty()
        && s == s.trim()
        && s.chars().count() <= 64
        && !s.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

fn yaml_string(value: String, style: TScalarStyle) -> Option<String> {
    if style != TScalarStyle::Plain {
        return Some(value);
    }
    Yaml::from_str(&value).into_string()
}

fn parse_label(metadata: &str) -> Option<String> {
    let mut parser = Parser::new_from_str(metadata);
    if parser.next_token().ok()?.0 != Event::StreamStart
        || parser.next_token().ok()?.0 != Event::DocumentStart
        || !matches!(parser.next_token().ok()?.0, Event::MappingStart(0, None))
    {
        return None;
    }
    let mut depth = 0;
    let mut key = true;
    let mut display = false;
    let mut seen = false;
    let mut label = None;
    loop {
        let event = parser.next_token().ok()?.0;
        match event {
            Event::Scalar(value, style, 0, None) if depth == 0 => {
                let value = yaml_string(value, style);
                if key {
                    display = value.as_deref() == Some("display_name");
                    if display {
                        if seen {
                            return None;
                        }
                        seen = true;
                    }
                } else if display {
                    let value = value?.trim().to_owned();
                    label = valid_label(&value).then_some(value);
                }
                key = !key;
            }
            Event::MappingStart(0, None) | Event::SequenceStart(0, None) => {
                if depth == 0 {
                    if key || display {
                        return None;
                    }
                    key = true;
                }
                depth += 1;
                if depth > 12 {
                    return None;
                }
            }
            Event::MappingEnd if depth == 0 => break,
            Event::MappingEnd | Event::SequenceEnd if depth > 0 => depth -= 1,
            Event::Scalar(_, _, 0, None) if depth > 0 => {}
            _ => return None,
        }
    }
    if key
        && parser.next_token().ok()?.0 == Event::DocumentEnd
        && parser.next_token().ok()?.0 == Event::StreamEnd
    {
        label
    } else {
        None
    }
}

struct Scan {
    chain: Vec<Directory>,
    named: Option<Directory>,
    deleted: Option<Directory>,
    profiles: BTreeMap<String, Selection>,
}

impl Scan {
    fn recheck_discovery(&self, root: &Path) -> Result<()> {
        check_binding(root, &self.chain, self.named.as_ref(), &self.profiles)?;
        if let Some(named) = &self.named {
            match (&self.deleted, named.entry(".deleted")?) {
                (None, None) => {}
                (Some(original), Some(current)) if same_inode(&original.stat, &current) => {
                    for id in self.profiles.keys().filter(|id| id.as_str() != "default") {
                        ensure!(original.entry(id)?.is_none(), "{REBOUND}");
                    }
                }
                _ => anyhow::bail!("{REBOUND}"),
            }
        }
        Ok(())
    }
}

fn scan(root: &Path, discovery: bool) -> Result<Scan> {
    ensure!(
        approved_root(root),
        "use an absolute physical parent Hermes home"
    );
    let chain = open_root(root)?;
    let root_dir = chain.last().unwrap();
    #[cfg(test)]
    tests::after_root_open();

    let mut profiles = BTreeMap::new();
    if let Some(marker) = root_dir.marker()? {
        profiles.insert("default".to_string(), Selection { dir: None, marker });
    }
    let named = root_dir.profiles()?;
    let mut deleted = None;
    if let Some(dir) = &named {
        if discovery {
            deleted = dir
                .entry(".deleted")?
                .map(|stat| dir.open_checked(".deleted", &stat))
                .transpose()?;
        }
        let mut identities: HashSet<_> = chain
            .iter()
            .map(|d| (d.stat.st_dev, d.stat.st_ino))
            .collect();
        ensure!(
            identities.insert((dir.stat.st_dev, dir.stat.st_ino)),
            "directory alias in Hermes inventory"
        );
        for (index, entry) in Dir::read_from(&dir.fd)?.enumerate() {
            ensure!(
                !discovery || index < MAX_ENTRIES,
                "too many directory entries in Hermes inventory"
            );
            let entry = entry?;
            let name = entry.file_name();
            if name.to_bytes().starts_with(b".") {
                continue;
            }
            let name = name.to_str().context("non-UTF-8 profile name")?;
            if discovery
                && (!canonical_id(name)
                    || deleted
                        .as_ref()
                        .is_some_and(|d| !matches!(d.entry(name), Ok(None))))
            {
                continue;
            }
            let stat = dir.entry(name)?.context(REBOUND)?;
            let kind = file_type(&stat);
            ensure!(
                kind != FileType::Symlink,
                "review symlinked profiles manually"
            );
            if kind != FileType::Directory {
                continue;
            }
            // At a Linux mount point, readdir reports the covered directory's
            // inode. Check the mounted directory via nofollow statat and fstat.
            let candidate = dir.open_checked(name, &stat)?;
            ensure!(
                identities.insert((stat.st_dev, stat.st_ino)),
                "directory alias in Hermes inventory"
            );
            let Some(marker) = candidate.marker()? else {
                continue;
            };
            ensure!(
                valid(name) && !name.contains('.') && name != "default",
                "unsupported or ambiguous profile name"
            );
            ensure!(
                profiles
                    .insert(
                        name.to_owned(),
                        Selection {
                            dir: Some(candidate),
                            marker
                        }
                    )
                    .is_none(),
                "ambiguous profile name"
            );
            ensure!(
                profiles.len() <= MAX_PROFILES,
                "too many profiles for a single policy"
            );
        }
    }
    Ok(Scan {
        chain,
        named,
        deleted,
        profiles,
    })
}

pub(crate) fn profile_path(root: &Path, name: &str) -> PathBuf {
    if name == "default" {
        root.to_owned()
    } else {
        root.join("profiles").join(name)
    }
}

pub fn plan(node: &str, root: &Path, gateway: Option<&str>, linked: &[String]) -> Result<String> {
    ensure!(valid(node), "use a machine ID");
    let Scan {
        chain,
        named,
        profiles,
        ..
    } = scan(root, false)?;
    ensure!(!profiles.is_empty(), "no profile config markers found");
    let mut output = format!("# Local Hermes policy draft; review before use.\nid = \"{node}\"\n");
    for name in profiles.keys() {
        let agent = format!("{node}.{name}");
        ensure!(
            valid(&agent),
            "machine-qualified profile ID too long; use a shorter machine ID or manual policy"
        );
        let path = profile_path(root, name);
        let path = path.to_str().context("use a UTF-8 root")?;
        writeln!(
            output,
            "\n[[resource]]\nid = \"{name}\"\nkind = \"hermes\"\npath = {}\nagents = [\"{agent}\"]",
            serde_json::to_string(path)?
        )?;
    }
    if let Some(unit) = gateway {
        let mut seen = HashSet::new();
        ensure!(
            !linked.is_empty()
                && linked
                    .iter()
                    .all(|n| profiles.contains_key(n) && seen.insert(n)),
            "supply each verified gateway profile once using --linked"
        );
        let ids: Vec<_> = linked.iter().map(|n| format!("{node}.{n}")).collect();
        let id = (0..=profiles.len())
            .map(|i| format!("gateway-{i}"))
            .find(|s| !profiles.contains_key(s))
            .unwrap();
        writeln!(
            output,
            "\n[[resource]]\nid = \"{id}\"\nkind = \"hermes\"\nunit = {}\nagents = {}",
            serde_json::to_string(unit)?,
            serde_json::to_string(&ids)?
        )?;
    } else {
        ensure!(linked.is_empty(), "--linked requires --gateway");
    }
    validate_plan(&output, node)?;
    #[cfg(test)]
    tests::before_output();
    check_binding(root, &chain, named.as_ref(), &profiles)?;
    Ok(output)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Root {
    pub(crate) id: String,
    pub(crate) path: PathBuf,
}

pub fn validate_roots(roots: &[Root]) -> Result<()> {
    ensure!(roots.len() <= MAX_ROOTS, "too many Hermes roots");
    for (index, root) in roots.iter().enumerate() {
        ensure!(
            valid(&root.id) && root.id.len() <= 24 && approved_root(&root.path),
            "invalid Hermes root"
        );
        ensure!(
            roots[..index].iter().all(|previous| previous.id != root.id
                && !root.path.starts_with(&previous.path)
                && !previous.path.starts_with(&root.path)),
            "duplicate or overlapping Hermes roots"
        );
    }
    Ok(())
}

pub(crate) struct RetainedProfile {
    root: PathBuf,
    profile: String,
    scan: Scan,
}

impl RetainedProfile {
    pub(crate) fn directory_fd(&self) -> Result<OwnedFd> {
        self.recheck()?;
        let profile = &self.scan.profiles[&self.profile];
        let dir = profile
            .dir
            .as_ref()
            .unwrap_or_else(|| self.scan.chain.last().unwrap());
        Ok(rustix::io::dup(&dir.fd)?)
    }

    pub(crate) fn recheck(&self) -> Result<()> {
        self.scan.recheck_discovery(&self.root)?;
        let uid = crate::policy_edit::owner_uid();
        let chain = open_root(&self.root)?;
        ensure!(
            chain.iter().all(|dir| owner_ancestor(&dir.stat, uid)),
            "unsafe Hermes profile ancestry"
        );
        let root = chain.last().unwrap();
        let selection = &self.scan.profiles[&self.profile];
        let (parent, marker) = if let Some(selected) = &selection.dir {
            let named = root
                .profiles()?
                .ok_or_else(|| anyhow::anyhow!("profiles unavailable"))?;
            ensure!(
                owner_ancestor(&named.stat, uid),
                "unsafe profiles directory"
            );
            let current = named.open_checked(&self.profile, &selected.stat)?;
            (current.stat, current.marker()?)
        } else {
            (root.stat, root.marker()?)
        };
        ensure!(
            parent.st_uid == uid
                && parent.st_mode & 0o022 == 0
                && marker.is_some_and(|stat| same_inode(&stat, &selection.marker)
                    && stat.st_uid == uid
                    && stat.st_mode & 0o022 == 0),
            "unsafe Hermes profile ownership"
        );
        Ok(())
    }

    pub(crate) fn revision(&self) -> String {
        let mut descriptors = self
            .scan
            .chain
            .iter()
            .map(|dir| &dir.stat)
            .collect::<Vec<_>>();
        if let Some(named) = &self.scan.named {
            descriptors.push(&named.stat);
        }
        let selected = &self.scan.profiles[&self.profile];
        if let Some(dir) = &selected.dir {
            descriptors.push(&dir.stat);
        }
        descriptors.push(&selected.marker);
        let ids = descriptors
            .into_iter()
            .map(|stat| format!("{}/{}", stat.st_dev, stat.st_ino))
            .collect::<Vec<_>>();
        crate::skillstore_backup::framed_hash(
            "manager-hermes-backup-physical-v1",
            &ids.iter().map(String::as_str).collect::<Vec<_>>(),
        )
    }
}

fn owner_ancestor(stat: &Stat, uid: u32) -> bool {
    (stat.st_uid == uid || stat.st_uid == 0)
        && (stat.st_mode & 0o022 == 0 || (stat.st_uid == 0 && stat.st_mode & 0o1000 != 0))
}

pub(crate) fn retained_profile(roots: &[Root], review: &Review) -> Result<RetainedProfile> {
    ensure!(review.is_valid(), "invalid Hermes profile");
    let root = roots
        .iter()
        .find(|root| root.id == review.root)
        .ok_or_else(|| anyhow::anyhow!("unapproved Hermes root"))?;
    let retained = scan(&root.path, true)?;
    let root_stat = &retained.chain.last().unwrap().stat;
    for other in roots.iter().filter(|other| other.id != root.id) {
        if let Ok(chain) = open_root(&other.path) {
            ensure!(
                !same_inode(root_stat, &chain.last().unwrap().stat),
                "duplicate physical Hermes root"
            );
        }
    }
    ensure!(
        retained.profiles.contains_key(&review.profile),
        "Hermes profile undiscovered"
    );
    let physical = RetainedProfile {
        root: root.path.clone(),
        profile: review.profile.clone(),
        scan: retained,
    };
    physical.recheck()?;
    Ok(physical)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Discovery {
    pub node: String,
    pub roots: Vec<RootObservation>,
    pub labels: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draft: Option<Draft>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    resource: String,
    agent: String,
    path: PathBuf,
}

impl Draft {
    fn valid(&self, node: &str, review: &Review) -> bool {
        let resource = format!("{}.{}", review.root, review.profile);
        let base = if review.profile == "default" {
            Some(self.path.as_path())
        } else {
            self.path.parent().and_then(Path::parent)
        };
        valid(&self.resource)
            && valid(&self.agent)
            && self.resource == resource
            && self.agent == format!("{node}.{resource}")
            && base.is_some_and(|base| {
                approved_root(base)
                    && profile_path(base, &review.profile).as_os_str() == self.path.as_os_str()
            })
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Review {
    pub root: String,
    pub profile: String,
}

impl Review {
    pub fn is_valid(&self) -> bool {
        valid(&self.root) && self.root.len() <= 24 && canonical_id(&self.profile)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RootObservation {
    id: String,
    /// None means the approved root could not be inspected safely.
    profiles: Option<Vec<ProfileObservation>>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ProfileObservation {
    id: String,
    display_name: Option<String>,
    registered: Vec<String>,
    can_register: bool,
}

fn canonical_id(name: &str) -> bool {
    valid(name)
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
}

type Registration<'a> = (&'a str, &'a Path, Option<&'a str>);

pub(crate) fn discover(
    node: &str,
    roots: &[Root],
    registered: &[Registration<'_>],
    resource_ids: &HashSet<&str>,
    review: Option<&Review>,
) -> Discovery {
    let scans = roots
        .iter()
        .map(|root| scan(&root.path, true).ok())
        .collect::<Vec<_>>();
    let mut labels: BTreeMap<_, _> = registered
        .iter()
        .filter_map(|(id, _, name)| Some((id.to_string(), (*name)?.to_owned())))
        .collect();
    let mut draft = None;
    let roots = roots
        .iter()
        .zip(&scans)
        .filter(|(root, _)| review.is_none_or(|review| review.root == root.id))
        .map(|(root, scan)| {
            let profiles = scan.as_ref().and_then(|scan| {
                let root_dir = scan.chain.last().unwrap();
                if scans
                    .iter()
                    .filter_map(Option::as_ref)
                    .filter(|other| same_inode(&other.chain.last().unwrap().stat, &root_dir.stat))
                    .count()
                    != 1
                {
                    return None;
                }
                let profiles = scan
                    .profiles
                    .iter()
                    .map(|(id, entry)| {
                        let path = profile_path(&root.path, id);
                        let path = path.to_str().expect("validated path");
                        let display_name = review
                            .is_none()
                            .then(|| entry.dir.as_ref().unwrap_or(root_dir).label())
                            .flatten();
                        let registered = registered
                            .iter()
                            .filter(|(_, existing, _)| existing.as_os_str() == path)
                            .map(|(id, _, _)| id.to_string())
                            .collect::<Vec<_>>();
                        let resource = format!("{}.{}", root.id, id);
                        let agent = format!("{node}.{resource}");
                        let can_register = registered.is_empty()
                            && valid(&resource)
                            && valid(&agent)
                            && resource_ids.len() < MAX_PROFILES
                            && !resource_ids.contains(resource.as_str());
                        ProfileObservation {
                            id: id.clone(),
                            display_name,
                            registered,
                            can_register,
                        }
                    })
                    .collect::<Vec<_>>();
                scan.recheck_discovery(&root.path).ok()?;
                for profile in &profiles {
                    if let Some(name) = &profile.display_name {
                        for id in &profile.registered {
                            labels.entry(id.clone()).or_insert_with(|| name.clone());
                        }
                    }
                    if profile.can_register
                        && review.is_some_and(|r| r.root == root.id && r.profile == profile.id)
                    {
                        let resource = format!("{}.{}", root.id, profile.id);
                        let path = profile_path(&root.path, &profile.id);
                        draft = Some(Draft {
                            agent: format!("{node}.{resource}"),
                            path,
                            resource,
                        });
                    }
                }
                Some(profiles)
            });
            RootObservation {
                id: root.id.clone(),
                profiles,
            }
        })
        .collect();
    Discovery {
        node: node.into(),
        roots: if review.is_some() { Vec::new() } else { roots },
        labels: if review.is_some() {
            BTreeMap::new()
        } else {
            labels
        },
        draft,
    }
}

impl Discovery {
    pub fn validate(&self, node: &str, review: Option<&Review>) -> bool {
        self.node == node
            && if let Some(review) = review {
                self.roots.is_empty()
                    && self.labels.is_empty()
                    && self
                        .draft
                        .as_ref()
                        .is_none_or(|draft| draft.valid(node, review))
            } else {
                self.draft.is_none()
            }
            && self.roots.len() <= MAX_ROOTS
            && self.labels.len() <= MAX_PROFILES
            && self
                .labels
                .iter()
                .all(|(id, name)| valid(id) && valid_label(name))
            && self.roots.iter().all(|root| {
                valid(&root.id)
                    && root.id.len() <= 24
                    && root.profiles.as_ref().is_none_or(|profiles| {
                        profiles.len() <= MAX_PROFILES
                            && profiles.iter().all(|p| {
                                canonical_id(&p.id)
                                    && p.display_name.as_deref().is_none_or(valid_label)
                                    && p.registered.len() <= MAX_PROFILES
                                    && p.registered.iter().all(|id| valid(id))
                            })
                    })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, fs};

    thread_local! {
        static AFTER_ROOT_OPEN: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::new(None);
        static BEFORE_OUTPUT: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::new(None);
    }

    pub(super) fn after_root_open() {
        if let Some(mutate) = AFTER_ROOT_OPEN.take() {
            mutate();
        }
    }

    pub(super) fn before_output() {
        if let Some(mutate) = BEFORE_OUTPUT.take() {
            mutate();
        }
    }

    #[test]
    fn planner_scans_the_open_root_not_its_replacement() {
        use std::os::unix::fs::symlink;

        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let root = base.join("home");
        let design = root.join("profiles/design");
        fs::create_dir_all(&design).unwrap();
        fs::write(design.join("config.yaml"), "metadata only").unwrap();

        let original = root.clone();
        let swap = move || {
            fs::rename(&original, base.join("detached")).unwrap();
            fs::create_dir(&original).unwrap();
            symlink(base.join("absent"), original.join("profiles")).unwrap();
        };
        AFTER_ROOT_OPEN.with(|hook| hook.replace(Some(Box::new(swap))));
        let result = plan("east", &root, None, &[]);
        assert!(AFTER_ROOT_OPEN.take().is_none());
        // A path-based scan would reject the replacement's symlink before it
        // reached the final binding check, rather than scan the admitted tree.
        assert_eq!(
            result.unwrap_err().to_string(),
            "Hermes directory binding changed during inventory"
        );
    }

    #[test]
    fn planner_rejects_a_rebound_directory_before_output() {
        for component in [
            "outer",
            "outer/home",
            "outer/home/profiles",
            "outer/home/profiles/design",
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let base = tmp.path().canonicalize().unwrap();
            let root = base.join("outer/home");
            let profile = root.join("profiles/design");
            fs::create_dir_all(&profile).unwrap();
            fs::write(profile.join("config.yaml"), "metadata only").unwrap();

            let target = base.join(component);
            let detached = base.join("detached");
            let swap = move || {
                fs::rename(&target, &detached).unwrap();
                fs::create_dir(&target).unwrap();
                // Move the original children back: the replaced directory, not
                // its contents or any other directory, is what must be caught.
                for child in fs::read_dir(&detached).unwrap() {
                    let child = child.unwrap();
                    fs::rename(child.path(), target.join(child.file_name())).unwrap();
                }
            };
            BEFORE_OUTPUT.with(|hook| hook.replace(Some(Box::new(swap))));
            let result = plan("east", &root, None, &[]);
            assert!(BEFORE_OUTPUT.take().is_none());
            assert!(
                result.is_err(),
                "planner accepted rebound {component}: {result:?}"
            );
        }
    }

    #[test]
    fn planner_allows_unrelated_child_changes_at_rebind() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        fs::write(root.join("config.yaml"), "metadata only").unwrap();
        let child = root.join("unrelated");
        BEFORE_OUTPUT
            .with(|hook| hook.replace(Some(Box::new(move || fs::create_dir(child).unwrap()))));
        let result = plan("east", &root, None, &[]);
        assert!(BEFORE_OUTPUT.take().is_none());
        assert!(result.is_ok(), "{result:?}");
    }
}
