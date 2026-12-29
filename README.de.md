# Soulsteads Agent Manager

🌐 [English](README.md) · [简体中文](README.zh-CN.md) · [Español](README.es.md) · [Português (Brasil)](README.pt-BR.md) · [日本語](README.ja.md) · [Deutsch](README.de.md) · [Bahasa Indonesia](README.id.md) · [Русский](README.ru.md) · [Français](README.fr.md)

<!-- English source: README.md at 7d47eb569e73af16c2db87c9ba54f5eebc7790c2 (blob 698930abf7d823b48f1f34e1161d39aff0029375). -->

Diese Übersetzung dient als Lesehilfe; die englische README ist maßgeblich. Dokumentation und Benutzeroberfläche können auf Englisch vorliegen.

![Agent Manager – Sehen, wo deine Agenten laufen.](assets/masthead.svg)

[![Lizenz: Apache 2.0](https://img.shields.io/badge/license-Apache%202.0-blue)](LICENSE)
[![GitHub-Actions-Prüfungen](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-informational?logo=rust)](Cargo.toml)

[![Neuester GitHub-Release](https://img.shields.io/github/v/release/soulsteads/soulsteads-agent-manager)](https://github.com/soulsteads/soulsteads-agent-manager/releases/latest)
![Status: frühe Version](https://img.shields.io/badge/status-early%20release-yellow)

**Verwalte deine KI-Agenten an einem Ort.**

Agent Manager bietet deinem Team eine selbst gehostete Webkonsole für Hermes-, OpenClaw- und Soulsteads-Agenten auf mehreren Rechnern. Du siehst, wo registrierte Agenten laufen, erkennst fehlende Ressourcen und prüfst vor einem Neustart, welche Agenten sich einen Dienst teilen. Jeder Rechner entscheidet selbst, was du einsehen und steuern darfst; deine Agenten laufen auch ohne Manager weiter.

**[Loslegen](#quickstart) · [Vor dem Start](#before-you-start) · [Inventar ansehen](#see-agent-manager-in-action) · [Alle Anleitungen](docs/guide.md)**

<a id="see-agent-manager-in-action"></a>
## Agent Manager im Einsatz

Öffne im Agent inventory den Bereich **Overview**, um zu sehen, welche Rechner Informationen melden und wo genauer hingeschaut werden muss. Hier ist ein Rechner nicht verfügbar; ein anderer meldet eine fehlende Router-Konfiguration.

![Die Desktop-Übersicht von Agent Manager zeigt, dass zwei von drei Rechnern Informationen melden. Im Inventar sind ein nicht verfügbarer Rechner und ein fehlender Model Router-Pfad markiert.](assets/screenshots/agent-inventory-overview.webp)

*Die Screenshots zeigen Demodaten im Agent inventory.*

<a id="what-you-can-do"></a>
## Was du tun kannst

- **Abhängigkeiten eines Agenten ermitteln.** Sieh seine registrierten Rechner, Dienste und Konfigurationsressourcen gemeinsam an.
- **Den Neustart eines Dienstes planen.** Prüfe, welche Agenten ein Gateway gemeinsam nutzen, und verwende nur die Bedienelemente, für die du eine Berechtigung hast.
- **Klein anfangen.** Registriere zunächst einen Rechner mit Lesezugriff und füge bei Bedarf weitere Rechner oder autorisierte Steuerungsfunktionen hinzu.

<a id="before-you-restart-a-shared-gateway"></a>
### Vor dem Neustart eines gemeinsam genutzten Gateways

Angenommen, dein Support-Agent antwortet nicht mehr. Öffne ihn in Manager, um herauszufinden, auf welchem Rechner sein Gateway läuft und welche anderen registrierten Agenten es gemeinsam nutzen. Falls du den Linux-Dienst neu starten darfst, kläre dies zuerst mit allen, deren Arbeit unterbrochen werden könnte, und starte ihn anschließend über die Konsole neu. Manager kann bestätigen, dass der Dienst wieder läuft; sende eine Testnachricht in der Chat-App, um zu prüfen, ob der Agent tatsächlich antwortet.

<a id="when-an-agents-setup-is-spread-across-machines"></a>
### Wenn die Einrichtung eines Agenten auf mehrere Rechner verteilt ist

Wenn dein Agent für Release Notes auf einem Laborrechner arbeitet, sein Chat und Aufgabenboard aber anderswo laufen, öffne seinen Inventareintrag, um diese registrierten Bestandteile zusammen zu sehen. Eine fehlende Konfiguration oder ein nicht erreichbarer Rechner bietet einen Ansatzpunkt, ohne jeden Host durchsuchen zu müssen. Du kannst mit einem Rechner im Lesemodus beginnen und bei Bedarf weitere hinzufügen.

<details>
<summary>Sehen, wovon ein Agent abhängt</summary>

Öffne einen Agenten, um seine registrierten Ressourcen nach Rechner gruppiert zu sehen. Dieses Beispiel zeigt den gemeinsamen Chat, das Board, den Router und die Skill-Registry des Agenten für Release Notes. Diese Beobachtungen belegen nicht, dass die Anwendungen einsatzbereit sind.

![Die Desktop-Detailansicht des Release-Notes-Agenten gruppiert fünf registrierte Ressourcen auf studio und lab und weist darauf hin, dass field-kit sein Inventar nicht melden konnte.](assets/screenshots/agent-inventory-dependencies.webp)

</details>

<a id="before-you-start"></a>
## Vor dem Start

- **Das richtige Werkzeug wählen:** Wenn du nur mit einem Coding-Agenten chatten möchtest, beginne mit [Agent Messaging](https://github.com/soulsteads/soulsteads-agent-messaging). Ergänze Manager, wenn du registrierte Agenten über mehrere Rechner hinweg sehen und verwalten möchtest.
- **Ein leeres Inventar erwarten:** Die Erstinstallation erstellt die lokale Konsole; sie erkennt oder registriert nichts automatisch. Nach der Anmeldung kannst du [dein erstes Profil hinzufügen](docs/service.md#add-your-first-profile).
- **Deine Plattform prüfen:** Linux (glibc 2.39+, systemd-Benutzersitzung) oder macOS (Desktop-Sitzung), auf x86-64 und ARM64; Bash, curl und OpenSSL. Es wird kein Windows-Paket veröffentlicht.

<a id="start-the-web-console"></a>
<a id="quickstart"></a>
## Schnellstart

**Bash** installiert die neueste stabile offizielle Version nach Prüfung der veröffentlichten Prüfsummen und startet deine private Webkonsole. Führe es unter deinem eigenen Benutzerkonto aus, nicht mit `sudo`. [Installationsskript prüfen](install.sh) · [Systemanforderungen](docs/service.md#first-install)

```bash
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash
```

Führe denselben Befehl erneut aus, um die bestehende CLI unter `~/.soulsteads/bin` zu aktualisieren. Die vorhandene Konfiguration bleibt erhalten; ein gestoppter Dienst wird nicht gestartet.

[v0.3.0](docs/service.md#create-your-first-owner): Unterstützte Builds bieten die private Einrichtung mit Benutzername und Passwort; die Anleitung erklärt den lokalen Terminalpfad für SSH.

Für eine genaue veröffentlichte Version oder einen Build von offiziellem main siehe [Installationsmodi](docs/service.md#choose-what-to-install).

Öffne die ausgegebene Adresse im Browser auf demselben Rechner und folge der sichtbaren Aufforderung:

- **Access key:** Verwende den privaten Schlüssel unter dem vom Installationsprogramm ausgegebenen Pfad. Halte ihn geheim. Bei einer Neuinstallation der Version v0.2.0 erscheint diese Aufforderung.
- **One-time enrollment code:** Führe auf dem Manager-Host den vom Installer ausgegebenen Befehl aus. Gib den Code im Browser ein, erstelle dein Inhaberkonto und melde dich mit Benutzername und Passwort an. Bewahre das Passwort in einem Passwortmanager auf: Das Zurücksetzen und Ändern des Passworts ist für diese Anmeldung noch nicht vorgesehen.
- **Private setup key:** Falls eine ältere Installation dies anzeigt, folge der [Anleitung zur ersten Anmeldung](docs/service.md#first-sign-in), um dein Konto einzurichten.

Weitere Informationen findest du unter [Erste Anmeldung und Fernzugriff](docs/service.md#first-sign-in).

**Erste Erfolgskontrolle:** Melde dich an, öffne **Machines** und suche **local** mit seiner Ressource **console**. Das bestätigt, dass die Konsole läuft, nicht dass ein Agent registriert oder einsatzbereit ist.

**Installiere nur die CLI**, wenn du noch keinen Dienst starten möchtest. Bash lädt die neueste stabile offizielle Version herunter, ohne Checkout oder Compiler. Homebrew kann eine andere Version festlegen:

```bash
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash -s -- --cli-only
```

Folge bei Bedarf den ausgegebenen PATH-Anweisungen. Alternativ kannst du Homebrew verwenden:

```sh
brew tap soulsteads/manager https://github.com/soulsteads/soulsteads-agent-manager.git
brew trust --formula soulsteads/manager/soulsteads-agent-manager
brew install soulsteads/manager/soulsteads-agent-manager
```

Um den dauerhaften Benutzerdienst einzurichten, verwende den ersten Bash-Befehl oben oder [starte den über Homebrew installierten Dienst](docs/service.md#homebrew-macos-and-linux). [Alle Anleitungen](docs/guide.md).

*Teil der [Soulsteads-Infrastruktur für Agententeams](https://github.com/soulsteads/soulsteads). [Sieh dir die gesamte Produktübersicht an](https://github.com/soulsteads/soulsteads#what-you-can-do). Deine vorhandenen Agenten-Laufzeiten und Dienste bleiben unabhängig.*

<a id="guides"></a>
## Anleitungen

- <a id="additional-machines"></a>[Einen weiteren Rechner per SSH verbinden](docs/operations.md#additional-machines)
- <a id="node-helper"></a>[Profile und Dienste für die Verwaltung auswählen](docs/operations.md#node-helper)
- [Registrierte Docker-Container beobachten und steuern](docs/containers.md)
- [API- und SSH-Zugangsdaten in Vault verwalten](docs/vault.md)
- [Plugins eines registrierten Hermes-Profils ansehen oder deaktivieren](docs/operations.md#view-or-disable-a-hermes-plugin)
- [Erkannte Hermes-Skills in einem privaten Skillstore sichern](docs/skillstore-backup.md)
- <a id="connect-native-applications"></a>[Agent Messaging-Chat und weitere Anwendungen öffnen](docs/operations.md#connect-native-applications)
- [Ein Hermes-Profil importieren oder ein Agent Home sichern](docs/recovery.md)
- <a id="development-checks"></a>[Entwicklungsprüfungen ausführen](docs/operations.md#development-checks)

[Apache 2.0](LICENSE)

<!-- Soulsteads project concept and direction: Scott Glover (scottgl@gmail.com). -->
