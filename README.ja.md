# Soulsteads Agent Manager

🌐 [English](README.md) · [简体中文](README.zh-CN.md) · [Español](README.es.md) · [Português (Brasil)](README.pt-BR.md) · [日本語](README.ja.md) · [Deutsch](README.de.md) · [Bahasa Indonesia](README.id.md) · [Русский](README.ru.md) · [Français](README.fr.md)

<!-- English source: README.md at 7d47eb569e73af16c2db87c9ba54f5eebc7790c2 (blob 698930abf7d823b48f1f34e1161d39aff0029375). -->

この翻訳は閲覧用です。英語版 README が正本です。ドキュメントや実際の画面は英語の場合があります。

![Agent Manager — エージェントの稼働場所を把握。](assets/masthead.svg)

[![ライセンス：Apache 2.0](https://img.shields.io/badge/license-Apache%202.0-blue)](LICENSE)
[![GitHub Actions のチェック](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-informational?logo=rust)](Cargo.toml)

[![最新 GitHub リリース](https://img.shields.io/github/v/release/soulsteads/soulsteads-agent-manager)](https://github.com/soulsteads/soulsteads-agent-manager/releases/latest)
![状態：初期リリース](https://img.shields.io/badge/status-early%20release-yellow)

**AI エージェントを一か所で管理。**

Agent Manager は、マシンをまたいで稼働する Hermes、OpenClaw、Soulsteads のエージェントをチームで扱うためのセルフホスト型 Web コンソールです。登録されたエージェントの稼働場所や不足しているリソースを確認し、サービスを再起動する前に、それを共有しているエージェントを把握できます。各マシンが閲覧・操作できる範囲を決め、Manager がなくてもエージェントは稼働し続けます。

**[はじめる](#quickstart) · [開始前の確認](#before-you-start) · [インベントリを見る](#see-agent-manager-in-action) · [すべてのガイド](docs/guide.md)**

<a id="see-agent-manager-in-action"></a>
## Agent Manager の実際の画面

Agent inventory の **Overview**（概要）から、どのマシンが情報を報告しているか、さらに調べるべき箇所はどこかを確認します。この例では、1 台が利用できず、もう 1 台ではルーターの設定が不足しています。

![Agent Manager のデスクトップ概要。3 台のうち 2 台が情報を報告し、利用できないマシンと Model Router の不足しているパスがインベントリに表示されている。](assets/screenshots/agent-inventory-overview.webp)

*スクリーンショットは Agent inventory のデモデータです。*

<a id="what-you-can-do"></a>
## できること

- **エージェントの依存先を確認する。** 登録済みのマシン、サービス、設定リソースをまとめて確認できます。
- **サービスの再起動を計画する。** ゲートウェイを共有しているエージェントを確認し、権限を持つ操作だけを実行します。
- **小さく始める。** まず 1 台を読み取り専用で登録し、必要に応じて別のマシンや許可された操作を追加します。

<a id="before-you-restart-a-shared-gateway"></a>
### 共有ゲートウェイを再起動する前に

たとえばサポート担当エージェントが返信しなくなったとします。Manager でそのエージェントを開き、どのマシンでゲートウェイが動いていて、他にどの登録済みエージェントが共有しているかを確認します。その Linux サービスを再起動する権限がある場合は、作業が中断される可能性のある関係者に確認してからコンソールで再起動します。Manager でサービスの再起動は確認できますが、エージェントが実際に応答するかはチャットアプリからテストメッセージを送って確認します。

<a id="when-an-agents-setup-is-spread-across-machines"></a>
### エージェントの構成が複数のマシンにまたがる場合

リリースノート担当エージェントがラボのマシンで作業し、チャットやタスクボードが別の場所で稼働している場合は、インベントリの登録項目を開くことで、それらの登録済みコンポーネントをまとめて確認できます。設定の不足や到達できないマシンがわかれば、すべてのホストを探し回らずに調査を始められます。まず 1 台を読み取り専用で登録し、必要なときに追加できます。

<details>
<summary>エージェントの依存するリソースを見る</summary>

エージェントを開くと、登録済みのリソースがマシンごとにまとめられます。この例は、リリースノート担当エージェントが利用する共有チャット、ボード、ルーター、スキルレジストリを示しています。これらの観測結果は、各アプリが利用可能な状態かどうかの確認ではありません。

![リリースノート担当エージェントのデスクトップ詳細画面。studio と lab にまたがる登録済みの 5 リソースをまとめ、field-kit がインベントリを報告できなかったことを示している。](assets/screenshots/agent-inventory-dependencies.webp)

</details>

<a id="before-you-start"></a>
## 開始前の確認

- **適切なツールを選ぶ：** 1 つのコーディングエージェントとチャットしたいだけなら、[Agent Messaging](https://github.com/soulsteads/soulsteads-agent-messaging) から始めてください。複数のマシンにまたがる登録済みエージェントの閲覧・管理が必要になったら Manager を追加します。
- **最初のインベントリは空です：** 初回インストールで作成されるのはローカルコンソールだけで、自動検出や登録は行われません。ログインしたら[最初のプロファイルを追加](docs/service.md#add-your-first-profile)してください。
- **対応プラットフォーム：** Linux（glibc 2.39 以上、systemd ユーザーセッション）または macOS（デスクトップセッション）、x86-64 と ARM64 に対応。Bash、curl、OpenSSL が必要です。Windows 用パッケージは公開されていません。

<a id="start-the-web-console"></a>
<a id="quickstart"></a>
## クイックスタート

**Bash** は公開チェックサムを検証した最新の公式安定版をインストールし、プライベートな Web コンソールを起動します。`sudo` は使わず、自分のユーザーで実行してください。[インストーラーを確認](install.sh) · [システム要件](docs/service.md#first-install)

```bash
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash
```

同じコマンドを再実行すると、`~/.soulsteads/bin` の既存 CLI を更新できます。既存の設定は保持され、停止中のサービスは起動しません。

[v0.3.0](docs/service.md#create-your-first-owner): 対応ビルドでは最初の所有者をユーザー名とパスワードで設定できます。SSH 用のプライベート端末手順はガイドを参照してください。

公開済みの特定のバージョンを選択するか、公式 main をビルドするには、[インストールモード](docs/service.md#choose-what-to-install)を参照してください。

表示されたアドレスを同じマシンのブラウザーで開き、画面の案内に従います：

- **Access key:** インストーラーが案内したパスにある秘密のキーを使います。他者に公開しないでください。公開リリース v0.2.0を新規インストールすると、この案内が表示されます。
- **One-time enrollment code:** Manager のホストでインストーラーが表示したコマンドを実行します。ブラウザーにコードを入力してオーナーアカウントを作成し、ユーザー名とパスワードでログインします。パスワードはパスワードマネージャーに保存してください。このログイン方式にはパスワードのリセットやローテーションがまだありません。
- **Private setup key:** 古いインストールでこの案内が表示された場合は、[初回ログインガイド](docs/service.md#first-sign-in)に従ってアカウントを設定してください。

詳細は[初回ログインとリモートアクセス](docs/service.md#first-sign-in)を参照してください。

**最初の成功確認：** ログインして **Machines** を開き、**local** とその **console** リソースを探します。これでコンソールが稼働していることは確認できますが、エージェントが登録済みまたは準備完了であることの証明ではありません。

まだサービスを起動したくない場合は、**CLI のみをインストール**してください。Bash は最新の公式安定版をダウンロードします。チェックアウトやコンパイラーは不要です。Homebrew が固定するバージョンと異なる場合があります：

```bash
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash -s -- --cli-only
```

必要に応じて、表示された PATH の設定に従ってください。Homebrew でもインストールできます：

```sh
brew tap soulsteads/manager https://github.com/soulsteads/soulsteads-agent-manager.git
brew trust --formula soulsteads/manager/soulsteads-agent-manager
brew install soulsteads/manager/soulsteads-agent-manager
```

永続的なユーザーサービスを設定するには、上記の最初の Bash コマンドを使用するか、[Homebrew でインストールしたサービスを起動](docs/service.md#homebrew-macos-and-linux)してください。[すべてのガイド](docs/guide.md)。

*[Soulsteads のチームエージェント基盤](https://github.com/soulsteads/soulsteads)の一部です。[製品一覧を見る](https://github.com/soulsteads/soulsteads#what-you-can-do)。既存のエージェント実行環境とサービスは独立したままです。*

<a id="guides"></a>
## ガイド

- <a id="additional-machines"></a>[SSH で別のマシンを接続](docs/operations.md#additional-machines)
- <a id="node-helper"></a>[管理するプロファイルとサービスを選択](docs/operations.md#node-helper)
- [登録済み Docker コンテナを観測・操作](docs/containers.md)
- [Vault で API および SSH の認証情報を管理](docs/vault.md)
- [登録済み Hermes プロファイルのプラグインを確認・無効化](docs/operations.md#view-or-disable-a-hermes-plugin)
- [検出された Hermes スキルをプライベート Skillstore にバックアップ](docs/skillstore-backup.md)
- <a id="connect-native-applications"></a>[Agent Messaging のチャットやほかのアプリを開く](docs/operations.md#connect-native-applications)
- [Hermes プロファイルをインポート、または Agent Home をバックアップ](docs/recovery.md)
- <a id="development-checks"></a>[開発用チェックを実行](docs/operations.md#development-checks)

[Apache 2.0](LICENSE)

<!-- Soulsteads project concept and direction: Scott Glover (scottgl@gmail.com). -->
