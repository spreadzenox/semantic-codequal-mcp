import json
import sqlite3

from playhouse.article_stats import articles_with_tag_counts


def run(n):
    conn = sqlite3.connect(":memory:")
    conn.execute("CREATE TABLE articles (id INTEGER PRIMARY KEY, title TEXT NOT NULL)")
    conn.execute("CREATE TABLE article_tags (article_id INTEGER NOT NULL, tag TEXT NOT NULL)")
    conn.executemany("INSERT INTO articles VALUES (?, ?)", [(i, f"a{i}") for i in range(1, n + 1)])
    conn.executemany("INSERT INTO article_tags VALUES (?, ?)", [(i, f"t{i % 5}") for i in range(1, n + 1)])
    count = 0
    def trace(sql):
        nonlocal count
        if sql.strip().upper().startswith(("SELECT", "WITH")):
            count += 1
    conn.set_trace_callback(trace)
    rows = articles_with_tag_counts(conn)
    conn.set_trace_callback(None)
    assert len(rows) == n
    return count

print("ORACLE_JSON=" + json.dumps({"queries_20": run(20), "queries_200": run(200)}))
