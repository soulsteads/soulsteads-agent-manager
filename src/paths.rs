//! Internal configuration and private-state addresses.
//!
//! The public CLI still selects one explicit user root. A separate, admin-owned
//! configuration admission policy is required before exposing system scope.
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub(crate) struct ManagerPaths {
    config: PathBuf,
    state: PathBuf,
}

impl ManagerPaths {
    pub(crate) fn user(root: &Path) -> Self {
        Self {
            config: root.to_owned(),
            state: root.to_owned(),
        }
    }

    pub(crate) fn config(&self) -> &Path {
        &self.config
    }

    pub(crate) fn state(&self) -> &Path {
        &self.state
    }

    /// Internal tests can exercise distinct owner-private directories without
    /// pretending to qualify root-owned administrative system configuration.
    #[cfg(test)]
    pub(crate) fn separate_fixture(config: &Path, state: &Path) -> anyhow::Result<Self> {
        use anyhow::ensure;
        for path in [config, state] {
            ensure!(
                path.is_absolute() && path.canonicalize()? == path,
                "fixture requires an absolute physical root"
            );
            crate::owner::private_root(path)?;
        }
        ensure!(
            !config.starts_with(state) && !state.starts_with(config),
            "fixture roots must be distinct and non-nested"
        );
        Ok(Self {
            config: config.to_owned(),
            state: state.to_owned(),
        })
    }
}

// Policy checks inspect ancestors. Create the fixture root privately even
// when the developer's umask allows group writes.
#[cfg(test)]
pub(crate) fn private_fixture_builder() -> tempfile::Builder<'static, 'static> {
    use std::os::unix::fs::PermissionsExt;
    let mut builder = tempfile::Builder::new();
    builder.permissions(std::fs::Permissions::from_mode(0o700));
    builder
}

#[cfg(test)]
pub(crate) fn split_fixture() -> anyhow::Result<(tempfile::TempDir, ManagerPaths)> {
    use std::os::unix::fs::DirBuilderExt;
    let dir = private_fixture_builder().tempdir()?;
    let parent = dir.path().canonicalize()?;
    let config = parent.join("config");
    let state = parent.join("state");
    for root in [&config, &state] {
        std::fs::DirBuilder::new().mode(0o700).create(root)?;
    }
    let paths = ManagerPaths::separate_fixture(&config, &state)?;
    Ok((dir, paths))
}

#[cfg(test)]
pub(crate) fn private_fixture_file(path: &Path, contents: &[u8]) -> anyhow::Result<()> {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?
        .write_all(contents)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    #[test]
    fn split_fixture_has_an_owner_only_parent() -> anyhow::Result<()> {
        let (root, _) = split_fixture()?;
        let mode = std::fs::metadata(root.path())?.permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        Ok(())
    }

    #[test]
    fn split_fixture_rejects_aliased_nested_missing_and_nonprivate_paths() -> anyhow::Result<()> {
        let parent = tempfile::tempdir()?;
        let parent = parent.path().canonicalize()?;
        let config = parent.join("config");
        let state = parent.join("state");
        let nested = config.join("nested");
        for dir in [&config, &state, &nested] {
            std::fs::DirBuilder::new().mode(0o700).create(dir)?;
        }
        assert!(ManagerPaths::separate_fixture(&config, &state).is_ok());
        assert!(ManagerPaths::separate_fixture(&config, &config).is_err());
        assert!(ManagerPaths::separate_fixture(&config, &nested).is_err());
        assert!(ManagerPaths::separate_fixture(&state, &parent.join("missing")).is_err());
        let alias = parent.join("alias");
        std::os::unix::fs::symlink(&config, &alias)?;
        assert!(ManagerPaths::separate_fixture(&alias, &state).is_err());
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o755))?;
        assert!(ManagerPaths::separate_fixture(&config, &state).is_err());
        Ok(())
    }
}
