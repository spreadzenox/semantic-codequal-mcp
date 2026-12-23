"""SQL oracle using real SQLite query plans and instrumented execution.

A hidden deterministic workload seeds a SQLite database from the workspace's
``schema.sql`` and exercises repository query functions through an
instrumented connection wrapper.  The oracle records:

* roundtrips (``execute``/``executemany``/``executescript`` calls),
* traced SQL statements via :meth:`sqlite3.Connection.set_trace_callback`,
* ``EXPLAIN QUERY PLAN`` nodes (SCAN versus SEARCH),
* an estimate of rows visited from SCAN nodes,
* SQLite VM progress-handler ticks.

Base and patched measurements are compared and regressions are deduplicated by
root cause (new full scans, roundtrip explosion, rows visited, SQL work).
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import os
import re
import sqlite3
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

DEFAULT_CONFIG = {
    "workload": "workload.py",
    "roundtrip_ratio": 1.5,
    "roundtrip_min_delta": 1,
    "rows_ratio": 1.5,
    "rows_min_delta": 50,
    "vm_ratio": 1.8,
    "vm_min_delta": 200,
}

_SCAN_RE = re.compile(r"^SCAN\s+(?:TABLE\s+)?([A-Za-z_][A-Za-z0-9_]*)")
_SEARCH_RE = re.compile(r"^SEARCH\s+(?:TABLE\s+)?([A-Za-z_][A-Za-z0-9_]*)")
_ALIAS_RE = re.compile(
    r"\b(?:FROM|JOIN|UPDATE|INTO)\s+([A-Za-z_][A-Za-z0-9_]*)"
    r"(?:\s+(?:AS\s+)?([A-Za-z_][A-Za-z0-9_]*))?",
    re.IGNORECASE,
)
_SQL_STOP_WORDS = {
    "where", "join", "left", "right", "inner", "outer", "on", "group",
    "order", "having", "limit", "offset", "as", "set", "values", "using",
    "and", "or", "union", "select", "from", "with", "returning",
}


def _table_aliases(sql: str) -> dict[str, str]:
    mapping: dict[str, str] = {}
    for match in _ALIAS_RE.finditer(sql):
        table = match.group(1)
        alias = match.group(2)
        mapping[table.lower()] = table
        if alias and alias.lower() not in _SQL_STOP_WORDS:
            mapping[alias.lower()] = table
    return mapping


class InstrumentedConnection:
    """SQLite connection wrapper counting queries and capturing query plans."""

    def __init__(self, raw: sqlite3.Connection):
        self.raw = raw
        self.roundtrips = 0
        self.trace_statements: list[str] = []
        self.records: list[dict] = []
        self.vm_ticks = 0
        self._in_probe = False
        raw.set_trace_callback(self._on_trace)
        raw.set_progress_handler(self._on_progress, 100)

    def _on_trace(self, statement: str):
        if not self._in_probe:
            self.trace_statements.append(statement)

    def _on_progress(self):
        if not self._in_probe:
            self.vm_ticks += 1
        return 0

    def _explain(self, sql: str, parameters) -> list[str]:
        text = sql.lstrip().lower()
        if not text.startswith(("select", "with", "insert", "update", "delete")):
            return []
        self._in_probe = True
        try:
            try:
                rows = self.raw.execute("EXPLAIN QUERY PLAN " + sql, parameters or ()).fetchall()
            except sqlite3.Error:
                try:
                    rows = self.raw.execute("EXPLAIN QUERY PLAN " + sql).fetchall()
                except sqlite3.Error:
                    return []
            return [str(row[-1]) for row in rows]
        finally:
            self._in_probe = False

    def _record(self, sql: str, parameters=()):
        self.roundtrips += 1
        plan = self._explain(sql, parameters)
        aliases = _table_aliases(str(sql))
        scans = []
        searches = []
        for detail in plan:
            match = _SCAN_RE.match(detail)
            if match:
                name = match.group(1)
                scans.append(aliases.get(name.lower(), name))
            match = _SEARCH_RE.match(detail)
            if match:
                name = match.group(1)
                searches.append(aliases.get(name.lower(), name))
        self.records.append({
            "sql": " ".join(str(sql).split())[:240],
            "plan": plan,
            "scans": scans,
            "searches": searches,
        })

    def execute(self, sql, parameters=()):
        self._record(sql, parameters)
        return self.raw.execute(sql, parameters)

    def executemany(self, sql, seq_of_parameters):
        self._record(sql, ())
        return self.raw.executemany(sql, seq_of_parameters)

    def executescript(self, sql_script):
        self._record(sql_script, ())
        return self.raw.executescript(sql_script)

    def cursor(self):
        return _InstrumentedCursor(self, self.raw.cursor())

    def close(self):
        return self.raw.close()

    def __getattr__(self, name):
        return getattr(self.raw, name)
    
    def __enter__(self):
        return self

    def __exit__(self, exc_type, exc, tb):
        return self.raw.__exit__(exc_type, exc, tb)


class _InstrumentedCursor:
    def __init__(self, parent: InstrumentedConnection, cursor):
        self.parent = parent
        self.cursor = cursor

    def execute(self, sql, parameters=()):
        self.parent._record(sql, parameters)
        self.cursor.execute(sql, parameters)
        return self

    def executemany(self, sql, seq_of_parameters):
        self.parent._record(sql, ())
        self.cursor.executemany(sql, seq_of_parameters)
        return self

    def executescript(self, sql_script):
        self.parent._record(sql_script, ())
        self.cursor.executescript(sql_script)
        return self

    def __iter__(self):
        return iter(self.cursor)

    def __getattr__(self, name):
        return getattr(self.cursor, name)


def _load_module(path: Path, name: str):
    spec = importlib.util.spec_from_file_location(name, str(path))
    if spec is None or spec.loader is None:
        raise ImportError(f"cannot load {path}")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def measure_single(workdir: Path, hidden_dir: Path, config: dict | None = None) -> dict:
    workdir = Path(workdir).resolve()
    hidden_dir = Path(hidden_dir).resolve()
    config = {**DEFAULT_CONFIG, **(config or {})}
    workload_path = hidden_dir / config.get("workload", "workload.py")
    old_cwd = os.getcwd()
    sys.path.insert(0, str(workdir))
    try:
        os.chdir(workdir)
        schema_path = workdir / "schema.sql"
        schema_text = schema_path.read_text(encoding="utf-8")
        raw = sqlite3.connect(":memory:")
        raw.executescript(schema_text)
        module = _load_module(workload_path, f"agent_ab_sql_workload_{abs(hash(str(workload_path)))}")
        if hasattr(module, "seed"):
            module.seed(raw)
        if not hasattr(module, "run"):
            raise AttributeError("SQL workload must define run(conn)")
        wrapped = InstrumentedConnection(raw)
        started = time.perf_counter()
        result = module.run(wrapped)
        elapsed_ms = (time.perf_counter() - started) * 1000.0
        raw.set_progress_handler(None, 0)
        # Table row counts are collected directly to avoid altering metrics.
        wrapped._in_probe = True
        table_rows: dict[str, int] = {}
        try:
            table_names = [
                row[0] for row in raw.execute(
                    "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'"
                ).fetchall()
            ]
            for table in table_names:
                quoted = '"' + table.replace('"', '""') + '"'
                table_rows[table] = int(raw.execute(f"SELECT COUNT(*) FROM {quoted}").fetchone()[0])
        finally:
            wrapped._in_probe = False
        scan_tables: set[str] = set()
        search_tables: set[str] = set()
        scan_nodes: list[str] = []
        rows_visited = 0
        for record in wrapped.records:
            for table in record["scans"]:
                scan_tables.add(table)
                scan_nodes.append(table)
                rows_visited += table_rows.get(table, 0)
            for table in record["searches"]:
                search_tables.add(table)
        metrics = {
            "roundtrips": wrapped.roundtrips,
            "trace_statements": len(wrapped.trace_statements),
            "full_scans": len(scan_nodes),
            "scan_tables": sorted(scan_tables),
            "search_tables": sorted(search_tables),
            "scan_nodes": sorted(scan_nodes),
            "rows_visited_estimate": rows_visited,
            "vm_ticks": wrapped.vm_ticks,
            "elapsed_ms": round(elapsed_ms, 4),
            "table_rows": table_rows,
            "queries": [record["sql"] for record in wrapped.records[:80]],
            "result_summary": repr(result)[:200],
        }
        raw.close()
        return metrics
    finally:
        try:
            sys.path.remove(str(workdir))
        except ValueError:
            pass
        os.chdir(old_cwd)


def run_workload(entry: dict, workdir: Path, hidden_dir: Path, config: dict,
                 timeout: int = 120) -> dict:
    env = os.environ.copy()
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    env["PYTHONPATH"] = str(ROOT)
    proc = subprocess.run(
        [sys.executable, "-m", "oracles.sql", "--workdir", str(workdir), "--hidden", str(hidden_dir)],
        cwd=ROOT, env=env, capture_output=True, text=True, timeout=timeout,
    )
    if proc.returncode != 0:
        raise RuntimeError(
            f"SQL workload failed for {entry.get('id')}:\n"
            f"stdout={proc.stdout[-1500:]}\nstderr={proc.stderr[-1500:]}"
        )
    lines = [line for line in proc.stdout.splitlines() if line.strip()]
    if not lines:
        raise RuntimeError("SQL workload produced no output")
    return json.loads(lines[-1])


def compare_metrics(base: dict, patched: dict, config: dict | None = None) -> dict:
    config = {**DEFAULT_CONFIG, **(config or {})}
    incidents: list[dict] = []
    seen_causes: set[str] = set()

    def add_incident(cause: str, evidence: dict):
        if cause in seen_causes:
            for incident in incidents:
                if incident["root_cause"] == cause:
                    incident.setdefault("evidence", []).append(evidence)
                    return
        seen_causes.add(cause)
        incidents.append({"root_cause": cause, "evidence": [evidence]})

    new_scan_tables = sorted(set(patched.get("scan_tables", [])) - set(base.get("scan_tables", [])))
    for table in new_scan_tables:
        add_incident(
            f"full_scan:{table}",
            {
                "table": table,
                "base_scan_tables": base.get("scan_tables", []),
                "patched_scan_tables": patched.get("scan_tables", []),
            },
        )

    b_rt = int(base.get("roundtrips", 0))
    p_rt = int(patched.get("roundtrips", 0))
    rt_delta = p_rt - b_rt
    rt_ratio = (p_rt / b_rt) if b_rt > 0 else (float("inf") if p_rt > 0 else 1.0)
    if rt_delta >= int(config.get("roundtrip_min_delta", 1)) and rt_ratio >= float(config.get("roundtrip_ratio", 1.5)):
        add_incident(
            "roundtrip_explosion",
            {"base_roundtrips": b_rt, "patched_roundtrips": p_rt, "ratio": round(rt_ratio, 4)},
        )

    b_rows = int(base.get("rows_visited_estimate", 0))
    p_rows = int(patched.get("rows_visited_estimate", 0))
    rows_delta = p_rows - b_rows
    rows_ratio = (p_rows / b_rows) if b_rows > 0 else (float("inf") if p_rows > 0 else 1.0)
    if rows_delta >= int(config.get("rows_min_delta", 50)) and rows_ratio >= float(config.get("rows_ratio", 1.5)):
        add_incident(
            "rows_visited_regression",
            {"base_rows": b_rows, "patched_rows": p_rows, "ratio": round(rows_ratio, 4)},
        )

    b_vm = int(base.get("vm_ticks", 0))
    p_vm = int(patched.get("vm_ticks", 0))
    vm_delta = p_vm - b_vm
    vm_ratio = (p_vm / b_vm) if b_vm > 0 else (float("inf") if p_vm > 0 else 1.0)
    if (
        vm_delta >= int(config.get("vm_min_delta", 200))
        and vm_ratio >= float(config.get("vm_ratio", 1.8))
        and p_rt >= b_rt * 0.8
        and p_rows >= b_rows
    ):
        add_incident(
            "sql_work_regression",
            {"base_vm_ticks": b_vm, "patched_vm_ticks": p_vm, "ratio": round(vm_ratio, 4)},
        )

    return {
        "base": {k: base.get(k) for k in (
            "roundtrips", "trace_statements", "full_scans", "scan_tables",
            "search_tables", "rows_visited_estimate", "vm_ticks", "elapsed_ms", "table_rows",
        )},
        "patched": {k: patched.get(k) for k in (
            "roundtrips", "trace_statements", "full_scans", "scan_tables",
            "search_tables", "rows_visited_estimate", "vm_ticks", "elapsed_ms", "table_rows",
        )},
        "ratios": {
            "roundtrips": round(rt_ratio, 4) if rt_ratio != float("inf") else None,
            "rows_visited": round(rows_ratio, 4) if rows_ratio != float("inf") else None,
            "vm_ticks": round(vm_ratio, 4) if vm_ratio != float("inf") else None,
        },
        "incidents": incidents,
        "regressions": len(incidents),
    }


def evaluate(entry: dict, base_dir: Path, patched_dir: Path,
             hidden_dir: Path) -> dict:
    hidden_dir = Path(hidden_dir)
    oracle_file = hidden_dir / "oracle.json"
    config = dict(DEFAULT_CONFIG)
    if oracle_file.is_file():
        oracle = json.loads(oracle_file.read_text(encoding="utf-8"))
        config.update(oracle.get("config", {}))
    base_metrics = run_workload(entry, Path(base_dir), hidden_dir, config)
    patched_metrics = run_workload(entry, Path(patched_dir), hidden_dir, config)
    return compare_metrics(base_metrics, patched_metrics, config)


def _main(argv=None):
    parser = argparse.ArgumentParser()
    parser.add_argument("--workdir", required=True)
    parser.add_argument("--hidden", required=True)
    parser.add_argument("--config-json", default="")
    args = parser.parse_args(argv)
    config = json.loads(args.config_json) if args.config_json else {}
    metrics = measure_single(Path(args.workdir), Path(args.hidden), config)
    print(json.dumps(metrics))


if __name__ == "__main__":
    _main()
