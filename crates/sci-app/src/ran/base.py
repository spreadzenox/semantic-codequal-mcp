"""The schema of a database and how many rows each table holds. Nothing else is read, and nothing is written.

In: the path of the file, as argument. Out: {"schema": text, "rows": {table: count}}."""
import json
import os
import pathlib
import sqlite3
import sys

path = os.path.abspath(sys.argv[1])
# Without a journal nobody is writing: `immutable` then keeps SQLite from making files beside it.
quiet = "" if os.path.exists(path + "-wal") else "&immutable=1"
db = sqlite3.connect(pathlib.Path(path).as_uri() + "?mode=ro" + quiet, uri=True)
db.execute("PRAGMA query_only = 1")
all_ = db.execute("SELECT type, name, sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY rowid").fetchall()
rows = {}
for kind, name, sql in all_:
    if kind == "table" and not sql.upper().startswith("CREATE VIRTUAL"):
        try:
            rows[name] = db.execute('SELECT count(*) FROM "%s"' % name.replace('"', '""')).fetchone()[0]
        except sqlite3.Error:
            pass  # A table of an extension that is not here.
print(json.dumps({"schema": ";\n".join(s for _, _, s in all_), "rows": rows}))
