#!/usr/bin/env python3
"""Opt-in Linux E2E; no sudo, installed service, or real account SSH config.

    TMPDIR=/absolute/private/scratch MANAGER_BIN=/absolute/manager \
        SOULSTEADS_BIN=/absolute/soulsteads python3 tests/ssh_fleet.py

Requires Bubblewrap with unprivileged namespaces, OpenSSH (sshd usable as the
current UID), Git, Python 3, and the two built/installed executables. Bubblewrap
provides loopback-only networking and a private PID namespace; only the temporary
fixture directory is writable on the host. This does not run any agent harness.
Set WORKBOARD_ARCHIVE to a pinned official release archive to add SSH install
acceptance. Set WORKBOARD_BROWSER_NODE, NODE_PATH and CHROMIUM_BIN as well to
confirm the install from Manager's Software view using Playwright.
"""

from contextlib import ExitStack, contextmanager
import json
import os
from pathlib import Path
import re
import secrets
import shlex
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
from urllib import error, request
import uuid


LOOPBACK = "127.0.0.1"
SYSTEM_PATH = "/usr/sbin:/usr/bin:/sbin:/bin"
USER = "sam-fixture"
ALIAS = "fixture-ssh"
SANDBOX = Path("/mnt/fixture")
OPENER = request.build_opener(request.ProxyHandler({}))


class TestFailure(RuntimeError):
    pass


def require(condition, message):
    if not condition:
        raise TestFailure(message)


def tool(name):
    path = shutil.which(name, path=SYSTEM_PATH)
    require(path, f"missing prerequisite: {name}")
    return path


def binary(name):
    value = Path(os.environ.get(name, ""))
    require(value.is_absolute() and value.is_file() and os.access(value, os.X_OK),
            f"set {name} to an absolute executable path")
    # In particular, preserve a venv entry point's spelling.
    return value


def quoted(value):
    return json.dumps(str(value), ensure_ascii=False)


def run(label, argv, *, stdin=None, status=0):
    result = subprocess.run(argv, input=stdin, capture_output=True, text=True, timeout=35)
    # Never print child transcripts, private tokens, keys or fingerprints.
    require(result.returncode == status, f"{label} exited {result.returncode}, expected {status}")
    return result


def connects(port):
    try:
        with socket.create_connection((LOOPBACK, port), timeout=0.25):
            return True
    except ConnectionRefusedError:
        return False


def wait_for(label, proc, probe):
    deadline = time.monotonic() + 8
    while time.monotonic() < deadline:
        require(proc.poll() is None, f"{label} exited during startup ({proc.returncode})")
        value = probe()
        if value:
            return value
        time.sleep(0.03)
    raise TestFailure(f"{label} startup timed out")


@contextmanager
def process(argv, *, stdout=subprocess.DEVNULL):
    child = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=stdout,
                             stderr=subprocess.DEVNULL, start_new_session=True)
    try:
        yield child
    finally:
        if child.poll() is None:
            child.terminate()
            try:
                child.wait(timeout=5)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait(timeout=5)
                raise TestFailure("fixture process required forced shutdown")
        require(child.poll() is not None, "fixture process was not reaped")


@contextmanager
def ssh_server(sshd, root, port):
    run("sshd configuration preflight", [sshd, "-t", "-f", root / "sshd_config"])
    owns_listener = False
    try:
        with process([sshd, "-D", "-e", "-f", root / "sshd_config"]) as child:
            wait_for("sshd", child, lambda: connects(port))
            owns_listener = True
            yield
    finally:
        if owns_listener:
            require(not connects(port), "fixture sshd still listening after shutdown")


@contextmanager
def manager_server(manager, root):
    port = None
    try:
        with (root / "manager.stdout").open("w") as stdout:
            with process([manager, "serve", root, "--port", "0"], stdout=stdout) as child:
                url = wait_for("Manager", child, lambda: (root / "manager.stdout").read_text().strip())
                match = re.fullmatch(r"http://127\.0\.0\.1:([0-9]+)", url)
                require(match, "Manager did not publish an IPv4 loopback address")
                port = int(match[1])
                yield url
    finally:
        if port is not None:
            require(not connects(port), "Manager still listening after shutdown")


def api(url, token, path, body=None, *, status=200):
    data = None if body is None else json.dumps(body).encode()
    req = request.Request(url + "/api/" + path, data=data, headers={
        "Origin": url, "Authorization": "Bearer " + token, "Content-Type": "application/json",
    })
    try:
        with OPENER.open(req, timeout=45) as res:
            require(res.status == status, f"/api/{path} returned {res.status}, expected {status}")
            return json.load(res)
    except error.HTTPError as exc:
        exc.close()
        require(exc.code == status, f"/api/{path} returned {exc.code}, expected {status}")
        return None


def fleet(url, token, remote_online):
    rows = api(url, token, "fleet")
    require([(m["id"], m["transport"], m["online"]) for m in rows] == [
        ("fixture-local", "local", True), ("fixture-remote", "ssh", remote_online),
    ], "unexpected machine IDs, transports or online states")
    local, remote = (m["resources"] for m in rows)
    require([(r["id"], r["kind"], r["presence"], r["actions"]) for r in local]
            == [("local-marker", "gateway", "present", [])], "wrong local inventory")
    require([(r["id"], r["kind"], r["presence"], r["actions"]) for r in remote]
            == ([("synthetic-home", "home", "present", ["check"])] if remote_online else []),
            "wrong SSH inventory")
    return local, remote


def configure(root, manager, cli, old_manager=None):
    home = root / "synthetic-home"
    run("native Home create", [cli, "create", "synthetic-home", "--runtime", "codex",
                              "--no-skills", "--path", home])

    # Witness the exact check argv and delegate to the actual installed CLI.
    # Save its actual report so exit zero with needs-review cannot pass the fixture.
    checker = root / "check-home"
    shell = shlex.quote
    checker.write_text(f"""#!/bin/sh
set -eu
[ "$#" -eq 3 ] && [ "$1" = verify ] && [ "$2" = --no-credential-check ] \\
    && [ "$3" = {shell(str(home))} ] || exit 64
printf '%s\\n' verify >> {shell(str(root / 'native-invocations'))}
exec {shell(str(cli))} "$@" > {shell(str(root / 'native-report.json'))}
""")
    checker.chmod(0o700)
    (root / "remote.toml").write_text(f"""id = 'fixture-remote'
[[resource]]
id = 'synthetic-home'
kind = 'home'
path = {quoted(home)}
cli = {quoted(checker)}
""")
    (root / "marker").touch()
    (root / "local.toml").write_text(f"""id = 'fixture-local'
[[resource]]
id = 'local-marker'
kind = 'gateway'
path = {quoted(root / 'marker')}
""")
    (root / "fleet.toml").write_text(f"""[[machine]]
id = 'fixture-local'
local = {quoted(root / 'local.toml')}
[[machine]]
id = 'fixture-remote'
ssh = '{ALIAS}'
""")

    for name in ("host", "client"):
        run(f"{name} key generation", [tool("ssh-keygen"), "-q", "-N", "", "-t", "ed25519",
                                       "-C", "fixture", "-f", root / name])
    with socket.socket(socket.AF_INET) as sock:
        sock.bind((LOOPBACK, 0))
        port = sock.getsockname()[1]
    host_key = (root / "host.pub").read_text().split()[:2]
    client_key = (root / "client.pub").read_text().split()[:2]
    forced = shlex.join([str(manager), "node", str(root / "remote.toml")])
    if "WORKBOARD_ARCHIVE" in os.environ and not old_manager:
        forced = shlex.join([sys.executable, "-I", str(Path(__file__).resolve()),
                             "--workboard-ssh-helper", str(root), str(manager)])
    if old_manager:
        legacy = shlex.join([str(old_manager), "node", str(root / "remote.toml")])
        dispatch = root / "test-helper"
        dispatch.write_text(f"#!/bin/sh\nif [ -f {shell(str(root / 'legacy'))} ]; then\n"
                            f"    exec {legacy}\nfi\nexec {forced}\n")
        dispatch.chmod(0o700)
        forced = shell(str(dispatch))
    authorized = root / "home" / "authorized"
    authorized.write_text(
        f'from="{LOOPBACK}",restrict,command={quoted(forced)} {" ".join(client_key)}\n')
    (root / "sshd_config").write_text(f"""AddressFamily inet
Port {port}
ListenAddress {LOOPBACK}
HostKey {quoted(root / 'host')}
AuthorizedKeysFile {quoted(authorized)}
PidFile {quoted(root / 'sshd.pid')}
AllowUsers {USER}
AuthenticationMethods publickey
PasswordAuthentication no
KbdInteractiveAuthentication no
PermitEmptyPasswords no
StrictModes yes
UsePAM no
PermitUserEnvironment no
PermitUserRC no
PermitTTY no
DisableForwarding yes
UseDNS no
""")
    (root / "ssh_config").write_text(f"""Host {ALIAS}
  HostName {LOOPBACK}
  Port {port}
  User {USER}
  BatchMode yes
  StrictHostKeyChecking yes
  VerifyHostKeyDNS no
  GlobalKnownHostsFile none
  UserKnownHostsFile {quoted(root / 'known_hosts')}
  IdentitiesOnly yes
  IdentityAgent none
  IdentityFile {quoted(root / 'client')}
  ConnectTimeout 5
""")
    # The client public key is a valid-format but deliberately wrong server pin.
    def pin(key):
        (root / "known_hosts").write_text(f"[{LOOPBACK}]:{port} {' '.join(key)}\n")

    token = secrets.token_hex(32)
    (root / "key").write_text(token)
    return port, token, lambda: pin(host_key), lambda: pin(client_key)


def verify_workers_stopped():
    # The only non-fixture process visible here is Bubblewrap's namespace init.
    # Let that init reap any transient SSH session children after sshd exits.
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        pids = {int(p.name) for p in Path("/proc").iterdir() if p.name.isdecimal()}
        if pids <= {1, os.getpid()}:
            return
        time.sleep(0.03)
    raise TestFailure("fixture worker processes remain after listener shutdown")


def exercise(root):
    require([name for _, name in socket.if_nameindex()] == ["lo"],
            "expected isolated loopback-only network")
    require(os.geteuid() != 0 and Path.home() == root / "home", "expected disposable non-root HOME")
    manager, cli, sshd = binary("MANAGER_BIN"), binary("SOULSTEADS_BIN"), tool("sshd")
    port, token, correct_pin, wrong_pin = configure(root, manager, cli)
    calls = root / "native-invocations"
    # A harmless alternate requested command still produces a real Node reply.
    ssh = ["/usr/bin/ssh", "-F", root / "ssh_config", "-T", ALIAS, "exit 88"]
    inventory = json.dumps({"op": "inventory", "node": "fixture-remote"})
    with ExitStack() as manager_cleanup:
        with ssh_server(sshd, root, port):
            # SSH holds its port before Manager asks the kernel for another one.
            url = manager_cleanup.enter_context(manager_server(manager, root))
            wrong_pin()
            rejected = run("wrong host pin", ssh, stdin=inventory, status=255)
            require("REMOTE HOST IDENTIFICATION HAS CHANGED" in rejected.stderr,
                    "wrong host pin did not produce host-key rejection")
            baseline, _ = fleet(url, token, remote_online=False)
            correct_pin()
            node = json.loads(run("restricted forced Node", ssh, stdin=inventory).stdout)
            require(node["node"] == "fixture-remote" and node["outcome"] is None,
                    "SSH did not honor the forced Manager Node command")
            local, remote = fleet(url, token, remote_online=True)
            require(local == baseline and node["resources"] == remote,
                    "forced-command and console inventories do not agree")
            require(not calls.exists() and api(url, token, "history") == [],
                    "unexpected check or Activity before dispatch")
            intent = dict(ticket=str(uuid.uuid4()), node="fixture-remote", id="synthetic-home",
                          revision=remote[0]["revision"], action="check")
            require(api(url, token, "act", intent) == {"ticket": intent["ticket"], "outcome": "passed"},
                    "SSH native Home check did not pass")
            report = json.loads((root / "native-report.json").read_text())
            require((report.get("scope"), report.get("status"), report.get("selected_runtime"))
                    == ("offline-structural", "passed", "codex"),
                    "native Home report did not pass offline structural verification")
            history = api(url, token, "history")
            require(len(history) == 1 and all(history[0].get(k) == v for k, v in
                    dict(intent, outcome="passed").items()), "wrong local Activity receipt")
            require(calls.read_text() == "verify\n", "expected one credential-free native invocation")
            if "WORKBOARD_ARCHIVE" in os.environ:
                exercise_workboard(root, manager, url, token)
        local, _ = fleet(url, token, remote_online=False)
        require(local == baseline, "disconnect changed local inventory")

    with manager_server(manager, root) as url:
        local, _ = fleet(url, token, remote_online=False)
        require(local == baseline, "restart changed local inventory")
        require(api(url, token, "history") == history, "exact Activity receipt did not survive restart")
        api(url, token, "act", intent, status=409)
        require(api(url, token, "history") == history and calls.read_text() == "verify\n",
                "duplicate ticket changed Activity or repeated the native check")
    verify_workers_stopped()


def exercise_workboard(root, manager, url, key):
    archive = Path(os.environ["WORKBOARD_ARCHIVE"])
    staged = root / archive.name
    shutil.copyfile(archive, staged)
    installed = root / "installed"
    installed.mkdir(mode=0o700)
    policy = root / "remote.toml"
    original = policy.read_text()
    grant = f"""
inspect = true
install = true
archive = {quoted(staged)}
root = {quoted(installed)}
"""
    route = "native-install/fixture-remote/workboard"
    owner = api(url, key, "owner/legacy-login", {})["session"]
    policy.write_text(original + "\n[native_install.workboard]\n" + grant)
    require(api(url, owner, route)["outcome"] == "not_enrolled",
            "a local install grant must not authorize SSH installs")
    policy.write_text(original + "\n[workboard_ssh_install]\n" + grant)
    run("read-only Workboard policy check", [manager, "check-policy", "fixture-remote", policy])
    before = api(url, owner, route)
    require(before["outcome"] == "archive_verified" and before["install_granted"],
            "the staged Workboard release was not admitted")
    api(url, key, route + "/preview", {}, status=401)
    api(url, owner, route + "/preview", {"root": str(installed)}, status=422)
    api(url, owner, "native-install/fixture-remote/router", status=403)
    preview = api(url, owner, route + "/preview", {})
    confirm = {"ticket": preview["ticket"], "release": preview["release"]}
    require(preview["release"] == before["release"] == "v0.5.0"
            and preview["archive_sha256"] == before["archive_sha256"], "wrong release preview")
    require(preview.get("install_directory") == str(installed / "soulsteads-agent-workboard-v0.5.0"),
            "preview did not identify the exact SSH installation directory")
    require("install_directory" not in before, "status disclosed the owner-only review path")
    api(url, owner, route + "/confirm", dict(confirm, install_directory=str(installed)), status=422)
    require(not list(installed.iterdir()), "preview published files")
    # A change on the host invalidates the review, even for an active owner.
    policy.write_text(policy.read_text().replace("install = true", "install = false"))
    require(api(url, owner, route + "/confirm", confirm)["outcome"] == "unconfirmed",
            "revoked grant was not fenced")
    require(not list(installed.iterdir()), "revoked grant published files")
    api(url, owner, route + "/confirm", confirm, status=409)
    policy.write_text(original + "\n[workboard_ssh_install]\n" + grant)
    # Keep the policy bytes and archive pin unchanged; replacing the reviewed
    # parent directory must still invalidate a confirmation.
    preview = api(url, owner, route + "/preview", {})
    confirm = {"ticket": preview["ticket"], "release": preview["release"]}
    installed.rename(root / "previous-install-root")
    installed.mkdir(mode=0o700)
    require(api(url, owner, route + "/confirm", confirm)["outcome"] == "unconfirmed",
            "a different install directory identity was admitted")
    require(not list(installed.iterdir()) and not list((root / "previous-install-root").iterdir()),
            "stale review published files")
    def browser(*destinations):
        fixture = Path(__file__).with_name("workboard-ssh-install.cjs")
        result = subprocess.run([binary("WORKBOARD_BROWSER_NODE"), fixture, url, root, *destinations],
                                env=dict(os.environ, TMPDIR="/tmp"), timeout=60, check=False)
        require(result.returncode == 0, "Chromium SSH install failed")

    if "WORKBOARD_BROWSER_NODE" in os.environ:
        browser()
        print("PASS: Chromium canceled, confirmed, and read back the remote Workboard install")
    else:
        preview = api(url, owner, route + "/preview", {})
        confirm = {"ticket": preview["ticket"], "release": preview["release"]}
        require(api(url, owner, route + "/confirm", confirm)["outcome"] == "installed",
                "pinned SSH install did not confirm")
        api(url, owner, route + "/confirm", confirm, status=409)
    board = installed / "soulsteads-agent-workboard-v0.5.0"
    receipt = json.loads((board / "install-receipt.json").read_text())
    require(receipt["archive_sha256"] == before["archive_sha256"]
            and receipt["installed"] and not receipt["service_started"]
            and not receipt["runtime_checked"], "incorrect install receipt")
    require(api(url, owner, route)["outcome"] == "receipt_matches", "SSH receipt readback failed")
    version = run("published Workboard version", [board / "soulsteads-workboard", "--version"])
    require("0.5.0" in version.stdout, "wrong installed version")
    require(list(installed.iterdir()) == [board], "duplicate receipt or staged files remain")

    def enrolled_at(parent):
        return original + "\n[workboard_ssh_install]\n" + grant.replace(quoted(installed), quoted(parent))

    for mode, expected in [("same", "receipt_matches"), ("switch", "unconfirmed")]:
        attempted = root / ("attempted-" + mode)
        attempted.mkdir(mode=0o700)
        policy.write_text(enrolled_at(attempted))
        replacement = root / "replacement"
        if mode == "switch":
            replacement.mkdir(mode=0o700)
            (root / "next-policy.toml").write_text(enrolled_at(replacement))
        (root / "drop-ack").touch()
        review = api(url, owner, route + "/preview", {})
        confirm = {"ticket": review["ticket"], "release": review["release"]}
        result = api(url, owner, route + "/confirm", confirm)
        require(result["outcome"] == expected and not (root / "drop-ack").exists(),
                "lost install reply was not reconciled against the reviewed binding")
        require(review.get("install_directory") == str(attempted / board.name)
                and result.get("install_directory") == review["install_directory"],
                "lost reply did not preserve the originally reviewed installation directory")
        require((attempted / board.name / "install-receipt.json").is_file(), "no receipt at attempted destination")
        api(url, owner, route + "/confirm", confirm, status=409)
        if mode == "switch":
            require(not list(replacement.iterdir()) and api(url, owner, route)["outcome"] == "archive_verified",
                    "changed grant is not a separate empty install destination")
    if "WORKBOARD_BROWSER_NODE" in os.environ:
        attempted, replacement = root / "browser attempted", root / "browser replacement"
        for parent in (attempted, replacement):
            parent.mkdir(mode=0o700)
        policy.write_text(enrolled_at(attempted))
        (root / "next-policy.toml").write_text(enrolled_at(replacement))
        (root / "drop-ack").touch()
        browser(attempted / board.name, replacement / board.name)
        require((attempted / board.name / "install-receipt.json").is_file()
                and not list(replacement.iterdir()) and not (root / "drop-ack").exists(),
                "browser recovery did not leave the receipt at the original destination")
        print("PASS: Chromium retained the original directory after the grant switched and both replies were lost")
    policy.write_text(original)
    print("PASS: owner and node grants, pinned staged Workboard over restricted SSH, and exact lost-reply reconciliation")


def workboard_ssh_helper(root, manager):
    # Run the real node helper, then simulate a lost acknowledgement after its
    # successful publication. Only the test harness can inject this fault.
    payload = sys.stdin.buffer.read(4097)
    policy = root / "remote.toml"
    result = subprocess.run([manager, "node", policy], input=payload, stdout=subprocess.PIPE,
                            timeout=45, check=False)
    marker = root / "drop-ack"
    if result.returncode == 0 and marker.is_file():
        reply = json.loads(result.stdout)
        if (reply.get("result") or {}).get("type") == "installed":
            marker.unlink()
            replacement = root / "next-policy.toml"
            if replacement.is_file():
                replacement.replace(policy)
            return 1
    sys.stdout.buffer.write(result.stdout)
    return result.returncode


def exercise_hermes(root):
    require([name for _, name in socket.if_nameindex()] == ["lo"],
            "expected isolated loopback-only network")
    require(os.geteuid() != 0 and Path.home() == root / "home", "expected disposable non-root HOME")
    if "MANAGER_SKILLSTORE_ARTIFACT" in os.environ:
        require(Path("/").stat().st_uid == os.geteuid() and Path("/").stat().st_mode & 0o022 == 0,
                "expected an owner-controlled namespace root for installation")
    old_manager = binary("OLD_MANAGER_BIN")
    manager, cli, sshd = binary("MANAGER_BIN"), binary("SOULSTEADS_BIN"), tool("sshd")
    port, token, correct_pin, wrong_pin = configure(root, manager, cli, old_manager)
    wrong_pin()
    shutil.copyfile(root / "known_hosts", root / "wrong_hosts")
    correct_pin()
    shutil.copyfile(root / "known_hosts", root / "right_hosts")
    with ssh_server(sshd, root, port):
        with manager_server(manager, root) as url:
            output = subprocess.run(
                [binary("HERMES_NODE_BIN"), Path(__file__).with_name("hermes_ssh.cjs"), root, url],
                timeout=75, check=False,
            )
            require(output.returncode == 0, "browser verification failed")
            history = api(url, token, "history")
            require(not (root / "native-invocations").exists(), "preview dispatched a native Home action")
        if "MANAGER_SKILLSTORE_ARTIFACT" in os.environ:
            require(len(history) == 1 and history[0]["action"] == "install_skillstore"
                    and history[0]["outcome"] == "verified", "wrong Skillstore install receipt")
            node, ticket = history[0]["node"], history[0]["ticket"]
            with manager_server(manager, root) as url:
                require(api(url, token, "history") == history, "incorrect Skillstore Activity after restart")
                receipt = api(url, token, f"skillstore-install/{node}/receipts/{ticket}")
                require(receipt["node"] == node and receipt["ticket"] == ticket
                        and receipt["outcome"] == "verified", "wrong Skillstore owner receipt after restart")
            print("PASS: exact Skillstore Activity and machine receipt recovered after Manager restart")
        else:
            require(history == [], "preview dispatched an action")
    verify_workers_stopped()


def run_isolated():
    require(sys.platform == "linux" and os.geteuid() != 0, "run as a regular Linux user")
    manager, cli, bwrap = binary("MANAGER_BIN"), binary("SOULSTEADS_BIN"), tool("bwrap")
    scratch = Path(os.environ.get("TMPDIR", ""))
    require(scratch.is_absolute() and scratch.is_dir(), "set TMPDIR to private scratch")
    scratch = scratch.resolve()
    stat = scratch.stat()
    require(stat.st_uid == os.geteuid() and stat.st_mode & 0o077 == 0,
            "TMPDIR must be owned by the current user and private (0700)")
    with tempfile.TemporaryDirectory(prefix="sam-ssh-", dir=scratch) as directory:
        root = Path(directory)
        for name in ("home", "tmp", "config", "cache", "data", "state"):
            (root / name).mkdir(mode=0o700)
        # SSH gets a disposable account record (same UID) and no host SSH config.
        (root / "passwd").write_text(f"{USER}::{os.getuid()}:{os.getgid()}::{SANDBOX / 'home'}:/bin/sh\n")
        (root / "group").write_text(f"{USER}:x:{os.getgid()}:\n")
        env = dict(PATH=SYSTEM_PATH, HOME=SANDBOX / "home", TMPDIR=SANDBOX / "tmp", LC_ALL="C",
                   XDG_CONFIG_HOME=SANDBOX / "config", XDG_CACHE_HOME=SANDBOX / "cache",
                   XDG_DATA_HOME=SANDBOX / "data", XDG_STATE_HOME=SANDBOX / "state",
                   MANAGER_BIN=manager, SOULSTEADS_BIN=cli, PYTHONNOUSERSITE="1", GIT_CONFIG_NOSYSTEM="1")
        if "WORKBOARD_ARCHIVE" in os.environ:
            archive = Path(os.environ["WORKBOARD_ARCHIVE"])
            require(archive.is_absolute() and archive.is_file(), "set WORKBOARD_ARCHIVE to an absolute file path")
            env["WORKBOARD_ARCHIVE"] = str(archive)
            if "WORKBOARD_BROWSER_NODE" in os.environ:
                env["WORKBOARD_BROWSER_NODE"] = binary("WORKBOARD_BROWSER_NODE")
                env["CHROMIUM_BIN"] = binary("CHROMIUM_BIN")
                node_path = Path(os.environ.get("NODE_PATH", ""))
                require(node_path.is_absolute() and node_path.is_dir(), "set NODE_PATH to the Playwright module directory")
                env["NODE_PATH"] = node_path
        browser_mode = "HERMES_NODE_BIN" in os.environ
        if browser_mode:
            for name in ("CHROMIUM", "HERMES_NODE_BIN", "MANAGER_BROWSER", "NODE_PATH",
                         "OLD_MANAGER_BIN", "PLAYWRIGHT_BROWSERS_PATH"):
                env[name] = os.environ[name]
            if "MANAGER_SKILLSTORE_ARTIFACT" in os.environ:
                env["MANAGER_SKILLSTORE_ARTIFACT"] = binary("MANAGER_SKILLSTORE_ARTIFACT")
                env["MANAGER_SKILLSTORE_TARGET"] = os.environ.get("MANAGER_SKILLSTORE_TARGET", "remote")
        args = [bwrap, "--unshare-net", "--unshare-pid", "--die-with-parent", "--new-session"]
        if "MANAGER_SKILLSTORE_ARTIFACT" in env:
            # Host root is unmapped to the disposable UID. Use a namespace-owned
            # root for the E1 owner checks and keep browser dependencies read-only.
            args.extend(["--tmpfs", "/"])
            for directory in ("/usr", "/etc", "/var", "/opt", "/home", "/sys", "/srv"):
                if Path(directory).is_dir():
                    args.extend(["--ro-bind", directory, directory])
            for link in ("/bin", "/sbin", "/lib", "/lib64"):
                args.extend(["--symlink", os.readlink(link), link])
        else:
            args.extend(["--ro-bind", "/", "/"])
        if "WORKBOARD_ARCHIVE" in env:
            # OpenSSH does not pass TMPDIR to the forced helper. Give its
            # archive extraction a private system temp directory in the sandbox.
            args.extend(["--tmpfs", "/tmp"])
        args.extend(["--tmpfs", "/mnt", "--bind", root, SANDBOX,
                "--proc", "/proc", "--dev", "/dev",
                "--tmpfs", "/etc/ssh", "--tmpfs", "/run", "--dir", "/run/sshd",
                "--ro-bind", root / "passwd", "/etc/passwd", "--ro-bind", root / "group", "/etc/group",
                "--chdir", SANDBOX, "--clearenv"])
        for key, value in env.items():
            args.extend(["--setenv", key, str(value)])
        mode = "--hermes" if browser_mode else "--inside"
        result = subprocess.run([*args, sys.executable, "-I", Path(__file__).resolve(),
                                 mode, SANDBOX], timeout=150, check=False)
    require(not root.exists(), "temporary fixture files remain")
    require(result.returncode == 0, f"isolated test exited {result.returncode}; fixture removed")
    if browser_mode:
        print("PASS: selected-machine Hermes discovery and owner registration through restricted SSH; "
              "workers stopped, listeners closed, fixture removed")
    else:
        print("PASS: pinned and forced SSH, local and remote inventories and disconnect, native offline Home "
              "check, exact Activity across restart, duplicate rejection; workers stopped, "
              "listeners closed, fixture removed")


def interrupted(_signal, _frame):
    raise KeyboardInterrupt


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, interrupted)
    os.umask(0o077)
    try:
        if len(sys.argv) == 3 and sys.argv[1] == "--inside":
            exercise(Path(sys.argv[2]))
        elif len(sys.argv) == 3 and sys.argv[1] == "--hermes":
            exercise_hermes(Path(sys.argv[2]))
        elif len(sys.argv) == 4 and sys.argv[1] == "--workboard-ssh-helper":
            sys.exit(workboard_ssh_helper(Path(sys.argv[2]), Path(sys.argv[3])))
        else:
            require(len(sys.argv) == 1, "see module docstring for usage")
            run_isolated()
    except (TestFailure, OSError, subprocess.TimeoutExpired, ValueError, KeyboardInterrupt) as exc:
        # Avoid echoing arbitrary subprocess arguments/results or parsed payloads.
        reason = str(exc) if isinstance(exc, TestFailure) else type(exc).__name__
        sys.exit(f"ssh_fleet: {reason}")
