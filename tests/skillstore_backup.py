#!/usr/bin/env python3
"""Installed Manager initial skill backup fixture under private loopback."""

from base64 import b64decode, b64encode
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, contextmanager
from hashlib import sha256
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
import secrets
import shutil
import socket
import sqlite3
import subprocess
import sys
from threading import Event, Lock, Thread
import time
from urllib.error import HTTPError, URLError
from urllib.request import Request
from uuid import uuid4

import ssh_fleet as fixture
from skillstore import package
from skillstore.remote import RemoteStore

ROOT = fixture.SANDBOX
OWNER = {"fixture-local": "fixture-local-owner", "fixture-remote": "fixture-remote-owner"}


def next_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def author_skill(profile, name):
    profile.mkdir(parents=True, exist_ok=True)
    (profile / "config.yaml").write_text("memory:\n  memory_enabled: false\n")
    (profile / "profile.yaml").write_text("display_name: Actual Hermes Atlas\n")
    result = subprocess.run([
        os.environ["HERMES_PY"], "-B", "/tools/hermes-operation.py", "initial", name, f"INITIAL-{name}",
    ], env={**os.environ, "HERMES_HOME": str(profile)}, capture_output=True, text=True, timeout=25)
    assert result.returncode == 0, "installed Hermes authoring failed"
    assert json.loads(result.stdout.splitlines()[-1])["actual_hermes_tool"] == "skill_manage"


def snapshot(profile):
    return {str(p.relative_to(profile)): (p.lstat().st_mode, p.read_bytes() if p.is_file() else None)
            for p in profile.rglob("*")}


class RegistryRelay:
    def __init__(self, port):
        self.port = port
        self.mode = None
        self.saves = 0
        self.commits = 0
        self.hold_at = None
        self.hold_history_for = None
        self.history_held = Event()
        self.history_release = Event()
        self.lock = Lock()
        self.committed = Event()
        self.release = Event()
        self.calls = []

    @contextmanager
    def serve(self):
        relay = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def do_POST(self):
                assert self.path == "/v1/rpc"
                assert "X-Manager-Vault-Session" not in self.headers
                data = self.rfile.read(int(self.headers["Content-Length"]))
                rpc = json.loads(data)
                operation = rpc["method"]
                relay.calls.append(operation)
                mode = "discard" if (ROOT / "discard-save").exists() else relay.mode
                if operation == "tracked_save":
                    assert rpc["params"]["expected_revision"] == 0
                    with relay.lock:
                        relay.saves += 1
                        ordinal = relay.saves
                    one = ROOT / "discard-save-name"
                    discard_name = False
                    if one.is_file() and mode != "discard":
                        files = package.unpack(b64decode(rpc["params"]["package_b64"]))
                        selected = one.read_text()
                        discard_name = f"name: {selected}" in files["SKILL.md"][0].decode()
                    if mode == "discard" or discard_name:
                        self.connection.shutdown(socket.SHUT_RDWR)
                        return
                if mode == "commit-drop" and relay.committed.is_set() and operation in {
                    "tracked_history", "tracked_package",
                }:
                    self.connection.shutdown(socket.SHUT_RDWR)
                    return
                with closing(http.client.HTTPConnection("127.0.0.1", relay.port, timeout=4)) as upstream:
                    upstream.request("POST", self.path, data, {
                        "Authorization": self.headers["Authorization"],
                        "Content-Type": "application/json",
                    })
                    response = upstream.getresponse()
                    status, reply = response.status, response.read()
                if operation == "tracked_history" and rpc["params"]["name"] == relay.hold_history_for:
                    with relay.lock:
                        hold = not relay.history_held.is_set()
                        relay.history_held.set()
                    if hold:
                        relay.history_release.wait(timeout=3)
                if operation == "tracked_save" and status == 200:
                    assert json.loads(reply)["result"]["revision"] == 1
                    with relay.lock:
                        relay.commits += 1
                    relay.committed.set()
                    if mode == "commit-drop":
                        self.connection.shutdown(socket.SHUT_RDWR)
                        return
                    if mode == "commit-hold" and relay.hold_at in (None, ordinal):
                        relay.release.wait(timeout=8)
                try:
                    self.send_response(status)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Length", str(len(reply)))
                    self.end_headers()
                    self.wfile.write(reply)
                except (BrokenPipeError, ConnectionResetError):
                    pass

        with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
            thread = Thread(target=server.serve_forever)
            thread.start()
            try:
                yield f"http://127.0.0.1:{server.server_port}"
            finally:
                self.release.set()
                self.history_release.set()
                server.shutdown()
                thread.join(5)
                assert not thread.is_alive()


@contextmanager
def registry_server(mode):
    edition = os.environ["SKILLSTORE_EDITION"]
    native = fixture.binary("SKILLSTORE_BIN")
    cli = {"native": native, "portable": "/tools/skillstore/portable", "e1": "/tools/skillstore/e1"}[edition]
    registry = ROOT / "registry"
    fixture.run("initialize private registry", [cli, "init", registry, "--reviewer", "fixture-reviewer"])
    tokens = {}
    owners = dict(OWNER)
    if mode == "api":
        owners["parallel"] = "fixture-parallel-owner"
    for node, owner in owners.items():
        token = ROOT / f"{node}.token"
        fixture.run("issue private own-only token", [cli, "--store", registry, "--kind", "agent",
                                                     "token", owner, "--token-file", token])
        tokens[node] = token
    port = next_port()
    with fixture.process([cli, "--store", registry, "serve", "--host", "127.0.0.1", "--port",
                          str(port), "--private-read"]) as child:
        fixture.wait_for("private registry", child, lambda: fixture.connects(port))
        yield f"http://127.0.0.1:{port}", tokens
    assert not fixture.connects(port)


def stanza(owner, destination, store_id, registry, token, connector, digest, *, profile="atlas", binding=None):
    return f"""
[[skillstore_backup]]
root = "user"
profile = "{profile}"
destination = "{destination}"
binding_id = "{binding or uuid4()}"
executable = "{connector}"
executable_sha256 = "{digest}"
registry = "{registry}"
store_id = "{store_id}"
owner = "{owner}"
credential_file = "{token}"
"""


def endpoint(node):
    return f"skillstore-backup/{node}/user/atlas"


def retained_package(client, owner, name):
    [revision] = client._call("tracked_history", owner=owner, name=name)
    assert revision["revision"] == 1 and revision["saved_by"] == owner
    stored = client._call("tracked_package", owner=owner, name=name, revision=1)
    files = package.unpack(b64decode(stored["package_b64"]))
    restore = ROOT / "restore" / name
    restore.mkdir(parents=True, exist_ok=True)
    archive = restore / "initial.tar.gz"
    completed = subprocess.run([
        fixture.binary("SKILLSTORE_BIN"), "--store", client.url, "tracked", "get", name, "1", archive,
    ], env={**os.environ, "SKILLSTORE_TOKEN": client.token}, capture_output=True,
       text=True, timeout=20)
    assert completed.returncode == 0, "installed tracked get failed"
    restored = package.unpack(archive.read_bytes())
    assert restored == files
    destination = restore / "files"
    package.write_tree(restored, destination)
    assert package.read_tree(destination) == files
    return files


@contextmanager
def namespace(mode):
    assert [name for _, name in socket.if_nameindex()] == ["lo"]
    manager = fixture.binary("MANAGER_BIN")
    old = fixture.binary("OLD_MANAGER_BIN") if mode in {"api", "upgrade", "duplicate"} else None
    port, access, pin, wrong_pin = fixture.configure(ROOT, manager, fixture.binary("SOULSTEADS_BIN"), old)
    if mode == "duplicate":
        helper = ROOT / "test-helper"
        helper.write_text(f"""#!/bin/sh
set -eu
payload=$(/usr/bin/cat)
case "$payload" in
  *'"kind":"authorize"'*)
    if [ -f /mnt/fixture/hold-authorization ]; then
      : > /mnt/fixture/authorization-arrived
      rounds=0
      until [ -f /mnt/fixture/release-authorization ] || [ "$rounds" -ge 100 ]; do
        /usr/bin/sleep 0.05
        rounds=$((rounds + 1))
      done
    fi ;;
esac
printf '%s' "$payload" | {manager} node /mnt/fixture/remote.toml
""")
    pin()
    for name in ("ssh_config", "known_hosts", "remote.toml", "local.toml"):
        (ROOT / name).chmod(0o600)
    connector_dir = ROOT / "connector-bin"
    connector_dir.mkdir(mode=0o700)
    connector = connector_dir / "soulsteads-skillstore"
    shutil.copyfile(fixture.binary("SKILLSTORE_BIN"), connector)
    connector.chmod(0o500)
    digest = sha256(connector.read_bytes()).hexdigest()
    profiles = {}
    with registry_server(mode) as (registry, tokens):
        relay = RegistryRelay(int(registry.rsplit(":", 1)[1]))
        with relay.serve() as endpoint:
            yield from configured_namespace(mode, manager, port, access, pin, wrong_pin,
                                            connector, digest, registry, endpoint, tokens, profiles, relay)


def configured_namespace(mode, manager, port, access, pin, wrong_pin,
                         connector, digest, registry, endpoint, tokens, profiles, relay):
    clients = {}
    for node in OWNER:
        location = node.removeprefix("fixture-")
        hermes = ROOT / f"{location}-hermes"
        profile = hermes / "profiles" / "atlas"
        names = [f"{location}-chosen", f"{location}-declined", f"{location}-second"]
        if mode == "api" and location == "local":
            names += ["local-lost", "local-conflict", "local-drift", "local-pending", "local-concurrent",
                      "local-replace", "local-remaining"]
        for name in names:
            author_skill(profile, name)
            entry = profile / "skills" / "authored" / name / "run.sh"
            entry.write_text("#!/bin/sh\ntouch /mnt/fixture/unexpected-execution\n")
            entry.chmod(0o750)
        sibling = hermes / "profiles" / "sibling"
        author_skill(sibling, f"{location}-sibling")
        profiles[node] = profile, sibling
        client = RemoteStore(registry, tokens[node].read_text().strip())
        clients[node] = client
        policy = ROOT / f"{location}.toml"
        with policy.open("a") as file:
            file.write(f'\n[[hermes_root]]\nid = "user"\npath = "{hermes}"\n')
        (ROOT / f"legacy-{location}.toml").write_text(policy.read_text())
        with policy.open("a") as file:
            file.write(stanza(OWNER[node], "archive", client.info()["store_id"], endpoint, tokens[node], connector, digest))
        if mode == "api" and location == "local":
            parallel = hermes / "profiles" / "parallel"
            author_skill(parallel, "local-parallel")
            profiles["parallel"] = (parallel,)
            actor = "fixture-parallel-owner"
            clients["parallel"] = RemoteStore(registry, tokens["parallel"].read_text().strip())
            with policy.open("a") as file:
                file.write(stanza(actor, "archive", client.info()["store_id"], endpoint,
                                  tokens["parallel"], connector, digest, profile="parallel"))
        fixture.run("exact policy validates", [manager, "check-policy", node, policy])
    before = {node: [snapshot(p) for p in both] for node, both in profiles.items()}
    with fixture.ssh_server(fixture.tool("sshd"), ROOT, port):
        yield manager, access, clients, profiles, pin, wrong_pin, relay
    assert before == {node: [snapshot(p) for p in both] for node, both in profiles.items()}
    assert not (ROOT / "unexpected-execution").exists()
    assert not any(p.name == "skillstore-sync" for both in profiles.values() for profile in both
                   for p in profile.rglob("*"))


def chosen(preview, name):
    [item] = [row for row in preview["items"] if row["name"] == name]
    assert item["status"] == "eligible"
    assert item["file_count"] > 0 and item["total_bytes"] > 0
    return item["candidate_id"]


def api_case(manager, key, clients, profiles, pin, wrong_pin, relay):
    tickets = {}
    with fixture.manager_server(manager, ROOT) as url:
        for node in OWNER:
            location = node.removeprefix("fixture-")
            api = lambda path, body=None, status=200: fixture.api(url, key, path, body, status=status)
            base = endpoint(node)
            destination = base + "/archive"
            assert api(base) == {"destinations": [{"id": "archive"}]}
            preview = api(destination + "/preview")
            assert clients[node]._call("tracked_list", owner=OWNER[node]) == []
            expected = {f"{location}-chosen", f"{location}-declined", f"{location}-second"}
            if location == "local":
                expected.update({"local-lost", "local-conflict", "local-drift", "local-pending", "local-concurrent",
                                 "local-replace", "local-remaining"})
            assert {item["name"] for item in preview["items"]} == expected
            assert "/mnt/fixture" not in json.dumps(preview)
            assert "credential" not in json.dumps(preview) and "registry" not in json.dumps(preview)
            selected = chosen(preview, f"{location}-chosen")
            ticket = str(uuid4())
            tickets[node] = ticket
            intent = {"review": preview["review"], "ticket": ticket, "selected": [selected]}
            api(destination, {**intent, "selected": [selected, selected]}, status=400)
            api(base + "/invalid", intent, status=409)
            assert api(destination, intent)["items"][0]["status"] == "saved"
            api(destination, intent, status=409)
            receipt = api(destination + f"/receipts/{ticket}")
            assert receipt["status"] == "complete" and receipt["items"][0]["status"] == "saved"
            api(f"skillstore-backup/{node}/user/sibling/archive/receipts/{ticket}", status=404)
            want = package.read_tree(profiles[node][0] / "skills" / "authored" / f"{location}-chosen")
            assert retained_package(clients[node], OWNER[node], f"{location}-chosen") == want
            for other in ("declined", "sibling", "second"):
                assert not clients[node]._call("tracked_history", owner=OWNER[node], name=f"{location}-{other}")
        wrong_pin()
        try:
            fixture.api(url, key, endpoint("fixture-remote") + "/archive/preview", status=503)
        finally:
            pin()
        rows = fixture.api(url, key, "history")
        assert {r["ticket"] for r in rows if r["action"] == "skillstore_backup"} == set(tickets.values())
    with fixture.manager_server(manager, ROOT) as url:
        for node, ticket in tickets.items():
            receipt = fixture.api(url, key, endpoint(node) + f"/archive/receipts/{ticket}")
            assert receipt["status"] == "complete" and receipt["items"][0]["status"] == "saved"
    print("PASS exact local and restricted SSH selection, installed r1 bytes, no sibling effects, pin refusal and historical receipt after restart")


def wire_control(manager):
    policy = ROOT / "local.toml"
    claim = {"op": "skillstorebackup", "node": "fixture-local",
             "request": {"kind": "confirm", "target": {"profile": {"root": "user", "profile": "atlas"},
                                                        "destination": "archive"},
                         "revision": {"binding": "b" * 64, "source": "a" * 64, "scope": "c" * 64},
                         "selection": [{"candidate_id": f"{i:064x}", "name": f"long-skill-{i}",
                                        "digest": "sha256:" + "d" * 64} for i in range(32)]}}
    raw = json.dumps(claim).encode()
    assert len(raw) > 4096
    command = [manager, "node", policy]
    for payload in (raw, raw.ljust(16384, b" ")):
        accepted = subprocess.run(command, input=payload, capture_output=True, timeout=8)
        assert accepted.returncode == 0 and json.loads(accepted.stdout)["response"] == {
            "kind": "failure", "failure": "binding_changed",
        }
    rejected = subprocess.run(command, input=raw.ljust(16385, b" "), capture_output=True, timeout=8)
    assert rejected.returncode != 0 and not rejected.stdout
    unrelated = json.dumps({"op": "inventory", "node": "fixture-local"}).encode()
    allowed = subprocess.run(command, input=unrelated.ljust(4096, b" "), capture_output=True, timeout=8)
    blocked = subprocess.run(command, input=unrelated.ljust(4097, b" "), capture_output=True, timeout=8)
    assert allowed.returncode == 0 and blocked.returncode != 0 and not blocked.stdout
    print("PASS exact typed node batch accepts 32 entries and 16 KiB; exceed-by-one and legacy 4 KiB bound")


def upgrade_case(manager, key, clients, profiles):
    baseline = fixture.binary("OLD_MANAGER_BIN")
    policy = {name: ROOT / f"{name}.toml" for name in ("local", "remote")}
    active = {name: path.read_text() for name, path in policy.items()}
    fixture_switch = ROOT / "legacy"

    def version(old):
        for name, path in policy.items():
            path.write_text((ROOT / f"legacy-{name}.toml").read_text() if old else active[name])
        if old:
            fixture_switch.touch()
        else:
            fixture_switch.unlink(missing_ok=True)

    node = "fixture-remote"
    base = endpoint(node) + "/archive"
    version(True)
    try:
        with fixture.manager_server(baseline, ROOT) as url:
            _, remote = fixture.fleet(url, key, True)
            ticket = str(uuid4())
            old_action = {"node": node, "id": "synthetic-home", "revision": remote[0]["revision"],
                          "action": "check", "ticket": ticket}
            assert fixture.api(url, key, "act", old_action)["outcome"] == "passed"
            history = fixture.api(url, key, "history")
            assert len(history) == 1 and history[0]["ticket"] == ticket
        version(False)
        with fixture.manager_server(manager, ROOT) as url:
            fixture.fleet(url, key, True)
            assert fixture.api(url, key, "history") == history
            preview = fixture.api(url, key, base + "/preview")
            receipt_ticket = str(uuid4())
            intent = {"review": preview["review"], "ticket": receipt_ticket,
                      "selected": [chosen(preview, "remote-chosen")]}
            result = fixture.api(url, key, base, intent)
            assert result["items"][0]["status"] == "saved"
            [backup_entry] = [r for r in fixture.api(url, key, "history") if r["action"] == "skillstore_backup"]
            assert backup_entry["backup"] == {"root": "user", "profile": "atlas",
                                             "destination": "archive", "transport": "ssh"}
            fixture_switch.touch()
            policy["remote"].write_text((ROOT / "legacy-remote.toml").read_text())
            try:
                fixture.fleet(url, key, True)
                fixture.api(url, key, base + "/preview", status=503)
            finally:
                version(False)
        version(True)
        with fixture.manager_server(baseline, ROOT) as url:
            fixture.fleet(url, key, True)
            assert fixture.api(url, key, "history") == history
            fixture.api(url, key, base + "/preview", status=404)
        version(False)
        with fixture.manager_server(manager, ROOT) as url:
            trail = base + "/receipts/" + receipt_ticket
            assert fixture.api(url, key, trail) == result
            assert [row for row in fixture.api(url, key, "history") if row["action"] != "skillstore_backup"] == history
        fleet = ROOT / "fleet.toml"
        old_fleet = fleet.read_text()
        try:
            fleet.write_text(old_fleet.split(f"[[machine]]\nid = '{node}'")[0].rstrip() + "\n")
            with fixture.manager_server(manager, ROOT) as url:
                assert fixture.api(url, key, trail) == result
                entry = next(r for r in fixture.api(url, key, "history") if r["ticket"] == receipt_ticket)
                assert entry["backup"]["transport"] == "ssh"
                fixture.api(url, key, base + "/preview", status=404)
                fixture.api(url, key, trail + "/review", {}, status=409)
        finally:
            fleet.write_text(old_fleet)
        expected = package.read_tree(profiles[node][0] / "skills" / "authored" / "remote-chosen")
        assert retained_package(clients[node], OWNER[node], "remote-chosen") == expected
    finally:
        version(False)
    print("PASS V1 upgrade, legacy helper read-only controls, rollback preserving prior Activity, E2 reopen and historical exact receipt with machine removed")


def recovery_case(manager, key, client, profile, relay):
    node = "fixture-local"
    owner = OWNER[node]
    base = endpoint(node) + "/archive"

    def get(url, suffix, status=200):
        return fixture.api(url, key, base + suffix, status=status)

    def post(url, suffix, data=None, status=200):
        return fixture.api(url, key, base + suffix, {} if data is None else data, status=status)

    def new_intent(url, name):
        preview = get(url, "/preview")
        return {"review": preview["review"], "ticket": str(uuid4()), "selected": [chosen(preview, name)]}

    def receipt_path(intent):
        return "/receipts/" + intent["ticket"]

    def registry_history(name):
        return client._call("tracked_history", owner=owner, name=name)

    with fixture.manager_server(manager, ROOT) as url:
        relay.mode = "discard"
        intent = new_intent(url, "local-second")
        count = relay.saves
        result = post(url, "", intent)
        assert result["status"] == "unconfirmed" and not result["can_review_again"]
        assert relay.saves == count + 1 and not registry_history("local-second")
        trail = receipt_path(intent)
        post(url, trail + "/review", status=409)
        post(url, "", intent, status=409)
        assert relay.saves == count + 1
        relay.mode = None
        assert post(url, trail + "/check")["can_review_again"]
        assert relay.saves == count + 1
        retry = post(url, trail + "/review")
        assert [row["candidate_id"] for row in retry["items"]] == intent["selected"]
        attempt = {"review": retry["review"], "attempt": str(uuid4()), "selected": intent["selected"]}
        relay.mode = "discard"
        still_no = post(url, trail + "/reapprove", attempt)
        assert still_no["status"] == "unconfirmed" and not still_no["can_review_again"]
        assert relay.saves == count + 2 and not registry_history("local-second")
        relay.mode = None
        post(url, trail + "/review", status=409)
        assert post(url, trail + "/check")["can_review_again"]
        retry = post(url, trail + "/review")
        attempt = {"review": retry["review"], "attempt": str(uuid4()), "selected": intent["selected"]}
        done = post(url, trail + "/reapprove", attempt)
        assert done["ticket"] == intent["ticket"] and done["items"][0]["status"] == "saved"
        post(url, trail + "/reapprove", attempt, status=409)
        assert relay.saves == count + 3

        relay.mode = "discard"
        conflict = new_intent(url, "local-conflict")
        assert post(url, "", conflict)["status"] == "unconfirmed"
        relay.mode = None
        wanted = package.read_tree(profile / "skills" / "authored" / "local-conflict")
        newer = wanted.copy()
        newer["references/result.md"] = (b"Different initial resource.\n", False)
        for revision, tree in enumerate((newer, wanted)):
            result = client._call("tracked_save", owner=owner, expected_revision=revision,
                                  package_b64=b64encode(package.pack(tree)).decode())
            assert result["revision"] == revision + 1
        [item] = post(url, receipt_path(conflict) + "/check")["items"]
        assert (item["status"], item["initial_revision"], item["head_revision"]) == ("conflict", 1, 2)

        drift = new_intent(url, "local-drift")
        resource = profile / "skills" / "authored" / "local-drift" / "references" / "result.md"
        original = resource.read_bytes()
        count = relay.saves
        try:
            resource.write_bytes(b"Changed between preview and confirmation.\n")
            assert post(url, "", drift)["items"][0]["status"] == "source_changed"
            assert relay.saves == count and not registry_history("local-drift")
        finally:
            resource.write_bytes(original)

        relay.committed.clear()
        relay.mode = "commit-drop"
        lost = new_intent(url, "local-lost")
        assert post(url, "", lost)["status"] == "unconfirmed"
        assert relay.committed.is_set() and len(registry_history("local-lost")) == 1
        relay.mode = None
        assert get(url, receipt_path(lost))["status"] == "unconfirmed"

    before = relay.saves
    with fixture.manager_server(manager, ROOT) as url:
        assert get(url, receipt_path(lost))["status"] == "unconfirmed"
        policy = ROOT / "local.toml"
        original_policy = policy.read_text()
        rebound = next(line for line in original_policy.splitlines() if line.startswith("binding_id"))
        try:
            policy.write_text(original_policy.split("[[skillstore_backup]]", 1)[0])
            calls = len(relay.calls)
            assert fixture.api(url, key, endpoint(node)) == {"destinations": []}
            post(url, receipt_path(lost) + "/check", status=404)
            assert len(relay.calls) == calls and get(url, receipt_path(lost))["status"] == "unconfirmed"
            policy.write_text(original_policy.replace(rebound, 'binding_id = "' + str(uuid4()) + '"', 1))
            post(url, receipt_path(lost) + "/check", status=409)
            assert len(relay.calls) == calls
        finally:
            policy.write_text(original_policy)
        moved = profile.with_name("moved-offline")
        profile.rename(moved)
        try:
            [item] = post(url, receipt_path(lost) + "/check")["items"]
            assert item["status"] == "confirmed" and relay.saves == before
        finally:
            moved.rename(profile)

    relay.mode = "commit-hold"
    relay.committed.clear()
    relay.release.clear()
    with ThreadPoolExecutor(max_workers=1) as pool:
        with fixture.manager_server(manager, ROOT) as url:
            interrupted = new_intent(url, "local-pending")
            future = pool.submit(post, url, "", interrupted)
            assert relay.committed.wait(6), "write did not reach real registry"
            assert get(url, receipt_path(interrupted))["status"] == "pending"
        relay.release.set()
        try:
            future.result(timeout=8)
        except (URLError, ConnectionError, http.client.RemoteDisconnected):
            pass
        else:
            raise AssertionError("Manager did not lose the pending response on restart")
    relay.mode = None
    saves = relay.saves
    with fixture.manager_server(manager, ROOT) as url:
        trail = receipt_path(interrupted)
        assert get(url, trail)["status"] == "unconfirmed"
        assert post(url, trail + "/check")["items"][0]["status"] == "confirmed"
        assert relay.saves == saves and len(registry_history("local-pending")) == 1
    print("PASS explicit unchanged retry, exact r1 conflict despite matching r2, source drift, rebound refusal, source removal, lost ACK and Manager process restart without replay")


def supersession_upgrade_case(manager, key, client, profile, relay):
    # R1 uses the original E2a tables and can record authoritative absence.
    previous_manager = fixture.binary("R1_MANAGER_BIN")
    base = endpoint("fixture-local") + "/archive"
    owner = OWNER["fixture-local"]
    name = "local-chosen"
    resource = profile / "skills" / "authored" / name / "references" / "result.md"
    original = resource.read_bytes()
    ticket = str(uuid4())
    trail = base + "/receipts/" + ticket
    with fixture.manager_server(previous_manager, ROOT) as url:
        preview = fixture.api(url, key, base + "/preview")
        relay.mode = "discard"
        try:
            result = fixture.api(url, key, base, {
                "review": preview["review"], "ticket": ticket, "selected": [chosen(preview, name)],
            })
        finally:
            relay.mode = None
        assert result["status"] == "unconfirmed" and relay.saves == 1 and relay.commits == 0
        before = fixture.api(url, key, trail + "/check", {})
        assert before["items"][0]["head_revision"] == 0 and before["can_review_again"]
    with closing(sqlite3.connect(ROOT / "activity.db")) as db:
        assert "superseded_by" not in {row[1] for row in db.execute("PRAGMA table_info(backup_item)")}

    try:
        with fixture.manager_server(manager, ROOT) as url:
            migrated = fixture.api(url, key, trail)
            assert migrated == {**before, "transport": "local", "last_attempt": ticket}
            resource.write_bytes(b"Changed after an actual R1 receipt and R2 upgrade.\n")
            preview = fixture.api(url, key, base + "/preview")
            successor = str(uuid4())
            current = fixture.api(url, key, base, {
                "review": preview["review"], "ticket": successor, "selected": [chosen(preview, name)],
            })
            assert current["items"][0]["status"] == "saved"
            archive = fixture.api(url, key, trail)
            assert archive["status"] == "superseded" and not archive["can_review_again"]
            assert archive["items"] == [{**before["items"][0], "superseded_by": successor}]
            assert fixture.api(url, key, trail + "/check", {}) == archive
            fixture.api(url, key, trail + "/review", {}, status=409)
            assert len(client._call("tracked_history", owner=owner, name=name)) == 1
        with fixture.manager_server(manager, ROOT) as url:
            assert fixture.api(url, key, trail) == archive
        assert relay.saves == 2 and relay.commits == 1
    finally:
        resource.write_bytes(original)
    print("PASS actual R1 verified-absence journal upgraded to R2, exact old receipt archived with successor, restart and check preserve history without replay")


def changed_intent_case(manager, key, client, profile, relay):
    node = "fixture-local"
    owner = OWNER[node]
    base = endpoint(node) + "/archive"
    resource = profile / "skills" / "authored" / "local-replace" / "references" / "result.md"
    original = resource.read_bytes()

    def api(url, suffix="", body=None, status=200):
        return fixture.api(url, key, base + suffix, body, status=status)

    def new(url, *names):
        preview = api(url, "/preview")
        return {"review": preview["review"], "ticket": str(uuid4()),
                "selected": [chosen(preview, name) for name in names]}

    def stored_items(receipt):
        return {item["name"]: item for item in receipt["items"]}

    def current(name):
        return client._call("tracked_history", owner=owner, name=name)

    try:
        with fixture.manager_server(manager, ROOT) as url:
            original_intent = new(url, "local-replace", "local-remaining")
            trail = "/receipts/" + original_intent["ticket"]
            relay.mode = "discard"
            refused = api(url, body=original_intent)
            relay.mode = None
            assert refused["status"] == "unconfirmed" and not refused["can_review_again"]
            assert not current("local-replace") and not current("local-remaining")
            calls = relay.saves
            blocked = new(url, "local-replace")
            api(url, body=blocked, status=409)
            api(url, "/receipts/" + blocked["ticket"], status=404)
            assert relay.saves == calls
            verified = api(url, trail + "/check", {})
            assert verified["can_review_again"] and all(item["head_revision"] == 0 for item in verified["items"])
            old_review = api(url, trail + "/review", {})
            unchanged = new(url, "local-replace")
            api(url, body=unchanged, status=409)
            assert relay.saves == calls

            resource.write_bytes(b"Changed content under a new deliberate intent.\n")
            api(url, trail + "/review", {}, status=409)
            new_intent = new(url, "local-replace")
            policy = ROOT / "local.toml"
            previous = policy.read_text()
            binding = next(line for line in previous.splitlines() if line.startswith("binding_id"))
            try:
                policy.write_text(previous.replace(binding, 'binding_id = "' + str(uuid4()) + '"', 1))
                api(url, body=new_intent, status=409)
                rebound = new(url, "local-replace")
                api(url, body=rebound, status=409)
                assert api(url, trail) == verified
            finally:
                policy.write_text(previous)
            assert relay.saves == calls

            new_intent = new(url, "local-replace")
            relay.hold_history_for = "local-replace"
            with ThreadPoolExecutor(max_workers=1) as pool:
                in_flight = pool.submit(api, url, trail + "/check", {})
                try:
                    assert relay.history_held.wait(5), "real old check did not reach registry"
                    replacement = api(url, body=new_intent)
                    assert replacement["items"][0]["status"] == "saved"
                finally:
                    relay.history_release.set()
                assert in_flight.result(timeout=8)["items"]
            relay.hold_history_for = None
            assert relay.saves == calls + 1
            old = api(url, trail)
            former = stored_items(old)["local-replace"]
            assert former["digest"] == stored_items(verified)["local-replace"]["digest"]
            assert former["digest"] != replacement["items"][0]["digest"]
            assert former["head_revision"] == 0 and former["superseded_by"] == new_intent["ticket"]
            assert old["can_review_again"] and stored_items(old)["local-remaining"]["head_revision"] == 0
            old_attempt = {"review": old_review["review"], "attempt": str(uuid4()),
                           "selected": [item["candidate_id"] for item in old_review["items"]]}
            api(url, trail + "/reapprove", old_attempt, status=409)
            api(url, body=original_intent, status=409)
            assert relay.saves == calls + 1

        with fixture.manager_server(manager, ROOT) as url:
            assert api(url, trail) == old
            assert api(url, "/receipts/" + new_intent["ticket"]) == replacement
            retried_check = api(url, trail + "/check", {})
            assert stored_items(retried_check)["local-replace"] == former
            continuation = api(url, trail + "/review", {})
            assert [item["name"] for item in continuation["items"]] == ["local-remaining"]
            resumed = api(url, trail + "/reapprove", {"review": continuation["review"], "attempt": str(uuid4()),
                                                     "selected": [item["candidate_id"] for item in continuation["items"]]})
            assert resumed["status"] == "complete" and not resumed["can_review_again"]
            assert stored_items(resumed)["local-replace"] == former
            assert stored_items(resumed)["local-remaining"]["status"] == "saved"
            original_row = next(row for row in fixture.api(url, key, "history")
                                if row["ticket"] == original_intent["ticket"])
            assert original_row["outcome"] == "complete"
            assert len(current("local-replace")) == len(current("local-remaining")) == 1
            assert relay.saves == calls + 2
            expected = package.read_tree(resource.parent.parent)
            assert retained_package(client, owner, "local-replace") == expected
    finally:
        relay.mode = None
        relay.hold_history_for = None
        relay.history_release.set()
        resource.write_bytes(original)
    print("PASS pending/ambiguous and rebound block fresh intent; verified absence allows changed replacement only; in-flight old readback cannot rewrite archive; unaffected same-ticket retry survives restart")


def ownership_case(manager, key, clients, profiles, relay):
    node = "fixture-local"
    owner = OWNER[node]
    remote = "fixture-remote"
    base = endpoint(node) + "/archive"
    parallel = f"skillstore-backup/{node}/user/parallel/archive"
    profile = profiles[node][0]
    current_policy = ROOT / "local.toml"
    credential = ROOT / f"{node}.token"
    original = credential.read_bytes()
    with fixture.manager_server(manager, ROOT) as url:
        api = lambda path, body=None, status=200: fixture.api(url, key, path, body, status=status)
        count = relay.saves

        try:
            credential.write_bytes((ROOT / f"{remote}.token").read_bytes())
            api(base + "/preview", status=403)
            credential.write_bytes(original)
            credential.chmod(0o644)
            api(base + "/preview", status=403)
        finally:
            credential.chmod(0o600)
            credential.write_bytes(original)

        policy = current_policy.read_text()
        store_id = clients[node].info()["store_id"]
        other_id = "store-" + ("0" * 12 if store_id != "store-" + "0" * 12 else "1" * 12)
        try:
            current_policy.write_text(policy.replace(store_id, other_id, 1))
            api(base + "/preview", status=403)
        finally:
            current_policy.write_text(policy)
        try:
            original_mode = profile.stat().st_mode & 0o777
            profile.chmod(0o770)
            api(base + "/preview", status=409)
        finally:
            profile.chmod(original_mode)
        assert count == relay.saves
        api(endpoint(node) + "/unknown/preview", status=404)
        api(f"skillstore-backup/{node}/user/ATLAS", status=400)

        def request(path, name):
            preview = api(path + "/preview")
            return {"review": preview["review"], "ticket": str(uuid4()), "selected": [chosen(preview, name)]}

        first = request(base, "local-concurrent")
        same = request(base, "local-declined")
        sibling = request(parallel, "local-parallel")
        relay.mode = "commit-hold"
        relay.hold_at = count + 1
        relay.committed.clear()
        relay.release.clear()
        try:
            with ThreadPoolExecutor(max_workers=1) as pool:
                active = pool.submit(api, base, first)
                try:
                    assert relay.committed.wait(6), "first profile did not enter the held registry exchange"
                    result = api(base + "/receipts/" + first["ticket"])
                    assert result["status"] == "pending"
                    api(base, same, status=409)
                    independent = api(parallel, sibling)
                    assert independent["items"][0]["status"] == "saved"
                    assert api(base + "/receipts/" + first["ticket"])["status"] == "pending"
                    assert relay.saves == count + 2
                finally:
                    relay.release.set()
                assert active.result(timeout=7)["items"][0]["status"] == "saved"
        finally:
            relay.mode = None
            relay.hold_at = None
        assert len(clients[node]._call("tracked_history", owner=owner, name="local-concurrent")) == 1
        assert not clients[node]._call("tracked_history", owner=owner, name="local-declined")
        assert len(clients["parallel"]._call("tracked_history", owner="fixture-parallel-owner",
                                             name="local-parallel")) == 1
    print("PASS wrong token/store, unsafe file/source, unknown destination and alias refuse with zero saves; exact-target exclusion still allows a distinct simultaneous enrolled profile")


def vault_case(manager, key, client, profile, relay, *, lean=False):
    import vault as vault_fixture

    fleet = ROOT / "fleet.toml"
    port_line = next(line for line in (ROOT / "sshd_config").read_text().splitlines()
                     if line.startswith("Port "))
    port = int(port_line.split()[1])
    host_key = " ".join((ROOT / "host.pub").read_text().split()[:2])
    fleet.write_text(fleet.read_text() + vault_fixture.approved_target(port, host_key))
    node = "fixture-remote"
    owner = OWNER[node]
    base = endpoint(node) + "/archive"
    private = (ROOT / "client").read_text()
    password = secrets.token_urlsafe(32)
    origin_token = (ROOT / f"{node}.token").read_text().strip()
    with fixture.manager_server(manager, ROOT) as url:
        api = vault_fixture.api
        change = vault_fixture.change
        code = 503 if lean else 423
        api(url, key, base + "/preview", status=code)
        api(url, key, "skillstore-install/fixture-remote/preview", status=code)
        assert api(url, key, "history") == [] and not relay.calls
        assert api(url, key, endpoint("fixture-local")) == {"destinations": [{"id": "archive"}]}
        if lean:
            assert api(url, key)["status"] == "disabled"
            assert not (ROOT / "vault.db").exists()
            assert not relay.calls
            print("PASS lean remains available on file-only local transport and denies configured Vault SSH")
            return
        session = change(url, key, None, "initialize", passphrase=password)["session"]
        api(url, key, base + "/preview", session=session, status=403)
        secret = change(url, key, session, "add", kind="api_secret", label="Separate registry credential",
                        secret=secrets.token_urlsafe(32))["records"][0]
        change(url, key, session, "bind_ssh", machine=node, **vault_fixture.fields(secret), status=400)
        records = change(url, key, session, "add", kind="ssh_private_key", label="Fixture SSH",
                         secret=private)["records"]
        ssh_key = next(row for row in records if row["kind"] == "ssh_private_key")
        bound = change(url, key, session, "bind_ssh", machine=node, **vault_fixture.fields(ssh_key))["targets"][0]
        review = api(url, key, base + "/preview", session=session)
        first = {"review": review["review"], "ticket": str(uuid4()), "selected": [chosen(review, "remote-chosen")]}
        api(url, key, base, first, origin=False, session=session, status=403)
        api(url, key, base, first, status=409)
        replacement = change(url, key, None, "unlock", passphrase=password)["session"]
        api(url, key, base, first, session=replacement, status=409)
        assert not relay.saves
        review = api(url, key, base + "/preview", session=replacement)
        first.update(review=review["review"], selected=[chosen(review, "remote-chosen")])
        assert api(url, key, base, first, session=replacement)["items"][0]["status"] == "saved"
        wanted = package.read_tree(profile / "skills" / "authored" / "remote-chosen")
        assert retained_package(client, owner, "remote-chosen") == wanted
        review = api(url, key, base + "/preview", session=replacement)
        pending = {"review": review["review"], "ticket": str(uuid4()), "selected": [chosen(review, "remote-second")]}
        relay.mode = "commit-hold"
        relay.committed.clear()
        relay.release.clear()
        with ThreadPoolExecutor(max_workers=1) as worker:
            call = worker.submit(api, url, key, base, pending, session=replacement)
            try:
                assert relay.committed.wait(7), "real remote save did not commit"
                started = time.monotonic()
                change(url, key, replacement, "unbind_ssh", machine=node, revision=bound["revision"])
                assert call.result(timeout=5)["status"] == "unconfirmed"
                assert time.monotonic() - started < 5
            finally:
                relay.release.set()
        relay.mode = None
        trail = base + "/receipts/" + pending["ticket"]
        api(url, key, trail + "/check", {}, session=replacement, status=403)
        assert api(url, key, trail)["status"] == "unconfirmed"
        change(url, key, replacement, "bind_ssh", machine=node, **vault_fixture.fields(ssh_key))
        saves = relay.saves
        assert api(url, key, trail + "/check", {}, session=replacement)["items"][0]["status"] == "confirmed"
        assert relay.saves == saves and len(client._call("tracked_history", owner=owner, name="remote-second")) == 1
        vault_fixture.encrypted_readback([password, private, replacement, session, origin_token])
        assert not list(ROOT.glob(".vault-ssh-*"))
    print("PASS separate Vault V1 SSH lease and Skillstore token, locked/unapproved states, stale lease refusal, real revocation after dispatch and exact readback without replay")


def duplicate_before_admission(manager, key, client, relay):
    node = "fixture-remote"
    base = endpoint(node) + "/archive"
    disposition = "X-Manager-Backup-Disposition"

    with fixture.manager_server(manager, ROOT) as url:
        def exchange(path, data=None):
            body = json.dumps(data).encode() if data is not None else None
            request = Request(url + "/api/" + path, data=body, headers={
                "Origin": url, "Authorization": "Bearer " + key, "Content-Type": "application/json",
            })
            try:
                with fixture.OPENER.open(request, timeout=10) as response:
                    return response.status, response.headers.get(disposition), json.load(response)
            except HTTPError as error:
                with error:
                    return error.code, error.headers.get(disposition), None

        ticket = str(uuid4())
        payloads = []
        for name in ("remote-chosen", "remote-second"):
            preview = fixture.api(url, key, base + "/preview")
            payloads.append({"review": preview["review"], "ticket": ticket, "selected": [chosen(preview, name)]})
        trail = base + "/receipts/" + ticket
        (ROOT / "hold-authorization").touch()
        with ThreadPoolExecutor(max_workers=1) as pool:
            ongoing = pool.submit(exchange, base, payloads[0])
            try:
                deadline = time.monotonic() + 4
                while not (ROOT / "authorization-arrived").is_file() and time.monotonic() < deadline:
                    time.sleep(0.025)
                assert (ROOT / "authorization-arrived").is_file(), "real pinned SSH authorization was not seen"
                assert exchange(base, payloads[0]) == (409, None, None)
                assert exchange(base, payloads[1]) == (409, None, None)
                assert exchange(trail) == (404, "receipt-absent", None)
                assert relay.saves == relay.commits == 0
            finally:
                (ROOT / "release-authorization").touch()
            code, marker, receipt = ongoing.result(timeout=8)
        assert code == 200 and marker is None and receipt["items"][0]["status"] == "saved"
        assert exchange(base, payloads[1]) == (409, "not-admitted", None)
        assert exchange(trail) == (200, None, receipt)
        assert relay.saves == relay.commits == 1
        assert [item["name"] for item in client._call("tracked_list", owner=OWNER[node])] == ["remote-chosen"]
    print("PASS real pinned SSH held before admission; duplicate on same or distinct review stays unmarked and exact 404 during admission cannot clear ticket; definitive later refusal retains one saved receipt")


def browser_preadmission_case(manager, key, clients, profiles, relay):
    node = "fixture-remote"
    owner = OWNER[node]
    base = endpoint(node) + "/archive"

    def driver(url, scenario):
        result = subprocess.run([os.environ["MANAGER_NODE"], "/source/tests/skillstore-backup.cjs", ROOT, url],
                                env={**os.environ, "MANAGER_BACKUP_SCENARIO": scenario}, timeout=55)
        assert result.returncode == 0, f"browser failed: {scenario}"

    with fixture.manager_server(manager, ROOT) as url:
        driver(url, "offline-new")
        driver(url, "offline-new-unmarked-lookup")
        assert relay.saves == relay.commits == 0
        assert fixture.api(url, key, "history") == []
        preview = fixture.api(url, key, base + "/preview")
        ticket = str(uuid4())
        prior = fixture.api(url, key, base, {
            "review": preview["review"], "ticket": ticket, "selected": [chosen(preview, "remote-second")],
        })
        (ROOT / "historical-ticket").write_text(ticket)
        driver(url, "offline-existing")
        assert fixture.api(url, key, base + "/receipts/" + ticket) == prior
        assert relay.saves == relay.commits == 1
        driver(url, "late-unmarked")
        assert relay.saves == relay.commits == 2
        assert len(fixture.api(url, key, "history")) == 2
    for name in ("remote-chosen", "remote-second"):
        assert retained_package(clients[node], owner, name) == package.read_tree(
            profiles[node][0] / "skills" / "authored" / name)
    print("PASS genuine missing SSH config refusal and exact lookup, retained duplicate ticket, unmarked intermediary and late admission, no automatic resend")


def browser_recovery_regressions(manager, key, clients, relay):
    node = "fixture-remote"
    base = endpoint(node) + "/archive"
    ticket = str(uuid4())

    def driver(url, scenario):
        result = subprocess.run([os.environ["MANAGER_NODE"], "/source/tests/skillstore-backup.cjs", ROOT, url],
                                env={**os.environ, "MANAGER_BACKUP_SCENARIO": scenario}, timeout=55)
        assert result.returncode == 0, f"browser failed: {scenario}"

    with fixture.manager_server(manager, ROOT) as url:
        driver(url, "reject-stale-review")
        assert relay.saves == 0 and fixture.api(url, key, "history") == []
        assert clients["fixture-local"]._call("tracked_list", owner=OWNER["fixture-local"]) == []
        preview = fixture.api(url, key, base + "/preview")
        receipt = fixture.api(url, key, base, {
            "review": preview["review"], "ticket": ticket, "selected": [chosen(preview, "remote-chosen")],
        })
        assert receipt["items"][0]["status"] == "saved" and receipt["transport"] == "ssh"
        (ROOT / "historical-ticket").write_text(ticket)
        driver(url, "existing-ticket")
        driver(url, "recorded-refusal")
        assert relay.saves == 1 and relay.commits == 1

    with closing(sqlite3.connect(ROOT / "activity.db")) as db, db:
        written = db.execute("SELECT time FROM backup_operation WHERE ticket=?", [ticket]).fetchone()[0]
        db.executemany("INSERT INTO activity VALUES (?,?,?,?,?,?,?)", [
            (str(uuid4()), written + i + 1, "fixture-local", "local-marker", "a" * 64, "check", "passed")
            for i in range(200)
        ])
    fleet = ROOT / "fleet.toml"
    previous = fleet.read_text()
    try:
        fleet.write_text(previous.split("[[machine]]\nid = 'fixture-remote'")[0].rstrip() + "\n")
        (ROOT / "historical-ticket").write_text(ticket)
        with fixture.manager_server(manager, ROOT) as url:
            history = fixture.api(url, key, "history")
            assert len(history) == 200 and all(row["ticket"] != ticket for row in history)
            assert all(m["id"] != node for m in fixture.api(url, key, "fleet"))
            trail = base + "/receipts/" + ticket
            assert fixture.api(url, key, trail) == receipt
            fixture.api(url, "0" * 64, trail, status=401)
            fixture.api(url, key, trail.replace("/user/atlas/", "/user/sibling/"), status=404)
            fixture.api(url, key, base + "/preview", status=404)
            fixture.api(url, key, trail + "/review", {}, status=409)
            fixture.api(url, key, base + "/receipts/" + str(uuid4()), status=404)
            driver(url, "removed-bookmark")
            driver(url, "removed-bookmark-offline")
    finally:
        fleet.write_text(previous)
    assert relay.saves == 1 and relay.commits == 1
    assert len(clients[node]._call("tracked_history", owner=OWNER[node], name="remote-chosen")) == 1
    print("PASS refused stale review had no receipt or effect; genuine bookmarked SSH receipt survives removal and aged/unavailable index and displays the original transport")


def later_attempt_case(manager, key, clients, profiles, relay):
    scenario = os.environ["MANAGER_BACKUP_SCENARIO"]
    partial = scenario == "later-partial"
    superseded = scenario == "later-superseded"
    source_changed = scenario == "later-source-changed"
    mixed = scenario == "later-mixed"
    node = "fixture-remote"
    owner = OWNER[node]
    base = endpoint(node) + "/archive"
    expected_writes = {
        "later-terminal": (3, 1), "later-partial": (6, 1),
        "later-delayed-success": (3, 1), "later-superseded": (4, 1),
        "later-source-changed": (2, 0), "later-mixed": (5, 1),
    }[scenario]
    with fixture.manager_server(manager, ROOT) as url:
        result = subprocess.run([os.environ["MANAGER_NODE"], "/source/tests/skillstore-backup.cjs", ROOT, url],
                                check=False, timeout=90)
        assert result.returncode == 0, f"two-tab browser exited {result.returncode}"
        ticket, first_attempt, last_attempt = (ROOT / "later-attempts").read_text().splitlines()
        trail = base + "/receipts/" + ticket
        retained = fixture.api(url, key, trail)
        assert retained["last_attempt"] == last_attempt
        assert retained["status"] == ("superseded" if superseded else "unconfirmed" if partial else "complete")
        assert len(fixture.api(url, key, "history")) == (2 if superseded else 1)
        assert (relay.saves, relay.commits) == expected_writes
        names = [] if source_changed else ["remote-chosen"]
        assert [item["name"] for item in clients[node]._call("tracked_list", owner=owner)] == names
        if source_changed or mixed:
            expected_items = {"remote-chosen": "source_changed"} if source_changed else {
                "remote-chosen": "saved", "remote-second": "source_changed",
            }
            assert {item["name"]: item["status"] for item in retained["items"]} == expected_items
        for skill in names:
            wanted = package.read_tree(profiles[node][0] / "skills" / "authored" / skill)
            if superseded:
                name = "references/result.md"
                wanted[name] = ((ROOT / "later-expected-resource").read_bytes(), wanted[name][1])
            assert retained_package(clients[node], owner, skill) == wanted
    with closing(sqlite3.connect(ROOT / "activity.db")) as db:
        attempts = db.execute(
            "SELECT attempt,state FROM backup_attempt WHERE ticket=? ORDER BY rowid", (ticket,),
        ).fetchall()
        assert attempts == [(ticket, "unconfirmed"), (first_attempt, "unconfirmed"),
                            (last_attempt, "unconfirmed" if partial or superseded else "complete")]
    with fixture.manager_server(manager, ROOT) as url:
        assert fixture.api(url, key, trail) == retained
    assert (relay.saves, relay.commits) == expected_writes
    print(f"PASS exact two-tab receipt survived Manager restart; registry calls and commits {expected_writes}")


def browser_case(manager, key, clients, profiles, relay):
    driver = "/source/tests/skillstore-backup.cjs"
    with fixture.manager_server(manager, ROOT) as url:
        result = subprocess.run([os.environ["MANAGER_NODE"], driver, ROOT, url],
                                check=False, timeout=155)
        assert result.returncode == 0, f"browser exited {result.returncode}"
    saves = relay.saves
    with fixture.manager_server(manager, ROOT) as url:
        result = subprocess.run([os.environ["MANAGER_NODE"], driver, ROOT, url],
                                env={**os.environ, "MANAGER_BACKUP_SCENARIO": "browser-restart"},
                                check=False, timeout=55)
        assert result.returncode == 0, f"restart browser exited {result.returncode}"
    assert relay.saves == saves
    expected = {"fixture-local": {"local-chosen", "local-second"}, "fixture-remote": {"remote-chosen"}}
    for node, owner in OWNER.items():
        names = {row["name"] for row in clients[node]._call("tracked_list", owner=owner)}
        assert names == expected[node], f"unexpected registry effects for {node}"
        for name in sorted(names):
            want = package.read_tree(profiles[node][0] / "skills" / "authored" / name)
            assert retained_package(clients[node], owner, name) == want
    print("PASS exact three browser-selected r1 archives restored; declined and sibling skills untouched; fresh browser reopened exact Activity after Manager process restart with no further save")


def main(mode):
    with namespace(mode) as (manager, key, clients, profiles, pin, wrong_pin, relay):
        if mode == "api":
            wire_control(manager)
            api_case(manager, key, clients, profiles, pin, wrong_pin, relay)
            recovery_case(manager, key, clients["fixture-local"], profiles["fixture-local"][0], relay)
            ownership_case(manager, key, clients, profiles, relay)
            changed_intent_case(manager, key, clients["fixture-local"], profiles["fixture-local"][0], relay)
        elif mode == "upgrade":
            upgrade_case(manager, key, clients, profiles)
        elif mode == "r1-upgrade":
            supersession_upgrade_case(manager, key, clients["fixture-local"], profiles["fixture-local"][0], relay)
        elif mode in {"vault", "lean-vault"}:
            vault_case(manager, key, clients["fixture-remote"], profiles["fixture-remote"][0], relay,
                       lean=mode == "lean-vault")
        elif mode == "browser-recovery":
            browser_recovery_regressions(manager, key, clients, relay)
        elif mode == "browser-preadmission":
            browser_preadmission_case(manager, key, clients, profiles, relay)
        elif mode == "later-attempt":
            later_attempt_case(manager, key, clients, profiles, relay)
        elif mode == "duplicate":
            duplicate_before_admission(manager, key, clients["fixture-remote"], relay)
        else:
            assert mode == "browser"
            browser_case(manager, key, clients, profiles, relay)
    fixture.verify_workers_stopped()


if __name__ == "__main__":
    main(sys.argv[1])
