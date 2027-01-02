<div align="center">

# Picsou

**Your whole financial life in one place, on your own computer or server.**

[![English](https://img.shields.io/badge/English-0B6B4F?style=for-the-badge)](README.md)
[![Français](https://img.shields.io/badge/Fran%C3%A7ais-6B7280?style=for-the-badge)](README.fr.md)
[![Deutsch](https://img.shields.io/badge/Deutsch-6B7280?style=for-the-badge)](README.de.md)
[![Español](https://img.shields.io/badge/Espa%C3%B1ol-6B7280?style=for-the-badge)](README.es.md)

[![macOS (Apple Silicon)](https://img.shields.io/badge/Download-macOS%20%28Apple%20Silicon%29-0B6B4F?style=for-the-badge)](https://github.com/Picsou-Finance/picsou-finance/releases/latest/download/Picsou-macOS-arm64.dmg)
[![Windows](https://img.shields.io/badge/Download-Windows-0B6B4F?style=for-the-badge)](https://github.com/Picsou-Finance/picsou-finance/releases/latest/download/Picsou-Windows-x64.exe)
[![Linux](https://img.shields.io/badge/Download-Linux-0B6B4F?style=for-the-badge)](https://github.com/Picsou-Finance/picsou-finance/releases/latest/download/Picsou-Linux-x64.AppImage)

[Desktop app](#desktop-app) · [Your own server](#getting-started) · [Features](#features) · [Documentation](#documentation) · [Security](SECURITY.md)

</div>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/en/home-dark.webp">
    <img src="docs/screenshots/en/home.webp" alt="Picsou home page: net worth, its history, how it is split and what needs attention" width="100%">
  </picture>
</p>

<p align="center">
  <img src="docs/screenshots/en/accounts.webp" alt="Accounts page: every account grouped by kind, with its bank and its balance" width="49%">
  <img src="docs/screenshots/en/budget.webp" alt="Budget page: income, spending and categories of the month" width="49%">
</p>

<p align="center">
  <img src="docs/screenshots/en/investments.webp" alt="An investment account: its value, its gain and its holdings" width="49%">
  <img src="docs/screenshots/en/analysis.webp" alt="Analysis page: how the investments are split by sector and by country" width="49%">
</p>

<p align="center"><sub>Taken in demo mode: every figure is fictional.</sub></p>

## Desktop app

The simplest way to use Picsou. It installs like any other program: no server, no Docker, no terminal, no online account.

- **Your data stays on your computer**, in a local database.
- **Your banks connect from the app.** Some of them need a browser component of about 150 MB, downloaded once.
- **It updates itself.** Picsou tells you when a version is ready and installs it when you choose. To get the next one early,
  turn on **Nightly versions** in **Settings > Workspace & System**.

It runs on macOS with Apple Silicon (not on Intel Macs), 64-bit Windows and 64-bit Linux. The installers are not signed yet, so macOS and
Windows ask you to confirm the first launch: the
[opening guide](docs/features/desktop-app.md#opening-the-unsigned-desktop-app-macos-gatekeeper--windows-smartscreen)
shows each step.

## Features

**See everything**
- **Net worth** with its history, per account and per asset class, in euros whatever the currency of the account.
- **Investments** with live prices, gains, dividends to come, and what each fund holds by country and sector.
- **Property** valued every month from French open data, with its loans, its rents and each owner's share.
- **Everything else**: SCPI, life insurance, retirement and employee savings, crowdfunding, gold, loans, money lent to family.

**Decide**
- **Budget**: categories, envelopes, recurring payments. Rules sort the transactions, and an AI of your choice can help, only if you turn it on.
- **Goals** with a deadline, fed by your accounts and scheduled payments.
- **Analysis**: a score for the balance of your portfolio, its diversification, projections and crash scenarios.

**Share and protect**
- **Family**: one profile per person, with or without a sign-in. Each member chooses what to share.
- **Sign-in**: two-factor authentication, trusted devices, single sign-on (OIDC).
- **Your data is yours**: export everything as JSON and CSV, or move the whole instance in an encrypted archive.
- **AI assistants** can read your finances through [MCP](docs/features/mcp-server.md), with the rights you give them.

In English, French, German and Spanish, in light and dark mode.

### Connections

| | |
|---|---|
| **Banks** | Most European banks through [Enable Banking](docs/INSTALL.md#enable-banking) (PSD2), mostly US ones through SimpleFIN |
| **Banks, directly** (savings and investments that PSD2 leaves out) | American Express, Banque Populaire, BNP Paribas, BoursoBank, Caisse d'Epargne, CIC, Crédit Mutuel, Fortuneo, Hello bank!, La Banque Postale, Revolut, Société Générale, Wise |
| **Brokers** | Bourse Direct, DEGIRO, Interactive Brokers, Trade Republic, Yomoni |
| **Employee savings** | Amundi, Crédit Mutuel and CIC, Natixis Interépargne |
| **SCPI and crowdfunding** | CORUM, La Première Brique, Louve Invest, Sofidy |
| **Crypto** | Binance, Kraken, Meria, OKX, and Bitcoin, Solana and Ethereum-compatible addresses |
| **Imports** | Finary, Actual Budget, HomeBank, any broker's CSV |

No connection for your bank? Enter your accounts by hand, or [ask for it](https://github.com/Picsou-Finance/picsou-finance/issues/new/choose).
Picsou only reads: it cannot move money.

## Getting started

To run Picsou on a server and open it from every device, you need [Docker](https://docs.docker.com/get-docker/) with Compose v2.17 or later:

```bash
git clone https://github.com/Picsou-Finance/picsou-finance.git
cd picsou-finance
git checkout "$(git describe --tags --abbrev=0 --match '[0-9]*')"   # the last release
docker compose -f docker/docker-compose.yml pull
docker compose -f docker/docker-compose.yml up -d
```

Open http://localhost:8080 and follow the setup.

> [!IMPORTANT]
> **Read the [installation guide](docs/INSTALL.md) first if you want to connect your banks.** Enable Banking requires
> [HTTPS](docs/INSTALL.md#https-decide-before-the-first-launch), best set up before the first launch, and some banks need
> [a container you turn on](docs/INSTALL.md#choose-your-banks).

The guide also covers [a single container without PostgreSQL](docs/INSTALL.md#without-postgresql-one-container-on-sqlite),
[your own reverse proxy](docs/INSTALL.md#your-own-reverse-proxy), [backups](docs/INSTALL.md#back-up-sqlite) and
[upgrades](docs/INSTALL.md#upgrade), [Kubernetes](docs/INSTALL.md#kubernetes),
[every variable](docs/INSTALL.md#configuration-reference), and the
[web app for your phone](docs/INSTALL.md#install-the-web-app-on-a-phone-or-a-computer).

## Disclaimer

> [!WARNING]
> **Picsou is made for personal use, on your computer or your home network. Do not expose it to the internet.**
>
> It holds sensitive data: balances, transactions, bank sessions. It encrypts the bank sessions and offers two-factor
> authentication, but **no professional security audit** was made. If you expose it anyway, you do so at your own risk.

## Documentation

| | |
|---|---|
| [Installation guide](docs/INSTALL.md) | Docker, HTTPS, connectors, variables, Kubernetes |
| [Every feature](docs/INDEX.md) | One note per feature, and the decisions behind them |
| [Architecture](docs/ARCHITECTURE.md) | Modules, data flows and constraints |
| [Changelog](CHANGELOG.md) | What each version brings |
| [Contributing](CONTRIBUTING.md) | Code, translations, documentation: how to help |
| [Security](SECURITY.md) | How to report a vulnerability |

Picsou is a Rust backend (Axum, sqlx) and a React 19 frontend (TypeScript, Vite, Tailwind), on PostgreSQL 16 or SQLite,
in one Docker image or in a [Tauri](https://tauri.app) desktop app.

## License

[AGPL-3.0](LICENSE): free to use, change and share, as long as the versions you share or host for others stay open too.
A closed-source product needs a [commercial license](LICENSING.md).
