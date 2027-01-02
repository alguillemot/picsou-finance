<div align="center">

# Picsou

**Alle deine Finanzen an einem Ort, auf deinem Computer oder deinem Server.**

[![English](https://img.shields.io/badge/English-6B7280?style=for-the-badge)](README.md)
[![Français](https://img.shields.io/badge/Fran%C3%A7ais-6B7280?style=for-the-badge)](README.fr.md)
[![Deutsch](https://img.shields.io/badge/Deutsch-0B6B4F?style=for-the-badge)](README.de.md)
[![Español](https://img.shields.io/badge/Espa%C3%B1ol-6B7280?style=for-the-badge)](README.es.md)

[![macOS (Apple Silicon)](https://img.shields.io/badge/Download-macOS%20%28Apple%20Silicon%29-0B6B4F?style=for-the-badge)](https://github.com/Picsou-Finance/picsou-finance/releases/latest/download/Picsou-macOS-arm64.dmg)
[![Windows](https://img.shields.io/badge/Download-Windows-0B6B4F?style=for-the-badge)](https://github.com/Picsou-Finance/picsou-finance/releases/latest/download/Picsou-Windows-x64.exe)
[![Linux](https://img.shields.io/badge/Download-Linux-0B6B4F?style=for-the-badge)](https://github.com/Picsou-Finance/picsou-finance/releases/latest/download/Picsou-Linux-x64.AppImage)

[Desktop-App](#desktop-app) · [Eigener Server](#auf-einem-server-installieren) · [Funktionen](#funktionen) · [Dokumentation](#dokumentation) · [Sicherheit](SECURITY.md)

</div>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/de/home-dark.webp">
    <img src="docs/screenshots/de/home.webp" alt="Startseite von Picsou: das Nettovermögen, sein Verlauf, seine Aufteilung und was deine Aufmerksamkeit braucht" width="100%">
  </picture>
</p>

<p align="center">
  <img src="docs/screenshots/de/accounts.webp" alt="Kontenseite: alle Konten nach Art geordnet, mit Bank und Saldo" width="49%">
  <img src="docs/screenshots/de/budget.webp" alt="Budgetseite: Einnahmen, Ausgaben und Kategorien des Monats" width="49%">
</p>

<p align="center">
  <img src="docs/screenshots/de/investments.webp" alt="Ein Anlagekonto: sein Wert, sein Gewinn und seine Positionen" width="49%">
  <img src="docs/screenshots/de/analysis.webp" alt="Analyseseite: die Anlagen nach Branche und Land aufgeteilt" width="49%">
</p>

<p align="center"><sub>Aufgenommen im Demomodus: Alle Beträge sind erfunden.</sub></p>

## Desktop-App

Der einfachste Weg, Picsou zu nutzen. Sie wird wie jedes andere Programm installiert: kein Server, kein Docker, kein Terminal, kein Online-Konto.

- **Deine Daten bleiben auf deinem Computer**, in einer lokalen Datenbank.
- **Deine Banken verbindest du in der App.** Einige brauchen eine Browserkomponente von etwa 150 MB, die einmal heruntergeladen wird.
- **Sie aktualisiert sich.** Picsou meldet, wenn eine Version bereit ist, und installiert sie, wann du willst. Um die nächste früher zu
  bekommen, aktiviere **Nightly-Versionen** unter **Einstellungen > Bereich & System**.

Sie läuft auf macOS mit Apple Silicon (nicht auf Intel-Macs), Windows 64 Bit und Linux 64 Bit. Die Installationsdateien sind noch nicht
signiert, deshalb fragen macOS und Windows beim ersten Start nach. Die
[Anleitung zum Öffnen](docs/features/desktop-app.md#opening-the-unsigned-desktop-app-macos-gatekeeper--windows-smartscreen)
(auf Englisch) zeigt jeden Schritt.

## Funktionen

**Alles sehen**
- **Nettovermögen** mit Verlauf, pro Konto und Anlageklasse, in Euro unabhängig von der Währung des Kontos.
- **Anlagen** mit aktuellen Kursen, Gewinnen, kommenden Dividenden und dem Inhalt jedes Fonds nach Land und Branche.
- **Immobilien**, jeden Monat anhand offener französischer Daten geschätzt, mit Krediten, Mieten und dem Anteil jedes Eigentümers.
- **Alles andere**: SCPI, Lebensversicherung, Altersvorsorge, Mitarbeitersparpläne, Crowdfunding, Gold, Kredite, an Angehörige verliehenes Geld.

**Entscheiden**
- **Budget**: Kategorien, Umschläge, wiederkehrende Zahlungen. Regeln ordnen die Umsätze ein, und eine KI deiner Wahl kann helfen, nur wenn du sie einschaltest.
- **Ziele** mit Termin, gespeist aus deinen Konten und geplanten Einzahlungen.
- **Analyse**: eine Note für das Gleichgewicht deines Vermögens, seine Diversifikation, Projektionen und Crash-Szenarien.

**Teilen und schützen**
- **Familie**: ein Profil pro Person, mit oder ohne Anmeldung. Jedes Mitglied entscheidet, was es teilt.
- **Anmeldung**: Zwei-Faktor-Authentifizierung, vertrauenswürdige Geräte, Single Sign-on (OIDC).
- **Deine Daten gehören dir**: Exportiere alles als JSON und CSV oder ziehe die ganze Instanz in einem verschlüsselten Archiv um.
- **KI-Assistenten** können deine Finanzen über [MCP](docs/features/mcp-server.md) lesen, mit den Rechten, die du ihnen gibst.

Auf Deutsch, Englisch, Französisch und Spanisch, im hellen und dunklen Modus.

### Verbindungen

| | |
|---|---|
| **Banken** | Die meisten europäischen Banken über [Enable Banking](docs/INSTALL.md#enable-banking) (PSD2), vor allem US-Banken über SimpleFIN |
| **Banken, direkt** (Sparkonten und Anlagen, die PSD2 auslässt) | American Express, Banque Populaire, BNP Paribas, BoursoBank, Caisse d’Epargne, CIC, Crédit Mutuel, Fortuneo, Hello bank!, La Banque Postale, Revolut, Société Générale, Wise |
| **Broker** | Bourse Direct, DEGIRO, Interactive Brokers, Trade Republic, Yomoni |
| **Mitarbeitersparpläne** | Amundi, Crédit Mutuel und CIC, Natixis Interépargne |
| **SCPI und Crowdfunding** | CORUM, La Première Brique, Louve Invest, Sofidy |
| **Krypto** | Binance, Kraken, Meria, OKX sowie Bitcoin-, Solana- und Ethereum-kompatible Adressen |
| **Importe** | Finary, Actual Budget, HomeBank, CSV-Dateien jedes Brokers |

Deine Bank fehlt? Trage deine Konten von Hand ein oder [frag danach](https://github.com/Picsou-Finance/picsou-finance/issues/new/choose).
Picsou liest nur: Es kann kein Geld bewegen.

## Auf einem Server installieren

Um Picsou auf einem Server zu betreiben und von jedem Gerät zu öffnen, brauchst du [Docker](https://docs.docker.com/get-docker/) mit Compose v2.17 oder neuer:

```bash
git clone https://github.com/Picsou-Finance/picsou-finance.git
cd picsou-finance
git checkout "$(git describe --tags --abbrev=0 --match '[0-9]*')"   # die neueste Version
docker compose -f docker/docker-compose.yml pull
docker compose -f docker/docker-compose.yml up -d
```

Öffne http://localhost:8080 und folge der Einrichtung.

> [!IMPORTANT]
> **Lies zuerst die [Installationsanleitung](docs/INSTALL.md) (auf Englisch), wenn du deine Banken verbinden willst.** Enable Banking verlangt
> [HTTPS](docs/INSTALL.md#https-decide-before-the-first-launch), am besten vor dem ersten Start eingerichtet, und einige Banken brauchen
> [einen Container, den du einschaltest](docs/INSTALL.md#choose-your-banks).

Die Anleitung behandelt auch [einen einzelnen Container ohne PostgreSQL](docs/INSTALL.md#without-postgresql-one-container-on-sqlite),
[deinen eigenen Reverse Proxy](docs/INSTALL.md#your-own-reverse-proxy), [Sicherungen](docs/INSTALL.md#back-up-sqlite) und
[Updates](docs/INSTALL.md#upgrade), [Kubernetes](docs/INSTALL.md#kubernetes),
[jede Variable](docs/INSTALL.md#configuration-reference) und die
[Web-App für dein Telefon](docs/INSTALL.md#install-the-web-app-on-a-phone-or-a-computer).

## Haftungsausschluss

> [!WARNING]
> **Picsou ist für den persönlichen Gebrauch gedacht, auf deinem Computer oder in deinem Heimnetz. Mach es nicht über das Internet erreichbar.**
>
> Es enthält sensible Daten: Salden, Umsätze, Bank-Sitzungen. Es verschlüsselt die Bank-Sitzungen und bietet Zwei-Faktor-Authentifizierung,
> aber es gab **kein professionelles Sicherheitsaudit**. Wenn du es trotzdem öffnest, tust du das auf eigene Gefahr.

## Dokumentation

Die Dokumentation ist auf Englisch.

| | |
|---|---|
| [Installationsanleitung](docs/INSTALL.md) | Docker, HTTPS, Konnektoren, Variablen, Kubernetes |
| [Alle Funktionen](docs/INDEX.md) | Eine Notiz pro Funktion und die Entscheidungen dahinter |
| [Architektur](docs/ARCHITECTURE.md) | Module, Datenflüsse und Randbedingungen |
| [Änderungsprotokoll](CHANGELOG.md) | Was jede Version bringt |
| [Mitmachen](CONTRIBUTING.md) | Code, Übersetzungen, Dokumentation: So kannst du helfen |
| [Sicherheit](SECURITY.md) | Wie du eine Schwachstelle meldest |

Picsou besteht aus einem Rust-Backend (Axum, sqlx) und einem React-19-Frontend (TypeScript, Vite, Tailwind), auf PostgreSQL 16 oder SQLite,
in einem einzigen Docker-Image oder in einer Desktop-App mit [Tauri](https://tauri.app).

## Lizenz

[AGPL-3.0](LICENSE): frei nutzbar, veränderbar und teilbar, solange die Versionen, die du weitergibst oder für andere
hostest, ebenfalls offen bleiben. Ein Produkt mit geschlossenem Quellcode braucht eine [kommerzielle Lizenz](LICENSING.md).
