"""The wallet's operations, page by page, and whether they add up to its balance.

`GET /wallet-transactions` answers `{data, cursor, size}`, the newest first. `cursor` is an offset,
a page holds 50 operations at most whatever `take` asks, and a page past the end is empty; `size`
stayed 0 (live account, 2026-12-29, where the confirmed operations added up to the balance to the
cent). An unknown `kind` or `status` is passed on: only `confirmed` counts as done.

Public observations of other accounts, not checked on one of ours: a debit still `waiting` has
already left the balance, and a purchase called off is `canceled`.
"""

from decimal import Decimal
from typing import Any

import lenient

PAGE_SIZE = 50
MAX_PAGES = 200
WORD_MAX_LENGTH = 80
ID_MAX_LENGTH = 100
NAME_MAX_LENGTH = 200
CONFIRMED = "confirmed"
WAITING = "waiting"


class Unreadable(Exception):
    """The history cannot be trusted as a whole: the sync goes on without it."""


def _parts(row: dict[str, Any], value: Decimal) -> list[dict[str, Any]] | None:
    """A payout's share per contract, named but without its id. None when they miss the payout."""
    shares = row.get("revenuesForProperties")
    if not isinstance(shares, list) or not shares:
        return None
    read = []
    for share in shares:
        share = lenient.mapping(share)
        name, amount = lenient.text(share.get("propertyName"), NAME_MAX_LENGTH), lenient.eur(share.get("value"))
        if name is None or amount is None:
            return None
        read.append({"propertyName": name, "valueEur": amount})
    return read if sum(part["valueEur"] for part in read) == value else None


def _operation(row: Any) -> dict[str, Any]:
    row = lenient.mapping(row)
    operation_id = row.get("id")
    kind, status = lenient.text(row.get("kind"), WORD_MAX_LENGTH), lenient.text(row.get("status"), WORD_MAX_LENGTH)
    at, value = lenient.instant(row.get("createdAt")), lenient.eur(row.get("value"))
    # The id is what keeps an operation from being imported twice: never cut one.
    if not isinstance(operation_id, str) or not 0 < len(operation_id) <= ID_MAX_LENGTH:
        raise Unreadable
    if kind is None or status is None or at is None or value is None:
        raise Unreadable
    return {
        "id": operation_id,
        "kind": kind,
        "status": status,
        "at": at,
        "valueEur": value,
        "propertyId": lenient.text(row.get("propertyId"), ID_MAX_LENGTH),
        "propertyName": lenient.text(row.get("propertyName"), NAME_MAX_LENGTH),
        # Bricks gives it on a purchase from a project, not on the marketplace's operations.
        "contractType": lenient.text(row.get("contractType"), WORD_MAX_LENGTH),
        "parts": _parts(row, value),
    }


def page_path(offset: int) -> str:
    return f"/wallet-transactions?cursor={offset}&take={PAGE_SIZE}"


def page_rows(body: Any) -> list[Any]:
    rows = lenient.mapping(body).get("data")
    if not isinstance(rows, list):
        raise Unreadable
    return rows


def operations(rows: list[Any]) -> list[dict[str, Any]]:
    """Each operation once: one that lands between two pages shifts the next, which repeats a row."""
    read: dict[str, dict[str, Any]] = {}
    for row in rows:
        operation = _operation(row)
        read[operation["id"]] = operation
    return list(read.values())


def reconciled(read: list[dict[str, Any]], balances: Any) -> bool:
    """Whether what is done, and the debits already taken, make the balance to the cent."""
    balance = lenient.eur(lenient.mapping(balances).get("totalBalance"))
    counted = (
        operation["valueEur"]
        for operation in read
        if operation["status"] == CONFIRMED or (operation["status"] == WAITING and operation["valueEur"] < 0)
    )
    return balance is not None and sum(counted, Decimal(0)) == balance
