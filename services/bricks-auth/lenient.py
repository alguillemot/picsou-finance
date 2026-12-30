"""Readings that never raise: an optional figure Bricks words otherwise is None, not a failed sync."""

import re
from datetime import datetime
from decimal import Decimal
from typing import Any

_MONTH = re.compile(r"[0-9]{4}-(0[1-9]|1[0-2])")


def mapping(value: Any) -> dict[str, Any]:
    return value if isinstance(value, dict) else {}


def text(value: Any, limit: int) -> str | None:
    if not isinstance(value, str) or not value.strip():
        return None
    return value.strip()[:limit]


def whole(value: Any) -> int | None:
    # bool is an int in Python, and a JSON `true` is no amount.
    return value if isinstance(value, int) and not isinstance(value, bool) else None


def eur(cents: Any) -> Decimal | None:
    value = whole(cents)
    return None if value is None else Decimal(value).scaleb(-2)


def month(value: Any) -> str | None:
    """`YYYY-MM`, as Bricks dates a brick's price."""
    return value if isinstance(value, str) and _MONTH.fullmatch(value) else None


def instant(value: Any) -> str | None:
    """An ISO instant that carries its offset."""
    if not isinstance(value, str) or len(value) > 40:
        return None
    try:
        parsed = datetime.fromisoformat(value)
    except ValueError:
        return None
    return parsed.isoformat() if parsed.tzinfo else None
