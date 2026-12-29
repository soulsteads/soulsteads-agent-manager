"""Actual same-executable Manager native owner enrollment, in a private Linux session."""
import hashlib
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from contextlib import contextmanager

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, GLib

ROOT = Path(__file__).resolve().parents[1]


def wait(check, label, timeout=30):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        try:
            if result := check():
                return result
        except (RuntimeError, GLib.Error, OSError):
            pass
        time.sleep(0.15)
    raise AssertionError(label)


def nodes(node):
    yield node
    for index in range(node.get_child_count()):
        child = node.get_child_at_index(index)
        if child is not None:
            yield from nodes(child)


def process_tree(pid):
    owned = {pid}
    pending = [pid]
    while pending:
        current = pending.pop()
        for listing in Path("/proc", str(current), "task").glob("*/children"):
            try:
                children = [int(item) for item in listing.read_text().split()]
            except FileNotFoundError:
                continue
            for descendant in children:
                if descendant not in owned:
                    owned.add(descendant)
                    pending.append(descendant)
    return owned


def find(pid, text, roles=None):
    owned = process_tree(pid)
    desktop = Atspi.get_desktop(0)
    for index in range(desktop.get_child_count()):
        app = desktop.get_child_at_index(index)
        if app is None or app.get_process_id() not in owned:
            continue
        for node in nodes(app):
            if (node.get_name() == text and (roles is None or node.get_role() in roles)
                    and node.get_state_set().contains(Atspi.StateType.SHOWING)):
                return node
    return None


def fill(pid, name, value):
    node = wait(lambda: find(pid, name, (Atspi.Role.ENTRY, Atspi.Role.TEXT, Atspi.Role.PASSWORD_TEXT)), name)
    assert Atspi.EditableText.set_text_contents(node, value)


def click(pid, name, roles):
    node = wait(lambda: find(pid, name, roles), name)
    assert Atspi.Action.do_action(node, 0)


def measure(pid):
    # Sum resident memory of this GUI and its own WebKit descendants; the
    # unrelated X server, test runner and already running service are excluded.
    totals = {"Rss": 0, "Pss": 0}
    measured = set()
    owned = process_tree(pid)
    unknown = set()
    for candidate in owned:
        try:
            lines = Path("/proc", str(candidate), "smaps_rollup").read_text().splitlines()
        except (FileNotFoundError, ProcessLookupError, PermissionError):
            unknown.add(candidate)
            continue
        values = {key: int(rest.split()[0]) for line in lines
                  for key, _, rest in [line.partition(":")] if key in totals}
        assert set(values) == set(totals)
        for key, value in values.items():
            totals[key] += value
        measured.add(candidate)
    assert pid in measured and len(measured) >= 2 and totals["Pss"] > 0
    scope = "complete observed process tree" if not unknown else "partial; some processes unavailable"
    print(f"Idle native GUI process tree ({scope}; measured {len(measured)}/{len(owned)}, unknown {len(unknown)}): RSS {totals['Rss']} KiB, PSS {totals['Pss']} KiB; service and X server excluded", flush=True)


def close_window(proc, env, title):
    def window_id():
        result = subprocess.run(["xdotool", "search", "--onlyvisible", "--pid", str(proc.pid)], env=env, capture_output=True, text=True)
        ids = []
        for item in result.stdout.splitlines():
            name = subprocess.run(["xdotool", "getwindowname", item], env=env, capture_output=True, text=True)
            if name.returncode == 0 and name.stdout.strip() == title:
                ids.append(item)
        return ids[0] if len(ids) == 1 else None
    window = wait(window_id, "owned native window")
    subprocess.run(["xdotool", "windowactivate", "--sync", window], env=env, check=True, timeout=6)
    subprocess.run(["xdotool", "key", "alt+F4"], env=env, check=True, timeout=6)
    assert proc.wait(timeout=15) == 0, "native close did not exit normally"


def window_manager_ready(env):
    result = subprocess.run(["xprop", "-root", "_NET_SUPPORTING_WM_CHECK"], env=env, capture_output=True, text=True)
    return result.returncode == 0 and "window id #" in result.stdout


@contextmanager
def child(binary, argv, env, log, cwd):
    with log.open("wb") as output:
        proc = subprocess.Popen([str(binary), *argv], env=env, cwd=cwd, stdout=output, stderr=output)
        try:
            yield proc
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=10)


def qualify(headless, native):
    Atspi.init()
    assert headless.name == native.name == "soulsteads-agent-manager"
    with tempfile.TemporaryDirectory(prefix="manager-native-qa-") as temporary:
        root = Path(temporary)
        session_keys = ("PATH", "LANG", "LC_ALL", "DISPLAY", "XAUTHORITY",
                        "DBUS_SESSION_BUS_ADDRESS", "XDG_RUNTIME_DIR")
        env = {key: os.environ[key] for key in session_keys if key in os.environ}
        env["GDK_BACKEND"] = "x11"
        for key in ("HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME"):
            path = root / key.lower()
            path.mkdir(mode=0o700)
            env[key] = str(path)
        home = Path(env["HOME"])
        legacy = home / ".soulsteads/bin/soulsteads-manager-desktop"
        legacy.parent.mkdir(mode=0o700, parents=True)
        marker = home / "legacy-executed"
        legacy.write_text('#!/bin/sh\n/usr/bin/touch "$HOME/legacy-executed"\nexit 99\n')
        legacy.chmod(0o700)
        headless_env = {k: v for k, v in env.items() if k not in ("DISPLAY", "WAYLAND_DISPLAY")}
        info = subprocess.check_output([headless, "app", "--port", "9876"], env=headless_env, cwd=home, text=True)
        assert "http://127.0.0.1:9876/" in info and not marker.exists()
        state = home / ".soulsteads/manager"
        assert not state.exists()
        assert subprocess.check_output([headless, "--version"], env=env) == subprocess.check_output([native, "--version"], env=env)
        assert "Desktop mode: headless" in subprocess.check_output([headless, "--help"], env=headless_env, text=True).splitlines()
        assert "Desktop mode: integrated" in subprocess.check_output([native, "--help"], env=headless_env, text=True).splitlines()
        # Real supported preparation from the actual native build; no service
        # registration or user-session changes. No enrollment proof is logged.
        with socket.socket() as available:
            available.bind(("127.0.0.1", 0))
            port = available.getsockname()[1]
        result = subprocess.run(["/bin/bash", ROOT / "install.sh", "--prepare", "--binary", native, "--port", str(port)],
                                cwd=home, env=env, capture_output=True, timeout=45)
        assert result.returncode == 0 and b"Service not started." in result.stdout
        assert b"Native desktop command:" in result.stdout
        assert f"Browser URL once started: http://127.0.0.1:{port}/".encode() in result.stdout
        assert b"verified listening" not in result.stdout
        installed = legacy.parent / native.name
        assert installed.is_file()
        assert hashlib.sha256(installed.read_bytes()).digest() == hashlib.sha256(native.read_bytes()).digest()
        launcher = state / "open-setup.html"
        assert launcher.is_file() and launcher.stat().st_mode & 0o077 == 0
        wrong = port + 1 if port < 65535 else port - 1
        refusal = subprocess.run([installed, "app", "--port", str(wrong), "--open-setup", launcher],
                                 cwd=home, env=env, capture_output=True, timeout=10)
        assert refusal.returncode != 0 and launcher.is_file()
        url = f"http://127.0.0.1:{port}"
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        def responding():
            with opener.open(url, timeout=2) as response:
                return response.status == 200 and response.headers.get("X-Soulsteads-Product") == "manager"
        def unauthenticated():
            try:
                opener.open(url + "/api/fleet", timeout=2).close()
            except urllib.error.HTTPError as error:
                return error.code == 401
            return False
        with child(Path("/usr/bin/openbox"), ["--sm-disable"], env, root / "window-manager.log", home):
            wait(lambda: window_manager_ready(env), "isolated native window manager")
            with child(installed, ["serve", str(state), "--port", str(port)], headless_env, root / "serve.log", home) as server:
                wait(responding, "actual private Manager listener")
                assert unauthenticated()
                # Use saved Manager port and pending exact private setup, not an
                # alternate browser, separately installed helper or test-only route.
                with child(installed, ["app"], env, root / "app.log", home) as window:
                    wait(lambda: find(window.pid, "Create account", (Atspi.Role.PUSH_BUTTON,)), "native private owner form")
                    assert Path(f"/proc/{window.pid}/exe").resolve() == installed.resolve()
                    assert Path(f"/proc/{server.pid}/exe").resolve() == installed.resolve()
                    assert not marker.exists()
                    password = "Disposable fixture " + secrets.token_hex(12)
                    fill(window.pid, "Username", "fixture-owner")
                    fill(window.pid, "Password", password)
                    click(window.pid, "Create account", (Atspi.Role.PUSH_BUTTON,))
                    wait(lambda: find(window.pid, "Account created"), "native synthetic owner enrollment")
                    owner = state / "owner-account.json"
                    assert owner.is_file() and owner.stat().st_mode & 0o077 == 0
                    assert json.loads(owner.read_text())["hash"].startswith("$argon2id$")
                    assert password not in owner.read_text()
                    click(window.pid, "Sign in", (Atspi.Role.LINK,))
                    wait(lambda: find(window.pid, "Sign in", (Atspi.Role.PUSH_BUTTON,)), "actual Manager sign-in")
                    fill(window.pid, "Username", "fixture-owner")
                    fill(window.pid, "Password", password)
                    click(window.pid, "Sign in", (Atspi.Role.PUSH_BUTTON,))
                    wait(lambda: find(window.pid, "Sign out", (Atspi.Role.PUSH_BUTTON,)), "actual Manager owner console")
                    time.sleep(3)
                    measure(window.pid)
                    close_window(window, env, "Soulsteads Manager")
                assert server.poll() is None and responding()
                with child(installed, ["app"], env, root / "reopen.log", home) as window:
                    # Manager deliberately retains its owner token in sessionStorage,
                    # not across closed consoles; reauthenticate the durable account.
                    wait(lambda: find(window.pid, "Sign in", (Atspi.Role.PUSH_BUTTON,)), "returning native sign-in")
                    fill(window.pid, "Username", "fixture-owner")
                    fill(window.pid, "Password", password)
                    click(window.pid, "Sign in", (Atspi.Role.PUSH_BUTTON,))
                    wait(lambda: find(window.pid, "Sign out", (Atspi.Role.PUSH_BUTTON,)), "returning owner console")
                    click(window.pid, "Sign out", (Atspi.Role.PUSH_BUTTON,))
                    wait(lambda: find(window.pid, "Sign in", (Atspi.Role.PUSH_BUTTON,)), "owner sign-out")
                    assert unauthenticated()
                    close_window(window, env, "Soulsteads Manager")
                assert server.poll() is None and responding()
                assert not marker.exists()
                print("Native Manager enrolled and signed in/out one disposable owner, closed normally, reopened and reauthenticated; the original private service remained running.", flush=True)


if __name__ == "__main__":
    qualify(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
