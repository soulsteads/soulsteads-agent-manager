"""Validate the four native package outputs and create the release asset set."""

import hashlib
from pathlib import Path
import re
import shutil
import sys
import tomllib

# Build-time helper, pinned and verified in vendor/soulsteads-platform.sha256.
sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "vendor" / "soulsteads-platform"))
from platform_release import generate_checksums, read_manifest

name = "soulsteads-agent-manager"
platforms = {
    "linux-x86_64": "amd64",
    "linux-aarch64": "arm64",
    "macos-x86_64": None,
    "macos-arm64": None,
}
with (Path(__file__).resolve().parents[1] / "Cargo.toml").open("rb") as manifest:
    version = tomllib.load(manifest)["package"]["version"]
assert re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version)

matrix, output = map(Path, sys.argv[1:])
assert {entry.name for entry in matrix.iterdir()} == {f"manager-{p}" for p in platforms}
assert not output.exists()
verified = []
abi = []
for platform, deb_arch in platforms.items():
    stage = matrix / f"manager-{platform}"
    names = {f"{name}-v{version}-{platform}.tar.gz"}
    if deb_arch:
        names.add(f"{name}_{version}_{deb_arch}.deb")
        minimum = (stage / "GLIBC-MINIMUM").read_text().strip()
        assert re.fullmatch(r"[0-9]+\.[0-9]+(?:\.[0-9]+)?", minimum)
        abi.append(f"{platform} {minimum}")
    expected = names | {"SHA256SUMS"} | ({"GLIBC-MINIMUM"} if deb_arch else set())
    assert {entry.name for entry in stage.iterdir()} == expected
    lines = (stage / "SHA256SUMS").read_text().splitlines()
    assert len(lines) == len(names)
    manifest = {}
    for line in lines:
        digest, asset = line.split("  ", 1)
        assert re.fullmatch(r"[0-9a-f]{64}", digest)
        assert asset in names and asset not in manifest
        artifact = stage / asset
        with artifact.open("rb") as stream:
            assert hashlib.file_digest(stream, "sha256").hexdigest() == digest, asset
        manifest[asset] = digest
        verified.append((artifact, digest))
    assert set(manifest) == names

output.mkdir()
for artifact, _ in verified:
    shutil.copyfile(artifact, output / artifact.name)
abi_path = output / "GLIBC-MINIMUM"
abi_path.write_text("\n".join(abi) + "\n")
verified.append((abi_path, hashlib.sha256(abi_path.read_bytes()).hexdigest()))
expected_digests = {artifact.name: digest for artifact, digest in verified}
manifest = generate_checksums(output, expected_digests)
if read_manifest(manifest.read_bytes(), expected_digests) != expected_digests:
    manifest.unlink()
    raise ValueError("Copied artifact checksum differs from the verified staged digest")
print(f"Verified four archives, two Debian packages and the Linux ABI floor for {name} {version}.")
