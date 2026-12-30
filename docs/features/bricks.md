# Feature: Bricks.co connector (`bricks-auth`)

> Last updated: 2026-12-29

## Context

Bricks.co sells fractional real-estate project bonds ("bricks"). It has no API for members, so a
browser sidecar signs in as the member and reads the portfolio the web app shows; the backend
connector (`backend-rs/src/connectors/bricks`) turns it into accounts (issue #902). The
member signs in from the Connections page (`BricksPanel.tsx`, the shared `SidecarSessionPanel`).

## How it works

Cloudflare answers a managed challenge to any non-browser client of `api.bricks.co`, and headless
Chromium was challenged intermittently on the sign-in request. The sidecar therefore runs a headful
Camoufox (Firefox) under the shared Xvfb entrypoint, on the `sidecar-camoufox` base, like `amex-auth`
and `bnp-auth`.

The login never drives the form. From `https://app.bricks.co/`, the page itself calls the better-auth
endpoints the app calls, as same-origin-with-credentials `fetch`es:

1. `POST /initiate` (e-mail, password) opens the browser, calls `POST /api/auth/sign-in/email`, then
   `POST /api/auth/two-factor/send-otp` (Bricks e-mails a code), and parks the browser in the shared
   `PendingStore` for five minutes. An account without 2FA gets its session at once; an
   authenticator-app (TOTP) account gets `MFA_TYPE_UNSUPPORTED`.
2. `POST /complete` (process id, code) calls `POST /api/auth/two-factor/verify-otp`. A wrong code
   (400/401) leaves the attempt open (`INVALID_OTP`); a spent one (403) closes it
   (`AUTH_ATTEMPT_EXPIRED`). It returns the browser's cookies as `sessionState`.
3. `POST /portfolio` (`sessionState`) restores those cookies and reads `/investor/portfolio/properties`,
   one `/investor/portfolio/properties/{id}` per ongoing contract,
   `/investor/portfolio/wealth/home-metrics` and `/customers/balances`. It answers every contract
   (refunded ones at 0), the contracts' total and the wallet in euros, with the refreshed
   `sessionState`. One browser runs at a time: a portfolio read took about 980 MiB and
   other sites up to 1.8 GiB of the container's 2 GiB, so a second call while one runs (a
   login waiting for its code included) gets `UPSTREAM_UNAVAILABLE`. The reads after the page opens get 60 seconds in all, inside the
   backend's 150, or answer `UPSTREAM_UNAVAILABLE`.

   Each contract also carries `details`: its type, status, dates, what was paid, the capital that came
   back and the past revenues. `walletOperations` is the wallet's history, read last from
   `/wallet-transactions` (50 per page, `cursor` an offset, until an empty page), and
   `walletReconciled` says whether it makes the balance to the cent: the `confirmed` operations, plus
   the debits still `waiting`, which Bricks has already taken. A payout is one operation, with its
   share per contract in `parts`.

   None of this can fail a sync. A figure the sidecar cannot read is null; an unknown status, type or
   kind is passed on as Bricks writes it; a history it cannot read whole, or that does not fit in what
   is left of the 60 seconds, is null as a whole.

A session lived 30 days on the account this was verified against (better-auth `expiresAt`).

### Backend connector

The routes follow the other sidecar connectors: `POST /api/bricks/auth/initiate` (`email`,
`password`), `POST /api/bricks/auth/complete` (`processId`, `code`, 4 to 10 digits),
`POST /api/bricks/sync`, `GET /api/bricks/status` and `DELETE /api/bricks/session`. Sign-ins are
limited to 5 per 15 minutes per IP and codes to 10, so a mistyped code can be typed again. The session
lives in `sidecar_session` (bank `BRICKS`, PostgreSQL V172, SQLite V19), encrypted, with no stored
password: Bricks e-mails a code at every sign-in, so an expired or unreadable session
(`SESSION_EXPIRED`, `INVALID_SESSION_STATE`) deactivates the row and waits for the member to
reconnect. The scheduled sync and the MCP sync tools report it as `NEEDS_REAUTH`.

Each sync writes, under the provider `Bricks`:

- one `CROWDFUNDING` account, `bricks_contracts`, named "Bricks", with a line (`account_holding`,
  quantity 1) per contract still held, replaced wholesale at each import. A line is valued at
  `investedCurrentValue`, the figure Bricks shows, and named after the property. Its ticker is
  `BRICKS-` and a hash of the `propertyId`, so a renamed contract keeps its line, and the prefix
  keeps it away from market quotes and security profiles. A contract at 0 or no longer
  listed (resold) has no line; one still running at 0 keeps its sheet. The account is only created once a contract is
  held or a finished one has its sheet;
- one `CHECKING` account, `bricks_wallet`, at the wallet's `totalBalance`. Interest and refunds land
  there.

The backend repeats the sidecar's checks (EUR only, `snapshotComplete`, amounts in whole cents, the
contracts adding up to `contractsTotalEur`) and writes nothing when one fails. The refreshed
`sessionState` the sidecar returns replaces the stored one in the same transaction as the accounts.

**A royalty contract's line costs what was paid for its bricks**, fees aside, less the capital that
came back (a lot of the project resold): its gain is what Bricks revalued it by. A bond is worth the
capital still lent, and costs the same, as La Première Brique's loans do: counted against the amount
first lent, each repayment would read as a loss. When Bricks does not say enough, the cost is the
value. What a contract pays is in the wallet's transactions and on its sheet, never in its line's gain.

**The wallet's operations are its transactions** (`bricks/wallet.rs`), one each, keyed by Bricks' own
id. They are imported only when the sidecar says they make the balance. Only `confirmed` ones are
written; one stored earlier that Bricks has called off since is deleted.

| Operations | Filed as |
|------------|----------|
| Payouts, coupons, the wallet's own gains | capital income, typed `INTEREST` |
| Withholding tax | taxes |
| Purchases, resales, capital that comes back, Bricks' own shares | internal transfer, left out of the budget |
| Top-ups, withdrawals | internal transfer, paired with the bank's side |
| Marketplace fees, referral bonuses, any unknown kind | a plain line, for the member's rules |

A payout covering several contracts is one line, not one per contract. A resale is
written for what it brought in, so what it earned is not in the budget: the finished contract's sheet has it.
The wallet's past is drawn from these transactions when they start from an empty wallet, make the
balance and never go below zero.

**Each contract held has a sheet** (`bricks/sheets.rs`), a row of `crowdfunding_loan` like La Première
Brique's loans, product `BOND` or `ROYALTY`, tied to its line by `ticker`. What is left in it is the
line's cost, what came back is what was paid less that, and each revenue or return of capital is a
paid instalment. Its current value is the line's: it is not stored twice.

- Its account, its contracts (by their `BRICKS-` ticker) and its connection wear Bricks' own mark, see
  [bank-logos.md](./bank-logos.md).
- The screens are La Première Brique's (`components/crowdfunding`), with a contract's own words. A
  contract is shown at its line's value, and its gain is its revenue plus what Bricks revalued it by
  (`withLineValue`, from the line's own gain). The account's summary shows the revenue alone.
  `repayment-default` reads "in default", counted apart from late: Bricks still gives a value, so
  its gain is what it paid, without a colour, with a note that nothing guarantees the value, and no
  loss is worked out. A contract still running without a line (valued at 0, or sold in a way the
  wallet does not show) stays listed, its value and its gain a dash.
- Nothing is scheduled: Bricks names the month of the next revenue, never the day. So nothing is in the
  coming instalments, and the sheet has no end date.
- A bond is late when Bricks says `repayment-delay` or `repayment-default`. The status is kept as
  Bricks writes it. One in default that Bricks values lower has repaid nothing for it: only the capital
  seen coming back counts. What a bond repays is read from the wallet, no page gives
  it: a sync that cannot read the wallet leaves it out until the next one. A type other than `royalty` is read as a bond.
- A contract whose type, amount paid, revenues or returned capital is unknown (one partly sold on the
  marketplace, for instance) has no sheet, or keeps the one it had, marked `stale` and as late as it was. One that has paid nothing yet is not stale.
- A contract no longer held (sold, refunded) is closed from the wallet's operations
  (`bricks/finished.rs`), since Bricks no longer shows its page: its purchases, its sales and returned
  capital, and its share of each payout, which names it but gives no id. One sold before the first sync
  gets its sheet too. Its result is the sales and the revenues less the purchases, fees and tax aside.
- It is closed only when the history makes the balance and tells it in full. An unknown kind or a
  pending operation on it, a payout without its shares or to a name no contract has, two contracts of
  one name, or a type nobody gave
  (bought on the marketplace, never synced while held) leaves it out, or as its last sheet had it.
- The sheet goes when nothing was ever put in (a purchase called off or refunded), and when a contract
  closed earlier is held again without Bricks saying enough for a new one, or is now the member's, in an
  account of their own.

**The contracts' past is drawn once** (`bricks/curve.rs`), on the days before the account's oldest
point, from the wallet's operations: what each contract cost that day, nothing once it is sold. A
royalty contract follows its brick price over the months Bricks gives (`brickPriceChart`, 12 at most),
once its last purchase is made: Bricks does not say here how many bricks each one brought.
Bricks does not date an older change of price, so it shows on the first of these months. No point
already stored is touched. Nothing is drawn when the operations do not make what each line cost, such as
a contract partly sold, nor while an account per contract of an earlier version is still there: it
holds its own past, which would count twice.

Earlier versions wrote one account per contract (`bricks_property_<propertyId>`). No screen connected
Bricks then, so nothing migrates them: each import puts them at 0. Their past stays on them and goes if
the member deletes them, and their goals have to be linked to the new account. One
the member made manual (converted to an SCPI or a peer loan) is theirs: it stays as it is, and its
contract gets no line, so it is not counted twice. Deleting it hands the contract back to the sync. The
new account is visible and lists every other contract, even one whose old account was hidden or
deleted.

### Key files

- `frontend/src/components/sync/BricksPanel.tsx` — the sign-in
- `services/bricks-auth/main.py` — endpoints, browser plumbing, request guard
- `services/bricks-auth/portfolio_parser.py` — pure checks and cents-to-euros conversion
- `services/bricks-auth/contract_details.py`, `wallet_operations.py`, `lenient.py` — the optional readings
- `backend-rs/src/connectors/bricks/mod.rs` — routes, sync strategy, account writes
- `backend-rs/src/connectors/bricks/sheets.rs`, `finished.rs` — a sheet per contract, held or finished
- `backend-rs/src/connectors/bricks/curve.rs` — the contracts account's past
- `backend-rs/src/connectors/bricks/wallet.rs` — the wallet's operations as transactions, and its past
- `backend-rs/migrations/V172__bricks_sidecar_session.sql`,
  `backend-rs/src/db/sqlite/migrations/V19__bricks_sidecar_session.sql` — `BRICKS` in
  `sidecar_session`
- `backend-rs/src/sidecars.tsv`, `docker/*.yml`, `charts/picsou/values.yaml` — wiring (`BRICKS_AUTH_URL`,
  Compose profile `bricks`)

## Technical choices

| Choice | Why | Rejected alternative |
|--------|-----|----------------------|
| Camoufox, headful | Headless Chromium's sign-in POST was intermittently answered with Cloudflare's challenge | Chromium with the `corum-auth` settings |
| Calling better-auth from the page | Same TLS session and cookies as the app, no dependency on its markup | Filling the login form |
| One account, a line per contract | One investment with many contracts, as for La Première Brique ([ADR](../decisions/2026-12-14-premiere-brique-one-account.md)); done before the sign-in screen, so that no member who connects from it has accounts to migrate | An account per contract: a long account list, the resold ones left at 0 |
| Reconcile to the cent | The contracts must add up to `portfolioCurrentValue` and to the list's `total.value`, or nothing is written (`PORTFOLIO_INCOMPLETE`) | Writing whatever the list holds |

## Gotchas / Pitfalls

- Cloudflare's challenge has no CORS header: the page only sees "Failed to fetch". `_call` watches the
  response in Playwright and answers `CAPTCHA_BLOCKED` when it carries `cf-mitigated: challenge`.
- Only Bricks saying there is no session expires one: `get-session` answering 200 `null` or 401 is
  `SESSION_EXPIRED`, any other answer is `UPSTREAM_FORMAT_CHANGED`, so the member is not sent back to
  the e-mailed code by a hiccup. `_call` refuses redirects (`redirect: 'error'`), a body that stalls
  past the timeout stays `UPSTREAM_UNAVAILABLE`, and a page that closes during the challenge wait is a
  browser failure, not `CAPTCHA_BLOCKED`.
- Firefox's routing lets some sub-resource loads past the route handler. The route aborts every
  off-list request and `route_web_socket` closes every WebSocket; afterwards, an off-list request
  that could carry secrets (navigation, write verb, body, or a query on anything but a script or
  stylesheet) closes the browser, while a passive script load (Bricks loads
  `static.cloudflareinsights.com` and `cdp-eu.customer.io`) is only logged by host. A request the
  guard cannot read is judged by the strictest rule and closes the browser.
- The browser slot is freed only once Firefox is closed. The teardown runs in its own shielded task,
  so a client that hangs up mid-close cannot free the slot while the old browser still holds its
  memory and let a second one start.
- Each `propertyId` goes into a URL path. The parser refuses `.`, `..` and ids over 100 characters
  (`UPSTREAM_FORMAT_CHANGED`) before any detail read: percent-encoding keeps `.` and `..` as they are,
  and the browser would resolve them as dot segments with the member's cookies. The backend trims the
  id and applies the same rule, nothing stricter, so one unusual id cannot stop every contract's sync.
- A stored session is restored from its cookies only. Restoring its `origins` (localStorage) makes
  Playwright intercept a throwaway page with `bypassServiceWorker`, which Camoufox's Firefox refuses
  while the context blocks service workers: every sync then failed with `UPSTREAM_UNAVAILABLE`.
- Amounts are integer cents; a refunded contract is worth 0 and the wallet is outside the portfolio
  total.
- A contract missing from a complete answer loses its line: Bricks lists refunded contracts, so one
  it no longer lists (a resale, for example) is no longer held. An empty answer empties the account,
  since Bricks' own total must then be 0 too.
- A contracts account the member made manual (converted to a peer loan, say) is theirs: no contract is
  written to it.
- **What was checked, and what was not.** On a live account of ours (2026-12-29, royalty contracts
  only): the history and its paging, what was paid, the revenues, and a partial resale, where a royalty
  contract gives capital back. From public observations of other accounts, not checked on ours: every
  bond field (`financialStatus` and its values,
  `obligation_principal_repayment_*`, `withholding_tax`), the `waiting` and `canceled` statuses, and the
  refund some called-off purchases get as well. That refund is not reconciled when it would count twice.
- `interestRate` is a yearly rate already in percent, from the same public observations.
- Bricks also names the month of the next revenue (`nextRevenue.month`), never a day: not read.
- `brickPrice` is rounded after a partial repayment: what was paid less what came back is close to the
  contract's value, not equal to it.
- Picsou Desktop does not ship Camoufox sidecars, so `bricks-auth` is Docker/Kubernetes only.

## Tests

- `services/bricks-auth/test_portfolio_parser.py` — reconciliation and amount checks on synthetic data
- `services/bricks-auth/test_contract_details.py`, `test_wallet_operations.py` — the optional readings
  never fail a sync
- `services/bricks-auth/test_main.py` — URL allow-list, request guard, challenge detection, endpoint
  status mapping
- `services/bricks-auth/test_sidecar_auth.py` — shared sidecar-key contract
- `backend-rs/src/connectors/bricks/mod.rs` (unit) — the backend's portfolio checks
- `backend-rs/tests/integration/connectors/bricks.rs` — sync writes, refunded and missing
  contracts, the accounts per contract put at 0, session refresh and expiry, login mapping, against a stubbed sidecar
