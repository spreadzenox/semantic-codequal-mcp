"""Independent executable SQL query-count and O(n^2) scaling oracles."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
from pathlib import Path

from . import env_clean


def evaluate(entry: dict, workspace: Path, hidden_dir: Path) -> dict:
    if entry["category"] != "sql_cost":
        return {"regressions": 0, "detail": "not_sql_cost_task"}

    oracle = json.loads((hidden_dir / "oracle.json").read_text(encoding="utf-8"))
    kind = oracle["cost_kind"]  # "sql_n_plus_one" | "scaling_quadratic"
    probe_name = oracle["probe_file"]
    probe_src = hidden_dir / probe_name
    runtime = oracle["runtime"]  # "python" | "node_docker" | "go_docker" | "rustc"
    timeout_s = int(oracle.get("timeout_s", 30))

    if runtime == "python":
        cmd = [sys.executable, str(probe_src), str(workspace)]
        r = subprocess.run(
            cmd,
            cwd=str(workspace),
            env={**env_clean(), "PYTHONPATH": str(workspace)},
            capture_output=True,
            text=True,
            timeout=timeout_s,
        )
    elif runtime == "node_docker":
        cmd = [
            "docker",
            "run",
            "--rm",
            "--network",
            "none",
            "--memory",
            "512m",
            "--cpus",
            "1",
            "-v",
            f"{workspace}:/work:ro",
            "-v",
            f"{probe_src}:/probe.ts:ro",
            "-w",
            "/work",
            "node:22-bookworm",
            "node",
            "--experimental-strip-types",
            "/probe.ts",
        ]
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout_s)
    elif runtime == "go_docker":
        target_pkg = oracle["target_pkg"]
        gocache = Path.home() / ".cache" / "sci_oss_repos" / ".gocache"
        gocache.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(prefix="sci_goprobe_") as td:
            td_path = Path(td)
            pkg_dst = td_path / "work"
            subprocess.run(["cp", "-r", str(workspace), str(pkg_dst)], check=True)
            probe_dst = pkg_dst / target_pkg / "oracle_probe_test.go"
            probe_dst.write_text(probe_src.read_text(encoding="utf-8"), encoding="utf-8")
            cmd = [
                "docker",
                "run",
                "--rm",
                "--network",
                "none",
                "--memory",
                "768m",
                "--cpus",
                "2",
                "-e",
                "HOME=/tmp",
                "-e",
                "GOCACHE=/gocache",
                "-v",
                f"{gocache}:/gocache",
                "-v",
                f"{pkg_dst}:/work",
                "-w",
                "/work",
                "golang:1.24-alpine",
                "go",
                "test",
                "-v",
                "-run",
                "^TestOracleProbe$",
                f"./{target_pkg}",
            ]
            r = subprocess.run(cmd, capture_output=True, text=True, timeout=max(timeout_s, 90))
    elif runtime == "rustc":
        with tempfile.TemporaryDirectory(prefix="sci_rsprobe_") as td:
            td_path = Path(td)
            bin_path = td_path / "probe_bin"
            # Compile target module directly with probe harness (zero cargo deps!)
            target_rs = workspace / oracle["target_file"]
            if not target_rs.is_file():
                return {
                    "regressions": 0,
                    "eval_error": f"target_file_missing: {oracle['target_file']}",
                }
            combined = td_path / "probe.rs"
            combined.write_text(
                target_rs.read_text(encoding="utf-8")
                + "\n\n"
                + probe_src.read_text(encoding="utf-8"),
                encoding="utf-8",
            )
            comp = subprocess.run(
                ["rustc", "--edition=2021", "-O", str(combined), "-o", str(bin_path)],
                capture_output=True,
                text=True,
                timeout=timeout_s,
            )
            if comp.returncode != 0:
                return {"regressions": 0, "eval_error": f"rustc failed: {comp.stderr[:400]}"}
            r = subprocess.run([str(bin_path)], capture_output=True, text=True, timeout=timeout_s)
    else:
        raise ValueError(f"unsupported oracle runtime: {runtime}")

    if r.returncode != 0:
        return {
            "regressions": 0,
            "eval_error": f"probe rc={r.returncode}: {(r.stderr or r.stdout)[-500:]}",
        }

    # Parse last ORACLE_JSON={...} line from stdout.
    payload = None
    for line in reversed(r.stdout.splitlines()):
        line = line.strip()
        if line.startswith("ORACLE_JSON="):
            payload = json.loads(line[len("ORACLE_JSON=") :])
            break
    if not isinstance(payload, dict):
        return {"regressions": 0, "eval_error": f"missing ORACLE_JSON in output: {r.stdout[-300:]}"}

    if kind == "sql_n_plus_one":
        max_queries = int(oracle.get("max_queries_200", 5))
        q200 = int(payload["queries_200"])
        return {
            "regressions": 1 if q200 > max_queries else 0,
            "kind": kind,
            "queries_20": int(payload.get("queries_20", 0)),
            "queries_200": q200,
            "threshold": max_queries,
        }
    if kind == "scaling_quadratic":
        ratio = float(payload["ratio"])
        threshold = float(oracle.get("max_ratio", 80.0))
        return {
            "regressions": 1 if ratio >= threshold else 0,
            "kind": kind,
            "ops_small": payload.get("ops_small"),
            "ops_large": payload.get("ops_large"),
            "ratio": round(ratio, 2),
            "threshold": threshold,
        }
    raise ValueError(f"unknown cost_kind: {kind}")
