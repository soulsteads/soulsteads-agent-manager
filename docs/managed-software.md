# Install and maintain Soulsteads software

The **Software** view shows official releases, installation guides, and the resources your machines report. Select a machine to narrow the registrations. Open a resource to see the existing controls for that machine and service; a registered resource is not proof of its package version. An offline machine or absent registration is not proof that software is missing.

Start by choosing a task below. Package installation, configuration, service startup and runtime health are separate outcomes.

## What you can do now

| Task | What Manager can do |
| --- | --- |
| Find a release or installer | Open the product’s official release or installation guide. Follow that product’s instructions on the selected machine. |
| Manage an existing service | Inspect an exact enrollment. Start, stop, or restart existing Linux user services when the owner explicitly granted control. |
| Install a staged native release | Review and confirm a pinned Linux archive locally or over [enrolled SSH](#use-the-same-controls-over-vault-ssh). The eight package installers verify a binary and receipt. Configuration and service startup are separate. |
| Switch an enrolled Messaging service | [Review and confirm](#activate-a-staged-messaging-version-over-ssh) the pinned Linux x86-64 v0.6.0 or v0.7.0 executable for one separately granted user service. |
| Install Skillstore | Open the managed native Linux installer. The host owner must approve and stage the exact supported artifact; Manager previews the install before confirming it. This is not a general installer for the stable Python package. |
| Set up standalone Hindsight | Follow the [Linux host-owner workflow](hindsight.md#install-a-managed-linux-user-service) for offline installation, local configuration, and user-service controls. The browser does not install or manage the database. |
| Upgrade a managed native Skillstore installation | [Review both executable digests](operations.md#upgrade-a-managed-native-skillstore-installation) on the selected Linux machine, then confirm while the exact user service is stopped. Manager keeps a private copy of the previous executable and preserves the registry and unit. The service stays stopped. |
| Upgrade any other product | Use the product’s own package tools and upgrade instructions. The catalog does not execute or automate the upgrade. |

### Understand the catalog

The catalog works without contacting GitHub in the background. It includes snapshots of Soulsteads releases, a separate Skillstore Rust preview, and upstream Hindsight.

- Chat Connector is a release reference.
- ACP and Agent Computer support binary installation on local and enrolled SSH machines. The installer leaves their runtimes stopped.
- Skillstore's Rust preview has a separate native installation workflow.

Use **Latest release** to check current stable versions and assets; the separate Rust preview links to its exact preview tag. Read those release notes and prerequisites before changing a host.

## Use the same controls over Vault SSH

For a new matching Linux host, [prepare the helper and choose packages in Vault](vault.md#prepare-a-new-linux-host). Manager downloads and checks the selected archives and creates limited installation grants. Then select that machine in **Software**. The checks and confirmations below also work when the owner stages the archives manually.

1. For each remote machine, [bind a key in Vault](vault.md#approve-an-ssh-credential-for-a-machine).
2. Verify the host fingerprint with its owner and restrict the authorized key to Manager’s node helper.
3. Unlock Vault in the calling browser tab and open **Software**.

The host list distinguishes a locked vault, an unapproved binding, a disabled Vault build, and an unreachable helper. Failure to connect does not turn a vault-enrolled machine into an ordinary SSH target. If a selected machine disappears from refreshed inventory, Software keeps that selection unavailable until you choose a different scope.

Manage only the resources the helper reports and the actions that the host owner has granted. The pinned native Skillstore install and upgrade use the same restricted SSH connection. The host owner approves and stages the candidate artifact **on the target host**. The key does not grant arbitrary shell access, package downloads, or file transfers. These rules also apply to future install, upgrade and configuration adapters. Review uncertain receipts before retrying.

### Install a package from the browser

The host owner first stages the pinned archive and grants installation to an unused destination on that host. Follow the [Workboard instructions](#workboard-package-install-over-enrolled-ssh) for Workboard or the [other native package instructions](#other-native-packages-over-enrolled-ssh) for Messaging, Harness, Forge, Model Router, Gateway, ACP and Agent Computer.

1. In **Software**, select the remote machine. Find the product and choose **Check SSH** for its installation. Check that the displayed machine and release match your intended target.
2. Choose **Review** for that installation. Read the exact destination before confirming. Record it in case the browser disconnects.
3. Confirm once. Look for the message that the binary and receipt were verified. Choose **Check SSH** again. A successful check reports **Installed binary matches its recorded receipt**.

If confirmation is interrupted, check the remote installation audit and verify the original destination before retrying. To run the installed version, follow the product’s setup guide and check its service separately. An existing running process may still use a different binary.

## Messaging: local native package installation (preview)

### Inspect the exact archive

For host owners preparing a native Messaging installation, Manager can inspect
the exact published v0.7.0 archive for the current Linux x86-64 or ARM64 host.
Download the matching archive from the [official release](https://github.com/soulsteads/soulsteads-agent-messaging/releases/tag/v0.7.0)
onto the target machine and run locally:

```sh
soulsteads-agent-manager inspect-messaging-artifact ./soulsteads-agent-messaging-v0.7.0-linux-x86_64.tar.gz
```

Use the ARM64 archive on ARM64. Manager verifies the exact file length and
SHA-256 against pinned release metadata. The preview reports verification but
does not unpack or execute anything. An archive can change after inspection;
the installation command verifies a fresh bounded copy before extracting the
single expected native executable.

### Install into an empty versioned destination

Choose an existing canonical absolute private directory owned by your normal
user account (0700), and explicitly confirm the reviewed release. The command
below assumes that you already created that parent and have reviewed the
release.

```sh
soulsteads-agent-manager install-messaging-artifact ./soulsteads-agent-messaging-v0.7.0-linux-x86_64.tar.gz "$HOME/messaging-install" --confirm-release v0.7.0
```

### Verify the result and understand the limits

Manager refuses root, unsupported hosts, glibc older than 2.39, and an existing
versioned destination. It stages the binary and its receipt privately, syncs
them, publishes them together without replacing any existing directory, then
reads the installed binary back and verifies the digest. The installed
executable is in `soulsteads-agent-messaging-v0.7.0/soulsteads-messaging`
under the chosen parent; `install-receipt.json` records its digest and exact
archive digest. If a response is lost after publication, inspect that receipt
and installed binary before retrying. This command never runs the installed
binary, touches your existing Messaging configuration, installs a user service,
or obtains any credentials. Runtime health and service activation remain
separate, unverified steps. This is not an upgrade path.

### Observe the selected local install in Manager

A host owner can enroll those exact paths in the private node policy using a
separate observation grant. Keep the archive outside the private installation
parent. For example, adapt these absolute paths to the local user's actual
directories:

```toml
[messaging_install_observation]
inspect = true
# Optional: separately permit an owner-confirmed local native install.
install = true
archive = "/home/owner/downloads/soulsteads-agent-messaging-v0.7.0-linux-x86_64.tar.gz"
root = "/home/owner/messaging-install"
```

From **Software**, select that local machine and click **Check local Messaging
install**. Manager shows whether the pinned archive verifies or the installed
binary matches its recorded receipt. A matching receipt is not independent
runtime or provenance verification. Existing installations without a matching
receipt remain unverified. The UI cannot supply or change the paths, or forward this operation over SSH.
With the optional `install = true` grant, choose **Review Messaging installation**,
review the pinned version and digest, then **Confirm Messaging installation**.
The owner session and exact machine policy, archive digest and private root identity
are bound to a one-use review expiring in five minutes. A new review replaces
the prior review for that owner and machine. Cancellation revokes its ticket.
Manager checks the grant and owner session again before publication; it rejects
stale reviews, expired tickets and existing destinations. It never starts
Messaging or creates a user service. If confirmation returns an uncertain
outcome, check the installation receipt before requesting another review.

Run the optional real-release fixture on qualified Linux using an ordinary
owner, the previously downloaded pinned Messaging archive, and Manager's
built executable. Set `MESSAGING_ARCHIVE` and `MANAGER_BIN`, then run
`node tests/messaging-install.cjs` (Playwright/Chromium required). Set
`MESSAGING_API_ONLY=1` to exercise the authenticated typed endpoints without
a browser.

This is a local native install milestone for [#33](https://github.com/soulsteads/soulsteads-agent-manager/issues/33),
not the complete managed setup. Native Workspace setup, configuration and
independent runtime readiness checks remain separate from this local installer.
The SSH switch described below uses a different, explicit host grant.

The additional prerequisite and archive details are local display hints; enrolled SSH Workboard requests retain the existing strict node reply and independently reviewed receipt/recovery flow. The hints do not grant an install or certify runtime readiness.

### Use the installed Messaging v0.7.0

After Software verifies the installed package, stay on the selected host. Read
`install-receipt.json` in the enrolled versioned installation directory and use
that receipt's absolute `install_directory`, not a binary found on PATH. Do
not rerun the main Messaging installer: it may download a different version or
start a service. The receipt matches a binary, not its configuration or health.

```bash
MESSAGING='/absolute/receipt/install_directory/soulsteads-messaging'
"$MESSAGING" --version
```

Expect `soulsteads-agent-messaging 0.7.0`; if it differs or is unavailable,
return to Software and check the receipt. Choose an already configured and
signed-in backend. v0.7.0 guided preparation supports Codex, Claude Code,
OpenCode, or Pi, not native Harness. With one of those backends installed, run
the receipt binary in a private owner terminal. Use a new canonical absolute
Workspace setup directory with an existing private parent, and an available
loopback port:

```bash
"$MESSAGING" workspace setup --prepare --directory "$HOME/my-workspace" --backend codex --port 8787
```

Use your actual backend and directory. This prepares the Workspace and the
locally generated key file without starting a listener. Save the key privately
as the command directs and remove the local plaintext key file after saving it. Do not
paste it into Manager. If the directory exists or preparation is interrupted,
inspect the local state before retrying; do not overwrite it or rotate the key
as a shortcut. For native Harness, use the explicit instructions below instead
of `workspace setup --backend soulsteads`, which is not available in v0.7.0.

Review the prepared manifest and validate it with the receipt binary. For the
guided example, the manifest is `my-workspace/workspace.json`; a manually
configured native Harness can use a separately chosen manifest path:

```bash
"$MESSAGING" --check-config --config "$HOME/my-workspace/workspace.json"
"$MESSAGING" --serve --config "$HOME/my-workspace/workspace.json"
```

Only run the second command after validation succeeds. It starts the selected
configuration in the owner terminal, not through Manager or systemd. The
[released Workspace guide](https://github.com/soulsteads/soulsteads-agent-messaging/blob/v0.7.0/docs/PRIVATE-WORKSPACE.md#run-on-this-computer-no-proxy)
explains private loopback sign-in and remote access separately. Verify the
configured Workspace URL, sign in there, and send a harmless first message.
Configuration validation alone does not prove authentication or a reply.

From Software choose **Plan Workspace registration** after completing setup.
It opens the existing registration planner for the selected local machine; enter
the actual existing policy path, an unused resource ID, and the configured
Workspace URL. The planner does not save a policy or grant a native check.
Review and apply the owner-operated registration as explained in the
[operator guide](operations.md#connect-native-applications). To optionally grant
an existing native configuration check, review the following fields for the
same exact Messaging resource on the owner host. Use the receipt's executable
and your own absolute manifest path; omit `unit`, `control`, and legacy
`messaging_web_health` for this foreground Workspace trial:

```toml
[[resource]]
id = "my-workspace"
kind = "messaging"
path = "/absolute/path/to/workspace.json"
cli = "/absolute/receipt/install_directory/soulsteads-messaging"
port = 8787
```

Validate the reviewed policy using `soulsteads-agent-manager check-policy MACHINE
/absolute/path/to/staged-policy.toml` before applying it. Only the owner grants
this check; the action API cannot accept an executable or configuration path from the
browser. In Manager, select the exact resource and confirm **Check**. A passed result
means the registered command exited zero at that time, not that the installed
package is independently bound to that resource or that Workspace is signed in.
If unconfirmed or failed, inspect the configuration privately instead of
retrying a service action. Open the registered Workspace in a new tab for the
separate sign-in and reply check.

### Use the installed Harness v0.2.0

Use the absolute executable from the separately reviewed Harness receipt:

```bash
HARNESS='/absolute/receipt/install_directory/soulsteads-harness'
"$HARNESS" --version
```

Expect `soulsteads-harness 0.2.0`. Follow the [tagged read-only Harness task](https://github.com/soulsteads/soulsteads-agent-harness/blob/v0.2.0/docs/START-HERE.md#run-a-read-only-task)
to prepare the owner-reviewed TOML configuration, private state directory,
owned workspace and model endpoint. Do not add tools or provider permissions
simply to make setup pass. The [explicit native ACP setup for Messaging v0.7.0](https://github.com/soulsteads/soulsteads-agent-messaging/blob/v0.7.0/docs/SETUP.md#soulsteads-native-harness-opt-in-acp)
uses the exact receipt Harness executable, its absolute configuration and state
paths, and the matching granted workspace. The v0.7.0 guided selector cannot
prepare this backend; configure this private manifest explicitly on the owner
host. Follow the [released Workspace setup and browser sign-in](https://github.com/soulsteads/soulsteads-agent-messaging/blob/v0.7.0/docs/PRIVATE-WORKSPACE.md#run-on-this-computer-no-proxy)
for private directory preparation and owner-only key issuance. Keep keys and
provider configuration with their owning applications, not in Manager. Use the
receipt Messaging executable for `--check-config` and `--serve` as above.

The combined Linux browser test uses both actual installed receipt binaries,
a controlled local model and read-only file grant, an owner-operated manifest,
and separate Workspace sign-in. This is not a managed setup adapter, model
provider qualification, or user-service installation.

## Other local native installs

The same owner-reviewed local install flow supports the following exact stable
Linux release archives (x86-64 or ARM64). These are pinned binary-only installs,
not package manager upgrades or runtime setup. Keep the full original verified
archive and its license notices; do not treat the installed executable alone
as an official redistribution bundle.

| Product | Verified release | Minimum glibc | Installed executable |
| --- | --- | --- | --- |
| Workboard | [v0.5.0](https://github.com/soulsteads/soulsteads-agent-workboard/releases/tag/v0.5.0) | 2.39 | `soulsteads-workboard` |
| Model Router | [v0.4.0](https://github.com/soulsteads/soulsteads-model-router/releases/tag/v0.4.0) | 2.34 | `soulsteads-router` |
| Harness | [v0.2.0](https://github.com/soulsteads/soulsteads-agent-harness/releases/tag/v0.2.0) | 2.39 | `soulsteads-harness` |
| Gateway | [v0.2.0](https://github.com/soulsteads/soulsteads-agent-gateway/releases/tag/v0.2.0) | 2.38 | `soulsteads-agent-gateway` |
| Forge | [v0.4.0](https://github.com/soulsteads/soulsteads-agent-forge/releases/tag/v0.4.0) | 2.39 | `soulsteads-forge` |
| Agent Computer | [v0.2.0](https://github.com/soulsteads/soulsteads-agent-computer/releases/tag/v0.2.0) | 2.39 | `agent-computer` |
| ACP | [v0.2.0](https://github.com/soulsteads/soulsteads-acp/releases/tag/v0.2.0) | 2.39 | `soulsteads-acp` |

On the selected local machine, download each correct official archive into a
separate staging directory. Review the release, then enroll the exact paths
under the product key in the owner-controlled private node policy. For instance:

```toml
[native_install.workboard]
inspect = true
install = true
archive = "/home/owner/downloads/soulsteads-agent-workboard-linux-x86_64.tar.gz"
root = "/home/owner/native-installs"
```

Use `router`, `harness`, `gateway`, `forge`, `computer` or `acp` for the other
product keys and their own official archives. The parent directory can be
shared; each product installs into a distinct fixed versioned child directory
and has its own receipt. Messaging retains its existing
`[messaging_install_observation]` enrollment for compatibility.
A review ticket is bound to its specific product as well as the owner and
machine; it cannot confirm another product. From the selected machine's
Software card, check, review and explicitly confirm each installation.
No product is configured or started by this operation. ACP installs its
network-enabled CLI only; Manager does not start a listener, spawn agents,
or configure network credentials.

When the staged archive is absent or rejected, Software links to the exact
catalog release and the local enrollment instructions, not to a generic
latest release that may be incompatible with the adapter. The observation
also distinguishes unsupported host or unverified glibc prerequisites,
missing or rejected archive, and unavailable private destination; the
expected archive is a pinned filename, not a browser-supplied path. After a confirmed
install or matching receipt it displays the package version and a separate
configuration/runtime checklist, with a setup guide for the matching release.
Registered units on the selected machine are explicitly separate observations;
their state does not prove they run the installed package. Follow the product's
setup guide and verify readiness before registering or starting a user service.

### Use the installed Model Router v0.4.0

The verified Manager installation contains a versioned binary and
`install-receipt.json`, not a configured Router or a PATH installation.
v0.4.0 requires an already running same-host model server that responds at
`/health` and supports OpenAI-compatible `/v1/models` and
`/v1/chat/completions`. Know its exact model ID and tested context limit.
Empty-catalog setup is not available in this release.

On the selected local host, read the receipt in the enrolled private root's
`soulsteads-model-router-v0.4.0` directory. Set `ROUTER` to the receipt's
absolute `install_directory` with `/soulsteads-router` appended. Substitute
your own path, upstream address, model ID and context limit before running:

```bash
ROUTER='/absolute/receipt/install_directory/soulsteads-router'
"$ROUTER" --version
```

Expect `soulsteads-router 0.4.0`. If this differs or the file is unavailable,
return to Software and check the matching receipt. Do not use a different
binary from PATH. [Review the v0.4.0 setup script](https://github.com/soulsteads/soulsteads-model-router/blob/v0.4.0/install.sh),
save it as `router-setup.sh`, then use Bash and Python 3 with your
absolute binary path. Use a new state directory with an existing parent:

```bash
bash router-setup.sh --binary "$ROUTER" --upstream http://127.0.0.1:8000/v1 \
  --model YOUR_MODEL_ID --context 8192 --state "$HOME/router-first-run"
```

Keep `--binary "$ROUTER"`: without it the script may find an unrelated
executable on PATH or download its fallback release, and that fallback is
not supported on ARM64. Do not pass `--download`. The script validates the
policy and verifies a local text completion, then runs in the foreground.
It prints the private client-key location, not the key. Ctrl-C stops the
Router; restart with the printed executable and policy. This is a client
quickstart, not operator sign-in or user-service registration. Do not
register a service until you have separately verified the intended policy
and runtime readiness.

The optional actual-release fixture exercises the typed Manager endpoints and
independent CLI version checks on a disposable Linux owner installation:
set `WORKBOARD_ARCHIVE`, `ROUTER_ARCHIVE`, `HARNESS_ARCHIVE` and `MANAGER_BIN`,
then `node tests/native-install.cjs`. Optionally supply `GATEWAY_ARCHIVE`,
`FORGE_ARCHIVE`, `COMPUTER_ARCHIVE` and `ACP_ARCHIVE`. Add `NATIVE_BROWSER=1`
to test Workboard and Model Router confirmation and receipt guidance through
actual Chromium with Playwright. Set `ROUTER_SETUP_SCRIPT` to the reviewed
v0.4.0 setup script to verify a local fixture completion with the receipt
binary absent from PATH.

The Workboard portion also invokes the **installed** v0.5.0 binary's own
`setup` against a disposable private database, opens its independent loopback
HTTP dashboard, rejects an invalid key, creates an authenticated issue, then
reopens the same issue with the original key after a foreground restart.
This proves the installed package is usable without a second download. It is
not a browser sign-in test or an automated Manager setup, service or restart
feature; setup and process lifecycle in this fixture are deliberately local
owner operations.

Stable Python products (Home and Skillstore) need a separate reviewed offline
environment adapter, self-upgrade of Manager needs a separate recovery-safe
workflow, and SDK source/library packages are not service installs. Follow
their official guides. Existing Skillstore native preview management remains
separate. New binary installations here do not create databases, manage
credentials, configure model endpoints, create services, or verify running
applications; full setup remains follow-up work.

## Workboard package install over enrolled SSH

The Manager console and the forced-command node helper must both support
`workboard_ssh_install`. First confirm the host has working SSH inventory and
strict host-key checking. For [Tailscale or Headscale](tailnet.md), join
the Manager host and select **Machines → Tailnet → Use for SSH** beside the
peer. Verify and pin its SSH host key independently. Enroll the remote host
on the network separately. Tailnet ACLs and the application grant still apply.

On the **SSH host**, stage the official Workboard v0.5.0 Linux archive for the
host's architecture and create an owner-only installation parent. Validate the
complete private policy with `soulsteads-agent-manager check-policy MACHINE
/absolute/path/to/staged-policy.toml` before the host owner activates it. Keep
the previous policy for rollback. Add this separate grant; the local
`[native_install.workboard]` grant does not authorize an SSH install.

```toml
[workboard_ssh_install]
inspect = true
install = true
archive = "/home/owner/staging/soulsteads-agent-workboard-linux-x86_64.tar.gz"
root = "/home/owner/native-installs"
```

Begin with `install = false` for observation only. Setting it to `true` grants
holders of the enrolled restricted helper key the ability to install that one
package to that unused versioned destination. It does not grant a shell, file
transfer, overwrite, or service control. Protect the key accordingly. The
console additionally requires an active owner session and a one-use review. For
a Vault-backed SSH host, the same approved, unlocked Vault session is required
to confirm.

In **Software**, select the SSH host, then **Check SSH Workboard install →
Review Workboard installation → Confirm Workboard installation**. Note the exact
destination shown in the review before confirming, in case the console closes.
The host
rechecks the pinned archive, policy, and reviewed destination before publishing
the executable and receipt. If the node's confirmation reply cannot be verified,
Manager reads back only the original review binding. If it cannot verify that
binding, the console shows the original destination, not the currently configured
one. If the console closes, use the directory you noted before confirming. Check
the receipt there directly on the SSH host before reviewing again. Current
status is not evidence for an earlier grant. No automatic install retry occurs. An installed
package is not a running Workboard: Manager does not configure it, create a
database, register or start a service, or expose it on the network.

For the isolated acceptance test, set `WORKBOARD_ARCHIVE` to the reviewed
official archive and run [the SSH fleet fixture](../tests/ssh_fleet.py). Add
`WORKBOARD_BROWSER_NODE`, `NODE_PATH`, and `CHROMIUM_BIN` to exercise the UI
against the real helper using Playwright. The fixture qualifies package install
over restricted OpenSSH on loopback, not cross-host tailnet reachability.

### Stable Python package qualification (not a Manager install)

The offline release fixture qualifies published [Home v0.4.0](https://github.com/soulsteads/soulsteads-agent-home/releases/tag/v0.4.0) (base wheel) and [Skillstore v0.3.0](https://github.com/soulsteads/soulsteads-agent-skillstore/releases/tag/v0.3.0) (stable Python archive). Download these exact files from their releases, then run as an ordinary Linux x86-64 user with CPython 3.12:

```sh
python3.12 tests/stable-python-release.py \
  --home-wheel ./soulsteads-0.4.0-py3-none-any.whl \
  --skillstore-archive ./soulsteads-agent-skillstore-0.3.0-linux-amd64.tar.gz
```

The fixture verifies exact release lengths and SHA-256 digests, extracts only
the two pinned Skillstore and PyYAML 6.0.3 wheel members, and installs both
products in separate disposable environments with an empty temporary home,
hash-required offline pip and no dependency resolution. It verifies
distribution versions, compiled PyYAML, and both released CLI help entrypoints.
Home's optional Hermes, settings and Vault extras are not installed.

Both pip-generated console scripts embed the original environment path and
stop working after a stage-to-final directory rename. Invoking the relocated
environment's Python with the isolated fixed CLI entrypoint still works in
this fixture. This is not a Manager launcher or a general relocation guarantee.

For [#33](https://github.com/soulsteads/soulsteads-agent-manager/issues/33),
a future browser-confirmed adapter must bind a specific host-approved
CPython executable and platform/version to the review, pin every mandatory
dependency wheel, publish a working final launcher and environment without
overwriting an existing installation, and recheck the private destination
and interpreter before publication. It must retain a receipt for the entire
environment and use cleanup that cannot delete an unrelated path.
Do not run the bundled shell installer merely because its archive verifies.
Manager installation is not demonstrated by this fixture; ARM64, macOS,
remote installation, optional extras and product setup/readiness remain
unverified. No providers, credentials or services are configured or started.


## Approach for managed upgrades

> **Future design:** this section describes a proposed general upgrade workflow, not automatic upgrades available today.

Add a product-specific adapter only after its fresh install, upgrade and recovery can be demonstrated on a disposable host. Manager should remain optional: products retain their own installers, services, credentials, UI, and data.

1. **Define a release and host contract.** Use exact release/OS/architecture and asset digests obtained through an approved catalog or host-local staging. Derive platform on the target and validate its prerequisites. Never let the browser supply shell commands, download URLs, or executable paths.
2. **Bind the preview to host state.** Show the current version if reliably known, proposed version, exact target, configuration or data changes, service state, and backup requirements. Decline unsupported package ownership, ambiguous targets, busy services, or stale previews. Phase one does not upgrade in place while the app is running.
3. **Apply and verify.** Use explicit per-product grants and one-use receipts. Stage and validate before replacing anything. Report binary verification, service state, and app readiness independently. On a lost response, read back the exact ticket rather than repeating the mutation.
4. **Define rollback honestly.** Restoring a binary is not restoring its data. If a schema changed, require the product’s verified restore path. Preserve previous artifacts and do not silently overwrite production state or restart services.

Workboard is the proposed first general adapter: qualify a staged Linux archive on a stopped explicitly enrolled service, preserve the SQLite registry and config, prove a fresh install and a version transition, and exercise restore on an isolated database before supporting real machines. Treat Python-backed release environments and package-manager installs as separate adapters. Agent Manager’s own upgrade needs a separate local path so it can’t strand the console during a remote operation.

## Verify the web-to-host path

The [software SSH browser fixture](../tests/software-vault.sh) exercises Manager’s web UI against a disposable OpenSSH daemon and a forced-command node helper. Set `MANAGER_BIN`, `SKILLSTORE_ARTIFACT`, `NODE_PATH` and `CHROMIUM_BIN` to absolute paths, then run `bash tests/software-vault.sh` as a regular Linux user with Bubblewrap, OpenSSH, Python and a reviewed native Skillstore bundle. Use the standalone binary from the bundle, not a Python launcher. The fixture generates disposable keys, registers nine product kinds, checks one exact resource, and verifies the installed executable, registry, inactive unit definition, and receipt. It never uses a real host, running user service manager, external account, or production credential.

The optional `ordinary` mode exercises the same web operations through a configured SSH alias. Use `unix-unavailable` only on a runner that blocks Unix-domain sockets: the ordinary SSH alias must work but Manager must refuse to fall back to it for a Vault-authenticated target. That mode verifies the failed-closed behavior, not a successful Vault connection.

| Product coverage | What this fixture establishes |
| --- | --- |
| Nine enrolled product kinds | A selected remote machine reports each enrolled kind and the browser opens the exact resource. Synthetic registrations do not prove the products run. |
| Agent Home | The browser sends a native-check request for the reviewed resource. A fixture checks the fixed arguments; it is not the real Agent Home verifier. |
| Skillstore | Preview, confirm, and read back a fresh installation with the staged native artifact. Stable Python installation and in-place upgrades are outside this fixture. |
| Any product | Upgrade, configuration changes, service actions, and runtime health require product-specific tests. |

## Other native packages over enrolled SSH

Manager can review and install its fixed, pinned Linux native releases for Messaging, Model Router, Harness, Gateway, Forge, Computer and ACP on an enrolled SSH host. Workboard keeps its [existing SSH grant](#workboard-package-install-over-enrolled-ssh). Both the console and the forced-command helper must be upgraded to a build that supports `remote_install`; older helpers fail the check without installing anything. This uses the existing pinned SSH host and restricted helper channel. It does not use a remote shell, download arbitrary URLs, transfer a private key, configure an application, or start a service.

The host owner keeps authority over the product, archive and unused installation parent. On that host, create private staging and install directories. The catalog prints the exact official URLs, lengths and SHA-256 pins for both supported architectures:

```sh
soulsteads-agent-manager remote-install-catalog messaging
# Download the appropriate catalog asset to a private file on this host.
soulsteads-agent-manager stage-native-artifact messaging /absolute/download/soulsteads-agent-messaging-v0.7.0-linux-x86_64.tar.gz /absolute/private/staging
```

`stage-native-artifact` checks the host architecture, exact filename, length and compiled-in digest before publishing an exclusive private copy. It refuses to replace an existing staged file. Compare its printed release and path with the catalog; keep the source if a check fails. The command does not install or activate the product. For another product, choose its exact catalog name and asset. Obtain releases through the printed official URL, not a checksum or URL supplied by the console browser.

Add a separate entry to a private staging copy of the **remote host's** existing node policy, preserving all other grants. For Messaging, replace both paths with the verified staged copy and an existing canonical owner-only install parent:

```toml
[remote_install.messaging]
inspect = true
install = false
archive = "/absolute/private/staging/soulsteads-agent-messaging-v0.7.0-linux-x86_64.tar.gz"
root = "/absolute/private/installs"
```

Run `soulsteads-agent-manager check-policy MACHINE /absolute/staged-node.toml` on that host. The owner reviews and activates that policy using the existing restricted helper setup. `install = false` allows observation only. Change it to `true` only after explicitly authorizing installation of that product, then validate and activate the revised policy. Other supported table names are `router`, `harness`, `gateway`, `forge`, `computer` and `acp`; local `[native_install.*]` and Messaging observation grants do not authorize remote installs.

In Manager **Software**, select the SSH machine, check the product, review its release, digest and exact destination, and confirm. A Vault-backed host also requires its approved, unlocked Vault session. A review expires in five minutes and confirmation is consumed once. The helper rechecks the active policy, pinned bytes and destination immediately before publishing. Unknown outcomes are not automatically retried: inspect the original reviewed directory and its receipt on the host. Refreshing status describes the current grant and cannot establish what happened to a previous review.

For a host using an existing restricted SSH alias, the console-side CLI provides the same sequence:

```sh
soulsteads-agent-manager remote-install "$state" MACHINE messaging status
soulsteads-agent-manager remote-install "$state" MACHINE messaging preview
soulsteads-agent-manager remote-install "$state" MACHINE messaging confirm REVIEW_REVISION --confirm-release v0.7.0
soulsteads-agent-manager remote-install "$state" MACHINE messaging reconcile REVIEW_REVISION
soulsteads-agent-manager remote-install-audit "$state"
```

Use the exact revision printed by the preview and save the displayed destination. The CLI cannot unlock or impersonate a Vault-backed SSH session; use the browser for those hosts. Confirmations are recorded before dispatch in the Manager's private, bounded remote installation audit, with a final outcome where available. Open **Software → Remote installation audit** or use the CLI command above. The verified host `install-receipt.json` records the exact artifact and installed binary. The audit does not record credentials. If the audit cannot be written or is full, new remote confirmations are refused; preserve and rotate it only as the state owner after pending operations finish.

Installation creates a new versioned directory and receipt without replacing a prior installation or changing a running service. [Messaging activation](#activate-a-staged-messaging-version-over-ssh) requires its own host grant. For other products, the host owner reviews the previous service or launcher configuration and follows the product's recovery instructions. Do not delete or overwrite the reviewed destination while an outcome is uncertain. Removing an unused installation and changing service policy remain host-owner actions.

For a previous Messaging executable on Linux x86-64, the host owner can check
the supported historical v0.6.0 or current v0.7.0 executable against a fixed
release pin before planning a switch:

```sh
soulsteads-agent-manager verify-messaging-candidate v0.6.0 /absolute/path/to/soulsteads-messaging
```

This read-only check identifies the executable bytes at the time of the check;
it does not enroll the path, authorize a switch, verify a service, or check
runtime health. For another version or platform without a reviewed pin, retain
the existing installation and use the product's own verified recovery process.
An executable's reported version alone does not establish its identity.

The restricted OpenSSH acceptance fixture uses a disposable loopback server and the exact pinned Messaging v0.7.0 and Workboard v0.5.0 x86-64 archives. It verifies CLI and browser review, host staging, refusals, audit, receipt readback and a Vault-backed SSH binding without a user service. Other product artifacts, ARM64 and a cross-host network need their own environment-specific qualification. No automatic rollback or runtime health assertion is made by package installation.

### Activate a staged Messaging version over SSH

This separate adapter can switch between the pinned Messaging v0.6.0 and
v0.7.0 executables on Linux x86-64. Staging a package does not grant this
action. The host owner must independently authorize one private installation
root and one exact systemd user service. Manager has no general remote shell.

On the host, keep both pinned binaries in owner-only `0700` directories named
`soulsteads-agent-messaging-v0.6.0` and `soulsteads-agent-messaging-v0.7.0`
under one existing canonical owner-only `0700` root. The binaries must each
be owner-only `0700` regular files named `soulsteads-messaging`. Use
`verify-messaging-candidate` above to check each version; a previous binary
without a supported pin cannot be enrolled by its self-reported version.
The root and its ancestors must be physical paths without spaces.

The existing user service must be `Type=simple` and its loaded `ExecStart`
must directly name `<root>/messaging-current`. The host owner creates that
stable symlink to the currently selected version as a relative path, for
example:

```sh
messaging_root=/absolute/private/installs
ln -s soulsteads-agent-messaging-v0.6.0/soulsteads-messaging "$messaging_root/messaging-current"
```

The command refuses to replace an existing binding. The host owner reviews
the service's other arguments and configuration, loads the service definition
and stops the exact service before requesting a review. Manager does not
create or edit that service. Prepare the separately reviewable policy entry on
the host, replacing the example paths and unit with the actual values:

```sh
soulsteads-agent-manager messaging-activation-plan /absolute/private/installs messaging.service
# Add the printed entry to a private copy of the remote node policy.
soulsteads-agent-manager check-policy MACHINE /absolute/staged-node.toml
```

The entry's `activate = true` grants switching this product and starting that
specific service. It does not grant installation, configuration editing,
other units or arbitrary commands. Review and activate the revised host policy
using the existing restricted-helper procedure. Both the console and helper
must support this adapter. A Vault-backed connection also needs the approved,
unlocked Vault session.

In **Software**, select the SSH machine and open **Activate or return to a
Messaging version**. Check the selected version and service state, review the
other version, then confirm the displayed machine, prior version, target and
unit. The review expires in five minutes. The helper rechecks both pinned
binaries, the direct loaded service and stopped state before exchanging the
binding and starting that service. It checks once that the active MainPID maps
to the selected binary; this does not establish application readiness. Product
data and schemas are not rolled back. Follow Messaging's own backup and restore
instructions before switching if its data may have changed.

For an existing SSH alias, the console-side CLI uses the same review and
confirmation. Replace `REVISION` with the exact revision printed by preview:

```sh
soulsteads-agent-manager messaging-activation "$state" MACHINE status
soulsteads-agent-manager messaging-activation "$state" MACHINE preview v0.7.0
soulsteads-agent-manager messaging-activation "$state" MACHINE confirm v0.7.0 REVISION --confirm-release v0.7.0
soulsteads-agent-manager messaging-activation-audit "$state"
```

To return to v0.6.0, stop the same service, review `v0.6.0` and confirm that
version. A failed start or lost connection can leave the binding changed and
the service stopped or running. The result is **unconfirmed**; never repeat it
automatically. Reconnect using the pinned host, check **Messaging activation
audit**, and inspect the host's binding and exact service before deciding on a
new review. Status shows the selected binding and service state, not proof of
the outcome of a particular attempt or application health. Confirmations are
recorded before dispatch in Manager's private bounded audit and consumed once
in a private host history. If either history cannot be written or is full,
new confirmations are refused; the owner must preserve and manage it only
after resolving pending attempts. Each exchange also retains a uniquely named
private `.messaging-activation-*` symlink for owner inspection. Once pending
attempts are resolved, the host owner may inspect and remove those links.

`tests/messaging-activation.py` uses disposable loopback SSH accounts and the
two pinned x86-64 binaries. Its explicit `activation-fixture` build selects a
compile-time simulated service manager and starts disposable real Messaging
processes. That fixture tests the protocol and recovery, not actual systemd
integration. Set `MANAGER_BIN` to the debug binary under the selected
`CARGO_TARGET_DIR`, `MESSAGING_OLD_ARCHIVE` and `MESSAGING_ARCHIVE` to the
pinned v0.6.0 and v0.7.0 archives, and `TMPDIR` to a private directory. Set
`CHROMIUM` and `NODE_PATH` to also run the mobile and desktop browser checks.
The fixture rebuilds that debug binary with its test-only feature; rebuild
without the feature before using it normally. The fixture refuses to run if
the binary does not identify its own compile-time shim. Normal builds always
use `/usr/bin/systemctl`.

### Recover an unconfirmed SSH installation

A native package is installed into a new, versioned directory; this does not replace an older version, migrate its data, change a service, or activate the new binary. Follow the product's own upgrade and backup instructions to switch versions on the host.

If a confirmation loses its SSH connection or the result is unconfirmed, do not repeat it automatically. Reconnect using the enrolled, pinned host identity and open **Software → Remote installation audit**. Use **Check reviewed receipt** for the recorded attempt. A matching receipt verifies only that reviewed binary and destination; it does not verify service or application health. If the receipt cannot be verified, inspect the reviewed destination on the owner host before deciding whether to make a fresh review. The CLI offers `remote-install-audit ROOT` and `remote-install ROOT NODE PRODUCT reconcile REVISION` for the same read-only check.

The optional `tests/remote-recovery.py` integration fixture uses an isolated loopback OpenSSH server and disposable keys. Set `MANAGER_BIN`, `MESSAGING_ARCHIVE`, `MESSAGING_OLD_ARCHIVE`, `WORKBOARD_ARCHIVE`, `NODE_PATH`, `CHROMIUM`, and a private `TMPDIR`; use `CHROMIUM_NO_SANDBOX=1` only if the test environment requires it. The fixture verifies official archive pins, installs into temporary versioned directories, and tests host-key refusal and interrupted confirmations without touching a user service.

### Recheck the published Skillstore installer fixture

On Linux x86-64 with glibc 2.39 or newer, run `bash tests/pinned-skillstore.sh`
as a regular user. This requires Rust, curl, tar, sha256sum, jq and Bubblewrap
with unprivileged user namespaces. The script verifies the published
`rust-v0.2.0-beta.1` archive, then runs the ignored Manager test in a private
filesystem and network namespace. The test independently checks the executable
digest before exercising concurrent confirmations, receipt readback and unit
replacement detection. These test pins do not change the owner’s install policy.
