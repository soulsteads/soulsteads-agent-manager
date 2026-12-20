#!/usr/bin/env python3
"""Installed Manager and genuine provider tested only inside explicit fixtures."""

from contextlib import contextmanager
from concurrent.futures import ThreadPoolExecutor
from dataclasses import replace
import hashlib
import http.server
import json
import os
from pathlib import Path
import secrets
import sqlite3
import ssl
import subprocess
import sys
import threading
import time
from urllib import request
from uuid import uuid4

from provider_fixture import Bitwarden, personal_provider, synthetic_ssh, verify_fixture_processes_exited
import vaultwarden_ui
import vault


ROOT = vault.ROOT
PROVIDER = "private-vault"
CLI_SHA256 = "35b8adf1738aae8a3887513617855cd6fde7396770e073b1d85018fd52edad26"


@contextmanager
def named_provider():
    # The tested official CLI authenticates DNS names through its TLS proxy
    # adapter. Preserve the original fixture SAN and add the test-only name.
    original = vaultwarden_ui.fixture_tls

    def named_certificate():
        ca, cert, key = original()
        root = vaultwarden_ui.ROOT
        extension = root / "san.conf"
        extension.write_text("subjectAltName=IP:127.0.0.1,DNS:localhost\nextendedKeyUsage=serverAuth\n")
        vaultwarden_ui.execute("issue fixture DNS leaf", ["openssl", "x509", "-req", "-days", "1", "-in", root / "fixture-tls.csr",
                                  "-CA", ca, "-CAkey", root / "fixture-ca.key", "-CAcreateserial", "-extfile", extension, "-out", cert])
        return ca, cert, key

    vaultwarden_ui.fixture_tls = named_certificate
    try:
        with personal_provider() as source:
            yield replace(source, origin=source.origin.replace("127.0.0.1", "localhost"))
    finally:
        vaultwarden_ui.fixture_tls = original


def policy(source, *, origin=None, account=None, ca=None, api_kind="api_secret"):
    path = ROOT / "vault-providers.toml"
    data = f"""[[provider]]
id={json.dumps(PROVIDER)}
label="Private Lab Vault"
kind="vaultwarden"
origin={json.dumps(origin or source.origin)}
address="127.0.0.1"
account_id={json.dumps(account or source.account_id)}
cli={json.dumps(str(source.cli))}
cli_sha256={json.dumps(CLI_SHA256)}
ca_file={json.dumps(str(ca or source.ca_file))}

[[provider.item]]
id={json.dumps(source.api_item_id)}
kind={json.dumps(api_kind)}

[[provider.item]]
id={json.dumps(source.ssh_item_id)}
kind="ssh_private_key"
"""
    path.write_text(data)
    path.chmod(0o600)


def authorize_ssh(public):
    force = ROOT / "force-vault-test"
    (ROOT / "home/authorized").write_text(f'from="127.0.0.1",restrict,command="{force}" {public}\n')


def connect(url, access, session, source, *, status=200, secret=None):
    return vault.change(url, access, session, "connect_provider", status=status, provider=PROVIDER,
                        client_secret=secret or source.client_secret, passphrase=source.master_passphrase)


def memory_home(root=ROOT):
    digest = hashlib.sha256(os.fsencode(str(root.resolve()))).hexdigest()
    return Path("/dev/shm") / f"soulsteads-vault-{os.geteuid()}-{digest}"


def expired_runtime_directories():
    assert not list(memory_home().glob("profile-*")), "provider state survived lock or disconnect"
    assert not list(ROOT.glob(".vault-provider-*")), "provider state appeared in durable Manager storage"


def seed_existing(manager, access, password):
    with vault.fixture.manager_server(manager, ROOT) as url:
        session = vault.change(url, access, None, "initialize", passphrase=password)["session"]
        local = vault.change(url, access, session, "add", kind="api_secret", label="Existing local",
                             secret=secrets.token_urlsafe(24))["records"][0]
        vault.change(url, access, session, "lock")
    return local


def inspect(url, access, session, item, kind, *, status=200):
    return vault.change(url, access, session, "inspect_provider_item", provider=PROVIDER, item_id=item, kind=kind, status=status)


def approve_import(url, access, session, review, label):
    return vault.change(url, access, session, "approve_provider_import", review=review, label=label)


def imported(snapshot, label):
    return next(row for row in snapshot["records"] if row["label"] == label)


def assert_safe(snapshot, source):
    safe = json.dumps(snapshot)
    for value in (source.client_secret, source.master_passphrase, source.api_value, source.ssh_private_key):
        assert value not in safe and json.dumps(value)[1:-1] not in safe, "projected confidential provider data"
    assert "BEGIN OPENSSH PRIVATE KEY" not in safe


def inspect_database(source, iprovider):
    db = ROOT / "vault.db"
    assert db.stat().st_mode & 0o777 == 0o600
    with sqlite3.connect(f"file:{db}?mode=ro", uri=True) as read:
        version = read.execute("PRAGMA user_version").fetchone()[0]
        rows = read.execute("SELECT id,ciphertext FROM records").fetchall()
        binding = read.execute("SELECT provider,item,revoked FROM provider_imports WHERE id=?", [iprovider["id"]]).fetchone()
        assert binding == (PROVIDER, source.api_item_id, 0) and version == 2
    assert all(blob.startswith(b"age-encryption.org/v1\n") for _, blob in rows)
    data = db.read_bytes()
    for value in (source.client_secret, source.master_passphrase, source.api_value, source.ssh_private_key):
        assert value.encode() not in data and json.dumps(value)[1:-1].encode() not in data


def real_lifecycle(manager, access, source, password, local):
    memory_home().mkdir(mode=0o700, exist_ok=True)
    accidental = memory_home() / ("profile-" + str(uuid4()))
    accidental.mkdir(mode=0o700)
    (accidental / "old").touch()
    foreign = memory_home(ROOT / "separate-instance")
    foreign.mkdir(mode=0o700)
    alternate = foreign / ("profile-" + str(uuid4()))
    alternate.mkdir(mode=0o700)
    policy(source)
    authorize_ssh(source.ssh_public_key)
    with vault.fixture.manager_server(manager, ROOT) as url:
        assert not accidental.exists(), "manager startup retained abandoned provider appdata"
        assert alternate.is_dir(), "startup swept a different Manager instance"
        initial = vault.api(url, access)
        assert initial["status"] == "locked" and not initial.get("providers")
        session = vault.change(url, access, None, "unlock", passphrase=password)["session"]
        opened = vault.api(url, access, session=session)
        assert opened["records"] == [local] and opened["providers"][0]["state"] == "disconnected"
        connect(url, access, None, source, status=423)
        inspect(url, access, session, source.api_item_id, "api_secret", status=503)
        connect(url, access, session, source, secret=secrets.token_urlsafe(30), status=503)
        expired_runtime_directories()
        active = connect(url, access, session, source)
        assert active["providers"][0]["state"] == "connected"
        assert active["providers"][0]["origin"] == source.origin
        assert_safe(active, source)
        assert not vault.api(url, access).get("providers")
        inspect(url, access, session, str(uuid4()), "api_secret", status=403)
        inspect(url, access, session, source.api_item_id, "ssh_private_key", status=403)
        observed = inspect(url, access, session, source.api_item_id, "api_secret")
        assert observed["review"]["operation"] == "import" and observed["review"]["fingerprint"] is None
        assert len(observed["records"]) == 1
        assert_safe(observed, source)
        iprovider = imported(approve_import(url, access, session, observed["review"]["id"], "Imported API"), "Imported API")
        inspect_database(source, iprovider)
        vault.change(url, access, session, "approve_provider_import", review=observed["review"]["id"], label="Repeated", status=409)

        review = inspect(url, access, session, source.ssh_item_id, "ssh_private_key")["review"]
        assert review["fingerprint"] == source.ssh_fingerprint
        assert review["item_suffix"] == source.ssh_item_id[-8:]
        key = imported(approve_import(url, access, session, review["id"], "Imported SSH"), "Imported SSH")
        assert key["source"]["state"] == "active"
        vault.inventory(url, access, session, remote=False)
        vault.change(url, access, session, "bind_ssh", machine="fixture-remote", **vault.fields(key))
        vault.inventory(url, access, session, remote=True)
        vault.change(url, access, session, "rotate", **vault.fields(key), secret="invalid", status=409)
        vault.change(url, access, session, "disconnect_provider", provider=PROVIDER)
        expired_runtime_directories()
        vault.inventory(url, access, session, remote=True)
        vault.change(url, access, session, "inspect_provider_refresh", **vault.fields(key), status=503)
        connect(url, access, session, source)

        writer = Bitwarden("rotate-provider-fixture", source.origin, source.account_id)
        writer.connect(source.client_secret, source.master_passphrase)
        try:
            before = vault.change(url, access, session, "inspect_provider_refresh", **vault.fields(key))["review"]
            next_private, next_public, next_fingerprint = synthetic_ssh()
            remote = json.loads(writer.invoke("read old synthetic item", "get", "item", source.ssh_item_id))
            remote["sshKey"] = {"privateKey": next_private, "publicKey": next_public, "keyFingerprint": next_fingerprint}
            writer.invoke("edit exact SSH fixture item", "edit", "item", source.ssh_item_id, item=remote)
            vault.change(url, access, session, "approve_provider_refresh", review=before["id"], status=409)
            vault.inventory(url, access, session, remote=True)
            authorize_ssh(next_public)
            vault.inventory(url, access, session, remote=False)
            review = vault.change(url, access, session, "inspect_provider_refresh", **vault.fields(key))["review"]
            assert review["operation"] == "refresh" and review["fingerprint"] == next_fingerprint
            assert_safe(vault.api(url, access, session=session), source)
            changed = imported(vault.change(url, access, session, "approve_provider_refresh", review=review["id"]), "Imported SSH")
            assert changed["id"] == key["id"] and changed["revision"] != key["revision"]
            vault.inventory(url, access, session, remote=True)

            hold = ROOT / "hold-peer"
            hold.touch()
            with ThreadPoolExecutor(max_workers=1) as pool:
                active = pool.submit(vault.api, url, access, "storage/fixture-remote", {}, session=session, status=423)
                deadline = time.monotonic() + 4
                while not (ROOT / "peer-started").exists() and time.monotonic() < deadline:
                    time.sleep(0.03)
                assert (ROOT / "peer-started").exists(), "approved provider SSH did not reach the actual restricted peer"
                revoked_key = imported(vault.change(url, access, session, "revoke_provider_import", **vault.fields(changed)), "Imported SSH")
                assert revoked_key["source"]["state"] == "revoked"
                active.result(timeout=2)
            hold.unlink()
            vault.inventory(url, access, session, remote=False)
            vault.change(url, access, session, "delete", **vault.fields(revoked_key))
            reviewed = inspect(url, access, session, source.ssh_item_id, "ssh_private_key")["review"]
            changed = imported(approve_import(url, access, session, reviewed["id"], "Imported SSH"), "Imported SSH")
            vault.change(url, access, session, "bind_ssh", machine="fixture-remote", **vault.fields(changed))
            vault.inventory(url, access, session, remote=True)
            writer.invoke("remove exact synthetic provider item", "delete", "item", source.ssh_item_id, "--permanent")
            vault.change(url, access, session, "inspect_provider_refresh", **vault.fields(changed), status=404)
            blocked = imported(vault.api(url, access, session=session), "Imported SSH")
            assert blocked["source"]["state"] == "revoked" and blocked["revision"] != changed["revision"]
            vault.inventory(url, access, session, remote=False)
            vault.change(url, access, session, "bind_ssh", machine="fixture-remote", **vault.fields(blocked), status=404)
        finally:
            writer.close()

        revoked = imported(vault.change(url, access, session, "revoke_provider_import", **vault.fields(iprovider)), "Imported API")
        assert revoked["source"]["state"] == "revoked"
        with sqlite3.connect(f"file:{ROOT / 'vault.db'}?mode=ro", uri=True) as read:
            assert read.execute("SELECT length(ciphertext) FROM records WHERE id=?", [revoked["id"]]).fetchone()[0] == 0
        vault.change(url, access, session, "lock")
        expired_runtime_directories()
        assert vault.api(url, access, "history") == []
    database = ROOT / "vault.db"
    upgraded_digest = hashlib.sha256(database.read_bytes()).digest()
    with vault.fixture.manager_server(vault.fixture.binary("OLD_MANAGER_BIN"), ROOT) as earlier:
        assert vault.api(earlier, access, "fleet")[0]["online"]
        assert vault.api(earlier, access, "history") == []
        vault.api(earlier, access, status=500)
    assert hashlib.sha256(database.read_bytes()).digest() == upgraded_digest
    with vault.fixture.manager_server(manager, ROOT) as url:
        session = vault.change(url, access, None, "unlock", passphrase=password)["session"]
        reopened = vault.api(url, access, session=session)
        assert imported(reopened, "Existing local") == local
        assert imported(reopened, "Imported API")["source"]["state"] == "revoked"
        assert reopened["providers"][0]["state"] == "disconnected"
    alternate.rmdir()
    foreign.rmdir()
    print("PASS real locked-tab provider enrollment, typed imports, encrypted DB, explicit bound SSH use, changed review, refresh, active revocation, source deletion, rollback and restart", flush=True)


def set_trashed(writer, item, trashed):
    verb = "delete" if trashed else "restore"
    writer.invoke("change exact synthetic item's Trash state", verb, "item", item)
    # The write must succeed and the writer's native item state must agree.
    # Manager separately syncs its own profile before each provider lookup.
    rows = json.loads(writer.invoke("read exact Trash state", "list", "items", "--trash"))
    assert any(row["id"] == item and row.get("deletedDate") for row in rows) == trashed


def ordinary_trash(manager, access, source):
    policy(source)
    authorize_ssh(source.ssh_public_key)
    password = secrets.token_urlsafe(32)
    with vault.fixture.manager_server(manager, ROOT) as url:
        session = vault.change(url, access, None, "initialize", passphrase=password)["session"]
        connect(url, access, session, source)
        writer = Bitwarden("authoritative-trash", source.origin, source.account_id)
        writer.connect(source.client_secret, source.master_passphrase)
        try:
            api_review = inspect(url, access, session, source.api_item_id, "api_secret")["review"]
            set_trashed(writer, source.api_item_id, True)
            vault.change(url, access, session, "approve_provider_import", review=api_review["id"], label="Unapproved API", status=404)
            inspect(url, access, session, source.api_item_id, "api_secret", status=404)
            untouched = vault.api(url, access, session=session)
            assert not untouched["records"] and not untouched.get("review")
            set_trashed(writer, source.api_item_id, False)
            assert inspect(url, access, session, source.api_item_id, "api_secret")["review"]["operation"] == "import"

            label = "Fixture Trash SSH"
            def fresh_binding():
                ready = inspect(url, access, session, source.ssh_item_id, "ssh_private_key")["review"]
                credential = imported(approve_import(url, access, session, ready["id"], label), label)
                vault.inventory(url, access, session, remote=False)
                vault.change(url, access, session, "bind_ssh", machine="fixture-remote", **vault.fields(credential))
                vault.inventory(url, access, session, remote=True)
                return credential

            key = fresh_binding()
            review = vault.change(url, access, session, "inspect_provider_refresh", **vault.fields(key))["review"]
            set_trashed(writer, source.ssh_item_id, True)
            vault.change(url, access, session, "approve_provider_refresh", review=review["id"], status=404)
            rejected = vault.api(url, access, session=session)
            revoked = imported(rejected, label)
            assert not rejected.get("review") and not rejected["targets"][0]["credential_id"]
            assert revoked["source"]["state"] == "revoked" and revoked["revision"] != key["revision"]
            assert not revoked["fingerprint"]
            vault.inventory(url, access, session, remote=False)
            vault.change(url, access, session, "bind_ssh", machine="fixture-remote", **vault.fields(revoked), status=404)

            set_trashed(writer, source.ssh_item_id, False)
            assert imported(vault.api(url, access, session=session), label) == revoked
            vault.inventory(url, access, session, remote=False)
            vault.change(url, access, session, "inspect_provider_refresh", **vault.fields(revoked), status=403)
            restored = inspect(url, access, session, source.ssh_item_id, "ssh_private_key")["review"]
            vault.change(url, access, session, "approve_provider_import", review=restored["id"], label=label, status=409)
            vault.change(url, access, session, "delete", **vault.fields(revoked))
            key = fresh_binding()

            set_trashed(writer, source.ssh_item_id, True)
            inspect(url, access, session, source.ssh_item_id, "ssh_private_key", status=404)
            blocked = vault.api(url, access, session=session)
            assert imported(blocked, label)["source"]["state"] == "revoked"
            assert not blocked["targets"][0]["credential_id"] and not blocked.get("review")
            vault.inventory(url, access, session, remote=False)
            assert vault.api(url, access, "history") == []
        finally:
            writer.close()
        vault.change(url, access, session, "lock")
        expired_runtime_directories()
    prior = vault.fixture.binary("PRIOR_PROVIDER_MANAGER_BIN")
    encrypted = hashlib.sha256((ROOT / "vault.db").read_bytes()).digest()
    with vault.fixture.manager_server(prior, ROOT) as url:
        session = vault.change(url, access, None, "unlock", passphrase=password)["session"]
        snapshot = vault.api(url, access, session=session)
        assert imported(snapshot, label)["source"]["state"] == "revoked"
        assert not snapshot["targets"][0]["credential_id"]
        vault.inventory(url, access, session, remote=False)
    assert hashlib.sha256((ROOT / "vault.db").read_bytes()).digest() == encrypted
    print("PASS ordinary Trash denies both review and approval, revokes existing SSH even through the import inspector, and restore requires a new local copy and machine approval", flush=True)
    print("PASS prior V2 rollback retains revoked state and encrypted database bytes", flush=True)


def browser_flow(manager, access, source, *, trash=False, lost=False, offscreen=False, signed_out=False, mutation=None):
    policy(source)
    authorize_ssh(source.ssh_public_key)
    path = ROOT / "provider-fixture.json"
    fields = {"provider": PROVIDER, "client_secret": source.client_secret, "passphrase": source.master_passphrase,
              "api_item": source.api_item_id, "ssh_item": source.ssh_item_id, "ssh_machine": "fixture-remote",
              "trash_browser": trash, "trash_lost_response": lost,
              "trash_offscreen": offscreen, "trash_signed_out": signed_out,
              "mutation": mutation, "mutation_lost": lost, "mutation_signed_out": signed_out}
    path.write_text(json.dumps(fields))
    path.chmod(0o600)
    try:
        with vault.fixture.manager_server(manager, ROOT) as url:
            runner = Path(__file__).with_name("vault-provider.cjs")
            args = [os.environ["VAULT_NODE"], runner, url, ROOT / "key", path]
            if trash or mutation == "refresh":
                writer = Bitwarden("browser-provider-writer", source.origin, source.account_id)
                writer.connect(source.client_secret, source.master_passphrase)
                action = "trash" if trash else "replace-key"
                try:
                    with subprocess.Popen(args) as browser:
                        try:
                            until = time.monotonic() + 140
                            ready = ROOT / f"{action}-ready"
                            while not ready.exists() and browser.poll() is None and time.monotonic() < until:
                                time.sleep(0.05)
                            assert ready.exists(), "browser did not capture old Fleet"
                            if trash:
                                set_trashed(writer, source.ssh_item_id, True)
                            else:
                                private, public, fingerprint = synthetic_ssh()
                                remote = json.loads(writer.invoke("read original synthetic SSH item", "get", "item", source.ssh_item_id))
                                remote["sshKey"] = {"privateKey": private, "publicKey": public, "keyFingerprint": fingerprint}
                                writer.invoke("replace the synthetic provider key", "edit", "item", source.ssh_item_id, item=remote)
                            (ROOT / f"{action}-applied").touch()
                            assert browser.wait(timeout=50) == 0, "installed provider browser acceptance failed"
                        finally:
                            if browser.poll() is None:
                                browser.terminate()
                                browser.wait(timeout=6)
                finally:
                    writer.close()
            else:
                subprocess.run(args, timeout=160, check=True)
            assert vault.api(url, access, "history") == []
    finally:
        path.unlink()


@contextmanager
def https_peer(handler):
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain("/work/fixture-tls.pem", "/work/fixture-tls.key")
    server.socket = context.wrap_socket(server.socket, server_side=True)
    child = threading.Thread(target=server.serve_forever, daemon=True)
    child.start()
    try:
        yield f"https://localhost:{server.server_port}"
    finally:
        server.shutdown()
        server.server_close()
        child.join(4)
        assert not child.is_alive()


def negative_origins(manager, access, source):
    credential_post = threading.Event()
    other_request = threading.Event()
    class Silent(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

    class Other(Silent):
        def do_GET(self):
            other_request.set()
            self.send_error(403)
        do_POST = do_GET

    with https_peer(Other) as other:
        class Front(Silent):
            def do_GET(self):
                reply = b'{"version":"2026.10.1","environment":null,"featureStates":{}}'
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(reply)))
                self.end_headers()
                self.wfile.write(reply)

            def do_POST(self):
                if self.path == "/identity/connect/token":
                    self.rfile.read(min(int(self.headers.get("Content-Length", "0")), 8192))
                    credential_post.set()
                    self.send_response(307)
                    self.send_header("Location", other + "/recipient")
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                else:
                    self.send_error(404)

        with https_peer(Front) as front:
            context = ssl.create_default_context(cafile=source.ca_file)
            try:
                with request.urlopen(other + "/health", context=context, timeout=5):
                    pass
            except Exception:
                pass
            assert other_request.is_set(), "the unapproved TLS peer did not accept the independent control"
            other_request.clear()
            policy(source, origin=front)
            with vault.fixture.manager_server(manager, ROOT) as url:
                session = vault.change(url, access, None, "initialize", passphrase=secrets.token_urlsafe(32))["session"]
                connect(url, access, session, source, status=503)
                assert credential_post.is_set(), "no identity POST arrived at the approved TLS redirect fixture"
                assert not other_request.is_set(), "redirect reached an unapproved TLS peer"
                assert not vault.api(url, access, session=session)["records"]
                expired_runtime_directories()
    print("PASS genuine credential-bearing Bitwarden client redirect refused by exact authority before the unrelated TLS peer received a request", flush=True)


def policy_controls(manager, access, source):
    password = secrets.token_urlsafe(32)
    wrong_ca = Path("/work/wrong-ca.pem")
    vaultwarden_ui.execute("generate unrelated private fixture CA", [
        "openssl", "req", "-new", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
        "-config", "/work/openssl.conf", "-subj", "/CN=Unrelated Manager fixture CA",
        "-keyout", "/work/wrong-ca.key", "-out", wrong_ca])
    policy(source, ca=wrong_ca)
    with vault.fixture.manager_server(manager, ROOT) as url:
        session = vault.change(url, access, None, "initialize", passphrase=password)["session"]
        connect(url, access, session, source, status=503)
        expired_runtime_directories()
        assert not vault.api(url, access, session=session)["records"]

    policy(source, account=str(uuid4()))
    with vault.fixture.manager_server(manager, ROOT) as url:
        session = vault.change(url, access, None, "unlock", passphrase=password)["session"]
        connect(url, access, session, source, status=503)
        expired_runtime_directories()
        assert not vault.api(url, access, session=session)["records"]

    policy(source, api_kind="ssh_private_key")
    authorize_ssh(source.ssh_public_key)
    with vault.fixture.manager_server(manager, ROOT) as url:
        session = vault.change(url, access, None, "unlock", passphrase=password)["session"]
        connect(url, access, session, source)
        inspect(url, access, session, source.api_item_id, "ssh_private_key", status=400)
        assert not vault.api(url, access, session=session)["records"]
        reviewed = inspect(url, access, session, source.ssh_item_id, "ssh_private_key")["review"]
        imported_key = imported(approve_import(url, access, session, reviewed["id"], "Imported policy fixture"), "Imported policy fixture")
        vault.change(url, access, session, "bind_ssh", machine="fixture-remote", **vault.fields(imported_key))
        vault.inventory(url, access, session, remote=True)
        vault.change(url, access, session, "lock")

    (ROOT / "vault-providers.toml").unlink()
    with vault.fixture.manager_server(manager, ROOT) as url:
        session = vault.change(url, access, None, "unlock", passphrase=password)["session"]
        projected = vault.api(url, access, session=session)
        assert not projected.get("providers")
        assert imported(projected, "Imported policy fixture")["source"]["state"] == "policy_changed"
        assert projected["targets"][0]["policy_changed"]
        vault.inventory(url, access, session, remote=False)
        vault.change(url, access, session, "revoke_provider_import", **vault.fields(imported_key))
    print("PASS verified TLS rejects an unrelated CA, account policy refuses wrong identity, typed item mismatch makes no copy, and removing owner provider policy blocks the real SSH grant", flush=True)


def runtime_unavailable(manager, access, source):
    policy(source)
    with vault.fixture.manager_server(manager, ROOT) as url:
        session = vault.change(url, access, None, "initialize", passphrase=secrets.token_urlsafe(32))["session"]
        read = vault.api(url, access, session=session)
        assert read["providers"][0]["state"] == "unavailable"
        connect(url, access, session, source, status=503)
        native = vault.change(url, access, session, "add", kind="api_secret", label="Ordinary local", secret=secrets.token_urlsafe(24))
        assert imported(native, "Ordinary local")["kind"] == "api_secret"
        expired_runtime_directories()
    print("PASS missing memory-backed runtime disables provider entry and leaves the native vault usable", flush=True)


def natural_expiry(manager, access, source):
    policy(source)
    authorize_ssh(source.ssh_public_key)
    with vault.fixture.manager_server(manager, ROOT) as url:
        session = vault.change(url, access, None, "initialize", passphrase=secrets.token_urlsafe(32))["session"]
        login = time.monotonic()
        connected = connect(url, access, session, source)
        duration = connected["providers"][0]["expires_in_seconds"]
        assert 290 <= duration <= 300
        reviewed = inspect(url, access, session, source.ssh_item_id, "ssh_private_key")["review"]
        imported_key = imported(approve_import(url, access, session, reviewed["id"], "Natural expiry SSH"), "Natural expiry SSH")
        vault.change(url, access, session, "bind_ssh", machine="fixture-remote", **vault.fields(imported_key))
        vault.inventory(url, access, session, remote=True)
        while time.monotonic() < login + 285:
            time.sleep(min(25, max(0, login + 285 - time.monotonic())))
        assert vault.api(url, access, session=session)["providers"][0]["state"] == "connected"
        deadline = login + 310
        while time.monotonic() < deadline:
            snapshot = vault.api(url, access, session=session)
            if snapshot["providers"][0]["state"] == "disconnected":
                break
            time.sleep(1)
        else:
            raise AssertionError("provider did not expire on its native five-minute clock")
        assert snapshot["status"] == "unlocked" and time.monotonic() >= login + 299
        expired_runtime_directories()
        inspect(url, access, session, source.api_item_id, "api_secret", status=503)
        vault.inventory(url, access, session, remote=True)
        vault.change(url, access, session, "lock")
    print("PASS unmodified five-minute provider timeout cleaned the native profile; independent local Vault and approved SSH snapshot remained active", flush=True)


def main():
    mode = sys.argv[1]
    manager, port, access, _, _ = vault.setup()
    if mode in ("lean", "lean-browser", "no-provider-browser"):
        with vault.fixture.manager_server(manager, ROOT) as url:
            assert vault.api(url, access)["status"] == ("uninitialized" if mode == "no-provider-browser" else "disabled")
            if mode != "lean":
                subprocess.run([os.environ["VAULT_NODE"], Path(__file__).with_name("vault-provider.cjs"), url, ROOT / "key"], timeout=80, check=True)
        verify_fixture_processes_exited()
        return
    local_password = secrets.token_urlsafe(32)
    local = seed_existing(manager, access, local_password) if mode == "api" else None
    with named_provider() as source:
        with vault.fixture.ssh_server(vault.fixture.tool("sshd"), ROOT, port):
            if mode == "browser" or mode.startswith("trash-browser"):
                browser_flow(manager, access, source, trash=mode != "browser", lost=mode.endswith("-lost"),
                             offscreen="-offscreen" in mode, signed_out="-signed-out" in mode)
            elif mode.startswith("mutation-browser-"):
                mutation = mode.split("-")[2]
                assert mutation in ("revoke", "refresh")
                browser_flow(manager, access, source, mutation=mutation,
                             lost=mode.endswith("-lost"), signed_out="-signed-out" in mode)
            elif mode == "redirect":
                negative_origins(manager, access, source)
            elif mode == "policy":
                policy_controls(manager, access, source)
            elif mode == "runtime-unavailable":
                runtime_unavailable(manager, access, source)
            elif mode == "expiry":
                natural_expiry(manager, access, source)
            elif mode == "trash":
                ordinary_trash(manager, access, source)
            else:
                real_lifecycle(manager, access, source, local_password, local)
    verify_fixture_processes_exited()


if __name__ == "__main__":
    main()
