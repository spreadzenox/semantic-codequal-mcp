"""Multiplies by ten the rows that a program stores while its tests run: what is sent more often then follows the data.

Only in memory, or in a file that the command itself makes: a database that was there before is never touched."""
import hashlib
import json
import os
import re

TIMES = 10
# A table that a test already fills shows by itself what grows.
FRESH, MOST = 100, 3000
# Times that two rows shared a value, after which nothing more is asked.
SURE = 200


class Bases:
    """Which databases the command makes itself: known by whoever opens one first, whatever its process."""

    def __init__(self, out):
        self.out = out
        self.born = set()
        if os.environ.get("SCI_BORN"):
            with open(os.environ["SCI_BORN"], encoding="utf-8") as f:
                self.born = set(json.load(f))

    def path(self, name):
        name = os.fsdecode(name) if name is not None else ""
        if name.startswith("file:"):
            name, _, more = name[5:].partition("?")
            name = "" if "mode=memory" in more else name
        return "" if name in ("", ":memory:") else os.path.realpath(name)

    def meet(self, name):
        path = self.path(name)
        if not path:
            return
        there = os.path.exists(path) and os.path.getsize(path) > 0
        try:
            f = os.open(self.told(path), os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
        except FileExistsError:
            return
        os.write(f, json.dumps([path, there]).encode())
        os.close(f)

    def told(self, path):
        return os.path.join(self.out, hashlib.md5(path.encode()).hexdigest() + ".base")

    def free(self, path):
        if not path or path in self.born:
            return True
        with open(self.told(os.path.realpath(path))) as f:
            return json.load(f)[1] is False


HEX = re.compile(r"[0-9a-fA-F]{32}\Z|[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}\Z")


def other(value, i):
    """Another value of the same look, always the same for the same one."""
    if isinstance(value, bool) or value is None:
        return value
    if isinstance(value, (int, float)):
        return value + 1000003 * i
    if isinstance(value, bytes):
        new = hashlib.sha512(value + b"%d" % i).digest()
        return (new * (len(value) // len(new) + 1))[: len(value)]
    if HEX.match(value):
        new = hashlib.md5(("%s %d" % (value, i)).encode()).hexdigest()
        new = new[:12] + "4" + new[13:16] + "8" + new[17:]
        return "-".join((new[:8], new[8:12], new[12:16], new[16:20], new[20:])) if "-" in value else new
    return "g%d.%s" % (i, value) if "@" in value else "%s-g%d" % (value, i)


# Looked up by equality more often than shared: a key, a token, an address.
KEY = re.compile(r"[^\s{}\[\]]{16,}\Z|[^\s@]+@[^\s@]+\Z")
DATE = re.compile(r"\d{4}-\d\d-\d\d")


def quoted(name):
    return '"%s"' % name.replace('"', '""')


def learner(Base, learnt):
    """In the run with the plain rows, for each column: how many values at once, how often two rows shared one, how often it was looked at.

    A column hardly ever shared is a name, or links one row to one parent; the base itself often does not say it.
    Hardly ever, not never: a program that replaces a row holds both for a moment."""
    tops, columns = {}, {}

    def learn(db):
        c = Base(db)
        c.row_factory = None
        for (name,) in Base.execute(c, "SELECT name FROM main.sqlite_master WHERE type = 'table' AND sql NOT LIKE 'CREATE VIRTUAL%'").fetchall():
            try:
                top = Base.execute(c, "SELECT max(rowid) FROM main.%s" % quoted(name)).fetchone()[0]
            except Exception:
                continue  # WITHOUT ROWID
            if not top or tops.get(name) == top:
                continue
            tops[name] = top
            if name not in columns:
                columns[name] = [r[1] for r in Base.execute(c, "PRAGMA main.table_info(%s)" % quoted(name)).fetchall()]
            known = learnt.setdefault(name.lower(), {})
            left = [x for x in columns[name] if not known.get(x, (0, 0, 0))[1] >= SURE]
            if not left:
                continue
            asked = ", ".join("count(nullif(%s, '')), count(DISTINCT nullif(%s, ''))" % (quoted(x), quoted(x)) for x in left)
            row = Base.execute(c, "SELECT %s FROM (SELECT * FROM main.%s ORDER BY rowid DESC LIMIT %d)" % (asked, quoted(name), FRESH)).fetchone()
            for x, held, values in zip(left, row[::2], row[1::2]):
                most, shared, looks = known.get(x, (0, 0, 0))
                known[x] = [max(values, most), shared + (held > values), looks + (held > 0)]

    return learn


def grower(Base, bases, tables, learnt, total):
    """`total["held"]`: why a table was left as it is, the first time."""
    tables = {t.lower() for t in tables}
    copies, during = {}, {}

    def alone(name, x):
        """Whether no two rows ever shared a value of this column, and how many values it had at once."""
        values, shared, looks = learnt.get(name.lower(), {}).get(x, (0, 0, 0))
        return 0 if shared >= SURE or shared * 20 >= max(looks, 1) else values

    def grow(db, test):
        """Copies the rows added since the last time; gives how many it wrote."""
        c = Base(db)
        c.row_factory = None

        def ask(sql, args=()):
            return Base.execute(c, sql, args).fetchall()

        path = next((r[2] for r in ask("PRAGMA database_list") if r[1] == "main"), "")
        if not bases.free(path):
            total["held"] = total["held"] or "the database was there before, and sci never writes in it"
            return 0
        there = {n.lower(): n for (n,) in ask("SELECT name FROM main.sqlite_master WHERE type = 'table' AND sql NOT LIKE 'CREATE VIRTUAL%'")}
        names = [n for low, n in there.items() if low in tables]
        # In the database itself: another connection, or a transaction undone, finds the truth there.
        seen = dict(ask("SELECT name, last FROM main.sci_seen")) if "sci_seen" in there else {}
        if seen.get("", test) == test and all(top(ask, n) == seen.get(n) for n in names):
            return 0
        if during.get(path) != test:
            during[path] = test
            for key in [k for k in copies if k[0] == path]:
                del copies[key]
        # In the transaction of the program, or in one of its own: undone with what it undoes.
        ask("SAVEPOINT sci_grow")
        try:
            ask("CREATE TABLE IF NOT EXISTS main.sci_seen (name TEXT PRIMARY KEY, last)")
            ask("CREATE TABLE IF NOT EXISTS main.sci_laid (name TEXT, row INTEGER)")
            if seen.get("", test) != test:
                clean(ask, names)
            wrote = 0
            for name in names:
                wrote += copy(ask, c, path, name, seen.get(name))
                ask("INSERT OR REPLACE INTO main.sci_seen VALUES (?, ?)", (name, top(ask, name)))
            ask("INSERT OR REPLACE INTO main.sci_seen VALUES ('', ?)", (test,))
            ask("RELEASE sci_grow")
            return wrote
        except Exception as e:
            ask("ROLLBACK TO sci_grow")
            ask("RELEASE sci_grow")
            if "readonly" in str(e):
                total["held"] = total["held"] or "the database is opened to read only"
                return 0  # Opened to read: the connection that writes makes the copies.
            raise

    def top(ask, name):
        try:
            return ask('SELECT max(rowid) FROM main."%s"' % name)[0][0] or 0
        except Exception:
            return 0  # WITHOUT ROWID

    def clean(ask, names):
        """What was copied for one test is not there for the next: tests that share a database would drown."""
        for name in reversed(names):
            try:
                ask('DELETE FROM main."%s" WHERE rowid IN (SELECT row FROM main.sci_laid WHERE name = ?)' % name, (name,))
                ask("DELETE FROM main.sci_laid WHERE name = ?", (name,))
            except Exception:
                pass  # The program linked something of its own to a copy.

    def copy(ask, c, path, name, last):
        # `last` is None the first time: a rowid of 0 or less is a row too.
        if last is not None and top(ask, name) <= last:
            return 0
        info = ask('PRAGMA main.table_info("%s")' % name)
        cols = [r[1] for r in info]
        if last is None:
            rows = ask('SELECT %s FROM main."%s" LIMIT %d' % (", ".join('"%s"' % x for x in cols), name, FRESH + 1))
        else:
            rows = ask('SELECT %s FROM main."%s" WHERE rowid > ? LIMIT %d' % (", ".join('"%s"' % x for x in cols), name, FRESH + 1), (last,))
        if len(rows) > FRESH or ask('SELECT count(*) FROM main."%s"' % name)[0][0] > MOST:
            total["held"] = total["held"] or "`%s` gets more than %d rows at once already" % (name, FRESH)
            return 0
        keys = [r[1] for r in info if r[5]]
        number = keys[0] if len(keys) == 1 and info[cols.index(keys[0])][2].upper() == "INTEGER" else None
        refers = {r[3]: (r[2], r[4]) for r in ask('PRAGMA main.foreign_key_list("%s")' % name) if r[3] in cols}
        # A column that the base works out by itself (GENERATED) is in an index and not among `cols`: nothing is written there.
        unique = [[x for (_, _, x) in ask('PRAGMA main.index_info("%s")' % r[1]) if x in cols] for r in ask('PRAGMA main.index_list("%s")' % name) if r[2]]
        change = {number} if number else set()
        for of in [keys] + sorted(unique):
            if of and not change & set(of):
                own = [x for x in of if x not in refers]
                change.add((own or of)[-1])
        single = {x for x, (to, _) in refers.items() if to.lower() in tables and alone(name, x)}
        change |= single
        names = {x for x in cols if x not in change and x not in refers and alone(name, x) and not (number and x == number)}
        sql = 'INSERT OR IGNORE INTO main."%s"(%s) VALUES (%s)' % (name, ", ".join('"%s"' % x for x in cols), ", ".join("?" * len(cols)))
        wrote = 0
        for row in rows:
            for i in range(1, TIMES):
                new = dict(zip(cols, row))
                for x in names:
                    v = new[x]
                    if isinstance(v, str) and v and not DATE.match(v) and (KEY.match(v) or alone(name, x) >= 3):
                        new[x] = other(v, i)
                for x in change:
                    if x == number:
                        new[x] = None
                    elif new[x] is None:
                        continue
                    elif x in refers:
                        # One more of what it links to, if there are.
                        to = copies.get((path, refers[x][0].lower(), new[x]), [])
                        if len(to) < i:
                            break
                        new[x] = to[i - 1]
                        # Written anew by the program for the same parent: the copy has its own already.
                        if x in single and ask('SELECT 1 FROM main."%s" WHERE "%s" = ? LIMIT 1' % (name, x), (new[x],)):
                            break
                    else:
                        new[x] = other(new[x], i)
                else:
                    try:
                        Base.execute(c, sql, list(new.values()))
                    except Exception:
                        break
                    if c.rowcount < 1:
                        continue
                    wrote += 1
                    key = c.lastrowid
                    ask("INSERT INTO main.sci_laid VALUES (?, ?)", (name, key))
                    if number:
                        new[number] = key
                    for x in keys:
                        of = copies.setdefault((path, name.lower(), row[cols.index(x)]), [])
                        del of[i - 1:]
                        of.append(new[x])
        return wrote

    return grow
