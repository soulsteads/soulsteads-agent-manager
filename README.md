# Soulsteads Agent Manager

🌐 [English](README.md) · [简体中文](README.zh-CN.md) · [Español](README.es.md) · [Português (Brasil)](README.pt-BR.md) · [日本語](README.ja.md) · [Deutsch](README.de.md) · [Bahasa Indonesia](README.id.md) · [Русский](README.ru.md) · [Français](README.fr.md)

![Agent Manager — See where your agents run.](assets/masthead.svg)

[![License: Apache 2.0](https://img.shields.io/badge/license-Apache%202.0-blue)](LICENSE)
[![GitHub Actions checks](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-informational?logo=rust)](Cargo.toml)

[![Latest GitHub release](https://img.shields.io/github/v/release/soulsteads/soulsteads-agent-manager)](https://github.com/soulsteads/soulsteads-agent-manager/releases/latest)
![Status: early release](https://img.shields.io/badge/status-early%20release-yellow)

**Manage your AI agents from one place.**

Agent Manager gives your team a self-hosted web console for Hermes, OpenClaw and Soulsteads agents across machines. See where enrolled agents run, identify missing resources, and check which agents share a service before you restart it. Each machine decides what you can see and control, and your agents keep running without Manager.

**[Get started](#quickstart) · [Before you start](#before-you-start) · [See the inventory](#see-agent-manager-in-action) · [All guides](docs/guide.md)**

## See Agent Manager in action

Start in **Overview** in Agent inventory to see which machines are reporting and what needs a closer look. Here, one machine is unavailable and another reports a missing router configuration.

![Agent Manager's desktop overview shows two of three machines reporting, with an unavailable machine and a missing Model Router path flagged in the inventory.](assets/screenshots/agent-inventory-overview.webp)

*Screenshots show demo data in Agent inventory.*

## What you can do

- **Find an agent’s dependencies.** See its registered machines, services and configuration resources together.
- **Plan a service restart.** Check the agents that share a gateway and use only controls you have permission to operate.
- **Start small.** Enroll one machine in read-only mode, then add other machines or authorized controls when needed.

### Before you restart a shared gateway

Say your support agent stopped replying. Open it in Manager to see which machine runs its gateway and which other registered agents share it. If you have permission to restart that Linux service, check with anyone whose work might be interrupted, then restart it from the console. Manager can confirm the service came back up; send a test message in the chat app to confirm the agent is actually responding.

### When an agent’s setup is spread across machines

If your release-notes agent works from a lab machine but its chat and board run elsewhere, open its inventory entry to see those registered pieces together. A missing configuration or an unreachable machine gives you a place to start without hunting through every host. You can start with one machine in read-only mode and add others when you need them.

<details>
<summary>See what one agent depends on</summary>

Open an agent to see its registered resources grouped by machine. This example shows the shared chat, board, router and skill registry used by the release-notes agent. These observations aren't a check that the apps are ready.

![The release-notes agent's desktop detail groups five registered resources across studio and lab, and calls out that field-kit could not report its inventory.](assets/screenshots/agent-inventory-dependencies.webp)

</details>

## Before you start

- **Choose the right tool:** if you only want to chat with one coding agent, start with [Agent Messaging](https://github.com/soulsteads/soulsteads-agent-messaging). Add Manager when you need to see and manage enrolled agents across machines.
- **Expect an empty inventory:** the first install creates the local console, not automatic discovery or enrollment. After signing in, [add your first profile](docs/service.md#add-your-first-profile).
- **Check your platform:** Linux (glibc 2.39+, systemd user session) or macOS (desktop session), on x86-64 and ARM64; Bash, curl and OpenSSL. No Windows package is published.

<a id="start-the-web-console"></a>
## Quickstart

Install the latest stable official release, verify its published checksums, and start a private local web console. Run this as your own user. [Inspect the installer](install.sh) · [System requirements](docs/service.md#first-install)

**Linux compatibility**

- **Tested:** Debian 13 and Arch Linux (x86-64), installing stable v0.2.0 with `--cli-only`.
- **Requirements:** glibc 2.39 or newer, Bash, curl, tar and checksum tools. Ubuntu 24.04+ and Debian 13 meet this glibc requirement; no DEB or package manager needed. Full setup also needs OpenSSL and a systemd user session. The prebuilt archive targets glibc, not Alpine’s musl.
- **Omarchy:** Its Arch base should work with these requirements; desktop and systemd user-service behavior have not been directly tested.

```bash
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash
```

Rerun the same command to update the existing CLI in `~/.soulsteads/bin` without recreating your private configuration. Only a matching running Linux user service is restarted; a stopped service stays stopped.

To select an exact released version or build official main, see [installation modes](docs/service.md#choose-what-to-install).

To install an explicitly selected prerelease before all platforms are published, use `--version vX.Y.Z` with `jq` installed. The selected archive must be available and checksum-verified; the default stable installer still requires a complete release.

Open the printed address in a browser on the same machine and follow the prompt you see:

- **Username and password (v0.3.0 and supporting builds):** open the private setup launcher printed by the installer to create your first owner account. On SSH or without a local browser, [create the owner in a private host terminal](docs/service.md#create-your-first-owner), then sign in normally. No manually entered enrollment code is needed for either path.
- **Access key:** Use the private key at the path printed by the installer. Keep it private. This is the prompt on a fresh install of release v0.2.0.
- **Optional one-time enrollment code:** If you explicitly choose code-based setup, on the Manager host, run the command printed by the installer. In the browser, enter the code, create your owner login, and sign in with your username and password. Save the password in a password manager: password reset and rotation are not yet provided for this login.
- **Private setup key:** If an older installation shows this prompt, follow the [first sign-in guide](docs/service.md#first-sign-in) to set up your account.

See [first sign-in and remote access](docs/service.md#first-sign-in) for more details.

**First success:** sign in, open **Machines**, and look for **local** with its **console** resource. This confirms the console is running, not that an agent is enrolled or ready.

For a local console in a container or without a desktop or systemd user session, [prepare Manager and start it in the foreground](docs/service.md#if-the-service-installer-cannot-start).

**Install the CLI only** without a checkout or compiler. The latest stable official release may differ from the version pinned by Homebrew.

```bash
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash -s -- --cli-only
```

Follow the printed PATH instructions if needed. Or install with Homebrew:

```sh
brew tap soulsteads/manager https://github.com/soulsteads/soulsteads-agent-manager.git
brew trust --formula soulsteads/manager/soulsteads-agent-manager
brew install soulsteads/manager/soulsteads-agent-manager
```

To set up the persistent user service, use the first Bash command above or [start the Homebrew-installed service](docs/service.md#homebrew-macos-and-linux). [All guides](docs/guide.md).

*Part of [Soulsteads team agent infrastructure](https://github.com/soulsteads/soulsteads). [See the full product lineup](https://github.com/soulsteads/soulsteads#what-you-can-do). Your existing agent runtimes and services remain separate.*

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

<!-- Soulsteads project concept and direction: Scott Glover (scottgl@gmail.com). -->
