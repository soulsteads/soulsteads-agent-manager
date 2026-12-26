# Agent Manager guides

Agent Manager gives you one console to see your machines, agents and services. Start with a private local console; add machines and grants only when you need them.

## Start here

| I want to… | Follow this guide |
| --- | --- |
| Install Manager, sign in, and add my first profile | [Run Manager as a user service](service.md) |
| Use a downloaded archive or Debian package | [Packaged installation](packaged-install.md) |
| Run a console in the foreground from source | [Start the web console](operations.md#start-the-web-console) |
| Add another machine | [Connect additional machines](operations.md#additional-machines) |
| See releases, install a staged package or maintain a managed service | [Manage software](managed-software.md) |

## Manage your agents and services

- [Register Hermes across machines](operations.md#hermes-across-machines) and [install or update Hermes](hermes-install.md).
- [Register OpenClaw and inspect shared components](operations.md#openclaw-and-shared-components).
- [Check and control enrolled services](operations.md#service-status-and-control).
- [Connect native applications](operations.md#connect-native-applications), including chat.
- [Observe Docker containers](containers.md) and [track MCP servers](mcp-registry.md).
- [Monitor a self-hosted Hindsight server](hindsight.md).

## Protect access and data

- [Manage credentials in Vault](vault.md), including individual SSH approvals.
- [Install the disabled Skillstore plugin in a Hermes profile](hermes-skillstore-plugin.md).
- [Back up Hermes skills to a private Skillstore](skillstore-backup.md).
- [Onboard, migrate or recover an agent](recovery.md).

## Operate and extend Manager

Review the [node helper contract](operations.md#node-helper) before granting new actions. Use the [offline checks](operations.md#check-changes-before-restarting) before restarting, and see [development checks](operations.md#development-checks) for reproducible local qualification.

The guides describe current source behavior. Use the [official releases](https://github.com/soulsteads/soulsteads-agent-manager/releases) to choose a released build and check its version-specific documentation. Installation, service registration, actual agent activity and model availability are separate checks.
