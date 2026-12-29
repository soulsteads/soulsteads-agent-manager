"""Exercise Manager's real collector with disposable staged package fixtures."""
from hashlib import sha256
import json
import re
import runpy
import shutil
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
        # Use the same reviewed pin as the source verification step. This test
        # also runs from source archives without Git metadata or a submodule.
        verifier = (ROOT / "scripts/verify-platform.sh").read_text().splitlines()
        pin, = (line.removeprefix("PLATFORM_COMMIT=") for line in verifier
                if line.startswith("PLATFORM_COMMIT="))
        self.assertRegex(pin, r"^[0-9a-f]{40}$")
        self.assertEqual(manifest["source_commit"], pin)
        self.assertEqual(manifest["repository"], "https://github.com/soulsteads/soulsteads-platform")
        self.assertEqual(manifest["schema_version"], 1)
        sources = {
            "python-release": ("tooling/platform_release.py", "platform_release.py"),
            "python-cargo-deps": ("tooling/platform_cargo_deps.py", "platform_cargo_deps.py"),
            "rust-strict-json": ("crates/platform-config/src/strict_json.rs", "strict_json.rs"),
            "rust-product-settings": ("crates/platform-config/src/product_settings.rs", "product_settings.rs"),
            "rust-owner-input": ("crates/platform-auth/src/owner_input.rs", "owner_input.rs"),
            "rust-local-registration": ("crates/platform-auth/src/local_registration.rs", "local_registration.rs"),
            "rust-desktop-session": ("crates/platform-web-security/src/desktop_session.rs", "desktop_session.rs"),
            "rust-product-app": ("crates/platform-core/src/product_app.rs", "product_app.rs"),
            "rust-user-layout": ("crates/platform-core/src/user_layout.rs", "user_layout.rs"),
            "rust-user-service": ("crates/platform-service/src/user_service.rs", "user_service.rs"),
            "rust-service-control": ("crates/platform-service/src/control.rs", "control.rs"),
            "rust-service-systemd": ("crates/platform-service/src/service_systemd.rs", "service_systemd.rs"),
            "rust-service-launchd": ("crates/platform-service/src/service_launchd.rs", "service_launchd.rs"),
            "rust-systemd-literal": ("crates/platform-service/src/systemd_literal.rs", "systemd_literal.rs"),
            "rust-config-store": ("crates/platform-config-store/src/config_store.rs", "config_store.rs"),
            "rust-database": ("crates/platform-config-store/src/database.rs", "database.rs"),
            "rust-config-reviews": ("crates/platform-config-store/src/config_reviews.rs", "config_reviews.rs"),
            "rust-config-postgres": ("crates/platform-config-store/src/config_postgres.rs", "config_postgres.rs"),
            "rust-config-sqlite": ("crates/platform-config-store/src/config_sqlite.rs", "config_sqlite.rs"),
            "rust-config-cli": ("crates/platform-config-store/src/config_cli.rs", "config_cli.rs"),
            "rust-product-adapter": ("crates/platform-product-adapters/src/product_adapter.rs", "product_adapter.rs"),
            "rust-messaging-settings": ("crates/platform-product-adapters/src/messaging_settings.rs", "messaging_settings.rs"),
            "rust-product-json-fields": ("crates/platform-product-adapters/src/product_json_fields.rs", "product_json_fields.rs"),
            "ui-config-storage": ("ui/config-storage.js", "config-storage.js"),
            "ui-config-storage-css": ("ui/config-storage.css", "config-storage.css"),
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

    def test_pinned_objc2_notices_and_negative_controls(self):
        # Offline fixture for the two exact published registry packages. Native
        # package CI obtains real Cargo metadata; this pins failure behavior.
        collect = runpy.run_path(str(ROOT / "scripts/cargo-release-notices.py"))["collect"]
        revision = "7b1abfd750a2cacaea71d6a56ecfb83cb7de560b"
        notice_sha = "7f976f7e9cb2d87df7230606feb932c3f21ac0e664045a775b600046ff850c54"
        registry = "registry+https://github.com/rust-lang/crates.io-index"
        for crate, checksum in (
            ("objc2-core-foundation", "2a180dd8642fa45cdb7dd721cd4c11b1cadd4929ce112ebd8b9f5803cc79d536"),
            ("objc2-system-configuration", "7216bd11cbda54ccabcab84d523dc93b858ec75ecfb3a7d89513fa22464da396"),
        ):
            with self.subTest(crate=crate), tempfile.TemporaryDirectory(prefix="manager-objc2-notice-") as directory:
                root = Path(directory)
                name = f"{crate}-0.3.2"
                source = root / "registry" / name
                source.mkdir(parents=True)
                manifest = source / "Cargo.toml"
                manifest.touch()
                vcs = source / ".cargo_vcs_info.json"
                vcs.write_text(json.dumps({"git": {"sha1": revision}, "path_in_vcs": f"framework-crates/{crate}"}))
                lock = root / "Cargo.lock"
                lock.write_text(f'[[package]]\nname="{crate}"\nversion="0.3.2"\nsource="{registry}"\nchecksum="{checksum}"\n')
                supplemental = root / "supplemental"
                supplemental.mkdir()
                notices = supplemental / name
                shutil.copytree(ROOT / "licenses/cargo" / name, notices)
                package = {"name": crate, "version": "0.3.2", "id": name,
                           "manifest_path": str(manifest), "license_file": None,
                           "license": "Zlib OR Apache-2.0 OR MIT", "source": registry,
                           "repository": "https://github.com/madsmtm/objc2"}
                metadata = {"workspace_root": str(root), "packages": [package],
                            "resolve": {"root": "root", "nodes": [
                                {"id": "root", "deps": [{"pkg": name, "dep_kinds": [{"kind": None}]}]},
                                {"id": name, "deps": []}]}}
                origin, notice = notices / "ORIGIN.txt", notices / "LICENSE.md"
                output = root / "good"
                collect(metadata, "aarch64-apple-darwin", supplemental, output)
                self.assertEqual((output / name / "LICENSE.md").read_bytes(), notice.read_bytes())
                self.assertEqual(sha256(notice.read_bytes()).hexdigest(), notice_sha)
                self.assertIn(b"Apple SDKs", notice.read_bytes())
                self.assertIn(b"unclear whether distributing derived works", notice.read_bytes())
                self.assertEqual((output / name / "ORIGIN.txt").read_bytes(), origin.read_bytes())
                self.assertIn(name, (output / "INDEX.txt").read_text())
                for file, bad, reason in (
                    (notice, None, "Missing or altered pinned upstream license"),
                    (notice, notice.read_bytes() + b"altered", "Missing or altered pinned upstream license"),
                    (origin, None, "Missing or incorrect pinned upstream provenance"),
                    (origin, origin.read_bytes().replace(revision.encode(), b"0" * 40), "Missing or incorrect pinned upstream provenance"),
                    (vcs, vcs.read_bytes().replace(revision.encode(), b"0" * 40), "Unexpected upstream VCS provenance"),
                    (lock, lock.read_bytes().replace(checksum.encode(), b"0" * 64), "Unexpected locked upstream package"),
                ):
                    original = file.read_bytes()
                    if bad is None:
                        file.unlink()
                    else:
                        file.write_bytes(bad)
                    try:
                        with self.assertRaisesRegex(ValueError, reason):
                            collect(metadata, "aarch64-apple-darwin", supplemental, root / "rejected")
                        self.assertFalse((root / "rejected").exists())
                    finally:
                        file.write_bytes(original)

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


@unittest.skipUnless((ROOT / ".github/workflows/ci.yml").is_file(), "requires the source checkout workflows")
class WorkflowDispatchTests(unittest.TestCase):
    def test_automatic_linux_and_manual_macos(self):
        for workflow_name, check_name in (("ci.yml", "Native checks"),
                                          ("installer-smoke.yml", "Homebrew and streamed Bash")):
            workflow = (ROOT / ".github/workflows" / workflow_name).read_text()
            match = re.search(r"(?m)^        os: \$\{\{ fromJSON\(github\.event_name == 'workflow_dispatch' && '([^']+)' \|\| '([^']+)'\) \}\}$", workflow)
            self.assertIsNotNone(match)
            manual, automatic = map(json.loads, match.groups())
            self.assertEqual(automatic, ["ubuntu-latest"])
            self.assertEqual(manual, ["ubuntu-latest", "macos-latest"])
            self.assertIn(f"name: {check_name} ($" + "{{ matrix.os }})", workflow)
            self.assertIn("runs-on: $" + "{{ matrix.os }}", workflow)
            self.assertIn("  workflow_dispatch:", workflow)

        release = (ROOT / ".github/workflows/release-package.yml").read_text()
        self.assertEqual(release.split("\non:\n", 1)[1].split("\npermissions:\n", 1)[0].strip(), "workflow_dispatch:")
        expected = ["linux-x86_64", "linux-aarch64", "macos-x86_64", "macos-arm64"]
        self.assertEqual(re.findall(r"(?m)^            platform: (\S+)$", release), expected)
        self.assertIn("needs: package", release)
        self.assertIn("python3 scripts/collect-release.py matrix release-assets", release)
        self.assertIn("contents: read", release)
        self.assertNotIn("contents: write", release)
        self.assertNotIn("release upload", release)


if __name__ == "__main__":
    unittest.main()
