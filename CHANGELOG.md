# Changelog

## 0.4.0

Changes since [v0.3.0](https://github.com/soulsteads/soulsteads-agent-manager/releases/tag/v0.3.0).

### Manage an optional Hindsight memory service

- Find **Set up Hindsight** in Software for an enrolled Linux host. The [owner-operated guide](docs/hindsight.md#install-a-managed-linux-user-service) explains the prerequisites and how to stage the exact Hindsight API Slim 1.4.1 wheel and hash-pinned dependencies for an offline, reviewed installation.
- Use `hindsight install` to preview and explicitly confirm a fresh, private runtime and disabled systemd user-service definition. Configure supported settings through a separate reviewed operation; start, stop, restart, enable or uninstall the owned unit explicitly. Uninstall preserves runtime files, settings and the external database.
- The database administrator must provide a dedicated PostgreSQL database with pgvector and prepare the matching schema separately. Manager does not provision or migrate it, adopt an existing Hindsight instance, install embedded pg0, or upgrade its database. Secrets and provider choices remain with the owner on the host; the browser does not grant itself service control. Loopback health and service identity are separate observations.

### Installation and packaging

- Explicit `--version vX.Y.Z` can install the selected official prerelease artifact while other platform assets are pending, when the published prerelease and selected checksum/bytes meet the installer requirements. The default still selects the latest stable release, requires the complete stable manifest, verifies the applicable Linux ABI and probes the selected executable. Partial availability is not full release qualification.
- Preserve the complete upstream framework notices and exact source provenance for the two pinned objc2 dependencies required by Mac package collection. The optional desktop app launcher remains Linux-only; unsupported non-Linux `app` invocations return a clear diagnostic without reading local setup state.

### Boundaries

- The built-in managed-software catalog remains pinned to its existing reviewed releases. This version does not automatically install newer child-product versions, configure their credentials, start their services, or expand production multiuser authority.
- Linux source/package tests cover owner enrollment, the existing receipt-specific reviewed-task journey and the bounded Hindsight setup paths. Native macOS and the complete release-package matrix still require qualification before publication; no native Hindsight memory/database/provider deployment or macOS desktop availability is implied.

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
