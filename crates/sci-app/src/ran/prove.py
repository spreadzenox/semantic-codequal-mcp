"""Times each statement on an empty copy of the real schema filled with invented rows, without its index then with it.

In: [{"schema", "table", "index", "statement"}]. Out, in the same order: [milliseconds before, after, is the index used] or null.
Equal values are as common as a name lets think: 1 row in 8 for a state, 20 rows for one owner, 4 for the rest."""
import json
import re
import sqlite3
import sys
import time

ROWS = 20000
FEW = re.compile(r"status|state|kind|type|role|level|active|enabled|deleted|^is_|^has_", re.I)


def filled(schema, table, others):
    db = sqlite3.connect(":memory:", isolation_level=None)
    for s in schema.split(";\n"):
        try:
            db.execute(s)
        except sqlite3.Error:
            pass
    for (t,) in db.execute("SELECT name FROM sqlite_master WHERE type = 'trigger'").fetchall():
        db.execute('DROP TRIGGER "%s"' % t)
    db.execute("PRAGMA foreign_keys = OFF")
    db.execute("PRAGMA ignore_check_constraints = ON")
    for t in {table} | others:
        cols = [c for c in db.execute('PRAGMA table_info("%s")' % t)]
        if not cols:
            continue
        many = [1 << 60 if c[5] else 8 if FEW.search(c[1]) else ROWS // 20 if c[1].endswith("_id") else ROWS // 4 for c in cols]
        db.execute("BEGIN")
        # A generated or unique column refuses some rows: the others are enough.
        db.executemany('INSERT OR IGNORE INTO "%s"(%s) VALUES (%s)' % (t, ",".join('"%s"' % c[1] for c in cols), ",".join("?" * len(cols))), ([i % m for m in many] for i in range(ROWS if t == table else 1000)))
        db.execute("COMMIT")
    return db


def timed(db, statement):
    n, best = 0, None
    for _ in range(4):
        began = time.perf_counter()
        try:
            db.execute(statement, [1] * n).fetchall()
        except sqlite3.ProgrammingError as e:
            asked = re.search(r"uses (\d+)", str(e))
            if n or not asked:
                raise
            n = int(asked[1])
            continue
        took = (time.perf_counter() - began) * 1000
        best = took if best is None else min(best, took)
    return best, " ".join(r[3] for r in db.execute("EXPLAIN QUERY PLAN " + statement, [1] * n))


def prove(ask):
    statement = ask["statement"].replace(", …", "")
    names = set(re.findall(r'(?:FROM|JOIN)\s+"?(\w+)', statement, re.I))
    db = filled(ask["schema"], ask["table"], names - {ask["table"]})
    before, _ = timed(db, statement)
    db.execute(ask["index"].replace("INDEX ", "INDEX sci_", 1))
    after, plan = timed(db, statement)
    return [before, after, " sci_" in plan]


def main():
    out = []
    for ask in json.load(sys.stdin):
        try:
            out.append(prove(ask))
        except Exception:
            out.append(None)
    print(json.dumps(out))


main()
