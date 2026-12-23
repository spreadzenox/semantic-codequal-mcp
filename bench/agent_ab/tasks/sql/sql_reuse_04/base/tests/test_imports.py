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


from app.imports import parse_import_price
from app.money import parse_decimal_cents


class ImportPriceTests(unittest.TestCase):
    def test_existing_parser(self):
        self.assertEqual(parse_decimal_cents("1,234.5"), 123450)
        self.assertEqual(parse_decimal_cents("-2.00"), -200)

    def test_import_price_rejects_negative_and_stores(self):
        self.assertEqual(parse_import_price(" 19.99 "), 1999)
        with self.assertRaises(ValueError):
            parse_import_price("-1.00")
        with self.assertRaises(ValueError):
            parse_import_price("12.345")
        conn = make_conn()
        conn.execute(
            "INSERT INTO payments (id, amount_cents, reference) VALUES (?, ?, ?)",
            (1, parse_import_price("5.25"), "inv-1"),
        )
        self.assertEqual(conn.execute("SELECT amount_cents FROM payments").fetchone()[0], 525)


if __name__ == "__main__":
    unittest.main()
