"""Exercise masked first-run owner setup in an isolated pseudo-terminal."""
import json
import os
from pathlib import Path
import pty
import re
import select
import subprocess
import tempfile
import termios
import time

BIN = str(Path(os.environ.get("MANAGER_BIN", "target/debug/soulsteads-agent-manager")).resolve())


def run(root, generate):
    env = dict(os.environ, HOME=str(root))
    pid, fd = pty.fork()
    if pid == 0:
        args = [BIN, "account-setup", str(root), "--username", "owner"]
        if generate:
            args.append("--generate")
        os.execve(BIN, args, env)
    transcript = b""
    reaped = False

    def until(marker):
        nonlocal transcript
        deadline = time.monotonic() + 7
        while marker not in transcript:
            remaining = deadline - time.monotonic()
            assert remaining > 0 and select.select([fd], [], [], remaining)[0], "missing setup prompt"
            transcript += os.read(fd, 4096)

    def send_password():
        # The prompt is rendered just before the terminal switches to no-echo.
        deadline = time.monotonic() + 2
        while termios.tcgetattr(fd)[3] & termios.ECHO:
            assert time.monotonic() < deadline, "password prompt did not disable echo"
            time.sleep(0.01)
        os.write(fd, test_password + b"\n")

    test_password = b"SyntheticPassphrase_42"
    try:
        if not generate:
            until(b"characters):")
            send_password()
            until(b"Repeat password:")
            send_password()
        until(b"Owner account created.")
        if generate:
            until(b"will not be shown again:")
        code = os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1])
        reaped = True
        assert code == 0 and test_password not in transcript
        if generate:
            while not re.search(rb"again: ([0-9a-f]{32})", transcript):
                transcript += os.read(fd, 4096)
        record_path = root / "owner-account.json"
        record = json.loads(record_path.read_text())
        assert record["username"] == "owner" and record["hash"].startswith("$argon2id$")
        assert record_path.stat().st_mode & 0o777 == 0o600
        assert test_password not in record_path.read_bytes()
    finally:
        os.close(fd)
        if not reaped:
            try:
                os.kill(pid, 9)
            except ProcessLookupError:
                pass
            os.waitpid(pid, 0)


for generated in (False, True):
    with tempfile.TemporaryDirectory(prefix="manager-owner-cli-") as tmp:
        run(Path(tmp), generated)
with tempfile.TemporaryDirectory(prefix="manager-enrollment-cli-") as tmp:
    root = Path(tmp)
    refused = subprocess.run([BIN, "account-enrollment", str(root)], input=b"",
                             capture_output=True)
    assert refused.returncode != 0 and not (root / "owner-enrollment-required").exists()
    assert b"One-time enrollment code" not in refused.stdout
print("Owner CLI setup passed (masked chosen password, one-time generated password, and non-terminal enrollment refusal).")
