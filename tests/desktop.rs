#![cfg(target_os = "linux")]

use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

fn app(home: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_soulsteads-agent-manager"))
        .env_clear()
        .env("HOME", home)
        .arg("app")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn headless_app_preserves_local_port_selection_without_launching_legacy_helper() {
    let directory = tempfile::tempdir().unwrap();
    let home = directory.path();
    let bin = home.join(".soulsteads/bin");
    fs::create_dir_all(&bin).unwrap();
    let legacy = bin.join("soulsteads-manager-desktop");
    fs::write(
        &legacy,
        "#!/bin/sh\n/usr/bin/touch \"$HOME/legacy-executed\"\nexit 99\n",
    )
    .unwrap();
    fs::set_permissions(&legacy, fs::Permissions::from_mode(0o700)).unwrap();
    let test = |args: &[&str], expected: u16| {
        let result = app(home, args);
        assert!(result.status.success());
        assert!(
            String::from_utf8_lossy(&result.stdout)
                .contains(&format!("http://127.0.0.1:{expected}/"))
        );
        assert!(!home.join("legacy-executed").exists());
    };
    test(&[], 7810);
    assert!(!home.join(".soulsteads/manager").exists());
    let state = home.join(".soulsteads/manager");
    fs::create_dir(&state).unwrap();
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
    let node = state.join("node.toml");
    fs::write(
        &node,
        "id='local'\n[[resource]]\nid='console'\nkind='manager'\nport=8411\n",
    )
    .unwrap();
    fs::set_permissions(&node, fs::Permissions::from_mode(0o600)).unwrap();
    test(&[], 8411);
    fs::write(state.join("desktop.port"), "8412\n").unwrap();
    fs::set_permissions(
        state.join("desktop.port"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    test(&[], 8412);
    test(&["--port", "8413"], 8413);
    let missing = state.join("open-setup.html");
    let refused = app(
        home,
        &["--port", "8413", "--open-setup", missing.to_str().unwrap()],
    );
    assert!(!refused.status.success());
    assert!(!missing.exists());
    assert!(!state.join("owner-account.json").exists());
    assert!(!home.join("legacy-executed").exists());
}
