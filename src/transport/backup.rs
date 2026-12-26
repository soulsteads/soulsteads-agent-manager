use super::{
    Machine, ManagerPaths, Request, SshRefusal, SshTarget, exchange_child, spawn_exchange, valid,
};
use crate::{
    policy_edit::{OwnerFile, owner_uid},
    skillstore_backup::{Call, Reply, Response, framed_hash},
    vault::Access,
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashMap,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::process::Command;

const BUDGET: Duration = Duration::from_secs(59);

pub(crate) struct Route {
    pub(crate) revision: String,
    plain: Option<PlainSsh>,
}

struct PlainSsh {
    target: SshTarget,
    identity: PathBuf,
}

#[derive(Debug)]
pub(crate) struct NotDispatched;

impl std::fmt::Display for NotDispatched {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("backup node unavailable before dispatch")
    }
}

impl std::error::Error for NotDispatched {}

impl Machine {
    pub(crate) fn backup_route(&self, paths: &ManagerPaths, access: Access<'_>) -> Result<Route> {
        if let Some(file) = &self.local {
            let parent = OwnerFile::new(file)?.parent_revision()?;
            let path = file.to_str().context("invalid local policy path")?;
            return Ok(Route {
                revision: framed_hash("manager-skillstore-local-v1", &[&self.id, path, &parent]),
                plain: None,
            });
        }
        self.admit_effect(access)?;
        #[cfg(feature = "vault")]
        if let Some(target) = &self.vault_ssh {
            return Ok(Route {
                revision: framed_hash(
                    "manager-skillstore-vault-ssh-v1",
                    &[&target.digest(&self.id)],
                ),
                plain: None,
            });
        }
        let alias = self.ssh.as_deref().context("missing SSH alias")?;
        let plain = PlainSsh::from_owner_config(paths.config(), alias)?;
        let target = &plain.target;
        let revision = framed_hash(
            "manager-skillstore-ssh-v1",
            &[
                &self.id,
                alias,
                &target.host,
                &target.user,
                &target.port.to_string(),
                &target.host_key,
                plain
                    .identity
                    .to_str()
                    .context("invalid SSH identity path")?,
            ],
        );
        Ok(Route {
            revision,
            plain: Some(plain),
        })
    }

    pub(crate) async fn backup_call(
        &self,
        paths: &ManagerPaths,
        access: Access<'_>,
        route: &Route,
        call: Call,
    ) -> Result<Response> {
        let current = self.backup_route(paths, access).map_err(|error| {
            if error.is::<SshRefusal>() {
                error
            } else {
                NotDispatched.into()
            }
        })?;
        ensure!(route.revision == current.revision, NotDispatched);
        let req = Request::SkillstoreBackup {
            node: self.id.clone(),
            request: call.clone(),
        };
        let bytes = if let Some(plain) = current.plain {
            plain.exchange(paths.state(), &self.id, req).await?
        } else {
            #[cfg(feature = "vault")]
            if let Some(target) = &self.vault_ssh {
                let bytes = crate::vault::ssh_exchange(
                    paths.state(),
                    access,
                    &self.id,
                    target,
                    req,
                    BUDGET,
                )
                .await?;
                return self.check_backup_reply(&bytes, &call);
            }
            let file = self.local.as_ref().ok_or(NotDispatched)?;
            let binary = std::env::current_exe().map_err(|_| NotDispatched)?;
            let mut command = Command::new(binary);
            command.arg("node").arg(file);
            guard_backup_child(&mut command);
            exchange_child(
                spawn_exchange(&mut command).map_err(|_| NotDispatched)?,
                req,
                BUDGET,
            )
            .await?
        };
        self.check_backup_reply(&bytes, &call)
    }

    fn check_backup_reply(&self, bytes: &[u8], call: &Call) -> Result<Response> {
        let reply: Reply = serde_json::from_slice(bytes)?;
        ensure!(
            reply.validate(&self.id, call),
            "invalid Skillstore backup helper reply"
        );
        Ok(reply.response)
    }
}

impl PlainSsh {
    fn from_owner_config(root: &Path, alias: &str) -> Result<Self> {
        let config = OwnerFile::new(&root.join("ssh_config"))?.read_text(64 * 1024)?;
        let mut fields = ssh_fields(&config, alias)?;
        let host = fields.remove("hostname").context("SSH host required")?;
        let user = fields.remove("user").context("SSH user required")?;
        let port = fields.remove("port").map_or(Ok(22), |p| p.parse::<u16>())?;
        let identity = PathBuf::from(
            fields
                .remove("identityfile")
                .context("SSH identity required")?,
        );
        let identity_file = OwnerFile::new(&identity)?.read_only()?.metadata()?;
        ensure!(
            identity_file.is_file()
                && identity_file.uid() == owner_uid()
                && identity_file.nlink() == 1
                && identity_file.mode() & 0o077 == 0,
            "unsafe SSH identity"
        );
        let hosts = fields
            .remove("userknownhostsfile")
            .context("SSH host pin required")?;
        let hosts = OwnerFile::new(Path::new(&hosts))?.read_text(64 * 1024)?;
        let host_key = exact_pin(&hosts, &host, port)?;
        let target = SshTarget {
            host,
            port,
            user,
            host_key,
        };
        ensure!(
            target.valid()
                && fields.iter().all(|(key, value)| match key.as_str() {
                    "batchmode" | "stricthostkeychecking" | "identitiesonly" => value == "yes",
                    "verifyhostkeydns" => value == "no",
                    "globalknownhostsfile" | "identityagent" => value == "none",
                    "connecttimeout" => value == "5",
                    _ => false,
                }),
            "unsupported SSH backup configuration"
        );
        Ok(Self { target, identity })
    }

    async fn exchange(&self, root: &Path, node: &str, request: Request) -> Result<Vec<u8>> {
        let mut command = Command::new("/usr/bin/ssh");
        command
            .env_clear()
            .env("LANG", "C")
            .args([
                "-F",
                "/dev/null",
                "-T",
                "-oBatchMode=yes",
                "-oForwardAgent=no",
                "-oForwardX11=no",
                "-oClearAllForwardings=yes",
                "-oStrictHostKeyChecking=yes",
                "-oUpdateHostKeys=no",
                "-oConnectTimeout=5",
                "-oControlPath=none",
                "-oIdentitiesOnly=yes",
                "-oIdentityAgent=none",
                "-oGlobalKnownHostsFile=none",
                "-oPreferredAuthentications=publickey",
                "-oVerifyHostKeyDNS=no",
                "-oCanonicalizeHostname=no",
            ])
            .arg(format!("-oHostKeyAlias={node}"))
            .arg("-i")
            .arg(&self.identity)
            .arg("-l")
            .arg(&self.target.user)
            .arg("-p")
            .arg(self.target.port.to_string());

        let entry = format!("{node} {}\n", self.target.host_key);
        #[cfg(target_os = "linux")]
        let _pin = {
            use std::{io::Write, os::fd::AsRawFd};
            let mut file = tempfile::tempfile_in(root).map_err(|_| NotDispatched)?;
            file.write_all(entry.as_bytes())
                .map_err(|_| NotDispatched)?;
            command.arg(format!(
                "-oUserKnownHostsFile=/proc/{}/fd/{}",
                std::process::id(),
                file.as_raw_fd()
            ));
            file
        };
        #[cfg(not(target_os = "linux"))]
        let _pin = {
            let dir = tempfile::Builder::new()
                .prefix(".backup-ssh-")
                .tempdir_in(root)
                .map_err(|_| NotDispatched)?;
            std::fs::write(dir.path().join("known-hosts"), entry).map_err(|_| NotDispatched)?;
            command
                .current_dir(dir.path())
                .arg("-oUserKnownHostsFile=./known-hosts");
            dir
        };
        command
            .arg("--")
            .arg(&self.target.host)
            .arg("soulsteads-manager-node");
        guard_backup_child(&mut command);
        exchange_child(
            spawn_exchange(&mut command).map_err(|_| NotDispatched)?,
            request,
            BUDGET,
        )
        .await
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn guard_backup_child(command: &mut Command) {
    let parent = std::process::id() as libc::pid_t;
    // SAFETY: use only async-signal-safe syscalls before replacing the process image.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(
                libc::PR_SET_PDEATHSIG,
                libc::SIGKILL as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
                0 as libc::c_ulong,
            ) == -1
                || libc::getppid() != parent
            {
                return Err(std::io::Error::from_raw_os_error(libc::ECHILD));
            }
            Ok(())
        });
    }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn guard_backup_child(_: &mut Command) {}

fn ssh_fields(config: &str, alias: &str) -> Result<HashMap<String, String>> {
    let mut selected = false;
    let mut matched = false;
    let mut host_seen = false;
    let mut fields = HashMap::new();
    for line in config.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, raw) = line
            .split_once(char::is_whitespace)
            .context("unsupported SSH field")?;
        let key = key.to_ascii_lowercase();
        let raw = raw.trim();
        ensure!(
            !matches!(key.as_str(), "match" | "include"),
            "dynamic SSH configuration unsupported"
        );
        if key == "host" {
            ensure!(
                valid(raw) && !raw.starts_with('-'),
                "require exact SSH Host stanzas"
            );
            host_seen = true;
            selected = raw.eq_ignore_ascii_case(alias);
            if selected {
                ensure!(!matched, "ambiguous SSH alias");
                matched = true;
            }
            continue;
        }
        ensure!(host_seen, "global SSH configuration unsupported");
        if !selected {
            continue;
        }
        let value = if let Some(rest) = raw.strip_prefix('"') {
            rest.strip_suffix('"').context("invalid SSH path quote")?
        } else {
            ensure!(!raw.chars().any(char::is_whitespace), "ambiguous SSH value");
            raw
        };
        ensure!(
            !value.is_empty()
                && !value.contains(['%', '~', '$', '\\', '"'])
                && !value.chars().any(char::is_control)
                && fields.insert(key, value.to_owned()).is_none(),
            "ambiguous SSH field"
        );
    }
    ensure!(matched, "SSH alias unavailable");
    Ok(fields)
}

fn exact_pin(hosts: &str, host: &str, port: u16) -> Result<String> {
    ensure!(
        !hosts.lines().any(|line| line.trim_start().starts_with('@')),
        "marked SSH host keys require owner review"
    );
    let canonical = if port == 22 {
        host.to_owned()
    } else {
        format!("[{host}]:{port}")
    };
    let mut pins = hosts.lines().filter_map(|line| {
        let mut words = line.split_whitespace();
        if !words.next()?.split(',').any(|entry| entry == canonical) {
            return None;
        }
        let (kind, body) = (words.next()?, words.next()?);
        Some(format!("{kind} {body}"))
    });
    let pin = pins.next().context("require exact verified SSH host key")?;
    ensure!(pins.next().is_none(), "ambiguous SSH host keys");
    Ok(pin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_route_reads_config_not_state_without_dispatch() -> Result<()> {
        let (_dir, paths) = crate::paths::split_fixture()?;
        let config = paths.config();
        let state = paths.state();
        let identity = state.join("identity");
        let known = config.join("known_hosts");
        crate::paths::private_fixture_file(&identity, b"synthetic fixture identity")?;
        crate::paths::private_fixture_file(
            &known,
            b"127.0.0.1 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\n",
        )?;
        let ssh = format!(
            "Host alpha\n HostName 127.0.0.1\n User fixture\n IdentityFile {}\n UserKnownHostsFile {}\n",
            identity.display(),
            known.display()
        );
        crate::paths::private_fixture_file(&config.join("ssh_config"), ssh.as_bytes())?;
        std::fs::write(state.join("ssh_config"), "not config")?;
        let machine = Machine {
            id: "alpha".into(),
            hostname: None,
            local: None,
            ssh: Some("alpha".into()),
            group: String::new(),
            vault_ssh: None,
        };
        let vault = crate::vault::Vault::configured(&paths)?;
        let route = machine.backup_route(&paths, Access::new(&vault, None))?;
        assert_eq!(route.plain.unwrap().identity, identity);
        assert_eq!(
            std::fs::read_to_string(state.join("ssh_config"))?,
            "not config"
        );
        std::fs::remove_file(config.join("ssh_config"))?;
        std::fs::remove_file(state.join("ssh_config"))?;
        crate::paths::private_fixture_file(&state.join("ssh_config"), ssh.as_bytes())?;
        assert!(
            machine
                .backup_route(&paths, Access::new(&vault, None))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn only_static_exact_host_can_be_used_for_backup() {
        let expected = "Host alpha\n  HostName 127.0.0.1\n  User user\n";
        assert_eq!(ssh_fields(expected, "alpha").unwrap()["user"], "user");
        for config in [
            "Host *\n  User user\n",
            "Include config\nHost alpha\n  User user\n",
            "Host alpha\n HostName 127.0.0.1\n Match exec bad\n",
            "Host alpha\n User user\n Host alpha\n User other\n",
            "Host alpha\n IdentityFile \"/some/%h/path\"\n",
        ] {
            assert!(ssh_fields(config, "alpha").is_err(), "{config}");
        }
    }
}
