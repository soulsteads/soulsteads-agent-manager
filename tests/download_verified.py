#!/usr/bin/env python3
"""Test the real immutable-fixture downloader against disposable loopback TLS."""
from collections import Counter
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import ssl
import subprocess
import tempfile
import threading
import unittest

ROOT = Path(__file__).resolve().parents[1]
PAYLOAD = b"synthetic immutable archive fixture\n"
DIGEST = sha256(PAYLOAD).hexdigest()


class DownloadTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory(prefix="manager-download-fixture-")
        cls.addClassCleanup(cls.temp.cleanup)
        cls.root = Path(cls.temp.name)
        cert = cls.root / "cert.pem"
        key = cls.root / "key.pem"
        # Trust only this disposable synthetic loopback certificate for the
        # fixture. The downloader still enforces HTTPS and TLS verification.
        subprocess.run([
            "openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
            "-subj", "/CN=127.0.0.1", "-addext", "subjectAltName=IP:127.0.0.1",
            "-keyout", str(key), "-out", str(cert),
        ], check=True, capture_output=True)
        cls.env = {k: v for k, v in os.environ.items() if not k.lower().endswith("_proxy")}
        cls.env.update(HOME=str(cls.root), CURL_HOME=str(cls.root),
                       CURL_CA_BUNDLE=str(cert), NO_PROXY="127.0.0.1")
        cls.counts = Counter()

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                cls.counts[self.path] += 1
                status, data = 200, PAYLOAD
                if self.path == "/retry" and cls.counts[self.path] == 1:
                    status, data = 503, b"temporary fixture error"
                elif self.path == "/always-503":
                    status, data = 503, b"temporary fixture error"
                elif self.path == "/missing":
                    status, data = 404, b"permanent fixture error"
                elif self.path == "/denied":
                    status, data = 403, b"permanent fixture error"
                elif self.path == "/retry-later":
                    status, data = 503, b"fixture retry after deadline"
                elif self.path == "/wrong":
                    data = b"unexpected fixture bytes"
                elif self.path == "/downgrade":
                    status, data = 302, b""
                self.send_response(status)
                if self.path == "/downgrade":
                    self.send_header("Location", f"http://127.0.0.1:{self.server.server_port}/forbidden")
                elif self.path == "/retry-later":
                    self.send_header("Retry-After", "120")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def log_message(self, *_):
                pass

        cls.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        cls.addClassCleanup(cls.server.server_close)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(cert, key)
        cls.server.socket = context.wrap_socket(cls.server.socket, server_side=True)
        thread = threading.Thread(target=cls.server.serve_forever, daemon=True)
        thread.start()
        cls.addClassCleanup(thread.join, 5)
        cls.addClassCleanup(cls.server.shutdown)

    def download(self, path, digest=DIGEST):
        destination = self.root / (path.strip("/") + ".bin")
        url = f"https://127.0.0.1:{self.server.server_port}{path}"
        result = subprocess.run([
            "bash", "-c", 'set -euo pipefail; source "$1"; download_verified "$2" "$3" "$4"',
            "fixture", str(ROOT / "tests/download-verified.sh"), url, str(destination), digest,
        ], env=self.env, capture_output=True, text=True, timeout=15)
        return result, destination

    def test_transient_503_retries_then_verifies_original_bytes(self):
        result, destination = self.download("/retry")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.counts["/retry"], 2)
        self.assertEqual(destination.read_bytes(), PAYLOAD)

    def test_transient_failure_is_bounded_and_terminal(self):
        result, _ = self.download("/always-503")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.counts["/always-503"], 3)

    def test_permanent_403_and_404_are_not_retried(self):
        for path in ("/denied", "/missing"):
            with self.subTest(path=path):
                result, _ = self.download(path)
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(self.counts[path], 1)

    def test_retry_after_beyond_window_is_terminal(self):
        result, _ = self.download("/retry-later")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.counts["/retry-later"], 1)

    def test_mismatched_digest_is_terminal_without_retry(self):
        result, _ = self.download("/wrong")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.counts["/wrong"], 1)

    def test_https_redirect_cannot_downgrade(self):
        result, _ = self.download("/downgrade")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.counts["/downgrade"], 1)
        self.assertEqual(self.counts["/forbidden"], 0)


if __name__ == "__main__":
    unittest.main()
