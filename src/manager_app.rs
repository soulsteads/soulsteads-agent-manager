//! Resolve the local Manager port and a pending private setup launcher.
use anyhow::{Context, Result, bail};
use std::{
    env,
    fs::OpenOptions,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

fn local_port(root: &Path) -> Result<Option<u16>> {
    if !root.exists() {
        return Ok(None);
    }
    crate::owner::private_root(root)?;
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(root.join("node.toml"))
    {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.uid() != crate::policy_edit::owner_uid()
        || meta.mode() & 0o077 != 0
        || meta.nlink() != 1
        || meta.len() > 1024 * 1024
    {
        bail!("Unsafe Manager node configuration; use app --port PORT.");
    }
    let mut text = String::new();
    file.take(1024 * 1024 + 1).read_to_string(&mut text)?;
    let node: toml::Value = toml::from_str(&text)?;
    let ports: Vec<_> = node
        .get("resource")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|r| r.get("kind").and_then(toml::Value::as_str) == Some("manager"))
        .map(|r| {
            r.get("port")
                .and_then(toml::Value::as_integer)
                .and_then(|n| u16::try_from(n).ok())
                .filter(|n| *n != 0)
        })
        .collect();
    match ports.as_slice() {
        [] => Ok(None),
        [Some(port)] => Ok(Some(*port)),
        _ => bail!("Ambiguous Manager console port; use app --port PORT."),
    }
}

pub(crate) fn launch(port: Option<u16>, setup: Option<PathBuf>) -> Result<()> {
    let home = PathBuf::from(env::var_os("HOME").context("HOME is required")?);
    let root = setup
        .as_deref()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| home.join(".soulsteads/manager"));
    let port = match crate::product_app::preferred_port("manager", port)? {
        Some(port) => port,
        None => local_port(&root)?.unwrap_or(7810),
    };
    let candidate = setup
        .clone()
        .unwrap_or_else(|| root.join(crate::local_registration::FILE));
    let pending = candidate
        .file_name()
        .is_some_and(|n| n == crate::local_registration::FILE)
        && crate::owner::local_setup_pending(&root).unwrap_or(false)
        && crate::local_registration::Registration::load(&root, port, "manager")
            .ok()
            .flatten()
            .is_some_and(|r| r.pending());
    if setup.is_some() && !pending {
        bail!("The private setup launcher is unavailable, expired, or belongs to another port.");
    }
    crate::desktop_dispatch::launch(port, pending.then_some(candidate.as_path()), &root)
}
