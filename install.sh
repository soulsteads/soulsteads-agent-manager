#!/usr/bin/env bash
# Install or upgrade the verified release. Keep calls at EOF so incomplete downloads cannot act.
# BEGIN exact Platform installer-release-resolver (147755ea)
# SPDX-License-Identifier: Apache-2.0
# The published release is the authority for dynamic installs. No user-supplied
# host, metadata endpoint, shell interpolation, arbitrary asset, or fallback.
resolve_tag() {
  local endpoint response effective code
  explicit_release_tag=${version:-}
  if [[ -n $version ]]; then
    endpoint="$base/releases/tag/$version"
  else
    endpoint="$base/releases/latest"
  fi
  response=$(curl -q --fail --silent --show-error --head --location --max-redirs 5 \
    --proto '=https' --proto-redir '=https' --connect-timeout 15 --max-time 30 \
    --output /dev/null --write-out '%{http_code}\t%{url_effective}' "$endpoint") \
    || die 'Could not resolve the official published GitHub release.'
  IFS=$'\t' read -r code effective <<< "$response"
  [[ $code == 200 && $effective == "$base/releases/tag/"* ]] || die 'Unexpected published release location.'
  tag=${effective#"$base/releases/tag/"}
  [[ $tag =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ && ${#tag} -le 40 \
    && $response == "$code"$'\t'"$base/releases/tag/$tag" ]] || die 'Expected a concrete numeric release tag.'
  [[ -z $version || $version == "$tag" ]] || die 'Published tag differs from the requested version.'
}

fetch() {
  local output=$1 limit=$2 duration=$3 url=$4 response code effective host
  response=$(curl -q --fail --silent --show-error --location --max-redirs 5 \
    --proto '=https' --proto-redir '=https' --connect-timeout 15 --max-time "$duration" \
    --max-filesize "$limit" --output "$output" --write-out '%{http_code}\t%{url_effective}' "$url") \
    || die 'GitHub download failed; no artifact was installed.'
  IFS=$'\t' read -r code effective <<< "$response"
  [[ $code == 200 && $effective == https://* ]] || die 'GitHub did not return a successful download.'
  host=${effective#https://}
  host=${host%%/*}
  case "$host" in
    github.com|release-assets.githubusercontent.com|objects.githubusercontent.com) ;;
    *) die 'Unexpected GitHub release attachment location.';;
  esac
  [[ $(wc -c < "$output" | tr -d ' ') -le $limit ]] || die 'Release download exceeds the approved size.'
}

# Only an explicitly selected, officially published prerelease can have an
# incomplete matrix. The public API is authoritative for channel and the
# selected asset's uploaded digest; an older stable tag is not a prerelease.
verify_partial_prerelease() {
  local metadata="$1.release.json" endpoint response
  [[ -n ${explicit_release_tag:-} && $explicit_release_tag == "$tag" ]] || die 'SHA256SUMS is missing the required release payloads.'
  command -v jq >/dev/null || die 'An incomplete prerelease requires jq to verify official GitHub metadata. Install jq or wait for the complete release.'
  [[ $base =~ ^https://github\.com/soulsteads/[a-z0-9-]+$ ]] || die 'Unexpected official release repository.'
  endpoint="https://api.github.com/repos/${base#https://github.com/}/releases/tags/$tag"
  # Do not redirect, authenticate, or parse metadata using text patterns.
  response=$(curl -q --fail --silent --show-error --proto '=https' \
    --connect-timeout 15 --max-time 30 --max-filesize 1048576 \
    --header 'Accept: application/vnd.github+json' --output "$metadata" \
    --write-out '%{http_code}\t%{url_effective}' "$endpoint") \
    || die 'Could not verify official prerelease metadata.'
  [[ $response == 200$'\t'"$endpoint" && $(wc -c < "$metadata" | tr -d ' ') -le 1048576 ]] \
    || die 'Unexpected official prerelease metadata response.'
  jq -e -s --arg tag "$tag" --arg asset "$asset" --arg digest "sha256:$digest" '
    length == 1 and (.[0] |
      type == "object" and .tag_name == $tag and .draft == false and .prerelease == true
      and (.assets | type == "array" and
        ([.[] | select(.name == $asset)] | length == 1 and
          .[0].state == "uploaded" and .[0].digest == $digest)))
  ' "$metadata" >/dev/null 2>&1 || die 'Incomplete release is not a verified published prerelease with the selected asset.'
}

verify_checksum_manifest() {
  local manifest=$1 row name sum count=0 seen=$'\n'
  local pattern='^([a-f0-9]{64})  ([A-Za-z0-9_+.-]+)$'
  digest=
  # Product adapter supplies exact full payload names (never globs or guesses).
  # Reject malformed lines, duplicates, unknown names, incomplete final
  # lines and a missing selected digest. Only verified explicit prereleases
  # may omit other payloads.
  while true; do
    row=
    if ! IFS= read -r row; then
      [[ -z $row ]] || die 'Incomplete SHA256SUMS line.'
      break
    fi
    [[ $row =~ $pattern ]] || die 'Malformed SHA256SUMS line.'
    sum=${BASH_REMATCH[1]} name=${BASH_REMATCH[2]}
    [[ $expected_names == *$'\n'"$name"$'\n'* ]] || die 'Unexpected SHA256SUMS payload.'
    [[ $seen != *$'\n'"$name"$'\n'* ]] || die 'Duplicate SHA256SUMS payload.'
    seen="$seen$name"$'\n'
    count=$((count+1))
    if [[ $name == "$asset" ]]; then digest=$sum; fi
  done < "$manifest"
  [[ -n $digest && $count -le $expected_count ]] || die 'SHA256SUMS is missing the required release payloads.'
  if [[ -n ${required_manifest_name:-} ]]; then
    [[ $seen == *$'\n'"$required_manifest_name"$'\n'* ]] || die 'SHA256SUMS is missing a required product metadata payload.'
  fi
  if [[ $count != "$expected_count" ]]; then
    verify_partial_prerelease "$manifest"
  fi
}
# END exact Platform installer-release-resolver

# BEGIN exact Platform version-probe (147755ea)
# SPDX-License-Identifier: Apache-2.0
# Private staged executable probe. identity is a fixed reviewed adapter
# literal. No publication or product initialization; caller owns diagnostics.
probe_version() {
  local executable=$1 expected=${2-} identity=${3:-$executables} reported probe_dir
  version_probe_error=
  verified_version=
  probe_dir=$(mktemp -d "$work/version-home.XXXXXXXX") || {
    version_probe_error='Could not prepare the private version check.'
    return 1
  }
  # A checksum proves bytes, not compatibility. Run only --version with an
  # isolated HOME and no inherited configuration, credentials or product env.
  chmod 700 "$executable" || {
    version_probe_error='Could not prepare the staged executable.'
    return 1
  }
  reported=$(cd "$probe_dir" && env -i PATH="$PATH" HOME="$probe_dir" TMPDIR="$work" \
    XDG_CONFIG_HOME="$probe_dir/.config" XDG_DATA_HOME="$probe_dir/.local/share" \
    "$executable" --version 2>/dev/null) || {
    version_probe_error='The verified executable cannot run on this system.'
    return 1
  }
  if [[ -n $expected ]]; then
    [[ $reported == "$identity $expected" ]] || {
      version_probe_error='Executable version differs from the selected release.'
      return 1
    }
  else
    [[ $reported == "$identity "* && ${#reported} -le 128 && $reported != *$'\n'* ]] || {
      version_probe_error='Source executable did not report the expected product identity.'
      return 1
    }
  fi
  verified_version=$reported
}
# END exact Platform version-probe

# BEGIN exact Platform source-checkout (147755ea)
# SPDX-License-Identifier: Apache-2.0
# Source acquisition only. A generated product installer supplies fixed base,
# source_verify, private work, die and require. The caller owns its lock,
# build output, publication and any separately authorized setup.
git_safe() { git -c credential.helper= -c submodule.recurse=false -c http.followRedirects=false "$@"; }

resolve_source() {
  local inherited_git ref branch
  require git
  # Discard inherited Git configuration/identity. A caller may be inside a
  # checkout whose local URL rewrites differ from official source, or set
  # TMPDIR inside that checkout.
  for inherited_git in ${!GIT_@}; do unset "$inherited_git"; done
  export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
  export GIT_TERMINAL_PROMPT=0 GIT_ALLOW_PROTOCOL=https GIT_ASKPASS=/bin/false
  export GIT_CEILING_DIRECTORIES="$work"
  git_safe init -q --bare --template= "$work/lookup"
  ref=$(git_safe -C "$work/lookup" ls-remote --refs "$base.git" refs/heads/main) || die 'Could not resolve official source.'
  IFS=$'\t' read -r revision branch <<< "$ref"
  [[ $revision =~ ^[a-f0-9]{40}$ && $branch == refs/heads/main && $ref == "$revision"$'\t'"$branch" ]] || die 'Invalid source revision.'
}

checkout_source() {
  source_dir="$work/source"
  [[ ${revision:-} =~ ^[a-f0-9]{40}$ && ! -e $source_dir && ! -L $source_dir ]] || die 'Invalid or already prepared source checkout.'
  git_safe init -q --template= "$source_dir"
  git_safe -C "$source_dir" remote add origin "$base.git"
  git_safe -C "$source_dir" fetch --no-tags --depth=1 origin "$revision" || die 'Could not fetch the exact source revision.'
  git_safe -C "$source_dir" checkout -q --detach "$revision" || die 'Could not check out official source.'
  (
    cd "$source_dir"
    [[ $(git rev-parse HEAD) == "$revision" ]] || die 'Source revision mismatch.'
    [[ -f build.sh && ! -L build.sh && -x build.sh ]] || die 'This source revision has no supported build.sh.'
    [[ $(git ls-tree HEAD -- build.sh) == 100755\ blob\ *$'\tbuild.sh' ]] || die 'Source build entrypoint is not tracked.'
  )
}

verify_source_checkout() (
  cd "$source_dir"
  [[ $(git rev-parse HEAD) == "$revision" ]] || die 'Source revision mismatch.'
  # Existing reviewed consumers have exactly one canonical Platform submodule.
  [[ $(git ls-tree -r HEAD | awk '$1 == "160000" {print $4}') == platform ]] || die 'Unexpected source submodules.'
  [[ -f .gitmodules && ! -L .gitmodules ]] || die 'Missing canonical Platform submodule declaration.'
  git config --no-includes --blob HEAD:.gitmodules -z --list |
    cmp -s - <(printf '%s\0' $'submodule.platform.path\nplatform' \
      $'submodule.platform.url\nhttps://github.com/soulsteads/soulsteads-platform') || die 'Unexpected source submodule URL.'
  case "$source_verify" in
    scripts/verify-platform.sh|scripts/verify-platform-source.sh|scripts/verify-platform-checkout.sh) ;;
    *) die 'Unknown product source verification hook.';;
  esac
  [[ -f "$source_verify" && ! -L "$source_verify" ]] || die 'Missing source verification hook.'
  entry=$(git ls-tree HEAD -- "$source_verify")
  [[ $entry == 100755\ blob\ *$'\t'"$source_verify" || $entry == 100644\ blob\ *$'\t'"$source_verify" ]] || die 'Source verification hook is not a tracked regular file.'
  bash "$source_verify"
)
# END exact Platform source-checkout


# Manager-specific release layout. Both root modes use the same official
# resolver, exact all-payload manifest and measured Linux ABI floor.
die() { printf 'install.sh: %s\n' "$*" >&2; exit 1; }
manager_target() {
    case "$(uname -s):$(uname -m)" in
        Linux:x86_64) target=linux-x86_64;;
        Linux:aarch64|Linux:arm64) target=linux-aarch64;;
        Darwin:x86_64) target=macos-x86_64;;
        Darwin:arm64) target=macos-arm64;;
        *) die 'No release archive for this architecture.';;
    esac
}

manager_release_plan() {
    local requested=$1 preview=$2 archive_digest floor_digest actual
    local linux_x86 linux_arm row pattern selected minimum oldmajor oldminor oldpatch
    base=https://github.com/soulsteads/soulsteads-agent-manager
    name=soulsteads-agent-manager
    executables=$name
    version=$requested
    manager_target
    if command -v sha256sum >/dev/null; then
        hash_command=(sha256sum)
    else
        command -v shasum >/dev/null || die 'Install sha256sum or shasum first.'
        hash_command=(shasum -a 256)
    fi
    resolve_tag
    bundle="$name-$tag-$target"
    asset="$bundle.tar.gz"
    member="$bundle/bin/$name"
    archive="$work/$asset"
    url="$base/releases/download/$tag/$asset"
    setup="$base/blob/$tag/docs/packaged-install.md"
    expected_names=$(printf '\n%s\n' GLIBC-MINIMUM \
        "$name-$tag-linux-x86_64.tar.gz" "$name-$tag-linux-aarch64.tar.gz" \
        "$name-$tag-macos-x86_64.tar.gz" "$name-$tag-macos-arm64.tar.gz" \
        "${name}_${tag#v}_amd64.deb" "${name}_${tag#v}_arm64.deb")
    expected_names="$expected_names"$'\n'
    expected_count=7
    fetch "$work/SHA256SUMS" 65536 30 "$base/releases/download/$tag/SHA256SUMS"
    verify_checksum_manifest "$work/SHA256SUMS"
    archive_digest=$digest
    if [[ $target == linux-* ]]; then
        asset=GLIBC-MINIMUM
        verify_checksum_manifest "$work/SHA256SUMS"
        floor_digest=$digest
        fetch "$work/GLIBC-MINIMUM" 1024 30 "$base/releases/download/$tag/GLIBC-MINIMUM"
        actual=$("${hash_command[@]}" < "$work/GLIBC-MINIMUM")
        [[ ${actual%% *} == "$floor_digest" ]] || die 'Manager ABI metadata checksum did not match.'
        # Exact published two-row ABI contract; bounded numeric components.
        pattern='^(linux-x86_64|linux-aarch64) ([0-9]{1,2})\.([0-9]{1,3})(\.([0-9]{1,3}))?$'
        linux_x86= linux_arm=
        while true; do
            row=
            if ! IFS= read -r row; then
                [[ -z $row ]] || die 'Incomplete Manager ABI metadata.'
                break
            fi
            [[ $row =~ $pattern ]] || die 'Malformed Manager ABI metadata.'
            selected=${BASH_REMATCH[1]}
            minimum="${BASH_REMATCH[2]}.${BASH_REMATCH[3]}.${BASH_REMATCH[5]:-0}"
            case "$selected" in
                linux-x86_64) [[ -z $linux_x86 ]] || die 'Duplicate Manager ABI platform.'; linux_x86=$minimum;;
                linux-aarch64) [[ -z $linux_arm ]] || die 'Duplicate Manager ABI platform.'; linux_arm=$minimum;;
            esac
        done < "$work/GLIBC-MINIMUM"
        [[ -n $linux_x86 && -n $linux_arm ]] || die 'Missing Manager ABI platform.'
        case "$target" in linux-x86_64) minimum=$linux_x86;; linux-aarch64) minimum=$linux_arm;; esac
        if [[ $preview == 0 ]]; then
            glibc=$(getconf GNU_LIBC_VERSION 2>/dev/null) || die "The Linux archive requires glibc $minimum or newer."
            [[ $glibc =~ ^glibc[[:space:]]+([0-9]{1,2})\.([0-9]{1,3})(\.([0-9]{1,3}))?$ ]] || die "The Linux archive requires glibc $minimum or newer."
            major=${BASH_REMATCH[1]} minor=${BASH_REMATCH[2]} patch=${BASH_REMATCH[4]:-0}
            IFS=. read -r oldmajor oldminor oldpatch <<< "$minimum"
            (( 10#$major > 10#$oldmajor || (10#$major == 10#$oldmajor && (10#$minor > 10#$oldminor || (10#$minor == 10#$oldminor && 10#$patch >= 10#$oldpatch))) )) ||
                die "The Linux archive requires glibc $minimum or newer."
        fi
        asset="$bundle.tar.gz"
    fi
    digest=$archive_digest
}
manager_download_archive() {
    local actual
    printf 'Downloading Agent Manager %s (%s)…\n' "$tag" "$target" >&2
    fetch "$archive" 268435456 300 "$url"
    actual=$("${hash_command[@]}" < "$archive")
    [[ ${actual%% *} == "$digest" ]] || die 'Manager release checksum did not match.'
}

# For service setup retain the previous full published bundle and legal
# notices, but admit only regular files/directories under the expected
# current package layout before extraction. A future different package
# shape is not silently accepted.
manager_extract_service_bundle() {
    local members="$work/archive-members" types="$work/archive-types"
    (unset TAR_OPTIONS; LC_ALL=C tar -tzf "$archive") > "$members" || die 'Could not list Manager release.'
    (unset TAR_OPTIONS; LC_ALL=C tar -tvzf "$archive") > "$types" || die 'Could not verify Manager release member types.'
    LC_ALL=C awk -v prefix="$bundle" -v exe="$name" '
      {
        sub(/\/$/, "", $0)
        if ($0 !~ /^[A-Za-z0-9._+\/-]+$/ || $0 ~ /(^|\/)\.\.?($|\/)/ ||
            seen[$0]++ || ($0 != prefix && index($0, prefix "/") != 1)) exit 1
        relative=substr($0, length(prefix)+2)
        if (relative != "" && relative != "bin" && relative != "bin/" exe &&
            relative != "LICENSE" && relative != "NOTICE" && relative != "README.md" &&
            relative != "CHANGELOG.md" && relative != "install.sh" &&
            relative != "dependency-notices" && index(relative, "dependency-notices/") != 1) exit 1
      }
      END {
        if (!seen[prefix "/bin/" exe] || !seen[prefix "/LICENSE"] ||
            !seen[prefix "/NOTICE"] || !seen[prefix "/dependency-notices/INDEX.txt"]) exit 1
      }
    ' "$members" || die 'Unexpected Manager release bundle layout.'
    [[ $(wc -l < "$members") == "$(wc -l < "$types")" ]] || die 'Manager archive listing differs.'
    LC_ALL=C awk 'substr($0, 1, 1) != "-" && substr($0, 1, 1) != "d" {exit 1}' "$types" ||
        die 'Unexpected Manager release member type.'
    (unset TAR_OPTIONS; tar -xzf "$archive" -C "$work") || die 'Could not extract the verified Manager release.'
    release="$work/$bundle"
    binary="$release/bin/$name"
    [[ -f $release/LICENSE && ! -L $release/LICENSE && -s $release/LICENSE &&
       -f $release/NOTICE && ! -L $release/NOTICE && -s $release/NOTICE &&
       -f $release/dependency-notices/INDEX.txt && ! -L $release/dependency-notices/INDEX.txt &&
       -d $release/dependency-notices && ! -L $release/dependency-notices &&
       -f $binary && ! -L $binary && -s $binary ]] || die 'The release archive is missing its executable or notices.'
    probe_version "$binary" "${tag#v}" || die "$version_probe_error"
}

manager_source_artifact() {
    local preview=$1
    base=https://github.com/soulsteads/soulsteads-agent-manager
    source_verify=scripts/verify-platform.sh
    executables=soulsteads-agent-manager
    manager_target
    require() { command -v "$1" >/dev/null || die "Missing $1; see the Manager source build guide."; }
    resolve_source
    if [[ $preview == 1 ]]; then
        printf 'Manager source (%s)\nCommit: %s\n' "$target" "$revision"
        return
    fi
    checkout_source
    [[ -f "$source_dir/Cargo.lock" && ! -L "$source_dir/Cargo.lock" &&
       $(git -C "$source_dir" ls-tree HEAD -- Cargo.lock) == 100644\ blob\ *$'\tCargo.lock' ]] ||
        die 'Manager source revision has no tracked Cargo.lock.'
    verify_source_checkout
    mkdir -m 700 "$work/source-install"
    (
        cd "$source_dir"
        ./build.sh --install-dir "$work/source-install"
        [[ -z $(git status --porcelain --untracked-files=no) ]] || die 'Source build changed tracked files.'
    )
    binary="$work/source-install/$executables"
    [[ -f $binary && ! -L $binary && -s $binary && -x $binary ]] || die 'Source build did not produce the expected Manager executable.'
    (
        shopt -s nullglob dotglob
        source_entries=("$work/source-install"/*)
        [[ ${#source_entries[@]} == 1 ]] || die 'Manager source build produced unexpected install entries.'
    )
    probe_version "$binary" || die "$version_probe_error"
}


confirm_service() (
  local prompt=$1 noninteractive=$2 reply
  { exec 3<>/dev/tty; } 2>/dev/null || return "$noninteractive"
  printf '%s [Y/n] ' "$prompt" >&3
  IFS= read -r reply <&3 || return 1
  case "$reply" in
    ''|[yY]|[yY][eE][sS]) return 0 ;;
    [nN]|[nN][oO]) return 2 ;; # Explicit decline, distinct from no terminal or EOF.
    *) return 1 ;;
  esac
)

install_manager() (
    set -euo pipefail
    umask 077
    unset CDPATH
    fail() { printf 'install.sh: %s\n' "$*" >&2; exit 1; }
    usage() {
        cat <<'HELP'
Usage: bash install.sh --cli-only [--version vX.Y.Z | --source] [--dry-run]
       bash install.sh [--prepare] [--reuse-state] [--require-setup-code] [--port PORT] [--release | --version vX.Y.Z | --source | --binary /absolute/path/to/soulsteads-agent-manager]

Install the latest stable official release or select an exact numeric published
tag with --version. An incomplete explicit prerelease requires jq.
Use --release as the explicit latest-stable alias,
--source to clone and build exact official main, or --binary to copy a trusted
executable. A saved script never builds the caller’s checkout.
Use --cli-only to install the selected published executable without configuration
or a service; SOULSTEADS_BIN_DIR may override its install directory.
Create private configuration in ~/.soulsteads/manager and install commands under
~/.soulsteads/bin. A fresh interactive install offers a systemd or LaunchAgent user
service. Without a terminal or service manager, print the startup command. The
service listens on 127.0.0.1:7810 by default.
Use --prepare to print a foreground startup command without registering or
starting a service.
Use --require-setup-code on a new install with a build that supports
account-enrollment. Release v0.2.0 supports key sign-in only.
No sudo, agent discovery, remote registration or service control grants.
A release-only rerun updates the existing canonical CLI without repeating configuration.
Source, custom install paths and explicit setup/reuse do not replace a different CLI.
See docs/service.md for maintenance.
HELP
    }
    name=soulsteads-agent-manager
    port=7810
    binary=''
    force_release=0
    requested_version=''
    source_mode=0
    verified_version=''
    prepare=0
    foreground=0
    offer_service=0
    if (( $# == 0 )); then offer_service=1; fi
    require_setup_code=0
    reuse_state=0
    while (( $# )); do
        case $1 in
            -h|--help) usage; exit 0 ;;
            --port) port=${2:?missing port}; shift 2 ;;
            --binary) binary=${2:?missing binary path}; shift 2 ;;
            --release) [[ $force_release == 0 && -z $requested_version && $source_mode == 0 ]] || fail 'Choose one release selection.'; force_release=1; shift ;;
            --version)
                [[ $# -ge 2 && $force_release == 0 && -z $requested_version && $source_mode == 0 ]] || fail 'Choose one --version vX.Y.Z.'
                requested_version=$2
                [[ $requested_version =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ && ${#requested_version} -le 40 ]] || fail 'Expected --version vX.Y.Z.'
                shift 2 ;;
            --source)
                [[ $force_release == 0 && -z $requested_version && $source_mode == 0 ]] || fail 'Choose one release or source selection.'
                source_mode=1; shift ;;
            --prepare) prepare=1; shift ;;
            --require-setup-code) require_setup_code=1; shift ;;
            --reuse-state) reuse_state=1; shift ;;
            *) fail "Unknown argument: $1" ;;
        esac
    done
    [[ -z $binary || ( $force_release == 0 && -z $requested_version && $source_mode == 0 ) ]] || fail 'Choose a release or --binary.'
    [[ $reuse_state == 0 || $require_setup_code == 0 ]] ||
        fail '--require-setup-code is for new installations. --reuse-state preserves the existing sign-in method.'
    (( EUID != 0 )) || fail 'Run as your normal user, not with sudo.'
    if [[ ! $port =~ ^[1-9][0-9]{0,4}$ ]] || (( port < 1024 || port > 65535 )); then
        fail 'Use a port from 1024 to 65535.'
    fi
    # These paths are also literals in TOML, systemd or XML. Never expand arbitrary syntax.
    [[ ${HOME:-} =~ ^/[a-zA-Z0-9_./-]+$ && -O $HOME && $(cd "$HOME" && pwd -P) == "$HOME" ]] ||
        fail 'Use an owned, physical HOME path with simple directory names.'
    suite=$HOME/.soulsteads
    state=$suite/manager
    # An upgraded v0.2.0 service retains its original private state and bin.
    # Never select it implicitly based on which directories happen to exist.
    if [[ $reuse_state == 1 && $binary == "$HOME/.$name/bin/$name" ]]; then
        suite=$HOME/.$name
        state=$suite
    fi
    bin=$suite/bin
    exe=$bin/$name
    # Shared paths can already exist when another Soulsteads tool is installed.
    # Neither follow a symlink nor trust a directory writable by other accounts.
    check_dir() {
        local path=$1 mode
        [[ ! -L $path ]] || fail "Unsafe install directory: $path"
        if [[ -e $path ]]; then
            [[ -d $path && -O $path && $(cd "$path" && pwd -P) == "$path" ]] ||
                fail "Unsafe install directory: $path"
            mode=$(stat -c '%a' "$path" 2>/dev/null || stat -f '%Lp' "$path") ||
                fail "Cannot inspect $path"
            [[ $mode =~ ^[0-7]{1,4}$ ]] && (( (8#$mode & 0022) == 0 )) ||
                fail "Unsafe install directory: $path"
        fi
    }
    # The shared executable may be reused only if no other account can
    # modify it through its mode or another hard link.
    check_exe() {
        local metadata mode links
        check_dir "$suite"
        check_dir "$bin"
        [[ -f $exe && ! -L $exe && -O $exe && -x $exe ]] ||
            fail "Refusing unsafe executable: $exe"
        metadata=$(stat -c '%a %h' "$exe" 2>/dev/null || stat -f '%Lp %l' "$exe") ||
            fail "Cannot inspect $exe"
        read -r mode links <<< "$metadata"
        [[ $mode =~ ^[0-7]{1,4}$ && $links == 1 ]] && (( (8#$mode & 0022) == 0 )) ||
            fail "Refusing unsafe executable permissions or link count: $exe"
    }
    verify_exe() {
        check_exe
        cmp -s "$binary" "$exe" || fail "Refusing to overwrite $exe"
    }
    check_dir "$suite"
    check_dir "$bin"
    if [[ -e $exe || -L $exe ]]; then check_exe; fi
    if [[ $reuse_state == 1 ]]; then
        check_dir "$state"
        [[ -d $state && ! -L $state && -O $state ]] || fail "Existing private state required: $state"
        state_mode=$(stat -c '%a' "$state" 2>/dev/null || stat -f '%Lp' "$state") || fail "Cannot inspect $state"
        [[ $state_mode =~ ^[0-7]{1,4}$ ]] && (( (8#$state_mode & 0077) == 0 )) || fail "Use private state (0700): $state"
        [[ -e $exe && ! -L $exe ]] || fail "Existing installed Manager executable required: $exe"
    else
        [[ ! -e $state && ! -L $state ]] || fail "Refusing to replace $state; see docs/service.md."
    fi
    for tool in openssl curl; do command -v "$tool" >/dev/null || fail "Install $tool first."; done
    service_guide=https://github.com/soulsteads/soulsteads-agent-manager/blob/main/docs/service.md#if-the-service-installer-cannot-start
    platform=$(uname -s)
    [[ $platform == Linux || $platform == Darwin ]] || fail 'Supported platforms: Linux and macOS.'
    file=''
    service_preflight() {
        case $platform in
        Linux)
            unit=$name.service
            dir=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user
            [[ $dir = /* ]] || fail 'Use an absolute XDG_CONFIG_HOME.'
            file=$dir/$unit
            command -v systemctl >/dev/null ||
                fail "This Linux installer needs systemd to start a user service. See $service_guide"
            load=$(systemctl --user show -p LoadState --value "$unit") ||
                fail "No usable systemd user session. Try again from a normal login shell on the machine where Manager will run, without sudo. Nothing was installed. For foreground evaluation, rerun with --prepare. See $service_guide"
            [[ $load == not-found ]] || fail "Existing unit: $unit"
            unit_paths=$(systemctl --user show -p UnitPath --value && printf '|') ||
                fail 'Could not read UnitPath from the running systemd user manager.'
            # Keep the line ending until validated; do not interpret shell-quoted paths.
            unit_paths=${unit_paths%$'\n|'}
            unit_path_list='^/[a-zA-Z0-9_./-]*( /[a-zA-Z0-9_./-]*)*$'
            [[ $unit_paths =~ $unit_path_list ]] || fail 'Missing or ambiguous systemd user UnitPath.'
            [[ $dir != *' '* && " $unit_paths " == *" $dir "* ]] ||
                fail "$dir is not in the running systemd user manager's UnitPath; align XDG_CONFIG_HOME with that session."
            ;;
        Darwin)
            label=com.soulsteads.agent-manager
            domain=gui/$UID
            dir=$HOME/Library/LaunchAgents
            file=$dir/$label.plist
            launchctl print "$domain" >/dev/null ||
                fail "No macOS desktop session for this user. Run this from Terminal while signed in to the desktop. Nothing was installed. For foreground evaluation, rerun with --prepare. See $service_guide"
            if launchctl print "$domain/$label" >/dev/null 2>&1; then fail "Existing job: $label"; fi
            ;;
        esac
        [[ ! -e $file && ! -L $file ]] || fail "Refusing to replace $file"
    }
    if [[ $offer_service == 1 ]]; then
        manager_available=0
        if [[ $platform == Linux ]] && systemctl --user show -p UnitPath --value >/dev/null 2>&1; then
            manager_available=1
        elif [[ $platform == Darwin ]] && launchctl print "gui/$UID" >/dev/null 2>&1; then
            manager_available=1
        fi
        if [[ $manager_available == 0 ]]; then
            prepare=1
        else
            confirm_service 'Start the Manager user service? Choose n to run in this terminal.' 1 || {
                if [[ $? == 2 ]]; then foreground=1; fi
                prepare=1
            }
        fi
    fi
    if [[ $prepare == 0 ]]; then service_preflight; fi
    if [[ $prepare == 0 ]] && ( : >/dev/tcp/127.0.0.1/"$port" ) 2>/dev/null; then
        fail "Port $port is in use; choose --port PORT."
    fi

    release=''
    if [[ -z $binary ]]; then
        work=$(mktemp -d "${TMPDIR:-/tmp}/manager-build.XXXXXXXX")
        work=$(cd -P -- "$work" && pwd -P)
        check_dir "$work"
        trap 'rm -rf -- "$work"' EXIT
        if [[ $source_mode == 1 ]]; then
            manager_source_artifact 0
        else
            manager_release_plan "$requested_version" 0
            manager_download_archive
            manager_extract_service_bundle
        fi
    fi
    [[ $binary = /* && -f $binary && -x $binary ]] || fail 'Choose an absolute executable path.'
    # Validate any existing published destination before it could be executed
    # as an explicitly supplied binary, and before creating state.
    if [[ -e $exe || -L $exe ]]; then verify_exe; fi
    if [[ -n ${verified_version:-} ]]; then
        [[ $verified_version == "$name "* ]] || fail 'Expected an Agent Manager binary.'
    else
        [[ $("$binary" --version) == "$name "* ]] || fail 'Expected an Agent Manager binary.'
    fi
    enrollment_supported=0
    if [[ $reuse_state == 0 ]]; then
        if "$binary" account-enrollment --help >/dev/null 2>&1; then
            enrollment_supported=1
        elif [[ $require_setup_code == 1 ]]; then
            fail '--require-setup-code needs a Manager build with account-enrollment. Install from a current checkout or use --binary with a supporting build.'
        fi
    fi

    # Permit a prior identical CLI-only install, never replace a different file.
    check_dir "$suite"
    check_dir "$bin"
    if [[ -e $exe || -L $exe ]]; then verify_exe; fi
    for shared in "$suite" "$bin"; do
        if [[ ! -e $shared ]]; then mkdir -m 700 "$shared" || fail "Could not create $shared"; fi
        check_dir "$shared"
    done
    if [[ $reuse_state == 0 ]]; then mkdir -m 700 "$state"; fi
    trap 'printf "Setup incomplete. Inspect %s before retrying. See docs/service.md.\n" "$state${file:+ and $file}" >&2' ERR
    if [[ ! -e $exe && ! -L $exe ]]; then
        # Publish exclusively from the private bin directory. A concurrent
        # install cannot replace an existing command.
        (
            cd -P -- "$bin"
            [[ $(pwd -P) == "$bin" && "$bin" -ef . ]] || fail "Install directory changed: $bin"
            stage=$(mktemp -d ./.manager-install.XXXXXXXX)
            trap 'rm -rf -- "$stage"' EXIT
            install -m 700 "$binary" "$stage/$name"
            [[ ! -e $name && ! -L $name ]] && ln -- "$stage/$name" . ||
                fail "Refusing to overwrite $exe"
            [[ ! -L $name && $name -ef $stage/$name && "$bin" -ef . ]] ||
                fail "Could not verify $exe"
        )
    fi
    verify_exe
    if [[ -n $release && $reuse_state == 0 ]]; then
        mkdir "$state/notices"
        cp -R "$release/LICENSE" "$release/NOTICE" "$release/dependency-notices" "$state/notices/"
    fi
    if [[ $reuse_state == 0 ]]; then
        openssl rand -hex 32 > "$state/key"
        verify_exe
        if [[ $enrollment_supported == 1 ]]; then
            : > "$state/owner-enrollment-required"
        elif "$exe" account-setup --help >/dev/null 2>&1; then
            : > "$state/owner-setup-required"
        fi
        if [[ $require_setup_code == 0 && -f $state/owner-enrollment-required ]] && "$exe" account-local-setup --help >/dev/null 2>&1; then
            "$exe" account-local-setup "$state" --port "$port"
        fi
        printf '[[machine]]\nid = "local"\nlocal = "%s/node.toml"\n' "$state" > "$state/fleet.toml"
        printf 'id = "local"\n[[resource]]\nid = "console"\nkind = "manager"\nport = %s\n' "$port" > "$state/node.toml"
    else
        "$exe" check-inventory "$state" --port "$port" >/dev/null || fail "Existing Manager configuration is invalid."
    fi
    verify_exe
    printf '%s\n' '{"op":"inventory","node":"local"}' | "$exe" node "$state/node.toml" >/dev/null
    url=http://127.0.0.1:$port
    print_sign_in() {
        local help modes
        help=$("$exe" --help 2>/dev/null) || help=
        modes=$(grep -c '^Desktop mode:' <<< "$help" || :)
        if [[ $prepare == 1 ]]; then
            printf 'Browser URL once started: %s/\n' "$url"
        else
            printf 'Browser URL (verified responding): %s/\n' "$url"
            if [[ $modes == 1 ]] && grep -Fxq 'Desktop mode: integrated' <<< "$help"; then
                printf 'Next: %q app --port %s\n' "$exe" "$port"
            fi
        fi
        if [[ -f $state/owner-account.json ]]; then
            printf 'Open %s/ and sign in with your existing username and password.\n' "$url"
        elif [[ -f $state/open-setup.html ]]; then
            printf 'Open %s/open-setup.html on this computer to create your username and password.\n' "$state"
        elif [[ -f $state/owner-enrollment-required ]]; then
            printf 'Open %s/ to create your account. On the Manager host, run:\n' "$url"
            printf '  %s account-enrollment %s\n' "$exe" "$state"
            printf 'Enter the one-time code in the web UI. For terminal setup: %s account-setup %s\n' "$exe" "$state"
        elif [[ -f $state/owner-setup-required ]]; then
            printf 'Open %s/ to create your account. The private setup key is stored in %s/key.\n' "$url" "$state"
            printf 'For local terminal setup: %s account-setup %s\n' "$exe" "$state"
        else
            printf 'Open %s/\nSign in with the key stored in %s/key. Keep it private.\n' "$url" "$state"
        fi
    }
    print_path_hint() {
        case ":$PATH:" in
            *":$bin:"*) ;;
            *)
                # shellcheck disable=SC2016
                printf 'Use short command names: export PATH=%q:"$PATH"\n' "$bin"
                ;;
        esac
    }
    if [[ $foreground == 1 ]]; then
        trap - ERR
        print_sign_in
        printf 'Running Manager in this terminal. Stop with Ctrl-C.\n'
        "$exe" serve "$state" --port "$port" </dev/tty
        exit 0
    fi
    if [[ $prepare == 1 ]]; then
        printf 'Prepared %s\nService not started.\nNext: %q serve %q --port %s\n' "$state" "$exe" "$state" "$port"
        print_sign_in
        print_path_hint
        exit 0
    fi
    mkdir -p "$dir"
    # Exclusive creation: even a concurrent first install must not replace a unit.
    set -C
    if [[ $platform == Linux ]]; then
        cat > "$file" <<UNIT
[Unit]
Description=Soulsteads Agent Manager

[Service]
Type=exec
ExecStart=$exe serve $state --port $port
UMask=0077
Restart=on-failure
RestartSec=3

[Install]
WantedBy=default.target
UNIT
        systemctl --user daemon-reload
        fragment=$(systemctl --user show -p FragmentPath --value "$unit") || fail "Could not read FragmentPath for $unit; not starting."
        [[ $fragment == "$file" ]] || fail 'Unit path mismatch; not starting.'
        # A missing unit can still have drop-ins that change the new definition.
        if ! drop_ins=$(systemctl --user show --all -p DropInPaths "$unit") || [[ $drop_ins != 'DropInPaths=' ]]; then
            fail "DropInPaths for $unit was not verified empty; not starting. Inspect with 'systemctl --user cat $unit' and check $file and $state before retrying; see docs/service.md."
        fi
        verify_exe
        systemctl --user enable --now "$unit"
        systemctl --user is-enabled --quiet "$unit"
        job_pid() { systemctl --user show -p MainPID --value "$unit"; }
    else
        cat > "$file" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>$label</string>
  <key>ProgramArguments</key><array>
    <string>$exe</string><string>serve</string><string>$state</string>
    <string>--port</string><string>$port</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>Umask</key><integer>63</integer>
  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
</dict></plist>
PLIST
        verify_exe
        launchctl bootstrap "$domain" "$file"
        # With pipefail, a failed launchctl query stays failed even if awk finds a PID.
        job_pid() { launchctl print "$domain/$label" | awk '$1 == "pid" && $2 == "=" {print $3}'; }
    fi
    set +C
    status_is() {
        local actual
        actual=$(curl -q --noproxy '*' -s --max-time 2 -o /dev/null -w '%{http_code}' "$url$1") &&
            [[ $actual == "$2" ]]
    }
    for ((i=0; i<15; i++)); do
        if pid=$(job_pid) && [[ $pid =~ ^[1-9][0-9]*$ ]] &&
            status_is / 200 && status_is /api/fleet 401; then
            sleep 4
            if final_pid=$(job_pid) && [[ $final_pid == "$pid" ]] &&
                status_is / 200 && status_is /api/fleet 401; then
                print_sign_in
                printf 'Installed %s\nService: %s\n' "$exe" "$file"
                print_path_hint
                exit 0
            fi
        fi
        sleep 1
    done
    fail "Service not verified. Inspect $file and $state before retrying; see docs/service.md."
)
# BEGIN exact Platform verified-release-publish (09b3be7a)
# SPDX-License-Identifier: Apache-2.0
# Requires installer-common.sh's install_directory and caller's die/stat_args.
# Call ONLY after the selected official release, manifest, archive, platform
# and exact staged executable version have been verified. Never run the
# incumbent. Distinct-byte replacement is restricted to the canonical
# user-owned product pathname, not arbitrary custom installation directories.
# This validates the reserved location/metadata, not historic provenance.
verified_release_identity() {
  local file=$1 metadata owner bits links identity
  [[ -f $file && ! -L $file && -O $file && -x $file ]] || return 1
  metadata=$(stat -c '%u %a %h %d:%i' -- "$file" 2>/dev/null ||
             stat -f '%u %Lp %l %d:%i' "$file") || return 1
  read -r owner bits links identity <<< "$metadata"
  [[ $owner == "$EUID" && $bits =~ ^[0-7]{1,4}$ && $links == 1 &&
     $identity =~ ^[0-9]+:[0-9]+$ ]] || return 1
  (( (8#$bits & 07022) == 0 && (8#$bits & 0100) != 0 )) || return 1
  [[ -f $file && ! -L $file && -O $file ]] || return 1
  printf '%s\n' "$identity"
}

# stdout: exactly installed, unchanged, or replaced. An optional explicitly
# supplied before function runs only before distinct canonical replacement
# (destination, old identity, private source directory), stdout to stderr.
# An optional after function runs under the same lock for all successful
# publication outcomes (destination, status, private source directory).
# Its stdout becomes private .platform-release-guidance for the caller to
# print after success. Hooks may save private state in the source directory.
# No service is managed by default; adapters explicitly supply reviewed hooks.
publish_verified_release() (
  set -euo pipefail
  umask 077
  local source=$1 directory=$2 mode=$3 expected=$4 hook=${5:-} after=${6:-}
  local name=${source##*/} destination="$directory/$expected" source_dir="${source%/*}"
  local identity former current staged_identity result lock stage= source_mode
  local publication_attempted=0 published=0 callback code guidance
  [[ ( $expected =~ ^soulsteads-[a-z0-9][a-z0-9-]*$ || $expected == agent-computer ) && $name == "$expected" &&
     ( $mode == 0700 || $mode == 0755 ) && $source == /* &&
     -f $source && ! -L $source && -O $source && -s $source ]] ||
    die 'Expected the exact verified staged product executable.'
  [[ -d $source_dir && ! -L $source_dir && -O $source_dir &&
     $(cd -P -- "$source_dir" && pwd -P) == "$source_dir" ]] ||
    die 'The verified release staging directory must be private.'
  source_mode=$(stat -c '%a' -- "$source_dir" 2>/dev/null || stat -f '%Lp' "$source_dir") ||
    die 'Could not inspect the verified release staging directory.'
  [[ $source_mode =~ ^[0-7]{1,4}$ ]] && (( (8#$source_mode & 0077) == 0 )) ||
    die 'The verified release staging directory must be private.'
  for callback in "$hook" "$after"; do
    if [[ -n $callback ]]; then
      [[ $callback =~ ^[a-zA-Z_][a-zA-Z0-9_]*$ ]] && declare -F "$callback" >/dev/null ||
        die 'Configured verified release hook is unavailable.'
    fi
  done
  identity=$(install_directory "$directory" create)
  cd -P -- "$directory"
  [[ $(stat "${stat_args[@]}" .) == *" $identity" ]] ||
    die "Install directory changed: $directory"
  lock="./.${expected}.upgrade.lock"
  mkdir -m 700 -- "$lock" 2>/dev/null ||
    die "Another install may be in progress: $directory/${lock#./}"
  cleanup_verified_publication() {
    local exit_code=$?
    if [[ $exit_code != 0 && $published == 1 ]]; then
      printf 'Publication completed at %s before later checks failed; no rollback was attempted.\n' "$destination" >&2
    elif [[ $exit_code != 0 && $publication_attempted == 1 ]]; then
      printf 'Publication was attempted at %s; verify the installed CLI before continuing. No rollback was attempted.\n' "$destination" >&2
    fi
    [[ -z $stage ]] || rm -rf -- "$stage"
    rmdir -- "$lock"
  }
  trap cleanup_verified_publication EXIT
  trap 'exit 129' HUP
  trap 'exit 130' INT
  trap 'exit 143' TERM
  [[ $(install_directory "$directory" existing) == "$identity" ]] ||
    die "Install directory changed: $directory"

  finish_publication() {
    local state=$1 expected_identity=$2
    if [[ -n $after ]]; then
      guidance="$source_dir/.platform-release-guidance"
      [[ ! -e $guidance && ! -L $guidance ]] || die 'Private release guidance already exists.'
      (set -o noclobber; "$after" "$destination" "$state" "$source_dir" > "$guidance")
      code=$?
      [[ $code == 0 ]] || die 'Product completion failed.'
      [[ -f $guidance && ! -L $guidance && -O $guidance ]] || die 'Invalid release guidance file.'
    fi
    current=$(verified_release_identity "./$expected") || die "Could not verify installed executable: $destination"
    [[ $current == "$expected_identity" && $(install_directory "$directory" existing) == "$identity" ]] &&
      cmp -s -- "$source" "./$expected" || die "Selected executable changed before completion: $destination"
    printf '%s\n' "$state"
  }
  if [[ -e $expected || -L $expected ]]; then
    former=$(verified_release_identity "./$expected") ||
      die "Refusing unsafe existing executable: $destination"
    if cmp -s -- "$source" "./$expected"; then
      current=$(verified_release_identity "./$expected") ||
        die "Existing executable changed: $destination"
      [[ $former == "$current" && $(install_directory "$directory" existing) == "$identity" ]] ||
        die "Install location changed: $destination"
      finish_publication unchanged "$former"
      return
    fi
    [[ $directory == "$HOME/.soulsteads/bin" ]] ||
      die "Refusing to overwrite $destination outside the default product location."
    result=replaced
  else
    result=installed
  fi

  stage=$(mktemp -d ./.soulsteads-install.XXXXXXXX)
  install -m "$mode" -- "$source" "$stage/$expected"
  staged_identity=$(verified_release_identity "$stage/$expected") ||
    die "Could not verify staged executable: $destination"
  [[ $(install_directory "$directory" existing) == "$identity" ]] ||
    die "Install directory changed: $directory"
  if [[ $result == replaced ]]; then
    if [[ -n $hook ]]; then
      "$hook" "$destination" "$former" "$source_dir" >&2
      code=$?
      [[ $code == 0 ]] || die "Could not prepare verified replacement: $destination"
    fi
    current=$(verified_release_identity "./$expected") ||
      die "Existing executable changed: $destination"
    [[ $current == "$former" && "$directory" -ef . &&
       $(install_directory "$directory" existing) == "$identity" ]] ||
      die "Install location or executable changed: $destination"
    [[ $(verified_release_identity "$stage/$expected") == "$staged_identity" ]] &&
      cmp -s -- "$source" "$stage/$expected" || die "Verified release staging changed before replacement: $destination"
    # Same-directory rename: no unlink gap, no extra backup or old link.
    publication_attempted=1
    mv -f -- "$stage/$expected" "./$expected" ||
      die "Could not replace $destination"
    published=1
  else
    # No-clobber even if another actor creates the destination after the check.
    [[ $(verified_release_identity "$stage/$expected") == "$staged_identity" ]] &&
      cmp -s -- "$source" "$stage/$expected" || die "Verified release staging changed before installation: $destination"
    publication_attempted=1
    mv -n -- "$stage/$expected" "./$expected" && [[ ! -e $stage/$expected ]] ||
      die "Could not install $destination without overwriting an existing file."
    published=1
  fi
  current=$(verified_release_identity "./$expected") ||
    die "Could not verify published executable: $destination"
  [[ $current == "$staged_identity" &&
     $(install_directory "$directory" existing) == "$identity" ]] &&
     cmp -s -- "$source" "./$expected" ||
    die "Could not verify selected executable at $destination"
  finish_publication "$result" "$staged_identity"
)
# END exact Platform verified-release-publish
# BEGIN exact Platform linux-user-service-upgrade (09b3be7a)
# SPDX-License-Identifier: Apache-2.0
# Opt-in product adapter helpers only. A product chooses its own fixed unit
# and whether a verified canonical release replacement may restart it.
# These helpers never start a stopped service and never manage macOS.
platform_running_generation() {
  local unit=$1 binary=$2 state line pid= invocation= id= load= active= sub= reload= start=
  [[ $(uname -s) == Linux && ( $unit =~ ^soulsteads-[a-z0-9-]+\.service$ || $unit == agent-forge.service ) &&
     $binary == "$HOME/.soulsteads/bin/${binary##*/}" && ${binary##*/} =~ ^soulsteads-[a-z0-9-]+$ ]] || return 1
  type -P systemctl >/dev/null || return 1
  state=$(command systemctl --user show --no-pager -p Id -p LoadState -p ActiveState -p SubState \
    -p MainPID -p InvocationID -p NeedDaemonReload -p ExecStart "$unit" 2>/dev/null) || return 1
  while IFS= read -r line; do
    case "$line" in
      Id=*) id=${line#*=} ;;
      LoadState=*) load=${line#*=} ;;
      ActiveState=*) active=${line#*=} ;;
      SubState=*) sub=${line#*=} ;;
      MainPID=*) pid=${line#*=} ;;
      InvocationID=*) invocation=${line#*=} ;;
      NeedDaemonReload=*) reload=${line#*=} ;;
      ExecStart=*) start=${line#*=} ;;
    esac
  done <<< "$state"
  [[ $id == "$unit" && $load == loaded && $active == active && $sub == running && $reload == no &&
     $start == "{ path=$binary ; argv[]="* && $pid =~ ^[1-9][0-9]*$ &&
     $invocation =~ ^[a-f0-9]{32}$ ]] || return 1
  printf '%s %s\n' "$pid" "$invocation"
}

platform_running_installed_cli() {
  local binary=$1 pid=$2 executable
  [[ $(uname -s) == Linux && $pid =~ ^[1-9][0-9]*$ &&
     $binary == "$HOME/.soulsteads/bin/${binary##*/}" && ${binary##*/} =~ ^soulsteads-[a-z0-9-]+$ ]] || return 1
  executable=/proc/$pid/exe
  [[ -O $executable && $executable -ef $binary ]] && return 0
  # A previous explicit preparation may leave its old generation running.
  # The kernel's deleted suffix and link count bind it to this exact name.
  [[ -O $executable && $(readlink -- "$executable" 2>/dev/null) == "$binary (deleted)" &&
     $(stat -Lc '%h' -- "$executable" 2>/dev/null) == 0 ]]
}

platform_restart_upgraded_service() {
  local unit=$1 binary=$2 previous=$3 current pid attempt
  local recovery="Inspect with systemctl --user status $unit. The selected CLI remains installed."
  [[ $previous =~ ^[1-9][0-9]*\ [a-f0-9]{32}$ ]] || return 1
  if ! current=$(platform_running_generation "$unit" "$binary"); then
    printf 'CLI upgraded, but %s changed or stopped before restart. %s\n' "$unit" "$recovery" >&2
    return 1
  fi
  if [[ -O /proc/${current%% *}/exe && /proc/${current%% *}/exe -ef $binary ]]; then
    printf '%s is already running the upgraded CLI.\n' "$unit"
    return 0
  fi
  if [[ $current != "$previous" ]] || ! platform_running_installed_cli "$binary" "${current%% *}"; then
    printf 'CLI upgraded, but %s changed before restart. %s\n' "$unit" "$recovery" >&2
    return 1
  fi
  # try-restart does not start a service that stopped after the last read.
  if ! command systemctl --user try-restart "$unit" >/dev/null 2>&1; then
    printf 'CLI upgraded but could not restart %s. %s\n' "$unit" "$recovery" >&2
    return 1
  fi
  for (( attempt=0; attempt<25; attempt++ )); do
    if current=$(platform_running_generation "$unit" "$binary") && [[ $current != "$previous" ]]; then
      pid=${current%% *}
      if [[ -O /proc/$pid/exe && /proc/$pid/exe -ef $binary ]]; then
        printf 'Restarted %s on the upgraded CLI.\n' "$unit"
        return 0
      fi
    fi
    sleep 0.2
  done
  printf 'CLI upgraded, but could not verify %s running the new CLI after restart. %s\n' "$unit" "$recovery" >&2
  return 1
}
# END exact Platform linux-user-service-upgrade
# Release-only hooks; do not rerun first-owner setup during a bare upgrade.
manager_before_replace() {
    local binary=$1 _old=$2 scratch=$3 generation
    if [[ $auto_upgrade == 1 && $(uname -s) == Linux ]] && command -v systemctl >/dev/null &&
        generation=$(platform_running_generation soulsteads-agent-manager.service "$binary") &&
        platform_running_installed_cli "$binary" "${generation%% *}"; then
        printf '%s\n' "$generation" > "$scratch/manager-running-generation"
    fi
}
manager_after_release() {
    local binary=$1 status=$2 scratch=$3 generation help modes pid arg previous= port=
    local root="$HOME/.soulsteads/manager"
    if [[ $status == replaced && -f $scratch/manager-running-generation ]]; then
        IFS= read -r generation < "$scratch/manager-running-generation" || return 1
        if confirm_service 'Restart the running Manager user service?' 0; then
            platform_restart_upgraded_service soulsteads-agent-manager.service "$binary" "$generation" || return 1
        else
            printf '%s\n' 'When ready, restart Manager: systemctl --user try-restart soulsteads-agent-manager.service'
        fi
    elif [[ $status == replaced ]]; then
        printf '%s\n' 'No service was restarted.'
    fi
    help=$("$binary" --help 2>/dev/null) || help=
    modes=$(grep -c '^Desktop mode:' <<< "$help" || :)
    if [[ $auto_upgrade == 1 && $(uname -s) == Linux ]] && command -v systemctl >/dev/null &&
        generation=$(platform_running_generation soulsteads-agent-manager.service "$binary") &&
        [[ /proc/${generation%% *}/exe -ef $binary ]]; then
        pid=${generation%% *}
        while IFS= read -r -d '' arg; do
            if [[ $previous == --port && $arg =~ ^[1-9][0-9]{0,4}$ ]] && (( arg <= 65535 )); then port=$arg; fi
            previous=$arg
        done < "/proc/$pid/cmdline"
        if [[ $modes == 1 ]] && grep -Fxq 'Desktop mode: integrated' <<< "$help" && [[ -n $port ]]; then
            printf 'Next: %q app --port %s\n' "$binary" "$port"
        elif [[ -n $port ]]; then
            printf 'Next: open http://127.0.0.1:%s/ when the existing service is ready.\n' "$port"
        else
            printf '%s\n' 'Next: open the existing service’s configured browser address when ready; inspect systemctl --user status soulsteads-agent-manager.service.'
        fi
    elif [[ ! -e $root && ! -L $root ]]; then
        printf 'Save the Manager installer and run: bash install.sh --binary %q\n' "$binary"
    elif [[ $(uname -s) == Linux ]]; then
        printf '%s\n' 'Next: check the existing service with systemctl --user status soulsteads-agent-manager.service; start it only if intended, then open its configured browser address.'
    else
        printf '%s\n' 'Next: check the existing service with launchctl print gui/$UID/com.soulsteads.agent-manager; start it only if intended, then open its configured browser address.'
    fi
}

# The same pinned published CLI without service setup or state creation.
# Keep this body separate so its explicit custom-bin and dry-run behavior
# cannot inherit any service activation options.
install_manager_cli_only() (
set -euo pipefail
auto_upgrade=$1
shift

die() { printf 'install.sh: %s\n' "$*" >&2; exit 1; }

dry_run=0
requested_version=''
source_mode=0
while [[ $# -gt 0 ]]; do
    case "$1" in
        --dry-run) [[ $dry_run == 0 ]] || die 'Use --dry-run once.'; dry_run=1;;
        --version)
            [[ $# -ge 2 && -z $requested_version && $source_mode == 0 ]] || die 'Expected one --version vX.Y.Z.'
            requested_version=$2
            [[ $requested_version =~ ^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ && ${#requested_version} -le 40 ]] || die 'Expected --version vX.Y.Z.'
            shift;;
        --source)
            [[ $source_mode == 0 && -z $requested_version ]] || die 'Choose one release or source selection.'
            source_mode=1;;
        --help|-h)
            [[ $# -eq 1 && $dry_run == 0 && -z $requested_version && $source_mode == 0 ]] || die 'Use --help by itself.'
            printf '%s\n' 'Usage: bash install.sh --cli-only [--version vX.Y.Z | --source] [--dry-run]' \
                'Install the latest stable or exact published CLI, or build official main. An incomplete explicit prerelease requires jq. Does not configure or start the product.'
            exit 0;;
        *) die 'Unknown arguments. See --help.';;
    esac
    shift
done
name=soulsteads-agent-manager
[[ ${HOME:-} == /* ]] || die 'HOME must be an absolute path.'
bin_dir=${SOULSTEADS_BIN_DIR:-$HOME/.soulsteads/bin}
bin_dir=${bin_dir%/}
[[ $bin_dir == /* && $bin_dir != / ]] || die 'SOULSTEADS_BIN_DIR must be an absolute user-owned directory, not /.'


require() { command -v "$1" >/dev/null || die "Missing $1."; }

[[ $EUID != 0 ]] || die 'Run as your normal user, not root or sudo.'
require stat
if stat -c '%u %a %d:%i' / >/dev/null 2>&1; then
  stat_args=(-c '%u %a %d:%i')
else
  stat_args=(-f '%u %Lp %d:%i')
fi

# Trust only this user and root in the install path. No other account may
# replace a path component. This is not isolation from the installing UID.
install_directory() {
  local path=$1 action=${2:-check} rest part next parent=/ owner=0 mode metadata identity
  local error="Unsafe install directory: $path. Use an absolute user-owned path without symlink or group/world-writable components."
  if [[ $action == temp ]]; then
    error="Unsafe temporary directory: $path. Set TMPDIR to a private directory you own or use the system temporary directory."
  fi
  [[ $path == /* && $path != */ && $path != *//* && $path != *$'\n'* && $path != *$'\r'* ]] || die "$error"
  rest=${path#/}
  while [[ -n $rest ]]; do
    part=${rest%%/*}
    if [[ $rest == */* ]]; then rest=${rest#*/}; else rest=; fi
    [[ $part != . && $part != .. ]] || die "$error"
    next=${parent%/}/$part
    [[ ! -L $next ]] || die "$error"
    if [[ ! -e $next ]]; then
      [[ $owner == "$EUID" && $action != existing && $action != temp ]] || die "$error"
      if [[ $action == create ]]; then
        # Concurrent installs may have made the same directory. Check it below.
        mkdir -m 700 -- "$next" 2>/dev/null || [[ -d $next ]] || die "Cannot create install directory: $next"
      else
        parent=$next
        continue
      fi
    fi
    [[ -d $next && ! -L $next ]] || die "$error"
    metadata=$(stat "${stat_args[@]}" "$next") || die "$error"
    read -r owner mode identity <<< "$metadata"
    [[ $mode =~ ^[0-7]{1,4}$ && ( $owner == 0 || $owner == "$EUID" ) ]] || die "$error"
    # Only the download scratch parent may be a root-owned sticky directory.
    if [[ $action == temp && -z $rest && $owner == 0 ]] && (( (8#$mode & 01000) != 0 )); then return; fi
    (( (8#$mode & 0022) == 0 )) || die "$error"
    parent=$next
  done
  [[ $owner == "$EUID" ]] || die "$error"
  if [[ $action == create || $action == existing ]]; then printf '%s\n' "$identity"; fi
}

install_directory "$bin_dir"
require curl
if [[ $source_mode == 0 ]]; then require tar; fi

umask 077
temp_dir=${TMPDIR:-/tmp}
[[ $temp_dir == /* ]] || die 'TMPDIR must be an absolute path.'
# macOS spells its system temp paths through /var or /tmp symlinks. Resolve
# this one path and then use only the validated physical directory.
temp_dir=$(cd -P -- "$temp_dir" && pwd -P) || die 'Could not resolve TMPDIR.'
install_directory "$temp_dir" temp
work=$(mktemp -d "$temp_dir/soulsteads-install.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

if [[ $source_mode == 1 ]]; then
    manager_source_artifact "$dry_run"
    if [[ $dry_run == 1 ]]; then exit 0; fi
else
    manager_release_plan "$requested_version" "$dry_run"
    if [[ $dry_run == 1 ]]; then
        printf '%s %s\nArchive: %s\nSHA-256: %s\nInstall path: %s/%s\n' "$name" "$tag" "$url" "$digest" "$bin_dir" "$name"
        exit 0
    fi
    manager_download_archive
fi

# Stage in the destination directory's filesystem, then publish with a hard
# link to the directory, not to a replaceable destination pathname.
publish_file() (
  source=$1 directory=$2 mode=$3
  name=${source##*/}
  destination=$directory/$name
  identity=$(install_directory "$directory" create)
  cd -P -- "$directory"
  [[ $(stat "${stat_args[@]}" .) == *" $identity" ]] || die "Install directory changed: $directory"
  stage=$(mktemp -d ./.soulsteads-install.XXXXXXXX)
  trap 'rm -rf -- "$stage"' EXIT
  install -m "$mode" -- "$source" "$stage/$name"
  [[ $(install_directory "$directory" existing) == "$identity" ]] || die "Install directory changed: $directory"
  if ln -- "$stage/$name" . 2>/dev/null; then
    [[ ! -L $name && $name -ef $stage/$name && $(install_directory "$directory" existing) == "$identity" ]] \
      || die "Could not verify publication: $destination"
    return
  fi
  if [[ -f $name && ! -L $name && ( $mode != 0755 || -x $name ) ]] &&
    cmp -s -- "$source" "./$name" && [[ $(install_directory "$directory" existing) == "$identity" ]]; then
    return
  fi
  if [[ -e $name || -L $name ]]; then
    die "Refusing to overwrite $destination. Move the existing entry aside and retry if you want this release."
  fi
  die "Could not publish $destination. Check the destination permissions and filesystem."
)


if [[ $source_mode == 1 ]]; then
    publish_file "$binary" "$bin_dir" 0755
    printf 'Installed %s source %s: %s/%s\n' "$name" "$revision" "$bin_dir" "$name"
else
    # Read only the expected verified archive member; never extract archive paths.
    (unset TAR_OPTIONS; tar -xOzf "$archive" -- "$member") > "$work/$name" ||
        die "Could not extract $name from $asset."
    [[ -s $work/$name ]] || die "Missing executable $name in $asset."
    probe_version "$work/$name" "${tag#v}" || die "$version_probe_error"
    publication=$(publish_verified_release "$work/$name" "$bin_dir" 0755 "$name" manager_before_replace manager_after_release)
    printf '%s %s %s: %s/%s\n' "$publication" "$name" "$tag" "$bin_dir" "$name"
    cat -- "$work/.platform-release-guidance"
fi
case ":$PATH:" in
  *":$bin_dir:"*) ;;
  *) printf 'Use short command names in this terminal: export PATH=%q:"$PATH"\n' "$bin_dir";;
esac
if [[ $source_mode == 1 ]]; then
    printf 'Nothing was configured or started.\nNext: %s\n' 'https://github.com/soulsteads/soulsteads-agent-manager/blob/main/docs/service.md'
fi
)
# Parse both complete implementations and this entire dispatch before any setup.
{
  if [[ ${1:-} == --cli-only ]]; then
    shift
    install_manager_cli_only 0 "$@"
  elif [[ ${HOME:-} == /* && ( -e $HOME/.soulsteads/bin/soulsteads-agent-manager || -L $HOME/.soulsteads/bin/soulsteads-agent-manager ) ]] &&
       { [[ $# == 0 ]] || [[ $# == 1 && $1 == --release ]] || [[ $# == 2 && $1 == --version ]]; }; then
    # Only bare release selection on the existing canonical CLI is an update.
    # Explicit service/setup/source flags still go through existing preflights.
    if [[ ${1:-} == --release ]]; then shift; fi
    SOULSTEADS_BIN_DIR="$HOME/.soulsteads/bin" install_manager_cli_only 1 "$@"
  else
    install_manager "$@"
  fi
}
