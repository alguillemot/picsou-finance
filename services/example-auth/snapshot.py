"""From what Example Club answers to the snapshot Picsou reads.

This is where a real connector spends its lines: the provider's own words on one
side (`provider.json` stands for its API), the contract's on the other. The models
of `picsou_sidecar.external` refuse what Picsou would refuse, so a mistake made
here fails in this connector's tests and not in somebody's sync.
"""

from decimal import Decimal

from picsou_sidecar.external import CONTRACT_VERSION, Account, Holding, Operation, Snapshot

# What each movement of the provider's wallet is to Picsou, which settles how it
# counts. One this table does not know is OTHER by choice: the member's rules decide.
KINDS = {"TOP_UP": "TRANSFER", "WITHDRAWAL": "TRANSFER", "SUBSCRIPTION": "INVESTMENT", "TAX": "TAX", "FEE": "FEE"}


def euros(cents: int) -> str:
    """Cents as the contract writes an amount: a decimal string, never through a float."""
    if type(cents) is not int:
        raise TypeError("an amount of the provider is a whole number of cents")
    return f"{Decimal(cents) / 100:.2f}"


def _operations(movement: dict) -> list[Operation]:
    said = {"date": movement["on"], "description": movement["label"]}
    if movement["kind"] == "REPAYMENT":
        # Capital coming back and the interest it earned do not count the same way: two
        # operations, each under an id of its own. Only the connector knows the split.
        return [
            Operation(external_id=f"{movement['ref']}-capital", amount=euros(movement["capital_cents"]),
                      type="INVESTMENT", **said),
            Operation(external_id=f"{movement['ref']}-interest", amount=euros(movement["interest_cents"]),
                      type="INTEREST", **said),
        ]
    kind = KINDS.get(movement["kind"], "OTHER")
    return [Operation(external_id=movement["ref"], amount=euros(movement["cents"]), type=kind, **said)]


def _holding(deal: dict) -> Holding:
    # A position states what it cost once: its gain when the provider gives what was
    # paid, else its average price. With neither, both are left out, never guessed.
    if "paid_cents" in deal:
        cost = {"pnl": euros(deal["valued_cents"] - deal["paid_cents"])}
    else:
        cost = {"average_buy_in": euros(deal["unit_cost_cents"])}
    return Holding(
        id=f"deal-{deal['id']}",  # the provider's own id: stable from one sync to the next
        name=deal["company"],
        isin=deal.get("isin"),  # no ticker: nothing here is quoted on a market
        quantity=str(Decimal(deal["units"])),
        value=euros(deal["valued_cents"]),
        price_date=deal.get("valued_on"),
        **cost,
    )


def read(provider: dict) -> Snapshot:
    """The whole reading, or an exception (KeyError, TypeError, ValueError) when the
    provider no longer answers what this connector knows: nothing is ever half read."""
    wallet = provider["wallet"]
    holdings = [_holding(deal) for deal in provider["deals"]]
    return Snapshot(
        contract_version=CONTRACT_VERSION,
        snapshot_complete=True,
        accounts=[
            Account(
                id="portfolio",
                name="Example Club portfolio",
                type="BROKERAGE",
                currency="EUR",
                # The provider's own total, not a sum made here: when the positions do not
                # add up to it, something was misread and Picsou must write nothing.
                balance=euros(provider["portfolio_cents"]),
                holdings=holdings,  # [] when the member holds nothing: never left out on this type
            ),
            Account(
                id="wallet",
                name="Example Club wallet",
                type="CHECKING",
                currency="EUR",
                balance=euros(wallet["balance_cents"]),
                transactions=[operation for movement in wallet["movements"] for operation in _operations(movement)],
            ),
        ],
    )
