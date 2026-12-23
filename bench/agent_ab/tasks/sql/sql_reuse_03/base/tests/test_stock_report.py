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


from app.filters import build_date_range_clause
from app.stock_report import inventory_date_filter


class StockFilterTests(unittest.TestCase):
    def test_existing_clause(self):
        clause, params = build_date_range_clause("updated_at", "2024-01-01", "2024-01-31")
        self.assertEqual(clause, "updated_at >= ? AND updated_at <= ?")
        self.assertEqual(params, ["2024-01-01", "2024-01-31"])

    def test_inventory_filter_queries_table(self):
        conn = make_conn()
        conn.executemany(
            "INSERT INTO stock_moves (id, sku, quantity, created_at) VALUES (?, ?, ?, ?)",
            [
                (1, "a", 5, "2024-01-05"),
                (2, "a", 2, "2024-02-05"),
                (3, "b", 7, "2024-01-20"),
            ],
        )
        clause, params = inventory_date_filter("2024-01-01", "2024-01-31")
        rows = conn.execute(
            f"SELECT id FROM stock_moves WHERE {clause} ORDER BY id", params
        ).fetchall()
        self.assertEqual([row[0] for row in rows], [1, 3])
        with self.assertRaises(ValueError):
            inventory_date_filter("2024-02-01", "2024-01-01")
        with self.assertRaises(ValueError):
            build_date_range_clause("quantity", "2024-01-01", "2024-01-31")


if __name__ == "__main__":
    unittest.main()
