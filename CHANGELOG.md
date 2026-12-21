# Changelog

## Unreleased

### Added

- Set up the first owner account in the [browser or terminal](docs/service.md#first-sign-in). Existing trusted non-browser clients can still authenticate with the private API key.
- Use the [Software catalog](docs/managed-software.md) to find official release links and guides for twelve stable products and the Skillstore Rust preview, and inspect registrations on a selected machine.
- [Upgrade a managed native Linux Skillstore installation](docs/operations.md#upgrade-a-managed-native-skillstore-installation) with the service stopped and both executable digests approved. The helper retains the previous executable privately and leaves the registry and service definition intact.
- Open the [Hermes installation checklist](docs/hermes-install.md) for the selected machine, even before a profile is enrolled. In an enrolled profile, [inspect saved plugin settings and disable eligible standalone plugins](docs/operations.md#view-or-disable-a-hermes-plugin) when the owner grants access.
- [Install the official Skillstore v0.3.0 plugin](docs/hermes-skillstore-plugin.md) into an enrolled Linux Hermes profile with an owner grant. The plugin remains disabled until enabled through Hermes.
- See which registered agents share a service before restarting it. The [restart follow-up](docs/operations.md#service-status-and-control) reports the action, refreshed unit state and optional Messaging web observation separately.
- Use the [Bash or Homebrew quickstart](README.md#quickstart) to install the checksum-pinned Manager release. The Bash example finishes downloading the installer before running it.

### Fixed

- Keep the selected Software machine visible as unavailable when inventory changes. The [Vault SSH connection state](docs/managed-software.md#use-the-same-controls-over-vault-ssh) explains blocked access and never falls back to ordinary SSH for a Vault-enrolled machine.
- Report an opted-in Messaging web observation separately from the TCP port check. Show **Messaging web findings** only where a check was observed, keeping the first machine action visible on narrow screens when web checking is unconfigured.

## 0.2.0

- Manage owner-enrolled Vaultwarden credentials through the official Bitwarden CLI. Inspect an exact item, approve a local import or refresh, and approve SSH use separately for each machine.
- Revoke the local sealed copy and its SSH approvals when a verified provider sync finds the item in Trash. A failed sync preserves the last approved copy. Restoring the source requires a fresh import and machine approval.
- Update Agent inventory after a provider operation completes while the operator is on Machines. A late inventory response cannot restore old availability after a revoked or refreshed SSH key takes effect.
- Retain Skillstore backup receipt recovery through browser navigation and restart, with same-owner namespace admission checks and separate-owner isolation.
- Retain Linux Docker inventory and owner-granted lifecycle controls.

For enrollment and service setup, see [Vault](docs/vault.md) and [installation](docs/service.md).
