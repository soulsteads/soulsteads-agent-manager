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
Usage: bash install.sh [--port PORT] [--binary /absolute/path/to/soulsteads-agent-manager]

Install a verified release when streamed to Bash, build this checkout with
Cargo, or copy an explicitly selected Manager binary.
Create private configuration/state in ~/.soulsteads/manager, install commands
under ~/.soulsteads/bin, and start a per-user service
on Linux (systemd) or macOS (LaunchAgent). Listens on 127.0.0.1:7810 by default.
No sudo, agent discovery, remote registration or service control grants.
Existing installations are never overwritten. See docs/service.md for maintenance.
HELP
    }
    name=soulsteads-agent-manager
    port=7810
    binary=''
    while (( $# )); do
        case $1 in
            -h|--help) usage; exit 0 ;;
            --port) port=${2:?missing port}; shift 2 ;;
            --binary) binary=${2:?missing binary path}; shift 2 ;;
            *) fail "Unknown argument: $1" ;;
        esac
    done
    (( EUID != 0 )) || fail 'Run as your normal user, not with sudo.'
    if [[ ! $port =~ ^[1-9][0-9]{0,4}$ ]] || (( port < 1024 || port > 65535 )); then
        fail 'Use a port from 1024 to 65535.'
    fi
    # These paths are also literals in TOML, systemd or XML. Never expand arbitrary syntax.
    [[ ${HOME:-} =~ ^/[a-zA-Z0-9_./-]+$ && -O $HOME && $(cd "$HOME" && pwd -P) == "$HOME" ]] ||
        fail 'Use an owned, physical HOME path with simple directory names.'
    suite=$HOME/.soulsteads
    state=$suite/manager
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
    [[ ! -e $state && ! -L $state ]] || fail "Refusing to replace $state; see docs/service.md."
    for tool in openssl curl; do command -v "$tool" >/dev/null || fail "Install $tool first."; done
    service_guide=https://github.com/soulsteads/soulsteads-agent-manager/blob/main/docs/service.md#if-the-service-installer-cannot-start
    platform=$(uname -s)
    case $platform in
        Linux)
            unit=$name.service
            dir=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user
            [[ $dir = /* ]] || fail 'Use an absolute XDG_CONFIG_HOME.'
            file=$dir/$unit
            command -v systemctl >/dev/null ||
                fail "This Linux installer needs systemd to start a user service. See $service_guide"
            load=$(systemctl --user show -p LoadState --value "$unit") ||
                fail "No usable systemd user session. Try again from a normal login shell on the machine where Manager will run, without sudo. Nothing was installed. For CLI-only or foreground evaluation, see $service_guide"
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
                fail "No macOS desktop session for this user. Run this from Terminal while signed in to the desktop. Nothing was installed. For CLI-only or foreground evaluation, see $service_guide"
            if launchctl print "$domain/$label" >/dev/null 2>&1; then fail "Existing job: $label"; fi
            ;;
        *) fail 'Supported platforms: Linux with systemd and macOS with launchd.' ;;
    esac
    [[ ! -e $file && ! -L $file ]] || fail "Refusing to replace $file"
    if ( : >/dev/tcp/127.0.0.1/"$port" ) 2>/dev/null; then fail "Port $port is in use; choose --port PORT."; fi

    release=''
    if [[ -z $binary ]]; then
        build=$(mktemp -d "${TMPDIR:-/tmp}/manager-build.XXXXXXXX")
        trap 'rm -rf -- "$build"' EXIT
        if [[ -z $script_path ]]; then
            # Keep this version and its exact platform digests in sync with the tap.
            version=0.2.0
            case "$platform:$(uname -m)" in
                Linux:aarch64) target=linux-aarch64; digest=52b5c415b0681326f94d2474ae7510d6c6db7727a0e8ad0b68e8d1b47de960f8 ;;
                Linux:x86_64) target=linux-x86_64; digest=ed6a8909dd91202e614bde276e9f262c8b04ba536f5a14aa838315c5ee4ec511 ;;
                Darwin:arm64) target=macos-arm64; digest=d1d8066027a811296483696d458a0c98e1b42fdd6aea14ab670b647f0307bce3 ;;
                Darwin:x86_64) target=macos-x86_64; digest=c5e6e61624dcd4f1ba2a1e711589e8701d6014ec689e936d7a6ee12a1e1a28d6 ;;
                *) fail 'No release archive for this architecture; build from a checkout.' ;;
            esac
            bundle=$name-v$version-$target
            archive=$build/$bundle.tar.gz
            curl -q --fail --silent --show-error --location --proto '=https' \
                --proto-redir '=https' --connect-timeout 15 --max-time 180 \
                "https://github.com/soulsteads/soulsteads-agent-manager/releases/download/v$version/$bundle.tar.gz" \
                -o "$archive" || fail 'Could not download the pinned Manager release.'
            actual=$(openssl dgst -sha256 -r "$archive")
            [[ ${actual%% *} == "$digest" ]] || fail 'Manager release checksum did not match.'
            tar -xzf "$archive" -C "$build"
            release=$build/$bundle
            binary=$release/bin/$name
            [[ -f $release/LICENSE && -f $release/NOTICE && -d $release/dependency-notices ]] ||
                fail 'The release archive is missing its notices.'
        else
            command -v cargo >/dev/null || fail 'Install stable Rust or use --binary.'
            source_dir=$(cd "$(dirname "$script_path")" && pwd -P)
            [[ -f $source_dir/Cargo.lock ]] || fail 'Run install.sh from a complete checkout.'
            (cd "$source_dir" && cargo build --release --locked --target-dir "$build" --bin "$name")
            binary=$build/release/$name
        fi
    fi
    [[ $binary = /* && -f $binary && -x $binary ]] || fail 'Choose an absolute executable path.'
    # Validate any existing published destination before it could be executed
    # as an explicitly supplied binary, and before creating state.
    if [[ -e $exe || -L $exe ]]; then verify_exe; fi
    [[ $("$binary" --version) == "$name "* ]] || fail 'Expected an Agent Manager binary.'

    # Permit a prior identical CLI-only install, never replace a different file.
    check_dir "$suite"
    check_dir "$bin"
    if [[ -e $exe || -L $exe ]]; then verify_exe; fi
    for shared in "$suite" "$bin"; do
        if [[ ! -e $shared ]]; then mkdir -m 700 "$shared" || fail "Could not create $shared"; fi
        check_dir "$shared"
    done
    mkdir -m 700 "$state"
    trap 'printf "Setup incomplete. Inspect %s and %s before retrying. See docs/service.md.\n" "$state" "$file" >&2' ERR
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
    if [[ -n $release ]]; then
        mkdir "$state/notices"
        cp -R "$release/LICENSE" "$release/NOTICE" "$release/dependency-notices" "$state/notices/"
    fi
    openssl rand -hex 32 > "$state/key"
    verify_exe
    if "$exe" account-enrollment --help >/dev/null 2>&1; then
        : > "$state/owner-enrollment-required"
    elif "$exe" account-setup --help >/dev/null 2>&1; then
        : > "$state/owner-setup-required"
    fi
    printf '[[machine]]\nid = "local"\nlocal = "%s/node.toml"\n' "$state" > "$state/fleet.toml"
    printf 'id = "local"\n[[resource]]\nid = "console"\nkind = "manager"\nport = %s\n' "$port" > "$state/node.toml"
    verify_exe
    printf '%s\n' '{"op":"inventory","node":"local"}' | "$exe" node "$state/node.toml" >/dev/null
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
    url=http://127.0.0.1:$port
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
                if [[ -f $state/owner-enrollment-required ]]; then
                    printf 'Open %s/ to create your account. On the Manager host, run:\n' "$url"
                    printf '  %s account-enrollment %s\n' "$exe" "$state"
                    printf 'Enter the one-time code in the web UI. For terminal setup: %s account-setup %s\n' "$exe" "$state"
                elif [[ -f $state/owner-setup-required ]]; then
                    printf 'Open %s/ to create your account. The private setup key is stored in %s/key.\n' "$url" "$state"
                    printf 'For local terminal setup: %s account-setup %s\n' "$exe" "$state"
                else
                    printf 'Open %s/\nSign in with the key stored in %s/key. Keep it private.\n' "$url" "$state"
                fi
                printf 'Installed %s\nService: %s\n' "$exe" "$file"
                case :$PATH: in *":$bin:"*) ;; *) printf 'Use short command names: export PATH=%q:"$PATH"\n' "$bin";; esac
                exit 0
            fi
        fi
        sleep 1
    done
    fail "Service not verified. Inspect $file and $state before retrying; see docs/service.md."
)
{
  install_manager "${BASH_SOURCE[0]:-}" "$@"
}
