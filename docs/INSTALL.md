# Installation guide

How to run Picsou on your own server, with Docker or Kubernetes. To use it on one computer, the
[desktop app](../README.md#desktop-app) needs none of this.

1. [Before you start](#before-you-start)
2. [Get the files](#get-the-files)
3. [Choose your banks](#choose-your-banks)
4. [HTTPS: decide before the first launch](#https-decide-before-the-first-launch)
5. [Start](#start)
6. [Without PostgreSQL: one container on SQLite](#without-postgresql-one-container-on-sqlite)
7. [Enable Banking](#enable-banking)
8. [Install the web app on a phone or a computer](#install-the-web-app-on-a-phone-or-a-computer)
9. [Upgrade](#upgrade)
10. [Configuration reference](#configuration-reference)
11. [Kubernetes](#kubernetes)

## Before you start

> [!WARNING]
> Picsou is made for personal use on your own network. Read the [disclaimer](../README.md#disclaimer) before you
> open it to the internet.

You need [Docker](https://docs.docker.com/get-docker/) with Docker Compose v2.17 or later (v2.24 to
[close the plain-HTTP port](#close-the-plain-http-port) with the overlay file, v2.33 to build the connectors from
source with `--build`).

The images are published for amd64 and arm64, so there is nothing to compile. The app is
`ghcr.io/picsou-finance/picsou-finance`, each connector `ghcr.io/picsou-finance/picsou-finance/<bank>-auth`. They
were at `ghcr.io/cloeille/…` before 1.3.18: an install that names that address
[keeps receiving the new versions](features/docker-deployment.md#two-addresses-since-the-move).

## Get the files

```bash
git clone https://github.com/Picsou-Finance/picsou-finance.git
cd picsou-finance
git checkout "$(git describe --tags --abbrev=0 --match '[0-9]*')"   # the last release
[ -f docker/.env ] || cp docker/.env.example docker/.env
```

Stay on a release: `main` can name a connector whose image is not published yet, and `pull` then fails.

All the settings go in `docker/.env`, which Compose reads for every command. Each variable must appear once: edit
the line when it is already there.

## Choose your banks

These connections run inside the app, with nothing to add: Enable Banking, SimpleFIN, Wise, BoursoBank, CIC and
Crédit Mutuel, Crédit Mutuel and CIC employee savings, Natixis Interépargne, DEGIRO, Interactive Brokers, Yomoni,
Sofidy, Louve Invest, the crypto exchanges and the wallet addresses.

The others each run in a container of their own, off by default. Put the ones you need in `COMPOSE_PROFILES`,
separated by commas:

| Bank or service | Profile | Browser it runs |
|---|---|---|
| American Express | `amex` | Firefox, which you drive from Picsou |
| Amundi (employee savings) | `amundi` | Chromium |
| Banque Populaire | `banque-populaire` | Chromium |
| BNP Paribas, Hello bank! | `bnp` | Camoufox |
| Bourse Direct | `bourse-direct` | Chromium |
| Bricks (no screen in the app yet) | `bricks` | Camoufox |
| Caisse d'Epargne | `caisse-epargne` | Chromium |
| CORUM | `corum` | Chromium |
| Crédit Agricole (not connected to the app yet) | `credit-agricole` | none |
| Fortuneo | `fortuneo` | Chromium |
| La Banque Postale | `lbp` | Chromium |
| La Première Brique | `premiere-brique` | Camoufox |
| Revolut | `revolut` | Firefox, which you drive from Picsou |
| Société Générale | `sg` | Chromium |
| Trade Republic | `tr` | Chromium |
| All of them | `all-connectors` | |

A container with a browser may use up to 1 GB of memory, or 2 GB with Camoufox. One without uses up to 256 MB.

The app and its connectors recognise each other by a shared key, `APP_SIDECAR_API_KEY`, required as soon as one
connector is on: a connector refuses to start without it.

```bash
grep -q '^COMPOSE_PROFILES=' docker/.env || printf '\nCOMPOSE_PROFILES=%s\n' fortuneo,revolut >> docker/.env
grep -q '^APP_SIDECAR_API_KEY=' docker/.env || printf '\nAPP_SIDECAR_API_KEY=%s\n' "$(openssl rand -base64 32)" >> docker/.env
```

**To add a bank later**, add its profile to the list, then run `pull` and `up -d` again.

**To remove one**, take it off the list, then stop its container. `up -d` and `down` leave it running, and the app
would go on syncing through it:

```bash
docker compose -f docker/docker-compose.yml rm --stop --force fortuneo-auth
```

A bank whose container is not running shows as "unavailable" when you sync it.

**Upgrading an install from before the profiles**, which ran every connector? Set
`COMPOSE_PROFILES=all-connectors`, or list your banks and stop the other containers as above.

> [!TIP]
> **A bank stopped syncing after an upgrade?** The app now talks to BoursoBank, CIC, Crédit Mutuel and CIC employee
> savings, DEGIRO and Natixis itself. To go back to their container, set `APP_NATIVE_SIDECARS=false` in
> `docker/.env` and add the bank's profile (`bourso`, `cic`, `cmes`, `degiro`, `natixis`), only in
> `docker/docker-compose.yml` (Helm: `nativeSidecars: false`). Then tell us in an issue: the next release removes
> these five containers.

## HTTPS: decide before the first launch

**You need HTTPS to connect a bank through Enable Banking.** It refuses `http://` return addresses for a production
application, the only kind that lists real banks. You also need it to
[install the web app](#install-the-web-app-on-a-phone-or-a-computer) on another device.

Decide now, because the setup wizard stores three values taken from the address you open it on. Over HTTPS they are
right with nothing to type. Over HTTP you would have to [correct them by hand](#add-https-to-an-install-already-set-up).

You do not need Enable Banking, and Picsou stays on this machine? Skip to [Start](#start).

### Choose an address

Picsou comes with an optional [Caddy](https://caddyserver.com/) proxy, off by default so that it cannot collide with
one you already run ([your own proxy](#your-own-reverse-proxy)). Caddy picks the certificate from `PICSOU_DOMAIN`:

| `PICSOU_DOMAIN` | Certificate | What you do |
|---|---|---|
| A real domain (`picsou.example.com`) that points to this machine, ports 80 and 443 reachable | Let's Encrypt, trusted everywhere | **Nothing.** Issued and renewed on its own |
| A local IP (`192.168.1.50`), or a `.local` or `.internal` name | Caddy's own authority | [Trust it once on each device](#trust-the-internal-certificate) |
| `picsou.localhost` (the default) | Caddy's own authority | Works **only on the Docker machine**: fine for a try, useless from a phone |

A real domain is worth the effort: it is the only choice with no step on each device. It has to be reachable from the
internet only while the certificate is issued.

With a local IP, some clients do not say which host they want (TLS SNI). Caddy then falls back on `PICSOU_DOMAIN`, so
it still finds the right certificate.

### Turn it on

Add `tls` to `COMPOSE_PROFILES` in `docker/.env`, for example `COMPOSE_PROFILES=fortuneo,revolut,tls`, and set the
address:

```bash
# The leading \n protects a .env with no line break at its end.
printf '\nPICSOU_DOMAIN=picsou.example.com\n' >> docker/.env
```

Then [start](#start), and check before you open the wizard:

```bash
curl -sk -o /dev/null -w 'https=%{http_code}\n' https://picsou.example.com/
curl -s  -o /dev/null -w 'http=%{http_code} -> %{redirect_url}\n' http://picsou.example.com/
```

Expect `https=200` and a redirect `http=308`. Plain HTTP stays open on port 8080 for now: it is your way back in if a
device does not trust the certificate yet.

### Trust the internal certificate

Only without a real domain. Nobody can do this remotely: each device must be told once that your authority is
legitimate. Export its root certificate:

```bash
docker compose -f docker/docker-compose.yml cp \
  proxy:/data/caddy/pki/authorities/local/root.crt ./picsou-root-ca.crt
```

Install it with Keychain Access on macOS, `certmgr.msc` on Windows, `update-ca-certificates` on Linux, and Settings >
Security > Encryption & credentials on Android. Firefox keeps its own list, in Settings > Privacy & Security >
Certificates.

On an iPhone, trust only the certificate you exported yourself:

1. Send `picsou-root-ca.crt` to the iPhone, for example with AirDrop. Open it and allow the profile download.
2. In **Settings**, tap **Profile Downloaded**, then **Install**
   ([Apple's steps](https://support.apple.com/en-us/102400)).
3. In **Settings > General > About > Certificate Trust Settings**, turn on
   [full trust](https://support.apple.com/en-us/102390) for it.

Only your own devices need this. Enable Banking never opens the return address, your browser does, so an internal
certificate is enough to connect a bank.

### Close the plain-HTTP port

Do this once HTTPS works on every device you use. Until then, port 8080 serves the whole app unencrypted to your
network, passwords included. The overlay file stops publishing it:

```bash
docker compose -f docker/docker-compose.yml \
               -f docker/docker-compose.no-http.yml \
               up -d
```

Keep both `-f` from then on, or the port opens again. The file needs Compose v2.24 or later. On an older one, comment
out the `ports:` block of `app` in `docker/docker-compose.yml`.

### Turn on HSTS

**Only with a certificate trusted everywhere (Let's Encrypt).** `HSTS_ENABLED` tells browsers to refuse plain HTTP for
this address for a year. It is off by default. Turn it on if your Picsou is reachable from the internet: nothing else
stops a browser from being sent back to plain HTTP.

```bash
printf '\nHSTS_ENABLED=true\n' >> docker/.env
docker compose -f docker/docker-compose.yml \
               -f docker/docker-compose.no-http.yml \
               up -d --force-recreate app
curl -sI https://picsou.example.com/ | grep -i strict-transport   # one line when it is on
```

`--force-recreate app` matters: a plain `up -d` can keep the old value. To ask the app without the proxy in front:

```bash
docker compose -f docker/docker-compose.yml exec app \
  curl -sI -H 'X-Forwarded-Proto: https' http://127.0.0.1:8080/actuator/health \
  | grep -i strict-transport
```

> [!WARNING]
> Never turn it on with an internal or mkcert certificate. The browser remembers the rule, then no longer offers to
> continue past a certificate it does not trust. Picsou cannot undo it: you have to clear the HSTS state in the
> browser itself (`chrome://net-internals/#hsts`).

### Your own reverse proxy

Leave the `tls` profile off and point Traefik, Nginx Proxy Manager or a Cloudflare Tunnel at port 8080 of the app.

- The proxy **must** send `X-Forwarded-Proto: https`, which these three do by default. Traefik sends `wss` for a
  WebSocket, which the app also counts as HTTPS.
- Set `PICSOU_PROXY_IP` in `docker/.env` to the exact IPv4 address of the proxy as the app sees it, then recreate the
  app. It believes the client addresses sent by that proxy only
  ([details](features/docker-deployment.md#trusted-proxy-client-addresses)).
- Leave `ALLOWED_ORIGINS` empty and keep `SECURE_COOKIES=true`: the app recognises its own address from what the proxy
  sends.

### Add HTTPS to an install already set up

The wizard stored three values in the **database**, which wins over `docker/.env`: changing the variables has no
effect.

1. [Turn on HTTPS](#turn-it-on) and start the stack again. Keep port 8080 open for now.
2. Sign in over HTTPS, then correct the values:

   | Setting | Where | New value |
   |---|---|---|
   | Return address | Settings > Banks & Integrations > Enable Banking | `https://<domain>/sync/callback` |
   | Allowed addresses | Settings > Members & Access > Site access | add `https://<domain>` |
   | Session over HTTPS only | Settings > Members & Access > Site access | on, **last**, once you have signed in over HTTPS |

3. Put the same return address in the Enable Banking portal.
4. Once every device works over HTTPS, [close the plain-HTTP port](#close-the-plain-http-port).

You may not need the second line: the app usually recognises its own address behind the proxy. Add it if you get a 403.
You can also set `ALLOWED_ORIGINS` in `docker/.env`, restart, then use **Take the list from the server** under
**Advanced** in Site access. It is the one place where a variable replaces the stored value.

> [!WARNING]
> **Once the session is over HTTPS only, plain HTTP no longer lets you in.** The browser drops the session cookie, and
> you land back on the sign-in page with no error. If HTTPS breaks later (expired certificate, lost `caddy_data`
> volume, DNS change), turn the setting off in the database and restart:
>
> ```bash
> docker compose -f docker/docker-compose.yml exec db \
>   psql -U picsou -d picsou -c \
>   "update app_setting set value='false' where setting_key='app.secure-cookies';"
> docker compose -f docker/docker-compose.yml restart app
> ```

## Start

```bash
docker compose -f docker/docker-compose.yml pull
docker compose -f docker/docker-compose.yml up -d
```

Open your HTTPS address, or http://localhost:8080 on the same machine. The setup wizard creates the administrator, the
allowed addresses and, if you want, Enable Banking.

On the first launch the app creates `JWT_SECRET` and `CRYPTO_ENCRYPTION_KEY` and keeps them in the `picsou_data` volume
(`/data/.secrets/`). The database password is `picsou` unless you set `POSTGRES_PASSWORD` in `docker/.env` before that
first launch.

**Which version you get.** `PICSOU_TAG` in `docker/.env` chooses it for the app and its connectors together: `latest`
by default (also named `stable`, a release about every week or two), a fixed one such as `1.3.18`, or `nightly` to try the
next version early. A version before 1.3.18
[needs the Compose files of its own tag](features/docker-deployment.md#two-addresses-since-the-move). Back up before a
nightly: it can change the database, and an older version then refuses to start, so you stay on `nightly` until the next
release ([release channels](features/docker-deployment.md#release-channels)).

**Building from source**, for contributors: `docker compose -f docker/docker-compose.yml up --build`.

**`networks have overlapping IPv4`?** The app always joins a small network, `172.30.253.0/29`, even without `tls`. If it
collides with one of yours, set `PICSOU_PROXY_SUBNET`, `PICSOU_PROXY_IP` and `PICSOU_PROXY_IP_RANGE` together in
`docker/.env`: a free subnet, one address in it for the proxy, and a range in it that contains neither that address nor
the gateway ([requirements](features/docker-deployment.md#trusted-proxy-client-addresses)).

## Without PostgreSQL: one container on SQLite

The lightest install: one container and one volume, with the database inside the app.

```bash
docker compose -f docker/compose.sqlite.yml pull
docker compose -f docker/compose.sqlite.yml up -d
```

Or without Compose:

```bash
docker run -d --name picsou --restart unless-stopped \
  -p 8080:8080 \
  -e DATABASE_URL=sqlite:///data/picsou.db \
  -v picsou_data:/data \
  ghcr.io/picsou-finance/picsou-finance:latest
```

Everything is under `/data`: `picsou.db`, `.secrets/` and `keys/`. The banks work as [above](#choose-your-banks), with the
same profiles, except the five that `APP_NATIVE_SIDECARS=false` brings back: they have no container here. Nor is there a `tls`
profile: use [your own proxy](#your-own-reverse-proxy). PostgreSQL remains the default for several members.

### Back up SQLite

**Never copy `/data/picsou.db` with `cp` or `tar` while the container runs.** SQLite writes to three files (`picsou.db`,
`picsou.db-wal`, `picsou.db-shm`), and a copy made during a write can be corrupt. Use one of these, and always save
`/data/.secrets/` with it, or the bank sessions and API keys can no longer be read:

- **While it runs**, with SQLite's own backup:

  ```bash
  sqlite3 /path/to/data/picsou.db ".backup '/path/to/backups/picsou.db'"
  ```

- **With a short stop**:

  ```bash
  docker compose -f docker/compose.sqlite.yml stop app
  # Copy /data/picsou.db (with -wal and -shm if present) and /data/.secrets/
  docker compose -f docker/compose.sqlite.yml start app
  ```

## Enable Banking

Enable Banking connects most European banks through their official access (PSD2). It is optional and needs a free
[account](https://enablebanking.com/) of your own.

- The wizard, or **Settings > Banks & Integrations**, creates the key pair and shows the public key to upload to the
  Enable Banking portal. The private key stays in the `picsou_data` volume (`/data/keys`).
- You can import your own key instead: an unencrypted PKCS#8 RSA private key (`-----BEGIN PRIVATE KEY-----`). Convert
  a PKCS#1 one (`BEGIN RSA PRIVATE KEY`) with `openssl pkcs8 -topk8 -nocrypt -in key.pem -out key-pkcs8.pem`.
- Register `https://<domain>/sync/callback` in the portal. It must match exactly, or the bank connection fails with
  `REDIRECT_URI_NOT_ALLOWED`.
- If your application is in restricted mode ("Activate by linking accounts"), link each bank's accounts in the
  portal before you add that bank in Picsou.

More in [Bank sync](features/bank-sync.md).

## Install the web app on a phone or a computer

Picsou installs like an app from the browser. Open its [HTTPS address](#https-decide-before-the-first-launch) on the
device and check that no certificate warning shows. `picsou.localhost` works only on the server itself.

In **Settings**, select **Install Picsou**: the browser asks you to confirm, or Picsou shows the steps for your device.
You can also do it from the browser:

- **iPhone**: in Safari, open **Share**, then **Add to Home Screen**. Turn on **Open as Web App** if it shows, then tap
  **Add**.
- **Windows**: in Microsoft Edge, select the **App available** icon in the address bar, then **Install**.

It opens in its own window and needs a connection to your server.

## Upgrade

Back up first, then move your files to the new release:

```bash
git fetch --tags origin
git checkout "$(git describe --tags --abbrev=0 --match '[0-9]*' origin/main)"
```

- **For an install you rely on**, use the [release script](features/release-deployment.md#usage). It backs the database
  up, tries the migrations on a copy, applies them, then checks that the app answers.
- **Otherwise**, run the two commands of [Start](#start) again. `pull` is not optional: Compose does not look for a newer
  `latest` on its own.

To move an install to another machine, copy its volumes and `docker/.env`
([steps](features/docker-deployment.md#moving-the-stack-to-another-machine)). To go from the desktop app to a server, use
the [encrypted archive](features/docker-desktop-archive.md#ui) during the setup.

## Configuration reference

Everything is optional. `docker/.env.example` holds the same variables with their comments.

> [!NOTE]
> `ENABLEBANKING_REDIRECT_URI`, `ALLOWED_ORIGINS` and `SECURE_COOKIES` stop having an effect once the wizard has stored
> their value: [change them in the app](#add-https-to-an-install-already-set-up).

### App and database

| Variable | Default | Description |
|---|---|---|
| `PICSOU_TAG` | `latest` | Version of the app and its connectors |
| `COMPOSE_PROFILES` | empty | [Connectors](#choose-your-banks) and `tls`. Empty: the app and the database only |
| `APP_SIDECAR_API_KEY` | none | Required with a connector. `openssl rand -base64 32`. After a change, recreate the app and every connector together |
| `APP_NATIVE_SIDECARS` | `true` | `false` brings back the containers of BoursoBank, CIC, CMES, DEGIRO and Natixis until the next release removes them |
| `DATABASE_URL` | PostgreSQL | `sqlite:///data/picsou.db`, or a `postgres://` or `postgresql://` address. Wins over `SPRING_DATASOURCE_URL` |
| `POSTGRES_PASSWORD` | `picsou` | Set before the first launch. Shared by the app and PostgreSQL |
| `JWT_SECRET` | generated | `openssl rand -base64 48` |
| `CRYPTO_ENCRYPTION_KEY` | generated | `openssl rand -base64 32` |
| `APP_TELEMETRY_DSN` | empty | Anonymous reports. Empty: the collector of an official release, and nothing is sent before an administrator accepts ([details](features/telemetry.md)). An address: your own collector. `off`: no reports and no question |
| `APP_USERNAME`, `APP_PASSWORD_HASH` | none | Create the administrator without the wizard: `htpasswd -bnBC 12 "" YOUR_PASSWORD \| tr -d ':\r\n'` |
| `ENABLEBANKING_*` | none | Configure Enable Banking without the wizard. The return address must be `https://` |
| `<BANK>_AUTH_URL` | `http://<bank>-auth:8001` (`revolut`: port 8002) | Address of a connector you run elsewhere, for example `BNP_AUTH_URL`. It also wins over `APP_NATIVE_SIDECARS`. The names are in [`sidecars.tsv`](../backend-rs/src/sidecars.tsv) |

The password hash contains `$` signs. Write it as it is in `docker/.env`, without quotes. In a shell, always use single
quotes: `export APP_PASSWORD_HASH='$2a$12$...'`.

### Address and HTTPS

| Variable | Default | Description |
|---|---|---|
| `PICSOU_DOMAIN` | `picsou.localhost` | Address that Caddy serves, with the `tls` profile |
| `HSTS_ENABLED` | `false` | `true` only with a [certificate trusted everywhere](#turn-on-hsts) |
| `ALLOWED_ORIGINS` | empty | Extra addresses that may call the app, for example `https://picsou.example.com`. Leave empty when the app has a single address |
| `SECURE_COOKIES` | `true` | `false` only without HTTPS |
| `PICSOU_PROXY_IP`, `PICSOU_PROXY_SUBNET`, `PICSOU_PROXY_IP_RANGE` | `172.30.253.…` | [Your own proxy](#your-own-reverse-proxy), or a [subnet that collides](#start) |

### Single sign-on

On when `SSO_ISSUER_URI` and `SSO_CLIENT_ID` are both set. Register the return address
`https://<host>/login/sso/callback` at your provider. The details and a full Zitadel example are in
[SSO login](features/sso-login.md).

| Variable | Default | Description |
|---|---|---|
| `SSO_ISSUER_URI` | none | OIDC issuer, spelled exactly as in the provider's discovery document. A wrong value logs an error and leaves SSO off |
| `SSO_CLIENT_ID` | none | Client ID given by the provider |
| `SSO_CLIENT_SECRET` | empty | Empty: public client, PKCE only. Set: `client_secret_basic` with PKCE |
| `SSO_PROVIDER_NAME` | `SSO` | Name on the button ("Sign in with Zitadel"), 40 characters at most |
| `SSO_SCOPES` | `openid,profile,email` | `openid` is always added. Add `groups` for Pocket ID or Authelia, not for Zitadel with its groups Action |
| `SSO_GROUPS_CLAIM` | `groups` | Exact name of the claim that holds the groups, for example `urn:zitadel:iam:org:project:roles` |
| `SSO_ADMIN_GROUP` | none | Group whose members are administrators. While it is set, the first administrator is created by SSO and the password form is refused |
| `SSO_SESSION_REVALIDATE_AFTER` | `24h` | Longest an SSO session lasts before it goes through the provider again |
| `SSO_IDP_LOGOUT` | `false` | `true` also signs out of the provider. Register `https://<host>/login` as the post-logout address |

## Kubernetes

The Helm chart in [`charts/picsou`](../charts/picsou/README.md) deploys the same images: the app, the connectors, an
optional single PostgreSQL, network policies, and a job that migrates the database before each upgrade. HTTPS ends at
your Ingress or Gateway.

```bash
helm install picsou oci://ghcr.io/picsou-finance/charts/picsou -n picsou --create-namespace -f values.yaml
```

Each release publishes the chart under its version. Every push to `main` also publishes a pre-release (`--devel`) tied to
the images of that commit.
