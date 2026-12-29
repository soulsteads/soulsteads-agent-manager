# Soulsteads Agent Manager

🌐 [English](README.md) · [简体中文](README.zh-CN.md) · [Español](README.es.md) · [Português (Brasil)](README.pt-BR.md) · [日本語](README.ja.md) · [Deutsch](README.de.md) · [Bahasa Indonesia](README.id.md) · [Русский](README.ru.md) · [Français](README.fr.md)

<!-- English source: README.md at 7d47eb569e73af16c2db87c9ba54f5eebc7790c2 (blob 698930abf7d823b48f1f34e1161d39aff0029375). -->

Перевод предназначен для удобства чтения; каноническая версия — английский README. Документация и интерфейс могут оставаться на английском.

![Agent Manager — узнайте, где работают ваши агенты.](assets/masthead.svg)

[![Лицензия: Apache 2.0](https://img.shields.io/badge/license-Apache%202.0-blue)](LICENSE)
[![Проверки GitHub Actions](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-informational?logo=rust)](Cargo.toml)

[![Последний релиз GitHub](https://img.shields.io/github/v/release/soulsteads/soulsteads-agent-manager)](https://github.com/soulsteads/soulsteads-agent-manager/releases/latest)
![Статус: ранний релиз](https://img.shields.io/badge/status-early%20release-yellow)

**Управляйте ИИ-агентами из одного места.**

Agent Manager предоставляет вашей команде самостоятельно размещаемую веб-консоль для агентов Hermes, OpenClaw и Soulsteads на разных машинах. Вы можете увидеть, где работают зарегистрированные агенты, определить недостающие ресурсы и проверить, какие агенты используют общий сервис, прежде чем его перезапустить. Каждая машина определяет доступные вам возможности просмотра и управления; ваши агенты продолжают работать и без Manager.

**[Начало работы](#quickstart) · [Перед началом](#before-you-start) · [Посмотреть инвентарь](#see-agent-manager-in-action) · [Все руководства](docs/guide.md)**

<a id="see-agent-manager-in-action"></a>
## Agent Manager в действии

Откройте раздел **Overview** в Agent inventory, чтобы увидеть, какие машины отправляют сведения и что стоит изучить подробнее. В этом примере одна машина недоступна, а другая сообщает об отсутствии конфигурации маршрутизатора.

![Обзор Agent Manager на компьютере показывает, что две из трёх машин передают сведения; в инвентаре отмечены недоступная машина и отсутствующий путь Model Router.](assets/screenshots/agent-inventory-overview.webp)

*На снимках экрана демонстрационные данные Agent inventory.*

<a id="what-you-can-do"></a>
## Что можно делать

- **Найти зависимости агента.** Просматривайте зарегистрированные машины, сервисы и ресурсы конфигурации вместе.
- **Спланировать перезапуск сервиса.** Проверьте, какие агенты разделяют шлюз, и используйте только разрешённые вам средства управления.
- **Начать с малого.** Зарегистрируйте одну машину в режиме только чтения и добавляйте другие машины или разрешённые действия по мере необходимости.

<a id="before-you-restart-a-shared-gateway"></a>
### Перед перезапуском общего шлюза

Допустим, ваш агент поддержки перестал отвечать. Откройте его в Manager и посмотрите, на какой машине работает его шлюз и какие другие зарегистрированные агенты его используют. Если у вас есть разрешение перезапустить этот Linux-сервис, сначала согласуйте это с теми, чья работа может прерваться, затем выполните перезапуск из консоли. Manager может подтвердить, что сервис снова работает; отправьте тестовое сообщение в приложении для чата, чтобы убедиться, что агент действительно отвечает.

<a id="when-an-agents-setup-is-spread-across-machines"></a>
### Когда конфигурация агента распределена по нескольким машинам

Если агент, составляющий заметки о релизе, работает на лабораторной машине, а чат и доска задач запущены в других местах, откройте его запись в инвентаре и увидите эти зарегистрированные компоненты вместе. Отсутствующая конфигурация или недоступная машина дают отправную точку для диагностики без поиска по всем хостам. Можно начать с одной машины в режиме только чтения, а затем добавлять другие по мере необходимости.

<details>
<summary>Посмотрите, от каких ресурсов зависит агент</summary>

Откройте агента, чтобы увидеть его зарегистрированные ресурсы, сгруппированные по машинам. Здесь показаны общий чат, доска, маршрутизатор и реестр навыков, используемые агентом заметок о релизах. Эти наблюдения не подтверждают готовность приложений к работе.

![Детальная настольная панель агента заметок о релизах группирует пять зарегистрированных ресурсов на studio и lab и указывает, что field-kit не смог передать сведения об инвентаре.](assets/screenshots/agent-inventory-dependencies.webp)

</details>

<a id="before-you-start"></a>
## Перед началом

- **Выберите подходящий инструмент:** если нужно лишь общаться с одним агентом-программистом, начните с [Agent Messaging](https://github.com/soulsteads/soulsteads-agent-messaging). Добавьте Manager, когда потребуется просматривать зарегистрированных агентов на нескольких машинах и управлять ими.
- **Ожидайте пустой инвентарь:** первая установка создаёт локальную консоль, а не автоматически обнаруживает и регистрирует ресурсы. После входа [добавьте первый профиль](docs/service.md#add-your-first-profile).
- **Проверьте платформу:** Linux (glibc 2.39+, пользовательская сессия systemd) или macOS (графическая сессия), x86-64 и ARM64; Bash, curl и OpenSSL. Пакет для Windows не опубликован.

<a id="start-the-web-console"></a>
<a id="quickstart"></a>
## Быстрый старт

**Bash** устанавливает последний стабильный официальный релиз после проверки опубликованных контрольных сумм, и запускает частную веб-консоль. Выполняйте от своего пользователя, не через `sudo`. [Изучить установщик](install.sh) · [Системные требования](docs/service.md#first-install)

```bash
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash
```

Повторите ту же команду, чтобы обновить существующий CLI в `~/.soulsteads/bin`. Текущая конфигурация сохраняется; остановленная служба не запускается.

[v0.3.0](docs/service.md#create-your-first-owner): Поддерживаемые сборки позволяют создать первую учетную запись с именем и паролем; в руководстве описан способ через приватный терминал для SSH.

Чтобы выбрать конкретный опубликованный релиз или собрать официальную ветку main, см. [режимы установки](docs/service.md#choose-what-to-install).

Откройте выведенный адрес в браузере на той же машине и следуйте отображаемой подсказке:

- **Access key:** используйте закрытый ключ по пути, который вывел установщик. Храните его в секрете. Такой запрос появляется при новой установке релиза v0.2.0.
- **One-time enrollment code:** на хосте Manager выполните команду, выведенную установщиком. В браузере введите код, создайте учётную запись владельца и войдите с именем пользователя и паролем. Сохраните пароль в менеджере паролей: сброс и ротация пароля для этого способа входа пока не предусмотрены.
- **Private setup key:** если более старая установка показывает такой запрос, настройте аккаунт по [руководству по первому входу](docs/service.md#first-sign-in).

Подробности см. в разделе [Первый вход и удалённый доступ](docs/service.md#first-sign-in).

**Первый успешный результат:** войдите, откройте **Machines** и найдите **local** с ресурсом **console**. Это подтверждает, что консоль работает, но не регистрацию или готовность агента.

**Установите только CLI**, если пока не хотите запускать сервис. Bash загружает последний стабильный официальный релиз, без клонирования репозитория и компилятора. Homebrew может закреплять другую версию:

```bash
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash -s -- --cli-only
```

При необходимости следуйте выведенным инструкциям по PATH. Или установите через Homebrew:

```sh
brew tap soulsteads/manager https://github.com/soulsteads/soulsteads-agent-manager.git
brew trust --formula soulsteads/manager/soulsteads-agent-manager
brew install soulsteads/manager/soulsteads-agent-manager
```

Для настройки постоянного пользовательского сервиса воспользуйтесь первой командой Bash выше или [запустите сервис, установленный через Homebrew](docs/service.md#homebrew-macos-and-linux). [Все руководства](docs/guide.md).

*Часть [инфраструктуры Soulsteads для команд агентов](https://github.com/soulsteads/soulsteads). [Посмотрите весь набор продуктов](https://github.com/soulsteads/soulsteads#what-you-can-do). Существующие среды выполнения агентов и сервисы остаются отдельными.*

<a id="guides"></a>
## Руководства

- <a id="additional-machines"></a>[Подключить другую машину через SSH](docs/operations.md#additional-machines)
- <a id="node-helper"></a>[Выбрать управляемые профили и сервисы](docs/operations.md#node-helper)
- [Наблюдать за зарегистрированными контейнерами Docker и управлять ими](docs/containers.md)
- [Управлять учётными данными API и SSH в Vault](docs/vault.md)
- [Просмотреть или отключить плагины зарегистрированного профиля Hermes](docs/operations.md#view-or-disable-a-hermes-plugin)
- [Сохранить резервную копию обнаруженных навыков Hermes в частном Skillstore](docs/skillstore-backup.md)
- <a id="connect-native-applications"></a>[Открыть чат Agent Messaging и другие приложения](docs/operations.md#connect-native-applications)
- [Импортировать профиль Hermes или создать резервную копию Agent Home](docs/recovery.md)
- <a id="development-checks"></a>[Запустить проверки для разработчиков](docs/operations.md#development-checks)

[Apache 2.0](LICENSE)

<!-- Soulsteads project concept and direction: Scott Glover (scottgl@gmail.com). -->
