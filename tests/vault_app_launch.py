#!/usr/bin/env python3
"""Test Manager's private issuer transport with disposable protocol peers.

The optional browser driver uses synthetic redemption peers, not a
companion's session implementation. The paired Router test is separate.
"""
import contextlib
import http.client
import http.server
import json
import os
from pathlib import Path
import secrets
import socketserver
import subprocess
import tempfile
import threading
import time
from typing import cast
import uuid

from router_login import call, ports, ready


class IssuerServer(socketserver.UnixStreamServer):
    expected: tuple[str, int, str]
    ticket: str
    received: list[bool]


class Peer(http.server.BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        pass

    def do_POST(self):
        server = cast(IssuerServer, self.server)
        expected_path, expected_port, expected_key = server.expected
        valid = (
            self.path == expected_path
            and self.headers.get("Host") == f"127.0.0.1:{expected_port}"
            and self.headers.get("Authorization") == f"Bearer {expected_key}"
            and self.headers.get("Origin") is None
            and self.headers.get("Content-Length", "0") == "0"
        )
        server.received.append(valid)
        if not valid:
            self.send_error(400)
            return
        body = json.dumps({"ticket": server.ticket}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


@contextlib.contextmanager
def issuer(root, product, port, path, key):
    private = root / product
    private.mkdir(mode=0o700)
    socket = private / "launch.sock"
    with IssuerServer(str(socket), Peer) as server:
        socket.chmod(0o600)
        server.expected = (path, port, key)
        server.ticket = secrets.token_urlsafe(32)
        server.received = []
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield socket, server
        finally:
            server.shutdown()
            worker.join(timeout=5)
            assert not worker.is_alive()


def https_console_request(port, path, expected, key, origin, *, post=False):
    # Exercise the real upstream HTTP listener exactly as configured for a
    # reverse proxy. No external listener, DNS, certificate or proxy is needed.
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    try:
        conn.request("POST" if post else "GET", path, headers={
            "Host": origin.removeprefix("https://"),
            "Origin": origin,
            "Authorization": f"Bearer {key}",
        })
        response = conn.getresponse()
        contents = response.read()
        assert response.status == expected, (path, response.status, expected)
        csp = response.getheader("Content-Security-Policy")
        if contents and "application/json" in response.getheader("Content-Type", ""):
            return json.loads(contents), csp
        return None, csp
    finally:
        conn.close()


@contextlib.contextmanager
def manager(binary, root, port, log, *, https_origin=None):
    env = {"PATH": os.environ["PATH"], "HOME": str(root)}
    if https_origin:
        env["SOULSTEADS_MANAGER_HTTPS_ORIGIN"] = https_origin
    with log.open("ab") as output:
        proc = subprocess.Popen(
            [binary, "serve", root, "--port", str(port)],
            cwd=root,
            env=env,
            stdout=output,
            stderr=output,
        )
        try:
            if not https_origin:
                ready(proc, port, "/")
            else:
                deadline = time.monotonic() + 15
                while time.monotonic() < deadline:
                    assert proc.poll() is None, "HTTPS console fixture exited"
                    try:
                        https_console_request(port, "/", 200, "", https_origin)
                        break
                    except OSError:
                        time.sleep(.05)
                else:
                    raise AssertionError("HTTPS console fixture not ready")
            yield
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=6)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=6)


def check_https_console():
    binary = Path(os.environ["MANAGER_BIN"]).resolve(strict=True)
    port, *app_ports = ports()
    products = dict(zip(("workboard", "skillstore", "messaging"), app_ports, strict=True))
    access = secrets.token_hex(32)
    origin = "https://manager.example.test"
    with tempfile.TemporaryDirectory(prefix="vp-") as temp:
        root = Path(temp).resolve()
        (root / "key").write_text(access + "\n")
        (root / "key").chmod(0o600)
        policy = root / "node.toml"
        policy.write_text("id='fixture'\n")
        policy.chmod(0o600)
        config = f"[[machine]]\nid='fixture'\nlocal='{policy}'\n"
        for product, app_port in products.items():
            config += f"""
[[app]]
node = 'fixture'
resource = '{product}'
name = '{product}'
url = 'http://127.0.0.1:{app_port}/'
[app.vault_launch]
product = '{product}'
credential = '{uuid.uuid4()}'
socket = '{root / product / 'launch.sock'}'
"""
        fleet = root / "fleet.toml"
        fleet.write_text(config)
        fleet.chmod(0o600)
        with manager(binary, root, port, root / "manager.log", https_origin=origin):
            apps, csp = https_console_request(port, "/api/apps", 200, access, origin)
            assert {app["resource"] for app in apps} == set(products)
            for app in apps:
                product = app["resource"]
                assert app["url"] == f"http://127.0.0.1:{products[product]}/"
                assert "vault_login" not in app, product
                assert "vault_login_path" not in app, product
                assert f"http://127.0.0.1:{products[product]}" not in csp.split("connect-src ", 1)[1].split()
                https_console_request(port, f"/api/app-login/fixture/{product}", 404,
                                      access, origin, post=True)
    print("PASS Manager's HTTPS console keeps links manual and denies companion issuance")


def check_browser(origin, access, passphrase):
    if os.environ.get("VAULT_DASHBOARD_BROWSER") == "1":
        subprocess.run(
            ["node", str(Path(__file__).with_name("vault-dashboard.cjs"))],
            input=json.dumps({"origin": origin, "access": access, "passphrase": passphrase}),
            check=True, text=True, timeout=120,
        )


def check_launch_browser(origin, access, passphrase, cases, peers, resources):
    if os.environ.get("VAULT_LAUNCH_BROWSER") == "1":
        subprocess.run(
            ["node", str(Path(__file__).with_name("vault-launch.cjs"))],
            input=json.dumps({
                "origin": origin, "access": access, "passphrase": passphrase,
                "apps": {
                    product: {"port": cases[product][0], "ticket": peers[product].ticket,
                              "resource": resources[product]}
                    for product in ("skillstore", "workboard")
                },
            }),
            check=True, text=True, timeout=180,
        )


def main():
    dashboard_only = os.environ.get("VAULT_DASHBOARD_ONLY") == "1"
    binary = Path(os.environ["MANAGER_BIN"]).resolve(strict=True)
    port, workboard, skillstore, messaging = ports()
    cases = {
        "workboard": (workboard, "/login/manager", "wbv_" + secrets.token_hex(32)),
        "skillstore": (skillstore, "/login/manager", "sks_" + secrets.token_urlsafe(24)),
        "messaging": (messaging, "/workspace/login/manager", "swk_" + secrets.token_urlsafe(32)),
    }
    resources = {"workboard": "workboard", "skillstore": "catalog", "messaging": "messaging"}
    access = secrets.token_hex(32)
    passphrase = "fixture-only " + secrets.token_hex(12)
    origin = f"http://127.0.0.1:{port}"
    with tempfile.TemporaryDirectory(prefix="vl-") as temp, contextlib.ExitStack() as stack:
        root = Path(temp).resolve()
        os.umask(0o077)
        (root / "key").write_text(access + "\n")
        (root / "node.toml").write_text("id='fixture'\n" + "".join(
            f"\n[[resource]]\nid='{resource}'\nkind='{product}'\nunit='fixture-{product}.service'\n"
            for product, resource in resources.items()
        ))
        fleet = root / "fleet.toml"
        local = f"[[machine]]\nid='fixture'\nlocal='{root / 'node.toml'}'\n"
        fleet.write_text(local)
        log = root / "manager.log"

        def api(path, expected, **kw):
            # Vault's real KDF can take longer in a loaded unoptimized build.
            return call(port, "/api/" + path, expected, key=access, origin=origin,
                        timeout=45 if path == "vault" else 10, **kw)

        records = {}
        with manager(binary, root, port, log):
            unlock = api("vault", 200, body={"op": "initialize", "passphrase": passphrase})["session"]
            for product, (_, _, key) in cases.items():
                snapshot = api("vault", 200, vault=unlock, body={
                    "op": "add", "label": product, "kind": "api_secret", "secret": key,
                })
                records[product] = next(row["id"] for row in snapshot["records"] if row["label"] == product)

        peers = {}
        config = local
        for product, (app_port, prefix, key) in cases.items():
            socket = root / product / "launch.sock"
            if not dashboard_only:
                socket, peers[product] = stack.enter_context(
                    issuer(root, product, app_port, prefix + "/issue", key)
                )
            config += f"""
[[app]]
node = 'fixture'
resource = '{resources[product]}'
name = '{product}'
url = 'http://127.0.0.1:{app_port}/'
[app.vault_launch]
product = '{product}'
credential = '{records[product]}'
socket = '{socket}'
"""
            if product == "workboard":
                config += f"""
[[app]]
node = 'fixture'
resource = 'wrong-key'
name = 'Wrong key type'
url = 'http://127.0.0.1:{app_port}/'
[app.vault_launch]
product = 'workboard'
credential = '{records['messaging']}'
socket = '{socket}'
"""
        config += f"""
[[app]]
node = 'fixture'
resource = 'manual-fixture'
name = 'Manual dashboard'
url = 'https://manual.example/'
[[app]]
node = 'fixture'
resource = 'missing-fixture'
name = 'Missing dashboard key'
url = 'http://127.0.0.1:{workboard}/'
[app.vault_launch]
product = 'workboard'
credential = '{uuid.uuid4()}'
socket = '{root / "workboard" / "launch.sock"}'
"""
        fleet.write_text(config)
        with manager(binary, root, port, log):
            apps = {app["resource"]: app for app in api("apps", 200)}
            assert "dashboard_sign_ins" not in api("vault", 200)
            snapshot = api("vault", 200, body={"op": "unlock", "passphrase": passphrase})
            unlock = snapshot["session"]
            sign_ins = {row["name"]: row for row in snapshot["dashboard_sign_ins"]}
            assert sign_ins["Manual dashboard"]["state"] == "manual"
            assert sign_ins["Missing dashboard key"]["state"] == "missing_credential"
            assert "credential_label" not in sign_ins["Missing dashboard key"]
            assert sign_ins["workboard"] == {
                "machine": "fixture", "name": "workboard", "state": "credential_linked",
                "credential_label": "workboard",
            }
            assert "launch.sock" not in json.dumps(sign_ins)
            assert all(key not in json.dumps(sign_ins) for _, _, key in cases.values())
            assert api("vault", 200, vault=unlock)["dashboard_sign_ins"] == snapshot["dashboard_sign_ins"]
            if dashboard_only:
                check_browser(origin, access, passphrase)
                print("PASS dashboard metadata view without private issuer sockets")
                return
            api("app-login/fixture/wrong-key", 422, post=True, vault=unlock)
            assert all(not peer.received for peer in peers.values())
            for product, (_, prefix, key) in cases.items():
                binding = apps[resources[product]]
                assert binding["vault_login"] is True
                assert binding["vault_login_path"] == prefix + "/redeem"
                assert records[product] not in json.dumps(apps)
                assert key not in json.dumps(apps)
                path = "app-login/fixture/" + resources[product]
                api(path, 423, post=True)
                assert api(path, 200, post=True, vault=unlock) == {"ticket": peers[product].ticket}
                assert peers[product].received == [True]
            assert "launch.sock" not in json.dumps(apps)
            check_browser(origin, access, passphrase)
            check_launch_browser(origin, access, passphrase, cases, peers, resources)
        log_bytes = log.read_bytes()
        for _, _, key in cases.values():
            assert key.encode() not in log_bytes
        for peer in peers.values():
            assert peer.ticket.encode() not in log_bytes
    print("PASS Manager local issuer transport and key-type isolation (three protocol peers)")


if __name__ == "__main__":
    check_https_console()
    main()
