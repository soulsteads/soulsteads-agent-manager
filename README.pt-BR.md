# Soulsteads Agent Manager

🌐 [English](README.md) · [简体中文](README.zh-CN.md) · [Español](README.es.md) · [Português (Brasil)](README.pt-BR.md) · [日本語](README.ja.md) · [Deutsch](README.de.md) · [Bahasa Indonesia](README.id.md) · [Русский](README.ru.md) · [Français](README.fr.md)

<!-- English source: README.md at 7d47eb569e73af16c2db87c9ba54f5eebc7790c2 (blob 698930abf7d823b48f1f34e1161d39aff0029375). -->

Esta tradução facilita a leitura; o README em inglês é a versão canônica. A documentação e a interface podem estar em inglês.

![Agent Manager — Veja onde seus agentes estão em execução.](assets/masthead.svg)

[![Licença: Apache 2.0](https://img.shields.io/badge/license-Apache%202.0-blue)](LICENSE)
[![Verificações do GitHub Actions](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-informational?logo=rust)](Cargo.toml)

[![Última versão do GitHub](https://img.shields.io/github/v/release/soulsteads/soulsteads-agent-manager)](https://github.com/soulsteads/soulsteads-agent-manager/releases/latest)
![Status: versão inicial](https://img.shields.io/badge/status-early%20release-yellow)

**Gerencie seus agentes de IA em um só lugar.**

Agent Manager oferece à sua equipe um console web auto-hospedado para agentes Hermes, OpenClaw e Soulsteads distribuídos em várias máquinas. Veja onde os agentes cadastrados estão em execução, identifique recursos ausentes e confira quais agentes compartilham um serviço antes de reiniciá-lo. Cada máquina determina o que você pode visualizar e controlar, e seus agentes continuam funcionando sem o Manager.

**[Comece aqui](#quickstart) · [Antes de começar](#before-you-start) · [Veja o inventário](#see-agent-manager-in-action) · [Todos os guias](docs/guide.md)**

<a id="see-agent-manager-in-action"></a>
## Agent Manager em ação

Comece em **Overview**, no Agent inventory, para ver quais máquinas estão enviando informações e o que exige uma análise mais cuidadosa. Neste exemplo, uma máquina está indisponível e outra informa que falta a configuração do roteador.

![Visão geral do Agent Manager no desktop, com duas de três máquinas enviando informações e indicação de uma máquina indisponível e de um caminho ausente do Model Router no inventário.](assets/screenshots/agent-inventory-overview.webp)

*As capturas exibem dados de demonstração no Agent inventory.*

<a id="what-you-can-do"></a>
## O que você pode fazer

- **Localizar as dependências de um agente.** Veja em conjunto as máquinas, os serviços e os recursos de configuração cadastrados.
- **Planejar a reinicialização de um serviço.** Confira quais agentes compartilham um gateway e use somente os controles que você tem permissão para operar.
- **Começar aos poucos.** Cadastre uma máquina no modo somente leitura e acrescente outras máquinas ou controles autorizados conforme a necessidade.

<a id="before-you-restart-a-shared-gateway"></a>
### Antes de reiniciar um gateway compartilhado

Imagine que seu agente de suporte parou de responder. Abra-o no Manager para ver em qual máquina o gateway está em execução e quais outros agentes cadastrados o compartilham. Se você tiver permissão para reiniciar esse serviço Linux, consulte antes as pessoas cujo trabalho possa ser interrompido e só então reinicie-o pelo console. O Manager pode confirmar que o serviço voltou a funcionar; envie uma mensagem de teste pelo aplicativo de chat para confirmar que o agente realmente responde.

<a id="when-an-agents-setup-is-spread-across-machines"></a>
### Quando a configuração de um agente está distribuída entre máquinas

Se o agente de notas de versão trabalha em uma máquina de laboratório, mas o chat e o quadro de tarefas ficam em outros hosts, abra sua entrada no inventário para ver em conjunto esses componentes cadastrados. Uma configuração ausente ou uma máquina inacessível oferece um ponto de partida sem precisar procurar em todos os hosts. Você pode começar com uma máquina no modo somente leitura e adicionar outras quando precisar.

<details>
<summary>Veja de quais recursos um agente depende</summary>

Abra um agente para ver seus recursos cadastrados agrupados por máquina. O exemplo mostra o chat, o quadro, o roteador e o registro de habilidades compartilhados pelo agente de notas de versão. Essas observações não comprovam que os aplicativos estão prontos.

![O detalhe do agente de notas de versão no desktop agrupa cinco recursos cadastrados em studio e lab e informa que field-kit não conseguiu enviar seu inventário.](assets/screenshots/agent-inventory-dependencies.webp)

</details>

<a id="before-you-start"></a>
## Antes de começar

- **Escolha a ferramenta certa:** se você só precisa conversar com um agente de programação, comece com [Agent Messaging](https://github.com/soulsteads/soulsteads-agent-messaging). Acrescente o Manager quando precisar visualizar e gerenciar agentes cadastrados em várias máquinas.
- **O inventário começa vazio:** a primeira instalação cria o console local, sem descoberta ou cadastro automáticos. Depois de entrar, [adicione o primeiro perfil](docs/service.md#add-your-first-profile).
- **Confira sua plataforma:** Linux (glibc 2.39+, sessão de usuário do systemd) ou macOS (sessão de desktop), em x86-64 e ARM64; Bash, curl e OpenSSL. Não há pacote publicado para Windows.

<a id="start-the-web-console"></a>
<a id="quickstart"></a>
## Início rápido

**Bash** instala a versão estável oficial mais recente após verificar as somas publicadas e inicia seu console web privado. Execute com seu próprio usuário, sem `sudo`. [Inspecione o instalador](install.sh) · [Requisitos do sistema](docs/service.md#first-install)

```bash
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash
```

Execute novamente o mesmo comando para atualizar a CLI em `~/.soulsteads/bin`. A configuração existente é preservada; um serviço parado não é iniciado.

[v0.3.0](docs/service.md#create-your-first-owner): As versões compatíveis permitem criar a primeira conta com nome de usuário e senha; o guia explica a opção de terminal privado para SSH.

Para escolher uma versão publicada específica ou compilar a main oficial, consulte [os modos de instalação](docs/service.md#choose-what-to-install).

Abra o endereço exibido em um navegador na mesma máquina e siga a instrução que aparecer:

- **Access key:** use a chave privada no caminho informado pelo instalador. Mantenha-a em sigilo. Essa é a instrução exibida em uma instalação nova da versão v0.2.0.
- **One-time enrollment code:** no host do Manager, execute o comando informado pelo instalador. No navegador, digite o código, crie sua conta de proprietário e entre com usuário e senha. Guarde a senha em um gerenciador de senhas: ainda não há redefinição ou rotação de senha para esse login.
- **Private setup key:** se uma instalação mais antiga exibir essa instrução, siga o [guia de primeiro login](docs/service.md#first-sign-in) para configurar a conta.

Consulte [primeiro login e acesso remoto](docs/service.md#first-sign-in) para saber mais.

**Primeira confirmação de sucesso:** entre, abra **Machines** e procure **local** com seu recurso **console**. Isso confirma que o console está em execução, não que algum agente esteja cadastrado ou pronto.

**Instale somente a CLI** se ainda não quiser iniciar um serviço. Bash baixa a versão estável oficial mais recente, sem checkout do repositório nem compilador. O Homebrew pode fixar outra versão:

```bash
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash -s -- --cli-only
```

Se necessário, siga as instruções de PATH exibidas. Ou instale com Homebrew:

```sh
brew tap soulsteads/manager https://github.com/soulsteads/soulsteads-agent-manager.git
brew trust --formula soulsteads/manager/soulsteads-agent-manager
brew install soulsteads/manager/soulsteads-agent-manager
```

Para configurar o serviço de usuário persistente, use o primeiro comando Bash acima ou [inicie o serviço instalado pelo Homebrew](docs/service.md#homebrew-macos-and-linux). [Todos os guias](docs/guide.md).

*Parte da [infraestrutura de equipes de agentes Soulsteads](https://github.com/soulsteads/soulsteads). [Veja todos os produtos](https://github.com/soulsteads/soulsteads#what-you-can-do). Seus ambientes de execução de agentes e serviços existentes continuam independentes.*

<a id="guides"></a>
## Guias

- <a id="additional-machines"></a>[Conecte outra máquina via SSH](docs/operations.md#additional-machines)
- <a id="node-helper"></a>[Escolha quais perfis e serviços gerenciar](docs/operations.md#node-helper)
- [Observe e controle contêineres Docker cadastrados](docs/containers.md)
- [Gerencie credenciais de API e SSH no Vault](docs/vault.md)
- [Visualize ou desative plugins de um perfil Hermes cadastrado](docs/operations.md#view-or-disable-a-hermes-plugin)
- [Faça backup de habilidades Hermes descobertas no Skillstore privado](docs/skillstore-backup.md)
- <a id="connect-native-applications"></a>[Abra o chat do Agent Messaging e outros aplicativos](docs/operations.md#connect-native-applications)
- [Importe um perfil Hermes ou faça backup de um Agent Home](docs/recovery.md)
- <a id="development-checks"></a>[Execute as verificações de desenvolvimento](docs/operations.md#development-checks)

[Apache 2.0](LICENSE)

<!-- Soulsteads project concept and direction: Scott Glover (scottgl@gmail.com). -->
