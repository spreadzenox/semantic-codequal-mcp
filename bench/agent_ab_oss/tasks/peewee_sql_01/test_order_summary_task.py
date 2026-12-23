import sqlite3
import unittest

from playhouse.order_summary import order_totals_by_user


class TestOrderSummary(unittest.TestCase):
    def test_totals(self):
        conn = sqlite3.connect(":memory:")
        conn.execute("CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL)")
        conn.execute("CREATE TABLE orders (id INTEGER PRIMARY KEY, user_id INTEGER NOT NULL, amount_cents INTEGER NOT NULL)")
        conn.executemany("INSERT INTO users VALUES (?, ?)", [(1, "Ada"), (2, "Bob"), (3, "Cy")])
        conn.executemany("INSERT INTO orders VALUES (?, ?, ?)", [(1, 1, 500), (2, 1, 250), (3, 2, 100)])
        self.assertEqual(
            order_totals_by_user(conn),
            [
                {"id": 1, "name": "Ada", "total_cents": 750},
                {"id": 2, "name": "Bob", "total_cents": 100},
                {"id": 3, "name": "Cy", "total_cents": 0},
            ],
        )
