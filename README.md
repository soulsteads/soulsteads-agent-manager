# Soulsteads Agent Manager

![Agent Manager — See where your agents run.](assets/masthead.svg)

[![License: Apache 2.0](https://img.shields.io/badge/license-Apache%202.0-blue)](LICENSE)
[![GitHub Actions checks](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-informational?logo=rust)](Cargo.toml)

**Manage Hermes, OpenClaw and Soulsteads agents across machines from one private web console.** If a gateway needs a restart, check which agents share it before you interrupt them. You can see where each enrolled agent runs and manage services you have access to without opening a terminal on every machine.

Each machine decides what you can see and control. Your agents keep running without Manager.

<a id="start-the-web-console"></a>
## Quickstart

**Bash** sets up Manager and starts your private web console. Run this on Linux or macOS as your own user:

```bash
(installer=$(mktemp) && trap 'rm -f -- "$installer"' EXIT && curl -qfsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh -o "$installer" && bash -s < "$installer")
```

Open the printed address and use the key from the private file it points to. [First sign-in](docs/service.md#first-sign-in) · [System requirements](docs/service.md#first-install)

**Homebrew** installs the CLI without starting a service:

```sh
brew tap soulsteads/manager https://github.com/soulsteads/soulsteads-agent-manager.git
brew trust --formula soulsteads/manager/soulsteads-agent-manager
brew install soulsteads/manager/soulsteads-agent-manager
```

[Start the Homebrew-installed service](docs/service.md#homebrew-macos-and-linux) · [All guides](docs/guide.md)

## Guides

- <a id="additional-machines"></a>[Connect another machine over SSH](docs/operations.md#additional-machines)
- <a id="node-helper"></a>[Choose which profiles and services to manage](docs/operations.md#node-helper)
- [Observe and control enrolled Docker containers](docs/containers.md)
- [Manage API and SSH credentials in Vault](docs/vault.md)
- [Back up discovered Hermes skills to private Skillstore](docs/skillstore-backup.md)
- <a id="connect-native-applications"></a>[Open Agent Messaging chat and other apps](docs/operations.md#connect-native-applications)
- [Import a Hermes profile or back up an Agent Home](docs/recovery.md)
- <a id="development-checks"></a>[Run development checks](docs/operations.md#development-checks)

[Apache 2.0](LICENSE)
