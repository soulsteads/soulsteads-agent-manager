"""Exercise Manager's real collector with disposable staged package fixtures."""
from hashlib import sha256
import json
import runpy
from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[1]
NAME = "soulsteads-agent-manager"
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]


class CollectorTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.matrix = self.root / "matrix"
        self.matrix.mkdir()
        for platform, arch in (("linux-x86_64", "amd64"), ("linux-aarch64", "arm64"),
                               ("macos-x86_64", None), ("macos-arm64", None)):
            stage = self.matrix / ("manager-" + platform)
            stage.mkdir()
            names = [f"{NAME}-v{VERSION}-{platform}.tar.gz"]
            if arch:
                names.append(f"{NAME}_{VERSION}_{arch}.deb")
                (stage / "GLIBC-MINIMUM").write_text("2.39\n")
            for name in names:
                (stage / name).write_bytes(("Synthetic fixture: " + name).encode())
            self.write_manifest(stage, names)
        self.stage = self.matrix / "manager-linux-x86_64"
        self.names = [f"{NAME}-v{VERSION}-linux-x86_64.tar.gz",
                      f"{NAME}_{VERSION}_amd64.deb"]
        self.output = self.root / "output"

    def write_manifest(self, stage, names):
        (stage / "SHA256SUMS").write_text("".join(
            f"{sha256((stage / name).read_bytes()).hexdigest()}  {name}\n" for name in names))

    def collect(self):
        return subprocess.run([sys.executable, "-B", ROOT / "scripts/collect-release.py",
                              self.matrix, self.output], capture_output=True, text=True)

    def test_pinned_platform_source_components(self):
        vendor = ROOT / "vendor"
        manifest_path = vendor / "soulsteads-platform/components.json"
        manifest = json.loads(manifest_path.read_bytes())
        self.assertEqual(manifest["source_commit"], "ea2e08ec4a86508fa34d7a32b639c0ee8504b59a")
        self.assertEqual(manifest["repository"], "https://github.com/soulsteads/soulsteads-platform")
        self.assertEqual(manifest["schema_version"], 1)
        sources = {
            "python-release": ("tooling/platform_release.py", "platform_release.py"),
            "python-cargo-deps": ("tooling/platform_cargo_deps.py", "platform_cargo_deps.py"),
            "rust-systemd-literal": ("crates/platform-service/src/systemd_literal.rs", "systemd_literal.rs"),
        }
        self.assertEqual(set(manifest["components"]), set(sources))
        expected_files = {"soulsteads-platform/components.json",
                          "../LICENSE", "../NOTICE"}
        for name, (source, filename) in sources.items():
            rel = "soulsteads-platform/" + filename
            expected_files.add(rel)
            data = (vendor / rel).read_bytes()
            self.assertEqual(manifest["components"][name], {
                "source": source, "file": filename, "bytes": len(data),
                "sha256": sha256(data).hexdigest(),
            })
        pins = (vendor / "soulsteads-platform.sha256").read_text().splitlines()
        self.assertEqual(len(pins), len(expected_files))
        self.assertEqual(set(pins), {
            f"{sha256((vendor / path).read_bytes()).hexdigest()}  {path}"
            for path in expected_files
        })

    def test_notice_traversal_preserves_normal_build_and_mixed_edges(self):
        collector = runpy.run_path(str(ROOT / "scripts/cargo-release-notices.py"))
        traversal = collector["linked_dependencies"]

        def dep(package, *kinds):
            return {"pkg": package, "dep_kinds": [{"kind": kind} for kind in kinds]}

        graph = {"resolve": {"root": "app", "nodes": [
            {"id": "app", "deps": [dep("normal", None), dep("build", "build"),
                                     dep("mixed", "dev", None), dep("dev-only", "dev")]},
            {"id": "normal", "deps": [dep("leaf", None), dep("mixed", None)]},
            {"id": "build", "deps": [dep("leaf", "build")]},
            {"id": "mixed", "deps": [dep("normal", None)]},
            {"id": "leaf", "deps": []},
            {"id": "dev-only", "deps": [dep("excluded-leaf", None)]},
            {"id": "excluded-leaf", "deps": []},
        ]}}
        self.assertEqual(traversal(graph), {"normal", "build", "mixed", "leaf"})
        graph["resolve"]["root"] = None
        with self.assertRaisesRegex(ValueError, "Use the application manifest with a single root package"):
            traversal(graph)

    def test_actual_aggregate_and_existing_destination(self):
        result = self.collect()
        self.assertEqual(result.returncode, 0, result.stderr)
        files = {path.name: path.read_bytes() for path in self.output.iterdir()}
        self.assertEqual(len(files), 8)
        self.assertEqual(files["GLIBC-MINIMUM"], b"linux-x86_64 2.39\nlinux-aarch64 2.39\n")
        self.assertEqual(files["SHA256SUMS"], "".join(
            f"{sha256(data).hexdigest()}  {name}\n"
            for name, data in sorted(files.items()) if name != "SHA256SUMS").encode("ascii"))
        self.assertNotEqual(self.collect().returncode, 0)
        self.assertEqual(files, {path.name: path.read_bytes() for path in self.output.iterdir()})

    def test_missing_extra_bad_abi_and_digest_refused_before_output(self):
        path = self.stage / self.names[0]
        original = path.read_bytes()
        path.unlink()
        self.assertNotEqual(self.collect().returncode, 0)
        self.assertFalse(self.output.exists())
        path.write_bytes(original)
        extra = self.stage / "unexpected"
        extra.touch()
        self.assertNotEqual(self.collect().returncode, 0)
        self.assertFalse(self.output.exists())
        extra.unlink()
        abi = self.stage / "GLIBC-MINIMUM"
        abi.write_text("not-a-version")
        self.assertNotEqual(self.collect().returncode, 0)
        self.assertFalse(self.output.exists())
        abi.write_text("2.39\n")
        path.write_bytes(b"changed since recorded")
        self.assertNotEqual(self.collect().returncode, 0)
        self.assertFalse(self.output.exists())

    def test_empty_payload_is_not_admitted_to_final_manifest(self):
        # Stage receipt matches zero bytes, but the shared helper refuses an
        # empty package rather than emitting a manifest for it.
        (self.stage / self.names[0]).write_bytes(b"")
        self.write_manifest(self.stage, self.names)
        self.assertNotEqual(self.collect().returncode, 0)
        self.assertFalse((self.output / "SHA256SUMS").exists())


if __name__ == "__main__":
    unittest.main()
