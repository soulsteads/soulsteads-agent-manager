#!/usr/bin/env bash
# Package the native release executable and smoke the unpacked CLI.
set -euo pipefail
umask 022
export LC_ALL=C
repo=$(cd -- "$(dirname -- "$0")/.." && pwd -P)
name=soulsteads-agent-manager
binary=${1:?usage: package-release.sh BINARY OUTPUT_DIRECTORY}
output=${2:?usage: package-release.sh BINARY OUTPUT_DIRECTORY}
[[ -f "$binary" && -x "$binary" && ! -L "$binary" ]]
version=$(sed -nE 's/^version = "([0-9]+\.[0-9]+\.[0-9]+)"$/\1/p' "$repo/Cargo.toml")
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
[[ "$("$binary" --version)" == "$name $version" ]]
case "$(uname -s):$(uname -m)" in
  Linux:x86_64) platform=linux-x86_64; deb_arch=amd64; machine='Advanced Micro Devices X86-64' ;;
  Linux:aarch64|Linux:arm64) platform=linux-aarch64; deb_arch=arm64; machine=AArch64 ;;
  Darwin:x86_64) platform=macos-x86_64; deb_arch=; machine=x86_64 ;;
  Darwin:arm64) platform=macos-arm64; deb_arch=; machine=arm64 ;;
  *) printf '%s\n' 'Unsupported Manager release platform.' >&2; exit 1 ;;
esac
if [[ -n "$deb_arch" ]]; then
  readelf -h "$binary" | grep -F "Machine:" | grep -F "$machine" >/dev/null
  dynamic=$(readelf -d "$binary")
  while IFS= read -r library; do
    case "$library" in
      libc.so.6|libm.so.6|libgcc_s.so.1|ld-linux-x86-64.so.2|ld-linux-aarch64.so.1) ;;
      *) printf 'Unaccounted Linux runtime library: %s\n' "$library" >&2; exit 1 ;;
    esac
  done < <(sed -n '/(NEEDED)/s/.*\[\([^]]*\)\].*/\1/p' <<< "$dynamic")
  glibc=$(readelf --version-info "$binary" | awk '{for (i=1; i<=NF; i++) if ($i ~ /^GLIBC_[0-9]+\.[0-9]+(\.[0-9]+)?$/) {sub(/^GLIBC_/, "", $i); print $i}}' | sort -Vu | tail -n 1)
  [[ "$glibc" =~ ^[0-9]+\.[0-9]+(\.[0-9]+)?$ ]]
else
  [[ "$(lipo -archs "$binary")" == "$machine" ]]
fi
mkdir -p -- "$output"
output=$(cd -- "$output" && pwd -P)
bundle="$name-v$version-$platform"
tarball="$bundle.tar.gz"
debian="${name}_${version}_${deb_arch}.deb"
[[ ! -e "$output/$tarball" && ! -e "$output/SHA256SUMS" ]]
if [[ -n "$deb_arch" ]]; then
  [[ ! -e "$output/$debian" && ! -e "$output/GLIBC-MINIMUM" ]]
fi
work=$(mktemp -d "${TMPDIR:-/tmp}/manager-package.XXXXXXXX")
trap 'rm -r -- "$work"' EXIT
mkdir -p "$work/$bundle/bin" "$work/unpacked"
install -m 755 "$binary" "$work/$bundle/bin/$name"
install -m 755 "$repo/install.sh" "$work/$bundle/install.sh"
install -m 644 "$repo/LICENSE" "$repo/NOTICE" "$repo/README.md" "$repo/CHANGELOG.md" "$work/$bundle/"
python3 -B "$repo/scripts/cargo-release-notices.py" "$repo/Cargo.toml" \
  "$work/$bundle/dependency-notices" --supplemental "$repo/licenses/cargo"
tar -czf "$work/$tarball" -C "$work" "$bundle"
tar -xzf "$work/$tarball" -C "$work/unpacked"
cmp "$binary" "$work/unpacked/$bundle/bin/$name"
test -s "$work/unpacked/$bundle/dependency-notices/INDEX.txt"
diff -r "$work/$bundle/dependency-notices" "$work/unpacked/$bundle/dependency-notices"
MANAGER_BIN="$work/unpacked/$bundle/bin/$name" python3 -B "$repo/tests/fleet.py"
files=("$tarball")
if [[ -n "$deb_arch" ]]; then
  mkdir -p "$work/deb/DEBIAN" "$work/deb/usr/bin" "$work/deb/usr/share/doc/$name" "$work/deb/usr/share/$name"
  install -m 755 "$binary" "$work/deb/usr/bin/$name"
  install -m 755 "$repo/install.sh" "$work/deb/usr/share/$name/install.sh"
  install -m 644 "$repo/LICENSE" "$work/deb/usr/share/doc/$name/copyright"
  install -m 644 "$repo/NOTICE" "$repo/CHANGELOG.md" "$repo/README.md" "$work/deb/usr/share/doc/$name/"
  cp -R "$work/$bundle/dependency-notices" "$work/deb/usr/share/doc/$name/"
  cat > "$work/deb/DEBIAN/control" <<CONTROL
Package: $name
Version: $version
Section: admin
Priority: optional
Architecture: $deb_arch
Maintainer: Soulsteads <soulsteads@gmail.com>
Depends: libc6 (>= $glibc), libgcc-s1
Homepage: https://github.com/soulsteads/soulsteads-agent-manager
Description: Private console for managing Soulsteads agents and enrolled machines
 The Manager CLI can explicitly install a user service using the packaged installer.
CONTROL
  dpkg-deb --root-owner-group --build "$work/deb" "$work/$debian"
  [[ "$(dpkg-deb -f "$work/$debian" Package)" == "$name" ]]
  [[ "$(dpkg-deb -f "$work/$debian" Version)" == "$version" ]]
  [[ "$(dpkg-deb -f "$work/$debian" Architecture)" == "$deb_arch" ]]
  [[ "$(dpkg-deb -f "$work/$debian" Depends)" == "libc6 (>= $glibc), libgcc-s1" ]]
  dpkg-deb -x "$work/$debian" "$work/unpacked/deb"
  cmp "$binary" "$work/unpacked/deb/usr/bin/$name"
  diff -r "$work/unpacked/$bundle/dependency-notices" "$work/unpacked/deb/usr/share/doc/$name/dependency-notices"
  [[ "$("$work/unpacked/deb/usr/bin/$name" --version)" == "$name $version" ]]
  printf '%s\n' "$glibc" > "$output/GLIBC-MINIMUM"
  files+=("$debian")
fi
for file in "${files[@]}"; do
  install -m 644 "$work/$file" "$output/$file"
done
(cd "$output"; shasum -a 256 "${files[@]}" > SHA256SUMS; shasum -a 256 -c SHA256SUMS)
