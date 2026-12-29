#[path = "settings.rs"]
mod settings;

use super::{Action, Install};
use crate::user_service::{self, systemd_literal::systemd_exec_start};
use anyhow::{Context, Result, bail, ensure};
use rustix::{
    fs::{self as unix, Mode, OFlags, RenameFlags},
    io::Errno,
    process::{geteuid, getuid},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use settings::{Database, Settings};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    env,
    ffi::OsStr,
    fs::{self, File},
    io::{Read, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

const VERSION: &str = "1.4.1";
const UNIT: &str = "soulsteads-hindsight.service";
const PACKAGE: &str = "hindsight-api-slim";
const API_WHEEL: &str = "adcb80f7d28a234daa027c2b308b9200ad6b665b67d83d2b8600a95692160ebb";
const DOTENV_VERSION: &str = "1.2.5";
const DOTENV_WHEEL: &str = "073c49d7fb901a4825ab4a42bb8c4b18e1a13b7b920344888a6f40dc1f9ae300";
const EXEC: &str = "/usr/bin/env";
const SETTINGS: &str = "settings.json";
const LAUNCHER: &str = include_str!("launch.py");
const LIMIT: u64 = 128 * 1024;
const DIR: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
const READ: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::NONBLOCK)
    .union(OFlags::CLOEXEC);

fn physical(s: &str) -> Result<&Path> {
    ensure!(
        s.len() <= 512
            && s.starts_with('/')
            && s[1..]
                .split('/')
                .all(|p| !matches!(p, "" | "." | "..") && !p.chars().any(char::is_control)),
        "use an absolute physical path without aliases"
    );
    Ok(Path::new(s))
}
fn absent(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e.into()),
    }
}
fn path(s: &Path) -> Result<&str> {
    s.to_str().context("Hindsight needs UTF-8 paths")
}
fn hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn uid() -> u32 {
    geteuid().as_raw()
}

struct Dir {
    location: PathBuf,
    fd: File,
}
impl Dir {
    fn trust(fd: &File) -> Result<()> {
        let m = fd.metadata()?;
        ensure!(
            (m.uid() == 0 || m.uid() == uid())
                && (m.mode() & 0o022 == 0 || m.uid() == 0 && m.mode() & 0o1000 != 0),
            "untrusted Hindsight directory ownership or mode"
        );
        Ok(())
    }
    fn open(location: &Path) -> Result<Self> {
        if location != Path::new("/") {
            physical(path(location)?)?;
        }
        let mut fd = File::from(unix::open("/", DIR, Mode::empty())?);
        for n in location.iter().skip(1) {
            fd = File::from(
                unix::openat(&fd, n, DIR, Mode::empty())
                    .context("open physical Hindsight directory")?,
            );
            Self::trust(&fd)?;
        }
        Ok(Self {
            location: location.to_path_buf(),
            fd,
        })
    }
    fn check(&self) -> Result<()> {
        let current = Self::open(&self.location)?.fd.metadata()?;
        let held = self.fd.metadata()?;
        ensure!(
            (current.dev(), current.ino()) == (held.dev(), held.ino()),
            "Hindsight directory changed during the operation"
        );
        Ok(())
    }
    fn owned(&self, private: bool) -> Result<()> {
        let m = self.fd.metadata()?;
        ensure!(
            m.uid() == uid() && m.mode() & (if private { 0o077 } else { 0o022 }) == 0,
            "Hindsight requires an owner-private directory"
        );
        Ok(())
    }
    fn child(&self, name: &OsStr, fresh: bool) -> Result<Self> {
        self.check()?;
        self.owned(false)?;
        match unix::mkdirat(&self.fd, name, Mode::RWXU) {
            Ok(()) => self.fd.sync_all()?,
            Err(Errno::EXIST) if !fresh => {}
            Err(e) => {
                return Err(e)
                    .context("Hindsight directory already exists or could not be created");
            }
        }
        let location = self.location.join(name);
        let child = Self {
            location,
            fd: File::from(unix::openat(&self.fd, name, DIR, Mode::empty())?),
        };
        child.owned(fresh)?;
        child.check()?;
        Ok(child)
    }
    fn read(&self, name: &OsStr, private: bool) -> Result<String> {
        self.check()?;
        let mut file = File::from(unix::openat(&self.fd, name, READ, Mode::empty())?);
        let initial = file.metadata()?;
        ensure!(
            initial.is_file()
                && initial.uid() == uid()
                && initial.nlink() == 1
                && initial.mode() & (if private { 0o077 } else { 0o022 }) == 0
                && initial.len() <= LIMIT,
            "Hindsight input must be an owner-private bounded regular file"
        );
        let mut text = String::new();
        (&mut file)
            .take(LIMIT + 1)
            .read_to_string(&mut text)
            .map_err(|_| anyhow::anyhow!("cannot read Hindsight input"))?;
        let final_stat = file.metadata()?;
        let named = self.location.join(name).symlink_metadata()?;
        let identity = |m: &fs::Metadata| {
            (
                m.dev(),
                m.ino(),
                m.len(),
                m.nlink(),
                m.mode(),
                m.uid(),
                m.mtime(),
                m.mtime_nsec(),
                m.ctime(),
                m.ctime_nsec(),
            )
        };
        ensure!(
            text.len() as u64 == initial.len()
                && identity(&initial) == identity(&final_stat)
                && identity(&initial) == identity(&named),
            "Hindsight input changed during read"
        );
        self.check()?;
        Ok(text)
    }
    fn write_new(&self, name: &str, bytes: &[u8]) -> Result<()> {
        self.publish(name, bytes, None).map(|_| ())
    }
    fn publish(&self, name: &str, bytes: &[u8], prior: Option<&str>) -> Result<PathBuf> {
        self.check()?;
        self.owned(false)?;
        let tmp = format!(".hindsight-{}", uuid::Uuid::new_v4());
        let mut file = File::from(unix::openat(
            &self.fd,
            tmp.as_str(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )?);
        file.write_all(bytes)?;
        file.sync_all()?;
        self.check()?;
        let named = self.location.join(&tmp).symlink_metadata()?;
        let held = file.metadata()?;
        ensure!(
            named.is_file()
                && named.nlink() == 1
                && named.dev() == held.dev()
                && named.ino() == held.ino(),
            "Hindsight publication candidate was replaced"
        );
        let mode = if let Some(prior) = prior {
            ensure!(
                self.read(OsStr::new(name), true)? == prior,
                "Hindsight settings changed; preview again"
            );
            RenameFlags::EXCHANGE
        } else {
            RenameFlags::NOREPLACE
        };
        self.check()?;
        unix::renameat_with(&self.fd, tmp.as_str(), &self.fd, name, mode)
            .context("Hindsight destination already exists or publication failed")?;
        self.fd.sync_all()?;
        ensure!(
            self.read(OsStr::new(name), true)?.as_bytes() == bytes,
            "Hindsight publication readback did not match"
        );
        if let Some(prior) = prior {
            ensure!(
                self.read(OsStr::new(&tmp), true)? == prior,
                "Hindsight settings exchange could not be reconciled; retained both files for inspection"
            );
        }
        Ok(self.location.join(tmp))
    }
}

struct Layout {
    home: PathBuf,
    root: PathBuf,
    unit: PathBuf,
}
impl Layout {
    fn resolve() -> Result<Self> {
        ensure!(
            uid() != 0 && geteuid() == getuid(),
            "manage Hindsight from your own login without sudo"
        );
        let home = physical(&env::var("HOME").context("HOME is required")?)?.to_path_buf();
        Dir::open(&home)?.owned(false)?;
        let configured = env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty());
        let config = match configured {
            Some(ref v) => physical(v.to_str().context("invalid XDG_CONFIG_HOME")?)?.to_owned(),
            None => home.join(".config"),
        };
        ensure!(
            config.starts_with(&home) && config != home,
            "use a service configuration directory inside HOME"
        );
        // Avoid any systemd directive or specifier interpolation in owned paths.
        for p in [&home, &config] {
            ensure!(
                path(p)?
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"/._-".contains(&c)),
                "managed Hindsight paths support letters, digits, underscores, hyphens and dots"
            );
        }
        let root = home.join(".soulsteads/hindsight");
        let unit = config.join("systemd/user").join(UNIT);
        Ok(Self { home, root, unit })
    }
    fn api(&self) -> PathBuf {
        self.root.join("runtime/bin/hindsight-api")
    }
    fn config_root(&self, create: bool) -> Result<Option<Dir>> {
        let mut directory = Dir::open(&self.home)?;
        let suffix = self
            .unit
            .parent()
            .context("missing unit parent")?
            .strip_prefix(&self.home)?;
        for n in suffix.iter() {
            if create {
                directory = directory.child(n, false)?;
            } else {
                let next = directory.location.join(n);
                if absent(&next)? {
                    return Ok(None);
                }
                directory = Dir::open(&next)?;
                directory.owned(false)?;
            }
        }
        Ok(Some(directory))
    }
    fn fresh_root(&self, create: bool) -> Result<Option<Dir>> {
        let home = Dir::open(&self.home)?;
        let parent = home.location.join(".soulsteads");
        if create {
            return Ok(Some(
                home.child(OsStr::new(".soulsteads"), false)?
                    .child(OsStr::new("hindsight"), true)?,
            ));
        }
        if !absent(&parent)? {
            Dir::open(&parent)?.owned(false)?;
        }
        ensure!(
            absent(&self.root)?,
            "Hindsight state already exists; inspect it before retrying"
        );
        Ok(None)
    }
    fn unit_text(&self, port: u16) -> Result<String> {
        let root = path(&self.root)?;
        let args = systemd_exec_start(
            EXEC,
            &[
                "-i",
                &format!("HOME={root}/home"),
                "PATH=/usr/bin:/bin",
                "LANG=C.UTF-8",
                &format!("{root}/runtime/bin/python"),
                "-I",
                &format!("{root}/launch.py"),
                &port.to_string(),
            ],
        )?;
        Ok(format!(
            "[Unit]\nDescription=Standalone Hindsight API (Soulsteads Agent Manager)\n\n[Service]\nType=simple\nWorkingDirectory={root}/home\nUnsetEnvironment=LD_PRELOAD LD_LIBRARY_PATH LD_AUDIT\nExecStart={args}\nUMask=0077\nRestart=no\nTimeoutStopSec=90\n\n[Install]\nWantedBy=default.target\n"
        ))
    }
}

fn requirements(text: &str) -> Result<()> {
    let mut seen = HashSet::new();
    let mut found = false;
    let mut dotenv_found = false;
    for line in text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('#'))
    {
        let mut words = line.split_ascii_whitespace();
        let pair = words
            .next()
            .and_then(|w| w.split_once("=="))
            .context("requirements must contain only exact hashed wheel dependencies")?;
        let (name, version) = pair;
        let base = name;
        // Python distribution names use PEP 503 normalization, including a
        // run of separators. Use the same identity as the offline resolver.
        let normalized = base
            .split(['-', '_', '.'])
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("-")
            .to_ascii_lowercase();
        let valid_boundary = |b: Option<&u8>| b.is_some_and(u8::is_ascii_alphanumeric);
        ensure!(
            valid_boundary(base.as_bytes().first())
                && valid_boundary(base.as_bytes().last())
                && base
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                && !version.is_empty()
                && version
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".+!_".contains(&b))
                && seen.insert(normalized.clone())
                && seen.len() <= 512,
            "requirements contain an invalid or duplicate package pin"
        );
        let hashes: Vec<_> = words.collect();
        ensure!(
            !hashes.is_empty()
                && hashes
                    .iter()
                    .all(|h| h.strip_prefix("--hash=sha256:").is_some_and(digest)),
            "requirements require SHA-256 wheel hashes on each pin"
        );
        if normalized == "hindsight-api-slim" {
            ensure!(
                name == PACKAGE
                    && version == VERSION
                    && hashes.len() == 1
                    && hashes[0].strip_prefix("--hash=sha256:") == Some(API_WHEEL),
                "requirements must pin the supported upstream Hindsight wheel"
            );
            found = true;
        }
        if normalized == "python-dotenv" {
            ensure!(
                name == "python-dotenv"
                    && version == DOTENV_VERSION
                    && hashes.len() == 1
                    && hashes[0].strip_prefix("--hash=sha256:") == Some(DOTENV_WHEEL),
                "requirements must pin the supported python-dotenv wheel to disable dotenv discovery"
            );
            dotenv_found = true;
        }
    }
    ensure!(found, "requirements lack the supported Hindsight wheel");
    ensure!(
        dotenv_found,
        "requirements lack the supported python-dotenv wheel"
    );
    Ok(())
}

fn executable(path: &Path) -> Result<(u64, u64, u64, i64, i64)> {
    let dir = Dir::open(path.parent().context("missing executable parent")?)?;
    let name = path.file_name().context("missing executable basename")?;
    let fd = File::from(unix::openat(&dir.fd, name, READ, Mode::empty())?);
    let m = fd.metadata()?;
    ensure!(
        m.is_file()
            && (m.uid() == 0 || m.uid() == uid())
            && m.mode() & 0o111 != 0
            && m.mode() & 0o6022 == 0,
        "use a trusted executable without a symbolic link or writable mode"
    );
    let named = path.symlink_metadata()?;
    ensure!(
        named.dev() == m.dev() && named.ino() == m.ino() && named.is_file(),
        "Hindsight executable path changed"
    );
    dir.check()?;
    Ok((m.dev(), m.ino(), m.len(), m.mtime(), m.mtime_nsec()))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    schema: u8,
    version: String,
    port: u16,
    database: Database,
    requirements_sha256: String,
}

async fn uv_run(program: &Path, root: &Dir, args: &[&str]) -> Result<()> {
    root.check()?;
    let home = root.location.join("home");
    let mut command = Command::new(program);
    command
        .args(args)
        .env_clear()
        .env("HOME", &home)
        .env("TMPDIR", &home)
        .env("PATH", "/usr/bin:/bin")
        .env("UV_NO_CONFIG", "1")
        .env("UV_OFFLINE", "1")
        .env("UV_PYTHON_DOWNLOADS", "never")
        .env("UV_CACHE_DIR", home.join("uv-cache"))
        .current_dir(&home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let result = timeout(Duration::from_secs(300), command.status())
        .await
        .context("offline Hindsight package installation timed out")??;
    ensure!(
        result.success(),
        "offline Hindsight package installation failed; verify the reviewed wheel bundle and Python installation"
    );
    root.check()?;
    Ok(())
}

async fn version_check(root: &Dir) -> Result<()> {
    const CHECK: &str = "import importlib.metadata as m, pathlib, sys; ds=[(m.distribution(p), v) for p, v in zip(('hindsight-api-slim','python-dotenv'), sys.argv[1:])]; sys.exit(not all(d.version==v and pathlib.Path(d.locate_file('')).resolve().is_relative_to(pathlib.Path(sys.prefix).resolve()) for d,v in ds))";
    let mut cmd = Command::new(root.location.join("runtime/bin/python"));
    cmd.args(["-I", "-c", CHECK, VERSION, DOTENV_VERSION])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let status = timeout(Duration::from_secs(10), cmd.status())
        .await
        .context("Hindsight version verification timed out")??;
    ensure!(
        status.success(),
        "installed Hindsight package version could not be verified"
    );
    root.check()?;
    Ok(())
}

async fn systemd_query(args: &[&str]) -> Result<String> {
    const ERROR: &str =
        "cannot verify the running systemd user manager; use a normal login session";
    let mut cmd = Command::new("/usr/bin/systemctl");
    cmd.args(["--user", "--no-pager", "--no-ask-password"])
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    for key in ["HOME", "XDG_RUNTIME_DIR", "XDG_CONFIG_HOME"] {
        if let Some(value) = env::var_os(key) {
            cmd.env(key, value);
        }
    }
    let mut child = cmd.spawn().context(ERROR)?;
    let mut pipe = child.stdout.take().context(ERROR)?.take(16385);
    let mut output = String::new();
    timeout(Duration::from_secs(5), async {
        pipe.read_to_string(&mut output).await.context(ERROR)?;
        ensure!(
            output.len() <= 16384 && child.wait().await.context(ERROR)?.success(),
            "{ERROR}"
        );
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context(ERROR)??;
    Ok(output)
}

async fn verify_activation_paths(unit_dir: &Path) -> Result<()> {
    let directories = systemd_query(&["show", "--property=UnitPath", "--value"]).await?;
    let line = directories
        .strip_suffix('\n')
        .context("systemd user manager UnitPath is missing or ambiguous")?;
    ensure!(
        line.split(' ').all(|p| p.starts_with('/')
            && p.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"/._-".contains(&c)))
            && line.split(' ').any(|p| Path::new(p) == unit_dir),
        "service definition path is not in the running systemd user manager UnitPath; align XDG_CONFIG_HOME with the session"
    );
    // A dangling wants/requires/upholds link does not appear in LoadState
    // until the fragment exists. Inspect all manager search paths, including
    // runtime and global activation directories, before publishing the file.
    for path in line.split(' ').map(Path::new) {
        let entries = match fs::read_dir(path) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(error).context("cannot inspect systemd user activation links");
            }
        };
        for (count, entry) in entries.enumerate() {
            ensure!(count < 8192, "too many entries in a systemd user unit path");
            let entry = entry?;
            let name = entry.file_name();
            if name.as_encoded_bytes().ends_with(b".wants")
                || name.as_encoded_bytes().ends_with(b".requires")
                || name.as_encoded_bytes().ends_with(b".upholds")
            {
                ensure!(
                    absent(&entry.path().join(UNIT))?,
                    "Hindsight already has a systemd user activation link; inspect it before installing"
                );
            }
        }
    }
    Ok(())
}

async fn service_preflight(unit_dir: &Path) -> Result<()> {
    let state = systemd_query(&[
        "show",
        "--all",
        "--property=LoadState,FragmentPath,DropInPaths",
        UNIT,
    ])
    .await?;
    let mut fields: Vec<_> = state.lines().collect();
    fields.sort_unstable();
    ensure!(
        fields == ["DropInPaths=", "FragmentPath=", "LoadState=not-found"],
        "Hindsight unit already exists or has an override in the systemd user manager"
    );
    verify_activation_paths(unit_dir).await?;
    Ok(())
}

async fn install(layout: &Layout, input: Install) -> Result<Value> {
    let source = physical(&input.settings)?;
    let bundle_path = physical(&input.bundle)?;
    let uv = physical(&input.uv)?;
    let python = physical(&input.python)?;
    let uv_identity = executable(uv)?;
    let python_identity = executable(python)?;
    let bundle = Dir::open(bundle_path)?;
    bundle.owned(true)?;
    let req = bundle.read(OsStr::new("requirements.txt"), false)?;
    requirements(&req)?;
    let settings_dir = Dir::open(source.parent().context("missing settings parent")?)?;
    let settings = Settings::parse(&settings_dir.read(
        source.file_name().context("missing settings basename")?,
        true,
    )?)?;
    let environment = settings.environment();
    // Inspect the existing parent hierarchy as well as the fixed destination.
    layout.config_root(false)?;
    ensure!(
        absent(&layout.unit)?,
        "Hindsight service definition already exists"
    );
    layout.fresh_root(false)?;
    let unit_text = layout.unit_text(input.port)?;
    let unit_dir_path = layout.unit.parent().context("missing unit parent")?;
    let req_digest = hex(req.as_bytes());
    let token = hex(&serde_json::to_vec(&(
        "hindsight-install-v1",
        &layout.root,
        &layout.unit,
        &unit_text,
        hex(LAUNCHER.as_bytes()),
        &input.bundle,
        &req_digest,
        &input.settings,
        &environment,
        &input.uv,
        uv_identity,
        &input.python,
        python_identity,
    ))?);
    let listen = format!("127.0.0.1:{}", input.port);
    if input.confirm.is_none() {
        return Ok(
            json!({ "status": "preview", "version": VERSION, "port": input.port, "listen": listen,
            "database": settings.database, "unit": UNIT, "unit_path": layout.unit, "root": layout.root,
            "requirements_sha256": req_digest, "confirmation": token, "starts_service": false }),
        );
    }
    ensure!(
        input.confirm.as_deref() == Some(token.as_str()),
        "Hindsight install review changed; preview the exact inputs again"
    );
    bundle.check()?;
    ensure!(
        executable(uv)? == uv_identity && executable(python)? == python_identity,
        "Hindsight install executable changed"
    );
    service_preflight(unit_dir_path).await?;
    // A fresh, private root is an exclusive claim. Any partial install is retained
    // and blocks retry; the named unit is only published after runtime readback.
    let root = layout.fresh_root(true)?.context("missing Hindsight root")?;
    root.child(OsStr::new("home"), true)?;
    root.write_new("requirements.txt", req.as_bytes())?;
    root.write_new(SETTINGS, &serde_json::to_vec_pretty(&environment)?)?;
    root.write_new("launch.py", LAUNCHER.as_bytes())?;
    let runtime = root.location.join("runtime");
    uv_run(
        uv,
        &root,
        &[
            "--offline",
            "venv",
            "--python",
            &input.python,
            path(&runtime)?,
        ],
    )
    .await?;
    bundle.check()?;
    uv_run(
        uv,
        &root,
        &[
            "--offline",
            "pip",
            "install",
            "--no-index",
            "--only-binary",
            ":all:",
            "--require-hashes",
            "--link-mode",
            "copy",
            "--find-links",
            &input.bundle,
            "--python",
            path(&runtime.join("bin/python"))?,
            "--requirement",
            path(&root.location.join("requirements.txt"))?,
        ],
    )
    .await?;
    version_check(&root).await?;
    executable(&layout.api())?;
    let receipt = Receipt {
        schema: 1,
        version: VERSION.into(),
        port: input.port,
        database: settings.database,
        requirements_sha256: req_digest,
    };
    root.write_new("install.json", &serde_json::to_vec_pretty(&receipt)?)?;
    let unit_dir = layout
        .config_root(true)?
        .context("missing Hindsight unit directory")?;
    ensure!(
        unit_dir.location == unit_dir_path,
        "Hindsight unit directory changed"
    );
    service_preflight(unit_dir_path).await?;
    unit_dir.write_new(UNIT, unit_text.as_bytes())?;
    verify_activation_paths(unit_dir_path).await?;
    let files = systemd_query(&["list-unit-files", "--no-legend", "--", UNIT]).await?;
    let row: Vec<_> = files.split_ascii_whitespace().collect();
    ensure!(
        matches!(row.as_slice(), [UNIT, "disabled", _]),
        "published Hindsight unit is not verified disabled; inspect retained state before retrying"
    );
    root.check()?;
    Ok(
        json!({ "status": "installed", "version": VERSION, "listen": listen, "unit": UNIT,
        "root": layout.root, "unit_path": layout.unit, "service_started": false }),
    )
}

fn installed(layout: &Layout) -> Result<(Dir, Dir, Receipt)> {
    let root = Dir::open(&layout.root)?;
    root.owned(true)?;
    unix::flock(&root.fd, unix::FlockOperation::NonBlockingLockExclusive)
        .context("another Hindsight operation is active")?;
    let record = read_receipt(&root)?;
    let dir = verify_unit(layout, record.port)?;
    Ok((root, dir, record))
}

fn read_receipt(root: &Dir) -> Result<Receipt> {
    let record: Receipt = serde_json::from_str(&root.read(OsStr::new("install.json"), true)?)
        .context("invalid Hindsight install receipt")?;
    ensure!(
        record.schema == 1
            && record.version == VERSION
            && record.port >= 1024
            && digest(&record.requirements_sha256),
        "unrecognized Hindsight install receipt"
    );
    Ok(record)
}

fn verify_unit(layout: &Layout, port: u16) -> Result<Dir> {
    ensure!(
        !absent(&layout.unit)?,
        "no managed Hindsight service definition; inspect the retained state"
    );
    let dir = layout
        .config_root(false)?
        .context("missing Hindsight unit directory")?;
    ensure!(
        dir.read(OsStr::new(UNIT), true)? == layout.unit_text(port)?,
        "the unit no longer matches the managed Hindsight service"
    );
    Ok(dir)
}

fn configure(layout: &Layout, source: &str, confirm: Option<&str>) -> Result<Value> {
    let source = physical(source)?;
    let (root, unit_dir, record) = installed(layout)?;
    let new_source = Dir::open(source.parent().context("missing settings parent")?)?;
    let file = source.file_name().context("missing settings basename")?;
    let settings = Settings::parse(&new_source.read(file, true)?)?;
    let name = OsStr::new(SETTINGS);
    let before = root.read(name, true)?;
    let current: BTreeMap<String, String> = serde_json::from_str(&before)
        .map_err(|_| anyhow::anyhow!("invalid managed Hindsight settings"))?;
    let after = settings.environment();
    let field = |key: &str| current.get(key).map(String::as_str) == after.get(key).copied();
    ensure!(
        field("HINDSIGHT_API_DATABASE_URL"),
        "configuration cannot change Hindsight database identity"
    );
    for key in [
        "HINDSIGHT_API_EMBEDDINGS_PROVIDER",
        "HINDSIGHT_API_EMBEDDINGS_TEI_URL",
        "HINDSIGHT_API_EMBEDDINGS_OPENAI_BASE_URL",
        "HINDSIGHT_API_EMBEDDINGS_OPENAI_MODEL",
    ] {
        ensure!(
            field(key),
            "configuration cannot change Hindsight embedding identity"
        );
    }
    let after = serde_json::to_string_pretty(&after)?;
    let changed = before != after;
    let token = hex(&serde_json::to_vec(&(
        "hindsight-settings-v1",
        &layout.root,
        &layout.unit,
        record.port,
        &record.version,
        &source,
        &before,
        &after,
    ))?);
    let Some(confirm) = confirm else {
        return Ok(
            json!({ "status": "preview", "unit": UNIT, "root": layout.root, "confirmation": token, "restart_required": changed }),
        );
    };
    ensure!(
        confirm == token,
        "Hindsight configuration review changed; preview again"
    );
    if !changed {
        return Ok(json!({ "status": "unchanged", "unit": UNIT, "restart_required": false }));
    }
    // Keep private prior settings after a successful exchange; a failed or
    // unconfirmed exchange never deletes either side or restarts the service.
    unit_dir.check()?;
    let previous = root.publish(SETTINGS, after.as_bytes(), Some(&before))?;
    Ok(
        json!({ "status": "configured", "unit": UNIT, "restart_required": true, "previous_settings": previous }),
    )
}

async fn observed_status(
    layout: &Layout,
    record: Receipt,
    state: &str,
    unit_status: &str,
    service: Option<Value>,
) -> Result<Value> {
    // This observation is not a binding to the unit's PID.
    let loopback_healthy = crate::node::hindsight_ready(record.port).await;
    Ok(json!({ "status": state, "unit_status": unit_status,
        "version": record.version, "listen": format!("127.0.0.1:{}", record.port), "unit": UNIT,
        "database": record.database, "service": service, "loopback_hindsight_healthy": loopback_healthy, "root": layout.root }))
}

fn observe_unit(layout: &Layout, record: Option<&Receipt>) -> (&'static str, Option<Value>) {
    match absent(&layout.unit) {
        Ok(true) => return ("absent", None),
        Err(_) => return ("unavailable", None),
        Ok(false) => {}
    }
    let Some(record) = record else {
        return ("conflict", None);
    };
    if verify_unit(layout, record.port).is_err() {
        return ("conflict", None);
    }
    let service = user_service::control(UNIT, None, &layout.unit, Path::new(EXEC), "status", true)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    (
        if service.is_some() {
            "managed"
        } else {
            "unavailable"
        },
        service,
    )
}

async fn status(layout: &Layout) -> Result<Value> {
    let root_absent = absent(&layout.root)?;
    if root_absent || absent(&layout.root.join("install.json"))? {
        let (unit_status, _) = observe_unit(layout, None);
        return Ok(
            json!({ "status": if root_absent { "not_installed" } else { "retained_state" },
            "unit": UNIT, "unit_status": unit_status,
            "root": layout.root, "service": null, "loopback_hindsight_healthy": null }),
        );
    }
    let root = Dir::open(&layout.root)?;
    root.owned(true)?;
    let record = read_receipt(&root)?;
    // A valid receipt supplies the fixed local endpoint. Ownership of the
    // service definition must remain a separate observation.
    let (unit_status, service) = observe_unit(layout, Some(&record));
    let state = match unit_status {
        "absent" => "retained_state",
        "conflict" => "unit_conflict",
        _ => "installed",
    };
    observed_status(layout, record, state, unit_status, service).await
}

async fn manage(layout: &Layout, action: Action) -> Result<Value> {
    if matches!(action, Action::Status) {
        return status(layout).await;
    }
    let (root, dir, record) = installed(layout)?;
    if matches!(action, Action::Start | Action::Restart | Action::Enable) {
        root.read(OsStr::new(SETTINGS), true)?;
        ensure!(
            root.read(OsStr::new("launch.py"), true)? == LAUNCHER,
            "managed Hindsight launcher changed"
        );
        ensure!(
            hex(root.read(OsStr::new("requirements.txt"), true)?.as_bytes())
                == record.requirements_sha256,
            "Hindsight requirements changed"
        );
        executable(&layout.api())?;
        version_check(&root).await?;
    }
    let verb = match action {
        Action::Install(_) | Action::Configure { .. } | Action::Status => unreachable!(),
        Action::Start => "start",
        Action::Stop => "stop",
        Action::Restart => "restart",
        Action::Enable => "enable",
        Action::Disable => "disable",
        Action::Uninstall { yes: true } => "uninstall",
        Action::Uninstall { yes: false } => {
            bail!("use hindsight uninstall --yes to remove only the service definition")
        }
    };
    root.check()?;
    dir.check()?;
    let service = user_service::control(UNIT, None, &layout.unit, Path::new(EXEC), verb, true)?;
    let (state, unit_status) = if verb == "uninstall" {
        ("retained_state", "absent")
    } else {
        ("installed", "managed")
    };
    observed_status(
        layout,
        record,
        state,
        unit_status,
        Some(serde_json::from_str(&service)?),
    )
    .await
}

pub(super) async fn run(action: Action) -> Result<()> {
    let layout = Layout::resolve()?;
    let result = match action {
        Action::Install(input) => install(&layout, input).await?,
        Action::Configure { settings, confirm } => {
            configure(&layout, &settings, confirm.as_deref())?
        }
        other => manage(&layout, other).await?,
    };
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
