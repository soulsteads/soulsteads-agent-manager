# Changelog

## 0.2.0

- Manage owner-enrolled Vaultwarden credentials through the official Bitwarden CLI. Inspect an exact item, approve a local import or refresh, and approve SSH use separately for each machine.
- Revoke the local sealed copy and its SSH approvals when a verified provider sync finds the item in Trash. A failed sync preserves the last approved copy. Restoring the source requires a fresh import and machine approval.
- Update Agent Inventory after a provider operation completes while the operator is on Machines. A late Fleet response cannot restore old availability after a revoked or refreshed SSH key takes effect.
- Retain Skillstore backup receipt recovery through browser navigation and restart, with same-owner namespace admission checks and separate-owner isolation.
- Retain Linux Docker inventory and owner-granted lifecycle controls.

For enrollment and service setup, see [Vault](docs/vault.md) and [installation](docs/service.md).
