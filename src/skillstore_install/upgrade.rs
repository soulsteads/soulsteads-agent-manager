use super::*;

pub(super) struct Previous {
    file: File,
    stat: Stat,
    registry: RegistryIdentity,
    unit: Identity,
}

impl Previous {
    pub(super) fn inspectable(&self) -> Value {
        json!([Identity::from(&self.stat), self.registry, self.unit])
    }
}

pub(super) fn inspect_previous(layout: &Layout, targets: &Targets, pin: &str) -> Result<Previous> {
    let policy = layout.policy;
    let (file, stat) = inspect_executable(
        &targets.executable,
        &policy.executable,
        pin,
        layout.uid,
        true,
    )?;
    let registry = registry_identity(
        &targets.registry,
        &policy.registry,
        layout.uid,
        &policy.reviewer,
        false,
    )?;
    let (unit, unit_id) = read_private(&targets.unit.file, leaf(&layout.unit), layout.uid)?;
    ensure!(
        unit == layout.unit_bytes(),
        "not a managed Skillstore service definition"
    );
    Ok(Previous {
        file,
        stat,
        registry,
        unit: unit_id,
    })
}

pub(super) fn stopped_service(layout: &Layout) -> bool {
    // No action is performed on systemd. Require the exact owner-local unit,
    // a confirmed stopped process and no job, drop-in or need to reload.
    let mut child = match Command::new("/usr/bin/systemctl")
        .args(["--user", "--no-pager", "--no-ask-password", "show",
            "--all",
            "-p", "Id,LoadState,ActiveState,SubState,MainPID,ControlPID,Job,FragmentPath,DropInPaths,NeedDaemonReload",
            "--", UNIT])
        .stdin(Stdio::null()).stderr(Stdio::null()).stdout(Stdio::piped()).spawn() {
        Ok(child) => child,
        Err(_) => return false,
    };
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                let mut output = String::new();
                let read = child
                    .stdout
                    .take()
                    .unwrap()
                    .take(MAX_METADATA + 1)
                    .read_to_string(&mut output);
                return read.is_ok_and(|n| n <= MAX_METADATA as usize)
                    && stopped_unit(&output, &layout.unit);
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(15)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

pub(super) fn stopped_unit(output: &str, unit: &Path) -> bool {
    let mut properties = std::collections::BTreeMap::new();
    for line in output.lines() {
        let Some((key, value)) = line.split_once('=') else {
            return false;
        };
        if properties.insert(key, value).is_some() {
            return false;
        }
    }
    matches!(properties.get("Job").copied(), Some("" | "0"))
        && [
            ("Id", UNIT),
            ("LoadState", "loaded"),
            ("ActiveState", "inactive"),
            ("SubState", "dead"),
            ("MainPID", "0"),
            ("ControlPID", "0"),
            ("FragmentPath", unit.to_str().unwrap_or_default()),
            ("DropInPaths", ""),
            ("NeedDaemonReload", "no"),
        ]
        .iter()
        .all(|(key, value)| properties.get(key) == Some(value))
}

pub(super) fn backup_verified(layout: &Layout, state: &Directory) -> bool {
    let Some(pin) = &layout.policy.replaces_sha256 else {
        return true;
    };
    let name = OsStr::new(BACKUP);
    let Ok((mut file, stat)) = open_regular(&state.file, name) else {
        return false;
    };
    private(&stat, layout.uid, 0o600)
        && stat.st_size > 0
        && stat.st_size as u64 <= MAX_ARTIFACT
        && copy_hash(&mut file, io::sink()).is_ok_and(|actual| actual == *pin)
        && still_bound(&state.file, name, &file, &stat).is_ok()
}

pub(super) fn upgrade(
    layout: &Layout,
    state: &Directory,
    targets: &Targets,
    artifact: &mut Artifact,
    previous: &mut Previous,
    check_stopped: &impl Fn(&Layout) -> bool,
) -> Result<Installed> {
    let old_pin = layout
        .policy
        .replaces_sha256
        .as_deref()
        .context("missing approved current artifact")?;
    let directory = &targets.executable.file;
    let name = leaf(&layout.policy.executable);
    let stage = format!(".skillstore-upgrade-{}.tmp", Uuid::new_v4());
    let mut output = new_file(directory, OsStr::new(&stage))?;
    let result = (|| {
        artifact.file.seek(SeekFrom::Start(0))?;
        ensure!(
            copy_hash(&mut artifact.file, &mut output)? == layout.policy.artifact_sha256,
            "candidate changed during copy"
        );
        still_bound(
            &artifact.parent.file,
            leaf(&layout.policy.artifact),
            &artifact.file,
            &artifact.stat,
        )?;
        at::fchmod(&output, Mode::from_bits_retain(0o700))?;
        output.sync_all()?;

        // Retain a private, non-executable copy of the current bytes before changing anything.
        let mut backup = new_file(&state.file, OsStr::new(BACKUP))?;
        previous.file.seek(SeekFrom::Start(0))?;
        ensure!(
            copy_hash(&mut previous.file, &mut backup)? == old_pin,
            "current executable changed"
        );
        backup.sync_all()?;
        state.file.sync_all()?;

        let current = Targets::open(layout)?;
        ensure!(
            current.same_authority(targets, false),
            "installation path changed"
        );
        let old = inspect_previous(layout, &current, old_pin)?;
        ensure!(
            old.inspectable() == previous.inspectable(),
            "installation changed"
        );
        ensure!(
            check_stopped(layout),
            "Skillstore service is not confirmed stopped"
        );
        still_bound(directory, name, &previous.file, &previous.stat)?;
        at::renameat(directory, stage.as_str(), directory, name)?;
        directory.sync_all()?;
        let current = Targets::open(layout)?;
        ensure!(
            current.same_authority(targets, false),
            "installation path changed"
        );
        let facts = current.stages(layout);
        ensure!(
            facts.registry.as_ref() == Some(&previous.registry)
                && facts.unit == Some(previous.unit),
            "installation contents changed"
        );
        Ok(Installed {
            executable: facts
                .executable
                .context("candidate executable unverified")?,
            registry: facts.registry.unwrap(),
            unit: facts.unit.unwrap(),
        })
    })();
    if result.is_err() {
        let _ = at::unlinkat(directory, stage.as_str(), AtFlags::empty());
    }
    result
}
