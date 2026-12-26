# Install the native Skillstore plugin in Hermes

This owner-granted operation copies the two exact first-party **Skillstore
v0.3.0** plugin files to one already enrolled Hermes profile on a Linux
node. It does not install or start the registry, load any plugin, edit
the Hermes config or environment, issue a token, or install any skill.
Automatic sync and backup are different plugins and are not included.

**Before you start:** you need an enrolled Hermes profile, the approved v0.3.0 artifact files and access to the owning Linux node. Follow the owner steps before opening the console review.

## Prepare the owner grant

1. As the owner on the machine that runs the profile, place the official
   [v0.3.0 plugin files](https://github.com/soulsteads/soulsteads-agent-skillstore/tree/76e5f0c764350fbe12910488490e79de1abababf/plugins/skillstore)
   in a private physical directory outside the Hermes root. Do not use
   symlinks; the helper accepts only the two pinned SHA-256 values below
   and copies just those files:
   - `plugin.yaml`: `f44fb03b84880b0396f25229f9f7eb7dd174d5132ac361e02b67b79ae6605fb5`
   - `__init__.py`: `80eca20b362594077c49c0ed36fbbeecc57ad1d95db0d1ff1403444bc7c0cbf1`
2. Confirm that the profile is already registered exactly once from an
   approved Hermes root. Its existing `plugins/` directory and
   `config.yaml` must be physical and writable only by the profile owner.
   In that profile's config, add `skillstore` to `plugins.disabled`;
   it must not appear in `plugins.enabled`, and there must not be existing
   `plugins.entries.skillstore` settings. Keep all unrelated settings.
   This is an explicit safety prerequisite, because legacy Hermes may
   activate discovered plugins and newer releases migrate legacy settings.
   Manager never attempts to edit this file.
3. Add a specific grant to that node's existing owner-private (0600)
   policy. Use the actual enrolled root and profile IDs. Use
   `default` for the root profile. Validate the resulting policy
   with `soulsteads-agent-manager check-policy MACHINE POLICY`.
   Use the updated helper on the owning machine, including for SSH.

   ```toml
   [[hermes_skillstore_plugin]]
   root = "primary"
   profile = "research"
   artifact = "/home/operator/private/skillstore-v0.3.0-plugin"
   ```

## Review and install

Open **Hermes**, select the machine, root and enrolled profile, and choose
**Review Skillstore plugin install**. Check the exact target and release
before selecting **Install disabled plugin**. Each review expires after five minutes and may be submitted only once. The helper rechecks the policy,
profile, and settings before atomically publishing to `plugins/skillstore`.
A pre-existing destination is never overwritten. If the acknowledgment is
lost, review the profile again rather than assuming nothing changed. This
check reports the matching files as already present, not as a new install.

### Verify the installed, disabled files

The Hermes plugin inventory labels this release's manifest **Unsupported**
because it has no explicit `kind: standalone`. Use the installer review to
verify the files and saved disabled state. Use Hermes' native tools for
later enable or disable operations on this plugin.

### Configure or enable separately

Configure the executable and an approved registry explicitly before enabling
the plugin in Hermes; follow the
[release-matched configuration guide](https://github.com/soulsteads/soulsteads-agent-skillstore/blob/v0.3.0/docs/usage.md#native-hermes-skillstore-plugin).
Use a Skillstore client from the same release, keep private registry tokens
on that profile's host, and leave `agent_install: false` unless deliberately
granting the agent install permission. No credentials go in Agent Manager.
