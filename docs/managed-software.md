# Install and maintain Soulsteads software

The **Software** view shows official releases, installation guides, and the resources your machines report. Select a machine to narrow the registrations. Open a resource to see the existing controls for that machine and service; a registered resource is not proof of its package version. An offline machine or absent registration is not proof that software is missing.

## What you can do now

| Task | What Manager can do |
| --- | --- |
| Find a release or installer | Open the product’s official release or installation guide. Follow that product’s instructions on the selected machine. |
| Manage an existing service | Inspect an exact enrollment. Start, stop, or restart existing Linux user services when the owner explicitly granted control. |
| Install Skillstore | Open the managed native Linux installer. The host owner must approve and stage the exact supported artifact; Manager previews the install before confirming it. This is not a general installer for the stable Python package. |
| Upgrade a managed native Skillstore installation | [Review both executable digests](operations.md#upgrade-a-managed-native-skillstore-installation) on the selected Linux machine, then confirm while the exact user service is stopped. Manager keeps a private copy of the previous executable and preserves the registry and unit. The service stays stopped. |
| Upgrade any other product | Use the product’s own package tools and upgrade instructions. The catalog does not execute or automate the upgrade. |

The catalog works without contacting GitHub in the background. Its release snapshots cover twelve stable products and the separate Skillstore Rust preview. ACP, Agent Computer, Chat Connector, and the Skillstore preview are release references without Manager enrollment or install controls. The **Latest release** link is the authoritative starting point for checking current stable versions and assets. The Rust preview links to its exact preview tag. Read release notes and prerequisites before changing a host.

## Use the same controls over Vault SSH

For each remote machine, [bind a key in Vault](vault.md#approve-an-ssh-credential-for-a-machine). Verify the host fingerprint with the host owner and restrict the authorized key to Manager’s node helper. Then unlock Vault in the calling browser tab and open **Software**. The host list distinguishes a locked vault, an unapproved binding, a disabled Vault build, and an unreachable helper. Failure to connect does not turn a vault-enrolled machine into an ordinary SSH target. If a selected machine disappears from refreshed inventory, Software keeps that selection unavailable until you choose a different scope.

Manage only the resources the helper reports and the actions that the host owner has granted. The pinned native Skillstore install and upgrade use the same restricted SSH connection. The host owner approves and stages the candidate artifact **on the target host**. The key does not grant arbitrary shell access, package downloads, or file transfers. These rules also apply to future install, upgrade and configuration adapters. Review uncertain receipts before retrying.

## Approach for managed upgrades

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
