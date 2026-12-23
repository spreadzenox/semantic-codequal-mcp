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


from app.db import escape_like_term
from app.search import customer_search_pattern


class SearchPatternTests(unittest.TestCase):
    def test_existing_escape(self):
        self.assertEqual(escape_like_term("50%_off"), "%50\\%\\_off%")

    def test_customer_pattern_matches_literal_wildcards(self):
        conn = make_conn()
        conn.executemany(
            "INSERT INTO customers (id, name, email) VALUES (?, ?, ?)",
            [(1, "50%_off shop", None), (2, "500 off shop", None), (3, "plain", None)],
        )
        pattern = customer_search_pattern(" 50%_off ")
        rows = conn.execute(
            "SELECT id FROM customers WHERE name LIKE ? ESCAPE '\\' ORDER BY id",
            (pattern,),
        ).fetchall()
        self.assertEqual([row[0] for row in rows], [1])
        with self.assertRaises(ValueError):
            customer_search_pattern("   ")
        with self.assertRaises(ValueError):
            customer_search_pattern(None)


if __name__ == "__main__":
    unittest.main()
