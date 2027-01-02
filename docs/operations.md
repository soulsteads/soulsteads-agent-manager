# Agent Manager operator guide

[Overview](../README.md) · [Install as a service](service.md) · [Start the console](#start-the-web-console) · [Hermes](#hermes-across-machines) · [Services](#service-status-and-control) · [Remote machines](#additional-machines) · [Node policy](#node-helper) · [Recovery](recovery.md) · [Development](#development-checks)

The agent inventory brings independent machines into one console. Stopping Manager does not stop agents, own their sessions, change routing or replace their native tools.

Use **Setup** for guided registration, new Homes, Hermes or OpenClaw import, backup, recovery and moves. [Read the onboarding and recovery guide](recovery.md) before moving data. Setup generates local operator instructions; the browser cannot read or transfer your agent files.

## Find the right section

| I need to… | Go to |
| --- | --- |
| Start a local console manually | [Start the web console](#start-the-web-console) |
| Validate changes offline | [Check changes before restarting](#check-changes-before-restarting) |
| Enroll profiles | [Hermes](#hermes-across-machines), [OpenClaw](#openclaw-and-shared-components) |
| Observe or control services and installs | [Services](#service-status-and-control), [Skillstore install](#install-and-manage-skillstore), [managed software](managed-software.md) |
| Open a registered Messaging Workspace | [Connect native applications](#connect-native-applications) |
| Inspect storage or attach other machines | [Filesystem capacity](#observe-filesystem-capacity), [additional machines](#additional-machines) |
| Configure the node helper | [Node helper](#node-helper) |
| Verify changes in a test checkout | [Development checks](#development-checks) |

## Start the web console

To run Manager as a user service, use the [installer](service.md) instead of the manual setup below. If you [installed with Homebrew](service.md#homebrew-macos-and-linux), skip the build and replace the `manager` assignment below with `brew_prefix="$(brew --prefix soulsteads/manager/soulsteads-agent-manager)" && manager="$brew_prefix/bin/soulsteads-agent-manager"`. Confirm the path before proceeding.

From a trusted checkout on Linux or macOS, build with stable Rust (1.89 or later), a C compiler and `./build.sh`. The default is a locked incremental release build; it reuses Cargo caches and does not install or start anything. With the default target directory, the binary is at `target/release/soulsteads-agent-manager`. To copy it to an explicit directory, use `./build.sh --install-dir "$HOME/.soulsteads/bin"` (requires Python 3), which refuses to replace a different existing file. Use `./build.sh --help` for options. The UI is embedded in the binary. The manual setup uses OpenSSL to generate the sign-in key. Use OpenSSH for remote hosts. Service observations and controls require Linux nodes with systemd user services. On macOS nodes, use path, CLI and TCP observations and omit `unit` and `control`.

The [shared build helper](https://github.com/soulsteads/soulsteads-platform/tree/cc6410ff3541) is a separately pinned source snapshot (manifest SHA-256 `3acb9dde0773…`). Verify its committed files with `(cd vendor && shasum -a 256 -c soulsteads-build.sha256)`. No Platform submodule fetch is needed for this build entrypoint; the existing runtime Platform pin remains unchanged.

Manager is single-operator software. Starting in the checkout, set `manager` to the absolute path of the binary you built before changing directories. Create a new private directory outside your checkouts; do not reuse an existing state directory. Stop if any step fails.

```sh
manager="$PWD/target/release/soulsteads-agent-manager"
umask 077
cd "$HOME" && mkdir -m 700 manager-state && openssl rand -hex 32 > manager-state/key
```

Put the [node policy](#node-helper) in `manager-state/node.toml`, adjusting paths to your installation. Its `id` must match the machine ID (`east` for this manual setup, `local` for the installer), not the group. In `manager-state/fleet.toml`, replace the absolute path. The optional `[[app]]` block illustrates a separately configured Private Workspace on loopback; replace the example URL with the browser-reachable URL of your own Workspace, or omit the block if you do not operate it:

```toml
[[machine]]
id = "east"
group = "studio"
local = "/absolute/path/to/manager-state/node.toml"

[[app]]
node = "east"
resource = "chat"
name = "Agent Workspace"
url = "http://127.0.0.1:8787/"
embed = false
```

From the same shell, check the configuration and start the console only if the check succeeds:

```sh
"$manager" check-inventory manager-state --port 7810 &&
  "$manager" serve manager-state --port 7810
```

Open the printed loopback URL and choose **Create an owner account**, or run
`"$manager" account-setup "$HOME/manager-state"` from a private terminal.
Follow [first sign-in](service.md#first-sign-in) to choose or generate a
password. Older key-only builds use the private key file. For trusted API
clients, revoke the host key by stopping Manager, replacing the file, and
restarting. Do not post the key or password to chat.

Do not expose the listener directly; for a remote browser use a private SSH tunnel with the same loopback port at both ends. Only trust apps you operate. Keep all settings and `activity.db` private; restart to load new settings.

### Read the dashboard

Start in **Overview** and select a group or machine. Machine coverage counts include every selected machine. Observed resource counts also follow search and product filters. Choose **Need attention** to see unavailable machines and resources with a unit, path or TCP finding. Each affected resource counts once in that queue. The individual finding counts can overlap. Use **Inspect machine** for an unavailable machine or **Inspect resource** for a reported resource. The results are paginated, including in the runtime, agent and service views.

An unavailable machine has unknown resource and unit states. Inventory, application bindings and Activity can fail independently. Refresh to recheck the affected source. An observation more than one minute old cannot authorize a service action from the console. A reported file describes presence and a TCP result describes connectivity. Verify application readiness in the owning application.

Open **Software** to find the official release and install guide for each released Soulsteads product, filter registered resources by machine or group, and open the existing service controls. The bundled release snapshot is not an installed version or a live upgrade check. Unregistered software is not detected. Manager does not run external install scripts. The Skillstore card opens the existing pinned native Linux install flow; an owner must enroll the target and stage the reviewed artifact first. See [the managed software plan](managed-software.md) for what is still manual.

### Review actions and receipts

**Before a restart**, review the registered agent links and current application bindings. These are not a list of active jobs or proof that all users are accounted for. **After a restart**, the console separates the systemd action result, fresh inventory for the exact unit, and the optional [legacy Messaging web check](#node-helper) for v0.7.0. The follow-up is a one-time snapshot, not ongoing monitoring. If that legacy check did not respond, refresh inventory to check again rather than retrying the restart. It is not a Private Workspace sign-in or readiness check. Open the owning application to verify the original session or run a private test; Manager does not send a test message.

**Activity** searches and filters the latest 200 receipts by outcome. Older receipts are retained in the database. Each request has a unique ticket. A node accepts one pending request at a time and Manager does not automatically retry it. An **Unknown** receipt has an unresolved effect and may reflect an interrupted Manager process. Open the receipt, inspect the current target and check the owning application before a retry. **Verified** establishes the observed unit state. Resume or verify the exact job through its native application.

### Check changes before restarting

Run `check-inventory` on the console machine with the intended port. For the installer defaults:

```sh
state="$HOME/.soulsteads/manager"
"$HOME/.soulsteads/bin/soulsteads-agent-manager" check-inventory "$state" --port 7810
```

This offline check reads the private directory and key, `fleet.toml`, and each local node policy. It checks machine IDs, resource grants, application origins and local app-to-resource references. Fix any errors before restarting. Unlike the running console, which can keep showing an app while a node is unavailable, this check requires every local policy and referenced resource to be defined.

The command does not bind a port, create an activity database, run native checks or probe resources. It counts SSH nodes separately: **their policies, app targets, SSH settings and reachability are not checked**. Verify those machines with the [restricted inventory request](#additional-machines). A successful check does not establish service health.

<a id="first-fleet-hermes-across-machines"></a>

### Hermes across machines

Open **Hermes** and select a machine. Use **Install or update Hermes on this machine** for the host-owner checklist, including when the profile has not been enrolled yet. Manager does not run upstream installers, provision runtime dependencies, or dispatch shell commands over the Vault key. See [Hermes installation and rollout](hermes-install.md).

Manager automatically asks that machine's existing helper to report eligible profiles from approved Hermes roots. A machine with no approved roots shows **Enable discovery on this machine**. You can use **Add profile manually** even when discovery is off.

#### Authorize discovery

On the machine that owns Hermes, append an approved parent root to the existing helper policy. For an SSH machine, change the policy on the remote machine that the existing pinned SSH alias and forced helper command already reach. Give that account read access only to the roots it should report. A new console can still read ordinary inventory from older helpers. Install a discovery-capable helper before adding the new policy keys. No additional SSH access, gateway control, or profile startup is needed.

```toml
[[hermes_root]]
id = "user"
path = "/srv/hermes"
```

Choose an ID unique within that machine and keep it stable. Set an absolute physical parent directory for each root. The helper checks up to four nonoverlapping roots, each with up to 128 profiles. It admits a regular `config.yaml` marker for default or a canonical direct child of `profiles/`. Symlinked roots and other ambiguous bindings require manual review. The selected-machine catalog returns profile IDs and optional names from bounded `profile.yaml` metadata. It does not read `config.yaml` contents, environment, credentials, aliases or sessions. The catalog does not include profile paths. **Review policy addition** requests the path for that exact candidate and prints an observation-only snippet.

#### Review and register a discovered profile

For discovered entries, choose the profile and verify the machine ID, root ID and canonical profile ID before reviewing the policy addition. Reopening the review asks the owning helper to recheck the candidate. For manual entries, enter the existing policy filename, exact profile home, unused resource ID and optional logical ID. The manual path and form values stay in the browser. Manager checks the selected machine's helper before enabling an optional display name. The name overrides the presentation name and does not change grouping, controls or identity. For a registered profile outside approved roots, Manager uses its explicit label or resource ID without reading the profile's metadata.

On the owner machine, make a private staging copy of the existing policy. Append just the reviewed resource to that copy and keep the machine ID, other resources, and bindings. With an updated helper, run `soulsteads-agent-manager check-policy MACHINE /absolute/path/to/node.toml.staged`. If the helper cannot be confirmed, the compatible snippet omits the display name and gives the exact command to send a read-only inventory request to the active helper binary against the staged file. Confirm the inventory includes the new resource ID. Neither check starts a service. After validation, wait for pending actions, preserve a backup, and install the staged policy at the existing path with its original ownership and permissions.

**Refresh** and verify the selected machine, discovered canonical profile ID and registered resource ID. The helper reads its policy for each request, so policy edits do not require a restart. Duplicate names are disambiguated by canonical ID and machine. A presentation rename keeps its registration. A renamed canonical directory remains a new candidate while the old registered path can report missing. Review the two entries and their bindings before changing a registration. [SSH configuration](#additional-machines)

#### Command-line planner

Start read-only. On each approved machine, run the planner as the account that owns Hermes. Use a trusted, stable directory and the machine ID from `fleet.toml` (`east` here, `local` for an installer-created node). Pass the absolute, physical **parent Hermes home**, not a named profile's home. Set `manager` to the absolute path of the installed binary on that machine. Run the first command to review the profiles. Use the second only for a Linux gateway whose routing you have confirmed.

```sh
umask 077
"$manager" hermes-plan east "$HOME/.hermes"
"$manager" hermes-plan east "$HOME/.hermes" --gateway hermes-gateway.service --linked default --linked design
```

These commands print a local TOML draft, not a registration. Protect the output: it contains local paths and profile names. The planner checks for regular `config.yaml` markers in the root and non-hidden direct `profiles/NAME` directories. It reads no config contents, credentials or sessions. Symlinks, duplicate directory aliases and unsupported names require manual review. Generated logical IDs use `machine.profile` (64 characters total, no dots in profile names). Check for collisions and remove entries outside the desired scope before using the draft as your [node policy](#node-helper). Do not overwrite existing policies. No CLI or service control grants are generated.

`--linked` records your assertion; it does not inspect or change routes. The planner accepts one gateway with up to 32 links. For independent services, declare each additional unit manually with its own verified agent IDs. Never start a second gateway for a profile already served by a shared gateway.

Register the local machine or [connect additional machines](#additional-machines). Open **Hermes** to compare profiles and services by host. Only services with `kind = "hermes"` can link to profiles; `hermes-plan` uses this kind for Hermes gateways. A profile and unit on the same resource are linked directly. A separate Hermes unit must be on the same machine and explicitly list one of the profile's logical IDs in `agents`. If the profile has no `agents`, use its resource ID. Matching a service name or ID alone does not establish a link, even if **Agents** groups those resources together. Generic **Gateway** entries (`kind = "gateway"`) remain visible in **Services** and are not evidence that a Hermes process is serving a profile.

An unlinked profile is not necessarily stopped. A running gateway is not evidence of an active session, provider availability or working message delivery. **Refresh** samples the registered resources. Rerun the planner locally and review changes when adding profiles.

#### Inspect a registered profile or service

Use **Inspect resource** from a registered Hermes profile to see its exact observation and same-machine linked services together. If several units link to one profile, choose an exact unit only after verifying its role. A profile with no registered link has unknown service state. A missing configuration marker does not prove that its linked service stopped.

The inspector exposes only actions currently advertised for the exact unit. Before confirming Start, Stop or Restart, review every matching registered profile and the declared IDs for which Manager has no profile. The confirmation shows profile display names when the owning helper can resolve them and always identifies the current resource IDs. It does not establish every affected user or active job. For an unknown result, inspect the current target and the owning application through the Activity receipt before retrying. Continue to use offline staging on the owner machine for changes to policy or service association.

#### Change a profile registration

In the profile inspector, open **Prepare registration change** to stage an explicit display-name change, clear the override, or remove one observation. Clearing an override restores the discovered name where available, otherwise Manager uses the resource ID. Removing a Manager observation leaves Hermes files and existing service grants in place. Review any application bindings to that exact resource before removal. Combined profile-and-service, check or port registrations require manual policy review.

The Hermes registration staging command currently requires a remaining resource. Register another observation before removing the last Hermes observation through that command, or review an empty policy separately. For names beginning with a hyphen, use the joined form, for example `--display-name='- Reviewed profile'`. A same-profile refresh preserves the draft while the binding warning updates.

Run the shown commands in an authorized terminal on the owner machine, including for a node registered through SSH. The operator provides the existing private policy path and a new staging path in an owner-only directory. `inspect-hermes-registration` verifies scope and prints the source hash. `stage-hermes-registration` verifies that hash, validates the complete proposed policy, and creates only the new staging file. The active file is opened read-only. Standard `[[resource]]` tables are supported. The older helper path remains compatible when the staged policy does not use newer fields. Validate with the actual helper before activating on an older node.

Review the exact diff locally. If a removal targets an observation with an application binding, coordinate removal or rebinding in the console configuration before installing the staged policy. The staging command does not change application bindings. After pending actions finish, confirm the active file still has the expected hash and retain a private backup. Only the owner installs the staged policy at the existing path, with its original ownership and permissions. Refresh Manager to confirm the resource, display name and unaffected companion registrations. Do not apply an obsolete stage if the policy changes between inspection and activation. Inline comments outside edited values are preserved. Removals that would cut comments inside a multiline assignment require manual review.

#### Launch choices

**Setup → Review launch choices** explains owner-operated paths. An exact Hermes, Agent Home or Messaging resource also shows **Launch choices** in **Inspect resource**. Manager does not start a process, change a policy, choose an account or migrate a session.

- **Native terminal.** Run the native client in the owner terminal on the selected machine. When a registered Hermes observation maps to a single discovered profile, use the canonical profile ID and substitute the approved root's actual path in the printed command. Run the separate `profile` check and verify its returned native path before running `chat`. For a manual registration or unavailable match, identify the root and profile with the owner's native `hermes profile list`. For Codex, OpenCode and Pi, `soulsteads run-native CLIENT` retains each client's native project, account and session behavior. [Agent Home native runtime guide](https://github.com/soulsteads/soulsteads-agent-home/blob/c16b969d5028/docs/runtimes.md#direct-launch-and-refresh)
- **Direct chat.** Open an application explicitly bound to a reported Messaging resource. Sign in on that application's origin and select its configured agent there. Refresh keeps the current resource's launch choices open and checks the application binding again. Unconfirmed links are hidden until the check succeeds. A shared logical ID or an application link on a Hermes or Home resource does not identify the Messaging session. If you need an existing conversation, use the Messaging bookmark from that conversation. [Workspace guide for the v0.7.0 stable release](https://github.com/soulsteads/soulsteads-agent-messaging/blob/v0.7.0/docs/PRIVATE-WORKSPACE.md) · [Workspace guide for v0.8.0 prerelease](https://github.com/soulsteads/soulsteads-agent-messaging/blob/v0.8.0/docs/PRIVATE-WORKSPACE.md)
- **Home-managed profile.** In the owner terminal select an existing Home and preview `soulsteads run "$home" --dry-run` with its actual selector. A Hermes-to-Codex launch is a separate `run-hermes` review on Linux with an explicitly selected source, workspace, approved Codex account and model. It starts a fresh native Codex session and leaves Hermes data in place. [Reviewed Hermes launch](https://github.com/soulsteads/soulsteads-agent-home/blob/c16b969d5028/docs/hermes-import.md#keep-one-link-active-in-your-terminal)

### OpenClaw and shared components

In **Setup → Register a machine or component**, select **Existing machine** for an installer-created node. Use its machine ID (`local` by default) and the absolute path to its `node.toml`. Select **OpenClaw** and enter the state directory containing `openclaw.json`, not the workspace used for import. For example, after outstanding actions finish, append a reviewed resource like this to the existing policy:

```toml
[[resource]]
id = "atlas-state"
kind = "openclaw"
path = "/srv/agents/atlas-state"
agents = ["atlas"]
```

Keep the original machine ID and console probe. [Check the configuration](#check-changes-before-restarting) and refresh. In **OpenClaw**, inspect the state root on its machine. Only a unit on that entry or a same-machine `openclaw` service explicitly assigned to one of its logical IDs counts as linked. A generic gateway, matching name or service on another machine does not. A missing marker differs from an offline machine, where status is unknown.

#### Link shared components

To see an agent’s dependencies, assign the same logical ID to its Home, Messaging, Model Router, Workboard, Skillstore and gateway entries wherever they run. For shared services, list all affected IDs on one entry. **Agents → Inspect agent** shows exact, case-sensitive ID matches across reporting machines. A Home, Hermes or OpenClaw entry without `agents` defaults to its own ID. **Back to agents** and browser Back restore the previous list and filters in the current browser session. After reload and sign-in, the URL restores the tab and selected standard product, finding, service state or outcome. Machine names, group names, agent IDs, search text and tickets stay out of the URL. Groupings describe the operator's registrations.

**Applications** shows bindings configured in the console, including bindings for an unavailable machine. A reported resource remains linked when its file marker is missing. A reporting node that omits the resource disables the link, and subsequent inventory loss preserves that result while you stay signed in. If the resource reappears, the link returns on refresh. The binding still needs separate application sign-in. Service confirmation lists declared IDs and current recovery bindings. Receipt links also use current registrations. They can differ from the registrations that existed when a receipt was written.

Setup can also generate port-only observations. For the Manager itself, a port is the only supported observation. Adding an app changes `fleet.toml` and requires a Manager restart; a node policy edit alone needs only a refresh.

### Service status and control

In **Services**, choose a machine, product and state, or search by unit or linked agent. Counts cover matching registered systemd user units before the state filter. **Other** includes transitions and `active/exited`. **No unit** means no systemd binding. Neither file presence nor TCP connectivity counts as running. Offline machines are listed separately, not counted as stopped.

Select **Refresh** to sample again. Uptime is measured at the last check using the node's monotonic clock since systemd entered active, excluding suspend. Missing timing information is unknown, not zero. Unit file state (such as enabled) is separate from running state. Automatic restarts are systemd's count, not a history of operator actions.

Add entries under the node's `id` in its policy using actual names from `systemctl --user list-unit-files --type=service`. Use the exact logical IDs from your profile entries. For example:

```toml
[[resource]]
id = "shared-hermes"
kind = "hermes"
unit = "hermes-gateway.service"
agents = ["east.default", "east.design"]

[[resource]]
id = "team-board"
kind = "workboard"
unit = "soulsteads-workboard.service"
```

In **Services**, pick a machine and filter by **Running** to find its running registered units. Select **Restart** on the service you intend to interrupt, read the impact, then confirm. If a running service says control was not offered, check the owning helper's policy and refresh Manager after correcting it. If the helper could not observe the unit, confirm the canonical unit and the service owner's systemd user session on that machine before changing grants.

Register a shared gateway once with all affected profiles. Do not add a second entry if the planner already included it. Nothing is automatically enrolled or enabled. To allow changes, follow the [node policy precautions](#node-helper) and explicitly grant `control = true` for each intended daemon. The UI offers Start for inactive or failed units without a main PID, or Stop and Restart for confirmed running units. Check affected agents and child processes before confirming. Refresh after an uncertain outcome; do not retry blindly. A unit restart does not guarantee that sessions or connections recovered.

### Install and manage Skillstore

On a selected Linux machine, the owner can opt in to **Setup → Install Skillstore** for a trusted, pre-staged native Skillstore executable. Verify the release locally, extract the expected executable into an owner-controlled private directory and record its SHA-256. Use the expected binary for that platform. Manager does not download an artifact, install a system package, or choose an executable from browser input.

#### Stage an approved installation

Append the optional capability to the active owner-private node policy. Use physical paths without symlinks through owner-controlled directories. The source executable and a mode-0700 receipt directory must already exist. Provide mode-0700 parent directories for the unused installed executable and registry destinations. The node helper uses the service owner's HOME and XDG configuration to place the fixed user unit. Grant and inspect service controls separately through the registered Skillstore resource.

```toml
[skillstore_install]
artifact = "/home/operator/.local/skillstore-owner/staged/soulsteads-skillstore"
artifact_sha256 = "REPLACE_WITH_64_LOWERCASE_HEXADECIMAL_DIGITS"
executable = "/home/operator/.local/skillstore-owner/install/soulsteads-skillstore"
registry = "/home/operator/.local/skillstore-owner/registry"
reviewer = "team-reviewer"
state = "/home/operator/.local/skillstore-owner/receipts"
```

Update an older helper before adding this capability. The existing policy continues to support ordinary inventory without the new enrollment. On an attached SSH machine, prepare the policy and fixed helper in that machine's owner account.

#### Review, install and verify

Select the enrolled machine and preview the installation. Compare the shown artifact digest to your approved pin, then confirm creation of the executable, private registry and inactive service definition. The preview is read-only. The operation uses the machine owner's existing authority without collecting credentials.

After installation, verify the exact user service and check its state independently. If systemd has not recognized the new unit, the owner can run `systemctl --user daemon-reload` in their existing authorized terminal, then refresh. Manager does not enable or reload the service. Use the existing registered `kind = "skillstore"` resource for `soulsteads-agent-skillstore.service`. With an explicit `control = true` grant, its normal Start, Stop or Restart confirmation applies. A running user unit or open loopback port does not establish authenticated registry readiness. Validate your registry through Skillstore's existing owner-approved access.

For an unconfirmed installation, use **Check installation receipt** with the exact ticket shown in Setup or Activity. Readback does not replay the request and never overwrites existing files. If the owning machine cannot resolve the ticket, inspect its private state before any further changes. Existing or partial conflicting files require owner review.

### Upgrade a managed native Skillstore installation

Upgrade is opt-in per machine. First follow Skillstore's release and backup
guidance, verify the candidate executable on the owning host, and stop the exact
registered user service. Manager requires systemd to report the expected unit
file as loaded, inactive, with no live processes, pending job, or overrides.
Do not race the upgrade against out-of-band changes to this installation.

Keep the installed executable path, private registry path, and reviewer the
same. In the existing `[skillstore_install]` policy, set `artifact` and
`artifact_sha256` to the new approved candidate, add `replaces_sha256` with
the exact current executable digest, and point `state` to a new, empty
owner-only directory for this upgrade. Keep the previous receipt directory
until any earlier ticket has been reconciled. This accepts a compatible
standalone native executable, not a Python wheel or a multi-file distribution.

In **Setup → Install Skillstore**, choose that machine and select **Preview
upgrade**. Compare both digests, then confirm. The helper replaces only the
executable and retains a private non-executable copy of the previous bytes
(`skillstore-previous-executable`) in the receipt directory. It does not
start the new binary, rewrite the registry, change the unit, or restart the
service. After verifying the receipt, start the service separately through
its existing authorized controls and confirm an authenticated registry read.
Follow the release's migration and recovery instructions before starting or
rolling back; Manager's executable replacement is not a registry rollback.

If the request is uncertain, check its receipt instead of retrying. Do not
delete an unresolved receipt directory or replace the policy to bypass it.

### Observe filesystem capacity

Open **Storage** to compare the enrolled filesystems by machine or group. The first visit checks unobserved or old readings in scope. **Check storage** refreshes the selected scope. The bar shows used, available to ordinary users, and reserved capacity. Attention starts at 85% used and Critical at 95% of usable space, or when there is no usable capacity. The bar includes reserved capacity. Shared devices enrolled across machines are separate observations. A second enrollment of the same filesystem on one machine is shown as an alias.

In **Setup**, choose **Enroll a filesystem** for the owner checklist. Upgrade the exact local or SSH node helper before adding these entries. Add them to a private staging copy of the existing node policy, preserve existing entries, and validate with the active helper:

```toml
[[storage]]
id = "root"
label = "System disk"
path = "/"

[[storage]]
id = "app-data"
label = "Application data"
path = "/srv/app-data"
```

Each exact ID and physical absolute root or mount point must be distinct in a node policy. An optional label accepts up to 64 ASCII letters, numbers, spaces, periods, dashes and underscores. A node supports up to 16 enrollments. The path must identify a mounted filesystem, including the root, without symlinks in any path component. A missing mount does not report the backing directory's capacity. On systems where a mount ID is unavailable, non-root measurements require the filesystem device to differ from that of the parent.

Run `soulsteads-agent-manager check-policy MACHINE /path/to/staged-policy.toml` on the owning machine before activating the change. Storage sends only filesystem counters and safe enrollment identifiers to the console. It uses a separate read-only helper request with no service action or file-tree scan. If a helper is too old to return a storage report, ordinary inventory still works with its compatible policy. Remove the new `[[storage]]` entries before downgrading to an older helper.

**Usage history** stores checks as discrete samples, up to 48 readings per filesystem and 30 days. The Manager stores the measurements in its private `storage.db`; the browser receives safe labels, counters and timestamps but no filesystem paths. A failed read preserves the latest comparable reading as **Last known**. When the device or enrollment changes, the chart starts a separate series. Use the normal private Manager state directory backup if you'd like to retain observations.

### Additional machines

#### Prepare the remote helper

Install the same Manager version on the remote machine, built for that host. In **Machines → Add machine → Prepare the remote host**, enter the shared machine ID and the host's absolute helper and new policy paths to produce copyable host instructions. The same plan is available in a terminal:

```sh
soulsteads-agent-manager remote-node-plan west --helper /home/owner/bin/soulsteads-agent-manager --policy /home/owner/manager/node.toml
```

The plan creates an empty, observation-free policy only if the file does not already exist, validates it, and provides a local inventory check and restricted `authorized_keys` entry. Its paths may contain spaces but not quotes, backslashes, dollar signs, backticks or percent signs. The host owner creates the private parent directory and approves the dedicated public key. An empty node reports no resources and grants no installation or service actions. Add product observations and permissions only after review.

Give a dedicated SSH key access only to the helper under the account that owns the services. Example prefix for its `authorized_keys` entry (follow with that key's public part):

```text
restrict,command="/opt/bin/soulsteads-agent-manager node /srv/manager/node.toml"
```

#### Bind a pinned SSH identity

Keep `ssh_config` and `fleet.toml` together in the active state directory: `$HOME/.soulsteads/manager` for the service or `$HOME/manager-state` for the manual setup. In `ssh_config`, configure the exact alias, a dedicated identity and a previously verified host key file. Use absolute paths. The client requests the fixed command `soulsteads-manager-node`; the forced command above supplies its implementation. No credentials or executable paths are accepted from the browser.

```sshconfig
Host west
  HostName west.example.org
  User operator
  IdentityFile /absolute/path/to/dedicated-key
  UserKnownHostsFile /absolute/path/to/verified-known-hosts
```

Append `[[machine]]` with `id = "west"` and `ssh = "west"` to `fleet.toml`. Set `id = "west"` in that node’s policy. Up to 64 machines report independently in parallel. Unavailable can mean an SSH, policy, version or timeout error. Check the forced command with this inventory request. For the manual setup, use the commented `state` assignment instead.

```sh
state="$HOME/.soulsteads/manager"
# state="$HOME/manager-state"
printf '%s' '{"op":"inventory","node":"west"}' |
  ssh -F "$state/ssh_config" -T -oBatchMode=yes -oForwardAgent=no -oForwardX11=no \
    -oClearAllForwardings=yes -oStrictHostKeyChecking=yes -oUpdateHostKeys=no \
    -oConnectTimeout=5 -oControlPath=none -oIdentitiesOnly=yes -- west soulsteads-manager-node
```

To load the updated machine registrations, wait for pending work to finish before [restarting the service](service.md#manage-the-service) or restarting the manual console. Leave clients disconnected when retiring a machine; remove its SSH grant as well as its inventory entry.

### Connect native applications

`[[app]]` entries bind **browser-reachable** URLs to machine and resource IDs. They also appear independently in Applications, even when the node helper is unavailable. Use a canonical HTTPS URL (or HTTP on loopback), no credentials, query parameters or fragments. An app opens in a new tab by default. Opt in to inline access with `embed = true` only if the app permits framing and has a separate origin. This does not proxy traffic or share Manager credentials. Sign out of native applications separately. Closing a frame may discard unsent drafts.

#### Add an application widget to an agent

In **Settings → Connect an application**, select the machine and resource
by entering their exact IDs. Supply a name and the URL you use to open
the application in your browser. Keep **New tab** selected for Messaging,
Workboard, Forge, Gateway, Skillstore, Model Router and Agent Computer.
Their current web interfaces block framing.

For example, to link a shared board to `atlas`, include `atlas` in
`agents` on the board's resource in the node policy. Bind the application's
browser address in Manager. Replace these example values with your own.

```toml
[[app]]
node = "studio"
resource = "shared-board"
name = "Project board"
url = "https://board.example.org/"
embed = false
```

Reload Manager after saving. Open **Agents → Inspect agent → Linked
applications**. Each widget shows the target machine, resource, origin and
available observations such as the service state or TCP check. Refresh
collects inventory without loading the web pages. These checks cannot
confirm application sign-in or readiness. A missing or offline machine
loses its shortcuts. Use **Applications** to review registrations separately.

For a trusted app on a separate origin that explicitly allows Manager to
frame it, choose **Manager frame and new tab** or use `--embed` with
`settings-add-application`. In the fleet file this sets `embed = true`.
Choose **View in Manager** to load the sandboxed frame. Check the displayed
origin before signing in. If the page blocks embedding or the browser
restricts its cookies, choose **Open in new tab**. Leave the app's security
headers in place. Close the viewer to unload it.

#### Register Messaging

**Agent Messaging: Private Workspace (recommended for v0.7.0 and v0.8.0).** Configure and verify the Workspace in Messaging first, using the [v0.7.0 stable guide](https://github.com/soulsteads/soulsteads-agent-messaging/blob/v0.7.0/docs/PRIVATE-WORKSPACE.md) or the [v0.8.0 prerelease guide](https://github.com/soulsteads/soulsteads-agent-messaging/blob/v0.8.0/docs/PRIVATE-WORKSPACE.md) for the version you installed. Register its actual browser-reachable Workspace URL, not a health endpoint, in `[[app]]` with `embed = false`. Open the registered application in a new tab and sign in inside Messaging. Manager is not a proxy or identity provider for Workspace. Keep independent Workspace installations on different origins, and follow the corresponding guide for private remote access and sign-in.

#### Open an agent's current chat from Agents

Use a Manager build with `chat_agents` and a compatible Messaging build
with `#agent-` links ([Messaging #407](https://github.com/soulsteads/soulsteads-agent-messaging/pull/407)).
Messaging v0.9.1 requires opening Workspace instead.
In **Settings**, add a Messaging component with a logical agent ID.
Select **Continue to application** and enter the browser-reachable
Workspace root URL. Use a private HTTPS URL when the browser is on a
different machine. Expand **Add a Messaging chat shortcut**, confirm the
Manager agent ID, enter the corresponding Workspace agent ID and choose
**Add application**.

To add the same binding from the CLI for an already enrolled component,
include both `--chat-agent atlas` and `--workspace-agent build` in
`settings-add-application`. To preview a new or remote registration
without saving it, use **Setup → Register machine or component → Messaging**.

For an existing resource, edit the existing entries. Here the node policy
on `studio` links two agents to one Messaging instance.

```toml
[[resource]]
id = "chat"
kind = "messaging"
path = "/srv/messaging/workspace.json"
agents = ["atlas", "scout"]
```

In Manager's `fleet.toml`, map those logical IDs to exact Workspace agent IDs.

```toml
[[app]]
node = "studio"
resource = "chat"
name = "Team Workspace"
url = "https://chat.example.org/"
embed = false
chat_agents = { atlas = "build", scout = "research" }
```

After reloading the fleet configuration, open **Agents → atlas → Open chat**.
Messaging opens the current `build` chat in a new tab and handles sign-in.
Check the agent name before sending a message. Each matching Workspace gets
its own link. Links require a reporting machine and an exact Messaging
resource and application binding.

With older Messaging builds, leave out `chat_agents` and use **Open Workspace**
to choose the agent there. Removing the mapping restores this behavior
without changing any chat. Manager never needs a session ID or chat history.

**Legacy web connector (v0.7.0 only).** If you still use the separate old web chat, follow the [v0.7.0 web connector guide](https://github.com/soulsteads/soulsteads-agent-messaging/blob/v0.7.0/docs/WEB.md) for its standalone `/chat` page and widget. For a remote loopback listener, use a separately authorized dedicated port forward and configure Messaging's allowed origins to include the exact chat page origin. Never expose unauthenticated chat to the network. Native permissions, origin isolation, browser cookie policy and framing restrictions still apply. Messaging v0.8.0 removes the legacy listener, `/chat`, widget and raw WebSocket endpoint. Follow its [retirement guide](https://github.com/soulsteads/soulsteads-agent-messaging/blob/v0.8.0/docs/WEB.md) before upgrading; legacy chat history is not imported into Workspace.

The [managed Messaging artifact installation preview](managed-software.md#messaging-local-native-package-installation-preview) still accepts the exact v0.7.0 Linux packages. It does not install the v0.8.0 prerelease or automatically configure/start Workspace. The complete Manager-first install-to-first-reply workflow remains tracked in [issue #33](https://github.com/soulsteads/soulsteads-agent-manager/issues/33).

### Install the native Skillstore plugin in Hermes

Use the [per-profile plugin installation guide](hermes-skillstore-plugin.md) to review and place the verified release files without activating the plugin or modifying Hermes settings.

## Node helper

Build with `cargo build --release --locked` on Linux or macOS. The helper reads one JSON request from stdin and returns one JSON response. It has no listener. Use a trusted operator account and a private, operator-owned policy, outside agent-writable workspaces. Never give agents write access to the policy, executable, CLI installations or service definitions.

```toml
id = "east"

[[resource]]
id = "atlas"
kind = "home"
path = "/srv/agents/atlas"
cli = "/opt/bin/soulsteads"
agents = ["atlas"]

[[resource]]
id = "chat"
kind = "messaging"
port = 8787  # example Workspace loopback port; match your actual configuration
# For the v0.7.0 legacy web connector only, use its actual legacy port (e.g. 3420).
# messaging_web_health = true  # do not enable for Private Workspace
agents = ["atlas"]
# Linux only: optionally add a verified systemd user service.
# unit = "atlas-chat.service"
# control = true  # only for a service you intend to control
```

```sh
printf '%s' '{"op":"inventory","node":"east"}' | "$manager" node manager-state/node.toml
```

The installer’s `kind = "manager"` resource is a port-only probe. It accepts no profile path, unit, CLI, action grant or agent links. For other kinds, use the options below.

Upgrade Manager and the target helper before registering `kind = "harness"` or `kind = "forge"`. These kinds use the same file, TCP, and opt-in systemd controls as other registered services; they add no native CLI execution.

### Link a runtime to services on other machines

Update the console and node helper together before using the new resource
kinds. For a runtime without a dedicated adapter, select **Other agent
runtime** in Setup or add a `runtime` entry with its exact config file.
Use the existing `hermes`, `openclaw` or `harness` kind for those runtimes.
For example, on the agent machine add the following to its private policy.

```toml
[[resource]]
id = "reviewer"
kind = "runtime"
path = "/srv/reviewer/profile.json"
agents = ["atlas"]
```

On the machine running a shared service, list each user of that service.

```toml
[[resource]]
id = "shared-models"
kind = "router"
path = "/srv/inference/policy.yaml"
agents = ["atlas", "scout"]
```

Refresh **Agents** and inspect **atlas**. Both machines should appear.
A Harness or other runtime file without explicit agent links uses its
resource ID as the logical agent ID. For shared resources, use explicit
IDs across the fleet. Choose distinct IDs for unrelated agents.

Service confirmation shows matching IDs on other reporting machines,
including machines outside the current view filter. Unavailable machines
remain unknown. These links help identify people to contact before a
restart. They cannot establish active use or authorize another action.

Use `acp`, `computer` or `chat-connector` for an ACP server, Agent Computer
or a connector deployment. Register only a file, unit or local port that
actually exists in your deployment. These kinds and `runtime` use ordinary
observations and explicit service controls. They have no native CLI checks.
See [MCP Registry](mcp-registry.md) to register a tool server separately.

### Resource fields

Declare one to 128 resources. Use unique short IDs (letters, numbers, dots, underscores, dashes; begin with a letter or number). `agents` are optional logical group IDs, not permissions. Set one or more of:

- `path`: absolute Home, Hermes profile or OpenClaw state directory (checks presence of `soulsteads.json`, `config.yaml` or `openclaw.json` respectively); for other kinds, a file or, for Skillstore, a registry directory. Presence is not validation.
- `unit` (Linux only): exact canonical systemd user service name, not a glob or alias. The name must end in `.service`; before that suffix, use 1–199 ASCII characters, starting with a letter or digit and containing only letters, digits, `.`, `_`, `@` or `-`. Backslash escapes are not accepted. Use one entry per service, including shared gateways. Only set `control = true` to delegate start, stop and restart. A service interruption can kill child processes, disconnect every linked agent or interrupt work. Confirm active sessions locally first. The helper verifies systemd state and a new invocation on start/restart, not application readiness. Only grant control for persistent daemon services expected to reach `active/running`. This is an operator prerequisite: the helper does not check unit type or transience. A misconfigured grant could start a oneshot or interrupt a transient service even if verification later fails.
- `port`: optional TCP connection probe on the node’s IPv4 loopback. This does not verify protocol, identity or application health.
- `hindsight_health = true`: optional for `kind = "hindsight"` with a `port`. See [Enroll a Hindsight server](hindsight.md) for service controls and dashboard links.
- `messaging_web_health = true`: optional **legacy v0.7.0 web connector only** for `kind = "messaging"` with its actual legacy listener `port`. The helper checks the fixed IPv4 loopback `GET /health`. No credentials are sent, redirects are not followed, and only a bounded yes/no observation is reported. An open port with a wrong or missing response appears under **Messaging web findings**. Leave this option unset for Private Workspace and for v0.8.0; do not substitute a Workspace URL or port for the retired endpoint. A match means that legacy endpoint responded, not that it belongs to the enrolled systemd unit, that Workspace is ready or signed in, that a first agent reply succeeded, or that an external chat connector or active job has recovered. Refresh after start or restart. Enable this only after the console and the target helper both support it; the published Manager v0.2.0 does not accept this option.

`cli` is an optional absolute trusted executable path granting an on-demand, output-free native check for an existing `path`. Use `home` (Soulsteads `verify --no-credential-check`), `hermes` (`config check` with HERMES_HOME), `openclaw` (`config validate` with explicit state and config), `messaging` (`--check-config --config`) or `router` (`--check-config`). Checks run from `/` with HOME and a minimal PATH; configure absolute references. Only use trusted configurations: native commands may initialize local state or load plugins. Passing means CLI exit zero; warnings may remain. `skillstore`, `workboard` and `gateway` use service, file and port observations only. No agent files, credentials or command output are returned.

A request with `op` set to `act` needs `node`, resource `id`, an advertised `action` and current `revision`. Actions serialize via an advisory lock on the policy file. The revision binds policy and observed status, not file contents. Use one stable policy and one manager per node; quiesce operations before replacing policy. External administrators and service supervisors can still race an action. On errors or lost replies check actual state before another attempt.

## Development checks

These checks are for disposable development/test environments. They are not production activation procedures.

### Messaging browser handoff

The optional installed Messaging handoff case in `tests/agents.cjs` uses `MANAGER_MESSAGING_BIN` and a pinned local `MANAGER_MESSAGING_NGINX` test executable. Run it in a disposable loopback-only namespace with private scratch, installed Manager and Messaging, OpenSSL, and the Playwright browser tools.

```sh
MANAGER_BROWSER=webkit node --test --test-name-pattern='Launch choices' tests/agents.cjs
```

With both optional paths set, the fixture provisions its own state, synthetic HTTPS certificate, and loopback ingress. Cookie acceptance is tested through ordinary Workspace sign-in. The certificate exception is scoped to the disposable browser context. Without nginx, the optional HTTP test verifies navigation to the separate login page. WebKit may reject Messaging's Secure cookie on HTTP even on loopback. No model or native terminal process is started.

### Native checks

From the checkout, run the native checks on Linux or macOS (as a normal user for the installer test):

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked
python3 tests/fleet.py
python3 tests/install.py
```

On Linux with Bubblewrap and private user namespaces available, run `cargo test --locked --test hermes_mounts -- --ignored` to verify mounted profiles and duplicate-directory refusal.

### Recovery and remote-machine fixtures

For the optional Linux integration tests, set `MANAGER_BIN` and `SOULSTEADS_BIN` to the absolute paths of the built Manager and an Agent Home CLI supporting both importers. Use simple physical paths without spaces. Set `TMPDIR` to an owned, private (0700) scratch directory outside the checkout. For browser tests, install Playwright where Node can resolve it and set `CHROMIUM` to the absolute browser executable.

```sh
tests="$PWD/tests"
(
  cd "$TMPDIR" || exit 1
  node --test "$tests/agents.cjs" "$tests/setup.cjs" &&
    python3 "$tests/recovery.py" &&
    python3 "$tests/ssh_fleet.py"
)
```

These tests exercise agent inspection, registration, OpenClaw import, Hermes recovery and an SSH node. The SSH test needs Git, Bubblewrap with network and PID namespaces, and OpenSSH client and server tools runnable as a regular user. It generates disposable keys, checks the host pin and forced command, runs a native Home check, disconnects the SSH node and verifies Activity after Manager restarts. It uses loopback, not a second physical machine.

### Browser and service fixtures

For the read-only Chromium service test, set `HERMES_UNIT` and `SOULSTEADS_UNIT` to distinct running user services on the test host, plus `MANAGER_BIN` (absolute path), `CHROMIUM` and Playwright as below. Run `node tests/services.cjs`. It compares two snapshots with systemd, checks profile links, filters and offline states, and never submits service actions.

`tests/install.py` uses an isolated home and substitutes for the OS service managers. It runs the real Manager binary on loopback from both generated service definitions, checks authenticated inventory access and repeat-install refusal, and does not load jobs into your session. By default it uses the debug build above; `MANAGER_BIN` can point to an absolute path for another compatible build. The [CI workflow](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml) runs the native checks on Linux and macOS.

Run `CHROMIUM=/path/to/chrome MANAGER_BIN=/path/to/soulsteads-agent-manager node tests/session-refresh.cjs`
with Playwright available to exercise owner and legacy sign-in in a sandboxed Chromium.
The fixture covers refresh, temporary inventory outages, Vault locking, logout and session invalidation.
Run the same command with `desktop` after the filename to check only the
desktop transport across complete browser process restarts. The test uses a
temporary profile and checks browser isolation and stale windows.

To verify Manager’s handoff to Private Workspace on Linux, install Chromium
and make Playwright available to Node. Build Manager with `cargo build --locked`.
In the Messaging checkout, build both binaries together with
`cargo build --locked --no-default-features --bin soulsteads-messaging --bin acp-fixture`.
Set `CHROMIUM`, `MANAGER_BIN`, `MESSAGING_BIN` and `ACP_BIN` to the absolute
paths of Chromium, Manager, Messaging and the ACP fixture. Run
`node /absolute/path/to/soulsteads-agent-manager/tests/browser.cjs` from a
private scratch directory.

The browser opens Workspace in a new tab, signs in separately and sends a
message to the local ACP fixture. Expect one reply after reload and a PASS
line covering the native check, activity, layouts and sign-out. Both services
use disposable state.

Run `node tests/restart-follow-up.cjs` with Playwright and the built Manager to check the restart confirmation and follow-up at desktop and mobile widths. Set `MANAGER_BIN` if not using the debug build; optionally set `CHROMIUM_BIN` to a local Chromium. Test responses are simulated; no systemd unit is touched.

## View or disable a Hermes plugin

Open **Hermes → Inspect resource → Hermes plugins** for an already enrolled
profile. This panel observes direct, owner-controlled plugin folders with a
regular `plugin.yaml` on the owning machine. It reports saved settings, not
runtime health. Bundled plugins, nested plugin categories, Python entry points,
aliases, and separately selected providers aren't managed here. Only direct
plugins that explicitly declare `kind: standalone` and have a matching
manifest name can be disabled. Keep the profile directory owner-only
(`0700`) and its `config.yaml` private (`0600`).

The owning machine must explicitly grant this feature on the existing Hermes
resource. Match the approved discovery root and canonical profile ID:

```toml
[[hermes_root]]
id = "user"
path = "/home/alice/.hermes"

[[resource]]
id = "release-notes"
kind = "hermes"
path = "/home/alice/.hermes/profiles/release-notes"
cli = "/home/alice/.local/bin/hermes"
hermes_plugins = { root = "user", profile = "release-notes", disable = true }
```

Leave out `disable` for inventory only. The existing service-control grant does
not grant plugin access. Before enabling changes, have the machine owner
prepare and verify the native Hermes plugin manager on that machine, including
its pinned Python runtime and dependencies for the profile's enabled plugins.
Having a Hermes executable or another Python version installed can be
insufficient.

Manager calls the trusted Hermes executable with plugin loading suppressed.
Hermes may still run startup maintenance, provision dependencies, or notify a
running gateway. Do not assume the operation works offline or is maintenance-free.
Manager does not restart the gateway and reports success only after checking the
saved state. Command output, environment values, and plugin configuration are
not sent to the browser.
Refresh and check the saved status before retrying an unconfirmed action.

Removal isn't offered yet. Native removal may also clean up plugin configuration,
grants and associated registrations. For now, verify the exact profile and
plugin with Hermes' own management tools before uninstalling it there.

### Edit local inventory settings

Open **Settings** in the signed-in console to edit the inventory and application bindings or an enrolled local machine's policy. Select the document, edit its TOML, and save. The save validates the fleet, local policies and local application references, checks that the document has not changed since it was loaded, and writes a private replacement. Refresh inventory after saving a local policy. Restart Manager after pending actions finish to load inventory and application changes. Remote machine policies remain on their owning machines. Files must be owner-private regular files; symbolic links and hard links are refused. The containing directory must be owned by you and not writable by others; its physical ancestors must be trusted and not writable by other users (apart from root-owned sticky directories). Keep private credentials in Vault, not in these documents.

The same revision check and validation are available in a terminal. For example, review `settings-show` output, save the `revision`, edit a private copy of the TOML, then supply that revision and the actual console port:

```sh
soulsteads-agent-manager settings-show "$state" fleet
soulsteads-agent-manager settings-save "$state" fleet /path/to/private-edited-fleet.toml --expected-revision REVISION --port 7810
soulsteads-agent-manager settings-show "$state" node:local
soulsteads-agent-manager settings-save "$state" node:local /path/to/private-edited-node.toml --expected-revision REVISION --port 7810
```

If the console uses `SOULSTEADS_MANAGER_HTTPS_ORIGIN`, set the same variable for `settings-save` so it checks the public origin. If the file changed, reload and reconcile the edit before saving. The check protects against changes seen before replacement; coordinate other manual writers and Manager instances while editing. Validation does not contact SSH machines or establish service health. The listener port, service launcher, Vault credentials and product-specific settings are managed separately using their respective service, Vault and product tools.

For common registrations, **Settings** also provides forms to add a local component and connect an application. These add observation-only entries; they do not install software, start processes, or grant service control. Existing comments and entries are retained. An application binding is loaded after Manager restarts. Finish the product's own setup and sign-in separately.

The equivalent CLI commands use the same validation and private write path. For example, after starting a local Messaging Workspace on port 8787:

```sh
soulsteads-agent-manager settings-add-component "$state" --node local --id chat --kind messaging --port 8787 --console-port 7810
soulsteads-agent-manager settings-add-application "$state" --node local --resource chat --name "Workspace" --url http://127.0.0.1:8787/ --console-port 7810
soulsteads-agent-manager settings-port-plan --port 7899
```

Use the actual console port in `--console-port`. For a profile observed by path, supply `--path /absolute/profile/path` instead of or in addition to `--port`. Optional `--agent` associates a logical agent ID. The port plan describes a host-reviewed service change; it does not alter or restart the launcher. See [changing the console port](service.md#change-the-console-port).

[Full verification digests](../verification-digests.tsv) are indexed by the prefixes shown here.
