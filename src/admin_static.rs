//! Descriptor-based, read-only administrative static configuration admission.
//! This class is deliberately separate from private service-owner policy,
//! credential and state readers. No public system mode uses it yet.
use anyhow::{Context, Result, ensure};
use rustix::{
    fd::OwnedFd,
    fs::{AtFlags, CWD, FileType, Mode, OFlags, Stat, fstat, openat, statat},
};
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::Read,
    path::{Component, Path, PathBuf},
};

const MAX_STATIC_BYTES: u64 = 1024 * 1024;
// Linux O_PATH retains a directory identity and supports relative lookup
// with search permission only: no need to list a shared 0711 ancestor.
// Non-Linux uses the private fixture reader solely for unit qualification;
// the real administrator-owned entry point below refuses those platforms.
#[cfg(target_os = "linux")]
const DIR_ACCESS: OFlags = OFlags::PATH;
#[cfg(not(target_os = "linux"))]
const DIR_ACCESS: OFlags = OFlags::RDONLY;
const DIR_FLAGS: OFlags = DIR_ACCESS
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

/// The admitted directory is controlled by the administrator, never by the
/// unprivileged service account. Ancestors may not be group/world writable,
/// including sticky directories. There are no write operations on this type.
pub(crate) struct AdminStaticRoot {
    path: PathBuf,
    directory: OwnedFd,
    administrator: u32,
}

impl AdminStaticRoot {
    pub(crate) fn open(path: &Path) -> Result<Self> {
        ensure!(
            cfg!(target_os = "linux"),
            "administrator-owned static policy is currently supported only on Linux"
        );
        ensure!(
            crate::policy_edit::owner_uid() != 0,
            "administrative policy must be read by a non-root service account"
        );
        Self::open_owned(path, 0)
    }

    // The only production caller supplies UID 0. Same-UID synthetic tests use
    // this private method to exercise descriptor logic in unprivileged CI.
    fn open_owned(path: &Path, administrator: u32) -> Result<Self> {
        let directory = open_root(path, administrator)?;
        Ok(Self {
            path: path.to_owned(),
            directory,
            administrator,
        })
    }

    /// Resolve a relative policy file without following aliases. Retain its
    /// descriptor and revision for an explicit recheck after later decisions.
    pub(crate) fn read(&self, relative: &Path, limit: u64) -> Result<AdminStaticPolicy<'_>> {
        ensure!(
            (1..=MAX_STATIC_BYTES).contains(&limit),
            "invalid static policy size limit"
        );
        let (parent, name) = self.open_parent(relative)?;
        // Refuse known special files before opening and confirm the opened
        // descriptor is still the same admitted regular file.
        let entry = statat(&parent, &name, AtFlags::SYMLINK_NOFOLLOW)?;
        check_static_file(&entry, self.administrator, limit)?;
        let file = File::from(
            openat(
                &parent,
                &name,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .context("open administrative static policy")?,
        );
        let stat = fstat(&file)?;
        check_static_file(&stat, self.administrator, limit)?;
        ensure!(
            unchanged(&entry, &stat),
            "administrative static policy changed before opening"
        );
        let mut text = String::new();
        (&file)
            .take(limit + 1)
            .read_to_string(&mut text)
            .context("read bounded UTF-8 static policy")?;
        ensure!(
            text.len() as u64 <= limit,
            "static policy exceeds size limit"
        );
        let retained = AdminStaticPolicy {
            root: self,
            relative: relative.to_owned(),
            parent,
            file,
            stat,
            text,
        };
        retained.recheck()?;
        Ok(retained)
    }

    /// Refuse unsupported static policies, even unreadable files or dangling
    /// aliases. Only an absent leaf in the admitted root counts as absent.
    fn require_absent(&self, relative: &Path) -> Result<()> {
        let (parent, name) = self.open_parent(relative)?;
        match statat(&parent, &name, AtFlags::SYMLINK_NOFOLLOW) {
            Err(rustix::io::Errno::NOENT) => Ok(()),
            Err(error) => Err(error.into()),
            Ok(_) => anyhow::bail!("unsupported administrative policy is present"),
        }
    }

    /// Qualify local static inventory only. Return counts rather than a Fleet
    /// or node path that a caller could hand to the existing transport. The
    /// service account must already have a separate physical private state
    /// root; neither tree is changed or provisioned by this admission.
    pub(crate) fn check_offline_inventory(
        &self,
        state: &Path,
        port: u16,
    ) -> Result<(usize, usize, usize)> {
        use std::os::unix::fs::MetadataExt;

        let check_state = || -> Result<(u64, u64, u32, u32)> {
            ensure!(
                state.is_absolute()
                    && state.canonicalize()?.as_os_str() == state.as_os_str()
                    && !state.starts_with(&self.path)
                    && !self.path.starts_with(state),
                "administrative configuration and private state must use separate physical roots"
            );
            crate::owner::private_root(state)?;
            let meta = state.symlink_metadata()?;
            ensure!(
                crate::enrollment::read(state)?.is_empty(),
                "administrative offline inventory does not admit saved SSH enrollments"
            );
            Ok((meta.dev(), meta.ino(), meta.uid(), meta.mode()))
        };
        let state_identity = check_state()?;
        let check_unsupported = || -> Result<()> {
            self.require_absent(Path::new("ssh_config"))?;
            self.require_absent(Path::new("vault-providers.toml"))?;
            Ok(())
        };
        check_unsupported()?;
        let static_fleet = self.read(Path::new("fleet.toml"), MAX_STATIC_BYTES)?;
        let fleet = crate::transport::Fleet::offline_admin_inventory(static_fleet.text())?;
        ensure!(port != 0, "invalid console port");
        let console = url::Url::parse(&format!("http://127.0.0.1:{port}"))?;
        for app in &fleet.app {
            ensure!(
                app.endpoint()?.origin() != console.origin(),
                "app needs a separate origin"
            );
        }
        let mut held = Vec::new();
        let mut resources = 0;
        for (id, absolute) in &fleet.local {
            let relative = absolute
                .strip_prefix(&self.path)
                .context("local policy must be within administrative configuration")?;
            ensure!(
                self.path.join(relative).as_os_str() == absolute.as_os_str(),
                "local policy must have a normal physical path"
            );
            let policy = self.read(relative, MAX_STATIC_BYTES)?;
            let ids = crate::node::offline_admin_inventory_ids(policy.text(), id)?;
            for app in fleet.app.iter().filter(|app| app.node == *id) {
                ensure!(
                    ids.contains(&app.resource),
                    "unknown resource for local app"
                );
            }
            resources += ids.len();
            held.push(policy);
        }
        // Recheck all retained source revisions after parsing and binding
        // validation. No retained bytes, pathname, policy writer or dispatch
        // capability leaves this offline-only function.
        for policy in held {
            policy.recheck()?;
        }
        static_fleet.recheck()?;
        check_unsupported()?;
        ensure!(
            state_identity == check_state()?,
            "private state root changed"
        );
        Ok((fleet.local.len(), resources, fleet.app.len()))
    }

    fn open_parent(&self, relative: &Path) -> Result<(OwnedFd, OsString)> {
        let lexical: PathBuf = relative.components().collect();
        ensure!(
            !relative.as_os_str().is_empty()
                && !relative.is_absolute()
                && lexical.as_os_str() == relative.as_os_str()
                && relative
                    .components()
                    .all(|part| matches!(part, Component::Normal(_))),
            "static policy path must be a normal relative path within the admitted root"
        );
        let name = relative
            .file_name()
            .context("static policy needs a file name")?
            .to_owned();
        let active = open_root(&self.path, self.administrator)?;
        ensure!(
            same_directory(&fstat(&self.directory)?, &fstat(&active)?),
            "administrative configuration root changed"
        );
        let mut directory = active;
        for part in relative
            .parent()
            .context("static policy needs a parent")?
            .components()
        {
            let Component::Normal(part) = part else {
                anyhow::bail!("invalid static policy parent");
            };
            directory = open_dir(&directory, part)?;
            check_private_admin_directory(&fstat(&directory)?, self.administrator)?;
        }
        Ok((directory, name))
    }
}

/// An immutable text snapshot with a retained file descriptor. The owner
/// policy editor never accepts this type, and it exposes no writable file.
pub(crate) struct AdminStaticPolicy<'a> {
    root: &'a AdminStaticRoot,
    relative: PathBuf,
    parent: OwnedFd,
    file: File,
    stat: Stat,
    text: String,
}

impl AdminStaticPolicy<'_> {
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn recheck(&self) -> Result<()> {
        let (active, name) = self.root.open_parent(&self.relative)?;
        ensure!(
            same_directory(&fstat(&self.parent)?, &fstat(&active)?)
                && unchanged(&self.stat, &fstat(&self.file)?)
                && unchanged(
                    &self.stat,
                    &statat(&active, &name, AtFlags::SYMLINK_NOFOLLOW)?
                ),
            "administrative static policy changed"
        );
        Ok(())
    }
}

fn open_dir(parent: &OwnedFd, name: &OsStr) -> Result<OwnedFd> {
    let directory = openat(parent, name, DIR_FLAGS, Mode::empty())
        .context("administrative directory inaccessible or aliased")?;
    // O_PATH can open a directory even if that directory itself is not
    // searchable. Resolve "." relative to it to require actual kernel search
    // permission without adding directory-list access. Keep the same identity.
    let searched = openat(&directory, ".", DIR_FLAGS, Mode::empty())
        .context("administrative directory is not searchable")?;
    ensure!(
        same_directory(&fstat(&directory)?, &fstat(&searched)?),
        "administrative directory changed during admission"
    );
    Ok(directory)
}

fn open_root(path: &Path, administrator: u32) -> Result<OwnedFd> {
    let lexical: PathBuf = path.components().collect();
    ensure!(
        path.is_absolute() && path != Path::new("/") && lexical.as_os_str() == path.as_os_str(),
        "administrative configuration root must be an absolute physical directory"
    );
    let mut directory = openat(CWD, "/", DIR_FLAGS, Mode::empty())?;
    check_ancestor(&fstat(&directory)?, administrator)?;
    for component in path.components().skip(1) {
        let Component::Normal(part) = component else {
            anyhow::bail!("invalid administrative directory path");
        };
        directory = open_dir(&directory, part)?;
        check_ancestor(&fstat(&directory)?, administrator)?;
    }
    check_private_admin_directory(&fstat(&directory)?, administrator)?;
    Ok(directory)
}

fn check_ancestor(stat: &Stat, administrator: u32) -> Result<()> {
    ensure!(
        FileType::from_raw_mode(stat.st_mode) == FileType::Directory
            && (stat.st_uid == 0 || stat.st_uid == administrator)
            && stat.st_mode & 0o022 == 0,
        "administrative paths require administrator-controlled non-writable ancestors"
    );
    Ok(())
}

fn check_private_admin_directory(stat: &Stat, administrator: u32) -> Result<()> {
    check_ancestor(stat, administrator)?;
    ensure!(
        stat.st_uid == administrator && stat.st_mode & 0o007 == 0,
        "administrative configuration directories require private administrator ownership"
    );
    Ok(())
}

fn check_static_file(stat: &Stat, administrator: u32, limit: u64) -> Result<()> {
    ensure!(
        FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile
            && stat.st_uid == administrator
            && stat.st_nlink == 1
            // No execute/special bits, group write or other-user access.
            // The kernel enforces the service account's actual read access.
            && stat.st_mode & 0o7137 == 0,
        "use an administrator-owned read-only regular static policy without aliases"
    );
    ensure!(
        stat.st_size >= 0 && stat.st_size as u64 <= limit,
        "static policy exceeds size limit"
    );
    Ok(())
}

fn same_directory(a: &Stat, b: &Stat) -> bool {
    a.st_dev == b.st_dev
        && a.st_ino == b.st_ino
        && a.st_mode == b.st_mode
        && a.st_uid == b.st_uid
        && a.st_gid == b.st_gid
}

fn unchanged(a: &Stat, b: &Stat) -> bool {
    same_directory(a, b)
        && a.st_nlink == b.st_nlink
        && a.st_size == b.st_size
        && a.st_ctime == b.st_ctime
        && a.st_ctime_nsec == b.st_ctime_nsec
        && a.st_mtime == b.st_mtime
        && a.st_mtime_nsec == b.st_mtime_nsec
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{DirBuilderExt, PermissionsExt},
    };

    const POLICY: &[u8] = b"synthetic policy\n";

    fn fixture() -> Result<(tempfile::TempDir, PathBuf)> {
        // No sticky/writable ancestor exception. This temporary directory is
        // created under the test account's own physical home, then removed.
        let home = std::env::var_os("HOME").context("test HOME required")?;
        let parent = PathBuf::from(home).canonicalize()?;
        let fixture = crate::paths::private_fixture_builder()
            .prefix("manager-admin-policy-test-")
            .tempdir_in(parent)?;
        let root = fixture.path().join("config");
        fs::DirBuilder::new().mode(0o750).create(&root)?;
        Ok((fixture, root))
    }

    fn file(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
        fs::write(path, bytes)?;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
        Ok(())
    }

    fn synthetic(root: &Path) -> Result<AdminStaticRoot> {
        AdminStaticRoot::open_owned(root, crate::policy_edit::owner_uid())
    }

    #[test]
    fn static_read_is_bounded_relative_and_rechecked() -> Result<()> {
        let (_fixture, root) = fixture()?;
        let nested = root.join("nested");
        fs::DirBuilder::new().mode(0o750).create(&nested)?;
        let selected = nested.join("fleet.toml");
        file(&selected, POLICY, 0o640)?;
        let admitted = synthetic(&root)?;
        let snapshot = admitted.read(Path::new("nested/fleet.toml"), 64)?;
        assert_eq!(snapshot.text().as_bytes(), POLICY);
        snapshot.recheck()?;
        assert!(admitted.read(Path::new("nested/fleet.toml"), 1).is_err());
        assert!(
            admitted
                .read(Path::new("nested/fleet.toml"), MAX_STATIC_BYTES + 1)
                .is_err()
        );
        assert!(admitted.read(&selected, 64).is_err());
        assert!(
            admitted
                .read(Path::new("nested/../nested/fleet.toml"), 64)
                .is_err()
        );
        assert!(admitted.read(Path::new("nested//fleet.toml"), 64).is_err());
        assert!(admitted.read(Path::new("nested"), 64).is_err());
        file(&nested.join("invalid.toml"), b"\xff", 0o640)?;
        assert!(admitted.read(Path::new("nested/invalid.toml"), 64).is_err());
        let fifo = nested.join("fifo");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()?
                .success()
        );
        assert!(admitted.read(Path::new("nested/fifo"), 64).is_err());
        assert_eq!(fs::read(&selected)?, POLICY);
        let old = nested.join("old.toml");
        fs::rename(&selected, &old)?;
        file(&selected, POLICY, 0o640)?;
        assert!(snapshot.recheck().is_err());
        assert_eq!(fs::read(&old)?, POLICY);
        Ok(())
    }

    #[test]
    fn refuses_aliases_writable_directories_and_nonprivate_files() -> Result<()> {
        let (fixture, root) = fixture()?;
        let selected = root.join("policy.toml");
        file(&selected, POLICY, 0o640)?;
        let admitted = synthetic(&root)?;
        let root_alias = fixture.path().join("root-alias");
        std::os::unix::fs::symlink(&root, &root_alias)?;
        assert!(synthetic(&root_alias).is_err());
        std::os::unix::fs::symlink(&selected, root.join("symlink.toml"))?;
        assert!(admitted.read(Path::new("symlink.toml"), 64).is_err());
        fs::hard_link(&selected, root.join("alias.toml"))?;
        assert!(admitted.read(Path::new("policy.toml"), 64).is_err());
        fs::remove_file(root.join("alias.toml"))?;
        for mode in [0o660, 0o644, 0o642, 0o740] {
            fs::set_permissions(&selected, fs::Permissions::from_mode(mode))?;
            assert!(admitted.read(Path::new("policy.toml"), 64).is_err());
        }
        fs::set_permissions(&selected, fs::Permissions::from_mode(0o640))?;
        let nested = root.join("nested");
        fs::DirBuilder::new().mode(0o750).create(&nested)?;
        file(&nested.join("policy.toml"), POLICY, 0o640)?;
        std::os::unix::fs::symlink(&nested, root.join("directory-alias"))?;
        assert!(
            admitted
                .read(Path::new("directory-alias/policy.toml"), 64)
                .is_err()
        );
        fs::set_permissions(&nested, fs::Permissions::from_mode(0o770))?;
        assert!(admitted.read(Path::new("nested/policy.toml"), 64).is_err());
        fs::set_permissions(&nested, fs::Permissions::from_mode(0o750))?;
        fs::set_permissions(fixture.path(), fs::Permissions::from_mode(0o1777))?;
        assert!(synthetic(&root).is_err());
        assert!(admitted.read(Path::new("policy.toml"), 64).is_err());
        fs::set_permissions(fixture.path(), fs::Permissions::from_mode(0o700))?;
        let moved = fixture.path().join("moved");
        let snapshot = admitted.read(Path::new("policy.toml"), 64)?;
        fs::rename(&root, &moved)?;
        fs::DirBuilder::new().mode(0o750).create(&root)?;
        file(&root.join("policy.toml"), POLICY, 0o640)?;
        assert!(snapshot.recheck().is_err());
        fs::set_permissions(&root, fs::Permissions::from_mode(0o770))?;
        assert!(synthetic(&root).is_err());
        if crate::policy_edit::owner_uid() != 0 {
            assert!(AdminStaticRoot::open(&moved).is_err());
        }
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn search_only_ancestor_does_not_require_directory_listing() -> Result<()> {
        let (fixture, root) = fixture()?;
        file(&root.join("policy.toml"), POLICY, 0o640)?;
        fs::set_permissions(fixture.path(), fs::Permissions::from_mode(0o100))?;
        let result = (|| -> Result<()> {
            if crate::policy_edit::owner_uid() != 0 {
                assert!(fs::read_dir(fixture.path()).is_err());
            }
            let admitted = synthetic(&root)?;
            assert_eq!(
                admitted
                    .read(Path::new("policy.toml"), 64)?
                    .text()
                    .as_bytes(),
                POLICY
            );
            if crate::policy_edit::owner_uid() != 0 {
                fs::set_permissions(fixture.path(), fs::Permissions::from_mode(0o600))?;
                assert!(synthetic(&root).is_err());
                assert!(admitted.read(Path::new("policy.toml"), 64).is_err());
            }
            Ok(())
        })();
        // Restore only the synthetic fixture so TempDir can perform cleanup.
        fs::set_permissions(fixture.path(), fs::Permissions::from_mode(0o700))?;
        result
    }

    fn fleet_text(node: &Path) -> String {
        format!(
            "[[machine]]\nid='local'\nlocal='{}'\n[[app]]\nnode='local'\nresource='board'\nname='Workboard'\nurl='http://127.0.0.1:8123/'\n",
            node.display()
        )
    }

    const LOCAL_NODE: &[u8] =
        b"id='local'\n[[resource]]\nid='board'\nkind='workboard'\nport=8123\n";

    #[test]
    fn offline_inventory_admits_only_static_local_scope_without_state_writes() -> Result<()> {
        let (fixture, root) = fixture()?;
        let state = fixture.path().join("state");
        fs::DirBuilder::new().mode(0o700).create(&state)?;
        let local = root.join("node.toml");
        let fleet = fleet_text(&local);
        file(&local, LOCAL_NODE, 0o640)?;
        file(&root.join("fleet.toml"), fleet.as_bytes(), 0o640)?;
        let admitted = synthetic(&root)?;

        assert_eq!(admitted.check_offline_inventory(&state, 7810)?, (1, 1, 1));
        assert!(admitted.check_offline_inventory(&state, 8123).is_err());
        assert!(admitted.check_offline_inventory(&root, 7810).is_err());
        assert!(
            admitted
                .check_offline_inventory(&fixture.path().join("missing"), 7810)
                .is_err()
        );
        let alias = fixture.path().join("state-alias");
        std::os::unix::fs::symlink(&state, &alias)?;
        assert!(admitted.check_offline_inventory(&alias, 7810).is_err());
        fs::set_permissions(&state, fs::Permissions::from_mode(0o750))?;
        assert!(admitted.check_offline_inventory(&state, 7810).is_err());
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700))?;

        // Unsupported files, even a broken alias or an empty provider policy,
        // cannot turn into an implicit fallback or a live transport.
        for name in ["ssh_config", "vault-providers.toml"] {
            file(&root.join(name), b"", 0o640)?;
            assert!(admitted.check_offline_inventory(&state, 7810).is_err());
            fs::remove_file(root.join(name))?;
            std::os::unix::fs::symlink("nonexistent", root.join(name))?;
            assert!(admitted.check_offline_inventory(&state, 7810).is_err());
            fs::remove_file(root.join(name))?;
        }
        let enrolled = state.join("enrolled-machines.json");
        file(&enrolled, br#"[{"id":"remote","target":{"host":"fixture.invalid","port":22,"user":"fixture","host_key":"synthetic"}}]"#, 0o600)?;
        assert!(admitted.check_offline_inventory(&state, 7810).is_err());
        fs::remove_file(&enrolled)?;

        file(&state.join("node.toml"), LOCAL_NODE, 0o600)?;
        file(
            &root.join("fleet.toml"),
            fleet_text(&state.join("node.toml")).as_bytes(),
            0o640,
        )?;
        assert!(admitted.check_offline_inventory(&state, 7810).is_err());
        file(
            &root.join("fleet.toml"),
            b"[[machine]]\nid='remote'\nssh='fixture'\n",
            0o640,
        )?;
        assert!(admitted.check_offline_inventory(&state, 7810).is_err());
        file(
            &root.join("fleet.toml"),
            fleet
                .replace("resource='board'", "resource='unknown'")
                .as_bytes(),
            0o640,
        )?;
        assert!(admitted.check_offline_inventory(&state, 7810).is_err());
        file(&root.join("fleet.toml"), fleet.as_bytes(), 0o640)?;
        let mut effect = LOCAL_NODE.to_vec();
        effect.extend_from_slice(b"unit='workboard.service'\ncontrol=true\n");
        file(&local, &effect, 0o640)?;
        assert!(admitted.check_offline_inventory(&state, 7810).is_err());
        fs::remove_file(&local)?;
        std::os::unix::fs::symlink(state.join("node.toml"), &local)?;
        assert!(admitted.check_offline_inventory(&state, 7810).is_err());
        fs::remove_file(&local)?;
        assert!(admitted.check_offline_inventory(&state, 7810).is_err());
        file(&local, LOCAL_NODE, 0o640)?;
        assert_eq!(admitted.check_offline_inventory(&state, 7810)?, (1, 1, 1));

        assert_eq!(fs::read(&local)?, LOCAL_NODE);
        assert_eq!(fs::read_to_string(root.join("fleet.toml"))?, fleet);
        assert_eq!(fs::read(state.join("node.toml"))?, LOCAL_NODE);
        assert_eq!(fs::read_dir(state)?.count(), 1);
        Ok(())
    }

    #[test]
    #[ignore = "requires disposable administrator-owned offline inventory assembled by hosted Linux CI"]
    fn real_root_owned_offline_inventory() -> Result<()> {
        let root = PathBuf::from(
            std::env::var_os("MANAGER_ADMIN_OFFLINE_FIXTURE").context("fixture required")?,
        );
        let state = root.join("state");
        let positive = root.join("local");
        let admitted = AdminStaticRoot::open(&positive)?;
        assert!(fs::read_dir(&root).is_err());
        assert_eq!(admitted.check_offline_inventory(&state, 7810)?, (1, 1, 1));
        assert!(admitted.check_offline_inventory(&positive, 7810).is_err());
        assert!(admitted.check_offline_inventory(&state, 8123).is_err());
        for negative in ["provider", "ssh", "control", "alias", "wrong-root"] {
            let admin = AdminStaticRoot::open(&root.join(negative))?;
            assert!(
                admin.check_offline_inventory(&state, 7810).is_err(),
                "admitted {negative}"
            );
        }
        assert!(
            fs::OpenOptions::new()
                .write(true)
                .open(positive.join("fleet.toml"))
                .is_err()
        );
        assert!(
            fs::OpenOptions::new()
                .write(true)
                .open(positive.join("node.toml"))
                .is_err()
        );
        assert_eq!(fs::read(positive.join("node.toml"))?, LOCAL_NODE);
        assert_eq!(fs::read_dir(&state)?.count(), 1);
        assert_eq!(fs::read(state.join("node.toml"))?, LOCAL_NODE);
        Ok(())
    }

    #[test]
    #[ignore = "requires disposable administrator-owned fixture assembled by hosted Linux CI"]
    fn real_root_owned_policy_is_read_only_for_service_account() -> Result<()> {
        let root = PathBuf::from(
            std::env::var_os("MANAGER_ADMIN_POLICY_FIXTURE").context("fixture required")?,
        );
        let shared = root.parent().context("shared fixture ancestor required")?;
        assert!(
            fs::read_dir(shared).is_err(),
            "shared ancestor unexpectedly listable"
        );
        let admitted = AdminStaticRoot::open(&root)?;
        assert!(AdminStaticRoot::open(&shared.join("blocked")).is_err());
        assert!(AdminStaticRoot::open(&shared.join("blocked/manager")).is_err());
        let policy = admitted.read(Path::new("policy.toml"), 64)?;
        assert_eq!(policy.text().as_bytes(), POLICY);
        policy.recheck()?;
        assert!(
            fs::OpenOptions::new()
                .write(true)
                .open(root.join("policy.toml"))
                .is_err()
        );
        for name in [
            "writable.toml",
            "public.toml",
            "foreign.toml",
            "symlink.toml",
            "linked.toml",
            "directory-alias/policy.toml",
            "writable-dir/policy.toml",
        ] {
            assert!(
                admitted.read(Path::new(name), 64).is_err(),
                "admitted {name}"
            );
        }
        assert_eq!(
            admitted
                .read(Path::new("nested/policy.toml"), 64)?
                .text()
                .as_bytes(),
            POLICY
        );
        assert_eq!(fs::read(root.join("policy.toml"))?, POLICY);
        Ok(())
    }
}
