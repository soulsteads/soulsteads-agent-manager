# Soulsteads Agent Manager

![Agent Manager — See where your agents run.](assets/masthead.svg)

[![License: Apache 2.0](https://img.shields.io/badge/license-Apache%202.0-blue)](LICENSE)
[![GitHub Actions checks](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-informational?logo=rust)](Cargo.toml)

**Operate a fleet of Hermes, OpenClaw and Soulsteads agents from one private web console.** If a gateway needs a restart, check which agents share it before you interrupt them. You can see where each enrolled agent runs and manage services you have access to without opening a terminal on every machine.

Each machine decides what you can see and control. Your agents keep running without Manager.

Manager is a self-hosted operations console for teams with agents spread across multiple hosts. Instead of asking each agent to describe its own environment, inspect enrolled profiles, registered dependencies and allowed services from one place. Use it to see what may be affected before restarting a shared resource; only registered, authorized controls are available.

*Part of [Soulsteads team agent infrastructure](https://github.com/soulsteads/soulsteads). Your existing agent runtimes and services remain separate.*

<a id="start-the-web-console"></a>
## Quickstart

**Bash** sets up Manager and starts your private web console. Run this as your own user in a Linux login session with systemd or from your macOS desktop. [System requirements](docs/service.md#first-install)

```bash
(set -o pipefail; curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash)
```

Open the printed address in a browser on the same machine. If the console asks for a one-time enrollment code, run the command printed by the installer on the Manager host, enter the code and create your owner login. Then sign in with your username and password. Older installations may use the existing private access or setup key instead. To check the install, open **Machines** and look for **local**. No agents are enrolled yet. [First sign-in and remote access](docs/service.md#first-sign-in)

**Install the CLI only** if you don't want to start a service yet. Bash downloads the same published Manager release as Homebrew, without a checkout or a compiler:

```bash
(set -o pipefail; curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/scripts/install-release.sh | bash)
```

Follow the printed PATH instructions if needed. Or install with Homebrew:

```sh
brew tap soulsteads/manager https://github.com/soulsteads/soulsteads-agent-manager.git
brew trust --formula soulsteads/manager/soulsteads-agent-manager
brew install soulsteads/manager/soulsteads-agent-manager
```

To set up the persistent user service, use the first Bash command above or [start the Homebrew-installed service](docs/service.md#homebrew-macos-and-linux). [All guides](docs/guide.md).

## See Agent Manager in action

Start in **Overview** in Agent inventory to see which machines are reporting and what needs a closer look. Here, one machine is unavailable and another reports a missing router configuration.

![Agent Manager's desktop overview shows two of three machines reporting, with an unavailable machine and a missing Model Router path flagged in the inventory.](assets/screenshots/agent-inventory-overview.webp)

### Before you restart a shared gateway

Say your support agent stopped replying. Open it in Manager to see which machine runs its gateway and which other registered agents share it. If you have permission to restart that Linux service, check with anyone whose work might be interrupted, then restart it from the console. Manager can confirm the service came back up; send a test message in the chat app to confirm the agent is actually responding.

### When an agent’s setup is spread across machines

If your release-notes agent works from a lab machine but its chat and board run elsewhere, open its inventory entry to see those registered pieces together. A missing configuration or an unreachable machine gives you a place to start without hunting through every host. You can start with one machine in read-only mode and add others when you need them.

<details>
<summary>See what one agent depends on</summary>

Open an agent to see its registered resources grouped by machine. This example shows the shared chat, board, router and skill registry used by the release-notes agent. These observations aren't a check that the apps are ready.

![The release-notes agent's desktop detail groups five registered resources across studio and lab, and calls out that field-kit could not report its inventory.](assets/screenshots/agent-inventory-dependencies.webp)

</details>

*Screenshots show demo data in Agent inventory.*

## Guides

- <a id="additional-machines"></a>[Connect another machine over SSH](docs/operations.md#additional-machines)
- <a id="node-helper"></a>[Choose which profiles and services to manage](docs/operations.md#node-helper)
- [Observe and control enrolled Docker containers](docs/containers.md)
- [Manage API and SSH credentials in Vault](docs/vault.md)
- [View or disable plugins for an enrolled Hermes profile](docs/operations.md#view-or-disable-a-hermes-plugin)
- [Back up discovered Hermes skills to private Skillstore](docs/skillstore-backup.md)
- <a id="connect-native-applications"></a>[Open Agent Messaging chat and other apps](docs/operations.md#connect-native-applications)
- [Import a Hermes profile or back up an Agent Home](docs/recovery.md)
- <a id="development-checks"></a>[Run development checks](docs/operations.md#development-checks)

[Apache 2.0](LICENSE)
