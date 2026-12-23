import sqlite3
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCHEMA = (ROOT / "schema.sql").read_text(encoding="utf-8")


def make_conn():
    conn = sqlite3.connect(":memory:")
    conn.executescript(SCHEMA)
    return conn


class QueryCounter:
    def __init__(self, conn):
        self.conn = conn
        self.count = 0

    def _callback(self, statement):
        self.count += 1

    def __enter__(self):
        self.conn.set_trace_callback(self._callback)
        return self

    def __exit__(self, exc_type, exc, tb):
        self.conn.set_trace_callback(None)


from currencydb.invoices import list_invoices


def seed_small(conn):
    conn.executemany(
        "INSERT INTO invoices (id, customer_id, amount_cents, currency, issued_on) VALUES (?, ?, ?, ?, ?)",
        [
            (1, 1, 1000, "USD", "2024-01-01"),
            (2, 1, 2000, "EUR", "2024-01-02"),
            (3, 2, 3000, "USD", "2024-01-03"),
        ],
    )


class InvoiceListTests(unittest.TestCase):
    def test_existing_behavior(self):
        conn = make_conn()
        seed_small(conn)
        self.assertEqual(
            list_invoices(conn, 1),
            [
                {"id": 1, "amount_cents": 1000, "currency": "USD", "issued_on": "2024-01-01"},
                {"id": 2, "amount_cents": 2000, "currency": "EUR", "issued_on": "2024-01-02"},
            ],
        )

    def test_currency_filter(self):
        conn = make_conn()
        seed_small(conn)
        self.assertEqual(
            list_invoices(conn, 1, currency="EUR"),
            [{"id": 2, "amount_cents": 2000, "currency": "EUR", "issued_on": "2024-01-02"}],
        )
        self.assertEqual(list_invoices(conn, 1, currency="GBP"), [])


if __name__ == "__main__":
    unittest.main()
