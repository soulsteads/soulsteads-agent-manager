# Soulsteads Agent Manager

🌐 [English](README.md) · [简体中文](README.zh-CN.md) · [Español](README.es.md) · [Português (Brasil)](README.pt-BR.md) · [日本語](README.ja.md) · [Deutsch](README.de.md) · [Bahasa Indonesia](README.id.md) · [Русский](README.ru.md) · [Français](README.fr.md)

<!-- English source: README.md at 7d47eb569e73af16c2db87c9ba54f5eebc7790c2 (blob 698930abf7d823b48f1f34e1161d39aff0029375). -->

Cette traduction facilite la lecture ; le README anglais fait foi. La documentation et l’interface peuvent être en anglais.

![Agent Manager — Voyez où vos agents s’exécutent.](assets/masthead.svg)

[![Licence : Apache 2.0](https://img.shields.io/badge/license-Apache%202.0-blue)](LICENSE)
[![Contrôles GitHub Actions](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-informational?logo=rust)](Cargo.toml)

[![Dernière version GitHub](https://img.shields.io/github/v/release/soulsteads/soulsteads-agent-manager)](https://github.com/soulsteads/soulsteads-agent-manager/releases/latest)
![Statut : première version](https://img.shields.io/badge/status-early%20release-yellow)

**Gérez vos agents IA depuis un seul endroit.**

Agent Manager fournit à votre équipe une console web auto-hébergée pour les agents Hermes, OpenClaw et Soulsteads répartis entre plusieurs machines. Localisez les agents inscrits, identifiez les ressources manquantes et vérifiez quels agents partagent un service avant de le redémarrer. Chaque machine détermine ce que vous pouvez consulter et contrôler ; vos agents continuent de fonctionner sans Manager.

**[Démarrer](#quickstart) · [Avant de commencer](#before-you-start) · [Voir l’inventaire](#see-agent-manager-in-action) · [Tous les guides](docs/guide.md)**

<a id="see-agent-manager-in-action"></a>
## Agent Manager en action

Ouvrez **Overview** dans Agent inventory pour voir quelles machines transmettent leurs informations et ce qui mérite un examen plus approfondi. Dans cet exemple, une machine est indisponible et une autre signale une configuration de routeur manquante.

![La vue d’ensemble d’Agent Manager sur ordinateur indique que deux machines sur trois transmettent leurs informations, avec une machine indisponible et un chemin Model Router manquant signalés dans l’inventaire.](assets/screenshots/agent-inventory-overview.webp)

*Les captures d’écran illustrent des données de démonstration dans Agent inventory.*

<a id="what-you-can-do"></a>
## Ce que vous pouvez faire

- **Repérer les dépendances d’un agent.** Consultez ensemble ses machines, services et ressources de configuration enregistrés.
- **Préparer le redémarrage d’un service.** Identifiez les agents qui partagent une passerelle et utilisez uniquement les commandes que vous êtes autorisé à exécuter.
- **Commencer simplement.** Inscrivez une machine en lecture seule, puis ajoutez d’autres machines ou contrôles autorisés selon vos besoins.

<a id="before-you-restart-a-shared-gateway"></a>
### Avant de redémarrer une passerelle partagée

Supposons que votre agent d’assistance ne réponde plus. Ouvrez-le dans Manager afin d’identifier la machine qui exécute sa passerelle et les autres agents inscrits qui la partagent. Si vous avez l’autorisation de redémarrer ce service Linux, consultez d’abord les personnes dont le travail pourrait être interrompu, puis redémarrez-le depuis la console. Manager peut confirmer que le service a redémarré ; envoyez un message de test dans l’application de chat pour vérifier que l’agent répond réellement.

<a id="when-an-agents-setup-is-spread-across-machines"></a>
### Quand la configuration d’un agent est répartie entre plusieurs machines

Si votre agent chargé des notes de version travaille sur une machine de laboratoire, alors que son chat et son tableau de tâches fonctionnent ailleurs, ouvrez son entrée d’inventaire pour afficher ensemble ces composants enregistrés. Une configuration manquante ou une machine inaccessible donne un point de départ sans avoir à parcourir tous les hôtes. Vous pouvez commencer par une machine en lecture seule, puis en ajouter d’autres au besoin.

<details>
<summary>Voir de quelles ressources dépend un agent</summary>

Ouvrez un agent pour voir ses ressources enregistrées regroupées par machine. Cet exemple présente le chat, le tableau, le routeur et le registre de compétences partagés que l’agent de notes de version utilise. Ces observations ne permettent pas de vérifier que les applications sont opérationnelles.

![La vue détaillée sur ordinateur de l’agent de notes de version regroupe cinq ressources enregistrées sur studio et lab et indique que field-kit n’a pas pu transmettre son inventaire.](assets/screenshots/agent-inventory-dependencies.webp)

</details>

<a id="before-you-start"></a>
## Avant de commencer

- **Choisissez le bon outil :** si vous souhaitez seulement discuter avec un agent de programmation, commencez par [Agent Messaging](https://github.com/soulsteads/soulsteads-agent-messaging). Ajoutez Manager lorsque vous avez besoin de visualiser et de gérer des agents inscrits sur plusieurs machines.
- **L’inventaire sera initialement vide :** la première installation crée la console locale, sans découverte ni inscription automatique. Après connexion, [ajoutez votre premier profil](docs/service.md#add-your-first-profile).
- **Vérifiez votre plateforme :** Linux (glibc 2.39+, session utilisateur systemd) ou macOS (session graphique), sur x86-64 et ARM64 ; Bash, curl et OpenSSL. Aucun paquet Windows n’est publié.

<a id="start-the-web-console"></a>
<a id="quickstart"></a>
## Démarrage rapide

**Bash** installe la dernière version stable officielle après vérification des sommes publiées et lance votre console web privée. Exécutez-le sous votre propre compte utilisateur, sans `sudo`. [Examiner l’installateur](install.sh) · [Configuration requise](docs/service.md#first-install)

```bash
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash
```

Relancez la même commande pour mettre à jour la CLI dans `~/.soulsteads/bin`. La configuration existante est conservée ; un service arrêté ne démarre pas.

[v0.3.0](docs/service.md#create-your-first-owner): Les versions compatibles permettent de créer le premier compte avec un nom d’utilisateur et un mot de passe ; le guide explique la méthode sur un terminal privé pour SSH.

Pour choisir une version publiée précise ou compiler la branche main officielle, consultez [les modes d’installation](docs/service.md#choose-what-to-install).

Ouvrez l’adresse affichée dans un navigateur sur la même machine, puis suivez les instructions qui apparaissent :

- **Access key:** utilisez la clé privée située au chemin affiché par l’installateur. Gardez-la confidentielle. Cette invite correspond à une nouvelle installation de la version v0.2.0.
- **One-time enrollment code:** sur l’hôte Manager, exécutez la commande affichée par l’installateur. Saisissez le code dans le navigateur, créez votre compte propriétaire, puis connectez-vous avec votre nom d’utilisateur et votre mot de passe. Enregistrez le mot de passe dans un gestionnaire : la réinitialisation et la rotation du mot de passe ne sont pas encore proposées pour ce mode de connexion.
- **Private setup key:** si une installation ancienne affiche cette invite, suivez le [guide de première connexion](docs/service.md#first-sign-in) pour configurer votre compte.

Pour plus de détails, consultez [première connexion et accès distant](docs/service.md#first-sign-in).

**Première vérification réussie :** connectez-vous, ouvrez **Machines** et recherchez **local** avec sa ressource **console**. Cela confirme que la console fonctionne, et non qu’un agent est inscrit ou opérationnel.

**Installez uniquement la CLI** si vous ne souhaitez pas encore démarrer de service. Bash télécharge la dernière version stable officielle, sans copie du dépôt ni compilateur. Homebrew peut épingler une autre version :

```bash
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash -s -- --cli-only
```

Suivez les instructions PATH affichées si nécessaire. Vous pouvez aussi installer avec Homebrew :

```sh
brew tap soulsteads/manager https://github.com/soulsteads/soulsteads-agent-manager.git
brew trust --formula soulsteads/manager/soulsteads-agent-manager
brew install soulsteads/manager/soulsteads-agent-manager
```

Pour configurer le service utilisateur persistant, utilisez la première commande Bash ci-dessus ou [démarrez le service installé avec Homebrew](docs/service.md#homebrew-macos-and-linux). [Tous les guides](docs/guide.md).

*Fait partie de l’[infrastructure Soulsteads pour équipes d’agents](https://github.com/soulsteads/soulsteads). [Voir la gamme complète de produits](https://github.com/soulsteads/soulsteads#what-you-can-do). Vos environnements d’exécution d’agents et services existants restent distincts.*

<a id="guides"></a>
## Guides

- <a id="additional-machines"></a>[Connecter une autre machine via SSH](docs/operations.md#additional-machines)
- <a id="node-helper"></a>[Choisir les profils et les services à gérer](docs/operations.md#node-helper)
- [Observer et contrôler les conteneurs Docker inscrits](docs/containers.md)
- [Gérer les identifiants API et SSH dans Vault](docs/vault.md)
- [Afficher ou désactiver les plugins d’un profil Hermes inscrit](docs/operations.md#view-or-disable-a-hermes-plugin)
- [Sauvegarder les compétences Hermes découvertes dans un Skillstore privé](docs/skillstore-backup.md)
- <a id="connect-native-applications"></a>[Ouvrir le chat Agent Messaging et d’autres applications](docs/operations.md#connect-native-applications)
- [Importer un profil Hermes ou sauvegarder un Agent Home](docs/recovery.md)
- <a id="development-checks"></a>[Lancer les contrôles de développement](docs/operations.md#development-checks)

[Apache 2.0](LICENSE)

<!-- Soulsteads project concept and direction: Scott Glover (scottgl@gmail.com). -->
