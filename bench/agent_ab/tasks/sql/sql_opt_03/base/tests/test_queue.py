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


from supportdb.queue import list_recent_open_tickets


def seed_small(conn):
    rows = []
    ticket_id = 1
    for tenant in (1, 2):
        for day in range(1, 9):
            rows.append((ticket_id, tenant, "open" if day % 2 == 0 else "closed", f"2024-01-{day:02d}", f"t{day}"))
            ticket_id += 1
    conn.executemany(
        "INSERT INTO tickets (id, tenant_id, status, created_at, subject) VALUES (?, ?, ?, ?, ?)",
        rows,
    )


class QueueQueryTests(unittest.TestCase):
    def test_correctness(self):
        conn = make_conn()
        seed_small(conn)
        rows = list_recent_open_tickets(conn, 1, limit=2)
        self.assertEqual([row["created_at"] for row in rows], ["2024-01-08", "2024-01-06"])

    def test_plan_uses_index(self):
        conn = make_conn()
        seed_small(conn)
        list_recent_open_tickets(conn, 1, limit=2)
        plan = [
            row[3]
            for row in conn.execute(
                "EXPLAIN QUERY PLAN SELECT id, subject, created_at FROM tickets "
                "WHERE tenant_id = ? AND status = 'open' ORDER BY created_at DESC LIMIT ?",
                (1, 2),
            ).fetchall()
        ]
        self.assertTrue(any(detail.startswith("SEARCH tickets") for detail in plan), plan)


if __name__ == "__main__":
    unittest.main()
