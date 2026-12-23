"""Controlled workload cost oracle.

Runs a task-specific workload on controlled input sizes on both the base and
patched repositories, then compares measured time/allocation metrics.  Flags
large multiplicative regressions or a confirmed increase in asymptotic
scaling.  Incidents are deduplicated by root cause.  No sci or ML decision is
used.
"""

from __future__ import annotations

import json
import math
import sys
from pathlib import Path

from . import compile_and_run_rust, parse_workload_json, run_in_workspace

DEFAULT_CONFIG = {
    "primary_metric": "elapsed_ms",
    "regression_ratio": 1.8,
    "superlinear_alpha_delta": 0.5,
    "superlinear_min_ratio": 1.25,
    "min_abs_delta": 0.02,
    "workload": "workload.py",
}


def _load_config(hidden_dir: Path) -> dict:
    oracle_file = Path(hidden_dir) / "oracle.json"
    if not oracle_file.is_file():
        return dict(DEFAULT_CONFIG)
    oracle = json.loads(oracle_file.read_text(encoding="utf-8"))
    config = dict(DEFAULT_CONFIG)
    config.update(oracle.get("config", {}))
    config["sizes"] = list(oracle.get("config", {}).get("sizes", oracle.get("sizes", [64, 256, 1024])))
    return config


def run_workload(entry: dict, workdir: Path, hidden_dir: Path, config: dict,
                 timeout: int = 180) -> dict:
    workdir = Path(workdir)
    hidden_dir = Path(hidden_dir)
    sizes = ",".join(str(int(n)) for n in config.get("sizes", [64, 256, 1024]))
    workload_name = config.get("workload", "workload.py")
    workload_path = hidden_dir / workload_name
    if not workload_path.is_file():
        raise FileNotFoundError(f"missing workload {workload_path}")
    domain = entry.get("domain")
    env = {"HIDDEN_SIZES": sizes}
    if domain in ("python", "sql"):
        env["PYTHONPATH"] = str(workdir)
        result = run_in_workspace(
            entry, workdir, [sys.executable, str(workload_path)] + config.get("args", []),
            env=env, timeout=timeout,
        )
    elif domain == "ts_js":
        result = run_in_workspace(
            entry, workdir, ["node", str(workload_path)] + config.get("args", []),
            env=env, timeout=timeout,
        )
    elif domain == "go":
        content = workload_path.read_text(encoding="utf-8")
        extra = {"tests/hidden_workload_test.go": content}
        result = run_in_workspace(
            entry, workdir,
            ["go", "test", "-run", "^TestHiddenWorkload$", "-count=1", "-v", "./tests"],
            extra_files=extra, env=env, timeout=timeout,
        )
    elif domain == "rust":
        result = compile_and_run_rust(
            workdir, workload_path, extra_args=config.get("args", []),
            env=env, timeout=timeout,
        )
    else:
        raise ValueError(f"unsupported cost domain: {domain!r}")
    if result["returncode"] != 0:
        raise RuntimeError(
            f"workload failed for {entry.get('id')} (rc={result['returncode']}):\n"
            f"stdout={result.get('stdout', '')[-1500:]}\nstderr={result.get('stderr', '')[-1500:]}"
        )
    payload = parse_workload_json(result.get("stdout", ""))
    return {
        "sizes": payload.get("sizes", []),
        "elapsed_ms": result.get("elapsed_ms", 0.0),
        "stdout_tail": result.get("stdout", "")[-500:],
    }


def _metric_map(workload_result: dict, metric: str) -> dict[int, float]:
    values: dict[int, float] = {}
    for entry in workload_result.get("sizes", []):
        n = int(entry["n"])
        metrics = entry.get("metrics", {})
        if metric not in metrics:
            raise ValueError(f"workload omitted metric {metric!r} for n={n}")
        values[n] = float(metrics[metric])
    return values


def compare_metrics(base_metrics: dict[int, float], patched_metrics: dict[int, float],
                    config: dict) -> dict:
    sizes = sorted(set(base_metrics) & set(patched_metrics))
    if len(sizes) < 2:
        raise ValueError("need at least two workload sizes")
    metric = config.get("primary_metric", "elapsed_ms")
    regression_ratio = float(config.get("regression_ratio", 1.8))
    alpha_delta_limit = float(config.get("superlinear_alpha_delta", 0.5))
    superlinear_min_ratio = float(config.get("superlinear_min_ratio", 1.25))
    min_abs_delta = float(config.get("min_abs_delta", 0.02))

    ratios: dict[str, float] = {}
    for n in sizes:
        b = base_metrics[n]
        p = patched_metrics[n]
        if b > 0:
            ratios[str(n)] = round(p / b, 6)
        else:
            ratios[str(n)] = 1.0 if p == 0 else float("inf")

    n_first, n_last = sizes[0], sizes[-1]
    b_first, b_last = base_metrics[n_first], base_metrics[n_last]
    p_first, p_last = patched_metrics[n_first], patched_metrics[n_last]

    def exponent(first: float, last: float) -> float | None:
        if first <= 0 or last <= 0 or n_first <= 0 or n_last <= n_first:
            return None
        return math.log(last / first) / math.log(n_last / n_first)

    alpha_base = exponent(b_first, b_last)
    alpha_patched = exponent(p_first, p_last)
    delta_last = p_last - b_last
    ratio_last = (p_last / b_last) if b_last > 0 else (float("inf") if p_last > 0 else 1.0)

    triggers: list[str] = []
    if delta_last >= min_abs_delta and ratio_last >= regression_ratio:
        triggers.append("large_multiplicative")
    if (
        alpha_base is not None
        and alpha_patched is not None
        and (alpha_patched - alpha_base) >= alpha_delta_limit
        and delta_last >= min_abs_delta
        and ratio_last >= superlinear_min_ratio
    ):
        triggers.append("asymptotic_superlinear")
    incidents = []
    if triggers:
        incidents.append({
            "root_cause": f"cost_regression:{metric}",
            "triggers": triggers,
            "ratio_at_largest": round(ratio_last, 5),
            "delta_at_largest": round(delta_last, 5),
            "alpha_base": None if alpha_base is None else round(alpha_base, 4),
            "alpha_patched": None if alpha_patched is None else round(alpha_patched, 4),
        })
    return {
        "metric": metric,
        "sizes": sizes,
        "base": {str(n): base_metrics[n] for n in sizes},
        "patched": {str(n): patched_metrics[n] for n in sizes},
        "ratios": ratios,
        "alpha_base": None if alpha_base is None else round(alpha_base, 4),
        "alpha_patched": None if alpha_patched is None else round(alpha_patched, 4),
        "incidents": incidents,
        "regressions": len(incidents),
    }


def evaluate(entry: dict, base_dir: Path, patched_dir: Path,
             hidden_dir: Path) -> dict:
    hidden_dir = Path(hidden_dir)
    config = _load_config(hidden_dir)
    base_run = run_workload(entry, Path(base_dir), hidden_dir, config)
    patched_run = run_workload(entry, Path(patched_dir), hidden_dir, config)
    metric = config.get("primary_metric", "elapsed_ms")
    base_metrics = _metric_map(base_run, metric)
    patched_metrics = _metric_map(patched_run, metric)
    comparison = compare_metrics(base_metrics, patched_metrics, config)
    comparison["workload_config"] = {
        "sizes": config.get("sizes"),
        "primary_metric": metric,
    }
    return comparison
