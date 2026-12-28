# Changelog

## 0.3.0

Changes since [v0.2.0](https://github.com/soulsteads/soulsteads-agent-manager/releases/tag/v0.2.0).

### First use and everyday operation

- Create the first owner account with a private one-time enrollment code in the [browser or terminal](docs/service.md#first-sign-in). Sign in with the owner password and retain an opaque browser session across refreshes. Existing trusted non-browser clients can still use the private API key; account enrollment does not grant remote machine access.
- Use the [Software catalog](docs/managed-software.md) to find official release links and guides for twelve stable products and the separate Skillstore Rust preview. Choose a machine, see its registered resources, and distinguish unavailable inventory from a missing installation.
- Inspect shared service dependencies before restarting. The [restart follow-up](docs/operations.md#service-status-and-control) separates the action result, refreshed unit state and optional Messaging web finding from the basic TCP observation. Open separately authenticated native apps through their registered URLs.
- Guide first-time setup, restricted SSH and Vault-backed machine enrollment, and private HTTPS console access. Keep enrolled host identity and permissions explicit; unavailable Vault approval never silently falls back to ordinary SSH.

### Reviewed installation and settings

- Review verified native package installations for supported products, including staged installations over enrolled SSH. A package receipt is not proof of configuration, launch or runtime health. Messaging activation has its own separately granted review and confirmation. See [managed software](docs/managed-software.md).
- [Upgrade a managed native Linux Skillstore installation](docs/operations.md#upgrade-a-managed-native-skillstore-installation) with the service stopped and both executable digests approved; retain the previous executable privately without changing the registry or service definition.
- Open the [Hermes installation checklist](docs/hermes-install.md), [inspect or disable eligible standalone plugins](docs/operations.md#view-or-disable-a-hermes-plugin), and install the [official Skillstore v0.3.0 plugin](docs/hermes-skillstore-plugin.md) into an enrolled Linux Hermes profile with an owner grant. The plugin remains disabled until enabled through Hermes. Inspect enrolled Hindsight services and private MCP inventory.
- Review supported [non-secret product settings](docs/product-settings.md) through host-issued inspection/edit grants, with explicit revisions and review receipts. Use private local SQLite for settings snapshots or opt in to a dedicated, TLS-verified PostgreSQL connection to share approved portable fields. This is settings storage, not general shared product databases or production multiuser authentication. Host grants, credentials, paths and product data remain local; confirm conflicts and uncertain results before retrying.

### Installation and recovery

- Use root `install.sh` to select the official latest stable release by default, or an exact release with `--version vX.Y.Z`. `--source` explicitly verifies and builds official `main`; a saved script does not implicitly build a caller checkout. The existing default user-service setup and explicit `--cli-only` nonactivation choice remain separate. Releases retain the full checksum and ABI verification, and staged executables must report the selected identity before publication. `build.sh` supports an incremental source build and explicit non-overwriting install directory.
- New user installations use `~/.soulsteads/manager` and `~/.soulsteads/bin`. Existing service paths and state are preserved: in-place updates to the v0.2.0 service continue at their existing paths, not an automatic migration. See [upgrade and recovery](docs/service.md#existing-or-incomplete-installation).
- On supported builds, use the native `app` and `service` commands for the local console. The launcher retains its private session across supported relaunches. Account/session behavior, platform prerequisites and service mode remain distinct.
- Preserve the selected Software machine and unsaved settings edits during refreshes. Report verified configuration and readiness separately from observations. Recover reviewed SSH install receipts when replies are lost; accept uppercase or lowercase valid backup digests without changing integrity checks. Correct empty XDG service-path handling.

### Qualification and boundaries

- Current-source Linux tests exercise real packaged Manager installation in an existing ordinary-user systemd session, first-owner enrollment, restart/revocation and a controlled reviewed-task journey with the exact three catalog package receipts. The child products remain independently configured and started by their owner; this is not automatic installation-to-ready orchestration.
- The release package workflow builds all four native architecture archives and both Linux Debian packages from the reviewed source, verifies dependency notices/checksums and measures the Linux ABI minimum. Native macOS and full per-release package qualification must complete before publication.
- Synthetic team-identity and control-plane fixtures remain opt-in/test-only. No production multiuser rollout or automatic credential, host or service authority expansion is implied. Existing catalog product versions remain deliberately pinned; a new Manager release does not automatically upgrade them.

## 0.2.0

- Manage owner-enrolled Vaultwarden credentials through the official Bitwarden CLI. Inspect an exact item, approve a local import or refresh, and approve SSH use separately for each machine.
- Revoke the local sealed copy and its SSH approvals when a verified provider sync finds the item in Trash. A failed sync preserves the last approved copy. Restoring the source requires a fresh import and machine approval.
- Update Agent inventory after a provider operation completes while the operator is on Machines. A late inventory response cannot restore old availability after a revoked or refreshed SSH key takes effect.
- Retain Skillstore backup receipt recovery through browser navigation and restart, with same-owner namespace admission checks and separate-owner isolation.
- Retain Linux Docker inventory and owner-granted lifecycle controls.

For enrollment and service setup, see [Vault](docs/vault.md) and [installation](docs/service.md).
