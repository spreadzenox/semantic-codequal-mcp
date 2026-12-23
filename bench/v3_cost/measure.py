"""Container-side measurement. Never execute manifest code on the host."""

import ctypes
import gc
import http.client
import http.server
import json
import sqlite3
import sys
import threading
import time
import tracemalloc
import types
from array import array
from collections import Counter
from functools import reduce
from itertools import accumulate, chain, product
from operator import add


class Endpoint(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        self.send_response_only(204)
        self.end_headers()


class Driver:
    def __init__(self):
        server = http.server.HTTPServer(("127.0.0.1", 0), Endpoint)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.conn = http.client.HTTPConnection(*server.server_address, timeout=5)

    def get(self, path):
        self.conn.request("GET", path)
        self.calls += 1
        self.conn.getresponse().read()


class Database(sqlite3.Connection):
    calls = visits = 0

    def execute(self, *args):
        self.calls += 1
        return super().execute(*args)

    def visit(self, *_):
        self.visits += 1
        return 1


def execute_values(db, sql, values):
    return db.execute(sql.replace("%s", ",".join(["(?)"] * len(values))), values)


def fixture(ddl, n):
    db = sqlite3.connect(":memory:", factory=Database)
    db.executescript(ddl)
    db.executemany(
        "INSERT INTO items VALUES (?,?,?,?)", ((i, i % 64, i * 3, f"row{i}") for i in range(n))
    )
    db.executemany("INSERT INTO details VALUES (?,?)", ((i, i * 7) for i in range(n)))
    db.commit()
    db.create_function("visit", -1, db.visit)
    return db


class CountedList(list):
    def pop(self, i):
        global ops
        ops += len(self) - 1 - i
        return super().pop(i)

    def __contains__(self, value):
        global ops
        # The membership corpus probes a sentinel strictly below every value.
        ops += len(self)
        return super().__contains__(value)


def instruction(code, offset):
    global ops
    ops += 1


def observe(code, events=sys.monitoring.events.INSTRUCTION):
    sys.monitoring.set_local_events(0, code, events)
    for const in code.co_consts:
        if isinstance(const, types.CodeType):
            observe(const, events)


def kernel(env, n, meter):
    global ops
    fn = env["run"]
    env["prepare"](n)
    ops = 0
    observe(fn.__code__)
    fn(n)
    cpu = ops
    observe(fn.__code__, 0)
    env["prepare"](n)
    volume = ctypes.c_size_t()
    ptr = ctypes.byref(volume)
    start = time.perf_counter_ns()
    tracemalloc.start()
    result = meter(fn, n, ptr)
    peak = tracemalloc.get_traced_memory()[1]
    tracemalloc.stop()
    elapsed = (time.perf_counter_ns() - start) / 1e6
    del result
    return dict(cpu_ops=cpu, peak_ram_bytes=peak, alloc_volume_bytes=volume.value, wall_ms=elapsed)


def load_meter():
    meter = ctypes.PyDLL("/meter.so").measure
    meter.argtypes = [ctypes.py_object, ctypes.py_object, ctypes.c_void_p]
    meter.restype = ctypes.py_object
    gc.disable()
    sys.monitoring.use_tool_id(0, "meter")
    return meter


def measure(cases):
    assert sys.version_info[:3] == (3, 13, 18) and sqlite3.sqlite_version == "3.54.1"
    cases = list(cases)
    cpu = "cpu_ops" in cases[0]["contract"]["units"]
    meter = load_meter() if cpu else None
    http_driver = (
        Driver() if any("http_roundtrips" in c["contract"]["units"] for c in cases) else None
    )
    fixtures = {}
    for c in cases:
        contract = c["contract"]
        sides = {}
        for side in ("before", "after"):
            env = dict(
                text=lambda sql: sql,
                http=http_driver,
                execute_values=execute_values,
                json=json,
                CountedList=CountedList,
                array=array,
                Counter=Counter,
                reduce=reduce,
                accumulate=accumulate,
                chain=chain,
                product=product,
                add=add,
            )
            # Only the isolated Docker worker evaluates the frozen sources.
            exec(compile(c[side + "_source"], "<case>", "exec"), env)  # noqa: S102
            sides[side] = env
        cells = []
        plans = []
        for n in contract["sizes"]:
            key = (c.get("ddl"), n)
            if key not in fixtures and key[0]:
                fixtures[key] = fixture(*key)
            db = fixtures.get(key)
            for side, env in sides.items():
                env.update(db=db, session=db)
                if c["stratum"] == "sql" and n == 10000:
                    q = c["queries"][side]
                    plan = db.execute("EXPLAIN QUERY PLAN " + q).fetchall()
                    plans.append(dict(id=c["id"], side=side, n=n, query=q, plan=plan))
                samples = []
                for _ in range(contract["repeats"]):
                    if cpu:
                        sys.monitoring.register_callback(
                            0, sys.monitoring.events.INSTRUCTION, instruction
                        )
                        samples.append(kernel(env, n, meter))
                        continue
                    if http_driver:
                        http_driver.calls = 0
                    if db:
                        db.calls = db.visits = 0
                    t = time.perf_counter_ns()
                    env["run"](n)
                    ms = (time.perf_counter_ns() - t) / 1e6
                    values = dict(http_roundtrips=http_driver.calls if http_driver else 0)
                    if db:
                        values.update(db_roundtrips=db.calls, sql_rows_scanned=db.visits)
                        db.rollback()
                    samples.append({u: values[u] for u in contract["units"]} | {"wall_ms": ms})
                cells.append(dict(n=n, side=side, samples=samples))
        for env in sides.values():
            env.clear()
        print(
            json.dumps(dict(id=c["id"], cells=cells, plans=plans), separators=(",", ":")),
            flush=True,
        )


if __name__ == "__main__":
    measure(map(json.loads, sys.stdin))
