"""Qualify the reviewed v0.4.0 setup script against the receipt's binary."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import threading

script, binary = (Path(arg).resolve(strict=True) for arg in sys.argv[1:])
assert binary.is_file() and binary.is_absolute()
assert script.is_file()
model = "manager-local-fixture"
greetings = []


class Model(BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def reply(self, status, value):
        payload = json.dumps(value).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def do_GET(self):
        if self.path == "/health":
            self.reply(200, {"status": "ok"})
        elif self.path == "/v1/models":
            self.reply(200, {"data": [{"id": model}]})
        elif self.path == "/metrics":
            self.reply(501, {})
        elif self.path == "/slots":
            self.reply(200, [{"id": i, "is_processing": i == 0} for i in range(3)])
        else:
            self.reply(404, {})

    def do_POST(self):
        length = int(self.headers.get("Content-Length", 0))
        if self.path != "/v1/chat/completions" or not 0 < length < 4096:
            self.reply(400, {})
            return
        body = json.loads(self.rfile.read(length))
        if body.get("model") != model or body.get("max_tokens") != 1:
            self.reply(400, {})
            return
        if any(message.get("content") == "Reply with one short greeting."
               for message in body.get("messages", [])):
            greetings.append(True)
        self.reply(200, {"id": "manager-quickstart-fixture", "object": "chat.completion",
                         "created": 1, "model": model, "choices": [{"index": 0,
                         "finish_reason": "stop", "message": {"role": "assistant", "content": "ok"}}],
                         "usage": {"prompt_tokens": 8, "completion_tokens": 1, "total_tokens": 9}})


with tempfile.TemporaryDirectory(prefix="mr-") as raw, ThreadingHTTPServer(("127.0.0.1", 0), Model) as server:
    root = Path(raw)
    # Provide only Bash/Python on PATH, never a Router. The absolute receipt
    # binary remains outside PATH. No provider or existing user config is used.
    tools = root / "tools"
    tools.mkdir()
    for name in ("bash", "python3"):
        target = shutil.which(name)
        assert target
        (tools / name).symlink_to(target)
    env = {"PATH": str(tools), "HOME": str(root), "NO_PROXY": "*", "LANG": "C.UTF-8"}
    assert shutil.which("soulsteads-router", path=env["PATH"]) is None
    with socket.socket() as reservation:
        reservation.bind(("127.0.0.1", 0))
        port = reservation.getsockname()[1]
    assert port != server.server_port and port != 4001
    worker = threading.Thread(target=server.serve_forever, daemon=True)
    worker.start()
    state = root / "state"
    command = ["bash", str(script), "--binary", str(binary),
               "--upstream", f"http://127.0.0.1:{server.server_port}/v1",
               "--model", model, "--context", "4096", "--state", str(state),
               "--port", str(port), "--check"]
    try:
        result = subprocess.run(command, env=env, capture_output=True, text=True, timeout=120)
        key_path = state / "client.key"
        key = key_path.read_text().strip() if key_path.exists() else ""
        diagnostic = result.stdout + result.stderr
        if key:
            diagnostic = diagnostic.replace(key, "[redacted]")
        assert result.returncode == 0, diagnostic[-4000:]
        assert "Verified one completion on local-chat" in result.stdout
        assert f"Restart with executable {binary} and policy" in result.stdout
        assert not (state / "soulsteads-router").exists(), "unexpected fallback download"
        assert key and key not in result.stdout and key not in result.stderr
        assert len(greetings) == 1
        again = subprocess.run(command, env=env, capture_output=True, text=True, timeout=10)
        assert again.returncode != 0 and "--state already exists" in again.stderr
        assert key_path.read_text().strip() == key
        assert len(greetings) == 1
    finally:
        server.shutdown()
        worker.join(timeout=5)
print("PASS: installed Router v0.4.0 setup with receipt binary absent from PATH; first completion and safe rerun verified")
