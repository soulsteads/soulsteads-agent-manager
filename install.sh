#!/usr/bin/env bash
# First installation only. Keep the call at EOF so incomplete downloads cannot start setup.
install_manager() (
    local script_path=$1
    shift
    set -euo pipefail
    umask 077
    unset CDPATH
    fail() { printf 'install.sh: %s\n' "$*" >&2; exit 1; }
    usage() {
        cat <<'HELP'
Usage: bash install.sh --cli-only [--dry-run]
       bash install.sh [--prepare] [--reuse-state] [--require-setup-code] [--port PORT] [--release | --binary /absolute/path/to/soulsteads-agent-manager]

Install a verified release from a download, build a source checkout with
Cargo, or copy an explicitly selected Manager binary. Use --release to
install the pinned release even from a source checkout.
Use --cli-only to install the pinned published executable without configuration
or a service; SOULSTEADS_BIN_DIR may override its install directory.
Create private configuration/state in ~/.soulsteads/manager, install commands
under ~/.soulsteads/bin, and start a per-user service
on Linux (systemd) or macOS (LaunchAgent). Listens on 127.0.0.1:7810 by default.
Use --prepare to print a foreground startup command without registering or
starting a service.
Use --require-setup-code on a new install with a build that supports
account-enrollment. The pinned v0.2.0 release supports key sign-in only.
No sudo, agent discovery, remote registration or service control grants.
Existing installations are never overwritten. See docs/service.md for maintenance.
HELP
    }
    name=soulsteads-agent-manager
    port=7810
    binary=''
    force_release=0
    prepare=0
    require_setup_code=0
    reuse_state=0
    while (( $# )); do
        case $1 in
            -h|--help) usage; exit 0 ;;
            --port) port=${2:?missing port}; shift 2 ;;
            --binary) binary=${2:?missing binary path}; shift 2 ;;
            --release) force_release=1; shift ;;
            --prepare) prepare=1; shift ;;
            --require-setup-code) require_setup_code=1; shift ;;
            --reuse-state) reuse_state=1; shift ;;
            *) fail "Unknown argument: $1" ;;
        esac
    done
    [[ $force_release == 0 || -z $binary ]] || fail 'Choose either --release or --binary.'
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
    if [[ $prepare == 0 ]]; then service_preflight; fi
    if ( : >/dev/tcp/127.0.0.1/"$port" ) 2>/dev/null; then fail "Port $port is in use; choose --port PORT."; fi

    release=''
    if [[ -z $binary ]]; then
        source_dir=''
        if [[ -n $script_path && $force_release == 0 ]]; then
            source_dir=$(cd -- "$(dirname "$script_path")" && pwd -P)
        fi
        if [[ -n $source_dir && -f $source_dir/Cargo.toml ]] &&
            grep -Fxq "name = \"$name\"" "$source_dir/Cargo.toml"; then
            command -v cargo >/dev/null || fail 'Install stable Rust, use --release, or specify --binary.'
            [[ -f $source_dir/Cargo.lock ]] || fail 'Run install.sh from a complete checkout or use --release.'
            build=$(mktemp -d "${TMPDIR:-/tmp}/manager-build.XXXXXXXX")
            trap 'rm -rf -- "$build"' EXIT
            (cd -- "$source_dir" && cargo build --release --locked --target-dir "$build" --bin "$name")
            binary=$build/release/$name
        else
            # Keep this version and its exact platform digests in sync with the tap.
            version=0.2.0
            case "$platform:$(uname -m)" in
                Linux:aarch64|Linux:arm64) target=linux-aarch64; digest=52b5c415b0681326f94d2474ae7510d6c6db7727a0e8ad0b68e8d1b47de960f8 ;;
                Linux:x86_64) target=linux-x86_64; digest=ed6a8909dd91202e614bde276e9f262c8b04ba536f5a14aa838315c5ee4ec511 ;;
                Darwin:arm64) target=macos-arm64; digest=d1d8066027a811296483696d458a0c98e1b42fdd6aea14ab670b647f0307bce3 ;;
                Darwin:x86_64) target=macos-x86_64; digest=c5e6e61624dcd4f1ba2a1e711589e8701d6014ec689e936d7a6ee12a1e1a28d6 ;;
                *) fail 'No release archive for this architecture; build from a checkout.' ;;
            esac
            if [[ $platform == Linux ]]; then
                requirement='The Linux archive requires glibc 2.39 or newer. Use a compatible host or build from a checkout and supply --binary.'
                glibc=$(getconf GNU_LIBC_VERSION 2>/dev/null) || fail "$requirement"
                [[ $glibc =~ ^glibc[[:space:]]+([0-9]{1,2})\.([0-9]{1,3})(\.[0-9]+)?$ ]] ||
                    fail "$requirement"
                (( 10#${BASH_REMATCH[1]} > 2 || (10#${BASH_REMATCH[1]} == 2 && 10#${BASH_REMATCH[2]} >= 39) )) ||
                    fail "$requirement"
            fi
            build=$(mktemp -d "${TMPDIR:-/tmp}/manager-build.XXXXXXXX")
            trap 'rm -rf -- "$build"' EXIT
            bundle=$name-v$version-$target
            archive=$build/$bundle.tar.gz
            printf 'Downloading Agent Manager v%s (%s)…\n' "$version" "$target" >&2
            curl -q --fail --silent --show-error --location --proto '=https' \
                --proto-redir '=https' --connect-timeout 15 --max-time 180 --retry 2 \
                "https://github.com/soulsteads/soulsteads-agent-manager/releases/download/v$version/$bundle.tar.gz" \
                -o "$archive" || fail 'Could not download the pinned Manager release. Check your connection and retry.'
            actual=$(openssl dgst -sha256 -r "$archive")
            [[ ${actual%% *} == "$digest" ]] || fail 'Manager release checksum did not match.'
            (unset TAR_OPTIONS; tar -xzf "$archive" -C "$build") ||
                fail 'Could not extract the verified Manager release.'
            release=$build/$bundle
            binary=$release/bin/$name
            [[ -f $release/LICENSE && -f $release/NOTICE && -d $release/dependency-notices ]] ||
                fail 'The release archive is missing its notices.'
        fi
    fi
    [[ $binary = /* && -f $binary && -x $binary ]] || fail 'Choose an absolute executable path.'
    # Validate any existing published destination before it could be executed
    # as an explicitly supplied binary, and before creating state.
    if [[ -e $exe || -L $exe ]]; then verify_exe; fi
    [[ $("$binary" --version) == "$name "* ]] || fail 'Expected an Agent Manager binary.'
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
        if [[ -f $state/owner-account.json ]]; then
            printf 'Open %s/ and sign in with your existing username and password.\n' "$url"
        elif [[ -f $state/open-setup.html ]]; then
            printf 'Manager runs at %s/. Open %s/open-setup.html on this computer to create your account.\n' "$url" "$state"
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
    if [[ $prepare == 1 ]]; then
        printf 'Prepared %s\nTo start Manager in this terminal, run:\n  %q serve %q --port %s\n' "$state" "$exe" "$state" "$port"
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
# The same pinned published CLI without service setup or state creation.
# Keep this body separate so its explicit custom-bin and dry-run behavior
# cannot inherit any service activation options.
install_manager_cli_only() (
set -euo pipefail

die() { printf 'install.sh: %s\n' "$*" >&2; exit 1; }

dry_run=0
case $#:${1:-} in
  0:) ;;
  1:--dry-run) dry_run=1 ;;
  1:--help|1:-h)
    printf '%s\n' 'Usage: bash install.sh --cli-only [--dry-run]' \
      'Install the published CLI only. Does not configure or start the product.'
    exit 0
    ;;
  *) die 'Unknown arguments. See --help.' ;;
esac

os=$(uname -s) || die 'Could not detect the operating system.'
arch=$(uname -m) || die 'Could not detect the CPU architecture.'
case "$os:$arch" in
  Linux:x86_64) host=linux-x86_64;;
  Linux:aarch64|Linux:arm64) host=linux-aarch64;;
  Darwin:arm64) host=macos-arm64;;
  Darwin:x86_64) host=macos-x86_64;;
  *) host=unknown;;
esac
case $host in
  linux-x86_64)
    asset=soulsteads-agent-manager-v0.2.0-linux-x86_64.tar.gz
    digest=ed6a8909dd91202e614bde276e9f262c8b04ba536f5a14aa838315c5ee4ec511
    min_glibc=2.39
    member=soulsteads-agent-manager-v0.2.0-linux-x86_64/bin/soulsteads-agent-manager
    ;;
  linux-aarch64)
    asset=soulsteads-agent-manager-v0.2.0-linux-aarch64.tar.gz
    digest=52b5c415b0681326f94d2474ae7510d6c6db7727a0e8ad0b68e8d1b47de960f8
    min_glibc=2.39
    member=soulsteads-agent-manager-v0.2.0-linux-aarch64/bin/soulsteads-agent-manager
    ;;
  macos-arm64)
    asset=soulsteads-agent-manager-v0.2.0-macos-arm64.tar.gz
    digest=d1d8066027a811296483696d458a0c98e1b42fdd6aea14ab670b647f0307bce3
    min_glibc=-
    member=soulsteads-agent-manager-v0.2.0-macos-arm64/bin/soulsteads-agent-manager
    ;;
  macos-x86_64)
    asset=soulsteads-agent-manager-v0.2.0-macos-x86_64.tar.gz
    digest=c5e6e61624dcd4f1ba2a1e711589e8701d6014ec689e936d7a6ee12a1e1a28d6
    min_glibc=-
    member=soulsteads-agent-manager-v0.2.0-macos-x86_64/bin/soulsteads-agent-manager
    ;;
  *) die "No prebuilt archive for $os $arch." ;;
esac
tag=v0.2.0
repo=soulsteads-agent-manager
name=soulsteads-agent-manager
base="https://github.com/soulsteads/$repo"
url="$base/releases/download/$tag/$asset"
setup="$base/blob/$tag/docs/packaged-install.md"
[[ ${HOME:-} == /* ]] || die 'HOME must be an absolute path.'
bin_dir=${SOULSTEADS_BIN_DIR:-$HOME/.soulsteads/bin}
bin_dir=${bin_dir%/}
[[ $bin_dir == /* && $bin_dir != / ]] || die 'SOULSTEADS_BIN_DIR must be an absolute user-owned directory, not /.'

if [[ $dry_run == 1 ]]; then
  printf '%s %s\nArchive: %s\nSHA-256: %s\nInstall path: %s/%s\n' "$name" "$tag" "$url" "$digest" "$bin_dir" "$name"
  exit 0
fi

require() { command -v "$1" >/dev/null || die "Missing $1. Setup guide: $setup"; }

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
if command -v sha256sum >/dev/null; then
  hash_command=(sha256sum)
else
  require shasum
  hash_command=(shasum -a 256)
fi

if [[ $host == linux-* ]]; then
  requirement="The selected $host binary requires glibc $min_glibc or newer. Setup guide: $setup"
  glibc=$(getconf GNU_LIBC_VERSION 2>/dev/null) || die "$requirement"
  [[ $glibc =~ ^glibc\ ([0-9]{1,2})\.([0-9]{1,3})(\.[0-9]+)?$ ]] || die "$requirement"
  major=${BASH_REMATCH[1]} minor=${BASH_REMATCH[2]}
  required_major=${min_glibc%.*} required_minor=${min_glibc#*.}
  (( 10#$major > 10#$required_major || (10#$major == 10#$required_major && 10#$minor >= 10#$required_minor) )) || die "$requirement"
fi
require tar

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

printf 'Downloading %s %s…\n' "$name" "$tag" >&2
curl -q --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
  --connect-timeout 15 --max-time 300 --max-filesize 268435456 --output "$work/$asset" "$url" \
  || die "Download failed: $url"
actual=$("${hash_command[@]}" < "$work/$asset")
[[ ${actual%% *} == "$digest" ]] || die "SHA-256 mismatch for $asset; nothing installed."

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


# Read only the expected verified archive member; never extract archive paths.
(unset TAR_OPTIONS; tar -xOzf "$work/$asset" -- "$member") > "$work/$name" ||
  die "Could not extract $name from $asset."
[[ -s $work/$name ]] || die "Missing executable $name in $asset."
publish_file "$work/$name" "$bin_dir" 0755

printf 'Installed %s %s: %s/%s\n' "$name" "$tag" "$bin_dir" "$name"
case ":$PATH:" in
  *":$bin_dir:"*) ;;
  *) printf 'Use short command names in this terminal: export PATH=%q:"$PATH"\n' "$bin_dir";;
esac
printf 'Nothing was configured or started.\nNext: %s\n' "$setup"
)
# Parse both complete implementations and this entire dispatch before any setup.
{
  if [[ ${1:-} == --cli-only ]]; then
    shift
    install_manager_cli_only "$@"
  else
    install_manager "${BASH_SOURCE[0]:-}" "$@"
  fi
}
