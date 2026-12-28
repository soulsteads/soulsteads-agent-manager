#!/usr/bin/env bash
# Test only the inert installation. No running service or existing home is used.
set -euo pipefail
umask 077
[[ $(uname -s) == Linux && $(uname -m) == x86_64 && $(id -u) != 0 ]] || {
  echo 'Run as an unprivileged Linux x86-64 user.' >&2
  exit 1
}
cd -- "$(dirname -- "$0")/.."
scratch=$(mktemp -d)
trap 'rm -f -- "$scratch/archive" "$scratch/skillstore" "$scratch/build.jsonl"; rmdir -- "$scratch"' EXIT
bundle=soulsteads-agent-skillstore-rust-0.2.0-beta.1-linux-amd64
curl -qfsSL --proto '=https' --proto-redir '=https' --max-time 120 \
  "https://github.com/soulsteads/soulsteads-agent-skillstore/releases/download/rust-v0.2.0-beta.1/$bundle.tar.gz" \
  -o "$scratch/archive"
printf '%s  %s\n' 8be568e612720aa87f6e452a789c43a173db659e1bbbf3143fb178156758b9a2 "$scratch/archive" | sha256sum -c -
tar -xOzf "$scratch/archive" "$bundle/bin/soulsteads-skillstore-rust" > "$scratch/skillstore"
cargo test --locked --bin soulsteads-agent-manager --no-run --message-format=json > "$scratch/build.jsonl"
testbin=$(jq -r 'select(.executable and .target.name=="soulsteads-agent-manager") | .executable' "$scratch/build.jsonl")
test -x "$testbin"
bwrap --tmpfs / --ro-bind /usr /usr --ro-bind /etc /etc \
  --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin \
  --ro-bind "$scratch/skillstore" /test-artifact --ro-bind "$testbin" /pin-test \
  --unshare-user --unshare-pid --unshare-net --die-with-parent --new-session \
  --proc /proc --dev /dev --perms 0700 --tmpfs /tmp --chdir /tmp --clearenv \
  --setenv HOME /tmp --setenv PATH /usr/bin:/bin \
  --setenv SAM_TEST_SKILLSTORE_ARTIFACT /test-artifact \
  /pin-test --ignored --exact skillstore_install::tests::real_pinned_install_is_verified_inert_and_reopenable
