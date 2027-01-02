use super::{Access, SshRefusal};
use crate::{
    node::Request,
    transport::{SshTarget, exchange_child, spawn_exchange},
};
use age::secrecy::{ExposeSecret, SecretString};
use anyhow::{Result, anyhow, ensure};
use std::{
    fs,
    os::unix::fs::FileTypeExt,
    path::Path,
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use tokio::{
    io::AsyncWriteExt,
    process::Command,
    time::{sleep, timeout},
};

// This fixed script gets an empty lifetime pipe, never a key or an operator-
// supplied argument. EOF also reaches the child if Manager exits abruptly.
const AGENT_LIFETIME: &str = r#"
/usr/bin/ssh-agent -D -a agent -t 12 &
pid=$!
cleanup() {
    kill "$pid" 2>/dev/null || :
    wait "$pid" 2>/dev/null || :
    /bin/rm -f agent identity.pub known-hosts
    /bin/rmdir "$(pwd -P)" 2>/dev/null || :
}
trap 'cleanup; exit' HUP INT TERM
/bin/cat >/dev/null
cleanup
"#;

pub(crate) async fn exchange(
    root: &Path,
    access: Access<'_>,
    machine: &str,
    target: &SshTarget,
    request: Request,
    budget: Duration,
) -> Result<Vec<u8>> {
    let lease = access
        .vault
        .ssh(access.session, machine, target)
        .map_err(SshRefusal::from)?;
    run(root, machine, target, lease, Task::Rpc(request), budget).await
}

enum Task {
    Rpc(Request),
    Install(crate::host_setup::Bundle),
}

pub(crate) async fn prepare(
    root: &Path,
    machine: &str,
    target: &SshTarget,
    lease: super::enabled::SshLease,
    bundle: crate::host_setup::Bundle,
) -> Result<()> {
    run(
        root,
        machine,
        target,
        lease,
        Task::Install(bundle),
        Duration::from_secs(180),
    )
    .await?;
    Ok(())
}

async fn run(
    root: &Path,
    machine: &str,
    target: &SshTarget,
    lease: super::enabled::SshLease,
    task: Task,
    budget: Duration,
) -> Result<Vec<u8>> {
    let mut revoke = lease.revoke;
    let active = revoke.clone();
    let attempted = AtomicBool::new(false);
    let call = async {
        let files = tempfile::Builder::new()
            .prefix(".vault-ssh-")
            .tempdir_in(root)?;
        let dir = files.path();
        fs::write(
            dir.join("known-hosts"),
            format!("{machine} {}\n", target.host_key),
        )?;
        fs::write(dir.join("identity.pub"), format!("{}\n", lease.public_key))?;
        let mut agent = child("/bin/sh", dir)
            .args(["-c", AGENT_LIFETIME])
            .stdin(Stdio::piped())
            .kill_on_drop(false)
            .spawn()?;
        let lifeline = agent
            .stdin
            .take()
            .ok_or_else(|| anyhow!("private SSH agent lifeline unavailable"))?;
        let result = async {
            for _ in 0..100 {
                if fs::symlink_metadata(dir.join("agent"))
                    .is_ok_and(|entry| entry.file_type().is_socket())
                {
                    break;
                }
                ensure!(agent.try_wait()?.is_none(), "private SSH agent exited");
                sleep(Duration::from_millis(10)).await;
            }
            load_key(dir, lease.key).await?;
            let mut ssh = child("/usr/bin/ssh", dir);
            ssh.args([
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
                "-oIdentityFile=./identity.pub",
                "-oIdentityAgent=./agent",
                "-oUserKnownHostsFile=./known-hosts",
                "-oGlobalKnownHostsFile=none",
                "-oPreferredAuthentications=publickey",
                "-oVerifyHostKeyDNS=no",
            ]);
            ssh.arg(format!("-oHostKeyAlias={machine}"))
                .arg("-l")
                .arg(&target.user)
                .arg("-p")
                .arg(target.port.to_string())
                .arg("--")
                .arg(&target.host)
                .arg(match &task {
                    Task::Rpc(_) => "soulsteads-manager-node",
                    Task::Install(_) => crate::host_setup::INSTALL,
                });
            watch_parent(&mut ssh);
            if active.has_changed().is_err() {
                return Err(SshRefusal::Locked.into());
            }
            let child = spawn_exchange(&mut ssh).map_err(|_| SshRefusal::Unavailable)?;
            // After launch, a failed exchange can leave the remote effect uncertain.
            attempted.store(true, Ordering::Relaxed);
            match task {
                Task::Rpc(request) => exchange_child(child, request, budget).await,
                Task::Install(bundle) => bundle.send(child).await,
            }
        }
        .await;
        drop(lifeline);
        timeout(Duration::from_secs(1), agent.wait()).await??;
        result
    };
    tokio::select! {
        biased;
        _ = revoke.changed() => Err(if attempted.load(Ordering::Relaxed) { SshRefusal::Cancelled } else { SshRefusal::Locked }.into()),
        result = timeout(budget, call) => {
            let result = result.map_err(anyhow::Error::from).and_then(|result| result);
            if !attempted.load(Ordering::Relaxed) && result.as_ref().is_err_and(|error| !error.is::<SshRefusal>()) {
                return Err(SshRefusal::Unavailable.into());
            }
            result
        },
    }
}

fn child(binary: &str, dir: &Path) -> Command {
    let mut command = Command::new(binary);
    command
        .current_dir(dir)
        .env_clear()
        .env("LANG", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    command
}

async fn load_key(dir: &Path, secret: SecretString) -> Result<()> {
    let mut command = child("/usr/bin/ssh-add", dir);
    command
        .args(["-q", "-t", "12", "-"])
        .env("SSH_AUTH_SOCK", "./agent")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .stdin(Stdio::piped());
    watch_parent(&mut command);
    let mut add = command.spawn()?;
    let mut input = add
        .stdin
        .take()
        .ok_or_else(|| anyhow!("private SSH agent input unavailable"))?;
    input.write_all(secret.expose_secret().as_bytes()).await?;
    input.write_all(b"\n").await?;
    drop(secret);
    drop(input);
    ensure!(add.wait().await?.success(), "private SSH identity refused");
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn watch_parent(command: &mut Command) {
    let parent = std::process::id() as libc::pid_t;
    // SAFETY: the callback runs after fork and calls only async-signal-safe
    // system operations. Check for parent exit before setting the signal, too.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) == -1 || libc::getppid() != parent
            {
                return Err(std::io::Error::from_raw_os_error(libc::ECHILD));
            }
            Ok(())
        });
    }
}

#[cfg(not(target_os = "linux"))]
pub(super) fn watch_parent(_: &mut Command) {}
