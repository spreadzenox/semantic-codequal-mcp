"""Generate synthetic paired programs. No external data or oracle input."""

import hashlib
import json
from pathlib import Path
from textwrap import indent

ROOT = Path(__file__).resolve().parent
SIZES = [0, 1, 2, 31, 32, 33, 1024, 10000]
DEPTHS = [1, 2, 5, 20, 100]
BASE = """CREATE TABLE items(id INTEGER PRIMARY KEY, bucket INTEGER, score INTEGER, name TEXT);
CREATE INDEX by_bucket ON items(bucket);
CREATE INDEX by_pair ON items(bucket, score);
CREATE INDEX active ON items(score) WHERE bucket < 3;
CREATE INDEX folded ON items(lower(name));
CREATE TABLE details(id INTEGER PRIMARY KEY, amount INTEGER);"""
MODEL = """class Item(Base):
    __tablename__ = 'items'
    id = Column(Integer, primary_key=True)
    bucket = Column(Integer, index=True)
    score = Column(Integer)
    name = Column(String)
    __table_args__ = (Index('by_pair', 'bucket', 'score'),
                      Index('active', 'score', sqlite_where=bucket < 3),
                      Index('folded', func.lower(name)))
class Detail(Base):
    __tablename__ = 'details'
    id = Column(Integer, primary_key=True)
    amount = Column(Integer)
"""


def case(
    group,
    family,
    variant,
    unit,
    fast,
    slow,
    *,
    depth=0,
    tags=(),
    quadratic=False,
    extra=None,
    **fields,
):
    # Alternate orientation within families, never duplicate a pair in reverse.
    control = variant % 2
    before, after = (slow, fast) if control else (fast, slow)
    key = hashlib.sha256((group + before + after).encode()).hexdigest()[:16]
    units = (
        ["cpu_ops", "peak_ram_bytes", "alloc_volume_bytes"]
        if group in ("arrays", "stdlib")
        else ["sql_rows_scanned", "db_roundtrips"]
        if group == "sql"
        else [unit]
    )
    return dict(
        id=key,
        stratum=group,
        family=family,
        expected_verdict="control" if control else "regression",
        primary_unit=unit,
        before_source=before,
        after_source=after,
        hop_depth=depth,
        edge_tags=["n=0", *tags],
        contract=dict(
            sizes=SIZES[:-1] if quadratic else SIZES,
            repeats=5,
            units=units,
            entry="run",
            **(extra or {}),
        ),
        **fields,
    )


BATCH = ["partial_batches", "31/32/33"]
POINT = "SELECT score FROM items WHERE id=?"


def chains():
    # The call from run to hop1 is edge one. The final function owns the driver site.
    for depth in DEPTHS:
        for i, family in enumerate(
            [
                "n_plus_one_db",
                "n_plus_one_http",
                "invariant_db",
                "cache_http",
                "cache_db",
                "guard",
                "execute_values",
                "unpaginated_loop_read",
                "chunked_lookup",
                "invariant_http",
                "guard_http",
                "bucket_cache",
                "joined_load",
                "count_cache",
                "exists_guard",
                "bulk_insert",
                "range_read",
                "paged_read",
                "prefetch",
                "duplicate_lookup",
            ]
        ):
            for v in range(2):
                k = 3 + v * 4
                web = "http" in family
                start = (
                    'http.get("/items")\nids = range(n)'
                    if web
                    else ('ids = [r[0] for r in db.execute("SELECT id FROM items")]')
                )
                terminal = f'return db.execute("{POINT}", (x,)).fetchall()'
                if web:
                    terminal = 'return http.get("/items/" + str(x))'
                if family in ("execute_values", "bulk_insert"):
                    terminal = 'return execute_values(db, "INSERT INTO log VALUES %s", x)'
                if family == "chunked_lookup":
                    terminal = 'return db.execute("SELECT score FROM items WHERE id IN (SELECT value FROM json_each(?))", (json.dumps(x),)).fetchall()'
                if family in ("unpaginated_loop_read", "bucket_cache", "count_cache"):
                    col = "count(*)" if family == "count_cache" else "score"
                    terminal = f'return db.execute("SELECT {col} FROM items WHERE bucket=?", (x,)).fetchall()'
                if family == "bucket_cache":
                    terminal = terminal.replace("SELECT score", "SELECT name,score")
                if family == "exists_guard":
                    terminal = 'return db.execute("SELECT 1 FROM details WHERE id=? LIMIT 1", (x,)).fetchone()'
                if family in ("range_read", "paged_read"):
                    terminal = 'return db.execute("SELECT name FROM items WHERE id>=? ORDER BY id LIMIT 32", (x,)).fetchall()'
                if family == "joined_load":
                    terminal = 'return db.execute("SELECT amount FROM details WHERE id=?", (x,)).fetchone()'
                if family == "prefetch":
                    terminal = (
                        'return db.execute("SELECT name FROM items WHERE id=?", (x,)).fetchone()'
                    )
                chain = "".join(
                    f"def hop{j}(x):\n    return hop{j + 1}(x)\n\n" for j in range(1, depth)
                )
                chain += f"def hop{depth}(x):\n    {terminal}\n\n"
                tags = [f"{depth} hops"]
                seq = "ids" if not v else "reversed(ids)"
                slow = start + f"\nfor x in {seq}:\n    hop1(x)"
                fast = 'db.execute("SELECT id,score FROM items").fetchall()'
                if web:
                    fast = 'http.get("/items?include=details")'
                if family.startswith("invariant"):
                    seq = f"range(0,n,{k})" if web else seq
                    slow = start + f"\nfor x in {seq}:\n    hop1({k})"
                    fast = start + f"\nif n:\n    hop1({k})"
                if "cache" in family or family == "unpaginated_loop_read":
                    tags.append("cache")
                    slow = start + f"\nfor x in {seq}:\n    hop1(x % {k})"
                    fast = (
                        start
                        + f"\nseen = set()\nfor x in {seq}:\n    key = x % {k}\n    if key not in seen:\n        seen.add(key)\n        hop1(key)"
                    )
                if "guard" in family:
                    slow = start + f"\nfor x in ids:\n    if x % {k} == 0:\n        hop1(x)"
                    fast = slow.replace(f"% {k}", f"% {k * 8}")
                if family in ("execute_values", "chunked_lookup", "bulk_insert"):
                    tags.extend(BATCH)
                    width = 32 if family != "bulk_insert" else 128

                    def chunk(size, start=start):
                        return start + f"\nfor j in range(0,n,{size}):\n    hop1(ids[j:j+{size}])"

                    fast, slow = chunk(width), chunk(v + 1)
                if family in ("range_read", "paged_read"):
                    tags.extend(BATCH)
                    slow = start + f"\nfor j in range(0,n,{k}):\n    hop1(j)"
                    if family == "paged_read":
                        slow = start + f"\nfor j in ids[::{k}]:\n    hop1(j)"
                    fast = start + "\nfor j in range(0,n,32):\n    hop1(j)"
                if family == "joined_load":
                    fast = 'db.execute("SELECT i.id,d.amount FROM items i JOIN details d ON d.id=i.id").fetchall()'
                if family == "prefetch":
                    fast = 'db.execute("SELECT id,name FROM items").fetchall()'
                if family == "duplicate_lookup":
                    slow += "\n    hop1(x)"
                    fast = slow.rsplit("\n", 1)[0]

                def source(body, chain=chain):
                    return chain + "def run(n):\n" + indent(body, "    ") + "\n"

                yield case(
                    "io_chains",
                    family,
                    v ^ (i % 2) ^ (depth % 2),
                    "http_roundtrips" if web else "db_roundtrips",
                    source(fast),
                    source(slow),
                    depth=depth,
                    tags=tags,
                    quadratic=family in ("unpaginated_loop_read", "bucket_cache"),
                    **(
                        {}
                        if web
                        else dict(ddl=BASE + "\nCREATE TABLE log(x INTEGER);", dialect="sqlite")
                    ),
                )


def relational():
    for i, (family, indexed, scan) in enumerate(
        [
            ("primary", "r.id=1", "r.id+0=1"),
            ("single", "r.bucket=2", "r.bucket+0=2"),
            ("composite", "r.bucket=1 AND r.score=3", "r.bucket+0=1 AND r.score=3"),
            (
                "range",
                "r.bucket=2 AND r.score BETWEEN 5 AND 800",
                "r.bucket+0=2 AND r.score BETWEEN 5 AND 800",
            ),
            ("partial", "r.bucket<3 AND r.score=0", "r.bucket+0<3 AND r.score=0"),
            ("expression", "lower(r.name)='row0'", "lower(trim(r.name))='row0'"),
            ("absent", "r.id=100001", "abs(r.id)=100001"),
            ("disjunction", "r.bucket IN (1,5,8)", "r.bucket+0 IN (1,5,8)"),
            ("prefix", "r.id<8", "CAST(r.id AS INTEGER)<8"),
            ("tail", "r.id>=9990", "r.id*1>=9990"),
        ]
    ):
        for j, (projection, suffix) in enumerate(
            [
                ("r.name", ""),
                ("r.score", "ORDER BY r.score DESC"),
                ("count(*)", ""),
                ("sum(r.score)", ""),
                ("r.id", "ORDER BY r.name"),
                ("r.bucket,count(*)", "GROUP BY r.bucket"),
                ("r.name", "ORDER BY r.name DESC LIMIT 2"),
                ("avg(r.score)", ""),
                ("DISTINCT r.bucket", ""),
                ("r.id,r.name", "ORDER BY r.score+1 LIMIT 5"),
                ("r.id,d.amount", ""),
                ("sum(d.amount)", ""),
                ("d.amount", "ORDER BY d.amount DESC LIMIT 3"),
                ("r.bucket,max(d.amount)", "GROUP BY r.bucket"),
                ("r.name,d.amount", "ORDER BY r.name"),
                ("count(d.id)", ""),
                ("DISTINCT d.amount", ""),
                ("d.id", "ORDER BY d.amount+3"),
                ("r.name,min(d.amount)", "GROUP BY r.name"),
                ("d.amount,r.score", "ORDER BY d.amount, r.score LIMIT 32"),
            ]
        ):
            tags = ["extreme_selectivity"] if i in (0, 5, 6, 9) else []
            if i in (2, 3):
                tags.append("composite_index")
            if i in (8, 9) and j in (5, 8, 13):
                projection = projection.replace("r.bucket", "(r.bucket+0)")
                suffix = suffix.replace("r.bucket", "(r.bucket+0)")
            join = j >= 10
            if join:
                tags.append("join")

            def query(pred, join=join, projection=projection, suffix=suffix):
                tables = "items r" + (" CROSS JOIN details d" if join else "")
                # Visit the outer candidate before residual filters and the inner
                # candidate on each successful primary key probe.
                where = "visit(r.id) AND " + pred
                if join:
                    where += " AND d.id=r.id AND visit(d.id)"
                return f"SELECT {projection} FROM {tables} WHERE {where} {suffix}".rstrip()

            def program(pred):
                return f"def run(n):\n    return db.execute({query(pred)!r}).fetchall()\n"

            v = i + j
            queries = [query(indexed), query(scan)]
            if v % 2:
                queries.reverse()
            yield case(
                "sql",
                family,
                v,
                "sql_rows_scanned",
                program(indexed),
                program(scan),
                tags=tags,
                ddl=BASE,
                dialect="sqlite",
                queries=dict(zip(("before", "after"), queries, strict=True)),
                extra={"postgresql": "strip visit predicates", "rows_per_table": "n"},
            )


def orm():
    for i, family in enumerate(
        [
            "lazy_load",
            "eager_join",
            "select_in",
            "deferred_column",
            "lazy_count",
            "identity_map",
            "exists",
            "bulk_fetch",
            "lazy_aggregate",
            "inner_join",
        ]
    ):
        for j, predicate in enumerate(
            [
                "id>=0",
                "id%2=0",
                "id%3<>0",
                "id BETWEEN 1 AND 100",
                "bucket<3",
                "bucket=1",
                "score<500",
                "name LIKE 'row1%'",
                "bucket IN (1,3,7)",
                "score>=30",
                "bucket=0 AND score<1000",
                "id<33",
                "id%7=2",
                "bucket>=32",
                "score BETWEEN 0 AND 93",
                "lower(name) LIKE 'row2%'",
                "score%5=1",
                "id>100",
                "bucket NOT IN (2,4)",
                "id IN (1,2,31,32,33)",
            ]
        ):
            col = [
                "amount",
                "amount",
                "amount",
                "name",
                "count(*)",
                "score",
                "1",
                "score",
                "sum(amount)",
                "amount",
            ][i]
            table = "items" if i in (3, 5, 7) else "details"
            ids = f"SELECT id FROM items WHERE {predicate}"
            detail = f"SELECT {col} FROM {table} WHERE id=:key"
            slow = f"rows = session.execute(text({ids!r})).fetchall()\n"
            slow += f'for row in rows:\n    session.execute(text({detail!r}), {{"key": row[0]}}).fetchall()'
            sql = f"SELECT id,{col} FROM {table} WHERE id IN ({ids})"
            tags = []
            if i in (1, 9):
                op = "LEFT JOIN" if i == 1 else "INNER JOIN"
                sql = f"SELECT t.id,d.amount FROM ({ids}) t {op} details d ON d.id=t.id"
            if i in (4, 8):
                sql += " GROUP BY id"
            if i in (3, 5):
                sql = f"SELECT id,{col} FROM items WHERE {predicate}"
            fast = f"session.execute(text({sql!r})).fetchall()"
            if i in (2, 7):
                tags.extend(BATCH)
                width = 32 if i == 2 else 64
                batch = (
                    f"SELECT id,{col} FROM {table} WHERE id IN (SELECT value FROM json_each(:keys))"
                )
                fast = f"keys = [r[0] for r in session.execute(text({ids!r}))]\n"
                fast += f'for p in range(0,len(keys),{width}):\n    session.execute(text({batch!r}), {{"keys": json.dumps(keys[p:p+{width}])}}).fetchall()'
            if i == 5:
                tags.append("cache")
                slow = slow.replace("in rows:", "in rows * 2:")
                fast += "\ncache = {r[0]:r[1] for r in result}"
                fast = "result = " + fast
            if "bucket" in predicate and "score" in predicate:
                tags.append("composite_index")

            def program(body):
                return "def run(n):\n" + indent(body, "    ") + "\n"

            yield case(
                "orm",
                family,
                i + j,
                "db_roundtrips",
                program(fast),
                program(slow),
                tags=tags,
                ddl=BASE,
                orm_schema=MODEL,
                dialect="sqlite",
                extra={"adapter": "Session.execute(text(sql), params) via sqlite3"},
            )


# Each expression determines a distinct workload distribution.
INPUTS = [
    "i",
    "n-i",
    "i%7",
    "(i*37)%101",
    "i*i",
    "i//32",
    "i&1",
    "abs(i-n//2)",
    "i if i%5 else -i",
    "(i^123)%256",
]
CPU, PEAK, ALLOC = "cpu_ops", "peak_ram_bytes", "alloc_volume_bytes"
# family, primary, setup, lower-cost program, higher-cost program, quadratic
STD = [
    (
        "front_pop",
        CPU,
        "a = CountedList(a)",
        "for x in a:\n    pass",
        "while a:\n    a.pop(0)",
        True,
    ),
    (
        "membership",
        CPU,
        "a = CountedList(a)",
        "s = set(a)\nreturn sum(-n-1 in s for _ in a)",
        "return sum(-n-1 in a for _ in a)",
        True,
    ),
    (
        "concat",
        ALLOC,
        "s = list(map(str,a))",
        'return "".join(s)',
        'out = ""\nfor x in s:\n    out = "".join((out,x))\nreturn out',
        True,
    ),
    (
        "nested_loop",
        CPU,
        "",
        "return sum(a) * ((n+15)//16)",
        "total = 0\nfor x in a:\n    for y in range(0,n,16):\n        total += x\nreturn total",
        True,
    ),
    (
        "sort_min",
        PEAK,
        "",
        "return min(a,default=None)",
        "return sorted(a)[0] if a else None",
        False,
    ),
    ("slice", ALLOC, "", "return sum(a)", "return sum(a[:i+1][-1] for i in range(n))", True),
    (
        "dict_lookup",
        CPU,
        "d = dict(enumerate(a))",
        "return [d[i] for i in range(0,n,16)]",
        "return [next(v for k,v in d.items() if k==i) for i in range(0,n,16)]",
        True,
    ),
    (
        "set_copy",
        ALLOC,
        "s = set(a)",
        "return sum(x in s for x in a)",
        "return sum(x in s.copy() for x in a)",
        True,
    ),
    ("materialize", PEAK, "", "return sum(x*x for x in a)", "return sum([x*x for x in a])", False),
    (
        "rebuild_map",
        ALLOC,
        "",
        "return dict(enumerate(a))",
        "d = {}\nfor i,x in enumerate(a):\n    d = d | {i:x}\nreturn d",
        True,
    ),
    ("reverse", PEAK, "", "return sum(reversed(a))", "return sum(a[::-1])", False),
    (
        "tokenize",
        ALLOC,
        's = ",".join(map(str,a))',
        'return s.count(",")',
        'return len(s.split(","))-1',
        False,
    ),
    (
        "dedup",
        ALLOC,
        "",
        "return set(a)",
        "s = set()\nfor x in a:\n    s = s.union([x])\nreturn s",
        True,
    ),
    (
        "prefix",
        CPU,
        "",
        "return list(accumulate(a))",
        "return [sum(a[:i+1]) for i in range(n)]",
        True,
    ),
    (
        "grouping",
        ALLOC,
        "",
        "return Counter(a)",
        "d = {}\nfor x in a:\n    d = {**d,x:d.get(x,0)+1}\nreturn d",
        True,
    ),
    (
        "flatten",
        ALLOC,
        "rows = [a[j:j+8] for j in range(0,n,8)]",
        "return list(chain.from_iterable(rows))",
        "return sum(rows,[])",
        True,
    ),
    ("loop_sum", CPU, "", "return sum(a)", "s = 0\nfor x in a:\n    s += x\nreturn s", False),
    (
        "filter",
        PEAK,
        "",
        "return sum(x for x in a if x>=0)",
        "return sum(list(filter(lambda x:x>=0,a)))",
        False,
    ),
    ("frequency", CPU, "", "return a.count(0)", "return sum(x==0 for x in a)", False),
    (
        "tuple_copy",
        ALLOC,
        "",
        "return tuple(a)",
        "result = ()\nfor x in a:\n    result += (x,)\nreturn result",
        True,
    ),
]
ARRAY = [
    (
        "buffer_view",
        ALLOC,
        "return memoryview(buf)[1:]",
        "return buf[1:]",
        False,
        "numpy.ndarray.view",
    ),
    (
        "stride",
        ALLOC,
        "return memoryview(buf)[::2]",
        "return buf[::2]",
        False,
        "numpy.ndarray.__getitem__",
    ),
    (
        "rechunk",
        ALLOC,
        'return b"".join(blocks)',
        'return reduce(add,blocks,b"")',
        True,
        "polars.concat",
    ),
    (
        "column_sum",
        PEAK,
        "return sum(r[0] for r in rows)",
        "return sum([r[0] for r in rows])",
        False,
        "pandas.Series.sum",
    ),
    (
        "transpose",
        PEAK,
        "return sum(next(zip(*rows),()))",
        "return sum(list(zip(*rows))[0]) if rows else 0",
        False,
        "numpy.transpose",
    ),
    (
        "row_filter",
        PEAK,
        "return sum(sum(r) for r in rows if r[0]>=0)",
        "return sum(map(sum,[list(r) for r in rows if r[0]>=0]))",
        False,
        "polars.DataFrame.filter",
    ),
    (
        "dot",
        PEAK,
        "return sum(x*y for x,y in zip(a,a))",
        "return sum([x*y for x,y in zip(a,a)])",
        False,
        "numpy.dot",
    ),
    (
        "broadcast",
        ALLOC,
        "return sum(a)*8",
        "return sum(map(sum,[[x]*8 for x in a]))",
        False,
        "numpy.broadcast_to",
    ),
    (
        "matvec",
        CPU,
        "return list(map(sum,rows))",
        "return [sum(x*1 for x in r) for r in rows]",
        False,
        "numpy.matmul",
    ),
    (
        "rolling",
        ALLOC,
        "return [sum(view[i:i+32]) for i in range(n)]",
        "return [sum(list(buf[i:i+32])) for i in range(n)]",
        False,
        "pandas.Series.rolling",
    ),
    (
        "batch_copy",
        ALLOC,
        "return sum(map(len,blocks))",
        "return sum(len(bytes(b)) for b in blocks)",
        False,
        "polars.DataFrame.iter_slices",
    ),
    (
        "array_append",
        ALLOC,
        'return array("q",a)',
        'out = array("q")\nfor x in a:\n    out = out + array("q",[x])\nreturn out',
        True,
        "numpy.append",
    ),
    (
        "group_by",
        CPU,
        "return Counter(a)",
        "return {x:sum(v==x for v in a) for x in set(a)}",
        True,
        "polars.DataFrame.group_by",
    ),
    (
        "cumsum",
        ALLOC,
        "return list(accumulate(a))",
        "return [sum(a[:j+1]) for j in range(n)]",
        True,
        "numpy.cumsum",
    ),
    (
        "cross_join",
        PEAK,
        "return n*((n+15)//16)",
        "return len(list(product(a,a[::16])))",
        True,
        "pandas.merge",
    ),
    (
        "projection",
        ALLOC,
        "return [r[1] for r in rows]",
        "return [list(r)[1] for r in rows]",
        False,
        "polars.DataFrame.select",
    ),
    ("reshape", PEAK, "return view", "return [list(b) for b in blocks]", False, "numpy.reshape"),
    (
        "to_records",
        PEAK,
        "return sum(r[2] for r in rows)",
        "return sum(d[2] for d in [dict(enumerate(r)) for r in rows])",
        False,
        "pandas.DataFrame.to_dict",
    ),
    (
        "argmax",
        PEAK,
        "return max(range(n),key=a.__getitem__,default=None)",
        "return sorted(range(n),key=a.__getitem__,reverse=True)[0] if n else None",
        False,
        "numpy.argmax",
    ),
    (
        "mask",
        ALLOC,
        "return buf.count(0)",
        "return sum([x==0 for x in buf])",
        False,
        "numpy.count_nonzero",
    ),
]


# Static dimensions for a library analyzer. Work is in logical elements,
# independent of the CPython instruction and allocation observations.
ARRAY_WORK = {
    "buffer_view": ("bytes", "1", "max(n-1,0)"),
    "stride": ("bytes", "1", "ceil(n/2)"),
    "rechunk": ("bytes", "n", "n * ceil(n/32)"),
    "column_sum": ("matrix", "n", "n"),
    "transpose": ("matrix", "n", "4*n"),
    "row_filter": ("matrix", "4*n", "4*n"),
    "dot": ("vector", "n", "n"),
    "broadcast": ("vector", "n", "8*n"),
    "matvec": ("matrix", "4*n", "4*n"),
    "rolling": ("bytes", "32*n", "32*n"),
    "batch_copy": ("bytes", "ceil(n/32)", "n"),
    "array_append": ("vector", "n", "n*(n+1)/2"),
    "group_by": ("vector", "n", "n * distinct(a)"),
    "cumsum": ("vector", "n", "n*(n+1)/2"),
    "cross_join": ("vector", "1", "n * ceil(n/16)"),
    "projection": ("matrix", "n", "4*n"),
    "reshape": ("bytes", "1", "n"),
    "to_records": ("matrix", "n", "4*n"),
    "argmax": ("vector", "n", "n * log2(max(n,2))"),
    "mask": ("bytes", "n", "n"),
}


def kernels():
    for group, specs in [("stdlib", STD), ("arrays", ARRAY)]:
        for i, spec in enumerate(specs):
            if group == "arrays":
                family, unit, fast, slow, quadratic, api = spec
                setup = (
                    "buf = bytearray(x%256 for x in a)\nview = memoryview(buf)\n"
                    "blocks = [view[j:j+32] for j in range(0,n,32)]\n"
                    "rows = [(x,x+1,x+2,x+3) for x in a]"
                )
                layout, left, right = ARRAY_WORK[family]
                extra = dict(
                    library=api.split(".")[0],
                    api=api,
                    shape=["n", 4] if layout == "matrix" else ["n"],
                    dtype="uint8" if layout == "bytes" else "int64",
                    batch_size=32,
                    kernel="stdlib reference",
                    logical_work_models=sorted({left, right}),
                    element_width=1 if layout == "bytes" else 8,
                    preparation="prepare(n) outside measurement",
                )
            else:
                family, unit, setup, fast, slow, quadratic = spec
                extra = {}
            for j, expr in enumerate(INPUTS):

                def program(body, expr=expr, setup=setup):
                    init = f"a = [{expr} for i in range(n)]\n{setup}"
                    return (
                        "def prepare(n):\n    global a, buf, view, blocks, rows, s, d\n"
                        + indent(init, "    ")
                        + "\n\ndef run(n):\n"
                        + indent(body, "    ")
                        + "\n"
                    )

                yield case(
                    group,
                    family,
                    i + j,
                    unit,
                    program(fast),
                    program(slow),
                    quadratic=quadratic,
                    extra=extra,
                    tags=BATCH if group == "arrays" else [],
                )


def corpus():
    records = [*kernels(), *orm(), *relational(), *chains()]
    if len({r["id"] for r in records}) != 1000:
        raise ValueError("incomplete or duplicated corpus")
    return sorted(records, key=lambda r: r["id"])


if __name__ == "__main__":
    (ROOT / "manifest.jsonl").write_text(
        "".join(json.dumps(r, sort_keys=True, separators=(",", ":")) + "\n" for r in corpus())
    )
