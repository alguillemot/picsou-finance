# Feature: Connectors that live outside the repository

> Last updated: 2026-12-22

## Context

Some providers can only be read by a connector their member runs alone, which can never be
published here (#1264). An external connector is a small HTTP service the operator adds beside
Picsou and declares by configuration: nothing of it is built into Picsou, and none of its code
runs in the backend or in the browser. It describes itself with a manifest and answers with the
[snapshot contract](./snapshot-contract.md).

This note covers what exists so far: declaring connectors, and what the administrator is told
about each. Signing in and syncing come next.

## How it works

### Declaring a connector

```
APP_EXTERNAL_CONNECTORS=my-club=http://my-club-auth:8001,other=https://connector.example
APP_EXTERNAL_CONNECTOR_KEY_MY_CLUB=<at least 32 characters>
APP_EXTERNAL_CONNECTOR_KEY_OTHER=<another key>
```

- An id is 2 to 24 lowercase letters, digits or dashes, starting with a letter. It is part of
  the key of every account the connector writes (`ext_<id>_…`): changing it later starts over.
- Each connector has a key of its own, in `APP_EXTERNAL_CONNECTOR_KEY_<ID>` (the id in capitals,
  dashes as underscores). A third-party container never learns the key of the built-in sidecars
  (`APP_SIDECAR_API_KEY`), nor another connector's. On the connector's side it is the key its
  sidecar already reads.
- The URL follows the rule of the built-in sidecars: plain `http://` only to the same machine or
  a Compose service name, `https://` for anything else, no credentials, query or fragment.

Picsou does not start when the declaration is badly written, and says which variable is wrong,
never its value: an entry that is not `<id>=<url>`, a malformed or repeated id, a missing key, a
key under 32 characters, a key equal to `APP_SIDECAR_API_KEY` or to another connector's, a URL
the rule above refuses. That is the only case where a connector stops Picsou.

### What a connector says of itself

Picsou calls `GET /manifest` with the connector's key (`X-Picsou-Sidecar-Key`) and the contract
it speaks (`X-Picsou-Contract-Version`, `X-Picsou-Contract-Revision`). The answer is a strict
document: an unknown field is refused, and every string is plain text that Picsou renders with
its own components.

| Field | | Notes |
|---|---|---|
| `contractVersion` | required | `1` |
| `name` | required | at most 40 characters; shown in the app and on the accounts; never the name of a built-in connector |
| `version` | optional | the connector's own version, shown to the administrator |
| `description` | optional | `{"en": "…", "fr": "…", "de": "…", "es": "…"}`, `en` required, 200 characters each |
| `category` | required | `banks`, `investing` or `cryptoAndWealth` |
| `keywords` | optional | at most 10 |
| `color` | optional | `#rrggbb`, the colour of a new account |
| `accountTypes` | required | the types its snapshots may hold, among those of the snapshot contract |
| `login.type` | required | `form`, the only way to sign in this version drives |
| `login.notice` | optional | a text above the form, 500 characters |
| `login.fields[]` | required | 1 to 6: `id`, `type` (`text`, `email`, `password`, `tel`, `numeric`, `select`), `label`, and optionally `hint`, `required`, `minLength`, `maxLength`, `options[]` for a `select` |
| `login.secondFactors[]` | optional | at most 4: `id`, `type` (`code` or `app`), `label`, and optionally `hint`, `length`, `numeric` |
| `capabilities` | optional | `transactions`, `logout`, `unattendedSync` |
| `timeouts` | optional | `initiateSeconds` (at most 180), `completeSeconds` (300), `syncSeconds` (600) |

There is no logo: an account of an external connector shows its colour.

### What the administrator sees

`GET /api/admin/external-connectors` lists every declared connector:

| `status` | What happened | What to do |
|---|---|---|
| `READY` | the manifest is inside the contract; `name` and `version` are shown | nothing |
| `UNREACHABLE` | no answer in 5 s, a redirect, or an answer that is not a 200 | check that the container runs and the URL is right |
| `UNAUTHORIZED` | the connector refused its key | give both sides the same key |
| `INCOMPATIBLE` | it speaks another `contractVersion` | update the connector or Picsou |
| `MANIFEST_INVALID` | its manifest breaks the contract; `errors` names each field | fix the connector |

A connector that is not `READY` is unusable on its own: the others, and Picsou, go on. A manifest
is read again after 10 minutes, a failure after 30 seconds.

### Key files

- `backend-rs/src/config.rs`: `external_connectors`, the declaration and its keys.
- `backend-rs/src/connectors/external/manifest.rs`: the manifest and its rules.
- `backend-rs/src/connectors/external/registry.rs`: the declared connectors, the reading of a
  manifest, the administrator's list.

## Technical choices

| Choice | Why | Rejected alternative |
|--------|-----|----------------------|
| A key per connector | A third-party container must learn neither the key that protects the sidecars holding bank logins, nor another third party's | One key for all, or `APP_SIDECAR_API_KEY` |
| The URL comes from the environment only | A URL typed in the app, sent by the API or given by a manifest would let a member or a connector make the backend call anything | A URL field in the app |
| No logo | A manifest holds no URL Picsou or the browser would load, and an inline image is one more thing to bound and scan | An inline PNG (question 6 of #1264) |
| A wrong connector is data, not an error | An outage of a third-party container must not take the instance down | Failing startup on an unreachable connector |

## Gotchas / Pitfalls

- Redirects are never followed: a connector behind one is `UNREACHABLE`.
- A manifest over 64 KB is `MANIFEST_INVALID`.
- Nothing of a manifest is shown before it is accepted, its name included.

## Tests

- `backend-rs/src/config.rs`: `external_connectors_are_declared_with_a_key_each`,
  `a_badly_written_declaration_names_its_variable_and_never_a_key`.
- `backend-rs/tests/integration/connectors/external.rs`: a declared connector is listed with
  what its manifest says (read once, then kept); one that is wrong stops no other; a manifest
  outside the contract names its fields; the list is the administrator's.
- `backend-rs/src/connectors/external/registry.rs`: the reference connector's manifest
  (`services/example-auth/manifest.json`) is inside the contract.

## Links

- [The snapshot contract](./snapshot-contract.md) and its ADR,
  [The snapshot contract, version 1](../decisions/2026-12-22-snapshot-contract-v1.md)
- Issue: #1264
