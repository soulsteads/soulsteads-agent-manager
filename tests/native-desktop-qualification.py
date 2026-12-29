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


def find(text, roles=None):
    return next((node for node in nodes(Atspi.get_desktop(0))
                 if node.get_name() == text
                 and (roles is None or node.get_role() in roles)
                 and node.get_state_set().contains(Atspi.StateType.SHOWING)), None)


def fill(name, value):
    node = wait(lambda: find(name, (Atspi.Role.ENTRY, Atspi.Role.TEXT, Atspi.Role.PASSWORD_TEXT)), name)
    assert Atspi.EditableText.set_text_contents(node, value)


def click(name, roles):
    node = wait(lambda: find(name, roles), name)
    assert Atspi.Action.do_action(node, 0)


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
        # Real supported preparation from the actual native build; no service
        # registration or user-session changes. No enrollment proof is logged.
        with socket.socket() as available:
            available.bind(("127.0.0.1", 0))
            port = available.getsockname()[1]
        result = subprocess.run(["/bin/bash", ROOT / "install.sh", "--prepare", "--binary", native, "--port", str(port)],
                                cwd=home, env=env, capture_output=True, timeout=45)
        assert result.returncode == 0 and b"Service not started." in result.stdout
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
        with child(installed, ["serve", str(state), "--port", str(port)], env, root / "serve.log", home) as server:
            wait(responding, "actual private Manager listener")
            assert unauthenticated()
            # Use saved Manager port and pending exact private setup, not an
            # alternate browser, separately installed helper or test-only route.
            with child(installed, ["app"], env, root / "app.log", home) as window:
                wait(lambda: find("Create account", (Atspi.Role.PUSH_BUTTON,)), "native private owner form")
                assert Path(f"/proc/{window.pid}/exe").resolve() == installed.resolve()
                assert Path(f"/proc/{server.pid}/exe").resolve() == installed.resolve()
                assert not marker.exists()
                password = "Disposable fixture " + secrets.token_hex(12)
                fill("Username", "fixture-owner")
                fill("Password", password)
                click("Create account", (Atspi.Role.PUSH_BUTTON,))
                wait(lambda: find("Account created"), "native synthetic owner enrollment")
                owner = state / "owner-account.json"
                assert owner.is_file() and owner.stat().st_mode & 0o077 == 0
                assert json.loads(owner.read_text())["hash"].startswith("$argon2id$")
                assert password not in owner.read_text()
                click("Sign in", (Atspi.Role.LINK,))
                wait(lambda: find("Sign in", (Atspi.Role.PUSH_BUTTON,)), "actual Manager sign-in")
                fill("Username", "fixture-owner")
                fill("Password", password)
                click("Sign in", (Atspi.Role.PUSH_BUTTON,))
                wait(lambda: find("Sign out", (Atspi.Role.PUSH_BUTTON,)), "actual Manager owner console")
                rss = next(line for line in Path(f"/proc/{window.pid}/status").read_text().splitlines() if line.startswith("VmRSS:"))
                print("Measured native GUI process", rss, flush=True)
                click("Sign out", (Atspi.Role.PUSH_BUTTON,))
                wait(lambda: find("Sign in", (Atspi.Role.PUSH_BUTTON,)), "owner sign-out")
                assert unauthenticated()
            assert server.poll() is None and responding()
            assert not marker.exists()
            print("Native Manager enrolled and signed in/out one disposable owner in the same executable; terminating GUI left the original private service running.", flush=True)


if __name__ == "__main__":
    qualify(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
