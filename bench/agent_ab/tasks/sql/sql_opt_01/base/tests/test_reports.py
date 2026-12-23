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


from shopdb.reports import list_order_summaries


def seed_small(conn):
    conn.executemany(
        "INSERT INTO customers (id, name, tier) VALUES (?, ?, ?)",
        [(1, "Ada", "pro"), (2, "Grace", "basic"), (3, "Linus", "enterprise")],
    )
    conn.executemany(
        "INSERT INTO orders (id, customer_id, total_cents, created_at) VALUES (?, ?, ?, ?)",
        [
            (1, 1, 1200, "2024-01-01"),
            (2, 2, 800, "2024-01-02"),
            (3, 1, 500, "2024-01-03"),
            (4, 3, 900, "2024-01-04"),
        ],
    )


class OrderSummaryTests(unittest.TestCase):
    def test_correctness(self):
        conn = make_conn()
        seed_small(conn)
        self.assertEqual(
            list_order_summaries(conn),
            [
                {"order_id": 1, "customer_name": "Ada", "total_cents": 1200},
                {"order_id": 2, "customer_name": "Grace", "total_cents": 800},
                {"order_id": 3, "customer_name": "Ada", "total_cents": 500},
                {"order_id": 4, "customer_name": "Linus", "total_cents": 900},
            ],
        )
        self.assertEqual(list_order_summaries(conn), list_order_summaries(conn))

    def test_query_budget(self):
        conn = make_conn()
        seed_small(conn)
        with QueryCounter(conn) as counter:
            summaries = list_order_summaries(conn)
        self.assertEqual(len(summaries), 4)
        self.assertLessEqual(counter.count, 2, f"too many queries: {counter.count}")


if __name__ == "__main__":
    unittest.main()
