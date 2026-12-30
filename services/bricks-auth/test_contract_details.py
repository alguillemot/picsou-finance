"""What a contract page adds never fails a sync. Synthetic data."""

import copy
import unittest
from decimal import Decimal

from contract_details import details

ENTRY = {
    "investorContractType": "royalty",
    "investmentDate": "2018-01-01T10:00:00.000Z",
}
ROYALTY = {
    "bricksOwned": 30,
    "transactions": [
        {"type": "primary_purchase", "value": -20_000, "brickCount": 20, "date": "2018-01-01T10:00:00.000Z"},
        {"type": "marketplace_purchase", "value": -11_000, "brickCount": 10, "date": "2018-02-01T10:00:00.000Z"},
    ],
    "resales": [{"type": "partial", "value": 5_000, "date": "2019-01-01T10:00:00.000Z"}],
    "pastRevenues": [{"value": 100, "date": "2018-03-01T10:00:00.000Z"}],
    "brickPriceChart": [{"month": "2018-12", "value": 1_000}, {"month": "2019-01", "value": 900}],
    "property": {},
}


class ContractDetailsTest(unittest.TestCase):
    def read(self, entry=None, **detail):
        return details({**ENTRY, **(entry or {})}, {**copy.deepcopy(ROYALTY), **detail})

    def test_a_royalty_contract_says_what_was_paid_and_what_came_back(self):
        read = self.read()
        self.assertEqual(read["contractType"], "royalty")
        self.assertEqual(read["costEur"], Decimal("310.00"))
        self.assertEqual(read["capitalReturned"], [{"at": "2019-01-01T10:00:00+00:00", "valueEur": Decimal("50.00")}])
        self.assertEqual(read["revenues"], [{"at": "2018-03-01T10:00:00+00:00", "valueEur": Decimal("1.00")}])
        self.assertEqual(read["prices"], [
            {"month": "2018-12", "valueEur": Decimal("10.00")}, {"month": "2019-01", "valueEur": Decimal("9.00")},
        ])
        self.assertIsNone(self.read(brickPriceChart=[{"month": "2019-13", "value": 1}])["prices"])
        self.assertIsNone(read["status"])

    def test_a_bond_keeps_its_status_and_its_rate(self):
        for status in ("repayment-ongoing", "repayment-delay", "repayment-default", "a-status-to-come"):
            with self.subTest(status=status):
                read = self.read(
                    {"investorContractType": "obligation"},
                    financialStatus=status,
                    property={"interestRate": 10.5},
                )
                self.assertEqual(read["status"], status)
                self.assertEqual(read["interestRate"], Decimal("10.5"))

    def test_a_status_is_read_in_the_list_first_then_on_the_page(self):
        read = self.read({"financialStatus": "repayment-delay"}, financialStatus="repayment-ongoing")
        self.assertEqual(read["status"], "repayment-delay")
        self.assertEqual(self.read(financialStatus="repayment-default")["status"], "repayment-default")

    def test_a_cost_is_only_given_when_the_purchases_make_every_brick_held(self):
        purchases = ROYALTY["transactions"]
        for name, detail in {
            "a brick is missing": {"bricksOwned": 31},
            "a sale": {"transactions": [*purchases, {"type": "marketplace_sale", "value": 1, "brickCount": 0}]},
            "no movement": {"transactions": []},
            "not a list": {"transactions": None},
            "no amount": {"transactions": [{**purchases[0], "value": None}, purchases[1]]},
        }.items():
            with self.subTest(name):
                self.assertIsNone(self.read(**detail)["costEur"])

    def test_nothing_odd_raises_and_one_unreadable_row_voids_its_list(self):
        read = self.read(
            {"investmentDate": "soon"},
            pastRevenues=[*ROYALTY["pastRevenues"], {"value": 100, "date": "2018-03-01"}],
            resales="none",
            property={"interestRate": float("nan")},
        )
        for field in ("investedAt", "revenues", "capitalReturned", "interestRate"):
            with self.subTest(field):
                self.assertIsNone(read[field])
        for entry, detail in ((None, None), ([], "x"), ({}, {})):
            self.assertEqual(set(details(entry, detail).values()), {None})


if __name__ == "__main__":
    unittest.main()
