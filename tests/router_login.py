#!/usr/bin/env python3
"""Test a real Manager and Router on disposable loopback ports and data."""
import hashlib
import http.client
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import tempfile
import time


def ports():
    slots = [socket.socket() for _ in range(4)]
    try:
        for s in slots:
            s.bind(("127.0.0.1", 0))
        return [s.getsockname()[1] for s in slots]
    finally:
        for s in slots:
            s.close()


def call(port, path, expected, *, body=None, key=None, origin=None, vault=None, post=False, timeout=10):
    headers = {"Content-Type": "application/json"}
    if key:
        headers["Authorization"] = "Bearer " + key
    if origin:
        headers["Origin"] = origin
    if vault:
        headers["X-Manager-Vault-Session"] = vault
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=timeout)
    try:
        conn.request("POST" if body is not None or post else "GET", path,
                     None if body is None else json.dumps(body), headers)
        response = conn.getresponse()
        contents = response.read()
        assert response.status == expected, (path, response.status, expected)
        if contents and "application/json" in response.getheader("Content-Type", ""):
            return json.loads(contents)
    finally:
        conn.close()


def ready(proc, port, path):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        assert proc.poll() is None, "fixture process exited"
        try:
            call(port, path, 200)
            return
        except OSError:
            time.sleep(.05)
    raise AssertionError("fixture process not ready")


def main():
    manager = Path(os.environ["MANAGER_BIN"]).resolve(strict=True)
    router = Path(os.environ["ROUTER_BIN"]).resolve(strict=True)
    router_tree = Path(os.environ["ROUTER_SOURCE"]).resolve(strict=True)
    node = os.environ.get("NODE", "node")
    manager_port, router_port, inference, backend = ports()
    manager_origin = f"http://127.0.0.1:{manager_port}"
    router_origin = f"http://127.0.0.1:{router_port}"
    access = secrets.token_hex(32)
    passphrase = "synthetic temporary " + secrets.token_hex(8)
    operator = secrets.token_urlsafe(32)
    with tempfile.TemporaryDirectory(prefix="mr-") as tmp:
        root = Path(tmp).resolve()
        os.umask(0o077)
        for name in ("manager", "home"):
            (root / name).mkdir()
        manager_root = root / "manager"
        (manager_root / "key").write_text(access + "\n")
        state = root / "d"
        mock = root / "inference.key"
        mock.write_text(secrets.token_hex(32))
        policy = root / "policy.yaml"
        policy.write_text((router_tree / "config/audio.loopback.example.yaml").read_text()
            .replace("14821", str(inference)).replace("14822", str(backend))
            .replace("/absolute/private/path/to/voice-client.key", str(mock)))
        node_policy = manager_root / "node.toml"
        node_policy.write_text(f"""id='test-local'
[[resource]]
id='router'
kind='router'
path='{policy}'
port={router_port}
""")
        fleet = manager_root / "fleet.toml"
        local = f"[[machine]]\nid='test-local'\nlocal='{node_policy}'\n"
        fleet.write_text(local)
        env = {"PATH": os.environ["PATH"], "HOME": str(root / "home"),
               "SOULSTEADS_ROUTER_DASHBOARD_PORT": str(router_port),
               "SOULSTEADS_ROUTER_DASHBOARD_STATE_DIR": str(state),
               "SOULSTEADS_ROUTER_DASHBOARD_AUTH": "key",
               "SOULSTEADS_ROUTER_DASHBOARD_MANAGER_ORIGIN": manager_origin}
        logs = (root / "manager.log", root / "router.log")
        with logs[0].open("wb") as manager_log, logs[1].open("wb") as router_log:
            def start_manager():
                return subprocess.Popen([manager, "serve", manager_root, "--port", str(manager_port)],
                                        cwd=root, env=env, stdout=manager_log, stderr=manager_log)
            children = []
            try:
                if os.environ.get("ROUTER_DASHBOARD_FIXTURE") == "1":
                    # Use the explicitly selected Router test executable rather than
                    # the production startup that also binds Unix control sockets.
                    command = [router, "--ignored", "--exact",
                               "dashboard_auth::manager_launch_tests::serve_dashboard_fixture"]
                    env["ROUTER_FIXTURE_POLICY"] = str(policy)
                else:
                    command = [router, policy]
                r = subprocess.Popen(command, cwd=root, env=env, stdout=router_log, stderr=router_log)
                children.append(r)
                ready(r, router_port, "/dashboard")
                call(router_port, "/dashboard/setup/key", 201, origin=router_origin, body={
                    "code": (state / "setup-code").read_text().strip(),
                    "verifier": list(hashlib.sha256(operator.encode()).digest()),
                })
                m = start_manager()
                children.append(m)
                ready(m, manager_port, "/")
                def api(path, expected, **kw):
                    return call(manager_port, "/api/" + path, expected, key=access, origin=manager_origin, **kw)
                unlock = api("vault", 200, body={"op":"initialize", "passphrase":passphrase})["session"]
                record = api("vault", 200, vault=unlock, body={
                    "op":"add", "label":"Fixture Router key", "kind":"api_secret", "secret":operator,
                })["records"][0]["id"]
                m.terminate()
                m.wait(timeout=6)
                binding = local + f"""
[[app]]
node='test-local'
resource='router'
name='Model Router'
url='{router_origin}/dashboard'
router_dashboard_key='{record}'
"""
                fleet.write_text(binding)
                m = start_manager()
                children.append(m)
                ready(m, manager_port, "/")
                assert not api("apps", 200)[0].get("vault_login")
                api("app-login/test-local/router", 404, post=True)
                m.terminate()
                m.wait(timeout=6)
                fleet.write_text(binding + f"router_dashboard_socket='{state / 'launch.sock'}'\n")
                m = start_manager()
                children.append(m)
                ready(m, manager_port, "/")
                apps = api("apps", 200)
                assert apps[0]["vault_login"] and record not in json.dumps(apps)
                assert "launch.sock" not in json.dumps(apps)
                path = state / "launch.sock"
                unlocked = api("vault", 200, body={"op":"unlock", "passphrase":passphrase})["session"]
                path.chmod(0o666)
                try:
                    api("app-login/test-local/router", 502, vault=unlocked, post=True)
                finally:
                    path.chmod(0o600)
                moved = path.with_name("held.sock")
                path.rename(moved)
                try:
                    api("app-login/test-local/router", 502, vault=unlocked, post=True)
                    path.symlink_to(moved.name)
                    api("app-login/test-local/router", 502, vault=unlocked, post=True)
                finally:
                    path.unlink(missing_ok=True)
                    moved.rename(path)
                assert "/dashboard" in apps[0]["url"] and operator not in json.dumps(apps)
                api("app-login/test-local/router", 423, post=True)
                api("app-login/test-local/other", 404, post=True)
                call(manager_port, "/api/app-login/test-local/router", 401, origin=manager_origin, post=True)
                call(manager_port, "/api/app-login/test-local/router", 403, key=access, post=True)
                credentials = root / "synthetic-browser-input"
                credentials.write_text(f"{access}\n{passphrase}\n{operator}\n")
                subprocess.run([node, str(Path(__file__).with_name("router-login.cjs")), manager_origin,
                                router_origin, str(credentials)], check=True, timeout=120)
            finally:
                for child in reversed(children):
                    if child.poll() is None:
                        child.terminate()
                        child.wait(timeout=6)
        assert all(operator.encode() not in log.read_bytes() for log in logs)


if __name__ == "__main__":
    main()
