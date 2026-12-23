#!/usr/bin/env python3
"""Evaluate frozen V3-2 Bio-BLAST contrast outputs (E10 ablation).

The evaluator consumes standardized JSONL predictions for the `baseline`
profile and the five preregistered contrasts:
    two_hit, nul_inverse, weighted_seeds, maximal_repeats, combined

It reports Top-1 match rate, IoU>=0.70 precision/recall, Span-F1, p50/p95
latency, memory, saturation and truncation.  Paired component-level bootstrap
(10,000 resamples by default) recomputes Span-F1 ratios and 95% CIs.  Paired
component-level permutation tests supply p-values for the five contrasts; Holm
step-down at 5% (0.05 / (5 - i + 1), stopping at the first non-rejection) is
applied.  A contrast is kept only when all criteria hold: Holm-significant,
lower delta-CI > 0, precision non-degraded, and budgets met.

Usage:
  python3 ablate.py --predictions-dir reports/ --split test --out report.json
  python3 ablate.py --predictions reports/all.jsonl --split test

Predictions directory layout: one file per profile named
`<profile>.jsonl` or `<profile>.jsonl.gz`.  A single combined JSONL file must
carry a `profile` field on each record.  Prediction record schema:

  {"id": "blast-0000-pos-type1", "profile": "baseline",
   "match": true, "left": [120, 240], "right": [121, 241],
   "latency_ms": 1.25, "memory_bytes": 1048576,
   "saturated": false, "truncated": false, "timeout": false}

Prediction records for a multi-profile file need `profile`; per-profile files
may omit it.  Every record id in the evaluated split must be present exactly
once per profile.
"""
from __future__ import annotations

import argparse
import gzip
import hashlib
import json
import math
import random
import sys
from pathlib import Path
from typing import Any, Iterable

HERE = Path(__file__).resolve().parent
DEFAULT_MANIFEST = HERE / "manifest.jsonl.gz"
CONTRASTS = ("two_hit", "nul_inverse", "weighted_seeds", "maximal_repeats", "combined")
PROFILES = ("baseline",) + CONTRASTS
IOU_THRESHOLD = 0.70
DEFAULT_BOOTSTRAP = 10_000
DEFAULT_PERMUTATIONS = 2_000
DEFAULT_SEED = 20261219
DEFAULT_BUDGETS = {
    "p95_latency_ms": 100.0,
    "max_memory_bytes": 512 * 1024 * 1024,
    "max_saturation_rate": 0.01,
    "max_truncation_rate": 0.01,
    "max_timeout_rate": 0.0,
}
ALPHA = 0.05


# ---------------------------------------------------------------------------
# I/O helpers

def load_manifest(path: str | Path = DEFAULT_MANIFEST) -> list[dict]:
    path = Path(path)
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt", encoding="utf-8") as fh:
        return [json.loads(line) for line in fh if line.strip()]


def _read_jsonl(path: str | Path) -> list[dict]:
    path = Path(path)
    opener = gzip.open if path.suffix == ".gz" else open
    rows = []
    with opener(path, "rt", encoding="utf-8") as fh:
        for lineno, line in enumerate(fh, 1):
            if not line.strip():
                continue
            try:
                obj = json.loads(line)
            except json.JSONDecodeError as exc:
                raise ValueError(f"{path}:{lineno}: invalid JSON: {exc}") from exc
            if not isinstance(obj, dict):
                raise ValueError(f"{path}:{lineno}: expected JSON object")
            rows.append(obj)
    return rows


def load_predictions_file(path: str | Path, profile: str | None = None) -> dict[str, dict]:
    rows = _read_jsonl(path)
    out: dict[str, dict] = {}
    default_profile = profile
    if default_profile is None:
        stem = Path(path).name
        for suffix in (".jsonl.gz", ".jsonl"):
            if stem.endswith(suffix):
                stem = stem[: -len(suffix)]
                break
        if stem in PROFILES:
            default_profile = stem
    for idx, row in enumerate(rows, 1):
        rid = row.get("id")
        if not isinstance(rid, str) or not rid:
            raise ValueError(f"{path}: record {idx} missing string id")
        if rid in out:
            raise ValueError(f"{path}: duplicate id {rid}")
        out[rid] = row
    return out


def load_prediction_bundle(path: str | Path) -> dict[str, dict[str, dict]]:
    """Load a predictions directory or one combined/multi-profile JSONL file."""
    path = Path(path)
    bundle: dict[str, dict[str, dict]] = {}
    if path.is_dir():
        for profile in PROFILES:
            found = None
            for name in (f"{profile}.jsonl", f"{profile}.jsonl.gz"):
                candidate = path / name
                if candidate.exists():
                    found = candidate
                    break
            if found is None:
                raise ValueError(f"missing predictions for profile {profile!r} in {path}")
            preds = load_predictions_file(found, profile=profile)
            for rid, row in preds.items():
                row.setdefault("profile", profile)
            bundle[profile] = preds
        return bundle

    rows = _read_jsonl(path)
    stem = path.name
    for suffix in (".jsonl.gz", ".jsonl"):
        if stem.endswith(suffix):
            stem = stem[: -len(suffix)]
            break
    for idx, row in enumerate(rows, 1):
        profile = row.get("profile")
        if profile is None and stem in PROFILES:
            profile = stem
        if profile not in PROFILES:
            raise ValueError(f"{path}: record {idx} has invalid/missing profile {profile!r}")
        rid = row.get("id")
        if not isinstance(rid, str) or not rid:
            raise ValueError(f"{path}: record {idx} missing string id")
        bucket = bundle.setdefault(profile, {})
        if rid in bucket:
            raise ValueError(f"{path}: duplicate id {rid} for profile {profile}")
        bucket[rid] = row
    missing = [p for p in PROFILES if p not in bundle]
    if missing:
        raise ValueError(f"missing profiles in {path}: {missing}")
    return bundle


# ---------------------------------------------------------------------------
# Metrics and scoring

def iou(pred: Any, gold: Any) -> float:
    """IoU of two half-open byte intervals [lo, hi]."""
    if not _valid_span(pred) or not _valid_span(gold):
        return 0.0
    plo, phi = int(pred[0]), int(pred[1])
    glo, ghi = int(gold[0]), int(gold[1])
    inter = max(0, min(phi, ghi) - max(plo, glo))
    union = max(phi, ghi) - min(plo, glo)
    if union <= 0:
        return 1.0 if plo == glo and phi == ghi else 0.0
    return inter / union


def _valid_span(span: Any) -> bool:
    if not isinstance(span, (list, tuple)) or len(span) != 2:
        return False
    lo, hi = span
    if isinstance(lo, bool) or isinstance(hi, bool):
        return False
    if not isinstance(lo, int) or not isinstance(hi, int):
        return False
    return 0 <= lo <= hi


def exact_match(prediction: dict, gold_spans: Any, threshold: float = IOU_THRESHOLD) -> bool:
    """True iff prediction is a match and both spans have IoU >= threshold."""
    if not bool(prediction.get("match", False)):
        return False
    if not isinstance(gold_spans, (list, tuple)) or len(gold_spans) != 2:
        return False
    left = prediction.get("left")
    right = prediction.get("right")
    return (
        iou(left, gold_spans[0]) >= threshold
        and iou(right, gold_spans[1]) >= threshold
    )


def _percentile(values: list[float], q: float) -> float:
    if not values:
        return 0.0
    ordered = sorted(values)
    if len(ordered) == 1:
        return float(ordered[0])
    pos = (len(ordered) - 1) * q
    lo = int(math.floor(pos))
    hi = int(math.ceil(pos))
    if lo == hi:
        return float(ordered[lo])
    frac = pos - lo
    return float(ordered[lo] * (1.0 - frac) + ordered[hi] * frac)


def _span_f1(exact: float, pred_pos: float, gold_pos: float) -> float:
    denom = pred_pos + gold_pos
    return 2.0 * exact / denom if denom > 0 else 0.0


def score_predictions(preds: dict[str, dict], records: list[dict],
                      threshold: float = IOU_THRESHOLD) -> tuple[dict, dict]:
    """Score one profile; return (summary_metrics, per_component_counts)."""
    ids = {r["id"] for r in records}
    missing = sorted(ids - set(preds))
    if missing:
        raise ValueError(f"missing predictions for {len(missing)} records, e.g. {missing[:5]}")

    totals = {
        "n": 0, "gold_pos": 0, "pred_pos": 0, "exact": 0, "top1_correct": 0,
        "saturated": 0, "truncated": 0, "timeout": 0, "latency_ms": [],
        "memory_bytes": [],
    }
    components: dict[str, dict] = {}
    for rec in records:
        pred = preds[rec["id"]]
        comp = str(rec["component"])
        c = components.setdefault(comp, {
            "n": 0, "gold_pos": 0, "pred_pos": 0, "exact": 0, "top1_correct": 0,
        })
        match = pred.get("match", False)
        if not isinstance(match, bool):
            raise ValueError(f"prediction {rec['id']}: 'match' must be boolean")
        latency = float(pred.get("latency_ms", 0.0))
        memory = int(pred.get("memory_bytes", 0))
        if latency < 0 or memory < 0:
            raise ValueError(f"prediction {rec['id']}: negative latency/memory")
        if rec["label"] == "positive":
            gold = rec["gold_spans"]
            exact = exact_match(pred, gold, threshold)
            exact_i = 1 if exact else 0
            pred_pos = 1 if match else 0
            gold_pos = 1
            top1 = exact_i
        else:
            exact_i = 0
            pred_pos = 1 if match else 0
            gold_pos = 0
            top1 = 1 if not match else 0
        totals["n"] += 1
        totals["gold_pos"] += gold_pos
        totals["pred_pos"] += pred_pos
        totals["exact"] += exact_i
        totals["top1_correct"] += top1
        totals["saturated"] += 1 if pred.get("saturated", False) else 0
        totals["truncated"] += 1 if pred.get("truncated", False) else 0
        totals["timeout"] += 1 if pred.get("timeout", False) else 0
        totals["latency_ms"].append(latency)
        totals["memory_bytes"].append(memory)
        c["n"] += 1
        c["gold_pos"] += gold_pos
        c["pred_pos"] += pred_pos
        c["exact"] += exact_i
        c["top1_correct"] += top1

    n = totals["n"]
    exact = totals["exact"]
    pred_pos = totals["pred_pos"]
    gold_pos = totals["gold_pos"]
    lat = totals["latency_ms"]
    mem = totals["memory_bytes"]
    metrics = {
        "records": n,
        "components": len(components),
        "gold_positives": gold_pos,
        "predicted_positives": pred_pos,
        "exact_localizations": exact,
        "top1_match_rate": totals["top1_correct"] / n if n else 0.0,
        "precision": exact / pred_pos if pred_pos else 0.0,
        "recall": exact / gold_pos if gold_pos else 0.0,
        "span_f1": _span_f1(exact, pred_pos, gold_pos),
        "p50_latency_ms": _percentile(lat, 0.50),
        "p95_latency_ms": _percentile(lat, 0.95),
        "max_latency_ms": max(lat) if lat else 0.0,
        "memory_max_bytes": max(mem) if mem else 0,
        "memory_p95_bytes": _percentile([float(x) for x in mem], 0.95),
        "saturation_rate": totals["saturated"] / n if n else 0.0,
        "truncation_rate": totals["truncated"] / n if n else 0.0,
        "timeout_rate": totals["timeout"] / n if n else 0.0,
        "saturated": totals["saturated"],
        "truncated": totals["truncated"],
        "timeouts": totals["timeout"],
    }
    return metrics, components


# ---------------------------------------------------------------------------
# Paired component bootstrap and permutation test

def _component_arrays(base_stats: dict, con_stats: dict):
    comps = sorted(set(base_stats) | set(con_stats))
    if set(base_stats) != set(con_stats):
        raise ValueError("baseline and contrast component keys differ")
    b = [
        (base_stats[c]["exact"], base_stats[c]["pred_pos"], base_stats[c]["gold_pos"])
        for c in comps
    ]
    k = [
        (con_stats[c]["exact"], con_stats[c]["pred_pos"], con_stats[c]["gold_pos"])
        for c in comps
    ]
    return comps, b, k


def _pooled(metrics_or_arrays, key: str) -> float:
    if isinstance(metrics_or_arrays, dict) and "span_f1" in metrics_or_arrays:
        return float(metrics_or_arrays["span_f1"])
    raise TypeError(key)


def paired_component_bootstrap(base_metrics: dict, base_stats: dict,
                               con_metrics: dict, con_stats: dict,
                               n_resamples: int = DEFAULT_BOOTSTRAP,
                               seed: int = DEFAULT_SEED,
                               confidence: float = 0.95) -> dict:
    """Paired component-level bootstrap of Span-F1 delta and ratio."""
    if n_resamples <= 0:
        raise ValueError("n_resamples must be positive")
    comps, base_arr, con_arr = _component_arrays(base_stats, con_stats)
    nc = len(comps)
    if nc == 0:
        raise ValueError("no components to bootstrap")
    rng = random.Random(seed)
    deltas: list[float] = []
    ratios: list[float] = []
    b0 = _span_f1(sum(x[0] for x in base_arr), sum(x[1] for x in base_arr),
                  sum(x[2] for x in base_arr))
    c0 = _span_f1(sum(x[0] for x in con_arr), sum(x[1] for x in con_arr),
                  sum(x[2] for x in con_arr))
    for _ in range(n_resamples):
        be = bp = bg = ce = cp = cg = 0
        for idx in rng.choices(range(nc), k=nc):
            b = base_arr[idx]
            k = con_arr[idx]
            be += b[0]; bp += b[1]; bg += b[2]
            ce += k[0]; cp += k[1]; cg += k[2]
        bf = 2.0 * be / (bp + bg) if (bp + bg) > 0 else 0.0
        cf = 2.0 * ce / (cp + cg) if (cp + cg) > 0 else 0.0
        deltas.append(cf - bf)
        if bf > 0:
            ratios.append(cf / bf)
    alpha = (1.0 - confidence) / 2.0
    deltas_sorted = sorted(deltas)
    def _ci_vals(vals_sorted: list[float]) -> list[float]:
        if not vals_sorted:
            return [0.0, 0.0]
        n = len(vals_sorted)
        lo_idx = (n - 1) * alpha
        hi_idx = (n - 1) * (1.0 - alpha)
        def at(pos: float) -> float:
            l = int(math.floor(pos)); h = int(math.ceil(pos))
            if l == h:
                return float(vals_sorted[l])
            f = pos - l
            return float(vals_sorted[l] * (1.0 - f) + vals_sorted[h] * f)
        return [at(lo_idx), at(hi_idx)]
    delta_ci = _ci_vals(deltas_sorted)
    ratio_ci = _ci_vals(sorted(ratios)) if ratios else None
    ratio_point = (c0 / b0) if b0 > 0 else None
    return {
        "resamples": n_resamples,
        "seed": seed,
        "unit": "component",
        "paired": True,
        "components": nc,
        "baseline_span_f1": b0,
        "contrast_span_f1": c0,
        "span_f1_delta": c0 - b0,
        "delta_ci": delta_ci,
        "span_f1_ratio": ratio_point,
        "ratio_ci": ratio_ci,
        "ratio_valid_resamples": len(ratios),
        "confidence": confidence,
    }


def paired_component_permutation(base_metrics: dict, base_stats: dict,
                                 con_metrics: dict, con_stats: dict,
                                 n_permutations: int = DEFAULT_PERMUTATIONS,
                                 seed: int = DEFAULT_SEED) -> dict:
    """Paired component-level sign-flip permutation test for Span-F1 gain."""
    if n_permutations <= 0:
        raise ValueError("n_permutations must be positive")
    comps, base_arr, con_arr = _component_arrays(base_stats, con_stats)
    nc = len(comps)
    if nc == 0:
        raise ValueError("no components to permute")
    b0 = _span_f1(sum(x[0] for x in base_arr), sum(x[1] for x in base_arr),
                  sum(x[2] for x in base_arr))
    c0 = _span_f1(sum(x[0] for x in con_arr), sum(x[1] for x in con_arr),
                  sum(x[2] for x in con_arr))
    observed = c0 - b0
    rng = random.Random(seed)
    extreme = 0
    tol = 1e-15
    for _ in range(n_permutations):
        be = bp = bg = ce = cp = cg = 0
        for i in range(nc):
            if rng.getrandbits(1):
                b = con_arr[i]; c = base_arr[i]
            else:
                b = base_arr[i]; c = con_arr[i]
            be += b[0]; bp += b[1]; bg += b[2]
            ce += c[0]; cp += c[1]; cg += c[2]
        bf = 2.0 * be / (bp + bg) if (bp + bg) > 0 else 0.0
        cf = 2.0 * ce / (cp + cg) if (cp + cg) > 0 else 0.0
        if cf - bf >= observed - tol:
            extreme += 1
    p_value = (extreme + 1) / (n_permutations + 1)
    return {
        "resamples": n_permutations,
        "seed": seed,
        "unit": "component",
        "paired": True,
        "statistic": observed,
        "alternative": "greater",
        "p_value": p_value,
        "extreme_count": extreme,
    }


# ---------------------------------------------------------------------------
# Holm step-down and decision logic

def holm_step_down(p_values: dict[str, float], alpha: float = ALPHA) -> dict:
    """Holm step-down; threshold alpha/(m-i+1) at rank i, stop at first failure."""
    if not p_values:
        raise ValueError("p_values must not be empty")
    m = len(p_values)
    order = sorted(p_values.items(), key=lambda item: (item[1], item[0]))
    decisions: dict[str, dict] = {}
    stopped_rank: int | None = None
    rejected_names: list[str] = []
    for rank, (name, p) in enumerate(order, start=1):
        if p < 0.0 or p > 1.0 or not math.isfinite(p):
            raise ValueError(f"invalid p-value for {name}: {p}")
        threshold = alpha / (m - rank + 1)
        if stopped_rank is None and p <= threshold:
            rejected = True
            rejected_names.append(name)
        else:
            rejected = False
            if stopped_rank is None:
                stopped_rank = rank
        decisions[name] = {
            "p_value": p,
            "rank": rank,
            "threshold": threshold,
            "rejected": rejected,
        }
    return {
        "alpha": alpha,
        "m": m,
        "order": [name for name, _ in order],
        "decisions": decisions,
        "rejected": rejected_names,
        "stopped_rank": stopped_rank,
    }


def check_budgets(metrics: dict, budgets: dict) -> list[str]:
    failures: list[str] = []
    if metrics["p95_latency_ms"] > budgets["p95_latency_ms"]:
        failures.append("p95_latency_ms")
    if metrics["memory_max_bytes"] > budgets["max_memory_bytes"]:
        failures.append("memory_max_bytes")
    if metrics["saturation_rate"] > budgets["max_saturation_rate"]:
        failures.append("saturation_rate")
    if metrics["truncation_rate"] > budgets["max_truncation_rate"]:
        failures.append("truncation_rate")
    if metrics["timeout_rate"] > budgets["max_timeout_rate"]:
        failures.append("timeout_rate")
    return failures


def _derive_seed(base_seed: int, *parts: str) -> int:
    h = hashlib.sha256(("|".join(parts) + f"|{base_seed}").encode()).digest()
    return int.from_bytes(h[:8], "big") % (2**32)


def evaluate_contrasts(baseline_predictions: dict[str, dict],
                       contrast_predictions: dict[str, dict[str, dict]],
                       records: list[dict],
                       split: str | None = "test",
                       n_bootstrap: int = DEFAULT_BOOTSTRAP,
                       n_permutations: int = DEFAULT_PERMUTATIONS,
                       seed: int = DEFAULT_SEED,
                       budgets: dict | None = None,
                       threshold: float = IOU_THRESHOLD,
                       alpha: float = ALPHA) -> dict:
    if split not in (None, "all"):
        selected = [r for r in records if r.get("split") == split]
    else:
        selected = list(records)
    if not selected:
        raise ValueError(f"no manifest records for split {split!r}")
    if not contrast_predictions:
        raise ValueError("at least one contrast prediction set is required")
    merged_budgets = dict(DEFAULT_BUDGETS)
    if budgets:
        merged_budgets.update(budgets)

    base_metrics, base_stats = score_predictions(baseline_predictions, selected, threshold)
    order = [c for c in CONTRASTS if c in contrast_predictions]
    order += sorted(c for c in contrast_predictions if c not in CONTRASTS)

    contrast_data: dict[str, dict] = {}
    p_values: dict[str, float] = {}
    for name in order:
        preds = contrast_predictions[name]
        metrics, stats = score_predictions(preds, selected, threshold)
        boot = paired_component_bootstrap(
            base_metrics, base_stats, metrics, stats,
            n_resamples=n_bootstrap,
            seed=_derive_seed(seed, name, "bootstrap"),
        )
        perm = paired_component_permutation(
            base_metrics, base_stats, metrics, stats,
            n_permutations=n_permutations,
            seed=_derive_seed(seed, name, "permutation"),
        )
        p_values[name] = perm["p_value"]
        contrast_data[name] = {
            "metrics": metrics,
            "bootstrap": boot,
            "permutation": perm,
        }

    holm = holm_step_down(p_values, alpha=alpha)
    kept: list[str] = []
    dropped: list[str] = []
    for name in order:
        data = contrast_data[name]
        metrics = data["metrics"]
        boot = data["bootstrap"]
        holm_decision = holm["decisions"][name]
        budget_failures = check_budgets(metrics, merged_budgets)
        checks = {
            "holm_significant": bool(holm_decision["rejected"]),
            "ci_lower_positive": bool(boot["delta_ci"][0] > 0.0),
            "precision_non_degraded": bool(
                metrics["precision"] >= base_metrics["precision"] - 1e-12
            ),
            "budgets_met": not budget_failures,
            "budget_failures": budget_failures,
        }
        reasons: list[str] = []
        if not checks["holm_significant"]:
            reasons.append("holm_not_significant")
        if not checks["ci_lower_positive"]:
            reasons.append("bootstrap_delta_ci_lower_not_positive")
        if not checks["precision_non_degraded"]:
            reasons.append("precision_degraded")
        if budget_failures:
            reasons.append("budgets_exceeded:" + ",".join(budget_failures))
        data["holm"] = holm_decision
        data["checks"] = checks
        data["kept"] = not reasons
        data["drop_reasons"] = reasons
        if data["kept"]:
            kept.append(name)
        else:
            dropped.append(name)

    return {
        "schema": "sci-v3-blast-ablation-report-v1",
        "split": split,
        "iou_threshold": threshold,
        "bootstrap": {
            "resamples": n_bootstrap,
            "seed": seed,
            "unit": "component",
            "paired": True,
        },
        "permutations": {
            "resamples": n_permutations,
            "seed": seed,
            "unit": "component",
            "paired": True,
        },
        "budgets": merged_budgets,
        "baseline": base_metrics,
        "contrasts": contrast_data,
        "holm": holm,
        "kept": kept,
        "dropped": dropped,
    }


def _parse_budgets(args) -> dict:
    budgets = dict(DEFAULT_BUDGETS)
    if args.max_p95_ms is not None:
        budgets["p95_latency_ms"] = args.max_p95_ms
    if args.max_memory_bytes is not None:
        budgets["max_memory_bytes"] = args.max_memory_bytes
    if args.max_saturation_rate is not None:
        budgets["max_saturation_rate"] = args.max_saturation_rate
    if args.max_truncation_rate is not None:
        budgets["max_truncation_rate"] = args.max_truncation_rate
    if args.max_timeout_rate is not None:
        budgets["max_timeout_rate"] = args.max_timeout_rate
    return budgets


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Evaluate V3-2 Bio-BLAST contrast predictions")
    parser.add_argument("--manifest", default=str(DEFAULT_MANIFEST))
    parser.add_argument("--predictions-dir", "--predictions", dest="predictions",
                        default=None, help="directory of <profile>.jsonl files or combined JSONL")
    parser.add_argument("--split", default="test", choices=("dev", "test", "all"))
    parser.add_argument("--out", default=None)
    parser.add_argument("--n-bootstrap", type=int, default=DEFAULT_BOOTSTRAP)
    parser.add_argument("--n-permutations", type=int, default=DEFAULT_PERMUTATIONS)
    parser.add_argument("--seed", type=int, default=DEFAULT_SEED)
    parser.add_argument("--alpha", type=float, default=ALPHA)
    parser.add_argument("--max-p95-ms", type=float, default=None)
    parser.add_argument("--max-memory-bytes", type=int, default=None)
    parser.add_argument("--max-saturation-rate", type=float, default=None)
    parser.add_argument("--max-truncation-rate", type=float, default=None)
    parser.add_argument("--max-timeout-rate", type=float, default=None)
    parser.add_argument("--verify-seal", action="store_true")
    args = parser.parse_args(argv)
    if not args.predictions:
        parser.error("--predictions-dir is required")
    try:
        if args.verify_seal:
            sys.path.insert(0, str(HERE))
            import build_corpus
            build_corpus.verify_seal(Path(args.manifest).resolve().parent)
        records = load_manifest(args.manifest)
        bundle = load_prediction_bundle(args.predictions)
        baseline = bundle["baseline"]
        contrasts = {name: bundle[name] for name in CONTRASTS}
        report = evaluate_contrasts(
            baseline, contrasts, records,
            split=args.split,
            n_bootstrap=args.n_bootstrap,
            n_permutations=args.n_permutations,
            seed=args.seed,
            budgets=_parse_budgets(args),
            alpha=args.alpha,
        )
    except (ValueError, OSError, KeyError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2
    text = json.dumps(report, indent=2, sort_keys=True) + "\n"
    if args.out:
        Path(args.out).write_text(text, encoding="utf-8")
    else:
        sys.stdout.write(text)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
