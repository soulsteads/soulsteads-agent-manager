# Security Policy

## Supported versions

Please check the latest [release](https://github.com/soulsteads/soulsteads-agent-manager/releases) or current `main` when reporting a vulnerability. Include the exact affected version or commit. Older versions may not receive security fixes.

## Reporting a vulnerability

Thank you for helping keep Agent Manager safe. Please report suspected vulnerabilities privately:

1. Open the [Security tab](https://github.com/soulsteads/soulsteads-agent-manager/security) and select **Report a vulnerability** if available.
2. If private vulnerability reporting is unavailable, open an [issue](https://github.com/soulsteads/soulsteads-agent-manager/issues) asking for a private contact method. Do not include vulnerability details in that public issue.

Include the affected version, OS and relevant configuration (with secrets removed), expected and observed behavior, potential impact, and minimal sanitized evidence from an authorized disposable test environment. Please coordinate disclosure with maintainers before publishing technical details.

## Safe testing

Agent Manager is a private console for enrolled agents and services. Respect machine-specific access grants and use disposable inventory and services for security testing. Do not access or modify machines you do not own or administer. Never share Vault contents, SSH private keys, access keys, passwords, or private machine inventory.

For ordinary, non-security bugs, see [CONTRIBUTING.md](CONTRIBUTING.md).
