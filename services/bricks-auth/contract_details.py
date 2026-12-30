"""What a contract page says beyond its value: what was paid, what came back, where it stands.

Nothing here can fail a sync. Bricks' value alone makes the balance, so a figure this file cannot
read is None, and a word it does not know (a status, a type) is passed on as Bricks writes it.

Seen on a live account (2026-12-29, royalty contracts only): the purchases, the resales, the past
revenues and the dates. From public observations of other accounts, not checked on one of ours:
`financialStatus`, which bonds carry.
"""

from decimal import Decimal
from typing import Any

import lenient

WORD_MAX_LENGTH = 60
PURCHASES = ("primary_purchase", "marketplace_purchase")


def _cost(detail: dict[str, Any]) -> Decimal | None:
    """What the member paid, fees aside. None unless every movement is a purchase and they account
    for every brick held: a sale or an unknown movement makes the sum something else."""
    movements = detail.get("transactions")
    if not isinstance(movements, list) or not movements:
        return None
    cents = bricks = 0
    for movement in movements:
        movement = lenient.mapping(movement)
        value, count = lenient.whole(movement.get("value")), lenient.whole(movement.get("brickCount"))
        if movement.get("type") not in PURCHASES or value is None or count is None:
            return None
        cents += abs(value)
        bricks += count
    return lenient.eur(cents) if bricks == lenient.whole(detail.get("bricksOwned")) else None


def _dated(rows: Any) -> list[dict[str, Any]] | None:
    """Dated amounts, or None when one cannot be read: a partial list would pass for the whole."""
    if not isinstance(rows, list):
        return None
    read = []
    for row in rows:
        row = lenient.mapping(row)
        at, value = lenient.instant(row.get("date")), lenient.eur(row.get("value"))
        if at is None or value is None:
            return None
        read.append({"at": at, "valueEur": value})
    return read


def _prices(rows: Any) -> list[dict[str, Any]] | None:
    """A brick's price by month: Bricks gives the last twelve."""
    if not isinstance(rows, list):
        return None
    read = []
    for row in rows:
        row = lenient.mapping(row)
        month, value = lenient.month(row.get("month")), lenient.eur(row.get("value"))
        if month is None or value is None:
            return None
        read.append({"month": month, "valueEur": value})
    return read


def _rate(value: Any) -> Decimal | None:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    rate = Decimal(str(value))
    return rate if rate.is_finite() and 0 <= rate < 10_000 else None


def details(entry: Any, detail: Any) -> dict[str, Any]:
    """`entry` is the contract in the list, `detail` its page (absent for a refunded contract)."""
    entry, detail = lenient.mapping(entry), lenient.mapping(detail)
    page = lenient.mapping(detail.get("property"))

    def word(name: str) -> str | None:
        found = (lenient.text(source.get(name), WORD_MAX_LENGTH) for source in (entry, detail, page))
        return next((value for value in found if value), None)

    return {
        "contractType": word("investorContractType"),
        "status": word("financialStatus"),
        "investedAt": lenient.instant(entry.get("investmentDate")),
        "interestRate": _rate(page.get("interestRate")),
        "costEur": _cost(detail),
        "capitalReturned": _dated(detail.get("resales")),
        "revenues": _dated(detail.get("pastRevenues")),
        "prices": _prices(next((s["brickPriceChart"] for s in (detail, page) if "brickPriceChart" in s), None)),
    }
