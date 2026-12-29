#![cfg(target_os = "linux")]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Output},
};
use tempfile::{TempDir, tempdir};

const WHEEL_HASH: &str = "adcb80f7d28a234daa027c2b308b9200ad6b665b67d83d2b8600a95692160ebb";
const DOTENV_HASH: &str = "073c49d7fb901a4825ab4a42bb8c4b18e1a13b7b920344888a6f40dc1f9ae300";
const TEST_DB_SCHEME: &str = "postgresql";
const PREVIEW_DB_USERINFO: &str = "memory:fixture-password";
const REFUSED_DB_USERINFO: &str = "memory:fixture";

struct Host {
    root: TempDir,
}
impl Host {
    fn new() -> Self {
        let root = tempdir().unwrap();
        for p in ["config", "bundle"] {
            fs::create_dir(root.path().join(p)).unwrap();
            fs::set_permissions(root.path().join(p), fs::Permissions::from_mode(0o700)).unwrap();
        }
        // Preview and refusal tests only need an admitted executable. A distro's
        // /usr/bin/true may be a symlink, which the installer correctly rejects.
        private(
            &root.path().join("test-tool"),
            "#!/bin/sh\nexit 99\n",
            0o700,
        );
        private(
            &root.path().join("bundle/requirements.txt"),
            &format!(
                "hindsight-api-slim==1.4.1 --hash=sha256:{WHEEL_HASH}\npython-dotenv==1.2.5 --hash=sha256:{DOTENV_HASH}\n"
            ),
            0o600,
        );
        private(
            &root.path().join("settings.toml"),
            &format!(
                "database = 'postgres'\ndatabase_url = '{TEST_DB_SCHEME}://{PREVIEW_DB_USERINFO}@127.0.0.1:5432/memory'\napi_key = 'synthetic-test-token-23'\nllm_provider = 'none'\nembeddings_provider = 'tei'\nembeddings_url = 'http://127.0.0.1:9080'\n"
            ),
            0o600,
        );
        Self { root }
    }
    fn path(&self, p: &str) -> std::path::PathBuf {
        self.root.path().join(p)
    }
    fn invoke(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_soulsteads-agent-manager"))
            .env_clear()
            .env("HOME", self.root.path())
            .env("XDG_CONFIG_HOME", self.path("config"))
            .env("XDG_RUNTIME_DIR", self.root.path())
            .env("PATH", "/usr/bin:/bin")
            .arg("hindsight")
            .args(args)
            .output()
            .unwrap()
    }
    fn install(&self, extra: &[&str]) -> Output {
        let tool = self.path("test-tool");
        let tool = tool.to_str().unwrap();
        self.invoke(
            &[
                &[
                    "install",
                    "--bundle",
                    self.path("bundle").to_str().unwrap(),
                    "--settings",
                    self.path("settings.toml").to_str().unwrap(),
                    "--uv",
                    tool,
                    "--python",
                    tool,
                    "--port",
                    "17888",
                ][..],
                extra,
            ]
            .concat(),
        )
    }
}
fn private(p: &Path, contents: &str, mode: u32) {
    fs::write(p, contents).unwrap();
    fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
}
fn json(output: Output) -> serde_json::Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(!text.contains("synthetic-test-token-23"));
    serde_json::from_str(&text).unwrap()
}

#[test]
fn status_probes_the_receipt_even_when_the_unit_path_is_unavailable() {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
        time::{Duration, Instant},
    };
    for inaccessible in [false, true] {
        let host = Host::new();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let root = host.path(".soulsteads/hindsight");
        fs::create_dir_all(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        private(
            &root.join("install.json"),
            &serde_json::json!({"schema": 1, "version": "1.4.1", "port": port,
            "database": "postgres", "requirements_sha256": WHEEL_HASH})
            .to_string(),
            0o600,
        );
        let systemd = host.path("config/systemd");
        fs::create_dir(&systemd).unwrap();
        let user = systemd.join("user");
        if inaccessible {
            fs::create_dir(&user).unwrap();
            fs::set_permissions(&user, fs::Permissions::from_mode(0o000)).unwrap();
        } else {
            private(&user, "not a directory", 0o600);
        }
        listener.set_nonblocking(true).unwrap();
        let probe = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                match listener.accept() {
                    Ok((mut conn, _)) => {
                        conn.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
                        let mut request = [0; 4096];
                        let size = conn.read(&mut request).unwrap();
                        assert!(request[..size].starts_with(b"GET /health HTTP/1.1"));
                        let body = r#"{"status":"healthy","database":"connected"}"#;
                        write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                        return true;
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10))
                    }
                    Err(error) => panic!("{error}"),
                }
            }
            false
        });
        let result = host.invoke(&["status"]);
        if inaccessible {
            fs::set_permissions(&user, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let saw_probe = probe.join().unwrap();
        let reported = json(result);
        assert!(saw_probe);
        assert_eq!(reported["loopback_hindsight_healthy"], true);
        assert_eq!(reported["unit_status"], "unavailable");
        assert_eq!(reported["service"], serde_json::Value::Null);
    }
}

#[test]
fn install_preview_is_read_only_and_does_not_expose_credentials() {
    let host = Host::new();
    let report = json(host.install(&[]));
    assert_eq!(report["status"], "preview");
    assert_eq!(report["version"], "1.4.1");
    assert_eq!(report["listen"], "127.0.0.1:17888");
    assert_eq!(report["unit"], "soulsteads-hindsight.service");
    assert_eq!(report["database"], "postgres");
    assert_eq!(report["confirmation"].as_str().unwrap().len(), 64);
    assert!(!host.path(".soulsteads").exists());
    assert!(!host.path("config/systemd").exists());
}

#[test]
fn confirmed_install_requires_an_admitted_user_supervisor_before_writing() {
    let host = Host::new();
    let report = json(host.install(&[]));
    let refused = host.install(&["--confirm", report["confirmation"].as_str().unwrap()]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("systemd user"));
    assert!(!host.path(".soulsteads").exists());
    assert!(!host.path("config/systemd").exists());
}

#[test]
fn install_denies_stale_review_without_writes() {
    let host = Host::new();
    let reviewed = json(host.install(&[]));
    let settings = host.path("settings.toml");
    let contents = fs::read_to_string(&settings).unwrap();
    private(&settings, &contents.replace("9080", "9081"), 0o600);
    let refused = host.install(&["--confirm", reviewed["confirmation"].as_str().unwrap()]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("review changed"));
    assert!(!host.path(".soulsteads").exists());
    assert!(!host.path("config/systemd").exists());
}

#[test]
fn refuses_embedded_and_insecure_postgres_before_writing() {
    let host = Host::new();
    let settings = host.path("settings.toml");
    let accepted = fs::read_to_string(&settings).unwrap();
    let providers = accepted.lines().skip(2).collect::<Vec<_>>().join("\n");
    for db in [
        "database = 'embedded'".to_owned(),
        format!(
            "database = 'postgres'\ndatabase_url = '{TEST_DB_SCHEME}://{REFUSED_DB_USERINFO}@db.example/memory'"
        ),
        format!(
            "database = 'postgres'\ndatabase_url = '{TEST_DB_SCHEME}://{REFUSED_DB_USERINFO}@127.0.0.1/memory?host=db.example'"
        ),
    ] {
        private(&settings, &format!("{db}\n{providers}\n"), 0o600);
        let refused = host.install(&[]);
        assert!(
            !refused.status.success(),
            "accepted unsafe database settings: {db}"
        );
        assert!(String::from_utf8_lossy(&refused.stderr).contains("PostgreSQL"));
        assert!(!host.path(".soulsteads").exists());
    }
}

#[test]
fn rejects_remote_or_unhashed_requirements_and_unsafe_settings_source() {
    let host = Host::new();
    let req = host.path("bundle/requirements.txt");
    let original = fs::read_to_string(&req).unwrap();
    for suffix in [
        "-r /mnt/extra.txt\n",
        "unnamed @ https://example.invalid/pkg.whl\n",
        "other==1.0\n",
    ] {
        private(&req, &(original.clone() + suffix), 0o600);
        let denied = host.install(&[]);
        assert!(!denied.status.success());
        assert!(String::from_utf8_lossy(&denied.stderr).contains("requirements"));
    }
    private(&req, &original, 0o600);
    fs::set_permissions(
        host.path("settings.toml"),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    let denied = host.install(&[]);
    assert!(!denied.status.success());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("private"));
    assert!(!host.path(".soulsteads").exists());
}

#[test]
fn requirements_reject_equivalent_distribution_names() {
    let host = Host::new();
    let req = host.path("bundle/requirements.txt");
    let original = fs::read_to_string(&req).unwrap();
    for aliases in [
        format!(
            "review-fixture==1.0 --hash=sha256:{WHEEL_HASH}\nreview__fixture==1.0 --hash=sha256:{WHEEL_HASH}\n"
        ),
        format!("hindsight--api-slim==1.4.1 --hash=sha256:{WHEEL_HASH}\n"),
        format!("python..dotenv==1.2.5 --hash=sha256:{DOTENV_HASH}\n"),
    ] {
        private(&req, &(original.clone() + &aliases), 0o600);
        let denied = host.install(&[]);
        assert!(!denied.status.success());
        assert!(!host.path(".soulsteads").exists());
        assert!(!host.path("config/systemd").exists());
    }
    for invalid in ["-review", "review_", "___"] {
        let pin = format!("{invalid}==1.0 --hash=sha256:{WHEEL_HASH}\n");
        private(&req, &(original.clone() + &pin), 0o600);
        let denied = host.install(&[]);
        assert!(!denied.status.success());
        assert!(!host.path(".soulsteads").exists());
        assert!(!host.path("config/systemd").exists());
    }
    private(&req, &original, 0o600);
    assert_eq!(json(host.install(&[]))["status"], "preview");
}
