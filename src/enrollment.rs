use crate::{node::valid, transport::SshTarget};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, OpenOptions},
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

const FILE: &str = "enrolled-machines.json";
const MAX_BYTES: u64 = 512 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Enrollment {
    pub id: String,
    #[serde(default)]
    pub group: String,
    pub target: SshTarget,
}

impl Enrollment {
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            valid(&self.id) && (self.group.is_empty() || valid(&self.group)) && self.target.valid(),
            "invalid machine ID, group or pinned SSH target"
        );
        #[cfg(feature = "vault")]
        ensure!(
            self.target.parsed_host_fingerprint().is_some(),
            "invalid host public key"
        );
        Ok(())
    }

    #[cfg(feature = "vault")]
    pub(crate) fn normalize(&mut self) {
        self.target.host = SshTarget::canonical_host(&self.target.host);
    }
}

fn require_private_file(file: &File) -> Result<()> {
    let meta = file.metadata()?;
    // SAFETY: geteuid takes no arguments.
    let owner = unsafe { libc::geteuid() };
    ensure!(
        meta.is_file()
            && meta.uid() == owner
            && meta.mode() & 0o077 == 0
            && meta.nlink() == 1
            && meta.len() <= MAX_BYTES,
        "machine enrollment file must be private and bounded"
    );
    Ok(())
}

pub(crate) fn read(root: &Path) -> Result<Vec<Enrollment>> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(root.join(FILE))
    {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        result => result?,
    };
    require_private_file(&file)?;
    let entries: Vec<Enrollment> = serde_json::from_reader(file.take(MAX_BYTES + 1))?;
    ensure!(entries.len() <= 64, "too many saved machine enrollments");
    Ok(entries)
}

#[cfg(feature = "vault")]
pub(crate) fn save(paths: &crate::paths::ManagerPaths, entry: Enrollment) -> Result<bool> {
    let root = paths.state();
    // Separate from hand-edited fleet.toml. Hold one file lock across the read,
    // duplicate check, and replacement, including concurrent Manager instances.
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(root.join(".machine-enrollment.lock"))?;
    require_private_file(&lock)?;
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive)?;
    let mut fleet = crate::transport::Fleet::load(paths)?;
    if fleet.add_enrollment(&entry).is_err() {
        return Ok(false);
    }
    let mut entries = read(root)?;
    entries.push(entry);
    let temp = tempfile::NamedTempFile::new_in(root)?;
    serde_json::to_writer(temp.as_file(), &entries)?;
    temp.as_file().sync_all()?;
    temp.persist(root.join(FILE))?;
    File::open(root)?.sync_all()?;
    Ok(true)
}

#[cfg(all(test, feature = "vault"))]
mod tests {
    use super::*;
    use crate::{paths::ManagerPaths, transport::Fleet};
    use std::fs;
    const HOST_KEY: &str =
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

    fn entry(id: &str, host: &str) -> Enrollment {
        let mut entry = Enrollment {
            id: id.into(),
            group: "test".into(),
            target: SshTarget {
                host: host.into(),
                port: 22,
                user: "manager".into(),
                host_key: HOST_KEY.into(),
            },
        };
        entry.normalize();
        entry
    }

    #[test]
    fn enrollment_is_additive_and_always_uses_the_pinned_vault_transport() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let source = "[[machine]]\nid = \"local\"\nlocal = \"/private/node.toml\"\n";
        fs::write(root.join("fleet.toml"), source)?;
        assert!(save(
            &ManagerPaths::user(root),
            entry("lab", "Lab.Example.com")
        )?);
        assert!(!save(
            &ManagerPaths::user(root),
            entry("other", "lab.example.com")
        )?);
        assert!(!save(
            &ManagerPaths::user(root),
            entry("lab", "other.example.com")
        )?);
        assert_eq!(fs::read_to_string(root.join("fleet.toml"))?, source);
        let fleet = Fleet::load(&ManagerPaths::user(root))?;
        let lab = &fleet.machine[1];
        assert_eq!(lab.hostname.as_deref(), Some("lab.example.com"));
        assert_eq!(lab.vault_ssh.as_ref().unwrap().host_key, HOST_KEY);
        assert!(lab.local.is_none());
        let stored = fs::read_to_string(root.join(FILE))?;
        assert!(!stored.contains("private_key"));
        assert!(!stored.contains("credential"));
        Ok(())
    }

    #[test]
    fn enrolled_destination_matches_legacy_dns_and_ipv6_without_rewriting() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let mut source = String::new();
        for (id, host) in [("dns", "Lab.Example.com"), ("v6", "2001:0DB8:0:0::1")] {
            source.push_str(&format!(
                "[[machine]]\nid = \"{id}\"\nssh = \"{id}\"\n[machine.vault_ssh]\nhost = \"{host}\"\nport = 22\nuser = \"manager\"\nhost_key = \"{HOST_KEY}\"\n"
            ));
        }
        fs::write(root.join("fleet.toml"), &source)?;
        let fleet = Fleet::load(&ManagerPaths::user(root))?;
        let targets = &fleet.machine;
        let dns = targets[0].vault_ssh.as_ref().unwrap();
        let ipv6 = targets[1].vault_ssh.as_ref().unwrap();
        assert!(!save(
            &ManagerPaths::user(root),
            entry("dup-dns", "lab.example.com")
        )?);
        assert!(!save(
            &ManagerPaths::user(root),
            entry("dup-v6", "2001:db8::1")
        )?);
        assert!(!root.join(FILE).exists());
        let mut different_port = entry("other-port", "lab.example.com");
        different_port.target.port = 2222;
        assert!(save(&ManagerPaths::user(root), different_port)?);
        let updated = Fleet::load(&ManagerPaths::user(root))?;
        let updated_dns = updated.machine[0].vault_ssh.as_ref().unwrap();
        let updated_ipv6 = updated.machine[1].vault_ssh.as_ref().unwrap();
        assert_eq!(updated_dns.host, "Lab.Example.com");
        assert_eq!(updated_ipv6.host, "2001:0DB8:0:0::1");
        assert_eq!(updated_dns.digest("dns"), dns.digest("dns"));
        assert_eq!(updated_ipv6.digest("v6"), ipv6.digest("v6"));
        assert_eq!(fs::read_to_string(root.join("fleet.toml"))?, source);
        Ok(())
    }

    #[test]
    fn split_roots_reload_config_and_persist_only_private_state() -> Result<()> {
        let (_dir, paths) = crate::paths::split_fixture()?;
        let config = paths.config();
        let state = paths.state();
        let source = "[[machine]]\nid = \"local\"\nlocal = \"/private/node.toml\"\n";
        fs::write(config.join("fleet.toml"), source)?;
        fs::write(state.join("fleet.toml"), "wrong root")?;
        fs::write(config.join(FILE), "not enrollment state")?;
        assert!(save(&paths, entry("lab", "Lab.Example.com"))?);
        assert!(!save(&paths, entry("other", "lab.example.com"))?);
        assert!(!save(&paths, entry("lab", "other.example.com"))?);
        assert!(state.join(".machine-enrollment.lock").is_file());
        assert!(!config.join(".machine-enrollment.lock").exists());
        assert_eq!(
            fs::read_to_string(config.join(FILE))?,
            "not enrollment state"
        );
        let enrolled = Fleet::load(&paths)?;
        assert_eq!(enrolled.machine[1].id, "lab");
        let before = fs::read(state.join(FILE))?;
        fs::write(
            config.join("fleet.toml"),
            format!("{source}[[machine]]\nid=\"lab\"\nlocal=\"/private/second.toml\"\n"),
        )?;
        assert!(save(&paths, entry("other", "other.example.com")).is_err());
        assert_eq!(fs::read(state.join(FILE))?, before);
        fs::write(config.join("fleet.toml"), source)?;
        assert_eq!(Fleet::load(&paths)?.machine.len(), 2);
        assert_eq!(fs::read_to_string(state.join("fleet.toml"))?, "wrong root");
        fs::remove_file(config.join("fleet.toml"))?;
        assert!(Fleet::load(&paths).is_err());
        assert_eq!(fs::read(state.join(FILE))?, before);
        Ok(())
    }

    #[test]
    fn stored_host_key_requires_complete_ssh_structure_and_matching_type() {
        use base64::{Engine, engine::general_purpose::STANDARD};

        let mut fixture = entry("lab", "lab.example.com");
        assert!(fixture.validate().is_ok());
        // Matches OpenSSH's fingerprint for this valid fixture.
        assert_eq!(
            fixture.target.parsed_host_fingerprint().as_deref(),
            Some("SHA256:kmYcvdi2GkPeWxB6XLjrZB8JHsy2Hm8luHMFp9GMvqk")
        );
        let (_, original) = HOST_KEY.split_once(' ').unwrap();
        let raw = STANDARD.decode(original).unwrap();
        fixture.target.host_key = format!("ssh-rsa {original}");
        assert!(fixture.validate().is_err());
        fixture.target.host_key = format!("ssh-ed25519 {}", STANDARD.encode(&raw[..raw.len() - 1]));
        assert!(fixture.validate().is_err());
        fixture.target.host_key =
            format!("ssh-ed25519 {}", STANDARD.encode([raw, vec![0]].concat()));
        assert!(fixture.validate().is_err());
        fixture.target.host_key = format!("ssh-ed25519 {}", "A".repeat(64));
        assert!(fixture.validate().is_err());
    }

    #[test]
    fn manual_legacy_pin_does_not_disable_other_management() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let pin = format!("ssh-ed25519 {}", "A".repeat(64));
        let source = format!(
            r#"[[machine]]
id = "legacy"
ssh = "legacy"
[machine.vault_ssh]
host = "legacy.example"
port = 22
user = "manager"
host_key = "{pin}"
"#
        );
        fs::write(root.join("fleet.toml"), &source)?;
        let fleet = Fleet::load(&ManagerPaths::user(root))?;
        let target = fleet.machine[0].vault_ssh.as_ref().unwrap();
        assert_eq!(target.host_key, pin);
        assert!(target.parsed_host_fingerprint().is_none());
        assert!(target.host_fingerprint().is_some());
        assert!(save(
            &ManagerPaths::user(root),
            entry("lab", "lab.example.com")
        )?);
        assert_eq!(fs::read_to_string(root.join("fleet.toml"))?, source);
        Ok(())
    }

    #[test]
    fn invalid_or_untrusted_config_is_rejected() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        assert!(entry("x", "ssh://a").validate().is_err());
        assert!(entry("x", "2001:0DB8::1").validate().is_ok());
        assert_eq!(entry("x", "2001:0DB8::1").target.host, "2001:db8::1");
        let mut bad = entry("x", "a.example");
        // A synthetic envelope marker with no key body must also be rejected.
        bad.target.host_key = format!("-----BEGIN {}-----", "OPENSSH PRIVATE KEY");
        assert!(bad.validate().is_err());
        std::os::unix::fs::symlink("missing", root.join(FILE))?;
        assert!(read(root).is_err());
        Ok(())
    }
}
