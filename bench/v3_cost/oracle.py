"""Run frozen workloads in isolated Docker batches, or verify a seal offline."""

import hashlib
import json
import os
import subprocess
import time
import uuid
from pathlib import Path

from build_manifest import ROOT

PY = "python@sha256:b47659d21a60135f52f162f9a9234784dcef99bdbaf6cd57c8486bfd0eddb29d"
PG = "postgres@sha256:b0f9560a2de083e2cc7382e75f808c7381a32852a7ec49117deedb300e552b24"


def docker(image, args, data, timeout=1800, meter=None):
    name = "b1-cost-" + uuid.uuid4().hex
    cmd = [
        "docker",
        "run",
        "--name",
        name,
        "--rm",
        "--pull",
        "never",
        "-i",
        "--network",
        "none",
        "--read-only",
        "--cap-drop",
        "ALL",
        "--security-opt",
        "no-new-privileges",
        "--pids-limit",
        "128",
        "--memory",
        "2g",
        "--cpus",
        "2",
        "--tmpfs",
        "/tmp:size=256m",
    ]
    if image == PG:
        cmd += [
            "--user",
            "postgres",
            "--tmpfs",
            "/var/run/postgresql:mode=1777",
            "--tmpfs",
            "/var/lib/postgresql/data",
            "--entrypoint",
            "sh",
        ]
    else:
        cmd += ["--user", "65534:65534", "-e", "PYTHONHASHSEED=0"]
    if meter:
        cmd += ["--mount", f"type=bind,src={meter},dst=/meter.so,readonly"]
    try:
        return subprocess.run(
            cmd + [image] + args,
            input=data,
            text=True,
            stdout=subprocess.PIPE,
            check=True,
            timeout=timeout,
        ).stdout
    finally:
        if subprocess.check_output(["docker", "ps", "-aq", "--filter", "name=^/" + name + "$"]):
            subprocess.run(["docker", "rm", "-f", name], check=True)
            raise RuntimeError(f"{name} did not exit cleanly")


def lines(records):
    return "".join(json.dumps(r, sort_keys=True, separators=(",", ":")) + "\n" for r in records)


def postgres(cases):
    script = """set -eu
export PGDATA=/tmp/pg PGHOST=/var/run/postgresql
initdb -A trust --no-locale -E UTF8 >/dev/null
pg_ctl -l /tmp/log -o "-c listen_addresses='' -c jit=off -c max_parallel_workers_per_gather=0" -w start >/dev/null
trap 'pg_ctl -m fast -w stop >/dev/null' EXIT
psql -XqAt -v ON_ERROR_STOP=1 postgres
"""
    sql = [
        cases[0]["ddl"],
        """
    INSERT INTO items SELECT i,i%64,i*3,'row'||i FROM generate_series(0,9999) g(i);
    INSERT INTO details SELECT i,i*7 FROM generate_series(0,9999) g(i);
    ANALYZE items;
    ANALYZE details;
    BEGIN READ ONLY;
    SET LOCAL statement_timeout='5s';
    """,
    ]
    plans = []
    for c in cases:
        for side in ("before", "after"):
            query = (
                c["queries"][side].replace("visit(r.id) AND ", "").replace(" AND visit(d.id)", "")
            )
            plans.append(dict(id=c["id"], side=side, n=10000, query=query))
            sql.append("EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) " + query + ";")
    sql.append("COMMIT;")
    raw = docker(PG, ["-c", script], "\n".join(sql), 180)
    decoder = json.JSONDecoder()
    for entry in plans:
        parsed, end = decoder.raw_decode(raw.lstrip())
        entry["plan"] = parsed[0]
        raw = raw.lstrip()[end:]
    if raw.strip():
        raise ValueError("extra PostgreSQL output")
    return plans


def batch(cases):
    import tempfile

    program = (ROOT / "measure.py").read_text()
    if "cpu_ops" in cases[0]["contract"]["units"]:
        with tempfile.TemporaryDirectory(dir=ROOT) as folder:
            so = Path(folder) / "meter.so"
            subprocess.run(
                ["cc", "-shared", "-nostdlib", "-fPIC", "-O2", "-o", so, ROOT / "allocator.c"],
                env=dict(os.environ, TMPDIR=folder),
                check=True,
            )
            so.chmod(0o555)
            raw = docker(PY, ["python", "-c", program], lines(cases), meter=so)
    else:
        raw = docker(PY, ["python", "-c", program], lines(cases))
    return list(map(json.loads, raw.splitlines()))


def collect(group):
    cases = [
        c
        for c in map(json.loads, (ROOT / "manifest.jsonl").read_text().splitlines())
        if c["stratum"] == group
    ]
    t = time.monotonic()
    data = batch(cases)
    if group == "sql":
        (ROOT / "plans/postgresql.jsonl").write_text(lines(postgres(cases)))
        (ROOT / "plans/sqlite.jsonl").write_text(lines(p for r in data for p in r.pop("plans")))
    for row in data:
        row.pop("plans", None)
    elapsed = time.monotonic() - t
    print(group, len(data), elapsed, flush=True)
    return data, elapsed


GROUPS = ("io_chains", "sql", "orm", "stdlib", "arrays")
FILES = ["manifest.jsonl", "oracle_results.jsonl", "plans/sqlite.jsonl", "plans/postgresql.jsonl"]


def read(path):
    return [json.loads(line) for line in path.read_text().splitlines()]


def digests(root):
    return {f: hashlib.sha256((root / f).read_bytes()).hexdigest() for f in FILES}


def require(ok, label):
    if not ok:
        raise ValueError(label)


def validate(cases, results):
    import math
    from collections import Counter

    from build_manifest import corpus

    require(cases == corpus(), "manifest differs from generator")
    counts = Counter((c["stratum"], c["expected_verdict"]) for c in cases)
    require(counts == {(g, v): 100 for g in GROUPS for v in ("regression", "control")}, "split")
    require(len(results) == len(cases) == 1000, "case count")
    indexed = {r["id"]: r for r in results}
    for c in cases:
        key = c["id"]
        spec = c["contract"]
        r = indexed[key]
        require(set(r) == {"id", "cells"}, "oracle separation")
        require(c["primary_unit"] in spec["units"], key)
        expected = {(side, n) for side in ("before", "after") for n in spec["sizes"]}
        for cell in r["cells"]:
            require(set(cell) == {"side", "n", "samples"} and type(cell["n"]) is int, key)
            expected.remove((cell["side"], cell["n"]))
            require(len(cell["samples"]) == spec["repeats"] == 5, key)
            for s in cell["samples"]:
                require(set(s) == set(spec["units"]) | {"wall_ms"}, key)
                require(all(type(s[u]) is int and s[u] >= 0 for u in spec["units"]), key)
                require(
                    type(s["wall_ms"]) in (int, float)
                    and math.isfinite(s["wall_ms"])
                    and s["wall_ms"] >= 0,
                    key,
                )
        require(not expected, f"{key} missing cells")
        primary = c["primary_unit"]
        cost = {
            cell["side"]: max(sample[primary] for sample in cell["samples"])
            for cell in r["cells"]
            if cell["n"] == max(spec["sizes"])
        }
        require(
            (cost["after"] > cost["before"]) == (c["expected_verdict"] == "regression"),
            f"{key} primary cost direction",
        )
    return indexed


def verify(root=ROOT):
    seal = json.loads((root / "oracle_manifest.json").read_text())
    require(seal["images"] == [PY, PG], "image digests")
    require(seal["sha256"] == digests(root), "file digests")
    cases = read(root / FILES[0])
    results = read(root / FILES[1])
    indexed = validate(cases, results)
    require(seal["cases"] == len(cases) and seal["crashes"] == seal["timeouts"] == 0, "completion")
    require(seal["cells"] == sum(len(r["cells"]) for r in results), "cell count")
    sql = {c["id"]: c for c in cases if c["stratum"] == "sql"}
    for path in FILES[2:]:
        pending = {(k, s) for k in sql for s in ("before", "after")}
        for row in read(root / path):
            k, s = row["id"], row["side"]
            pending.remove((k, s))
            q = sql[k]["queries"][s]
            plan = row["plan"]
            if "postgresql" in path:
                q = q.replace("visit(r.id) AND ", "").replace(" AND visit(d.id)", "")
                require(
                    {"Actual Rows", "Actual Loops", "Shared Hit Blocks"} <= set(plan["Plan"]), k
                )
            else:
                require(plan and all(len(op) == 4 and op[3] for op in plan), k)
            require(row["query"] == q and row["n"] == 10000, k)
        require(not pending, "missing plans")
    return cases, indexed


def seal(results, elapsed):
    validate(read(ROOT / FILES[0]), results)
    (ROOT / FILES[1]).write_text(lines(sorted(results, key=lambda r: r["id"])))
    info = dict(
        cases=len(results),
        cells=sum(len(r["cells"]) for r in results),
        crashes=0,
        timeouts=0,
        images=[PY, PG],
        sha256=digests(ROOT),
        docker_seconds_by_stratum=elapsed,
        python="3.13.18",
        sqlite="3.54.1",
        postgres="17",
        batch_timeout_seconds=1800,
        postgres_timeout_seconds=180,
    )
    (ROOT / "oracle_manifest.json").write_text(json.dumps(info, indent=2) + "\n")


if __name__ == "__main__":
    import argparse

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--verify", action="store_true", help="check files without Docker")
    if not parser.parse_args().verify:
        from build_manifest import corpus

        require(read(ROOT / FILES[0]) == corpus(), "rebuild manifest first")
        (ROOT / "plans").mkdir(exist_ok=True)
        results, elapsed = [], {}
        for group in GROUPS:
            rows, elapsed[group] = collect(group)
            results.extend(rows)
        seal(results, elapsed)
    verify()
    print("Verified 1000 cases and 400 plans per engine")
