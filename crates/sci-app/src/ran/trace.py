"""Loaded by every Python that `sci slow --run <command>` starts, under the name `sitecustomize`.

Counts the statements sent to SQLite: from which line of the project, how many times in one unit (a request, a job,
one call made by a test), with the same values or others. Writes counts and plans, never a value. A fault in here
must never reach the program: everything is under `try`."""
import os
import sys


def watch():
    import _thread
    import atexit
    import itertools
    import json
    import re
    import sqlite3
    import time
    import weakref

    root = os.path.realpath(os.environ["SCI_ROOT"]) + os.sep
    out = os.environ["SCI_TRACE"]
    clock = time.perf_counter
    # Where a unit begins, in the code of the frameworks.
    STARTS = {
        ("handlers/base.py", "get_response"), ("handlers/base.py", "get_response_async"), ("flask/app.py", "wsgi_app"),
        ("starlette/applications.py", "__call__"), ("aiohttp/web_app.py", "_handle"), ("tornado/web.py", "_execute"),
        ("bottle.py", "_handle"), ("falcon/app.py", "__call__"), ("pyramid/router.py", "invoke_request"),
        ("http/server.py", "handle_one_request"), ("socketserver.py", "finish_request"), ("app/trace.py", "trace_task"),
        ("rq/job.py", "perform"), ("huey/api.py", "execute"), ("executors/base.py", "run_job"),
    }
    AWAY = ("site-packages", "dist-packages", "node_modules", ".venv", "venv", ".tox", ".nox", ".git")
    OTHER, OURS, TEST, START, ASIDE = range(5)
    kinds = {}

    def kind(code):
        k = kinds.get(code)
        if k is None:
            path = code.co_filename
            k = START if ("/".join(path.replace(os.sep, "/").split("/")[-2:]), code.co_name) in STARTS or (path.rsplit("/", 1)[-1], code.co_name) in STARTS else OTHER
            if k == OTHER and not path.startswith("<"):
                full = os.path.realpath(path)
                if full.startswith(root):
                    parts = full[len(root):].split(os.sep)
                    name = parts[-1]
                    if any(p in AWAY for p in parts):
                        k = OTHER
                    elif any(p in ("tests", "test", "testing", "factories", "fixtures") for p in parts[:-1]) or name.startswith(("test_", "test.", "tests.", "conftest.", "factories.")) or name.endswith("_test.py"):
                        k = TEST
                    elif any(p in ("migrations", "alembic", "versions") for p in parts[:-1]):
                        k = ASIDE
                    else:
                        k = OURS
            kinds[code] = k
        return k

    class Unit:
        __slots__ = ("sent", "same", "epoch", "start", "last", "test", "fresh")

        def __init__(self, now):
            self.sent, self.same, self.epoch, self.start, self.last, self.test, self.fresh = {}, {}, 0, now, now, "", True

    class Mark:
        """Hung on a frame: says that two statements come from the same run of a function, and dies with it."""
        __slots__ = ("unit", "n", "__weakref__")

        def __init__(self, unit):
            self.unit, self.n = unit, next(numbers)

        def __call__(self, *a):
            return self

    ended, alive, numbers = [], {}, itertools.count()
    held = {}  # Under a debugger or a coverage tool the frames are theirs: hold those of the last stack instead.

    def mark(frame, unit):
        if sys.gettrace() is None:
            m = frame.f_trace
            if type(m) is not Mark:
                m = Mark(unit or Unit(clock()))
                frame.f_trace = m
        else:
            mine = held.setdefault(_thread.get_ident(), {})
            m = mine.get(frame)
            if m is None:
                m = mine[frame] = Mark(unit or Unit(clock()))
        return m

    def begin(m):
        n, u = m.n, m.unit
        new = n not in alive
        if new:
            def end(_):
                alive.pop(n, None)
                u.last = clock()
                ended.append(u)
            alive[n] = weakref.ref(m, end)
        return new

    total = {"units": 0, "statements": 0, "unblamed": 0, "ms": 0.0, "faults": 0, "copied": 0, "held": ""}
    stats, plans, schemas, texts, tests, learnt, filled = {}, {}, {}, {}, {}, {}, {}
    current = [""]
    busy = set()
    NOISE = re.compile(r"\s*(?:PRAGMA|BEGIN|COMMIT|END|ROLLBACK|SAVEPOINT|RELEASE|EXPLAIN|ATTACH|DETACH|VACUUM|ANALYZE)\b", re.I)
    READS = re.compile(r"\s*(?:SELECT|WITH|VALUES)\b", re.I)
    # Written `select … from` as often as not: read in capitals from here on, but for what is between quotes.
    WORDS = re.compile(r'"[^"]*"|`[^`]*`|\[[^\]]*\]|(?<![\w.])(?:select|from|insert|into|update|delete|replace|or|ignore|abort|fail|rollback|where|join|with|values|set)\b', re.I)
    INTO = re.compile(r"""\b(?:INSERT|REPLACE)\b[^('";]*?\bINTO\s+["`\[]?(\w+)""", re.I)

    def plain(sql):
        """The statement without its values."""
        p = texts.get(sql)
        if p is None:
            p = re.sub(r"/\*.*?\*/|--[^\n]*", " ", sql, flags=re.S)
            p = re.sub(r"'(?:[^']|'')*'|(?<![\w\"`.])\d+(?:\.\d+)?\b|[:@$][A-Za-z_]\w*|\?\d+", "?", p)
            p = re.sub(r"\s+", " ", p).strip()
            p = WORDS.sub(lambda m: m[0] if m[0][0] in '"`[' else m[0].upper(), p)
            p = re.sub(r"\(\s*\?(?:\s*,\s*\?)+\s*\)", "(?, …)", p)
            p = re.sub(r"(\((?:[^()]|\([^()]*\))*\))(?:\s*,\s*\1)+", r"\1, …", p)
            if len(texts) > 20000:
                texts.clear()
            texts[sql] = p
        return p

    def enter():
        """The unit that sends a statement, and the way to it: (unit, runs of each function, lines), or nothing."""
        frame, ours, top, aside = sys._getframe(2), [], None, False
        while frame is not None:
            k = kind(frame.f_code)
            if k == OURS:
                ours.append(frame)
            elif k == ASIDE:
                aside = True
            elif k == TEST:
                break
            elif k == START:
                top = frame
                break
            frame = frame.f_back
        if aside or not ours:
            return None
        if sys.gettrace() is not None:
            mine = held.get(_thread.get_ident(), {})
            now = set(ours) | {top}
            for f in [f for f in mine if f not in now]:
                del mine[f]
        first = mark(top if top is not None else ours[-1], None)
        if begin(first):
            first.unit.test, first.unit.fresh = test(frame), True
        marks = [mark(f, first.unit) for f in reversed(ours)]
        return first.unit, marks, tuple((f.f_code, f.f_lineno) for f in reversed(ours))

    def test(frame):
        """The test that runs, as its tool names it; in another thread, the last one seen."""
        name = os.environ.get("PYTEST_CURRENT_TEST", "").rsplit(" (", 1)[0]
        while frame is not None and not name:
            if frame.f_code.co_name.startswith("test") and kind(frame.f_code) == TEST:
                name = "%s::%s" % (inside(frame.f_code), named(frame.f_code))
            frame = frame.f_back
        if name:
            current[0] = name
        return current[0]

    def fill(sql):
        """The tables that a test itself, or a library it calls, adds rows to: how many times, and where first."""
        into = INTO.findall(sql)
        if not into:
            return
        frame = sys._getframe(1)
        while frame is not None and kind(frame.f_code) != TEST:
            if kind(frame.f_code) in (OURS, ASIDE):
                return
            frame = frame.f_back
        if frame is not None:
            for t in into:
                filled.setdefault(t.lower(), [0, [inside(frame.f_code), frame.f_lineno, named(frame.f_code)]])[0] += 1

    def note(cursor, sql, args, ms, alone, seen):
        total["statements"] += 1
        total["ms"] += ms
        if seen is None:
            total["unblamed"] += 1
            return fill(sql)
        unit, marks, way = seen
        said = plain(sql)
        write = not READS.match(said)  # It may begin with a comment.
        key = (said, way)
        s = unit.sent.get(key)
        if s is None:
            # times, milliseconds, rows, runs of the functions on the way still shared by all, values
            s = unit.sent[key] = [0, 0.0, 0, [m.n for m in marks], set()]
        s[0] += 1
        s[1] += ms
        n = 0
        for a, b in zip(s[3], marks):
            if a != b.n:
                break
            n += 1
        del s[3][n:]
        values = None
        if write:
            unit.epoch += 1
        elif alone:
            values = hash(repr(args)[:2000] + sql)
            again = unit.same.setdefault((said, values, unit.epoch), [0, set()])
            again[0] += 1
            if len(again[1]) < 6:
                again[1].add(way)
        if len(s[4]) < 1000:
            s[4].add(values if values is not None else hash(repr(args)[:2000]))
        cursor._sci = s
        if alone and said not in plans:
            plan(cursor, sql, args, said, write)
        if ended:
            settle()

    def plan(cursor, sql, args, said, write):
        plans[said] = None
        if len(plans) > 3000 or re.match(r"\s*(?:CREATE|ALTER|DROP|INSERT)\b", said, re.I):
            return
        db = cursor.connection
        c = Base(db)
        c.row_factory = None
        lines = [str(r[3]) for r in Base.execute(c, "EXPLAIN QUERY PLAN " + sql, *args)]
        plans[said] = {"plan": lines}
        if any(l.startswith("SCAN") for l in lines):
            text = ";\n".join(r[0] for r in Base.execute(c, "SELECT sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY rowid"))
            plans[said]["schema"] = schemas.setdefault(text, len(schemas))
        c.close()

    def inside(code):
        return os.path.realpath(code.co_filename)[len(root):].replace(os.sep, "/")

    def named(code):
        return getattr(code, "co_qualname", code.co_name)

    def where(way):
        return [[inside(c), line, named(c)] for c, line in way]

    def settle():
        while ended:
            u = ended.pop()
            total["units"] += 1
            took = (u.last - u.start) * 1000
            of = tests.setdefault(u.test, [len(tests), 0, 0])
            for (said, way), (times, ms, rows, shared, values) in u.sent.items():
                a = stats.setdefault((said, way), {"units": {}, "loop": len(way), "values": 0, "ms": 0.0, "rows": 0, "share": 0.0, "took": 0.0, "same": 0, "tests": {}})
                of[1] += times
                of[2] += rows
                n = a["tests"].setdefault(of[0], [0, 0])
                n[0], n[1] = max(n[0], times), n[1] + times
                a["units"][times] = a["units"].get(times, 0) + 1
                a["ms"] += ms
                a["rows"] = max(a["rows"], rows)
                a["values"] = max(a["values"], len(values))
                if times > 1:
                    a["loop"] = min(a["loop"], len(shared))
                if ms > a["share"] * a["took"]:
                    a["share"], a["took"] = ms / max(took, ms, 1e-9), max(took, ms)
            for (said, _, _), (times, ways) in u.same.items():
                if times > 1:
                    for w in ways:
                        a = stats.get((said, w))
                        if a is not None and times > a["same"]:
                            a["same"], a["ways"] = times, [x for x in ways if x != w]
        if clock() - written[0] > 5:
            write_down()

    written = [clock()]

    def write_down():
        written[0] = clock()
        said = {}
        for s, _ in stats:
            said.setdefault(s, len(said))
        lines = [dict(a, statement=said[s], way=where(w), ways=[where(x) for x in a.get("ways", [])]) for (s, w), a in stats.items()]
        text = json.dumps({"total": total, "statements": [dict(plans.get(s) or {}, text=s) for s in said], "seen": lines, "schemas": list(schemas), "tests": [[t, *n[1:]] for t, n in tests.items()], "columns": learnt, "filled": filled})
        name = os.path.join(out, "%d.json" % os.getpid())
        with open(name + ".part", "w", encoding="utf-8") as f:
            f.write(text)
        os.replace(name + ".part", name)

    def finish():
        try:
            held.clear()
            for r in list(alive.values()):
                m = r()
                if m is not None:
                    m.unit.last = clock()
                    ended.append(m.unit)
            alive.clear()
            settle()
            if total["statements"]:
                write_down()
        except Exception:
            pass

    def forked():
        for x in (stats, alive, held, tests, filled):
            x.clear()
        del ended[:]
        total.update(units=0, statements=0, unblamed=0, ms=0.0)

    Base, Link, connect = sqlite3.Cursor, sqlite3.Connection, sqlite3.connect

    def fault(e):
        total["faults"] += 1
        total["fault"] = "%s: %s" % (type(e).__name__, e)

    def run(cursor, do, sql, args, many):
        me = _thread.get_ident()
        if me in busy or not isinstance(sql, str) or NOISE.match(sql):
            return do(sql, *args)
        busy.add(me)
        seen = None
        try:
            seen = lent[me] if me in lent else enter()
            if seen and seen[0].fresh:
                seen[0].fresh = False
                if grow:
                    total["copied"] += grow(cursor.connection, seen[0].test)
                elif learn:
                    learn(cursor.connection)
        except Exception as e:
            fault(e)
        finally:
            busy.discard(me)
        began, done = clock(), False
        try:
            answer = do(sql, *args)
            done = True
            return answer
        finally:
            ms = (clock() - began) * 1000
            busy.add(me)
            try:
                note(cursor, sql, args, ms, done and not many, seen)
            except Exception as e:
                fault(e)
            finally:
                busy.discard(me)

    class Cursor(Base):
        _sci = None

        def execute(self, sql, *args):
            return run(self, super().execute, sql, args, False)

        def executemany(self, sql, *args):
            return run(self, super().executemany, sql, args, True)

        def executescript(self, sql):
            try:
                fill(sql)
            except Exception as e:
                fault(e)
            return super().executescript(sql)

        def _took(self, began, rows):
            s = self._sci
            if s is not None:
                s[1] += (clock() - began) * 1000
                s[2] += rows

        def fetchone(self):
            began = clock()
            r = super().fetchone()
            self._took(began, r is not None)
            return r

        def fetchmany(self, *a, **k):
            began = clock()
            r = super().fetchmany(*a, **k)
            self._took(began, len(r))
            return r

        def fetchall(self):
            began = clock()
            r = super().fetchall()
            self._took(began, len(r))
            return r

        def __next__(self):
            began = clock()
            r = super().__next__()
            self._took(began, 1)
            return r

    class Connection(Link):
        def cursor(self, factory=Cursor):
            return super().cursor(factory)

        # In C these make a plain cursor.
        def execute(self, *a):
            return self.cursor().execute(*a)

        def executemany(self, *a):
            return self.cursor().executemany(*a)

        def executescript(self, *a):
            return self.cursor().executescript(*a)

    grow, learn, first = None, None, None
    try:
        if os.environ.get("SCI_SEED"):
            import random
            random.seed(int(os.environ["SCI_SEED"]))
        import sci_grow
        first = sci_grow.Bases(out)
        if os.environ.get("SCI_GROW"):
            with open(os.environ["SCI_LEARNT"], encoding="utf-8") as f:
                grow = sci_grow.grower(Base, first, json.loads(os.environ["SCI_GROW"]), json.load(f), total)
        else:
            learn = sci_grow.learner(Base, learnt)
    except Exception as e:
        fault(e)

    lent = {}  # Thread → who asked it to send.

    def lend(module):
        """`aiosqlite` sends from a thread of its own, where nothing says who asked: said by who hands the work over."""
        hand = module.Connection._execute
        if getattr(hand, "_sci", False):
            return

        async def _execute(self, do, *a, **k):
            try:
                seen = enter()
            except Exception as e:
                seen = fault(e)

            def work(*a, **k):
                me = _thread.get_ident()
                lent[me] = seen
                try:
                    return do(*a, **k)
                finally:
                    lent.pop(me, None)

            return await hand(self, work, *a, **k)

        _execute._sci = True
        module.Connection._execute = _execute

    def opened(*a, **k):
        try:
            if "aiosqlite.core" in sys.modules:
                lend(sys.modules["aiosqlite.core"])
            first.meet(a[0] if a else k.get("database"))
        except Exception as e:
            fault(e)
        if len(a) < 6:
            k.setdefault("factory", Connection)
        return connect(*a, **k)

    Cursor.__name__ = Cursor.__qualname__ = "Cursor"
    Connection.__name__ = Connection.__qualname__ = "Connection"
    for m in (sqlite3, sqlite3.dbapi2):
        m.Cursor, m.Connection, m.connect = Cursor, Connection, opened
    atexit.register(finish)
    if hasattr(os, "register_at_fork"):
        os.register_at_fork(after_in_child=forked)


def after():
    """The `sitecustomize` that this one hides."""
    here = os.path.dirname(os.path.abspath(__file__))
    kept = sys.path[:]
    sys.path[:] = [p for p in sys.path if os.path.abspath(p or ".") != here]
    mine = sys.modules.pop("sitecustomize", None)
    try:
        import sitecustomize  # noqa: F401
    except ImportError:
        if mine is not None:
            sys.modules["sitecustomize"] = mine
    finally:
        sys.path[:] = [here] + [p for p in sys.path if p != here] if here in kept else kept


if os.environ.get("SCI_TRACE"):
    try:
        watch()
    except Exception:
        pass
after()
