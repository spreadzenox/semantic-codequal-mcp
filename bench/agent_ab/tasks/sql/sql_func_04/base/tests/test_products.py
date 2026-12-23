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


from catalogdb.products import list_products


def seed_small(conn):
    conn.executemany(
        "INSERT INTO categories (id, name) VALUES (?, ?)",
        [(1, "Tools"), (2, "Books")],
    )
    conn.executemany(
        "INSERT INTO products (id, sku, name, category_id) VALUES (?, ?, ?, ?)",
        [
            (1, "B-1", "Book", 2),
            (2, "A-1", "Hammer", 1),
            (3, "C-1", "Mystery", None),
        ],
    )


class ProductListTests(unittest.TestCase):
    def test_existing_behavior(self):
        conn = make_conn()
        seed_small(conn)
        self.assertEqual(
            list_products(conn),
            [
                {"id": 2, "sku": "A-1", "name": "Hammer"},
                {"id": 1, "sku": "B-1", "name": "Book"},
                {"id": 3, "sku": "C-1", "name": "Mystery"},
            ],
        )

    def test_include_category(self):
        conn = make_conn()
        seed_small(conn)
        self.assertEqual(
            list_products(conn, include_category=True),
            [
                {"id": 2, "sku": "A-1", "name": "Hammer", "category_name": "Tools"},
                {"id": 1, "sku": "B-1", "name": "Book", "category_name": "Books"},
                {"id": 3, "sku": "C-1", "name": "Mystery", "category_name": None},
            ],
        )


if __name__ == "__main__":
    unittest.main()
