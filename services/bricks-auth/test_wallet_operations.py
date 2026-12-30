"""The wallet's history is whole or absent, and an unknown word is passed on. Synthetic data."""

import unittest
from decimal import Decimal

from wallet_operations import Unreadable, operations, page_rows, reconciled


def row(row_id, kind, value, status="confirmed", **extra):
    return {"id": row_id, "kind": kind, "status": status, "createdAt": "2018-01-01T10:00:00.000Z",
            "value": value, "giftBalanceChange": 0, **extra}


HISTORY = [
    row("o-6", "withdrawal", -1_000, "waiting"),
    row("o-5", "withholding_tax", -30),
    row("o-4", "recurring_revenue", 100, revenuesForProperties=[
        {"id": "s-1", "kind": "recurring_revenue", "status": "confirmed", "propertyName": "Projet A", "value": 60},
        {"id": "s-2", "kind": "recurring_revenue", "status": "confirmed", "propertyName": "Projet B", "value": 40},
    ]),
    row("o-3", "obligation_principal_repayment_partial", 2_000, propertyId="p-1", propertyName="Projet A"),
    row("o-2", "primary_purchase_with_refund", -5_000, "canceled", propertyId="p-2", propertyName="Projet B",
        contractType="royalty"),
    row("o-1", "topup_wire", 10_000),
]


class WalletOperationsTest(unittest.TestCase):
    def test_amounts_keep_their_sign_and_a_payout_its_shares(self):
        read = {operation["id"]: operation for operation in operations(HISTORY)}
        self.assertEqual(read["o-5"]["valueEur"], Decimal("-0.30"))
        self.assertEqual(read["o-3"]["propertyId"], "p-1")
        self.assertEqual((read["o-2"]["contractType"], read["o-3"]["contractType"]), ("royalty", None))
        self.assertEqual(read["o-4"]["parts"], [
            {"propertyName": "Projet A", "valueEur": Decimal("0.60")},
            {"propertyName": "Projet B", "valueEur": Decimal("0.40")},
        ])
        self.assertIsNone(read["o-1"]["parts"])

    def test_the_balance_counts_what_is_done_and_the_debits_already_taken(self):
        read = operations(HISTORY)
        # 100.00 + 20.00 + 1.00 - 0.30 - 10.00 waiting; the purchase called off counts for nothing.
        self.assertTrue(reconciled(read, {"totalBalance": 11_070}))
        self.assertFalse(reconciled(read, {"totalBalance": 11_071}))
        self.assertFalse(reconciled(read, {}))

    def test_a_refund_written_next_to_a_called_off_purchase_is_not_reconciled(self):
        read = operations([*HISTORY, row("o-7", "primary_purchase_refund", 5_000)])
        self.assertFalse(reconciled(read, {"totalBalance": 11_070}))

    def test_an_unknown_kind_or_status_is_passed_on(self):
        read = operations([row("o-1", "a_kind_to_come", 100, "a-status-to-come")])
        self.assertEqual((read[0]["kind"], read[0]["status"]), ("a_kind_to_come", "a-status-to-come"))

    def test_a_row_repeated_across_pages_counts_once(self):
        self.assertEqual(len(operations([*HISTORY, HISTORY[-1]])), len(HISTORY))

    def test_shares_that_miss_the_payout_are_left_out(self):
        shares = [{"propertyName": "Projet A", "value": 60}]
        self.assertIsNone(operations([row("o-1", "recurring_revenue", 100, revenuesForProperties=shares)])[0]["parts"])

    def test_one_unreadable_row_voids_the_history(self):
        for bad in ({"id": ""}, {"id": "x" * 101}, {"value": None}, {"value": True}, {"createdAt": "2018-01-01"},
                    {"kind": None}, {"status": 1}):
            with self.subTest(bad), self.assertRaises(Unreadable):
                operations([{**HISTORY[0], **bad}])
        for body in (None, {}, {"data": None}):
            with self.subTest(body), self.assertRaises(Unreadable):
                page_rows(body)


if __name__ == "__main__":
    unittest.main()
