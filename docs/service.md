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

The standalone installer downloads a pinned **v0.2.0 executable**. The installed version uses access-key sign-in. The current installer uses the shared paths below. Service installers bundled in v0.2.0 archives, Debian packages and Homebrew use their release-era paths. Follow the path and sign-in instructions printed by the installer you run.

## First install

### Before you begin

- Run the installer as your own user, without `sudo`.
- **Linux:** use a login session with a running systemd user manager.
- **macOS:** run Terminal in your logged-in desktop session.

### Install

```bash
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash
```

The script selects the latest stable official GitHub release, verifies its published SHA256SUMS and executable version, and includes its license and dependency notices in the private installation directory.

- **Architectures:** x86-64 and ARM64.
- **Linux archive:** the minimum glibc version reported by the selected release (v0.2.0 requires 2.39+).
- **Installer requirements:** Bash, curl and OpenSSL.
- **Paths:** an owned, physical home path using letters, digits, `/`, `.`, `_` or `-`; trusted configuration directories; no concurrent setup or configuration changes.

### Choose what to install

The default always selects the latest stable published release, even when a
reviewed saved script is run from a source checkout. To review it first, save
the official script and run `bash path/to/install.sh`. `--release` remains
an explicit latest-stable alias. To select an exact numeric published tag:

```sh
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash -s -- --version v0.2.0
```

To build the exact official main revision instead:

```sh
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash -s -- --source
```

Source mode clones the canonical repository in private scratch, checks the
pinned Platform source, and uses the tracked `build.sh`. It requires Git,
Python 3, stable Rust (1.89 or later), a C compiler and the product build
dependencies. It does not use or modify an existing checkout. To use your
own reviewed local checkout, run its `./build.sh --install-dir PATH` and
pass the resulting absolute executable to the service installer with
`--binary`.

On a fresh installation, the default starts the private user service after
preflight. Rerunning the plain installer or selecting an exact released version
updates the existing canonical CLI without rerunning configuration, retaining
old executable copies, or starting a stopped service. On Linux it uses the
existing user service only if its configured executable and running process
match that CLI; it verifies the new executable after a restart. A restart can
briefly interrupt the console. Other services, including launchd on macOS, are
not automatically restarted. If the service is stopped, start it explicitly.
A custom destination, source build, or explicit `--binary`/`--reuse-state`
continues to refuse a different existing executable. An identical release is a
no-op. An older release is only a binary rollback, not a state rollback. To build or install only the executable, put `--cli-only` first,
followed by an optional `--version vX.Y.Z` or `--source`. Use
`--cli-only --dry-run` to resolve the release or source revision without
installing anything. `--prepare` remains the service configuration mode
without starting a service. Release selection trusts the official publisher’s
HTTPS release and its published checksums, not an immutable hash stored in
this script; failed verification never falls back to a source build.

### What gets started

- **Linux:** requires a running systemd user manager. Installs `soulsteads-agent-manager.service` under `${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user`. The installer checks that this directory is in the running user manager’s unit search path before writing files. If that check fails, make sure your shell and the user manager agree on `XDG_CONFIG_HOME`. After writing the unit, the installer refuses to enable or start it if systemd reports any drop-ins or cannot confirm that none apply. It leaves the unit, state and overrides intact for review. On success the service starts now and when the user manager starts. The installer does not enable lingering.
- **macOS:** run from a logged-in desktop session. Installs `~/Library/LaunchAgents/com.soulsteads.agent-manager.plist` and loads it into your GUI session. It starts again at login. This runs Manager itself; it does not grant Manager control of other LaunchAgents.

Use `bash install.sh --port 8770` to pick a different loopback port (1024–65535). To use a trusted CLI you already installed in the shared bin directory, run `bash install.sh --binary "$HOME/.soulsteads/bin/soulsteads-agent-manager"`. For Homebrew, a Debian package or a source build, pass the absolute path to that executable. The service runs the copy in the shared bin directory. Follow the [service upgrade guide](#existing-or-incomplete-installation) to update it.

For a release archive or Debian package, follow the [packaged install guide](packaged-install.md).

### If the service installer cannot start

An error about the systemd user session means the installer could not reach your user service manager. It has not installed anything at that point. Start a normal login session and try `systemctl --user show -p UnitPath` as the same user. If it still errors, use a machine or session with systemd user services configured for the persistent service.

For a container, SSH-only session or a local trial, use the first-install command with `bash -s -- --prepare` instead of `bash`. This installs the CLI and creates a private local configuration. Run the printed `serve` command to start Manager in that terminal. Open the printed address after startup and follow the sign-in prompt. Ctrl-C stops Manager. Use the same `serve` command to start it again.

On macOS, run the default service installer from Terminal in your logged-in desktop session. The `--prepare` option also works over SSH. To run the console elsewhere, use the [private SSH tunnel](#first-sign-in) from your browser's machine.

### Homebrew (macOS and Linux)

Prefer just the CLI? The same root installer has an explicit CLI-only mode:

```sh
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash -s -- --cli-only
```

This uses the selected checksum-verified published release, does not create Manager
configuration or start a service, and supports Linux and macOS (x86-64 and
ARM64). Add `--dry-run` after `--cli-only` to preview; select `--version vX.Y.Z` or `--source` explicitly; set an absolute
`SOULSTEADS_BIN_DIR` if you want a different user-owned destination. The
CLI-only option must come first.

Alternatively, review the [formula](../Formula/soulsteads-agent-manager.rb), then install the checksummed release:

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

The v0.2.0 Homebrew formula includes that release's service installer. Its service files use `~/.soulsteads-agent-manager` and its `bin/` subdirectory, not the current-main shared directory layout. Follow the printed path and access-key instructions.

To update the CLI, run `brew upgrade soulsteads/manager/soulsteads-agent-manager`. For an existing service, follow the [binary upgrade instructions](#existing-or-incomplete-installation) separately.

To recreate a removed user service while keeping an existing private Manager directory and the same installed executable, run `soulsteads-agent-manager service install --port PORT`. The installer validates the existing configuration and refuses to replace an existing service definition. Use the original port. The standalone installer offers the equivalent `--reuse-state` option.

Install the Linux desktop client separately, then run `soulsteads-agent-manager app`. The CLI looks for the desktop executable beside itself and in `~/.soulsteads/bin`. It resolves the port from `--port PORT`, then `~/.soulsteads/manager/desktop.port`, then the local Manager configuration. It automatically opens a pending private launcher when it matches that port. Use `--open-setup /absolute/path/open-setup.html` to select a launcher explicitly.

On a build with `service` commands, manage the installed user service with `soulsteads-agent-manager service status` (or `status --json`), `start`, `stop`, `restart`, `enable`, and `disable`. `service uninstall --yes` removes the user service definition and keeps Manager configuration and data.

## First sign-in

1. If the installer prints a private `open-setup.html` path, open that file on the Manager host to create the first username and password. The launcher expires after 15 minutes and can be used once. If it expires or you are using SSH, create the owner on the private host terminal with `account-setup` below. Otherwise open the printed address, normally `http://127.0.0.1:7810/`, in a browser on the Manager host.
2. From another computer, use a private SSH tunnel first. For the default port, run `ssh -N -L 7810:127.0.0.1:7810 user@manager-host` on your computer, then open the same address in your browser. Replace `user@manager-host` with your own SSH destination. If you chose another port during install, use that port throughout.

### Choose the setup method your build actually offers

Look at the sign-in page and the installer’s printed instructions. Current source detects the installed executable’s available account commands before choosing a setup method.

| What the page or installer shows | Follow this path |
| --- | --- |
| **Private setup launcher** — a new local install on a build with `account-local-setup` | Open the printed `open-setup.html` file on the Manager host; create a username and password, then sign in. |
| **Access key** — the published v0.2.0 executable, including a fresh install | In a private terminal, locate the key file at the exact printed path and enter its contents in the console. No enrollment or owner-account command exists in this binary. |
| **Optional one-time enrollment code** — a build with `account-enrollment` | Use the explicit code flow below only if you chose it. |
| **Private setup key** — a build with the earlier owner setup flow | Follow the printed key/owner instructions, or use `account-setup` if that build provides it. |
| **Username and password** — a build with an enrolled owner | Sign in with your existing account. |

Do not run a command from a different build to bypass its sign-in. Never put an access key in a URL, command argument, chat or ticket.

### Create your first owner

With a supporting build such as v0.3.0, run the following on the Manager host
in a private interactive terminal after the installer has prepared its state:

```sh
~/.soulsteads/bin/soulsteads-agent-manager account-setup ~/.soulsteads/manager
```

Use the actual installed paths if different. Enter your username, password and
password confirmation. Existing owners cannot be replaced. Sign in normally
at the configured browser address; no enrollment code field is required.
The published v0.2.0 CLI has no owner account command and still requires its
private access key.

#### Optional manually entered enrollment code

Use this alternate path only when you explicitly choose code-based enrollment and the installed build supports `account-enrollment`. To require a code on a new install, pass `--require-setup-code` to the installer. If the selected CLI lacks that command, setup stops before installing a service or creating a key. Use `--source` to build official main, or select a compatible explicitly built CLI with `--binary`. The v0.2.0 release only supports a key. For an existing installation, `--reuse-state` preserves its sign-in method.

To issue a code, use the executable and private state directory printed on the Manager host.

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

If a build shows **Private setup key**, its earlier setup flow remains available. A build showing **Access key** can sign in using the existing private key. Only a build that provides the local `account-enrollment` command can explicitly opt in to the one-time code flow and reload the browser; v0.2.0 cannot do this. The retained API key is not changed.

On a build with `account-setup`, create the first account from a private local terminal after setting up the service directory. The example uses current-main user-service paths; use the actual paths printed for your installation:

```sh
~/.soulsteads/bin/soulsteads-agent-manager account-setup ~/.soulsteads/manager
```

The CLI prompts for a username and masks password entry. To generate a
password instead, add `--generate`. This command creates the first account
only; password reset and rotation are not yet provided. Keep the password in
a password manager. The owner record contains a salted Argon2id hash.

### What happens to sign-in sessions

The Linux desktop app remembers your sign-in when you close and reopen
the app on this computer. The session lasts up to eight hours from sign-in
and belongs to this Manager port and OS user. The app keeps the session in
an HttpOnly cookie in its private profile. Reopening never unlocks Vault.
Use **Sign out** before sharing your computer. Restarting the Manager
service, switching ports or signing out requires a fresh sign-in.

For current builds that implement owner accounts and temporary browser sessions, the browser keeps only an opaque session token in session storage for the
current Manager origin and tab. Refresh restores the session while it is
valid. The eight-hour limit starts at sign-in and refresh does not extend
it. Sign-out revokes the token, and restarting Manager invalidates existing
sessions. A separately opened tab needs its own sign-in. Browser tab
duplication or an opener can copy session storage, so use Sign out when
leaving a shared browser. When session storage is disabled, the console
works until refresh. Refresh still clears the separate Vault unlock.

On account-capable builds, an existing key-based sign-in remains available until you choose **Create an owner account**. Manager exchanges the key for the same type of temporary browser token and invalidates those key-based browser sessions when the account is created. The console does not store the API key, password or Vault credentials in browser storage. Trusted non-browser API access using the existing key is unchanged. The pinned v0.2.0 binary uses the access key without this owner-account or temporary-session exchange.
Keep the key on the host, not in a URL, argument, chat, or ticket. On a remote
server use a private SSH tunnel with the same loopback port on each end.
Manager does not offer public exposure or self-registration.

### Verify your installation

The installer checks a stable process ID, the sign-in page and rejection of unauthenticated inventory requests. After sign-in, confirm that **local** reports one resource, **console**. This checks Manager’s TCP port only. No agent, profile or remote machine is discovered automatically.

### Where files live

The **current-main installer** uses these locations for new user services, even if it downloads the published v0.2.0 executable:

| Item | Location |
| --- | --- |
| Private state and configuration directory (0700) | `~/.soulsteads/manager` |
| Access key and optional owner account file (0600) | `key`, `owner-account.json` inside that directory (owner file only when supported and created) |
| Inventory and receipts | `node.toml`, `fleet.toml`, `activity.db` inside that directory |
| Executable | `~/.soulsteads/bin/soulsteads-agent-manager` |

The service runs independently of your checkout. For CLI use, add `~/.soulsteads/bin` to PATH when the current-main installer prints that location. The installer bundled with v0.2.0 instead uses the release-era `~/.soulsteads-agent-manager` state directory, with its binary under `bin/`. Read the printed paths. The new default does not migrate previous installations, and existing service definitions remain untouched.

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

### Change the console port

Choose an unused loopback port from 1024 to 65535 and record the current
port. Wait for outstanding Manager actions to finish. Save private copies
of the active service definition and the Manager state directory's
`node.toml`. Use the paths from your installation.

1. Stop Manager. On Linux, run `systemctl --user stop soulsteads-agent-manager.service`.
   On macOS, unload its LaunchAgent with the `launchctl bootout` command
   above. For a foreground console, press Ctrl-C in its terminal.
2. In `node.toml`, update the port of the local resource with `kind = "manager"`
   for this console. Keep the existing state directory and other resources.
3. Update the service's `--port` argument to the same value. On Linux, inspect
   `systemctl --user cat soulsteads-agent-manager.service` to find the
   effective `ExecStart`, edit its owning unit file and run
   `systemctl --user daemon-reload`. On macOS, edit the number after
   `--port` in the plist's `ProgramArguments` array and run
   `plutil -lint "$HOME/Library/LaunchAgents/com.soulsteads.agent-manager.plist"`.
   For a foreground console, change the argument in your usual `serve` command.
4. Start Manager using `systemctl --user start soulsteads-agent-manager.service`,
   the `launchctl bootstrap` command above, or the updated foreground command.
   Open `http://127.0.0.1` with the new port, sign in, and confirm that the
   console resource is online. Update any SSH tunnel and browser bookmark.

If Manager fails to start, restore both saved files and start it on the old
port. On Linux, run `daemon-reload` after restoring the unit file. On macOS,
unload a partially loaded job before restoring and bootstrapping the plist.

## Existing or incomplete installation

The script is for a first install, not upgrades. It refuses existing state or a conflicting service. If setup fails after writing files, a job may already be running. Check service status and the port first. Stop and unload only your Manager job. Preserve the private state and service definition before making changes. Never discard the key, configuration or activity history to get past a setup error.

For a binary upgrade, wait for pending actions, stop the service and preserve the old executable, private state and service definition. Replace the service copy with a compatible build at the same path with mode 0700, then resume the service. Verify sign-in and inventory status again. If you need to revert, stop it and restore the preserved compatible version and state before resuming.

If you upgraded the service copy installed by the **v0.2.0 bundle**, run
service commands through that copy to keep using the original state. For
example, on a build with service controls, check the upgraded service with
`~/.soulsteads-agent-manager/bin/soulsteads-agent-manager service status --json`.
To restore a removed definition, use that same executable with
`service install --port PORT` and the original port. The standalone installer
can reattach it with `--reuse-state --binary "$HOME/.soulsteads-agent-manager/bin/soulsteads-agent-manager"`
and the same port.

The shared and package-managed CLIs target the shared installation. Both
layouts use the same service name. With both directories present, a CLI
targeting the other layout refuses to manage an existing definition.
Reinstalling the definition does not migrate accounts or inventory.
