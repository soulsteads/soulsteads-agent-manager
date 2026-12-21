#!/usr/bin/env bash
# Disposable mount/PID fixture. Only the ephemeral loopback SSH/HTTP endpoints are exposed.
set -euo pipefail
[[ $(id -u) != 0 ]]
repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
: "${MANAGER_BIN:?Set an absolute path to the built Manager}"
: "${SKILLSTORE_ARTIFACT:?Set an absolute path to a reviewed standalone native Skillstore ELF}"
: "${NODE_PATH:?Set an absolute Node module path containing Playwright}"
: "${CHROMIUM_BIN:?Set an absolute executable path to Chromium}"
root=$(mktemp -d /tmp/software-vault.XXXXXXXX)
trap 'rm -rf -- "$root"' EXIT
umask 077
mkdir "$root/home" "$root/tmp"
printf 'sam-fixture::%s:%s::/mnt/fixture/home:/bin/sh\n' "$(id -u)" "$(id -g)" > "$root/passwd"
printf 'sam-fixture:x:%s:\n' "$(id -g)" > "$root/group"
mounts=()
for dir in /usr /etc /opt /var /tmp /home; do
  if [[ -d $dir ]]; then mounts+=(--ro-bind "$dir" "$dir"); fi
done
for path in /bin /sbin /lib /lib64; do
  if [[ -L $path ]]; then mounts+=(--symlink "$(readlink "$path")" "$path")
  elif [[ -d $path ]]; then mounts+=(--ro-bind "$path" "$path"); fi
done
for path in "$repo" "$NODE_PATH" "$MANAGER_BIN" "$SKILLSTORE_ARTIFACT" "$CHROMIUM_BIN"; do
  mounts+=(--ro-bind "$path" "$path")
done
bwrap --tmpfs / "${mounts[@]}" --unshare-pid --die-with-parent --new-session \
  --tmpfs /mnt --bind "$root" /mnt/fixture --proc /proc --dev /dev \
  --tmpfs /etc/ssh --tmpfs /run --dir /run/sshd \
  --ro-bind "$root/passwd" /etc/passwd --ro-bind "$root/group" /etc/group \
  --chdir /mnt/fixture --clearenv --setenv HOME /mnt/fixture/home --setenv TMPDIR /mnt/fixture/tmp \
  --setenv PATH /usr/sbin:/usr/bin:/sbin:/bin --setenv PYTHONDONTWRITEBYTECODE 1 \
  --setenv NODE_PATH "$NODE_PATH" --setenv NODE "$(command -v node)" --setenv CHROMIUM_BIN "$CHROMIUM_BIN" \
  --setenv MANAGER_BIN "$MANAGER_BIN" --setenv SKILLSTORE_ARTIFACT "$SKILLSTORE_ARTIFACT" \
  /usr/bin/python3 "$repo/tests/software_vault.py" "${1:-vault}"
