use crate::{
    hermes::{self, RetainedProfile, Review, Root},
    node,
    policy_edit::{OwnerFile, owner_uid},
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use yaml_rust2::{Yaml, YamlLoader};

const MAX_CONFIG: u64 = 256 * 1024;
const MAX_MANIFEST: u64 = 32 * 1024;
const MAX_PLUGINS: usize = 128;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Enrollment {
    root: String,
    profile: String,
    #[serde(default)]
    disable: bool,
}

impl Enrollment {
    fn review(&self) -> Review {
        Review {
            root: self.root.clone(),
            profile: self.profile.clone(),
        }
    }

    pub(crate) fn validate(&self, roots: &[Root], home: &Path, cli: Option<&Path>) -> Result<()> {
        let root = roots
            .iter()
            .find(|root| root.id == self.root)
            .ok_or_else(|| anyhow::anyhow!("plugin grant needs an approved Hermes root"))?;
        ensure!(self.review().is_valid(), "invalid plugin profile");
        let expected = if self.profile == "default" {
            root.path.clone()
        } else {
            root.path.join("profiles").join(&self.profile)
        };
        ensure!(
            home == expected,
            "plugin grant does not match enrolled profile"
        );
        ensure!(
            !self.disable
                || cli.is_some_and(|path| path.is_absolute())
                    && home
                        .to_str()
                        .is_some_and(|path| !path.contains(['$', '~', '\n', '\r'])),
            "plugin disable needs a configured Hermes CLI and literal profile path"
        );
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case", tag = "action", deny_unknown_fields)]
pub(crate) enum Operation {
    List,
    Disable { plugin: String, revision: String },
}

impl Operation {
    pub(crate) fn effect(&self) -> bool {
        !matches!(self, Self::List)
    }

    pub(crate) fn valid(&self) -> bool {
        match self {
            Self::List => true,
            Self::Disable { plugin, revision } => {
                node::valid(plugin)
                    && !plugin.contains("..")
                    && crate::transport::valid_revision(revision)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Status {
    Enabled,
    Disabled,
    NotEnabled,
    Unsupported,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Item {
    pub id: String,
    pub status: Status,
    pub can_disable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Outcome {
    Listed,
    NotEnrolled,
    Unavailable,
    Stale,
    Refused,
    Verified,
    Unknown,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reply {
    pub node: String,
    pub resource: String,
    pub outcome: Outcome,
    pub revision: Option<String>,
    pub plugins: Vec<Item>,
}

impl Reply {
    pub(crate) fn empty(node: &str, resource: &str, outcome: Outcome) -> Self {
        Self {
            node: node.into(),
            resource: resource.into(),
            outcome,
            revision: None,
            plugins: vec![],
        }
    }

    pub(crate) fn valid_for(&self, node: &str, resource: &str, operation: &Operation) -> bool {
        let state = matches!(self.outcome, Outcome::Listed | Outcome::Verified);
        self.node == node
            && self.resource == resource
            && self.revision.is_some() == state
            && self
                .revision
                .as_deref()
                .is_none_or(crate::transport::valid_revision)
            && (if state {
                self.plugins.len() <= MAX_PLUGINS
            } else {
                self.plugins.is_empty()
            })
            && match operation {
                Operation::List => matches!(
                    self.outcome,
                    Outcome::Listed | Outcome::NotEnrolled | Outcome::Unavailable
                ),
                _ => self.outcome != Outcome::Listed,
            }
            && self.plugins.iter().all(|item| {
                node::valid(&item.id) && (!item.can_disable || item.status == Status::Enabled)
            })
            && self.plugins.windows(2).all(|w| w[0].id < w[1].id)
    }
}

struct Snapshot {
    revision: String,
    plugins: Vec<Item>,
}

fn physical_directory(path: &Path) -> Result<File> {
    ensure!(path.canonicalize()? == path, "directory alias");
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)?;
    let info = file.metadata()?;
    ensure!(
        info.uid() == owner_uid() && info.mode() & 0o022 == 0,
        "untrusted directory"
    );
    Ok(file)
}

fn manifest(path: &Path) -> Result<Option<String>> {
    let entry = match path.symlink_metadata() {
        Ok(entry) => entry,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        entry.is_file()
            && entry.uid() == owner_uid()
            && entry.mode() & 0o022 == 0
            && entry.nlink() == 1,
        "untrusted manifest"
    );
    let reader = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let actual = reader.metadata()?;
    ensure!(
        entry.dev() == actual.dev() && entry.ino() == actual.ino(),
        "changed manifest"
    );
    let mut value = String::new();
    reader.take(MAX_MANIFEST + 1).read_to_string(&mut value)?;
    ensure!(value.len() as u64 <= MAX_MANIFEST, "manifest too large");
    Ok(Some(value))
}

fn mapping(text: &str) -> Result<Yaml> {
    let mut docs = YamlLoader::load_from_str(text).map_err(|_| anyhow::anyhow!("invalid YAML"))?;
    ensure!(
        docs.len() == 1 && docs[0].as_hash().is_some(),
        "expected one mapping"
    );
    Ok(docs.remove(0))
}

fn selection<'a>(section: &'a Yaml, key: &str) -> Result<Vec<&'a str>> {
    if section[key].is_badvalue() || section[key].is_null() {
        return Ok(vec![]);
    }
    section[key]
        .as_vec()
        .ok_or_else(|| anyhow::anyhow!("invalid plugin selection"))?
        .iter()
        .map(|item| {
            item.as_str()
                .ok_or_else(|| anyhow::anyhow!("invalid plugin key"))
        })
        .collect()
}

fn snapshot(
    home: &Path,
    enrollment: &Enrollment,
    profile: &RetainedProfile,
    policy_text: &str,
) -> Result<Snapshot> {
    profile.recheck()?;
    // The YAML stays on the owning node. No profiles, plugin code, .env, or
    // arbitrary config fields are sent to the console.
    let config = OwnerFile::new(&home.join("config.yaml"))?.read_text(MAX_CONFIG)?;
    let value = mapping(&config)?;
    let section = &value["plugins"];
    ensure!(
        section.is_badvalue() || section.is_null() || section.as_hash().is_some(),
        "invalid plugin section"
    );
    let enabled = selection(section, "enabled")?;
    let disabled = selection(section, "disabled")?;
    let selected_memory = value["memory"]["provider"].as_str();
    let selected_context = value["context"]["engine"].as_str();
    let root = home.join("plugins");
    let mut observed = vec![];
    match root.symlink_metadata() {
        Ok(_) => {
            let dir = physical_directory(&root)?;
            let meta = dir.metadata()?;
            for (index, entry) in fs::read_dir(&root)?.enumerate() {
                ensure!(index < MAX_PLUGINS, "too many plugin entries");
                let entry = entry?;
                let Some(id) = entry
                    .file_name()
                    .to_str()
                    .filter(|n| node::valid(n))
                    .map(str::to_owned)
                else {
                    continue;
                };
                let leaf = entry.path();
                let Ok(folder) = physical_directory(&leaf) else {
                    continue;
                };
                let Some(text) = manifest(&leaf.join("plugin.yaml")).ok().flatten() else {
                    continue;
                };
                let data = mapping(&text).ok();
                let supported = data.as_ref().is_some_and(|data| {
                    data["name"].as_str() == Some(id.as_str())
                        && data["kind"].as_str() == Some("standalone")
                        && selected_memory != Some(id.as_str())
                        && selected_context != Some(id.as_str())
                });
                let status = if !supported {
                    Status::Unsupported
                } else if disabled.contains(&id.as_str()) {
                    Status::Disabled
                } else if enabled.contains(&id.as_str()) {
                    Status::Enabled
                } else {
                    Status::NotEnabled
                };
                let stat = folder.metadata()?;
                let seal = format!(
                    "{}/{}/{}/{}/{}",
                    stat.dev(),
                    stat.ino(),
                    stat.mtime(),
                    stat.mtime_nsec(),
                    id
                );
                observed.push((
                    Item {
                        id,
                        status,
                        can_disable: enrollment.disable && status == Status::Enabled,
                    },
                    seal,
                    text,
                ));
            }
            let current = physical_directory(&root)?.metadata()?;
            ensure!(
                meta.dev() == current.dev() && meta.ino() == current.ino(),
                "changed plugin root"
            );
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    profile.recheck()?;
    observed.sort_by(|a, b| a.0.id.cmp(&b.0.id));
    let physical = profile.revision();
    let mut refs = vec![policy_text, &physical, &config];
    for (_, seal, manifest) in &observed {
        refs.extend([seal.as_str(), manifest.as_str()]);
    }
    let revision = crate::skillstore_backup::framed_hash("manager-hermes-plugins-v1", &refs);
    Ok(Snapshot {
        revision,
        plugins: observed.into_iter().map(|(item, _, _)| item).collect(),
    })
}

async fn disable(cli: &Path, home: &Path, plugin: &str) -> Result<()> {
    let executable = cli.canonicalize()?;
    let file = executable.metadata()?;
    ensure!(
        file.is_file() && (file.uid() == 0 || file.uid() == owner_uid()),
        "untrusted Hermes CLI"
    );
    ensure!(file.mode() & 0o022 == 0, "untrusted Hermes CLI");
    for parent in executable.ancestors().skip(1) {
        let info = parent.metadata()?;
        ensure!(
            (info.uid() == 0 || info.uid() == owner_uid())
                && (info.mode() & 0o022 == 0 || (info.uid() == 0 && info.mode() & 0o1000 != 0)),
            "untrusted Hermes CLI directory"
        );
    }
    let mut cmd = tokio::process::Command::new(executable);
    cmd.env_clear()
        .env("HOME", home)
        .env("HERMES_HOME", home)
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("HERMES_SAFE_MODE", "1")
        .env("HERMES_NONINTERACTIVE", "1")
        .current_dir(home)
        .args(["plugins", "disable", plugin])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    ensure!(
        tokio::time::timeout(Duration::from_secs(12), cmd.status())
            .await??
            .success(),
        "Hermes disable did not complete"
    );
    Ok(())
}

pub(crate) struct Target<'a> {
    pub node: &'a str,
    pub resource: &'a str,
    pub home: &'a Path,
    pub cli: Option<PathBuf>,
    pub enrollment: Enrollment,
    pub roots: &'a [Root],
    pub policy: &'a crate::policy_edit::RetainedPolicy,
}

pub(crate) async fn run(target: Target<'_>, operation: Operation) -> Reply {
    let Target {
        node,
        resource,
        home,
        cli,
        enrollment,
        roots,
        policy,
    } = target;
    let empty = |outcome| Reply::empty(node, resource, outcome);
    if !operation.valid() {
        return empty(Outcome::Refused);
    }
    let Ok(binding) = hermes::retained_profile(roots, &enrollment.review()) else {
        return empty(Outcome::Unavailable);
    };
    let Ok(initial) = snapshot(home, &enrollment, &binding, &policy.text) else {
        return empty(Outcome::Unavailable);
    };
    let (plugin, revision) = match &operation {
        Operation::List => {
            if policy.recheck().is_err() {
                return empty(Outcome::Unavailable);
            }
            return Reply {
                node: node.into(),
                resource: resource.into(),
                outcome: Outcome::Listed,
                revision: Some(initial.revision),
                plugins: initial.plugins,
            };
        }
        Operation::Disable { plugin, revision } => (plugin, revision),
    };
    if revision != &initial.revision || policy.recheck().is_err() || binding.recheck().is_err() {
        return empty(Outcome::Stale);
    }
    if !initial
        .plugins
        .iter()
        .any(|item| &item.id == plugin && item.can_disable)
    {
        return empty(Outcome::Refused);
    }
    let Some(cli) = cli.as_deref() else {
        return empty(Outcome::Refused);
    };
    let Ok(before) = physical_directory(home).and_then(|dir| Ok(dir.metadata()?)) else {
        return empty(Outcome::Unavailable);
    };
    let effect = disable(cli, home, plugin).await;
    let Ok(after_home) = physical_directory(home).and_then(|dir| Ok(dir.metadata()?)) else {
        return empty(Outcome::Unknown);
    };
    if (before.dev(), before.ino()) != (after_home.dev(), after_home.ino()) {
        return empty(Outcome::Unknown);
    }
    if effect.is_err() || policy.recheck().is_err() {
        return empty(Outcome::Unknown);
    }
    // Hermes can replace config.yaml on successful disable; re-acquire the
    // marker, but require the same physical profile and owner policy.
    let Ok(after_binding) = hermes::retained_profile(roots, &enrollment.review()) else {
        return empty(Outcome::Unknown);
    };
    let Ok(after) = snapshot(home, &enrollment, &after_binding, &policy.text) else {
        return empty(Outcome::Unknown);
    };
    let item = after.plugins.iter().find(|item| &item.id == plugin);
    if item.is_none_or(|item| item.status != Status::Disabled) {
        return empty(Outcome::Unknown);
    }
    Reply {
        node: node.into(),
        resource: resource.into(),
        outcome: Outcome::Verified,
        revision: Some(after.revision),
        plugins: after.plugins,
    }
}
