<div align="center">

# Picsou

**Todas tus finanzas en un solo lugar, en tu ordenador o en tu servidor.**

[![English](https://img.shields.io/badge/English-6B7280?style=for-the-badge)](README.md)
[![Français](https://img.shields.io/badge/Fran%C3%A7ais-6B7280?style=for-the-badge)](README.fr.md)
[![Deutsch](https://img.shields.io/badge/Deutsch-6B7280?style=for-the-badge)](README.de.md)
[![Español](https://img.shields.io/badge/Espa%C3%B1ol-0B6B4F?style=for-the-badge)](README.es.md)

[![macOS (Apple Silicon)](https://img.shields.io/badge/Descargar-macOS%20%28Apple%20Silicon%29-0B6B4F?style=for-the-badge)](https://github.com/Picsou-Finance/picsou-finance/releases/latest/download/Picsou-macOS-arm64.dmg)
[![Windows](https://img.shields.io/badge/Descargar-Windows-0B6B4F?style=for-the-badge)](https://github.com/Picsou-Finance/picsou-finance/releases/latest/download/Picsou-Windows-x64.exe)
[![Linux](https://img.shields.io/badge/Descargar-Linux-0B6B4F?style=for-the-badge)](https://github.com/Picsou-Finance/picsou-finance/releases/latest/download/Picsou-Linux-x64.AppImage)

[Aplicación de escritorio](#aplicación-de-escritorio) · [Tu servidor](#instalar-en-un-servidor) · [Funciones](#funciones) · [Documentación](#documentación) · [Seguridad](SECURITY.md)

</div>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/es/home-dark.webp">
    <img src="docs/screenshots/es/home.webp" alt="Inicio de Picsou: el patrimonio neto, su evolución, su reparto y lo que necesita tu atención" width="100%">
  </picture>
</p>

<p align="center">
  <img src="docs/screenshots/es/accounts.webp" alt="Página de cuentas: todas las cuentas por tipo, con su banco y su saldo" width="49%">
  <img src="docs/screenshots/es/budget.webp" alt="Página de presupuesto: ingresos, gastos y categorías del mes" width="49%">
</p>

<p align="center">
  <img src="docs/screenshots/es/investments.webp" alt="Una cuenta de inversión: su valor, su ganancia y sus posiciones" width="49%">
  <img src="docs/screenshots/es/analysis.webp" alt="Página de análisis: el reparto de las inversiones por sector y por país" width="49%">
</p>

<p align="center"><sub>Capturas del modo demo: todos los importes son ficticios.</sub></p>

## Aplicación de escritorio

La forma más sencilla de usar Picsou. Se instala como cualquier otro programa: sin servidor, sin Docker, sin terminal y sin cuenta en línea.

- **Tus datos se quedan en tu ordenador**, en una base de datos local.
- **Tus bancos se conectan desde la aplicación.** Algunos necesitan un navegador integrado de unos 150 MB, que se descarga una sola vez.
- **Se actualiza sola.** Picsou te avisa cuando hay una versión lista y la instala cuando tú decides. Para recibir la siguiente antes,
  activa **Versiones nightly** en **Ajustes > Espacio y Sistema**.

Funciona en macOS con Apple Silicon (no en los Mac con Intel), Windows de 64 bits y Linux de 64 bits. Los instaladores aún no están
firmados, así que macOS y Windows piden confirmar la primera apertura. La
[guía de apertura](docs/features/desktop-app.md#opening-the-unsigned-desktop-app-macos-gatekeeper--windows-smartscreen)
(en inglés) muestra cada paso.

## Funciones

**Verlo todo**
- **Patrimonio neto** con su evolución, por cuenta y por clase de activo, en euros sea cual sea la divisa de la cuenta.
- **Inversiones** con precios en directo, ganancias, dividendos por venir y el contenido de cada fondo por país y por sector.
- **Inmuebles** estimados cada mes con datos públicos franceses, con sus préstamos, sus alquileres y la parte de cada propietario.
- **Todo lo demás**: SCPI, seguro de vida, ahorro para la jubilación y salarial, crowdfunding, oro, préstamos, dinero prestado a familiares.

**Decidir**
- **Presupuesto**: categorías, sobres, pagos recurrentes. Unas reglas clasifican las operaciones, y una IA de tu elección puede ayudar, solo si la activas.
- **Objetivos** con fecha límite, alimentados por tus cuentas y tus aportaciones programadas.
- **Análisis**: una nota para el equilibrio de tu patrimonio, su diversificación, proyecciones y escenarios de caída.

**Compartir y proteger**
- **Familia**: un perfil por persona, con o sin inicio de sesión. Cada miembro elige lo que comparte.
- **Inicio de sesión**: autenticación en dos pasos, dispositivos de confianza, inicio de sesión único (OIDC).
- **Tus datos son tuyos**: expórtalo todo en JSON y CSV, o traslada la instancia entera en un archivo cifrado.
- **Los asistentes de IA** pueden leer tus finanzas por [MCP](docs/features/mcp-server.md), con los permisos que les des.

En español, inglés, francés y alemán, en modo claro y oscuro.

### Conexiones

| | |
|---|---|
| **Bancos** | La mayoría de los bancos europeos con [Enable Banking](docs/INSTALL.md#enable-banking) (PSD2), sobre todo bancos de EE. UU. con SimpleFIN |
| **Bancos, en directo** (el ahorro y las inversiones que PSD2 deja fuera) | American Express, Banque Populaire, BNP Paribas, BoursoBank, Caisse d’Epargne, CIC, Crédit Mutuel, Fortuneo, Hello bank!, La Banque Postale, Revolut, Société Générale, Wise |
| **Brókers** | Bourse Direct, DEGIRO, Interactive Brokers, Trade Republic, Yomoni |
| **Ahorro salarial** | Amundi, Crédit Mutuel y CIC, Natixis Interépargne |
| **SCPI y crowdfunding** | CORUM, La Première Brique, Louve Invest, Sofidy |
| **Cripto** | Binance, Kraken, Meria, OKX, y direcciones Bitcoin, Solana y compatibles con Ethereum |
| **Importaciones** | Finary, Actual Budget, HomeBank, el CSV de cualquier bróker |

¿Falta tu banco? Introduce tus cuentas a mano o [pídelo](https://github.com/Picsou-Finance/picsou-finance/issues/new/choose).
Picsou solo lee: no puede mover dinero.

## Instalar en un servidor

Para tener Picsou en un servidor y abrirlo desde todos tus dispositivos, necesitas [Docker](https://docs.docker.com/get-docker/) con Compose v2.17 o posterior:

```bash
git clone https://github.com/Picsou-Finance/picsou-finance.git
cd picsou-finance
git checkout "$(git describe --tags --abbrev=0 --match '[0-9]*')"   # la última versión
docker compose -f docker/docker-compose.yml pull
docker compose -f docker/docker-compose.yml up -d
```

Abre http://localhost:8080 y sigue la instalación.

> [!IMPORTANT]
> **Lee antes la [guía de instalación](docs/INSTALL.md) (en inglés) si quieres conectar tus bancos.** Enable Banking exige
> [HTTPS](docs/INSTALL.md#https-decide-before-the-first-launch), mejor configurado antes del primer inicio, y algunos bancos necesitan
> [un contenedor que activas tú](docs/INSTALL.md#choose-your-banks).

La guía también trata [un solo contenedor sin PostgreSQL](docs/INSTALL.md#without-postgresql-one-container-on-sqlite),
[tu propio proxy inverso](docs/INSTALL.md#your-own-reverse-proxy), las [copias de seguridad](docs/INSTALL.md#back-up-sqlite) y las
[actualizaciones](docs/INSTALL.md#upgrade), [Kubernetes](docs/INSTALL.md#kubernetes),
[cada variable](docs/INSTALL.md#configuration-reference) y la
[aplicación web para tu teléfono](docs/INSTALL.md#install-the-web-app-on-a-phone-or-a-computer).

## Aviso

> [!WARNING]
> **Picsou está hecho para uso personal, en tu ordenador o en tu red doméstica. No lo expongas a internet.**
>
> Guarda datos sensibles: saldos, operaciones, sesiones bancarias. Cifra las sesiones bancarias y ofrece autenticación en dos pasos,
> pero **no ha pasado ninguna auditoría de seguridad profesional**. Si aun así lo expones, es bajo tu responsabilidad.

## Documentación

La documentación está en inglés.

| | |
|---|---|
| [Guía de instalación](docs/INSTALL.md) | Docker, HTTPS, conectores, variables, Kubernetes |
| [Todas las funciones](docs/INDEX.md) | Una nota por función, y las decisiones tomadas |
| [Arquitectura](docs/ARCHITECTURE.md) | Módulos, flujos de datos y restricciones |
| [Registro de cambios](CHANGELOG.md) | Lo que trae cada versión |
| [Contribuir](CONTRIBUTING.md) | Código, traducciones, documentación: cómo ayudar |
| [Seguridad](SECURITY.md) | Cómo avisar de una vulnerabilidad |

Picsou es un backend en Rust (Axum, sqlx) y un frontend en React 19 (TypeScript, Vite, Tailwind), sobre PostgreSQL 16 o SQLite,
en una sola imagen Docker o en una aplicación de escritorio [Tauri](https://tauri.app).

## Licencia

[AGPL-3.0](LICENSE): libre para usar, modificar y compartir, siempre que las versiones que compartas o alojes para otros
sigan siendo abiertas. Un producto de código cerrado necesita una [licencia comercial](LICENSING.md).
