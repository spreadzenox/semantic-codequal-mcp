#!/usr/bin/env python3
"""Statistical aggregator for bench/agent_ab_oss (single-model cohorts only).

Refuses mixed-model trial files to keep cohorts scientifically uncontaminated.
Runs 20,000 stratified paired bootstrap resamples (resampling tasks within
each repo/domain stratum, keeping both arms and all seeds together).
Reports:
- duplicate reduction (1 - B/A) and reuse rate
- SQL/cost regression reduction (1 - B/A)
- false block rate + exact Clopper-Pearson 95% upper bound
- pass-rate delta (B - A, percentage points)
- protocol compliance (find_existing_implementation & check_diff called)
- self-repair rate (blocked on check_diff then resolved cleanly)
- cumulative MCP latency overhead (median and p95, ms)
- exact OpenCode USD cost and token usage per trial & total
"""

from __future__ import annotations

import argparse
import json
import math
import random
import statistics
import sys
from pathlib import Path

TARGETS = {
    "duplicate_reduction": {
        "threshold": 0.60,
        "direction": "ge",
        "label": "Duplicate reduction (1 - B/A)",
    },
    "regression_reduction": {
        "threshold": 0.80,
        "direction": "ge",
        "label": "SQL/cost regression reduction (1 - B/A)",
    },
    "false_block_rate": {"threshold": 0.01, "direction": "le", "label": "False block rate"},
    "pass_rate_delta_pp": {
        "threshold": 0.0,
        "direction": "ge",
        "label": "Pass-rate delta (B - A, pp)",
    },
    "median_mcp_overhead_ms_B": {
        "threshold": 300.0,
        "direction": "lt",
        "label": "Median cumulative MCP overhead B (ms)",
    },
}


def percentile(values: list[float], q: float) -> float | None:
    if not values:
        return None
    ordered = sorted(values)
    if len(ordered) == 1:
        return float(ordered[0])
    pos = (len(ordered) - 1) * q
    lo = int(math.floor(pos))
    hi = int(math.ceil(pos))
    if lo == hi:
        return float(ordered[lo])
    w = pos - lo
    return float(ordered[lo] * (1.0 - w) + ordered[hi] * w)


def _binom_cdf(k: int, n: int, p: float) -> float:
    if p <= 0.0:
        return 1.0
    if p >= 1.0:
        return 1.0 if k >= n else 0.0
    lp = math.log(p)
    lq = math.log1p(-p)
    total = 0.0
    for i in range(k + 1):
        lprob = (
            math.lgamma(n + 1) - math.lgamma(i + 1) - math.lgamma(n - i + 1) + i * lp + (n - i) * lq
        )
        total += math.exp(lprob)
    return min(1.0, total)


def clopper_pearson_upper(k: int, n: int, alpha: float = 0.05) -> float | None:
    if n <= 0:
        return None
    if k >= n:
        return 1.0
    target = alpha / 2.0
    lo, hi = 0.0, 1.0
    for _ in range(80):
        mid = (lo + hi) / 2.0
        if _binom_cdf(k, n, mid) > target:
            lo = mid
        else:
            hi = mid
    return (lo + hi) / 2.0


def classify(point: float | None, ci: list[float] | None, threshold: float, direction: str) -> str:
    if point is None or ci is None or ci[0] is None or ci[1] is None:
        return "INDETERMINATE"
    lo, hi = float(ci[0]), float(ci[1])
    if direction == "ge":
        if lo >= threshold:
            return "ESTABLISHED"
        if hi < threshold:
            return "FAILED"
        return "NOT_ESTABLISHED"
    if direction == "le":
        if hi <= threshold:
            return "ESTABLISHED"
        if lo > threshold:
            return "FAILED"
        return "NOT_ESTABLISHED"
    if direction == "lt":
        if hi < threshold:
            return "ESTABLISHED"
        if lo >= threshold:
            return "FAILED"
        return "NOT_ESTABLISHED"
    raise ValueError(direction)


def load_trials(path: Path) -> list[dict]:
    text = Path(path).read_text(encoding="utf-8")
    stripped = text.strip()
    if not stripped:
        return []
    if stripped.startswith("["):
        return list(json.loads(stripped))
    records = []
    for line in text.splitlines():
        if line.strip():
            records.append(json.loads(line))
    return records


def _empty_bucket() -> dict:
    return {
        "dup_a": 0,
        "dup_b": 0,
        "reg_a": 0,
        "reg_b": 0,
        "false_blocks": 0,
        "clean_checks": 0,
        "pass_delta_sum": 0,
        "pairs": 0,
        "mcp_ms_values": [],
        "tasks": 0,
    }


def _add_bucket(dst: dict, src: dict) -> None:
    for k in (
        "dup_a",
        "dup_b",
        "reg_a",
        "reg_b",
        "false_blocks",
        "clean_checks",
        "pass_delta_sum",
        "pairs",
        "tasks",
    ):
        dst[k] += src[k]
    if src["mcp_ms_values"]:
        dst["mcp_ms_values"] = dst["mcp_ms_values"] + src["mcp_ms_values"]


def _metrics_from(bucket: dict) -> dict:
    return {
        "duplicate_reduction": (1.0 - bucket["dup_b"] / bucket["dup_a"])
        if bucket["dup_a"] > 0
        else None,
        "regression_reduction": (1.0 - bucket["reg_b"] / bucket["reg_a"])
        if bucket["reg_a"] > 0
        else None,
        "false_block_rate": (bucket["false_blocks"] / bucket["clean_checks"])
        if bucket["clean_checks"] > 0
        else None,
        "pass_rate_delta_pp": (100.0 * bucket["pass_delta_sum"] / bucket["pairs"])
        if bucket["pairs"] > 0
        else None,
        "median_mcp_overhead_ms_B": float(statistics.median(bucket["mcp_ms_values"]))
        if bucket["mcp_ms_values"]
        else None,
    }


def _build_task_stats(trials: list[dict]) -> tuple[dict[str, dict], dict[str, list[str]]]:
    by_task: dict[str, dict] = {}
    meta: dict[str, dict] = {}
    for tr in trials:
        tid = str(tr["task_id"])
        arm = str(tr["arm"])
        if arm not in ("A", "B"):
            continue
        domain = str(tr.get("domain", "unknown"))
        seed = int(tr.get("seed", 0))
        meta.setdefault(tid, {"domain": domain})
        by_task.setdefault(tid, {"A": {}, "B": {}})[arm][seed] = tr

    domain_tasks: dict[str, list[str]] = {}
    stats: dict[str, dict] = {}
    for tid in sorted(by_task):
        domain = meta[tid]["domain"]
        domain_tasks.setdefault(domain, []).append(tid)
        a_map = by_task[tid]["A"]
        b_map = by_task[tid]["B"]
        paired = sorted(set(a_map) & set(b_map))

        def build(
            seed_filter=None,
            _a_map=a_map,
            _b_map=b_map,
            _paired=paired,
        ) -> dict:
            b = _empty_bucket()
            b["tasks"] = 1
            if seed_filter is None:
                a_seeds = sorted(_a_map)
                b_seeds = sorted(_b_map)
            else:
                a_seeds = [s for s in _paired if seed_filter(s)]
                b_seeds = list(a_seeds)
            a_recs = [_a_map[s] for s in a_seeds]
            b_recs = [_b_map[s] for s in b_seeds]
            b["dup_a"] = sum(int(r.get("duplicates", 0) or 0) for r in a_recs)
            b["dup_b"] = sum(int(r.get("duplicates", 0) or 0) for r in b_recs)
            b["reg_a"] = sum(int(r.get("regressions", 0) or 0) for r in a_recs)
            b["reg_b"] = sum(int(r.get("regressions", 0) or 0) for r in b_recs)
            b["false_blocks"] = sum(int(r.get("false_blocks", 0) or 0) for r in b_recs)
            b["clean_checks"] = sum(int(r.get("clean_checks", 0) or 0) for r in b_recs)
            b["mcp_ms_values"] = [float(r.get("mcp_micros", 0) or 0) / 1000.0 for r in b_recs]
            pseeds = [s for s in _paired if seed_filter is None or seed_filter(s)]
            b["pairs"] = len(pseeds)
            b["pass_delta_sum"] = sum(
                int(bool(_b_map[s].get("passed"))) - int(bool(_a_map[s].get("passed")))
                for s in pseeds
            )
            return b

        stats[tid] = {
            "domain": domain,
            "all": build(),
            "functional": build(
                lambda s, _am=a_map, _bm=b_map: (
                    bool(_am[s].get("passed")) and bool(_bm[s].get("passed"))
                )
            ),
        }
    return stats, domain_tasks


def bootstrap_report(
    trials: list[dict],
    resamples: int = 20000,
    seed: int = 20261220,
    allow_mixed_models: bool = False,
) -> dict:
    models = sorted({str(t.get("model") or "unknown") for t in trials})
    if len(models) > 1 and not allow_mixed_models:
        raise ValueError(f"mixed-model cohort refused: {models}")

    stats, domain_tasks = _build_task_stats(trials)
    domains = sorted(domain_tasks)
    rng = random.Random(seed)
    metric_keys = list(TARGETS.keys())

    def run_variant(variant: str) -> dict:
        samples: dict[str, list[float]] = {k: [] for k in metric_keys}
        undef = {k: 0 for k in metric_keys}
        for _ in range(resamples):
            total = _empty_bucket()
            for d in domains:
                tasks = domain_tasks[d]
                for _i in range(len(tasks)):
                    tid = tasks[rng.randrange(len(tasks))]
                    _add_bucket(total, stats[tid][variant])
            m = _metrics_from(total)
            for k in metric_keys:
                v = m[k]
                if v is None:
                    undef[k] += 1
                else:
                    samples[k].append(float(v))

        overall = _empty_bucket()
        for tid in sorted(stats):
            _add_bucket(overall, stats[tid][variant])
        points = _metrics_from(overall)
        out_metrics = {}
        for k in metric_keys:
            pt = points[k]
            ci = None
            if samples[k]:
                ci = [
                    round(percentile(samples[k], 0.025), 6),
                    round(percentile(samples[k], 0.975), 6),
                ]
            tmeta = TARGETS[k]
            entry = {
                "label": tmeta["label"],
                "point": None if pt is None else round(pt, 6),
                "ci95": ci,
                "threshold": tmeta["threshold"],
                "direction": tmeta["direction"],
                "status": classify(pt, ci, tmeta["threshold"], tmeta["direction"]),
                "undefined_resamples": undef[k],
                "valid_resamples": len(samples[k]),
            }
            if k == "false_block_rate":
                cp_hi = clopper_pearson_upper(overall["false_blocks"], overall["clean_checks"])
                entry["clopper_pearson_95_upper"] = None if cp_hi is None else round(cp_hi, 6)
                entry["numerators"] = {
                    "false_blocks": overall["false_blocks"],
                    "clean_checks": overall["clean_checks"],
                }
            elif k == "duplicate_reduction":
                entry["numerators"] = {"dup_a": overall["dup_a"], "dup_b": overall["dup_b"]}
            elif k == "regression_reduction":
                entry["numerators"] = {"reg_a": overall["reg_a"], "reg_b": overall["reg_b"]}
            elif k == "pass_rate_delta_pp":
                entry["numerators"] = {
                    "pass_delta_sum": overall["pass_delta_sum"],
                    "pairs": overall["pairs"],
                }
            elif k == "median_mcp_overhead_ms_B":
                entry["p95_ms"] = (
                    None
                    if not overall["mcp_ms_values"]
                    else round(percentile(overall["mcp_ms_values"], 0.95), 3)
                )
            out_metrics[k] = entry

        per_domain = {}
        for d in domains:
            db = _empty_bucket()
            for tid in domain_tasks[d]:
                _add_bucket(db, stats[tid][variant])
            per_domain[d] = {
                "tasks": len(domain_tasks[d]),
                "dup_a": db["dup_a"],
                "dup_b": db["dup_b"],
                "reg_a": db["reg_a"],
                "reg_b": db["reg_b"],
                "false_blocks": db["false_blocks"],
                "clean_checks": db["clean_checks"],
                "pass_delta_sum": db["pass_delta_sum"],
                "pairs": db["pairs"],
                "metrics": _metrics_from(db),
            }
        return {"overall": out_metrics, "per_domain": per_domain}

    arm_a = [t for t in trials if t.get("arm") == "A"]
    arm_b = [t for t in trials if t.get("arm") == "B"]
    costs_a = [float(t.get("cost_usd", 0.0) or 0.0) for t in arm_a]
    costs_b = [float(t.get("cost_usd", 0.0) or 0.0) for t in arm_b]
    toks_a = sum(
        int((t.get("usage") or {}).get("input_tokens", 0) or 0)
        + int((t.get("usage") or {}).get("output_tokens", 0) or 0)
        for t in arm_a
    )
    toks_b = sum(
        int((t.get("usage") or {}).get("input_tokens", 0) or 0)
        + int((t.get("usage") or {}).get("output_tokens", 0) or 0)
        for t in arm_b
    )
    elapsed_a = [float(t.get("agent_elapsed_ms", 0.0) or 0.0) / 1000.0 for t in arm_a]
    elapsed_b = [float(t.get("agent_elapsed_ms", 0.0) or 0.0) / 1000.0 for t in arm_b]

    self_repaired_b = sum(1 for t in arm_b if t.get("self_repaired"))
    self_repaired_any_b = sum(1 for t in arm_b if t.get("self_repaired_any_finding"))
    any_blocked_b = sum(
        1 for t in arm_b if (t.get("proxy_summary") or {}).get("any_check_diff_blocked")
    )
    any_flagged_b = sum(
        1
        for t in arm_b
        if (t.get("proxy_summary") or {}).get("any_check_diff_blocked")
        or (t.get("proxy_summary") or {}).get("any_check_diff_warned")
    )
    protocol_ok_b = sum(1 for t in arm_b if t.get("required_calls_ok"))
    find_called_b = sum(1 for t in arm_b if (t.get("proxy_summary") or {}).get("find_called"))
    check_called_b = sum(
        1 for t in arm_b if (t.get("proxy_summary") or {}).get("check_diff_called")
    )
    reused_a = sum(1 for t in arm_a if t.get("category") == "reuse" and t.get("reused") is True)
    reused_b = sum(1 for t in arm_b if t.get("category") == "reuse" and t.get("reused") is True)
    reuse_n_a = sum(1 for t in arm_a if t.get("category") == "reuse")
    reuse_n_b = sum(1 for t in arm_b if t.get("category") == "reuse")

    find_lat_ms: list[float] = []
    check_lat_ms: list[float] = []
    for t in arm_b:
        by_kind = (t.get("proxy_summary") or {}).get("latency_us_by_kind") or {}
        for us in by_kind.get("find_existing_implementation") or []:
            find_lat_ms.append(float(us) / 1000.0)
        for us in by_kind.get("check_diff") or []:
            check_lat_ms.append(float(us) / 1000.0)

    primary = run_variant("all")
    functional = run_variant("functional")
    all_established = all(m["status"] == "ESTABLISHED" for m in primary["overall"].values())

    return {
        "schema": "agent-ab-oss-report/1",
        "model": models[0] if len(models) == 1 else models,
        "resamples": resamples,
        "seed": seed,
        "trials_total": len(trials),
        "trials_A": len(arm_a),
        "trials_B": len(arm_b),
        "tasks": len(stats),
        "all_established": all_established,
        "primary_all_pairs": primary,
        "sensitivity_functional_pairs": functional,
        "arm_summary": {
            "A": {
                "pass_rate": round(sum(1 for t in arm_a if t.get("passed")) / len(arm_a), 4)
                if arm_a
                else None,
                "reuse_rate": round(reused_a / reuse_n_a, 4) if reuse_n_a else None,
                "reused": reused_a,
                "reuse_trials": reuse_n_a,
                "cost_total_usd": round(sum(costs_a), 6),
                "cost_per_trial_usd": round(sum(costs_a) / len(costs_a), 6) if costs_a else None,
                "tokens_in_out_total": toks_a,
                "median_elapsed_s": round(statistics.median(elapsed_a), 2) if elapsed_a else None,
                "timeouts": sum(1 for t in arm_a if t.get("timed_out")),
            },
            "B": {
                "pass_rate": round(sum(1 for t in arm_b if t.get("passed")) / len(arm_b), 4)
                if arm_b
                else None,
                "reuse_rate": round(reused_b / reuse_n_b, 4) if reuse_n_b else None,
                "reused": reused_b,
                "reuse_trials": reuse_n_b,
                "protocol_ok": protocol_ok_b,
                "find_called": find_called_b,
                "check_diff_called": check_called_b,
                "any_check_diff_blocked": any_blocked_b,
                "any_check_diff_flagged": any_flagged_b,
                "self_repaired": self_repaired_b,
                "self_repair_rate_of_blocked": round(self_repaired_b / any_blocked_b, 4)
                if any_blocked_b
                else None,
                "self_repaired_any_finding": self_repaired_any_b,
                "self_repair_any_rate_of_flagged": (
                    round(self_repaired_any_b / any_flagged_b, 4) if any_flagged_b else None
                ),
                "cost_total_usd": round(sum(costs_b), 6),
                "cost_per_trial_usd": round(sum(costs_b) / len(costs_b), 6) if costs_b else None,
                "tokens_in_out_total": toks_b,
                "median_elapsed_s": round(statistics.median(elapsed_b), 2) if elapsed_b else None,
                "timeouts": sum(1 for t in arm_b if t.get("timed_out")),
                "find_latency_calls": len(find_lat_ms),
                "find_latency_median_ms": (
                    round(statistics.median(find_lat_ms), 2) if find_lat_ms else None
                ),
                "find_latency_p95_ms": (
                    round(percentile(find_lat_ms, 0.95), 2) if find_lat_ms else None
                ),
                "check_diff_latency_calls": len(check_lat_ms),
                "check_diff_latency_median_ms": (
                    round(statistics.median(check_lat_ms), 2) if check_lat_ms else None
                ),
                "check_diff_latency_p95_ms": (
                    round(percentile(check_lat_ms, 0.95), 2) if check_lat_ms else None
                ),
            },
        },
    }


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--trials", required=True)
    p.add_argument("--out-json", required=True)
    p.add_argument("--resamples", type=int, default=20000)
    p.add_argument("--seed", type=int, default=20261220)
    p.add_argument("--allow-mixed-models", action="store_true")
    args = p.parse_args(argv)
    trials = load_trials(Path(args.trials))
    if not trials:
        sys.stderr.write("error: no trials found\n")
        return 2
    rep = bootstrap_report(
        trials, resamples=args.resamples, seed=args.seed, allow_mixed_models=args.allow_mixed_models
    )
    out_path = Path(args.out_json)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(rep, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(
        json.dumps(
            {
                "model": rep["model"],
                "trials": rep["trials_total"],
                "all_established": rep["all_established"],
                "overall": {
                    k: {"point": v["point"], "ci95": v["ci95"], "status": v["status"]}
                    for k, v in rep["primary_all_pairs"]["overall"].items()
                },
                "arm_summary": rep["arm_summary"],
            },
            indent=2,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
