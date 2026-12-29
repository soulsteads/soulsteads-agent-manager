# Soulsteads Agent Manager

🌐 [English](README.md) · [简体中文](README.zh-CN.md) · [Español](README.es.md) · [Português (Brasil)](README.pt-BR.md) · [日本語](README.ja.md) · [Deutsch](README.de.md) · [Bahasa Indonesia](README.id.md) · [Русский](README.ru.md) · [Français](README.fr.md)

<!-- English source: README.md at 7d47eb569e73af16c2db87c9ba54f5eebc7790c2 (blob 698930abf7d823b48f1f34e1161d39aff0029375). -->

Esta traducción es una ayuda de lectura; el README en inglés es la versión canónica. La documentación y la interfaz pueden estar en inglés.

![Agent Manager: descubre dónde se ejecutan tus agentes.](assets/masthead.svg)

[![Licencia: Apache 2.0](https://img.shields.io/badge/license-Apache%202.0-blue)](LICENSE)
[![Comprobaciones de GitHub Actions](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/soulsteads/soulsteads-agent-manager/actions/workflows/ci.yml)
[![Rust 2024](https://img.shields.io/badge/Rust-2024-informational?logo=rust)](Cargo.toml)

[![Última versión de GitHub](https://img.shields.io/github/v/release/soulsteads/soulsteads-agent-manager)](https://github.com/soulsteads/soulsteads-agent-manager/releases/latest)
![Estado: versión inicial](https://img.shields.io/badge/status-early%20release-yellow)

**Gestiona tus agentes de IA desde un solo lugar.**

Agent Manager ofrece a tu equipo una consola web autoalojada para los agentes Hermes, OpenClaw y Soulsteads que se ejecutan en distintas máquinas. Consulta dónde están los agentes inscritos, identifica recursos ausentes y comprueba qué agentes comparten un servicio antes de reiniciarlo. Cada máquina determina qué puedes ver y controlar, y tus agentes siguen funcionando sin Manager.

**[Empieza aquí](#quickstart) · [Antes de empezar](#before-you-start) · [Consulta el inventario](#see-agent-manager-in-action) · [Todas las guías](docs/guide.md)**

<a id="see-agent-manager-in-action"></a>
## Agent Manager en acción

Abre **Overview** en Agent inventory para ver qué máquinas están enviando información y qué requiere más atención. En este ejemplo, una máquina no está disponible y otra informa de que falta la configuración del enrutador.

![La vista general de Agent Manager en escritorio muestra que dos de tres máquinas informan de su estado, con una máquina no disponible y una ruta de Model Router ausente señaladas en el inventario.](assets/screenshots/agent-inventory-overview.webp)

*Las capturas muestran datos de demostración en Agent inventory.*

<a id="what-you-can-do"></a>
## Qué puedes hacer

- **Localizar las dependencias de un agente.** Consulta en conjunto sus máquinas, servicios y recursos de configuración registrados.
- **Planificar el reinicio de un servicio.** Comprueba qué agentes comparten una pasarela y usa solo los controles para los que tienes permiso.
- **Empezar poco a poco.** Inscribe una máquina en modo de solo lectura y añade otras máquinas o controles autorizados cuando los necesites.

<a id="before-you-restart-a-shared-gateway"></a>
### Antes de reiniciar una pasarela compartida

Imagina que tu agente de soporte ha dejado de responder. Ábrelo en Manager para ver en qué máquina se ejecuta su pasarela y qué otros agentes registrados la comparten. Si tienes permiso para reiniciar el servicio de Linux, consulta primero con las personas cuyo trabajo pueda verse interrumpido y reinícialo desde la consola. Manager puede confirmar que el servicio volvió a arrancar; envía un mensaje de prueba desde la aplicación de chat para comprobar que el agente realmente responde.

<a id="when-an-agents-setup-is-spread-across-machines"></a>
### Cuando la configuración de un agente está repartida entre varias máquinas

Si tu agente de notas de versión trabaja en un equipo de laboratorio, pero su chat y su tablero se ejecutan en otros sitios, abre su entrada del inventario para ver todos esos componentes registrados juntos. Una configuración ausente o una máquina inaccesible te ofrece un punto de partida sin tener que revisar todos los equipos. Puedes empezar con una sola máquina en modo de solo lectura y añadir las demás cuando sea necesario.

<details>
<summary>Consulta de qué depende un agente</summary>

Abre un agente para ver sus recursos registrados agrupados por máquina. Este ejemplo muestra el chat, el tablero, el enrutador y el registro de habilidades compartidos por el agente de notas de versión. Estas observaciones no comprueban si las aplicaciones están listas.

![El detalle de escritorio del agente de notas de versión agrupa cinco recursos registrados entre studio y lab, y señala que field-kit no pudo informar de su inventario.](assets/screenshots/agent-inventory-dependencies.webp)

</details>

<a id="before-you-start"></a>
## Antes de empezar

- **Elige la herramienta adecuada:** si solo quieres chatear con un agente de programación, empieza con [Agent Messaging](https://github.com/soulsteads/soulsteads-agent-messaging). Añade Manager cuando necesites consultar y gestionar agentes inscritos en varias máquinas.
- **El inventario estará vacío al principio:** la primera instalación crea la consola local, sin descubrimiento ni inscripción automáticos. Después de iniciar sesión, [añade tu primer perfil](docs/service.md#add-your-first-profile).
- **Comprueba tu plataforma:** Linux (glibc 2.39+, sesión de usuario de systemd) o macOS (sesión de escritorio), en x86-64 y ARM64; Bash, curl y OpenSSL. No se publica ningún paquete para Windows.

<a id="start-the-web-console"></a>
<a id="quickstart"></a>
## Inicio rápido

**Bash** instala la versión estable oficial más reciente tras verificar las sumas publicadas y arranca tu consola web privada. Ejecútalo con tu propio usuario, sin `sudo`. [Revisa el instalador](install.sh) · [Requisitos del sistema](docs/service.md#first-install)

```bash
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash
```

Vuelve a ejecutar el mismo comando para actualizar la CLI de `~/.soulsteads/bin`. Se conserva la configuración existente y no se inicia un servicio detenido.

[v0.3.0](docs/service.md#create-your-first-owner): Las versiones compatibles permiten configurar el primer usuario con nombre de usuario y contraseña; la guía explica la opción de terminal privada para SSH.

Para seleccionar una versión publicada exacta o compilar la rama main oficial, consulta [los modos de instalación](docs/service.md#choose-what-to-install).

Abre en un navegador de la misma máquina la dirección que se muestra y sigue las indicaciones que veas:

- **Access key:** utiliza la clave privada de la ruta que indica el instalador. Mantenla en privado. Este es el aviso que aparece en una instalación nueva de la versión v0.2.0.
- **One-time enrollment code:** en el equipo donde se ejecuta Manager, ejecuta el comando que muestra el instalador. Introduce el código en el navegador, crea tu cuenta de propietario e inicia sesión con tu nombre de usuario y contraseña. Guarda la contraseña en un gestor: este inicio de sesión todavía no permite restablecer ni rotar la contraseña.
- **Private setup key:** si una instalación anterior muestra este aviso, sigue la [guía de primer inicio de sesión](docs/service.md#first-sign-in) para configurar tu cuenta.

Consulta [primer inicio de sesión y acceso remoto](docs/service.md#first-sign-in) para más información.

**Primera comprobación satisfactoria:** inicia sesión, abre **Machines** y busca **local** con su recurso **console**. Esto confirma que la consola está funcionando, no que haya un agente inscrito o preparado.

**Instala solo la CLI** si aún no quieres iniciar un servicio. Bash descarga la versión estable oficial más reciente, sin clonar el repositorio ni usar un compilador. Homebrew puede fijar otra versión:

```bash
curl -fsSL https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh | bash -s -- --cli-only
```

Sigue las instrucciones sobre PATH que se muestran, si es necesario. También puedes instalarlo con Homebrew:

```sh
brew tap soulsteads/manager https://github.com/soulsteads/soulsteads-agent-manager.git
brew trust --formula soulsteads/manager/soulsteads-agent-manager
brew install soulsteads/manager/soulsteads-agent-manager
```

Para configurar el servicio de usuario persistente, usa el primer comando Bash de arriba o [arranca el servicio instalado con Homebrew](docs/service.md#homebrew-macos-and-linux). [Todas las guías](docs/guide.md).

*Forma parte de la [infraestructura Soulsteads para equipos de agentes](https://github.com/soulsteads/soulsteads). [Consulta todos los productos](https://github.com/soulsteads/soulsteads#what-you-can-do). Tus entornos de ejecución de agentes y servicios existentes siguen siendo independientes.*

<a id="guides"></a>
## Guías

- <a id="additional-machines"></a>[Conecta otra máquina mediante SSH](docs/operations.md#additional-machines)
- <a id="node-helper"></a>[Elige qué perfiles y servicios gestionar](docs/operations.md#node-helper)
- [Observa y controla contenedores Docker inscritos](docs/containers.md)
- [Gestiona las credenciales de API y SSH en Vault](docs/vault.md)
- [Consulta o desactiva complementos de un perfil Hermes inscrito](docs/operations.md#view-or-disable-a-hermes-plugin)
- [Respalda las habilidades de Hermes descubiertas en Skillstore privado](docs/skillstore-backup.md)
- <a id="connect-native-applications"></a>[Abre el chat de Agent Messaging y otras aplicaciones](docs/operations.md#connect-native-applications)
- [Importa un perfil Hermes o respalda un Agent Home](docs/recovery.md)
- <a id="development-checks"></a>[Ejecuta las comprobaciones de desarrollo](docs/operations.md#development-checks)

[Apache 2.0](LICENSE)

<!-- Soulsteads project concept and direction: Scott Glover (scottgl@gmail.com). -->
