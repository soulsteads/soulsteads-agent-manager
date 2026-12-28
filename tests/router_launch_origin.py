#!/usr/bin/env python3
"""Actual Manager HTTP checks for direct-only Router Vault launch.

Uses synthetic keys, private disposable state and a missing issuer socket.
The configured HTTPS origin is exercised at its loopback upstream, not via a
real proxy. No Router, Unix listener, provider or external connection starts.
"""
import contextlib
import http.client
import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import time
from urllib.parse import urlsplit

from router_login import ports


def request(port, origin, access, path, *, vault=None, body=None, post=False):
    headers = {"Host": urlsplit(origin).netloc, "Origin": origin,
               "Authorization": "Bearer " + access,
               "Content-Type": "application/json"}
    if vault:
        headers["X-Manager-Vault-Session"] = vault
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=15)
    try:
        conn.request("POST" if post or body is not None else "GET", path,
                     json.dumps(body) if body is not None else None, headers)
        response = conn.getresponse()
        data = response.read()
        return response.status, response.getheader("Content-Security-Policy"), data
    finally:
        conn.close()


@contextlib.contextmanager
def service(binary, root, port, origin, access, *, proxied=False):
    env = {"PATH": os.environ["PATH"], "HOME": str(root)}
    if proxied:
        env["SOULSTEADS_MANAGER_HTTPS_ORIGIN"] = origin
    with (root / "manager.log").open("ab") as log:
        child = subprocess.Popen([binary, "serve", root, "--port", str(port)],
                                 cwd=root, env=env, stdout=log, stderr=log)
        try:
            deadline = time.monotonic() + 15
            while time.monotonic() < deadline:
                assert child.poll() is None, "fixture Manager exited"
                try:
                    assert request(port, origin, access, "/")[0] == 200
                    break
                except OSError:
                    time.sleep(.05)
            else:
                raise AssertionError("fixture Manager was not ready")
            yield
        finally:
            child.terminate()
            try:
                child.wait(timeout=6)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait(timeout=6)


def api(port, origin, access, path, status, **kwargs):
    actual, csp, body = request(port, origin, access, "/api/" + path, **kwargs)
    assert actual == status, (path, actual, status)
    return csp, body


def main():
    binary = Path(os.environ.get("MANAGER_BIN", "target/debug/soulsteads-agent-manager")).resolve(strict=True)
    direct_port, proxy_port, router_port, _ = ports()
    router_url = f"http://127.0.0.1:{router_port}/dashboard"
    router_origin = f"http://127.0.0.1:{router_port}"
    direct_origin = f"http://127.0.0.1:{direct_port}"
    proxy_origin = "https://manager.fixture.invalid"
    access = secrets.token_hex(32)
    synthetic_key = secrets.token_urlsafe(32)
    passphrase = "synthetic temporary " + secrets.token_hex(8)
    with tempfile.TemporaryDirectory(prefix="manager-router-origin-") as tmp:
        root = Path(tmp).resolve()
        os.umask(0o077)
        (root / "key").write_text(access + "\n")
        # The unused router resource and absent issuer never launch a process.
        policy = root / "node.toml"
        policy.write_text(f"id='local'\n[[resource]]\nid='router'\nkind='router'\nport={router_port}\npath='{root / 'unused.yaml'}'\n")
        fleet = root / "fleet.toml"
        machine = f"[[machine]]\nid='local'\nlocal='{policy}'\n"
        fleet.write_text(machine)
        with service(binary, root, direct_port, direct_origin, access):
            _, body = api(direct_port, direct_origin, access, "vault", 200,
                          body={"op": "initialize", "passphrase": passphrase})
            session = json.loads(body)["session"]
            _, body = api(direct_port, direct_origin, access, "vault", 200, vault=session,
                          body={"op": "add", "kind": "api_secret", "label": "Synthetic Router key", "secret": synthetic_key})
            record = json.loads(body)["records"][0]["id"]
        fleet.write_text(machine + f"\n[[app]]\nnode='local'\nresource='router'\nname='Model Router'\nurl='{router_url}'\nrouter_dashboard_key='{record}'\nrouter_dashboard_socket='{root / 'missing' / 'launch.sock'}'\n")
        violations = []
        for port, origin, proxied in ((direct_port, direct_origin, False), (proxy_port, proxy_origin, True)):
            with service(binary, root, port, origin, access, proxied=proxied):
                csp, body = api(port, origin, access, "apps", 200)
                apps = json.loads(body)
                assert len(apps) == 1 and apps[0]["url"] == router_url
                assert record.encode() not in body and b"launch.sock" not in body and synthetic_key.encode() not in body
                connect_src = next(s.strip() for s in csp.split(";") if s.strip().startswith("connect-src "))
                # Check the route independently in locked and unlocked Vault modes.
                expected_locked = 404 if proxied else 423
                locked_status, _, locked = request(port, origin, access, "/api/app-login/local/router", post=True)
                if locked_status != expected_locked or locked:
                    violations.append(("proxy" if proxied else "direct", "locked launch", locked_status))
                _, body = api(port, origin, access, "vault", 200,
                              body={"op": "unlock", "passphrase": passphrase})
                session = json.loads(body)["session"]
                expected = 404 if proxied else 502
                refused_status, _, refused = request(port, origin, access, "/api/app-login/local/router", vault=session, post=True)
                if refused_status != expected or refused:
                    violations.append(("proxy" if proxied else "direct", "unlocked launch", refused_status))
                if bool(apps[0].get("vault_login")) is proxied:
                    violations.append(("proxy" if proxied else "direct", "launch advertisement"))
                if (router_origin in connect_src.split()) is proxied:
                    violations.append(("proxy" if proxied else "direct", "launch CSP"))
        assert synthetic_key.encode() not in (root / "manager.log").read_bytes()
        assert not violations, violations
    print("Direct Router launch listing and locked/missing-issuer refusal preserved; configured HTTPS upstream denies Vault launch even when unlocked.")


if __name__ == "__main__":
    main()
