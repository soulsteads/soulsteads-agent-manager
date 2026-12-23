#!/usr/bin/env python3
"""Qualify official Python release packages offline, not Manager installation.

Run as an ordinary Linux x86-64 user with CPython 3.12 and local release
files. This fixture never downloads, configures or starts a product.
"""
import argparse
import hashlib
import io
import os
from pathlib import Path
import platform
import stat
import subprocess
import sys
import tarfile
import tempfile

HOME_WHEEL = "soulsteads-0.4.0-py3-none-any.whl"
HOME_SIZE = 166741
HOME_SHA = "6074b83e402ce5f70984a3ecde6ce27cec0a7898c8a47e9dc719b6e457efb27e"
SKILLSTORE_BUNDLE = "soulsteads-agent-skillstore-0.3.0-linux-amd64"
SKILLSTORE_ARCHIVE = SKILLSTORE_BUNDLE + ".tar.gz"
SKILLSTORE_SIZE = 946026
SKILLSTORE_ARCHIVE_SHA = "9bd3834f667918394c455a6e53cfac12c161f7074c51465d5d00090e98b3a9a7"
SKILLSTORE_WHEEL = "soulsteads_agent_skillstore-0.3.0-py3-none-any.whl"
SKILLSTORE_WHEEL_SIZE = 143196
SKILLSTORE_WHEEL_SHA = "70efbbc1ad1e16b1449aa57c8b2a346a86666d14230c26d616aeb3e4e1d83e82"
YAML_WHEEL = "pyyaml-6.0.3-cp312-cp312-manylinux2014_x86_64.manylinux_2_17_x86_64.manylinux_2_28_x86_64.whl"
YAML_SIZE = 807870
YAML_SHA = "ba1cc08a7ccde2d2ec775841541641e4548226580ab850948cbfda66a1befcdc"


def verify(data, size, digest):
    if len(data) != size or hashlib.sha256(data).hexdigest() != digest:
        raise ValueError("release length or SHA-256 differs from pinned metadata")
    return data


def read_reviewed(path, filename, size, digest):
    """Read bounded bytes without following a final symlink or blocking on a FIFO."""
    if path.name != filename:
        raise ValueError("select the exact official release filename")
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(fd, "rb") as stream:
        meta = os.fstat(stream.fileno())
        if not stat.S_ISREG(meta.st_mode) or meta.st_size != size:
            raise ValueError("release must be a regular file of the pinned length")
        return verify(stream.read(size + 1), size, digest)


def pinned_member(archive, member, size, digest):
    """Never unpack an archive tree or execute the bundled installer."""
    with tarfile.open(fileobj=io.BytesIO(archive), mode="r:gz") as bundle:
        matches = [entry for entry in bundle if entry.name == member]
        if len(matches) != 1 or not matches[0].isfile() or matches[0].size != size:
            raise ValueError("expected one regular pinned archive member")
        with bundle.extractfile(matches[0]) as stream:
            return verify(stream.read(size + 1), size, digest)


def run(args, home, *, check=True):
    # No user credentials, site-specific config, or service environment passed.
    return subprocess.run(
        args, cwd=home,
        env={"HOME": str(home), "PATH": "/usr/bin:/bin", "LC_ALL": "C",
             "PIP_CONFIG_FILE": os.devnull},
        check=check, timeout=90, stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )


def qualify(root, label, entry, module, distribution, version, wheel_pins, check_yaml=False):
    home = root / (label + "-home")
    home.mkdir(mode=0o700)
    stage = root / (label + "-stage")
    final = root / (label + "-final")
    interpreter = str(Path(sys.executable).absolute())
    run([interpreter, "-I", "-m", "venv", str(stage)], home)
    requirements = root / (label + "-requirements.txt")
    requirements.write_text("".join(
        f"{wheel.as_uri()} --hash=sha256:{digest}\n" for wheel, digest in wheel_pins
    ), encoding="utf-8")
    python = str(stage / "bin/python")
    run([python, "-I", "-m", "pip", "--isolated", "install",
         "--disable-pip-version-check", "--no-index", "--no-deps", "--no-compile",
         "--require-hashes", "-r", str(requirements)], home)
    run([str(stage / "bin" / entry), "--help"], home)
    metadata_check = (
        f"from importlib.metadata import version; "
        f"assert version({distribution!r}) == {version!r}"
    )
    if check_yaml:
        metadata_check += (
            "; import yaml; assert version('PyYAML') == '6.0.3'; "
            "assert yaml.__with_libyaml__"
        )
    run([python, "-I", "-c", metadata_check], home)

    # Standard pip-generated CLI scripts contain an absolute stage path.
    # Publishing a staging directory by rename (as the native installer does)
    # cannot make these launchers a working Python installation.
    stage.rename(final)
    try:
        old_script = run([str(final / "bin" / entry), "--help"], home, check=False)
    except FileNotFoundError:
        pass
    else:
        if old_script.returncode == 0:
            raise AssertionError("expected generated console script not to relocate")
    # Demonstrate the required invocation contract, not a published launcher.
    final_python = str(final / "bin/python")
    run([final_python, "-I", "-c", metadata_check], home)
    run([final_python, "-I", "-c",
         f"from {module} import main; raise SystemExit(main())", "--help"], home)
    print(f"PASS: {label} {version}, exact offline wheels and CLI help; "
          "ordinary generated console script fails after rename, isolated entrypoint works")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--home-wheel", type=Path, required=True)
    parser.add_argument("--skillstore-archive", type=Path, required=True)
    args = parser.parse_args()
    if (sys.platform != "linux" or platform.machine() != "x86_64"
            or platform.python_implementation() != "CPython"
            or sys.version_info[:2] != (3, 12) or os.getuid() == 0):
        parser.error("qualify on Linux x86-64 as an ordinary owner with CPython 3.12")
    # These file bytes, not the originally supplied paths, feed the install.
    home = read_reviewed(args.home_wheel, HOME_WHEEL, HOME_SIZE, HOME_SHA)
    archive = read_reviewed(args.skillstore_archive, SKILLSTORE_ARCHIVE,
                            SKILLSTORE_SIZE, SKILLSTORE_ARCHIVE_SHA)
    def wheel(name, size, digest):
        return pinned_member(archive, f"{SKILLSTORE_BUNDLE}/wheels/{name}", size, digest)
    old_mask = os.umask(0o077)
    try:
        with tempfile.TemporaryDirectory(prefix="manager-python-") as disposable:
            root = Path(disposable)
            wheels = root / "wheels"
            wheels.mkdir(mode=0o700)
            (wheels / HOME_WHEEL).write_bytes(home)
            (wheels / SKILLSTORE_WHEEL).write_bytes(
                wheel(SKILLSTORE_WHEEL, SKILLSTORE_WHEEL_SIZE, SKILLSTORE_WHEEL_SHA))
            (wheels / YAML_WHEEL).write_bytes(wheel(YAML_WHEEL, YAML_SIZE, YAML_SHA))
            qualify(root, "Home", "soulsteads", "soulsteads.cli", "soulsteads",
                    "0.4.0", [(wheels / HOME_WHEEL, HOME_SHA)])
            qualify(root, "Skillstore", "soulsteads-skillstore", "skillstore.cli",
                    "soulsteads-agent-skillstore", "0.3.0",
                    [(wheels / SKILLSTORE_WHEEL, SKILLSTORE_WHEEL_SHA),
                     (wheels / YAML_WHEEL, YAML_SHA)], check_yaml=True)
    finally:
        os.umask(old_mask)
    print("PASS: both stable packages; Manager, remote hosts and services were not changed")


if __name__ == "__main__":
    main()
