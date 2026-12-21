use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
};

fn private_policy_dir() -> tempfile::TempDir {
    // Docker's policy reader requires an owner-only parent, independent of the runner's umask.
    tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap()
}

fn node(config: &str, request: Value) -> Option<Value> {
    let dir = private_policy_dir();
    let file = dir.path().canonicalize().unwrap().join("node.toml");
    fs::write(&file, config).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    request_node(&file, request)
}

fn request_node(file: &Path, request: Value) -> Option<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_soulsteads-agent-manager"))
        .arg("node")
        .arg(file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(request.to_string().as_bytes())
        .unwrap();
    let result = child.wait_with_output().unwrap();
    result
        .status
        .success()
        .then(|| serde_json::from_slice(&result.stdout).unwrap())
}
#[test]
fn manager_is_an_observation_only_port_probe() {
    let policy = "id='local'\n[[resource]]\nid='console'\nkind='manager'\nport=7810\n";
    let request = json!({"op":"inventory","node":"local"});
    let reply = node(policy, request.clone()).expect("starter policy");
    assert_eq!(reply["resources"][0]["actions"], json!([]));
    for extra in ["unit='other.service'", "path='/other'", "agents=['other']"] {
        assert!(node(&format!("{policy}{extra}"), request.clone()).is_none());
    }
}
#[test]
fn inventory_of_registered_resources_only() {
    let config = r#"id="east"
[[resource]]
id="atlas"
kind="home"
path="/private/absent-agent-root"
"#;
    let reply =
        node(config, json!({"op":"inventory","node":"east"})).expect("inventory unavailable");
    assert_eq!(reply["resources"][0]["presence"], "missing");
    assert_eq!(reply["resources"][0]["actions"], json!([]));
    assert!(!reply.to_string().contains("private"));
    assert!(node(config, json!({"op":"inventory","node":"west"})).is_none());
}
#[test]
fn grants_follow_observed_state_and_stale_requests_refuse() {
    let config = r#"id="east"
[[resource]]
id="chat"
kind="messaging"
unit="manager-absent-check.service"
control=true
"#;
    let reply = node(config, json!({"op":"inventory","node":"east"})).expect("unit inventory");
    let chat = &reply["resources"][0];
    assert_eq!(chat["actions"], json!([]));
    assert!(chat["revision"].is_string());
    assert!(
        node(
            &config.replace("manager-absent-check", "*"),
            json!({"op":"inventory","node":"east"})
        )
        .is_none()
    );
}
#[test]
fn checks_are_target_bound_and_output_free() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("config.yaml"), "private-marker").unwrap();
    let config = format!(
        "id='lab'\n[[resource]]\nid='agent'\nkind='hermes'\npath='{}'\ncli='/usr/bin/true'",
        dir.path().display()
    );
    let reply = node(&config, json!({"op":"inventory","node":"lab"})).unwrap();
    let agent = &reply["resources"][0];
    assert_eq!(agent["actions"], json!(["check"]));
    let req =
        json!({"op":"act","node":"lab","id":"agent","action":"check","revision":agent["revision"]});
    assert_eq!(node(&config, req.clone()).unwrap()["outcome"], "passed");
    assert_eq!(
        node(&config.replace("/true", "/false"), req).unwrap()["outcome"],
        "refused"
    );
    assert!(!reply.to_string().contains("private-marker"));
}

#[test]
fn docker_is_opt_in_and_its_policy_grants_are_exact() {
    let policy = "id='local'\n[[resource]]\nid='console'\nkind='manager'\nport=7810\n";
    let request = json!({"op":"docker","node":"local","request":{"kind":"inventory"}});
    let observe = |policy: &str| {
        node(policy, request.clone()).unwrap()["response"]["report"]["status"].clone()
    };
    assert_eq!(observe(policy), "not_enrolled");
    let enrollment = "\n[docker]\nsocket='/nonexistent-operator-fixture/engine.sock'\n";
    let disabled = format!("{policy}{enrollment}");
    assert_eq!(observe(&disabled), "not_enrolled");
    let enabled = format!("{disabled}observe=true\n");
    assert_eq!(observe(&enabled), "unavailable");
    for grant in [
        "[[docker.control]]\nid='short-id'\nactions=['start']\n".into(),
        format!(
            "[[docker.control]]\nid='{}'\nactions=['start','start']\n",
            "a".repeat(64)
        ),
        format!(
            "[[docker.control]]\nid='{}'\nactions=['exec']\n",
            "a".repeat(64)
        ),
    ] {
        assert_eq!(observe(&format!("{enabled}{grant}")), "policy_unavailable");
    }
    assert!(
        node(
            &enabled,
            json!({
                "op":"docker","node":"local","request":{"kind":"inventory","socket":"private.sock"}
            })
        )
        .is_none()
    );
    let action = json!({"op":"docker","node":"local","request":{
        "kind":"act","id":"a".repeat(64),"revision":"b".repeat(64),"action":"restart",
        "ticket":"00000000-0000-4000-8000-000000000001"
    }});
    let reply = node(&enabled, action).unwrap();
    assert_eq!(reply["response"]["outcome"], "refused");
    assert_eq!(reply["response"]["id"], "a".repeat(64));
}

#[test]
fn docker_refuses_a_policy_writable_by_other_accounts() {
    let dir = private_policy_dir();
    let file = dir.path().canonicalize().unwrap().join("node.toml");
    fs::write(&file, "id='local'\n[[resource]]\nid='console'\nkind='manager'\nport=7810\n[docker]\nobserve=true\nsocket='/nonexistent-operator-fixture/engine.sock'\n").unwrap();
    let request = json!({"op":"docker","node":"local","request":{"kind":"inventory"}});
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        request_node(&file, request.clone()).unwrap()["response"]["report"]["status"],
        "unavailable"
    );
    fs::set_permissions(&file, fs::Permissions::from_mode(0o666)).unwrap();
    assert_eq!(
        request_node(&file, request).unwrap()["response"]["report"]["status"],
        "policy_unavailable"
    );
}

#[test]
fn harness_and_forge_use_existing_inventory_without_implicit_controls() {
    let request = json!({"op":"inventory","node":"east"});
    for kind in ["harness", "forge"] {
        let policy = format!(
            "id='east'\n[[resource]]\nid='entry'\nkind='{kind}'\npath='/not-a-test-product-installation'\n"
        );
        let reply = node(&policy, request.clone()).unwrap();
        let item = &reply["resources"][0];
        assert_eq!(item["kind"], kind);
        assert_eq!(item["presence"], "missing");
        assert_eq!(item["actions"], json!([]));
        assert!(node(&format!("{policy}control=true\n"), request.clone()).is_none());
        assert!(node(&format!("{policy}cli='/usr/bin/true'\n"), request.clone()).is_none());
    }
}

#[test]
fn messaging_health_distinguishes_a_real_response_from_an_open_port() {
    for (status, content_type, body, expected) in [
        (
            "200 OK",
            "application/json",
            r#"{"status":"ok","connector":"web","clients":0}"#.to_owned(),
            true,
        ),
        (
            "200 OK",
            "text/html",
            "<h1>Still starting</h1>".to_owned(),
            false,
        ),
        (
            "200 OK",
            "application/json",
            r#"{"status":"ok","connector":"other","clients":0}"#.to_owned(),
            false,
        ),
        (
            "200 OK",
            "application/json",
            r#"{"status":"ok","connector":"web"}"#.to_owned(),
            false,
        ),
        (
            "503 Service Unavailable",
            "application/json",
            r#"{"status":"ok","connector":"web","clients":0}"#.to_owned(),
            false,
        ),
        (
            "302 Found",
            "application/json",
            r#"{"status":"ok","connector":"web","clients":0}"#.to_owned(),
            false,
        ),
        (
            "200 OK",
            "application/json",
            format!(
                "{}{}",
                r#"{"status":"ok","connector":"web","clients":0}"#,
                " ".repeat(4096)
            ),
            false,
        ),
        ("stall", "", String::new(), false),
    ] {
        assert_health_probe(
            "messaging",
            "messaging_web_health",
            "messaging_web_responded",
            status,
            content_type,
            body,
            expected,
        );
    }
}

#[test]
fn messaging_health_is_opt_in_and_only_valid_for_messaging_with_a_port() {
    let request = json!({"op":"inventory","node":"east"});
    let root = "id='east'\n[[resource]]\nid='chat'\n";
    let disabled = node(
        &format!("{root}kind='messaging'\npath='/unused'\n"),
        request.clone(),
    )
    .unwrap();
    assert!(
        disabled["resources"][0]
            .get("messaging_web_responded")
            .is_none()
    );
    for fields in [
        "kind='messaging'\npath='/unused'\n",
        "kind='router'\nport=43210\n",
    ] {
        assert!(
            node(
                &format!("{root}{fields}messaging_web_health=true\n"),
                request.clone()
            )
            .is_none()
        );
    }
}

#[test]
fn hindsight_health_checks_database_readiness_without_credentials() {
    for (status, content_type, body, expected) in [
        (
            "200 OK",
            "application/json",
            r#"{"status":"healthy","database":"connected"}"#.to_owned(),
            true,
        ),
        (
            "200 OK",
            "text/html",
            "<h1>Still starting</h1>".to_owned(),
            false,
        ),
        (
            "200 OK",
            "application/json",
            r#"{"status":"healthy","database":"unavailable"}"#.to_owned(),
            false,
        ),
        (
            "200 OK",
            "application/json",
            r#"{"status":"healthy"}"#.to_owned(),
            false,
        ),
        (
            "503 Service Unavailable",
            "application/json",
            r#"{"status":"healthy","database":"connected"}"#.to_owned(),
            false,
        ),
        (
            "302 Found",
            "application/json",
            r#"{"status":"healthy","database":"connected"}"#.to_owned(),
            false,
        ),
        (
            "200 OK",
            "application/json",
            format!(
                "{}{}",
                r#"{"status":"healthy","database":"connected"}"#,
                " ".repeat(4096)
            ),
            false,
        ),
        ("stall", "", String::new(), false),
    ] {
        assert_health_probe(
            "hindsight",
            "hindsight_health",
            "hindsight_ready",
            status,
            content_type,
            body,
            expected,
        );
    }
}

#[test]
fn hindsight_health_requires_the_hindsight_kind_and_a_port() {
    let request = json!({"op":"inventory","node":"east"});
    let root = "id='east'\n[[resource]]\nid='memory'\n";
    for fields in [
        "kind='hindsight'\npath='/unused'\n",
        "kind='router'\nport=43210\n",
    ] {
        assert!(
            node(
                &format!("{root}{fields}hindsight_health=true\n"),
                request.clone(),
            )
            .is_none()
        );
    }
    let unchecked = node(
        &format!("{root}kind='hindsight'\npath='/unused'\n"),
        request,
    )
    .unwrap();
    assert!(unchecked["resources"][0].get("hindsight_ready").is_none());
}

fn assert_health_probe(
    kind: &str,
    opt_in: &str,
    result_field: &str,
    status: &str,
    content_type: &str,
    body: String,
    expected: bool,
) {
    use std::{
        io::{BufRead, BufReader},
        net::{Ipv4Addr, TcpListener},
        thread,
        time::Duration,
    };

    let status = status.to_owned();
    let content_type = content_type.to_owned();
    let info = format!("{status} {content_type}");
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (mut client, _) = listener.accept().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut lines = BufReader::new(&mut client).lines();
        assert_eq!(lines.next().unwrap().unwrap(), "GET /health HTTP/1.1");
        let headers: Vec<_> = lines
            .map_while(Result::ok)
            .take_while(|line| !line.is_empty())
            .collect();
        assert_eq!(
            headers,
            [
                format!("host: 127.0.0.1:{port}"),
                "connection: close".to_owned()
            ]
        );
        if status == "stall" {
            thread::sleep(Duration::from_millis(800));
            return;
        }
        let _ = write!(
            client,
            "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nLocation: /wrong\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
    });
    let reply = node(
        &format!(
            "id='east'\n[[resource]]\nid='service'\nkind='{kind}'\nport={port}\n{opt_in}=true\n"
        ),
        json!({"op":"inventory","node":"east"}),
    )
    .unwrap();
    server.join().unwrap();
    let item = &reply["resources"][0];
    assert_eq!(item["listening"], true);
    assert_eq!(item[result_field], expected, "{info}");
    assert_eq!(item["actions"], json!([]));
}

#[test]
fn mcp_registry_reports_only_explicit_transport_and_read_only_observations() {
    use std::net::{Ipv4Addr, TcpListener};

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let policy = format!(
        "id='east'\n[[resource]]\nid='search'\nkind='mcp'\nmcp_transport='streamable-http'\nport={port}\nagents=['atlas']\n\
         [[resource]]\nid='notes'\nkind='mcp'\nmcp_transport='stdio'\n"
    );
    let req = json!({"op":"inventory","node":"east"});
    let inventory = node(&policy, req.clone()).unwrap();
    let entries = inventory["resources"].as_array().unwrap();
    let http = entries.iter().find(|e| e["id"] == "search").unwrap();
    let stdio = entries.iter().find(|e| e["id"] == "notes").unwrap();
    assert_eq!(http["mcp_transport"], "streamable-http");
    assert_eq!(http["agents"], json!(["atlas"]));
    assert_eq!(http["listening"], true);
    assert_eq!(stdio["mcp_transport"], "stdio");
    assert!(stdio["listening"].is_null());
    drop(listener);
    let next = node(&policy, req).unwrap();
    assert_eq!(
        next["resources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"] == "search")
            .unwrap()["listening"],
        false
    );
    for item in entries {
        assert_eq!(item["actions"], json!([]));
        assert_eq!(item["presence"], "unconfigured");
    }
    let act = json!({
        "op":"act","node":"east","id":"search","action":"restart","revision":http["revision"],
    });
    let reply = node(&policy, act).unwrap();
    assert_eq!(reply["outcome"], "refused");
}

#[test]
fn mcp_registry_rejects_implicit_execution_and_credentials() {
    let root = "id='east'\n[[resource]]\nid='server'\n";
    for config in [
        "kind='mcp'\n",
        "kind='manager'\nport=9000\nmcp_transport='stdio'\n",
        "kind='mcp'\nmcp_transport='bogus'\n",
        "kind='mcp'\nmcp_transport='stdio'\nport=9000\n",
        "kind='mcp'\nmcp_transport='stdio'\nunit='mock.service'\ncontrol=true\n",
        "kind='mcp'\nmcp_transport='stdio'\ncli='/usr/bin/true'\n",
        "kind='mcp'\nmcp_transport='stdio'\npath='/tmp/config.json'\n",
        "kind='mcp'\nmcp_transport='streamable-http'\nurl='https://example.invalid/mcp?token=private'\n",
        "kind='mcp'\nmcp_transport='stdio'\nenv={SECRET='private'}\n",
    ] {
        assert!(
            node(
                &format!("{root}{config}"),
                json!({"op":"inventory","node":"east"})
            )
            .is_none(),
            "{config}"
        );
    }
}
