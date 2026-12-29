#!/usr/bin/env bash
# Fresh trusted checkout only; review the Platform revision and manifest pin together.
set -euo pipefail
PLATFORM_COMMIT=8a04f3085ed33b589180eb2d1be0e52c64a152fe
PLATFORM_MANIFEST_SHA=84c2553ee5102817c9ba1332c3e6f46f538ee82006b2565346bfe061bc4283c7
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
export GIT_TERMINAL_PROMPT=0 GIT_ALLOW_PROTOCOL=https
[[ "$PLATFORM_COMMIT" =~ ^[0-9a-f]{40}$ ]]
[[ -f .gitmodules && ! -L .gitmodules ]]
modules=$(git rev-parse HEAD:.gitmodules)
[[ "$(git ls-tree HEAD -- .gitmodules)" == "100644 blob $modules"$'\t.gitmodules' ]]
[[ "$(git ls-files --stage -- .gitmodules)" == "100644 $modules 0"$'\t.gitmodules' ]]
[[ "$(git hash-object --no-filters .gitmodules)" == "$modules" ]]
git config --no-includes --blob HEAD:.gitmodules -z --list |
  cmp -s - <(printf '%s\0' $'submodule.platform.path\nplatform' \
    $'submodule.platform.url\nhttps://github.com/soulsteads/soulsteads-platform')
[[ "$(git ls-tree HEAD -- platform)" == "160000 commit $PLATFORM_COMMIT"$'\tplatform' ]]
[[ "$(git ls-files --stage -- platform)" == "160000 $PLATFORM_COMMIT 0"$'\tplatform' ]]
# Fresh checkout: no pre-existing local submodule URL override.
if git config --local --get-all submodule.platform.url >/dev/null; then
  exit 1
fi
git -c submodule.recurse=false -c credential.helper= submodule update --init --checkout -- platform
python3 -B platform/tooling/component_bundle.py verify-consumer \
  --consumer . \
  --bundle vendor/soulsteads-platform \
  --commit "$PLATFORM_COMMIT" \
  --component python-release \
  --component python-cargo-deps \
  --component rust-systemd-literal \
  --component rust-owner-input \
  --component rust-local-registration \
  --component rust-strict-json \
  --component rust-product-settings \
  --component rust-config-reviews \
  --component rust-database \
  --component rust-config-store \
  --component rust-config-postgres \
  --component rust-config-sqlite \
  --component rust-config-cli \
  --component rust-product-adapter \
  --component rust-messaging-settings \
  --component rust-product-json-fields \
  --component ui-config-storage \
  --component ui-config-storage-css \
  --component rust-desktop-session \
  --component rust-product-app \
  --component rust-user-layout \
  --component rust-service-control \
  --component rust-service-launchd \
  --component rust-service-systemd \
  --component rust-user-service \
  --manifest-sha256 "$PLATFORM_MANIFEST_SHA"
# Exact shared Apache terms; preserve the upstream attribution in the root NOTICE.
python3 -B - <<'PYLEGAL'
from pathlib import Path
def terms(path):
    raw, marker, _ = Path(path).read_bytes().partition(b'END OF TERMS AND CONDITIONS')
    if not marker:
        raise SystemExit(f"missing Apache terms in {path}")
    return raw.strip()
if terms("LICENSE") != terms("platform/LICENSE"):
    raise SystemExit("root Apache terms differ from Platform")
if Path("NOTICE").read_bytes().count(Path("platform/NOTICE").read_bytes()) != 1:
    raise SystemExit("root NOTICE must retain the Platform attribution exactly once")
PYLEGAL
(cd vendor && shasum -a 256 -c soulsteads-platform.sha256)


# Separately reviewed standalone installer source fragments; runtime Gitlink
# remains independent. Canonical Platform main 147755eab640fb8271acab05cb8f6dd97f81062c,
# source bundle manifest SHA-256 80cca0929f6921a50e71035b0cfa303f4763a0af0ffc0e746ff6a1410131bd85.
# Root script is self-contained; do not duplicate the fragment files in this repo.
printf '%s  %s\n' '124f7e24f9039fd37421a6cf3efbe16c172fe089f369a4acbca10439c9a183db' 'install.sh' | shasum -a 256 -c -
python3 -B - <<'PYINSTALLER'
from pathlib import Path
import hashlib

fragments = {
    "installer-release-resolver": "e2fb825473d2aad142f7e9c5cc386e8053cc7bba67ad2c8e7e69ee51d98be7e1",
    "source-checkout": "16c459a6d99ca6c982c7a61403f3f0560c1cb3d1be1cb4a9e78d374a55908e23",
    "version-probe": "25514fcb07bd179250a6e68570b0383418bc8e07790178b83b2e3afc4e8bf243",
}
script = Path("install.sh").read_bytes()
for marker, expected in fragments.items():
    begin = f"# BEGIN exact Platform {marker} (147755ea)\n".encode()
    end = f"# END exact Platform {marker}\n".encode()
    if script.count(begin) != 1 or script.count(end) != 1:
        raise SystemExit("installer source marker missing or repeated")
    embedded = script.split(begin, 1)[1].split(end, 1)[0]
    if hashlib.sha256(embedded).hexdigest() != expected:
        raise SystemExit(f"embedded installer fragment differs: {marker}")
print("Verified the exact independently pinned standalone installer fragments.")
PYINSTALLER

# Separate immutable Platform #22 candidate; current runtime pins remain unchanged.
# Reviewed source revision: 09b3be7a08c2f7624a92e8a3aad141b46aefbeaf
python3 -B - <<'PYUPGRADE'
from pathlib import Path
import hashlib
script = Path("install.sh").read_bytes()
for marker, expected in {
    "verified-release-publish": "b036558a788762511c3b3af35b72e5f17c27c5e7008e44826c72ea5e4dd3108d",
    "linux-user-service-upgrade": "7729c2664efd1891200999d734007ef4c2457c46568c4473cd918643931be46d",
}.items():
    begin = f"# BEGIN exact Platform {marker} (09b3be7a)\n".encode()
    end = f"# END exact Platform {marker}\n".encode()
    assert script.count(begin) == 1 and script.count(end) == 1
    assert hashlib.sha256(script.split(begin, 1)[1].split(end, 1)[0]).hexdigest() == expected
print("Verified exact common release upgrade and Linux user-service fragments.")
PYUPGRADE
