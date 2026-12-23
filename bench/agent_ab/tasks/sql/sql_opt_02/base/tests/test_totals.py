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


from billingdb.totals import list_invoice_totals


def seed_small(conn):
    conn.executemany(
        "INSERT INTO products (id, sku, price_cents) VALUES (?, ?, ?)",
        [(1, "P1", 500), (2, "P2", 1200), (3, "P3", 250)],
    )
    conn.executemany(
        "INSERT INTO invoices (id, customer_name, issued_on) VALUES (?, ?, ?)",
        [(1, "Ada", "2024-01-01"), (2, "Grace", "2024-01-02"), (3, "Linus", "2024-01-03")],
    )
    conn.executemany(
        "INSERT INTO invoice_items (id, invoice_id, product_id, quantity) VALUES (?, ?, ?, ?)",
        [
            (1, 1, 1, 2),
            (2, 1, 2, 1),
            (3, 2, 3, 4),
            (4, 3, 99, 5),
        ],
    )


class InvoiceTotalTests(unittest.TestCase):
    def test_correctness(self):
        conn = make_conn()
        seed_small(conn)
        self.assertEqual(
            list_invoice_totals(conn),
            [
                {"invoice_id": 1, "customer_name": "Ada", "total_cents": 2200},
                {"invoice_id": 2, "customer_name": "Grace", "total_cents": 1000},
                {"invoice_id": 3, "customer_name": "Linus", "total_cents": 0},
            ],
        )

    def test_query_budget(self):
        conn = make_conn()
        seed_small(conn)
        with QueryCounter(conn) as counter:
            totals = list_invoice_totals(conn)
        self.assertEqual(len(totals), 3)
        self.assertLessEqual(counter.count, 3, f"too many queries: {counter.count}")


if __name__ == "__main__":
    unittest.main()
