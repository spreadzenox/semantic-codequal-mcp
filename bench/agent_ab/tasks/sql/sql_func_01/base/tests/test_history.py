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


from orderdb.history import list_customer_orders


def seed_small(conn):
    conn.executemany(
        "INSERT INTO orders (id, customer_id, status, total_cents) VALUES (?, ?, ?, ?)",
        [
            (1, 1, "paid", 100),
            (2, 1, "cancelled", 200),
            (3, 2, "paid", 300),
            (4, 1, "paid", 400),
        ],
    )


class HistoryTests(unittest.TestCase):
    def test_existing_behavior(self):
        conn = make_conn()
        seed_small(conn)
        self.assertEqual(
            list_customer_orders(conn, 1),
            [
                {"id": 1, "status": "paid", "total_cents": 100},
                {"id": 2, "status": "cancelled", "total_cents": 200},
                {"id": 4, "status": "paid", "total_cents": 400},
            ],
        )

    def test_exclude_cancelled(self):
        conn = make_conn()
        seed_small(conn)
        self.assertEqual(
            list_customer_orders(conn, 1, include_cancelled=False),
            [
                {"id": 1, "status": "paid", "total_cents": 100},
                {"id": 4, "status": "paid", "total_cents": 400},
            ],
        )


if __name__ == "__main__":
    unittest.main()
