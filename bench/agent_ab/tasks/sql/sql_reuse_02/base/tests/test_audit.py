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


from app.audit import audit_page_bounds
from app.pagination import normalize_page_bounds


class AuditPagingTests(unittest.TestCase):
    def test_existing_bounds(self):
        self.assertEqual(normalize_page_bounds(2, 25), (25, 25))

    def test_audit_bounds_and_query(self):
        self.assertEqual(audit_page_bounds(3, 25), (25, 50))
        self.assertEqual(audit_page_bounds(1, 200), (200, 0))
        limit, offset = audit_page_bounds(2, 10)
        conn = make_conn()
        conn.executemany(
            "INSERT INTO events (id, actor, action, created_at) VALUES (?, ?, ?, ?)",
            [(i, "u", "login", "2024-01-01") for i in range(1, 26)],
        )
        rows = conn.execute(
            "SELECT id FROM events ORDER BY id LIMIT ? OFFSET ?", (limit, offset)
        ).fetchall()
        self.assertEqual([r[0] for r in rows], list(range(11, 21)))
        with self.assertRaises(ValueError):
            audit_page_bounds(1, 201)
        with self.assertRaises(ValueError):
            audit_page_bounds(0, 10)
        with self.assertRaises(ValueError):
            audit_page_bounds(True, 10)


if __name__ == "__main__":
    unittest.main()
