use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::Path,
    process::{Command, Stdio},
};

const MANAGER: &str = env!("CARGO_BIN_EXE_soulsteads-agent-manager");
const INITIAL: &str =
    "plugins:\n  enabled: [reporting]\n  disabled: []\nprivate: hidden_fixture_value\n";
const DISABLED: &str =
    "plugins:\n  enabled: []\n  disabled: [reporting]\nprivate: hidden_fixture_value\n";

fn node(policy: &Path, resource: &str, request: Value) -> Value {
    let mut child = Command::new(MANAGER)
        .arg("node")
        .arg(policy)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    write!(
        child.stdin.take().unwrap(),
        "{}",
        json!({
            "op": "hermesplugins", "node": "local", "resource": resource, "request": request,
        })
    )
    .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{:?}", out);
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn inventories_and_disables_only_the_selected_enrolled_profile() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let root = base.join("hermes");
    let first = root.join("profiles/first");
    let second = root.join("profiles/second");
    let cli = base.join("hermes-fixture");
    let policy = base.join("node.toml");
    for home in [&first, &second] {
        let folder = home.join("plugins/reporting");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)
            .unwrap();
        fs::write(home.join("config.yaml"), INITIAL).unwrap();
        fs::set_permissions(home.join("config.yaml"), fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(
            folder.join("plugin.yaml"),
            "name: reporting\nkind: standalone\ndescription: hidden_fixture_manifest\n",
        )
        .unwrap();
        fs::set_permissions(
            folder.join("plugin.yaml"),
            fs::Permissions::from_mode(0o600),
        )
        .unwrap();
    }
    fs::write(
        &cli,
        format!(
            r#"#!/bin/sh
set -eu
test "$HERMES_SAFE_MODE" = 1
test "$HERMES_NONINTERACTIVE" = 1
test "$HERMES_HOME" = '{}'
test "$#" = 3
test "$1 $2 $3" = 'plugins disable reporting'
cat > "$HERMES_HOME/config.yaml" <<'YAML'
{}YAML
"#,
            first.display(),
            DISABLED
        ),
    )
    .unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(
        &policy,
        format!(
            r#"id = "local"
[[hermes_root]]
id = "user"
path = '{}'
[[resource]]
id = "first"
kind = "hermes"
path = '{}'
cli = '{}'
hermes_plugins = {{ root = "user", profile = "first", disable = true }}
[[resource]]
id = "second"
kind = "hermes"
path = '{}'
hermes_plugins = {{ root = "user", profile = "second" }}
"#,
            root.display(),
            first.display(),
            cli.display(),
            second.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&policy, fs::Permissions::from_mode(0o600)).unwrap();

    let check = Command::new(MANAGER)
        .arg("check-policy")
        .arg("local")
        .arg(&policy)
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    let left = node(&policy, "first", json!({"action":"list"}));
    let right = node(&policy, "second", json!({"action":"list"}));
    assert_eq!(left["outcome"], "listed");
    assert_eq!(
        left["plugins"],
        json!([{"id":"reporting","status":"enabled","can_disable":true}])
    );
    assert_eq!(right["plugins"][0]["can_disable"], false);
    assert!(!left.to_string().contains("hidden_fixture"));
    assert_eq!(
        node(
            &policy,
            "second",
            json!({
                "action":"disable","plugin":"reporting","revision":right["revision"]
            })
        )["outcome"],
        "refused"
    );
    fs::write(
        first.join("config.yaml"),
        format!("{INITIAL}# changed elsewhere\n"),
    )
    .unwrap();
    assert_eq!(
        node(
            &policy,
            "first",
            json!({
                "action":"disable","plugin":"reporting","revision":left["revision"]
            })
        )["outcome"],
        "stale"
    );
    let current = node(&policy, "first", json!({"action":"list"}));
    let result = node(
        &policy,
        "first",
        json!({
            "action":"disable","plugin":"reporting","revision":current["revision"]
        }),
    );
    assert_eq!(result["outcome"], "verified");
    assert_eq!(
        result["plugins"],
        json!([{"id":"reporting","status":"disabled","can_disable":false}])
    );
    assert_eq!(
        fs::read_to_string(first.join("config.yaml")).unwrap(),
        DISABLED
    );
    assert!(first.join("plugins/reporting/plugin.yaml").is_file());
    assert_eq!(
        fs::read_to_string(second.join("config.yaml")).unwrap(),
        INITIAL
    );
}
