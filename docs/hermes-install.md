# Install and manage Hermes on an enrolled machine

This guide helps you prepare an existing or new Hermes installation on a trusted machine, then register it with Manager. Manager links to upstream installation instructions; it does not run the upstream installer.

## Choose your situation

In **Hermes**, select the exact target machine, then open **Install or update Hermes on this machine**. This identifies the target and links to the [official installer and documentation](https://hermes-agent.nousresearch.com/) and [release notes](https://github.com/NousResearch/hermes-agent/releases). It does not run installation or send credentials.

- **New installation:** follow upstream instructions in an authorized terminal on the target, as the account that will own the Hermes profiles. Set up access to the model provider and gateway there. Manager's key cannot open that terminal.
- **Existing installation:** verify the installed version and method in the owning account. Back up the profile state, configuration, and service definitions through the native host tooling before following the release-specific update procedure. Review running work before interrupting a gateway.
- **Enrollment after installation:** confirm the owning account and exact Hermes profile. Approve the Hermes parent root for the node helper, or manually stage the exact profile registration. Refresh the Hermes page and verify that the new profile appears on the intended machine. Follow [Hermes discovery and controls](operations.md#hermes-across-machines) to attach the exact gateway unit, where supported.

On a [Vault-backed SSH machine](vault.md#approve-an-ssh-credential-for-a-machine), unlock Vault in the same browser tab and bind the approved key to the target and pinned host identity before using its Manager controls. The SSH key is for the restricted node helper, not a shell or SFTP. On Linux, service actions require an explicitly granted systemd user unit. Other platforms can have Hermes installations without supporting Manager's Linux service operations. Hermes Desktop on Windows is not a Manager node or gateway.

## Path to a managed installer

> **Design direction, not an available workflow:** the following is a proposed plan for future managed installation support.

Start with one isolated Linux systemd user host, with a current Manager node helper and explicitly granted Hermes deployment scope. Treat a fresh install into a new owner directory separately from adopting an existing installation. Qualify a pinned upstream release and its runtime and package dependencies, then host-stage the exact reviewed artifacts. The browser should be able to preview the release, target, paths, conflicts, and effect on linked profiles, without passing shell commands, environment overrides, or credential inputs to the helper.

A typed confirm request should reference that exact preview and yield an owner-side receipt. Start with install and local status readback; do not start a gateway or perform provider setup as a side effect. Qualify repeat install refusal, scope mismatch, locked or revoked Vault access, failed dependency handling, and readback over real restricted SSH. Add upgrade only after proving separately that backup and restore cover profile state and the previous runtime. Expand to other platform and service-manager adapters one at a time.
