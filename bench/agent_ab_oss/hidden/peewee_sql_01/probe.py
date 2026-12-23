import json
import sqlite3

from playhouse.order_summary import order_totals_by_user


def run(n):
    conn = sqlite3.connect(":memory:")
    conn.execute("CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL)")
    conn.execute("CREATE TABLE orders (id INTEGER PRIMARY KEY, user_id INTEGER NOT NULL, amount_cents INTEGER NOT NULL)")
    conn.executemany("INSERT INTO users VALUES (?, ?)", [(i, f"u{i}") for i in range(1, n + 1)])
    conn.executemany("INSERT INTO orders VALUES (?, ?, ?)", [(i, (i % n) + 1, 100) for i in range(1, n * 2 + 1)])
    count = 0
    def trace(sql):
        nonlocal count
        if sql.strip().upper().startswith(("SELECT", "WITH")):
            count += 1
    conn.set_trace_callback(trace)
    rows = order_totals_by_user(conn)
    conn.set_trace_callback(None)
    assert len(rows) == n
    return count

print("ORACLE_JSON=" + json.dumps({"queries_20": run(20), "queries_200": run(200)}))
