import unittest

from ledgerlite.summary import summarize_transactions


class SummaryTests(unittest.TestCase):
    TXNS = [
        {"id": 1, "currency": "USD", "amount_cents": 1200, "status": "posted"},
        {"id": 2, "currency": "USD", "amount_cents": 800, "status": "declined"},
        {"id": 3, "currency": "EUR", "amount_cents": 500, "status": "posted"},
    ]

    def test_existing_behavior(self):
        self.assertEqual(
            summarize_transactions(self.TXNS),
            {"USD": {"count": 2, "total_cents": 2000}, "EUR": {"count": 1, "total_cents": 500}},
        )

    def test_currency_filter(self):
        self.assertEqual(
            summarize_transactions(self.TXNS, currency="USD"),
            {"USD": {"count": 2, "total_cents": 2000}},
        )

    def test_exclude_declined(self):
        self.assertEqual(
            summarize_transactions(self.TXNS, include_declined=False),
            {"USD": {"count": 1, "total_cents": 1200}, "EUR": {"count": 1, "total_cents": 500}},
        )
        self.assertEqual(
            summarize_transactions(self.TXNS, currency="USD", include_declined=False),
            {"USD": {"count": 1, "total_cents": 1200}},
        )


if __name__ == "__main__":
    unittest.main()
