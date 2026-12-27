//! Operator-only portability commands. Never reachable through the web or SSH helper.
use anyhow::{Context, Result, ensure};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Seek},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::Path,
    process::{Command, Stdio},
};

fn private_dir(path: &Path) -> Result<File> {
    ensure!(
        path.is_absolute() && path.canonicalize()?.as_os_str() == path.as_os_str(),
        "use an absolute physical directory"
    );
    let file = File::open(path)?;
    let m = file.metadata()?;
    ensure!(
        m.is_dir() && m.mode() & 0o077 == 0,
        "expected a private directory"
    );
    Ok(file)
}
fn parent(path: &Path) -> Result<File> {
    let p = path.parent().context("missing parent")?;
    ensure!(
        p.join(path.file_name().context("missing filename")?)
            .as_os_str()
            == path.as_os_str(),
        "noncanonical path"
    );
    private_dir(p)
}
fn git(dir: &Path) -> Command {
    let mut cmd = Command::new("/usr/bin/git");
    cmd.current_dir(dir)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_ALLOW_PROTOCOL", "file")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "maintenance.auto=false",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    cmd
}
fn read(cmd: &mut Command) -> Result<String> {
    let output = cmd.output()?;
    ensure!(output.status.success(), "Git operation failed");
    Ok(String::from_utf8(output.stdout)?.trim_end().to_owned())
}
fn inspect(home: &Path, cli: &Path) -> Result<String> {
    private_dir(home)?;
    ensure!(
        home.join(".git").symlink_metadata()?.is_dir()
            && home.join("soulsteads.json").symlink_metadata()?.is_file(),
        "expected standalone Agent Home"
    );
    ensure!(
        read(git(home).args(["rev-parse", "--is-shallow-repository"]))? == "false",
        "shallow Git history; fetch the full history first"
    );
    ensure!(cli.is_absolute(), "use an absolute Agent Home CLI path");
    let status = Command::new(cli)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", std::env::var_os("HOME").context("HOME required")?)
        .current_dir("/")
        .args(["verify", "--no-credential-check"])
        .arg(home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    ensure!(status.success(), "native Home verification failed");
    ensure!(
        read(git(home).args(["status", "--porcelain=v1", "--untracked-files=all"]))?.is_empty(),
        "commit or resolve changes before backup"
    );
    ensure!(
        read(git(home).args(["ls-files", "--error-unmatch", "soulsteads.json"]))?
            == "soulsteads.json",
        "untracked Home manifest"
    );
    read(git(home).args(["rev-parse", "--verify", "HEAD"]))
}
fn digest(file: &mut File) -> Result<String> {
    file.rewind()?;
    let mut hash = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}
fn receipt(commit: &str, sha: &str) {
    println!(
        "{}",
        json!({"commit":commit,"sha256":sha,"scope":"committed Home history only","activation_ready":false})
    );
}
fn same_file(path: &Path, file: &File) -> Result<()> {
    let m = path.symlink_metadata()?;
    let fd = file.metadata()?;
    ensure!(
        m.is_file()
            && m.nlink() == 1
            && m.mode() & 0o077 == 0
            && (m.dev(), m.ino()) == (fd.dev(), fd.ino()),
        "private backup binding changed"
    );
    Ok(())
}
fn verify_bundle(stage: &Path, commit: &str) -> Result<()> {
    // An empty object store cannot satisfy bundle prerequisites from the source.
    let repo = tempfile::tempdir_in(stage.parent().unwrap())?;
    let dir = repo.path();
    let object_format = if commit.len() == 64 { "sha256" } else { "sha1" };
    read(git(dir).args([
        "init",
        "--bare",
        "--template=",
        "--initial-branch=verified",
        &format!("--object-format={object_format}"),
    ]))?;
    ensure!(
        read(git(dir).args(["bundle", "list-heads"]).arg(stage))? == format!("{commit} HEAD"),
        "unexpected staged bundle refs"
    );
    read(
        git(dir)
            .args(["fetch", "--no-tags", "--no-write-fetch-head", "--"])
            .arg(stage)
            .arg("HEAD:refs/heads/verified"),
    )?;
    read(git(dir).args(["fsck", "--full", "--strict"]))?;
    ensure!(
        read(git(dir).args(["rev-parse", "--verify", "HEAD"]))? == commit,
        "staged bundle commit mismatch"
    );
    Ok(())
}
pub fn backup(home: &Path, archive: &Path, cli: &Path) -> Result<()> {
    let dir = parent(archive)?;
    ensure!(
        !archive.starts_with(home) && !archive.try_exists()?,
        "choose a fresh backup path outside the Home"
    );
    let commit = inspect(home, cli)?;
    let mut stage = tempfile::NamedTempFile::new_in(archive.parent().unwrap())?;
    let status = git(home)
        .args(["bundle", "create", "-", "HEAD"])
        .stdout(stage.as_file().try_clone()?)
        .status()?;
    ensure!(status.success(), "backup creation failed");
    stage.as_file().sync_all()?;
    same_file(stage.path(), stage.as_file())?;
    verify_bundle(stage.path(), &commit).context("staged bundle verification failed")?;
    ensure!(inspect(home, cli)? == commit, "source changed");
    let sha = digest(stage.as_file_mut())?;
    same_file(stage.path(), stage.as_file())?;
    let mut file = stage.persist_noclobber(archive)?;
    dir.sync_all()
        .context("publication uncertain; inspect backup")?;
    same_file(archive, &file)?;
    ensure!(
        digest(&mut file)? == sha,
        "backup changed; preserve for inspection"
    );
    receipt(&commit, &sha);
    Ok(())
}
struct RestoreUmask(libc::mode_t);

impl RestoreUmask {
    fn private() -> Self {
        // umask is process-wide. Only the single-threaded restore CLI uses this guard.
        Self(unsafe { libc::umask(0o077) })
    }
}

impl Drop for RestoreUmask {
    fn drop(&mut self) {
        unsafe { libc::umask(self.0) };
    }
}

pub fn restore(archive: &Path, home: &Path, sha: &str, cli: &Path) -> Result<()> {
    ensure!(
        cli.is_absolute() && sha.len() == 64 && sha.bytes().all(|c| c.is_ascii_hexdigit()),
        "invalid CLI or digest"
    );
    let sha = sha.to_ascii_lowercase();
    let dir = parent(home)?;
    parent(archive)?;
    let m = archive.symlink_metadata()?;
    ensure!(
        m.is_file() && m.nlink() == 1 && m.mode() & 0o077 == 0,
        "expected private regular bundle"
    );
    let mut file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(archive)?;
    same_file(archive, &file)?;
    ensure!(digest(&mut file)? == sha, "digest mismatch");
    let listing = read(
        git(archive.parent().unwrap())
            .args(["bundle", "list-heads"])
            .arg(archive),
    )?;
    let commit = listing
        .strip_suffix(" HEAD")
        .context("expected a Home snapshot")?;
    ensure!(
        matches!(commit.len(), 40 | 64) && commit.bytes().all(|b| b.is_ascii_hexdigit()),
        "unexpected bundle refs"
    );
    let _umask = RestoreUmask::private();
    // Exclusive reservation. Leave any failed restore in place for manual inspection.
    fs::DirBuilder::new().mode(0o700).create(home)?;
    let result = (|| -> Result<()> {
        read(
            git(home.parent().unwrap())
                .args(["clone", "--no-local", "--quiet", "--"])
                .arg(archive)
                .arg(home),
        )?;
        read(git(home).args(["switch", "-c", "recovered"]))?;
        read(git(home).args(["remote", "remove", "origin"]))?;
        read(git(home).args(["fsck", "--full", "--strict"]))?;
        ensure!(
            inspect(home, cli)? == commit && read(git(home).arg("remote"))?.is_empty(),
            "restored Home mismatch"
        );
        same_file(archive, &file)?;
        ensure!(digest(&mut file)? == sha, "source changed");
        dir.sync_all()?;
        Ok(())
    })();
    result.context("restore incomplete; retain destination for inspection, do not activate")?;
    receipt(commit, &sha);
    Ok(())
}
