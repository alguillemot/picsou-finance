# Feature: The snapshot contract (version 1)

> Last updated: 2026-12-22

## Context

A snapshot is what a source read of a member's accounts, in one JSON document: accounts and
their positions. It is the document of the connectors that live outside this repository
(#1264): a member's own script pushes it, and an external connector will answer it. The format,
its checks and the reasons for both are settled here, once, for every sender
([ADR](../decisions/2026-12-22-snapshot-contract-v1.md)). Nothing is written by this part: the
write and the route that receives a snapshot build on it.

## How it works

```json
{
  "contractVersion": 1,
  "snapshotComplete": true,
  "accounts": [
    {
      "id": "portfolio",
      "name": "My Club portfolio",
      "type": "BROKERAGE",
      "currency": "EUR",
      "balance": "18450.00",
      "holdings": [
        { "id": "deal-2041", "name": "Acme Robotics (Series B)", "quantity": "120",
          "value": "12500.00", "pnl": "2500.00", "priceDate": "2026-09-30" },
        { "id": "deal-2188", "name": "Northwind Energy", "isin": "FR0019990001",
          "quantity": "50", "averageBuyIn": "100", "value": "5950.00" }
      ]
    },
    { "id": "wallet", "name": "My Club wallet", "type": "CHECKING", "currency": "EUR",
      "balance": "320.50" }
  ]
}
```

A sender wraps it in an envelope of its own, which says who it is; the snapshot is the same
object in every envelope.

### The fields (version 1, revision 1)

Amounts are decimal strings and nothing else (`"1234.56"`, `"-12"`: no `+`, space, exponent or
separator; below 10^12, at most 8 decimals), dates are ISO, and an account's amounts are in its
own `currency`. A field the table does not list is refused.

| Field | | Notes |
|---|---|---|
| `contractVersion` | required | `1` |
| `snapshotComplete` | required | `false` when the source could not read everything: nothing is written |
| `accounts[]` | required | at most 50 |
| account `id` | required | the source's own id, stable: 1 to 64 of `A-Z a-z 0-9 . _ -`, unique in the snapshot |
| account `name` | required | at most 100 characters |
| account `type` | required | `BROKERAGE`, `COMPTE_TITRES`, `PEA`, `ASSURANCE_VIE`, `PER`, `CRYPTO`, `CROWDFUNDING`, `CHECKING`, `SAVINGS` or `OTHER` |
| account `currency` | required | `EUR`, the only one this version reads |
| account `balance` | required | not negative, except on `CHECKING` (an overdraft) |
| account `cash` | optional | uninvested cash, only with `holdings` |
| account `holdings[]` | see below | at most 2,000 |
| holding `id` | required | stable, unique in the account, same form as an account id |
| holding `name` | required | at most 255 characters |
| holding `isin`, `ticker` | optional | each instrument once per account; `ticker` is required on a `CRYPTO` account, which is priced by ticker alone |
| holding `quantity`, `value` | required | `value` is the source's own valuation of the position |
| holding `pnl` or `averageBuyIn` | optional | what the position cost, stated once: its gain (at most its `value`), or its average price per unit. Giving both is refused |
| holding `unitPrice`, `quoteCurrency`, `priceDate` | optional | the price the source shows, its currency, its date (1900 to 2100) |

`holdings` absent and `holdings: []` are two things. The list is required on the types that hold
positions (`BROKERAGE`, `COMPTE_TITRES`, `PEA`, `ASSURANCE_VIE`, `PER`, `CRYPTO`) and allowed on
`CROWDFUNDING`; on the other types only the empty list is read. `[]` says the account holds
nothing any more and empties it. Absent says the snapshot carries no positions for the account:
it is then written with its balance alone, and refused if positions are stored for it, since a
new balance beside old positions would show a wrong total.

### The checks

`connectors::snapshot::validate` checks the document alone, the same way whoever sends it, and
gives back the only value a write accepts (`Checked`):

1. Every field that breaks a rule is reported at once, by its path (`snapshot.accounts[0].holdings[2].value`).
2. Then `snapshotComplete: false` refuses the whole snapshot (`PORTFOLIO_INCOMPLETE`): the source
   said its read was partial.
3. Then each account that holds positions must add up: the values of its `holdings` plus its
   `cash` make its `balance`, to a cent a position and never more than 1.00 over the account.
   Otherwise the snapshot is refused the same way.

It also works out what each account cost, for the balance point a write records: `cash` plus the
cost of each position (`value - pnl`, or `averageBuyIn × quantity`). As soon as one position
gives neither, and for an account without positions, it is the balance itself: the account then
shows a gain of 0 until the source gives the missing cost, never a gain it cannot prove. The
valuation computes the same figure from stored positions, so a day with a snapshot and a day
without agree.

A position is stored under its `ticker`, else its `isin`, else a code derived from its account's
key and its id (`UNLISTED-…`) that no price source is ever asked for: the same from one snapshot
to the next whatever the names, and never shared with another account.

### Who sends it

A sender outside Picsou is named by `ExternalSource`: a `source` id (2 to 24 lowercase letters,
digits or dashes), which makes the stored key of each account, `ext_<source>_<account id>`, and
a `provider`, the name shown on the accounts. A `provider` that is the name of a built-in
connector is refused, whatever its case: built-in code still finds accounts by that name.

### Versions

`contractVersion` is required. A change that would break a sender raises it. A field or a value
added within a version raises `revision` (`connectors::snapshot::REVISION`), which a receiver
tells its senders: one that has seen revision N may use every field listed here up to N, and
one that sends a newer field to an older Picsou gets the 422 that names it.

### Key files

- `backend-rs/src/connectors/snapshot/model.rs`: the document, declared with `strict_body!`.
- `backend-rs/src/connectors/snapshot/validate.rs`: the rules on the document alone.
- `backend-rs/src/connectors/snapshot/source.rs`: `ExternalSource` and `Target`, whose accounts
  a snapshot may write.
- `backend-rs/src/ledger/providers.rs`: `UNLISTED_LINE_PREFIX` in `is_fund_code`, and
  `is_built_in_name`.

## Technical choices

| Choice | Why | Rejected alternative |
|--------|-----|----------------------|
| Unknown fields refused | A snapshot is a write: a field read as nothing is data lost without a word. Refusing can be relaxed later, ignoring cannot be tightened | Ignoring them, the rule of the other request bodies |
| The currency on the account | A wallet in euros and a pocket in pounds come in one reading | One currency for the snapshot |
| `holdings` absent is not `[]` | A source that could not read the positions of one account must not empty it | Defaulting to an empty list |
| One generic rule for an unlisted position (`UNLISTED-` in `is_fund_code`) | A source is not known to the code, so a list of sources never priced cannot grow with each one | Adding each source to `NEVER_MARKET_PRICED` |
| A cost stated once per position, none for the account | Two figures for one cost can disagree, and the valuation recomputes the account's cost from its positions every day | `invested` on the account, as #1264 first drafted |
| A `provider` equal to a built-in connector's name is refused | Syncs and the valuation still find accounts by that name: the account would be valued, synced or closed as one of theirs | Trusting the sender |

## Gotchas / Pitfalls

- `transactions` and `loans` are sections the contract names but this version does not read:
  sending one is refused, never dropped in silence.
- The list of built-in names (`BUILT_IN_NAMES`) is kept by hand; a unit test fails when a
  sidecar bank or a valuation list names a provider it lacks.
- A `ticker` is trusted as a market symbol: a made-up one that happens to be quoted would be
  priced by the market. Leave it out for a position no market knows. On a `CRYPTO` account a
  position must give one.
- Every struct of the document goes through `strict_body!`: a nested type with a plain derive
  would ignore unknown fields again.

## Tests

Unit tests, in the files they test:
- `connectors/snapshot/validate.rs`: each rule of an account and of a position names the field
  that breaks it; one instrument per account and the caps; the tolerance (a cent a position, one
  unit an account); the derived cost, and the balance when a cost is missing.
- `connectors/snapshot/model.rs`: the form of an amount; the stored ticker, and the code of an
  unlisted position (its own, stable, never shared with another account).
- `connectors/snapshot/source.rs`: the prefix of an external source, and the names it cannot take.

## Links

- Related ADR: [The snapshot contract, version 1](../decisions/2026-12-22-snapshot-contract-v1.md)
- Issue: #1264
