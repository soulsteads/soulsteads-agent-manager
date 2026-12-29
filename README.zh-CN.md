# Soulsteads Agent Manager

🌐 [English](README.md) · [简体中文](README.zh-CN.md) · [Español](README.es.md) · [Português (Brasil)](README.pt-BR.md) · [日本語](README.ja.md) · [Deutsch](README.de.md) · [Bahasa Indonesia](README.id.md) · [Русский](README.ru.md) · [Français](README.fr.md)

<!-- English source: README.md at 7d47eb569e73af16c2db87c9ba54f5eebc7790c2 (blob 698930abf7d823b48f1f34e1161d39aff0029375). -->

本译文仅用于阅读参考；英文 README 为权威版本。文档及实际界面可能仍为英文。

![Agent Manager — 查看智能体在哪里运行。](assets/masthead.svg)

[![许可证：Apache 2.0](https://img.shields.io/badge/license-Apache%202.0-blue)](LICENSE)
[![GitHub Actions 检查](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-informational?logo=rust)](Cargo.toml)

[![最新 GitHub 版本](https://img.shields.io/github/v/release/soulsteads/soulsteads-agent-manager)](https://github.com/soulsteads/soulsteads-agent-manager/releases/latest)
![状态：早期发布](https://img.shields.io/badge/status-early%20release-yellow)

**在一个地方管理你的 AI 智能体。**

Agent Manager 为团队提供自托管的 Web 控制台，用于查看跨机器运行的 Hermes、OpenClaw 和 Soulsteads 智能体。你可以找到已登记的智能体、识别缺失的资源，并在重启某项服务前确认哪些智能体与它共享服务。每台机器自行决定可查看和控制的范围；即使没有 Manager，智能体也会继续运行。

**[快速开始](#quickstart) · [开始之前](#before-you-start) · [查看资产清单](#see-agent-manager-in-action) · [全部指南](docs/guide.md)**

<a id="see-agent-manager-in-action"></a>
## Agent Manager 实际效果

从 Agent inventory 的 **Overview**（概览）入手，查看哪些机器正在上报，以及哪些情况需要进一步检查。示例中，一台机器不可用，另一台报告路由器配置缺失。

![Agent Manager 桌面概览显示三台机器中有两台正在上报，并在清单中标出不可用的机器和缺失的 Model Router 路径。](assets/screenshots/agent-inventory-overview.webp)

*截图为 Agent inventory 中的演示数据。*

<a id="what-you-can-do"></a>
## 你可以做什么

- **查看智能体的依赖项。** 汇总查看其已登记的机器、服务和配置资源。
- **规划服务重启。** 查看共享网关的智能体，只使用你有权限操作的控制项。
- **从小规模开始。** 先以只读模式登记一台机器，再按需添加机器或获得授权的控制操作。

<a id="before-you-restart-a-shared-gateway"></a>
### 重启共享网关之前

假设支持智能体停止回复。在 Manager 中打开其条目，确认网关在哪台机器运行，以及哪些其他已登记的智能体也在使用它。如果你有权重启该 Linux 服务，先与可能受到影响的工作负责人确认，然后从控制台执行重启。Manager 可以确认服务是否重新启动；再在聊天应用中发送一条测试消息，确认智能体确实恢复回复。

<a id="when-an-agents-setup-is-spread-across-machines"></a>
### 智能体的配置分布在多台机器时

如果发布说明智能体在实验室机器上工作，但聊天服务和任务板在其他主机运行，打开其清单条目即可集中查看这些登记的组件。缺失的配置或无法访问的机器给你提供排查起点，不必逐台主机查找。你可以先只读登记一台机器，必要时再添加其他机器。

<details>
<summary>查看一个智能体依赖的资源</summary>

打开智能体可按机器查看其已登记资源。示例展示了发布说明智能体使用的共享聊天、任务板、路由器和技能注册库。这些观测结果并不能证明应用已就绪。

![发布说明智能体的桌面详情将 studio 与 lab 上的五项已登记资源分组，并提示 field-kit 无法上报清单。](assets/screenshots/agent-inventory-dependencies.webp)

</details>

<a id="before-you-start"></a>
## 开始之前

- **选择适合的工具：** 如果只需要与一个编程智能体聊天，先使用 [Agent Messaging](https://github.com/soulsteads/soulsteads-agent-messaging)。需要查看和管理跨机器的已登记智能体时再加入 Manager。
- **初始清单为空：** 首次安装仅创建本地控制台，不会自动发现或登记。登录后，[添加第一个配置实例](docs/service.md#add-your-first-profile)。
- **确认平台：** Linux（glibc 2.39+，systemd 用户会话）或 macOS（桌面会话），支持 x86-64 和 ARM64；需要 Bash、curl 和 OpenSSL。未发布 Windows 安装包。

<a id="start-the-web-console"></a>
<a id="quickstart"></a>
## 快速开始

**Bash** 安装核对公开校验和后的最新官方稳定版并启动私有 Web 控制台。请使用自己的用户身份运行，不要使用 `sudo`。[查看安装脚本](install.sh) · [系统要求](docs/service.md#first-install)

```bash
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash
```

再次运行同一命令即可更新 `~/.soulsteads/bin` 中已有的 CLI。现有配置会保留，不会启动已停止的服务。

[v0.3.0](docs/service.md#create-your-first-owner): 支持该功能的版本可使用用户名和密码创建首个账户；指南说明通过 SSH 使用私密终端完成设置的方法。

若要选择指定的发布版本或构建官方 main，请参阅[安装模式](docs/service.md#choose-what-to-install)。

在同一台机器上，用浏览器打开安装器打印的地址，并根据看到的提示操作：

- **Access key:** 使用安装器打印的路径中的私有密钥，妥善保管。v0.2.0 发布版本全新安装时会显示此提示。
- **One-time enrollment code:** 在 Manager 主机上运行安装器打印的命令，在浏览器中输入验证码、创建所有者账户，再用用户名和密码登录。请把密码保存在密码管理器中：该登录方式尚不支持密码重置或轮换。
- **Private setup key:** 如果旧安装显示此提示，请根据[首次登录指南](docs/service.md#first-sign-in)设置账户。

更多详情见[首次登录和远程访问](docs/service.md#first-sign-in)。

**首次确认成功：** 登录后打开 **Machines**，寻找 **local** 及其 **console** 资源。这只能确认控制台正在运行，不能证明智能体已登记或就绪。

如果暂时不想启动服务，可以**只安装 CLI**。Bash 会下载最新官方稳定版，无需克隆代码库或安装编译器。Homebrew 可能固定在其他版本：

```bash
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash -s -- --cli-only
```

如有需要，按打印的 PATH 提示操作。也可以使用 Homebrew 安装：

```sh
brew tap soulsteads/manager https://github.com/soulsteads/soulsteads-agent-manager.git
brew trust --formula soulsteads/manager/soulsteads-agent-manager
brew install soulsteads/manager/soulsteads-agent-manager
```

要设置持久的用户服务，请使用上面的第一条 Bash 命令，或[启动由 Homebrew 安装的服务](docs/service.md#homebrew-macos-and-linux)。[全部指南](docs/guide.md)。

*属于 [Soulsteads 团队智能体基础设施](https://github.com/soulsteads/soulsteads)。[查看全部产品](https://github.com/soulsteads/soulsteads#what-you-can-do)。现有的智能体运行时和服务仍保持独立。*

<a id="guides"></a>
## 指南

- <a id="additional-machines"></a>[通过 SSH 连接另一台机器](docs/operations.md#additional-machines)
- <a id="node-helper"></a>[选择要管理的配置实例和服务](docs/operations.md#node-helper)
- [查看和控制已登记的 Docker 容器](docs/containers.md)
- [在 Vault 中管理 API 和 SSH 凭据](docs/vault.md)
- [查看或禁用已登记 Hermes 配置实例的插件](docs/operations.md#view-or-disable-a-hermes-plugin)
- [将发现的 Hermes 技能备份至私有 Skillstore](docs/skillstore-backup.md)
- <a id="connect-native-applications"></a>[打开 Agent Messaging 聊天与其他应用](docs/operations.md#connect-native-applications)
- [导入 Hermes 配置实例或备份 Agent Home](docs/recovery.md)
- <a id="development-checks"></a>[运行开发检查](docs/operations.md#development-checks)

[Apache 2.0](LICENSE)

<!-- Soulsteads project concept and direction: Scott Glover (scottgl@gmail.com). -->
