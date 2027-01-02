<div align="center">

# Picsou

**Toutes vos finances au même endroit, sur votre ordinateur ou votre serveur.**

[![English](https://img.shields.io/badge/English-6B7280?style=for-the-badge)](README.md)
[![Français](https://img.shields.io/badge/Fran%C3%A7ais-0B6B4F?style=for-the-badge)](README.fr.md)
[![Deutsch](https://img.shields.io/badge/Deutsch-6B7280?style=for-the-badge)](README.de.md)
[![Español](https://img.shields.io/badge/Espa%C3%B1ol-6B7280?style=for-the-badge)](README.es.md)

[![macOS (Apple Silicon)](https://img.shields.io/badge/T%C3%A9l%C3%A9charger-macOS%20%28Apple%20Silicon%29-0B6B4F?style=for-the-badge)](https://github.com/Picsou-Finance/picsou-finance/releases/latest/download/Picsou-macOS-arm64.dmg)
[![Windows](https://img.shields.io/badge/T%C3%A9l%C3%A9charger-Windows-0B6B4F?style=for-the-badge)](https://github.com/Picsou-Finance/picsou-finance/releases/latest/download/Picsou-Windows-x64.exe)
[![Linux](https://img.shields.io/badge/T%C3%A9l%C3%A9charger-Linux-0B6B4F?style=for-the-badge)](https://github.com/Picsou-Finance/picsou-finance/releases/latest/download/Picsou-Linux-x64.AppImage)

[Application de bureau](#application-de-bureau) · [Votre serveur](#installer-sur-un-serveur) · [Fonctions](#fonctions) · [Documentation](#documentation) · [Sécurité](SECURITY.md)

</div>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/fr/home-dark.webp">
    <img src="docs/screenshots/fr/home.webp" alt="Accueil de Picsou : le patrimoine net, son évolution, sa répartition et ce qui demande votre attention" width="100%">
  </picture>
</p>

<p align="center">
  <img src="docs/screenshots/fr/accounts.webp" alt="Page Comptes : tous les comptes rangés par type, avec leur banque et leur solde" width="49%">
  <img src="docs/screenshots/fr/budget.webp" alt="Page Budget : rentrées, dépenses et catégories du mois" width="49%">
</p>

<p align="center">
  <img src="docs/screenshots/fr/investments.webp" alt="Un compte d’investissement : sa valeur, son gain et ses positions" width="49%">
  <img src="docs/screenshots/fr/analysis.webp" alt="Page Analyse : la répartition des placements par secteur et par pays" width="49%">
</p>

<p align="center"><sub>Captures du mode démo : tous les montants sont fictifs.</sub></p>

## Application de bureau

La façon la plus simple d’utiliser Picsou. Elle s’installe comme n’importe quel logiciel : pas de serveur, pas de Docker, pas de terminal, pas de compte en ligne.

- **Vos données restent sur votre ordinateur**, dans une base locale.
- **Vos banques se connectent depuis l’application.** Certaines ont besoin d’un navigateur intégré d’environ 150 Mo, téléchargé une seule fois.
- **Elle se met à jour.** Picsou vous prévient quand une version est prête et l’installe quand vous le décidez. Pour recevoir la
  suivante en avance, activez **Versions nightly** dans **Paramètres > Espace et système**.

Elle fonctionne sur macOS avec Apple Silicon (pas sur les Mac Intel), Windows 64 bits et Linux 64 bits. Les installateurs ne sont pas
encore signés : macOS et Windows demandent donc de confirmer la première ouverture. Le
[guide d’ouverture](docs/features/desktop-app.md#opening-the-unsigned-desktop-app-macos-gatekeeper--windows-smartscreen)
(en anglais) montre chaque étape.

## Fonctions

**Tout voir**
- **Patrimoine net** avec son évolution, par compte et par classe d’actifs, en euros quelle que soit la devise du compte.
- **Placements** avec les cours en direct, les gains, les dividendes à venir et le contenu de chaque fonds par pays et par secteur.
- **Immobilier** estimé chaque mois à partir des données publiques françaises, avec les crédits, les loyers et la part de chaque propriétaire.
- **Tout le reste** : SCPI, assurance vie, PER, épargne salariale, crowdfunding, or, crédits, argent prêté à des proches.

**Décider**
- **Budget** : catégories, enveloppes, paiements récurrents. Des règles classent les opérations, et une IA de votre choix peut aider, seulement si vous l’activez.
- **Objectifs** avec une échéance, alimentés par vos comptes et vos versements programmés.
- **Analyse** : une note pour l’équilibre de votre patrimoine, sa diversification, des projections et des scénarios de krach.

**Partager et protéger**
- **Famille** : un profil par personne, avec ou sans connexion. Chacun choisit ce qu’il partage.
- **Connexion** : double authentification, appareils de confiance, authentification unique (OIDC).
- **Vos données vous appartiennent** : exportez tout en JSON et CSV, ou déplacez l’instance entière dans une archive chiffrée.
- **Les assistants IA** peuvent lire vos finances par [MCP](docs/features/mcp-server.md), avec les droits que vous leur donnez.

En français, anglais, allemand et espagnol, en mode clair et sombre.

### Connexions

| | |
|---|---|
| **Banques** | La plupart des banques européennes par [Enable Banking](docs/INSTALL.md#enable-banking) (DSP2), surtout des banques américaines par SimpleFIN |
| **Banques, en direct** (l’épargne et les placements que la DSP2 laisse de côté) | American Express, Banque Populaire, BNP Paribas, BoursoBank, Caisse d’Epargne, CIC, Crédit Mutuel, Fortuneo, Hello bank!, La Banque Postale, Revolut, Société Générale, Wise |
| **Courtiers** | Bourse Direct, DEGIRO, Interactive Brokers, Trade Republic, Yomoni |
| **Épargne salariale** | Amundi, Crédit Mutuel et CIC, Natixis Interépargne |
| **SCPI et crowdfunding** | CORUM, La Première Brique, Louve Invest, Sofidy |
| **Crypto** | Binance, Kraken, Meria, OKX, et les adresses Bitcoin, Solana et compatibles Ethereum |
| **Imports** | Finary, Actual Budget, HomeBank, le CSV de n’importe quel courtier |

Votre banque n’y est pas ? Saisissez vos comptes à la main, ou [demandez-la](https://github.com/Picsou-Finance/picsou-finance/issues/new/choose).
Picsou lit seulement : il ne peut pas déplacer d’argent.

## Installer sur un serveur

Pour faire tourner Picsou sur un serveur et l’ouvrir depuis tous vos appareils, il faut [Docker](https://docs.docker.com/get-docker/) avec Compose v2.17 ou plus récent :

```bash
git clone https://github.com/Picsou-Finance/picsou-finance.git
cd picsou-finance
git checkout "$(git describe --tags --abbrev=0 --match '[0-9]*')"   # la dernière version
docker compose -f docker/docker-compose.yml pull
docker compose -f docker/docker-compose.yml up -d
```

Ouvrez http://localhost:8080 et suivez l’installation.

> [!IMPORTANT]
> **Lisez d’abord le [guide d’installation](docs/INSTALL.md) (en anglais) si vous voulez connecter vos banques.** Enable Banking exige
> [HTTPS](docs/INSTALL.md#https-decide-before-the-first-launch), à régler de préférence avant le premier lancement, et certaines banques
> ont besoin [d’un conteneur à activer](docs/INSTALL.md#choose-your-banks).

Le guide couvre aussi [un seul conteneur sans PostgreSQL](docs/INSTALL.md#without-postgresql-one-container-on-sqlite),
[votre propre reverse proxy](docs/INSTALL.md#your-own-reverse-proxy), les [sauvegardes](docs/INSTALL.md#back-up-sqlite) et les
[mises à jour](docs/INSTALL.md#upgrade), [Kubernetes](docs/INSTALL.md#kubernetes),
[chaque variable](docs/INSTALL.md#configuration-reference), et
[l’application web pour votre téléphone](docs/INSTALL.md#install-the-web-app-on-a-phone-or-a-computer).

## Avertissement

> [!WARNING]
> **Picsou est fait pour un usage personnel, sur votre ordinateur ou votre réseau domestique. Ne l’exposez pas sur internet.**
>
> Il contient des données sensibles : soldes, opérations, sessions bancaires. Il chiffre les sessions bancaires et propose la double
> authentification, mais **aucun audit de sécurité professionnel** n’a été fait. Si vous l’exposez quand même, c’est à vos risques.

## Documentation

La documentation est en anglais.

| | |
|---|---|
| [Guide d’installation](docs/INSTALL.md) | Docker, HTTPS, connecteurs, variables, Kubernetes |
| [Toutes les fonctions](docs/INDEX.md) | Une note par fonction, et les décisions prises |
| [Architecture](docs/ARCHITECTURE.md) | Modules, flux de données et contraintes |
| [Journal des versions](CHANGELOG.md) | Ce que chaque version apporte |
| [Contribuer](CONTRIBUTING.md) | Code, traductions, documentation : comment aider |
| [Sécurité](SECURITY.md) | Comment signaler une faille |

Picsou, c’est un backend Rust (Axum, sqlx) et un frontend React 19 (TypeScript, Vite, Tailwind), sur PostgreSQL 16 ou SQLite,
dans une seule image Docker ou dans une application de bureau [Tauri](https://tauri.app).

## Licence

[AGPL-3.0](LICENSE) : libre d’utilisation, de modification et de partage, tant que les versions que vous partagez ou hébergez
pour d’autres restent ouvertes elles aussi. Un produit au code fermé demande une [licence commerciale](LICENSING.md).
