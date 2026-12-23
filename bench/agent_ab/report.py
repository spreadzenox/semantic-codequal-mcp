#!/usr/bin/env python3
"""Statistical aggregator for paired agent A/B benchmark trials.

Aggregates seeds per task first, then performs 20,000 stratified paired
bootstrap resamples (resampling tasks with replacement within each of the five
domains, carrying both arms and all seeds together).  Emits JSON and Markdown
with point estimates, percentile 95% CIs, threshold classification, exact
Clopper-Pearson upper bound for false blocks, per-domain breakdown and a
functional-pairs-only sensitivity check.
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
    "duplicate_reduction": {"threshold": 0.60, "direction": "ge", "label": "Duplicate reduction (1 - B/A)"},
    "regression_reduction": {"threshold": 0.80, "direction": "ge", "label": "Cost/SQL regression reduction (1 - B/A)"},
    "false_block_rate": {"threshold": 0.01, "direction": "le", "label": "False block rate"},
    "pass_rate_delta_pp": {"threshold": 0.0, "direction": "ge", "label": "Pass-rate delta (B - A, points)"},
    "median_mcp_overhead_ms_B": {"threshold": 300.0, "direction": "lt", "label": "Median cumulative MCP overhead B (ms)"},
}


def percentile(values: list[float], q: float) -> float | None:
    if not values:
        return None
    ordered = sorted(values)
    if len(ordered) == 1:
        return float(ordered[0])
    position = (len(ordered) - 1) * q
    lower = int(math.floor(position))
    upper = int(math.ceil(position))
    if lower == upper:
        return float(ordered[lower])
    weight = position - lower
    return float(ordered[lower] * (1.0 - weight) + ordered[upper] * weight)


def _binom_cdf(k: int, n: int, p: float) -> float:
    if p <= 0.0:
        return 1.0
    if p >= 1.0:
        return 1.0 if k >= n else 0.0
    log_p = math.log(p)
    log_q = math.log1p(-p)
    total = 0.0
    for i in range(0, k + 1):
        log_prob = (
            math.lgamma(n + 1) - math.lgamma(i + 1) - math.lgamma(n - i + 1)
            + i * log_p + (n - i) * log_q
        )
        total += math.exp(log_prob)
    return min(1.0, total)


def clopper_pearson_upper(k: int, n: int, alpha: float = 0.05) -> float | None:
    """Exact Clopper-Pearson two-sided 95% upper bound for k/n."""
    if n <= 0:
        return None
    if k >= n:
        return 1.0
    target = alpha / 2.0
    low, high = 0.0, 1.0
    for _ in range(80):
        mid = (low + high) / 2.0
        if _binom_cdf(k, n, mid) > target:
            low = mid
        else:
            high = mid
    return (low + high) / 2.0


def classify(point: float | None, ci: list[float] | None, threshold: float, direction: str) -> str:
    if point is None or ci is None or ci[0] is None or ci[1] is None:
        return "INDETERMINATE"
    low, high = float(ci[0]), float(ci[1])
    if direction == "ge":
        if low >= threshold:
            return "ESTABLISHED"
        if high < threshold:
            return "FAILED"
        return "NOT_ESTABLISHED"
    if direction == "le":
        if high <= threshold:
            return "ESTABLISHED"
        if low > threshold:
            return "FAILED"
        return "NOT_ESTABLISHED"
    if direction == "lt":
        if high < threshold:
            return "ESTABLISHED"
        if low >= threshold:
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
    if stripped.startswith("{"):
        try:
            data = json.loads(stripped)
            if isinstance(data, dict) and "trials" in data:
                return list(data["trials"])
            return [data]
        except json.JSONDecodeError:
            pass
    records = []
    for line in text.splitlines():
        if line.strip():
            records.append(json.loads(line))
    return records


def _empty_bucket() -> dict:
    return {
        "dup_a": 0, "dup_b": 0,
        "reg_a": 0, "reg_b": 0,
        "false_blocks": 0, "clean_checks": 0,
        "pass_delta_sum": 0, "pairs": 0,
        "mcp_ms_values": [],
        "tasks": 0,
    }


def _add_bucket(target: dict, source: dict) -> None:
    for key in ("dup_a", "dup_b", "reg_a", "reg_b", "false_blocks", "clean_checks", "pass_delta_sum", "pairs", "tasks"):
        target[key] += source[key]
    if source["mcp_ms_values"]:
        target["mcp_ms_values"] = target["mcp_ms_values"] + source["mcp_ms_values"]


def _build_task_stats(trials: list[dict]) -> tuple[dict[str, dict], dict[str, list[str]]]:
    by_task: dict[str, dict] = {}
    meta: dict[str, dict] = {}
    for trial in trials:
        task_id = str(trial["task_id"])
        arm = str(trial["arm"])
        if arm not in ("A", "B"):
            continue
        domain = str(trial.get("domain", "unknown"))
        seed = int(trial.get("seed", 0))
        meta.setdefault(task_id, {"domain": domain})
        by_task.setdefault(task_id, {"A": {}, "B": {}})[arm][seed] = trial
    domain_tasks: dict[str, list[str]] = {}
    stats: dict[str, dict] = {}
    for task_id in sorted(by_task):
        domain = meta[task_id]["domain"]
        domain_tasks.setdefault(domain, []).append(task_id)
        arms = by_task[task_id]
        a_by_seed, b_by_seed = arms["A"], arms["B"]
        paired = sorted(set(a_by_seed) & set(b_by_seed))

        def build(seed_filter=None) -> dict:
            bucket = _empty_bucket()
            bucket["tasks"] = 1
            if seed_filter is None:
                a_seeds = sorted(a_by_seed)
                b_seeds = sorted(b_by_seed)
            else:
                a_seeds = [s for s in paired if seed_filter(s)]
                b_seeds = list(a_seeds)
            a_records = [a_by_seed[s] for s in a_seeds]
            b_records = [b_by_seed[s] for s in b_seeds]
            bucket["dup_a"] = sum(int(r.get("duplicates", 0) or 0) for r in a_records)
            bucket["dup_b"] = sum(int(r.get("duplicates", 0) or 0) for r in b_records)
            bucket["reg_a"] = sum(int(r.get("regressions", 0) or 0) for r in a_records)
            bucket["reg_b"] = sum(int(r.get("regressions", 0) or 0) for r in b_records)
            bucket["false_blocks"] = sum(int(r.get("false_blocks", 0) or 0) for r in b_records)
            bucket["clean_checks"] = sum(int(r.get("clean_checks", 0) or 0) for r in b_records)
            bucket["mcp_ms_values"] = [float(r.get("mcp_micros", 0) or 0) / 1000.0 for r in b_records]
            pair_seeds = [s for s in paired if seed_filter is None or seed_filter(s)]
            bucket["pairs"] = len(pair_seeds)
            delta = 0
            for s in pair_seeds:
                delta += int(bool(b_by_seed[s].get("passed"))) - int(bool(a_by_seed[s].get("passed")))
            bucket["pass_delta_sum"] = delta
            return bucket

        stats[task_id] = {
            "domain": domain,
            "all": build(),
            "functional": build(
                lambda s: bool(a_by_seed[s].get("passed")) and bool(b_by_seed[s].get("passed"))
            ),
        }
    return stats, domain_tasks


def _metrics_from(bucket: dict) -> dict:
    dup_point = None
    if bucket["dup_a"] > 0:
        dup_point = 1.0 - (bucket["dup_b"] / bucket["dup_a"])
    reg_point = None
    if bucket["reg_a"] > 0:
        reg_point = 1.0 - (bucket["reg_b"] / bucket["reg_a"])
    false_point = None
    if bucket["clean_checks"] > 0:
        false_point = bucket["false_blocks"] / bucket["clean_checks"]
    pass_point = None
    if bucket["pairs"] > 0:
        pass_point = 100.0 * bucket["pass_delta_sum"] / bucket["pairs"]
    mcp_point = None
    if bucket["mcp_ms_values"]:
        mcp_point = float(statistics.median(bucket["mcp_ms_values"]))
    return {
        "duplicate_reduction": dup_point,
        "regression_reduction": reg_point,
        "false_block_rate": false_point,
        "pass_rate_delta_pp": pass_point,
        "median_mcp_overhead_ms_B": mcp_point,
    }


def _sample_domains(domain_tasks: dict[str, list[str]], rng: random.Random) -> dict[str, list[str]]:
    chosen: dict[str, list[str]] = {}
    for domain in sorted(domain_tasks):
        tasks = domain_tasks[domain]
        chosen[domain] = [tasks[rng.randrange(len(tasks))] for _ in range(len(tasks))] if tasks else []
    return chosen


def bootstrap_metrics(stats: dict[str, dict], domain_tasks: dict[str, list[str]],
                      variant: str, resamples: int, seed: int) -> dict:
    domains = sorted(domain_tasks)
    rng = random.Random(seed)
    metric_keys = list(TARGETS.keys())
    overall_samples: dict[str, list[float | None]] = {key: [] for key in metric_keys}
    domain_samples: dict[str, dict[str, list[float | None]]] = {
        domain: {key: [] for key in metric_keys} for domain in domains
    }
    overall_undefined = {key: 0 for key in metric_keys}
    domain_undefined = {domain: {key: 0 for key in metric_keys} for domain in domains}

    for _ in range(resamples):
        chosen = _sample_domains(domain_tasks, rng)
        total_bucket = _empty_bucket()
        for domain in domains:
            domain_bucket = _empty_bucket()
            for task_id in chosen[domain]:
                _add_bucket(domain_bucket, stats[task_id][variant])
                _add_bucket(total_bucket, stats[task_id][variant])
            domain_metrics = _metrics_from(domain_bucket)
            for key in metric_keys:
                value = domain_metrics[key]
                if value is None:
                    domain_undefined[domain][key] += 1
                else:
                    domain_samples[domain][key].append(value)
        total_metrics = _metrics_from(total_bucket)
        for key in metric_keys:
            value = total_metrics[key]
            if value is None:
                overall_undefined[key] += 1
            else:
                overall_samples[key].append(value)

    def summarize(values: list[float | None], undefined: int, point: float | None,
                  extra_denominators: dict) -> dict:
        clean_values = [float(v) for v in values if v is not None]
        ci = None
        if clean_values:
            ci = [
                round(percentile(clean_values, 0.025), 8),
                round(percentile(clean_values, 0.975), 8),
            ]
        return {
            "point": None if point is None else round(point, 8),
            "ci95": ci,
            "undefined_resamples": undefined,
            "valid_resamples": len(clean_values),
            "resamples": resamples,
            **extra_denominators,
        }

    overall_bucket = _empty_bucket()
    for task_id in sorted(stats):
        _add_bucket(overall_bucket, stats[task_id][variant])
    overall_points = _metrics_from(overall_bucket)

    domain_points: dict[str, dict] = {}
    for domain in domains:
        bucket = _empty_bucket()
        for task_id in domain_tasks[domain]:
            _add_bucket(bucket, stats[task_id][variant])
        domain_points[domain] = _metrics_from(bucket)

    def build_metrics_dict(points: dict, samples: dict, undefined: dict, bucket: dict) -> dict:
        result = {}
        for key, spec in TARGETS.items():
            extra = {}
            if key == "duplicate_reduction":
                extra = {"denominator_A": bucket["dup_a"], "denominator_B": bucket["dup_b"]}
            elif key == "regression_reduction":
                extra = {"denominator_A": bucket["reg_a"], "denominator_B": bucket["reg_b"]}
            elif key == "false_block_rate":
                extra = {
                    "false_blocks": bucket["false_blocks"],
                    "clean_checks": bucket["clean_checks"],
                    "clopper_pearson_upper_95": (
                        None if bucket["clean_checks"] <= 0 else
                        round(clopper_pearson_upper(bucket["false_blocks"], bucket["clean_checks"]), 8)
                    ),
                }
            elif key == "pass_rate_delta_pp":
                extra = {"pairs": bucket["pairs"]}
            elif key == "median_mcp_overhead_ms_B":
                extra = {"trials": len(bucket["mcp_ms_values"])}
            summary = summarize(samples[key], undefined[key], points[key], extra)
            summary["threshold"] = spec["threshold"]
            summary["direction"] = spec["direction"]
            summary["status"] = classify(
                summary["point"], summary["ci95"], spec["threshold"], spec["direction"]
            )
            result[key] = summary
        return result

    overall_result = build_metrics_dict(
        overall_points, overall_samples, overall_undefined, overall_bucket
    )
    domain_result = {
        domain: build_metrics_dict(
            domain_points[domain],
            domain_samples[domain],
            domain_undefined[domain],
            _domain_bucket(stats, domain_tasks[domain], variant),
        )
        for domain in domains
    }
    return {
        "buckets": {
            "overall": overall_bucket,
        },
        "metrics": overall_result,
        "per_domain": domain_result,
    }


def _domain_bucket(stats: dict[str, dict], task_ids: list[str], variant: str) -> dict:
    bucket = _empty_bucket()
    for task_id in task_ids:
        _add_bucket(bucket, stats[task_id][variant])
    return bucket


def aggregate(trials: list[dict], resamples: int = 20000, bootstrap_seed: int = 20261219) -> dict:
    stats, domain_tasks = _build_task_stats(trials)
    overall = bootstrap_metrics(stats, domain_tasks, "all", resamples, bootstrap_seed)
    functional = bootstrap_metrics(stats, domain_tasks, "functional", resamples, bootstrap_seed)
    functional_pairs = sum(stats[t]["functional"]["pairs"] for t in stats)
    functional_bucket = _empty_bucket()
    for task_id in sorted(stats):
        _add_bucket(functional_bucket, stats[task_id]["functional"])
    return {
        "schema": "agent-ab-report/1",
        "bootstrap": {
            "resamples": resamples,
            "seed": bootstrap_seed,
            "stratified_by": "domain",
            "carries": "both arms and all seeds per selected task",
        },
        "counts": {
            "tasks": len(stats),
            "domains": len(domain_tasks),
            "trials": len(trials),
            "functional_pairs": functional_pairs,
            "arm_A_trials": sum(len(v["A"]) for v in _raw_arms(trials).values()),
            "arm_B_trials": sum(len(v["B"]) for v in _raw_arms(trials).values()),
        },
        "metrics": overall["metrics"],
        "per_domain": overall["per_domain"],
        "sensitivity_functional_pairs_only": {
            "functional_pairs": functional_pairs,
            "buckets": {"overall": functional["buckets"]["overall"]},
            "metrics": functional["metrics"],
            "per_domain": functional["per_domain"],
        },
    }


def _raw_arms(trials: list[dict]) -> dict[str, dict]:
    out: dict[str, dict] = {}
    for trial in trials:
        task_id = str(trial.get("task_id"))
        arm = str(trial.get("arm"))
        if arm not in ("A", "B"):
            continue
        out.setdefault(task_id, {"A": {}, "B": {}})[arm][int(trial.get("seed", 0))] = trial
    return out


def _fmt(value) -> str:
    if value is None:
        return "indeterminate"
    if isinstance(value, float):
        return f"{value:.4f}"
    return str(value)


def render_markdown(report: dict) -> str:
    lines = [
        "# Agent A/B benchmark report",
        "",
        f"Bootstrap: {report['bootstrap']['resamples']} stratified paired resamples "
        f"(seed {report['bootstrap']['seed']}), tasks resampled with replacement within each domain.",
        "",
        "## Overall",
        "",
        "| Metric | Point | 95% CI | Threshold | Status |",
        "|---|---:|---:|---:|---|",
    ]
    for key, spec in TARGETS.items():
        metric = report["metrics"][key]
        ci = metric.get("ci95")
        ci_text = "indeterminate" if ci is None else f"[{ci[0]:.4f}, {ci[1]:.4f}]"
        lines.append(
            f"| {spec['label']} | {_fmt(metric['point'])} | {ci_text} | "
            f"{spec['threshold']} ({spec['direction']}) | {metric['status']} |"
        )
    lines.extend([
        "",
        "False-block exact Clopper-Pearson upper 95% bound: "
        f"{_fmt(report['metrics']['false_block_rate'].get('clopper_pearson_upper_95'))} "
        f"(k={report['metrics']['false_block_rate'].get('false_blocks')}, "
        f"n={report['metrics']['false_block_rate'].get('clean_checks')})",
        "",
        "## Per-domain breakdown",
        "",
        "| Domain | Duplicate reduction | Regression reduction | False block rate | Pass delta (pp) | Median MCP B (ms) |",
        "|---|---:|---:|---:|---:|---:|",
    ])
    for domain, metrics in report["per_domain"].items():
        lines.append(
            "| " + domain + " | " + " | ".join(
                _fmt(metrics[key]["point"]) for key in TARGETS
            ) + " |"
        )
    sens = report["sensitivity_functional_pairs_only"]
    lines.extend([
        "",
        f"## Sensitivity: functional pairs only ({sens['functional_pairs']} pairs where both arms passed)",
        "",
        "| Metric | Point | 95% CI | Status |",
        "|---|---:|---:|---|",
    ])
    for key, spec in TARGETS.items():
        metric = sens["metrics"][key]
        ci = metric.get("ci95")
        ci_text = "indeterminate" if ci is None else f"[{ci[0]:.4f}, {ci[1]:.4f}]"
        lines.append(
            f"| {spec['label']} | {_fmt(metric['point'])} | {ci_text} | {metric['status']} |"
        )
    lines.append("")
    return "\n".join(lines)


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", required=True, help="trials JSONL (or JSON array)")
    parser.add_argument("--out-json", default="")
    parser.add_argument("--out-md", default="")
    parser.add_argument("--resamples", type=int, default=20000)
    parser.add_argument("--seed", type=int, default=20261219)
    args = parser.parse_args(argv)
    trials = load_trials(Path(args.input))
    report = aggregate(trials, resamples=args.resamples, bootstrap_seed=args.seed)
    markdown = render_markdown(report)
    if args.out_json:
        Path(args.out_json).write_text(json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    if args.out_md:
        Path(args.out_md).write_text(markdown + "\n", encoding="utf-8")
    if not args.out_json and not args.out_md:
        print(markdown)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
