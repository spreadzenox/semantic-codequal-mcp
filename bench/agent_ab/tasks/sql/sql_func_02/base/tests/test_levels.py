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


from stockdb.levels import list_stock_levels


def seed_small(conn):
    conn.executemany(
        "INSERT INTO stock_items (id, warehouse_id, sku, quantity) VALUES (?, ?, ?, ?)",
        [
            (1, 1, "B", 5),
            (2, 1, "A", 0),
            (3, 2, "C", 9),
            (4, 1, "C", 12),
        ],
    )


class StockLevelTests(unittest.TestCase):
    def test_existing_behavior(self):
        conn = make_conn()
        seed_small(conn)
        self.assertEqual(
            list_stock_levels(conn, 1),
            [
                {"id": 2, "sku": "A", "quantity": 0},
                {"id": 1, "sku": "B", "quantity": 5},
                {"id": 4, "sku": "C", "quantity": 12},
            ],
        )

    def test_min_quantity_filter(self):
        conn = make_conn()
        seed_small(conn)
        self.assertEqual(
            list_stock_levels(conn, 1, min_quantity=1),
            [
                {"id": 1, "sku": "B", "quantity": 5},
                {"id": 4, "sku": "C", "quantity": 12},
            ],
        )
        self.assertEqual(list_stock_levels(conn, 1, min_quantity=6), [{"id": 4, "sku": "C", "quantity": 12}])


if __name__ == "__main__":
    unittest.main()
