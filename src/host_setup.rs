//! An owner-authorized, same-platform initial SSH installation.
//! Only the helper and explicitly selected catalog archives cross this channel.
use crate::messaging_artifact::{self as artifact, NativeProduct};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::io::AsyncWriteExt;

pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    machine: String,
    public_key: String,
    packages: Vec<NativeProduct>,
    #[serde(default)]
    workboard_service: bool,
    #[serde(default)]
    docker: Option<DockerSocket>,
}

// Resolve the remote UID on the helper. The console never supplies a path
// or a lifecycle grant through initial enrollment.
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum DockerSocket {
    Rootless,
    System,
}

impl DockerSocket {
    fn policy(self) -> String {
        let socket = match self {
            Self::Rootless => format!("/run/user/{}/docker.sock", crate::policy_edit::owner_uid()),
            Self::System => "/run/docker.sock".to_owned(),
        };
        format!("\n[docker]\nobserve = true\nsocket = \"{socket}\"\n")
    }
}

pub(crate) const WORKBOARD_UNIT: &str = "soulsteads-managed-workboard.service";

pub(crate) fn packages() -> Vec<(NativeProduct, &'static str)> {
    use NativeProduct::*;
    [
        Messaging, Workboard, Router, Harness, Gateway, Forge, Computer, Acp,
    ]
    .into_iter()
    .map(|p| (p, p.version()))
    .collect()
}

pub(crate) fn observe_binary(product: NativeProduct) -> bool {
    !matches!(product, NativeProduct::Computer | NativeProduct::Acp)
}

fn validate(packages: &[NativeProduct], workboard_service: bool) -> Result<()> {
    ensure!(
        !workboard_service
            || (cfg!(target_os = "linux") && packages.contains(&NativeProduct::Workboard)),
        "select Workboard to prepare its service"
    );
    ensure!(packages.len() <= 8);
    for (i, product) in packages.iter().enumerate() {
        ensure!(!packages[..i].contains(product), "duplicate package");
    }
    Ok(())
}

fn asset(product: NativeProduct) -> Result<artifact::CatalogAsset> {
    artifact::catalog(product)
        .into_iter()
        .find(|a| a.architecture == std::env::consts::ARCH)
        .context("unsupported host architecture")
}

// No browser, machine, path or key input is interpolated into the remote command.
// The shell consumes only a size and a digest before handing stdin to the helper.
pub(super) const INSTALL: &str = r#"set -eu
umask 077
cd "$HOME"
test "$(uname -s)" = Linux
test "$(id -u)" != 0
tmp=$(mktemp -d .manager-setup.XXXXXXXX)
trap 'rm -f "$tmp/helper"; rmdir "$tmp"' EXIT
IFS= read -r length
IFS= read -r digest
head -c "$length" > "$tmp/helper"
printf '%s  %s\n' "$digest" "$tmp/helper" | sha256sum -c --status -
chmod 700 "$tmp/helper"
"$tmp/helper" install-ssh-helper"#;

pub(crate) struct Bundle {
    helper: File,
    digest: String,
    plan: Plan,
    archives: Vec<File>,
}

impl Bundle {
    pub(crate) async fn prepare(
        machine: &str,
        public_key: String,
        packages: Vec<NativeProduct>,
        workboard_service: bool,
        docker: Option<DockerSocket>,
    ) -> Result<Self> {
        ensure!(cfg!(target_os = "linux"));
        validate(&packages, workboard_service)?;
        let staging = tempfile::tempdir()?;
        let mut archives = Vec::new();
        for product in &packages {
            let release = asset(*product)?;
            let path = staging.path().join(release.asset);
            let status = tokio::process::Command::new("/usr/bin/curl")
                .args([
                    "--disable",
                    "--proto",
                    "=https",
                    "--proto-redir",
                    "=https",
                    "--fail",
                    "--silent",
                    "--location",
                    "--max-time",
                    "90",
                    "--max-filesize",
                ])
                .arg(release.bytes.to_string())
                .arg("--output")
                .arg(&path)
                .arg(&release.url)
                .kill_on_drop(true)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .await?;
            ensure!(status.success());
            let file = tokio::task::spawn_blocking(move || verified(&path, &release)).await??;
            archives.push(file);
        }
        let (helper, digest) = tokio::task::spawn_blocking(|| -> Result<_> {
            let helper = File::open("/proc/self/exe")?;
            let digest = digest(&helper)?;
            Ok((helper, digest))
        })
        .await??;
        Ok(Self {
            helper,
            digest,
            plan: Plan {
                machine: machine.to_owned(),
                public_key,
                packages,
                workboard_service,
                docker,
            },
            archives,
        })
    }

    pub(crate) async fn send(self, mut child: tokio::process::Child) -> Result<Vec<u8>> {
        let mut input = child.stdin.take().context("missing SSH input")?;
        let header = format!("{}\n{}\n", self.helper.metadata()?.len(), self.digest);
        input.write_all(header.as_bytes()).await?;
        tokio::io::copy(&mut tokio::fs::File::from_std(self.helper), &mut input).await?;
        input.write_all(&serde_json::to_vec(&self.plan)?).await?;
        input.write_all(b"\n").await?;
        for file in self.archives {
            tokio::io::copy(&mut tokio::fs::File::from_std(file), &mut input).await?;
        }
        drop(input);
        ensure!(child.wait().await?.success(), "remote setup failed");
        Ok(Vec::new())
    }
}

fn digest(mut file: &File) -> Result<String> {
    use std::io::Seek;
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash)?;
    file.rewind()?;
    Ok(format!("{:x}", hash.finalize()))
}

fn verified(path: &Path, release: &artifact::CatalogAsset) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file()
            && metadata.nlink() == 1
            && metadata.len() == release.bytes
            && digest(&file)? == release.sha256,
        "archive verification failed"
    );
    Ok(file)
}

fn private_dir(path: &Path) -> Result<()> {
    if !path.try_exists()? {
        fs::DirBuilder::new().mode(0o700).create(path)?;
    }
    crate::owner::private_root(path)
}

fn publish(path: &Path, source: impl Read, mode: u32) -> Result<()> {
    let parent = path.parent().context("missing parent")?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    std::io::copy(&mut std::io::BufReader::new(source), &mut file)?;
    file.as_file()
        .set_permissions(fs::Permissions::from_mode(mode))?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path)?;
    File::open(parent)?.sync_all()?;
    Ok(())
}

// Match the pinned Workboard user unit, with prerequisites for the separate
// installation and board setup. No daemon reload, enable or start is implied.
#[cfg(target_os = "linux")]
fn prepare_workboard(home: &Path, root: &Path) -> Result<()> {
    let product = NativeProduct::Workboard;
    let binary = root
        .join("installs")
        .join(product.directory())
        .join(product.binary());
    let data = root.join("workboard");
    private_dir(&data)?;
    let database = data.join("workboard.sqlite3");
    let unit = format!(
        r#"[Unit]
Description=Soulsteads Workboard dashboard
After=network.target
ConditionFileIsExecutable={binary}
ConditionPathExists={database}

[Service]
Type=simple
UMask=0077
Restart=on-failure
RestartSec=5s
ExecStart="{binary}" "--db" "{database}" "--actor" "agent" "web" "--listen" "127.0.0.1:7878"

[Install]
WantedBy=default.target
"#,
        binary = binary.display(),
        database = database.display()
    );
    let mut dir = home.to_path_buf();
    for part in [".config", "systemd", "user"] {
        dir.push(part);
        crate::settings::check_ancestors(&dir)?;
        if !dir.try_exists()? {
            fs::DirBuilder::new().mode(0o700).create(&dir)?;
        }
    }
    let path = dir.join(WORKBOARD_UNIT);
    crate::settings::check_ancestors(&path)?;
    for entry in [
        dir.join(format!("{WORKBOARD_UNIT}.d")),
        dir.join("default.target.wants").join(WORKBOARD_UNIT),
    ] {
        ensure!(
            matches!(entry.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound),
            "existing Workboard override or activation"
        );
    }
    if path.try_exists()? {
        ensure!(
            crate::settings::read_private(&path)? == unit,
            "existing Workboard unit differs"
        );
    } else {
        publish(&path, unit.as_bytes(), 0o600)?;
    }
    Ok(())
}

pub(crate) fn receive() -> Result<()> {
    let home = PathBuf::from(std::env::var_os("HOME").context("no home")?);
    ensure!(
        crate::policy_edit::owner_uid() != 0,
        "choose a non-root account"
    );
    install(&home, std::io::stdin().lock(), Path::new("/proc/self/exe"))
}

fn install(home: &Path, mut input: impl BufRead, source: &Path) -> Result<()> {
    let mut line = String::new();
    input.by_ref().take(16384).read_line(&mut line)?;
    ensure!(line.ends_with('\n'));
    let plan: Plan = serde_json::from_str(&line)?;
    let node = plan.machine;
    let public = plan.public_key;
    ensure!(crate::node::valid(&node) && crate::transport::valid_public_key(&public));
    let parsed = ssh_key::PublicKey::from_openssh(&public)
        .ok()
        .context("invalid public key")?;
    ensure!(parsed.to_openssh().ok().context("invalid key")? == public);
    validate(&plan.packages, plan.workboard_service)?;
    // Paths become both TOML strings and a forced OpenSSH command.
    ensure!(
        home.is_absolute()
            && home.canonicalize()? == home
            && home
                .as_os_str()
                .as_encoded_bytes()
                .iter()
                .all(|c| c.is_ascii_alphanumeric() || b"/._-".contains(c))
    );
    crate::settings::check_ancestors(&home.join("node"))?;
    let root = home.join(".soulsteads-node");
    let ssh = home.join(".ssh");
    private_dir(&root)?;
    private_dir(&ssh)?;
    let lock = File::open(&root)?;
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive)?;
    let helper = root.join("manager");
    let policy = root.join("node.toml");
    let pending = root.join("authorization.pending");
    ensure!(
        !pending.try_exists()?,
        "review interrupted authorization before retrying"
    );
    let keys = ssh.join("authorized_keys");
    let entry = format!(
        "restrict,command=\"{} node {}\" {public}",
        helper.display(),
        policy.display()
    );
    let previous = if keys.try_exists()? {
        crate::settings::read_private(&keys)?
    } else {
        String::new()
    };
    let blob = public.split_once(' ').context("invalid public key")?.1;
    ensure!(
        previous.lines().all(|line| !line.starts_with(&format!(
            "restrict,command=\"{} node {}\" ",
            helper.display(),
            policy.display()
        )) || line == entry),
        "this helper already has a different key"
    );
    let mut already = false;
    for line in previous
        .lines()
        .filter(|line| line.split_whitespace().any(|s| s == blob))
    {
        ensure!(line == entry && !already, "conflicting key");
        already = true;
    }
    let staging = root.join("archives");
    let installs = root.join("installs");
    let mut text = format!("id = \"{node}\"\n");
    private_dir(&staging)?;
    private_dir(&installs)?;
    let incoming = tempfile::tempdir_in(&root)?;
    for product in plan.packages {
        let release = asset(product)?;
        let archive = staging.join(release.asset);
        let file = incoming.path().join(release.asset);
        let mut out = File::create_new(&file)?;
        ensure!(std::io::copy(&mut input.by_ref().take(release.bytes), &mut out)? == release.bytes);
        drop(out);
        if archive.try_exists()? {
            verified(&archive, &release)?;
            verified(&file, &release)?;
        } else {
            artifact::stage(product, &file, &staging)?;
        }
        let name = serde_json::to_value(product)?;
        let name = name.as_str().context("product")?;
        #[cfg(target_os = "linux")]
        if observe_binary(product) {
            let path = installs.join(product.directory()).join(product.binary());
            text.push_str(&format!(
                "\n[[resource]]\nid = \"{name}\"\nkind = \"{name}\"\npath = \"{}\"\n",
                path.display()
            ));
        }
        let section = if product == NativeProduct::Workboard {
            if plan.workboard_service {
                text.push_str(&format!("unit = \"{WORKBOARD_UNIT}\"\nport = 7878\n"));
            }
            "workboard_ssh_install".to_owned()
        } else {
            format!("remote_install.{name}")
        };
        text.push_str(&format!(
            "\n[{section}]\ninspect = true\ninstall = true\narchive = \"{}\"\nroot = \"{}\"\n",
            archive.display(),
            installs.display()
        ));
    }
    if let Some(docker) = plan.docker {
        text.push_str(&docker.policy());
    }
    ensure!(input.fill_buf()?.is_empty());
    crate::node::policy_text_ids(&text, &node)?;
    let existing_policy = policy.try_exists()?;
    if existing_policy {
        ensure!(
            crate::settings::read_private(&policy)? == text,
            "existing policy differs"
        );
    }
    if helper.try_exists()? {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&helper)?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file()
                && meta.nlink() == 1
                && meta.mode() & 0o777 == 0o700
                && digest(&file)? == digest(&File::open(source)?)?,
            "existing helper differs"
        );
    } else {
        publish(&helper, File::open(source)?, 0o700)?;
    }
    #[cfg(target_os = "linux")]
    if plan.workboard_service {
        prepare_workboard(home, &root)?;
    }
    if !existing_policy {
        publish(&policy, text.as_bytes(), 0o600)?;
    }
    if already {
        ensure!(
            crate::settings::read_private(&keys)? == previous,
            "authorization changed"
        );
    } else {
        append_authorization(&keys, &pending, &previous, &entry, |file, record| {
            file.write(record)
        })?;
    }
    Ok(())
}

// Never replace an editor's file or truncate an uncertain write. One append
// keeps concurrent records separate. A durable marker blocks unattended retry.
fn append_authorization(
    keys: &Path,
    pending: &Path,
    previous: &str,
    entry: &str,
    append: impl FnOnce(&mut File, &[u8]) -> std::io::Result<usize>,
) -> Result<()> {
    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(keys)?;
    rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive)?;
    let original = file.metadata()?;
    let verify = |text: &str| -> Result<()> {
        let current = keys.symlink_metadata()?;
        ensure!(
            (current.dev(), current.ino()) == (original.dev(), original.ino())
                && crate::settings::read_private(keys)? == text,
            "authorization changed"
        );
        Ok(())
    };
    verify(previous)?;
    let newline = if previous.is_empty() || previous.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    let record = format!("{newline}{entry}\n");
    publish(pending, record.as_bytes(), 0o600)?;
    verify(previous)?;
    ensure!(
        append(&mut file, record.as_bytes())? == record.len(),
        "incomplete authorization"
    );
    file.sync_all()?;
    File::open(keys.parent().context("missing SSH directory")?)?.sync_all()?;
    verify(&format!("{previous}{record}"))?;
    fs::remove_file(pending)?;
    File::open(pending.parent().context("missing node directory")?)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn uncertain_append_preserves_other_edits_and_requires_review() -> Result<()> {
        for scenario in ["short", "replace", "concurrent"] {
            let temp = tempfile::tempdir()?;
            let home = temp.path().canonicalize()?;
            let keys = home.join("records");
            let pending = home.join("pending");
            let before = "# original\n";
            publish(&keys, before.as_bytes(), 0o600)?;
            let write = |file: &mut File, bytes: &[u8]| {
                if scenario == "short" {
                    return file.write(&bytes[..3]);
                }
                if scenario == "replace" {
                    fs::rename(&keys, home.join("old"))?;
                    fs::write(&keys, "# editor\n")?;
                } else {
                    OpenOptions::new()
                        .append(true)
                        .open(&keys)?
                        .write_all(b"# editor\n")?;
                }
                file.write(bytes)
            };
            assert!(append_authorization(&keys, &pending, before, "# fixture", write).is_err());
            assert_eq!(fs::read_to_string(&pending)?, "# fixture\n");
            let observed = fs::read_to_string(&keys)?;
            assert_eq!(
                observed,
                match scenario {
                    "short" => "# original\n# f",
                    "replace" => "# editor\n",
                    _ => "# original\n# editor\n# fixture\n",
                }
            );
            assert!(
                append_authorization(&keys, &pending, &observed, "# fixture", |_, _| panic!(
                    "retried"
                ))
                .is_err()
            );
            assert_eq!(fs::read_to_string(keys)?, observed);
        }
        Ok(())
    }

    fn request(packages: Vec<NativeProduct>) -> Vec<u8> {
        let key = ssh_key::PrivateKey::random(&mut rand_core::OsRng, ssh_key::Algorithm::Ed25519)
            .unwrap();
        let plan = Plan {
            machine: "east".into(),
            public_key: key.public_key().to_openssh().unwrap(),
            packages,
            workboard_service: false,
            docker: None,
        };
        let mut input = serde_json::to_vec(&plan).unwrap();
        input.push(b'\n');
        input
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn service_requires_workboard_and_preserves_owner_files() -> Result<()> {
        ensure!(validate(&[], true).is_err());
        ensure!(validate(&[NativeProduct::Gateway], true).is_err());
        validate(&[NativeProduct::Workboard], true)?;
        let temp = tempfile::tempdir()?;
        let home = temp.path().canonicalize()?;
        let root = home.join(".soulsteads-node");
        private_dir(&root)?;
        prepare_workboard(&home, &root)?;
        prepare_workboard(&home, &root)?;
        let user = home.join(".config/systemd/user");
        let unit = user.join(WORKBOARD_UNIT);
        let text = crate::settings::read_private(&unit)?;
        assert!(text.contains("ConditionFileIsExecutable="));
        assert!(text.contains("ConditionPathExists="));
        assert!(!root.join("workboard/workboard.sqlite3").exists());
        fs::write(&unit, "# custom unit")?;
        assert!(prepare_workboard(&home, &root).is_err());
        assert_eq!(fs::read_to_string(&unit)?, "# custom unit");
        fs::rename(&user, home.join("original"))?;
        symlink(home.join("original"), &user)?;
        assert!(prepare_workboard(&home, &root).is_err());
        Ok(())
    }

    #[test]
    fn docker_is_optional_and_observation_only() -> Result<()> {
        assert!(serde_json::from_str::<DockerSocket>(r#""/tmp/socket""#).is_err());
        for (choice, socket) in [
            (
                DockerSocket::Rootless,
                format!("/run/user/{}/docker.sock", crate::policy_edit::owner_uid()),
            ),
            (DockerSocket::System, "/run/docker.sock".into()),
        ] {
            let text = format!("id = \"east\"\n{}", choice.policy());
            crate::node::policy_text_ids(&text, "east")?;
            let policy: toml::Value = toml::from_str(&text)?;
            assert_eq!(policy["docker"]["socket"].as_str(), Some(socket.as_str()));
            assert_eq!(policy["docker"]["observe"].as_bool(), Some(true));
            assert!(policy["docker"].get("control").is_none());
        }
        Ok(())
    }

    #[test]
    fn retry_preserves_authorizations_and_refuses_changed_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path().canonicalize()?;
        let keys = home.join(".ssh/authorized_keys");
        private_dir(&home.join(".ssh"))?;
        publish(&keys, &b"# existing login"[..], 0o600)?;
        let helper = home.join("fixture");
        fs::write(&helper, "first")?;
        let req = request(vec![]);
        let run = || install(&home, req.as_slice(), &helper);
        run()?;
        let authorized = fs::read_to_string(&keys)?;
        assert!(authorized.starts_with("# existing login\nrestrict,command=\""));
        assert_eq!(authorized.lines().count(), 2);
        let policy = home.join(".soulsteads-node/node.toml");
        assert!(crate::node::policy_ids(&policy, "east")?.is_empty());
        assert!(!fs::read_to_string(&policy)?.contains("[docker]"));
        assert!(!home.join(".config").exists());
        run()?;
        assert!(install(&home, request(vec![]).as_slice(), &helper).is_err());
        fs::write(&helper, "different")?;
        assert!(run().is_err());
        assert_eq!(
            fs::read_to_string(home.join(".soulsteads-node/manager"))?,
            "first"
        );
        fs::write(&helper, "first")?;
        fs::write(&policy, "# owner edit\n")?;
        assert!(run().is_err());
        assert_eq!(fs::read_to_string(policy)?, "# owner edit\n");
        assert_eq!(fs::read_to_string(keys)?, authorized);
        Ok(())
    }

    #[test]
    fn incomplete_transfer_or_unsafe_path_never_authorizes() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path().canonicalize()?;
        let helper = home.join("fixture");
        fs::write(&helper, "example")?;
        let run = |req: Vec<u8>| install(&home, req.as_slice(), &helper);
        use NativeProduct::Workboard;
        assert!(run(request(vec![Workboard, Workboard])).is_err());
        assert!(run(request(vec![Workboard])).is_err());
        let keys = home.join(".ssh/authorized_keys");
        assert!(!keys.exists());
        assert!(!home.join(".soulsteads-node/node.toml").exists());
        symlink(&helper, &keys)?;
        assert!(run(request(vec![])).is_err());
        assert_eq!(fs::read_to_string(helper)?, "example");
        Ok(())
    }
}
