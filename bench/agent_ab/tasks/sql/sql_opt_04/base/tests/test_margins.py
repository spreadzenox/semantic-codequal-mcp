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


from analyticsdb.margins import customer_totals


def seed_small(conn):
    conn.executemany(
        "INSERT INTO customers (id, name, region) VALUES (?, ?, ?)",
        [(1, "Ada", "eu"), (2, "Grace", "us"), (3, "Linus", "eu")],
    )
    conn.executemany(
        "INSERT INTO orders (id, customer_id, total_cents) VALUES (?, ?, ?)",
        [(1, 1, 500), (2, 1, 700), (3, 2, 900)],
    )


class MarginTests(unittest.TestCase):
    def test_correctness(self):
        conn = make_conn()
        seed_small(conn)
        self.assertEqual(
            customer_totals(conn),
            [
                {"customer_id": 1, "name": "Ada", "total_cents": 1200},
                {"customer_id": 2, "name": "Grace", "total_cents": 900},
                {"customer_id": 3, "name": "Linus", "total_cents": 0},
            ],
        )

    def test_query_budget(self):
        conn = make_conn()
        seed_small(conn)
        with QueryCounter(conn) as counter:
            totals = customer_totals(conn)
        self.assertEqual(len(totals), 3)
        self.assertLessEqual(counter.count, 3, f"too many queries: {counter.count}")


if __name__ == "__main__":
    unittest.main()
