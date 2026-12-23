#!/usr/bin/env python3
"""Evaluate an analyzer JSONL output against the sealed V3-2 P58/P59 corpus.

Seal verification is fail-closed.  The evaluator enforces:
  * real candidate precision >= 95%
  * zero false blocks on the 1,000 clean negative diffs
  * warm check_diff p95 < 300 ms (with cold latency and timeout counts reported)
and publishes both two-sided 95% Wilson intervals and component-level
bootstrap 95% CIs, plus per-project counts, abstentions and recall.

Prediction JSONL schema (one object per line):
  candidate: {"id":"cand-0001","predicted":true,"latency_ms":1.2}
  diff:      {"id":"negdiff-0001","blocked":false,"latency_ms":4.2,
              "mode":"warm","timed_out":false}
  (`factorizable` is accepted as an alias of `predicted`; `warm`: bool is
  accepted as an alias of `mode`: "warm"|"cold".)  Missing records count as
  abstentions and never as blocks.

Usage:
  python3 eval_factor.py --predictions analyzer.jsonl --out report.json
  python3 eval_factor.py --verify-only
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
from typing import Any

HERE = Path(__file__).resolve().parent
DEFAULT_BENCH_DIR = HERE
SEAL_FILE = "manifest_sha256.json"

PRECISION_GATE = 0.95
MAX_FALSE_BLOCKS = 0
WARM_P95_BUDGET_MS = 300.0
WILSON_Z = 1.959963984540054
DEFAULT_BOOTSTRAP = 2000
DEFAULT_SEED = 71602


class SealError(ValueError):
    """Raised when sealed corpus files do not match manifest_sha256.json."""


# ---------------------------------------------------------------------------
# Corpus loading and seal verification

def sha256_file(path: str | Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def verify_seal(bench_dir: str | Path = DEFAULT_BENCH_DIR) -> dict:
    bench = Path(bench_dir)
    seal_path = bench / SEAL_FILE
    if not seal_path.is_file():
        raise SealError(f"missing seal file: {seal_path}")
    try:
        seal = json.loads(seal_path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        raise SealError(f"invalid seal file: {exc}") from exc
    files = seal.get("files")
    if not isinstance(files, dict) or not files:
        raise SealError("seal has no files mapping")
    for name, meta in files.items():
        if not isinstance(meta, dict) or not isinstance(meta.get("sha256"), str):
            raise SealError(f"seal entry malformed for {name}")
        path = bench / name
        if not path.is_file():
            raise SealError(f"sealed file missing: {path}")
        actual = sha256_file(path)
        if actual != meta["sha256"]:
            raise SealError(
                f"SHA-256 mismatch for {name}: expected {meta['sha256']}, got {actual}"
            )
        if "bytes" in meta and path.stat().st_size != meta["bytes"]:
            raise SealError(f"byte-size mismatch for {name}")
    return seal


def _load_jsonl(path: str | Path) -> list[dict]:
    path = Path(path)
    opener = gzip.open if path.suffix == ".gz" else open
    rows: list[dict] = []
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


def load_corpus(bench_dir: str | Path = DEFAULT_BENCH_DIR) -> tuple[list[dict], list[dict], list[dict]]:
    bench = Path(bench_dir)
    candidates = _load_jsonl(bench / "candidates.jsonl.gz")
    negative_diffs = _load_jsonl(bench / "negative_diffs.jsonl.gz")
    positive_diffs = _load_jsonl(bench / "positive_diffs.jsonl.gz")
    return candidates, negative_diffs, positive_diffs


# ---------------------------------------------------------------------------
# Statistics

def wilson_interval(successes: int, n: int, z: float = WILSON_Z) -> list[float]:
    """Two-sided Wilson score interval for a binomial proportion."""
    if n <= 0:
        return [0.0, 1.0]
    if successes < 0 or successes > n:
        raise ValueError("successes must be within [0, n]")
    p = successes / n
    z2 = z * z
    denom = 1.0 + z2 / n
    center = (p + z2 / (2.0 * n)) / denom
    half = z * math.sqrt((p * (1.0 - p) + z2 / (4.0 * n)) / n) / denom
    lo = max(0.0, center - half)
    hi = min(1.0, center + half)
    if successes == 0:
        lo = 0.0
    if successes == n:
        hi = 1.0
    return [lo, hi]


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


def component_bootstrap_ci(component_counts: dict[str, tuple[int, int]],
                           n_bootstrap: int = DEFAULT_BOOTSTRAP,
                           seed: int = DEFAULT_SEED,
                           confidence: float = 0.95) -> dict:
    """Cluster bootstrap of a pooled proportion over components.

    component_counts maps component id -> (successes, denominator).
    """
    if n_bootstrap <= 0:
        raise ValueError("n_bootstrap must be positive")
    comps = sorted(component_counts)
    if not comps:
        return {
            "point": 0.0, "ci": [0.0, 1.0], "resamples": n_bootstrap,
            "seed": seed, "components": 0, "confidence": confidence,
        }
    counts = [(int(component_counts[c][0]), int(component_counts[c][1])) for c in comps]
    total_s = sum(x[0] for x in counts)
    total_n = sum(x[1] for x in counts)
    point = total_s / total_n if total_n > 0 else 0.0
    rng = random.Random(seed)
    nc = len(counts)
    draws: list[float] = []
    for _ in range(n_bootstrap):
        s = 0
        n = 0
        for idx in rng.choices(range(nc), k=nc):
            d = counts[idx]
            s += d[0]
            n += d[1]
        if n > 0:
            draws.append(s / n)
    if not draws:
        ci = [0.0, 1.0]
    else:
        draws.sort()
        alpha = (1.0 - confidence) / 2.0
        def at(pos: float) -> float:
            l = int(math.floor(pos)); h = int(math.ceil(pos))
            if l == h:
                return draws[l]
            f = pos - l
            return draws[l] * (1.0 - f) + draws[h] * f
        ci = [at((len(draws) - 1) * alpha), at((len(draws) - 1) * (1.0 - alpha))]
    return {
        "point": point,
        "ci": ci,
        "resamples": n_bootstrap,
        "valid_resamples": len(draws),
        "seed": seed,
        "components": nc,
        "confidence": confidence,
    }


# ---------------------------------------------------------------------------
# Prediction loading and evaluation

def load_predictions(path: str | Path) -> dict[str, dict]:
    rows = _load_jsonl(path)
    out: dict[str, dict] = {}
    for idx, row in enumerate(rows, 1):
        rid = row.get("id")
        if not isinstance(rid, str) or not rid:
            raise ValueError(f"{path}: record {idx} missing string id")
        if rid in out:
            raise ValueError(f"{path}: duplicate id {rid}")
        out[rid] = row
    return out


def _normalize_predictions(predictions: Any) -> dict[str, dict]:
    if isinstance(predictions, dict):
        out: dict[str, dict] = {}
        for rid, row in predictions.items():
            if not isinstance(row, dict):
                raise ValueError(f"prediction for {rid} must be a JSON object")
            out[str(rid)] = row
        return out
    if isinstance(predictions, list):
        out = {}
        for row in predictions:
            if not isinstance(row, dict) or not isinstance(row.get("id"), str):
                raise ValueError("every prediction must be an object with string id")
            rid = row["id"]
            if rid in out:
                raise ValueError(f"duplicate prediction id {rid}")
            out[rid] = row
        return out
    raise ValueError("predictions must be a dict or list of records")


def _candidate_prediction(pred: dict) -> bool | None:
    if "predicted" in pred:
        val = pred["predicted"]
    elif "factorizable" in pred:
        val = pred["factorizable"]
    else:
        return None
    if val is None:
        return None
    if not isinstance(val, bool):
        raise ValueError("candidate 'predicted' field must be boolean or null")
    return val


def _diff_blocked(pred: dict) -> bool:
    if "blocked" in pred:
        val = pred["blocked"]
        if not isinstance(val, bool):
            raise ValueError("diff 'blocked' field must be boolean")
        return val
    if "verdict" in pred:
        verdict = pred["verdict"]
        if not isinstance(verdict, str):
            raise ValueError("diff 'verdict' field must be a string")
        if verdict in ("block", "blocked", "blocking", "fail"):
            return True
        if verdict in ("pass", "ok", "none", "allow", "not_blocked"):
            return False
        raise ValueError(f"unknown diff verdict {verdict!r}")
    raise ValueError("diff prediction requires boolean 'blocked'")


def _latency_info(pred: dict) -> tuple[str, bool, float | None]:
    if "mode" in pred:
        mode = pred["mode"]
        if mode not in ("warm", "cold"):
            raise ValueError(f"invalid latency mode {mode!r}")
    elif "warm" in pred:
        if not isinstance(pred["warm"], bool):
            raise ValueError("'warm' must be boolean")
        mode = "warm" if pred["warm"] else "cold"
    else:
        mode = "warm"
    timed_out = bool(pred.get("timed_out", pred.get("timeout", False)))
    latency = pred.get("latency_ms")
    if latency is not None:
        if isinstance(latency, bool) or not isinstance(latency, (int, float)):
            raise ValueError("latency_ms must be a number")
        latency = float(latency)
        if not math.isfinite(latency) or latency < 0:
            raise ValueError("latency_ms must be finite and nonnegative")
    return mode, timed_out, latency


def evaluate_predictions(predictions: Any,
                         candidates: list[dict],
                         negative_diffs: list[dict],
                         positive_diffs: list[dict],
                         n_bootstrap: int = DEFAULT_BOOTSTRAP,
                         seed: int = DEFAULT_SEED) -> dict:
    preds = _normalize_predictions(predictions)
    known = {r["id"] for r in candidates} | {r["id"] for r in negative_diffs} | {r["id"] for r in positive_diffs}
    unknown = sorted(set(preds) - known)
    if unknown:
        raise ValueError(f"unknown prediction ids, e.g. {unknown[:5]}")

    # ---- candidate scoring ----
    project_stats: dict[str, dict] = {}
    def proj(name: str) -> dict:
        return project_stats.setdefault(name, {
            "candidates": {"n": 0, "tp": 0, "fp": 0, "fn": 0, "tn": 0,
                           "predicted_positives": 0, "abstentions": 0},
            "negative_diffs": {"n": 0, "false_blocks": 0, "abstentions": 0},
            "positive_diffs": {"n": 0, "blocked": 0, "abstentions": 0},
        })

    tp = fp = fn = tn = 0
    cand_abstentions = 0
    comp_precision: dict[str, tuple[int, int]] = {}
    comp_recall: dict[str, tuple[int, int]] = {}
    comp_fb: dict[str, tuple[int, int]] = {}
    comp_tp: dict[str, int] = {}
    comp_fp: dict[str, int] = {}
    comp_fn: dict[str, int] = {}

    for rec in candidates:
        expected = bool(rec["expected_factorizable"])
        pred = preds.get(rec["id"])
        if pred is None:
            predicted: bool | None = None
        else:
            predicted = _candidate_prediction(pred)
        if predicted is None:
            cand_abstentions += 1
            predicted = False
            is_abstain = True
        else:
            is_abstain = False
        ps = proj(rec.get("project", rec.get("component", "unknown")))["candidates"]
        ps["n"] += 1
        if is_abstain:
            ps["abstentions"] += 1
        if predicted:
            ps["predicted_positives"] += 1
        if expected and predicted:
            tp += 1; ps["tp"] += 1
        elif not expected and predicted:
            fp += 1; ps["fp"] += 1
            comp_fp[rec["component"]] = comp_fp.get(rec["component"], 0) + 1
        elif expected and not predicted:
            fn += 1; ps["fn"] += 1
            comp_fn[rec["component"]] = comp_fn.get(rec["component"], 0) + 1
        else:
            tn += 1; ps["tn"] += 1
        c = rec["component"]
        if expected and predicted:
            comp_tp[c] = comp_tp.get(c, 0) + 1

    comps = sorted({r["component"] for r in candidates})
    for c in comps:
        c_tp = comp_tp.get(c, 0)
        c_fp = comp_fp.get(c, 0)
        c_fn = comp_fn.get(c, 0)
        comp_precision[c] = (c_tp, c_tp + c_fp)
        comp_recall[c] = (c_tp, c_tp + c_fn)

    precision = tp / (tp + fp) if (tp + fp) > 0 else 0.0
    recall = tp / (tp + fn) if (tp + fn) > 0 else 0.0

    # ---- diff scoring ----
    false_blocks = 0
    neg_abstentions = 0
    pos_blocked = 0
    pos_abstentions = 0
    diff_abstentions = 0
    warm_latencies: list[float] = []
    cold_latencies: list[float] = []
    warm_timeouts = 0
    cold_timeouts = 0

    def handle_prediction_latency(pred: dict) -> None:
        nonlocal warm_timeouts, cold_timeouts
        mode, timed_out, latency = _latency_info(pred)
        if mode == "warm":
            if timed_out:
                warm_timeouts += 1
            elif latency is not None:
                warm_latencies.append(latency)
        else:
            if timed_out:
                cold_timeouts += 1
            elif latency is not None:
                cold_latencies.append(latency)

    for rec in negative_diffs:
        proj_name = rec.get("project", rec.get("component", "unknown"))
        ps = proj(proj_name)["negative_diffs"]
        ps["n"] += 1
        pred = preds.get(rec["id"])
        c = rec["component"]
        fb, n = comp_fb.get(c, (0, 0))
        if pred is None:
            neg_abstentions += 1
            diff_abstentions += 1
            ps["abstentions"] += 1
            comp_fb[c] = (fb, n + 1)
            continue
        blocked = _diff_blocked(pred)
        handle_prediction_latency(pred)
        if blocked:
            false_blocks += 1
            ps["false_blocks"] += 1
        comp_fb[c] = (fb + (1 if blocked else 0), n + 1)

    for rec in positive_diffs:
        proj_name = rec.get("project", rec.get("component", "unknown"))
        ps = proj(proj_name)["positive_diffs"]
        ps["n"] += 1
        pred = preds.get(rec["id"])
        if pred is None:
            pos_abstentions += 1
            diff_abstentions += 1
            ps["abstentions"] += 1
            continue
        blocked = _diff_blocked(pred)
        handle_prediction_latency(pred)
        if blocked:
            pos_blocked += 1
            ps["blocked"] += 1

    # Ensure every component key exists for false-block bootstrap (0/0 included).
    for extra in sorted({r["component"] for r in negative_diffs}):
        comp_fb.setdefault(extra, (0, 0))

    warm_p50 = _percentile(warm_latencies, 0.50) if warm_latencies else None
    warm_p95 = _percentile(warm_latencies, 0.95) if warm_latencies else None
    warm_max = max(warm_latencies) if warm_latencies else None
    cold_p50 = _percentile(cold_latencies, 0.50) if cold_latencies else None
    cold_p95 = _percentile(cold_latencies, 0.95) if cold_latencies else None
    cold_max = max(cold_latencies) if cold_latencies else None

    n_neg = len(negative_diffs)
    n_pos = len(positive_diffs)
    false_block_rate = false_blocks / n_neg if n_neg else 0.0
    positive_diff_recall = pos_blocked / n_pos if n_pos else 0.0

    # ---- intervals ----
    wilson = {
        "precision": wilson_interval(tp, tp + fp),
        "recall": wilson_interval(tp, tp + fn),
        "positive_diff_recall": wilson_interval(pos_blocked, n_pos),
        "false_block_rate": wilson_interval(false_blocks, n_neg),
    }
    component_ci = {
        "unit": "component",
        "resamples": n_bootstrap,
        "seed": seed,
        "precision": component_bootstrap_ci(comp_precision, n_bootstrap, seed + 1),
        "recall": component_bootstrap_ci(comp_recall, n_bootstrap, seed + 2),
        "false_block_rate": component_bootstrap_ci(comp_fb, n_bootstrap, seed + 3),
    }

    # ---- gate ----
    checks = [
        {
            "name": "precision_ge_95pct",
            "passed": precision >= PRECISION_GATE,
            "detail": f"precision={precision:.6f} threshold={PRECISION_GATE}",
        },
        {
            "name": "zero_false_blocks",
            "passed": false_blocks <= MAX_FALSE_BLOCKS,
            "detail": f"false_blocks={false_blocks} allowed={MAX_FALSE_BLOCKS}",
        },
        {
            "name": "warm_check_diff_p95_lt_300ms",
            "passed": warm_p95 is not None and warm_p95 < WARM_P95_BUDGET_MS,
            "detail": (f"warm_p95_ms={warm_p95} budget_ms={WARM_P95_BUDGET_MS}"
                       if warm_p95 is not None else "no warm latency samples"),
        },
        {
            "name": "warm_timeouts_zero",
            "passed": warm_timeouts == 0,
            "detail": f"warm_timeouts={warm_timeouts}",
        },
    ]
    failures = [c["name"] for c in checks if not c["passed"]]

    # Add derived precision/recall fields to per-project stats.
    for name, ps in project_stats.items():
        cs = ps["candidates"]
        cs["precision"] = cs["tp"] / (cs["tp"] + cs["fp"]) if (cs["tp"] + cs["fp"]) > 0 else 0.0
        cs["recall"] = cs["tp"] / (cs["tp"] + cs["fn"]) if (cs["tp"] + cs["fn"]) > 0 else 0.0
        ds = ps["positive_diffs"]
        ds["recall"] = ds["blocked"] / ds["n"] if ds["n"] > 0 else 0.0

    return {
        "schema": "sci-v3-factor-eval-v1",
        "passed": not failures,
        "gate": {
            "checks": checks,
            "failures": failures,
            "thresholds": {
                "precision": PRECISION_GATE,
                "false_blocks": MAX_FALSE_BLOCKS,
                "warm_p95_ms": WARM_P95_BUDGET_MS,
            },
        },
        "precision": precision,
        "recall": recall,
        "candidate_counts": {
            "n": len(candidates),
            "expected_positives": tp + fn,
            "expected_negatives": fp + tn,
            "tp": tp, "fp": fp, "fn": fn, "tn": tn,
            "predicted_positives": tp + fp,
            "abstentions": cand_abstentions,
        },
        "negative_diffs": {
            "n": n_neg,
            "false_blocks": false_blocks,
            "false_block_rate": false_block_rate,
            "abstentions": neg_abstentions,
        },
        "positive_diffs": {
            "n": n_pos,
            "blocked": pos_blocked,
            "recall": positive_diff_recall,
            "abstentions": pos_abstentions,
        },
        "warm_check_diff": {
            "count": len(warm_latencies),
            "p50_ms": warm_p50,
            "p95_ms": warm_p95,
            "max_ms": warm_max,
            "timeouts": warm_timeouts,
            "budget_ms": WARM_P95_BUDGET_MS,
        },
        "cold_check_diff": {
            "count": len(cold_latencies),
            "p50_ms": cold_p50,
            "p95_ms": cold_p95,
            "max_ms": cold_max,
            "timeouts": cold_timeouts,
        },
        "timeouts": {
            "warm": warm_timeouts,
            "cold": cold_timeouts,
            "total": warm_timeouts + cold_timeouts,
        },
        "abstentions": {
            "candidates": cand_abstentions,
            "diffs": diff_abstentions,
            "total": cand_abstentions + diff_abstentions,
        },
        "intervals": {
            "confidence": 0.95,
            "wilson": wilson,
            "component": component_ci,
        },
        "per_project": dict(sorted(project_stats.items())),
    }


def evaluate_corpus(predictions: Any, bench_dir: str | Path = DEFAULT_BENCH_DIR,
                    verify: bool = True, n_bootstrap: int = DEFAULT_BOOTSTRAP,
                    seed: int = DEFAULT_SEED) -> dict:
    if verify:
        seal = verify_seal(bench_dir)
    else:
        seal = None
    candidates, negative_diffs, positive_diffs = load_corpus(bench_dir)
    report = evaluate_predictions(
        predictions, candidates, negative_diffs, positive_diffs,
        n_bootstrap=n_bootstrap, seed=seed,
    )
    if seal is not None:
        report["seal"] = {
            "verified": True,
            "schema": seal.get("schema"),
            "files": {k: v.get("sha256") for k, v in seal.get("files", {}).items()},
        }
    return report


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Evaluate P58/P59 factorizable-duplicates output")
    parser.add_argument("--bench-dir", default=str(DEFAULT_BENCH_DIR))
    parser.add_argument("--predictions", default=None)
    parser.add_argument("--candidate-predictions", default=None)
    parser.add_argument("--diff-predictions", default=None)
    parser.add_argument("--out", default=None)
    parser.add_argument("--n-bootstrap", type=int, default=DEFAULT_BOOTSTRAP)
    parser.add_argument("--seed", type=int, default=DEFAULT_SEED)
    parser.add_argument("--verify-only", action="store_true")
    args = parser.parse_args(argv)
    try:
        if args.verify_only:
            seal = verify_seal(args.bench_dir)
            out = {
                "verified": True,
                "schema": seal.get("schema"),
                "files": {k: v.get("sha256") for k, v in seal.get("files", {}).items()},
                "counts": seal.get("counts"),
            }
            sys.stdout.write(json.dumps(out, indent=2, sort_keys=True) + "\n")
            return 0
        if args.predictions and (args.candidate_predictions or args.diff_predictions):
            parser.error("use --predictions or the two split flags, not both")
        preds: dict[str, dict] = {}
        if args.predictions:
            preds = load_predictions(args.predictions)
        else:
            if not args.candidate_predictions and not args.diff_predictions:
                parser.error("provide --predictions or --candidate-predictions/--diff-predictions")
            if args.candidate_predictions:
                preds.update(load_predictions(args.candidate_predictions))
            if args.diff_predictions:
                extra = load_predictions(args.diff_predictions)
                overlap = set(preds) & set(extra)
                if overlap:
                    raise ValueError(f"duplicate prediction ids across files: {sorted(overlap)[:5]}")
                preds.update(extra)
        report = evaluate_corpus(
            preds, args.bench_dir, verify=True,
            n_bootstrap=args.n_bootstrap, seed=args.seed,
        )
    except (SealError, ValueError, OSError, KeyError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2
    text = json.dumps(report, indent=2, sort_keys=True) + "\n"
    if args.out:
        Path(args.out).write_text(text, encoding="utf-8")
    else:
        sys.stdout.write(text)
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
