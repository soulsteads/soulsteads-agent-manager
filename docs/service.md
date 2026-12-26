# Run Agent Manager as a user service

[Overview](../README.md) · [Operations](operations.md) · [Backup and recovery](recovery.md)

Use this guide to install the console on your own machine, create its first owner account and register a profile. Manager itself runs as your user, independently of the services it observes.

**Choose your installation**

| Method | When to choose it |
| --- | --- |
| [First install](#first-install) | Set up a fresh user service on Linux or macOS. |
| [Homebrew](#homebrew-macos-and-linux) | Install the CLI first; start an optional service separately. |
| [Package or release archive](packaged-install.md) | Use a particular checksummed artifact. |
| [Existing or incomplete installation](#existing-or-incomplete-installation) | Preserve a service or state you already have. |

The new shared directory defaults below describe current source. The installer also downloads a pinned release rather than compiling by default; check that release's package instructions before changing an existing installation.

## First install

### Before you begin

- Run the installer as your own user, without `sudo`.
- **Linux:** use a login session with a running systemd user manager.
- **macOS:** run Terminal in your logged-in desktop session.

### Install

```bash
(set -o pipefail; curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash)
```

The script installs a checksum-pinned release and includes its license and dependency notices in the private installation directory.

- **Architectures:** x86-64 and ARM64.
- **Linux archive:** glibc 2.39 or later.
- **Installer requirements:** Bash, curl and OpenSSL.
- **Paths:** an owned, physical home path using letters, digits, `/`, `.`, `_` or `-`; trusted configuration directories; no concurrent setup or configuration changes.

For a source build, clone the [public repository](https://github.com/soulsteads/soulsteads-agent-manager) over HTTPS and run `bash install.sh` there as the same normal user. Building the locked Rust project also requires stable Rust (1.89 or later) and a C compiler. See the [installer](../install.sh).

### What gets started

- **Linux:** requires a running systemd user manager. Installs `soulsteads-agent-manager.service` under `${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user`. The installer checks that this directory is in the running user manager’s unit search path before writing files. If that check fails, make sure your shell and the user manager agree on `XDG_CONFIG_HOME`. After writing the unit, the installer refuses to enable or start it if systemd reports any drop-ins or cannot confirm that none apply. It leaves the unit, state and overrides intact for review. On success the service starts now and when the user manager starts. The installer does not enable lingering.
- **macOS:** run from a logged-in desktop session. Installs `~/Library/LaunchAgents/com.soulsteads.agent-manager.plist` and loads it into your GUI session. It starts again at login. This runs Manager itself; it does not grant Manager control of other LaunchAgents.

Use `bash install.sh --port 8770` to pick a different loopback port (1024–65535). Already have a compatible build? `bash install.sh --binary "$(command -v soulsteads-agent-manager)"` copies that trusted binary instead of compiling. Updating the original later does not change the service copy.

For a release archive or Debian package, follow the [packaged install guide](packaged-install.md).

### If the service installer cannot start

An error about the systemd user session means the installer could not reach your user service manager. It has not installed anything at that point. Start a normal login session and try `systemctl --user show -p UnitPath` as the same user. If it still errors, use a machine or session with systemd user services configured. Installing the CLI with Homebrew or a release archive does not require a running service manager, but starting the service does.

On macOS, run the installer in Terminal from your logged-in desktop, not an SSH-only login with no desktop session.

### Homebrew (macOS and Linux)

Prefer just the CLI? Review the [formula](../Formula/soulsteads-agent-manager.rb), then install the checksummed release:

```sh
brew tap soulsteads/manager https://github.com/soulsteads/soulsteads-agent-manager.git
brew trust --formula soulsteads/manager/soulsteads-agent-manager
brew install soulsteads/manager/soulsteads-agent-manager
```

The trust step is for Homebrew 6 and later. On Linux, the prebuilt CLI requires glibc 2.39 or later. Homebrew does not start a service. Run `soulsteads-agent-manager --help` to explore the CLI.

To start the service without a source checkout:

```sh
brew_prefix="$(brew --prefix soulsteads/manager/soulsteads-agent-manager)" &&
  bash "$brew_prefix/share/soulsteads-agent-manager/install.sh" \
    --binary "$brew_prefix/bin/soulsteads-agent-manager"
```

To update the CLI, run `brew upgrade soulsteads/manager/soulsteads-agent-manager`. For an existing service, follow the [binary upgrade instructions](#existing-or-incomplete-installation) separately.

## First sign-in

1. Open the printed address, normally `http://127.0.0.1:7810/`, in a browser on the Manager host.
2. From another computer, use a private SSH tunnel first. For the default port, run `ssh -N -L 7810:127.0.0.1:7810 user@manager-host` on your computer, then open the same address in your browser. Replace `user@manager-host` with your own SSH destination. If you chose another port during install, use that port throughout.

### Create your first owner

On a new installation, use the private terminal on the Manager host to issue
a setup code (the installer prints the command):

```sh
~/.soulsteads/bin/soulsteads-agent-manager account-enrollment ~/.soulsteads/manager
```

Enter the **One-time enrollment code** in the first-run form, then choose a
username and a password of at least 15 characters (or ask Manager to generate
one). The code expires after 30 minutes; run the command again before
enrollment if needed. A new code replaces the earlier one. The code cannot
sign in to the dashboard or use its API. Save a generated password before
continuing; it is displayed once. Then sign in with your username and password.
An enrolled owner cannot be replaced by issuing another code.

### Existing account or setup key

If an older installation shows **Private setup key**, its existing setup
flow remains available. If it shows **Access key**, sign in using the existing
private key, or explicitly opt in to the one-time code flow using the local
`account-enrollment` command above and reload the browser. The retained API
key is not changed.

Or create the account first from a private local terminal, after setting up
the service directory:

```sh
~/.soulsteads/bin/soulsteads-agent-manager account-setup ~/.soulsteads/manager
```

The CLI prompts for a username and masks password entry. To generate a
password instead, add `--generate`. This command creates the first account
only; password reset and rotation are not yet provided. Keep the password in
a password manager. The owner record contains a salted Argon2id hash.

### What happens to sign-in sessions

The browser keeps only an opaque session token in session storage for the
current Manager origin and tab. Refresh restores the session while it is
valid. The eight-hour limit starts at sign-in and refresh does not extend
it. Sign-out revokes the token, and restarting Manager invalidates existing
sessions. A separately opened tab needs its own sign-in. Browser tab
duplication or an opener can copy session storage, so use Sign out when
leaving a shared browser. When session storage is disabled, the console
works until refresh. Refresh still clears the separate Vault unlock.

Older installations keep their access-key sign-in until you choose **Create
an owner account**. Manager exchanges the key for the same type of temporary
browser token and invalidates those key-based browser sessions when the
account is created. The console does not store the API key, password or
Vault credentials in browser storage. Trusted non-browser API access using
the existing key is unchanged.
Keep the key on the host, not in a URL, argument, chat, or ticket. On a remote
server use a private SSH tunnel with the same loopback port on each end.
Manager does not offer public exposure or self-registration.

### Verify your installation

The installer checks a stable process ID, the sign-in page and rejection of unauthenticated inventory requests. After sign-in, confirm that **local** reports one resource, **console**. This checks Manager’s TCP port only. No agent, profile or remote machine is discovered automatically.

### Where files live

New user service installations use these locations:

| Item | Location |
| --- | --- |
| Private state and configuration directory (0700) | `~/.soulsteads/manager` |
| Access key and owner account file (0600) | `key`, `owner-account.json` inside that directory |
| Inventory and receipts | `node.toml`, `fleet.toml`, `activity.db` inside that directory |
| Executable | `~/.soulsteads/bin/soulsteads-agent-manager` |

The service runs independently of your checkout. For CLI use, add `~/.soulsteads/bin` to PATH. This is a new default; the installer does not migrate previous installations and leaves existing service definitions untouched.

### Private HTTPS reverse proxy

By default the console validates the loopback host and origin. To use a private TLS reverse proxy, set `SOULSTEADS_MANAGER_HTTPS_ORIGIN` in the service environment to the exact browser origin, for example `https://manager.example.com`, without a trailing slash. The listener stays on loopback. Pass the original `Host` and `Origin` through unchanged; the service does not use forwarded headers for these checks. Do not expose the upstream port directly. The bearer key remains required for protected API calls.

## Add your first profile

If you use Hermes, wait for pending actions to finish, then append a resource like this to `node.toml`. Replace the example path with the absolute directory containing the intended `config.yaml`. Keep the existing `id = "local"` and console probe.

```toml
[[resource]]
id = "design"
kind = "hermes"
path = "/srv/agents/hermes/profiles/design"
```

[Check the configuration](operations.md#check-changes-before-restarting), then refresh **Agents** to see the updated node policy; no restart is needed. Presence checks only the file marker, not session activity. See [node policies](operations.md#node-helper) for other products. To [add a machine](operations.md#additional-machines), edit `fleet.toml` and [restart Manager](#manage-the-service) once pending actions have finished.

## Manage the service

Check for outstanding work before interruption. These commands affect Manager, not your managed agents. If an action was interrupted, inspect the target before retrying; Manager does not retry it automatically.

**Linux**

```sh
systemctl --user status soulsteads-agent-manager.service
systemctl --user restart soulsteads-agent-manager.service
```

To stop and disable login startup: `systemctl --user disable --now soulsteads-agent-manager.service`. To resume: `systemctl --user enable --now soulsteads-agent-manager.service`.

**macOS**

```sh
launchctl print "gui/$(id -u)/com.soulsteads.agent-manager"
launchctl kickstart -k "gui/$(id -u)/com.soulsteads.agent-manager"
```

To unload for this session: `launchctl bootout "gui/$(id -u)/com.soulsteads.agent-manager"`. Move the plist out of `~/Library/LaunchAgents` to prevent login startup. To resume, restore the file and run `launchctl bootstrap "gui/$(id -u)" "$HOME/Library/LaunchAgents/com.soulsteads.agent-manager.plist"`.

## Existing or incomplete installation

The script is for a first install, not upgrades. It refuses existing state or a conflicting service. If setup fails after writing files, a job may already be running. Check service status and the port first. Stop and unload only your Manager job. Preserve the private state and service definition before making changes. Never discard the key, configuration or activity history to get past a setup error.

For a binary upgrade, wait for pending actions, stop the service and preserve the old executable, private state and service definition. Replace the service copy with a compatible build at the same path with mode 0700, then resume the service. Verify sign-in and inventory status again. If you need to revert, stop it and restore the preserved compatible version and state before resuming.
