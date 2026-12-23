"""Score predictions and audit the sealed V3-3 polyglot bench corpus.

Standard library only.  Typical use:

    python3 eval_polyglot.py --verify-corpus
    python3 eval_polyglot.py --retrieval retrieval_predictions.jsonl
    python3 eval_polyglot.py --cross-lang cross_predictions.jsonl
    python3 eval_polyglot.py --p58p59 p58p59_predictions.jsonl
    python3 eval_polyglot.py --emit-dummy /tmp/polyglot_dummy

Prediction files are JSONL (optionally gzip-compressed).  The dummy emitter
writes a perfect oracle stream used by the smoke test; it is only a scorer
fixture and never a production analyzer.

* Retrieval rows: {"query_id", "latency_ms", "results":[{"path","span_lines","symbol"}, ...]}
  or warmup rows {"phase":"warmup", "repo"|"query_id", "latency_ms"}.
  Recall@10 counts a hit when any of the first ten results matches an
  acceptable target by exact path, span_lines and symbol.  The warm p95 gate
  requires >=20 warmups per repository and nearest-rank p95 < 150 ms.
* Cross-language rows: {"pair_id", "verdict"} with verdict in
  Equal/Different/Unknown.  Every negative and positive ID must appear once.
  Any Equal on a negative is a false proof (gate: 0).  Positives must reach
  at least 90% Equal recall so abstaining on everything cannot pass.
* P58/P59 rows: {"diff_id", "blocked", "latency_ms"}.
  Negatives expected_label clean_negative must not be blocked (0 false
  blocks).  Positives expected_label duplicate_positive should be blocked;
  precision >= 0.95 and warm nearest-rank p95 < 300 ms after >=20 warmups
  per repository.
"""
from __future__ import annotations

import argparse
import collections
import gzip
import hashlib
import json
import math
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent
ARTIFACTS = {
    "repos.lock": 10,
    "retrieval_queries.jsonl.gz": 1000,
    "cross_lang_negatives.jsonl.gz": 200000,
    "cross_lang_positives.jsonl.gz": 2400,
    "p58_p59_manifest.json": 1120,
}
RETRIEVAL_RECALL_MIN = 0.90
RETRIEVAL_P95_MAX_MS = 150.0
WARMUPS_PER_REPO = 20
POSITIVE_RECALL_MIN = 0.90
P58_PRECISION_MIN = 0.95
P58_P95_MAX_MS = 300.0
FALSE_BLOCKS_MAX = 0


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def open_text(path: Path):
    if str(path).endswith(".gz"):
        return gzip.open(path, "rt", encoding="utf-8")
    return path.open("r", encoding="utf-8")


def rows(path: Path):
    with open_text(path) as fh:
        for line in fh:
            line = line.strip()
            if line:
                yield json.loads(line)


def check_manifest() -> dict:
    manifest_path = ROOT / "manifest_sha256.json"
    if not manifest_path.exists():
        raise SystemExit("manifest_sha256.json missing")
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    files = manifest.get("files", {})
    for name, expected_rows in ARTIFACTS.items():
        entry = files.get(name)
        if not entry:
            raise SystemExit(f"artifact not sealed: {name}")
        path = ROOT / name
        if not path.exists():
            raise SystemExit(f"artifact missing: {name}")
        data_size = path.stat().st_size
        if data_size != entry["bytes"]:
            raise SystemExit(f"byte size mismatch for {name}")
        if sha256_file(path) != entry["sha256"]:
            raise SystemExit(f"sha256 mismatch for {name}")
        if entry.get("rows") != expected_rows:
            raise SystemExit(f"row count mismatch for {name}")
    return manifest


def percentile_nearest_rank(values: list[float], q: float) -> float:
    if not values:
        return float("nan")
    ordered = sorted(values)
    rank = max(1, math.ceil(q * len(ordered)))
    return float(ordered[rank - 1])


def verify_corpus() -> dict:
    manifest = check_manifest()
    counts = {}
    for name, expected in ARTIFACTS.items():
        if name.endswith(".jsonl.gz"):
            n = sum(1 for _ in rows(ROOT / name))
        elif name == "repos.lock":
            n = len(json.loads((ROOT / name).read_text(encoding="utf-8")).get("repos", {}))
        else:
            m = json.loads((ROOT / name).read_text(encoding="utf-8"))
            n = m["counts"]["total_diffs"]
        if n != expected:
            raise SystemExit(f"row count mismatch in {name}: {n} != {expected}")
        counts[name] = n
    return {"verified": True, "files": counts,
            "manifest_sha256": sha256_file(ROOT / "manifest_sha256.json")}


def load_retrieval_targets() -> dict[str, dict]:
    targets = {}
    for row in rows(ROOT / "retrieval_queries.jsonl.gz"):
        targets[row["query_id"]] = row
    return targets


def _norm_span(span) -> list[int] | None:
    if isinstance(span, (list, tuple)) and len(span) == 2:
        try:
            return [int(span[0]), int(span[1])]
        except (TypeError, ValueError):
            return None
    return None


def _result_matches(result: dict, target: dict) -> bool:
    if result.get("path") != target.get("path"):
        return False
    if _norm_span(result.get("span_lines")) != _norm_span(target.get("span_lines")):
        return False
    return result.get("symbol") == target.get("symbol")


def score_retrieval(path: Path) -> dict:
    targets = load_retrieval_targets()
    seen = set()
    warmups = collections.Counter()
    latencies = []
    hits = 0
    hits_by_repo = collections.Counter()
    total_by_repo = collections.Counter()
    hits_by_dir = collections.Counter()
    total_by_dir = collections.Counter()
    for row in rows(path):
        phase = row.get("phase", "warmup" if row.get("warmup") else "query")
        if phase == "warmup":
            repo = row.get("repo")
            if repo is None:
                qid = row.get("query_id")
                if qid not in targets:
                    raise SystemExit("warmup row needs repo or known query_id")
                repo = targets[qid]["repo"]
            warmups[repo] += 1
            if not isinstance(row.get("latency_ms"), (int, float)):
                raise SystemExit("warmup row missing numeric latency_ms")
            continue
        qid = row.get("query_id")
        if qid not in targets:
            raise SystemExit(f"unknown query_id {qid!r}")
        if qid in seen:
            raise SystemExit(f"duplicate query_id {qid}")
        seen.add(qid)
        t = targets[qid]
        repo = t["repo"]
        direction = f"{t['draft_language']}->{t['target_language']}"
        total_by_repo[repo] += 1
        total_by_dir[direction] += 1
        results = row.get("results", row.get("retrieved", []))
        if not isinstance(results, list):
            raise SystemExit(f"results must be a list for {qid}")
        ok = False
        for cand in results[:10]:
            if isinstance(cand, dict):
                for acc in t["acceptable_targets"]:
                    if _result_matches(cand, acc):
                        ok = True
                        break
            if ok:
                break
        if ok:
            hits += 1
            hits_by_repo[repo] += 1
            hits_by_dir[direction] += 1
        lat = row.get("latency_ms")
        if not isinstance(lat, (int, float)):
            raise SystemExit(f"query row missing numeric latency_ms for {qid}")
        latencies.append(float(lat))
    if len(seen) != len(targets):
        raise SystemExit(f"incomplete retrieval predictions: {len(seen)}/{len(targets)}")
    missing_warm = {repo: max(0, WARMUPS_PER_REPO - warmups[repo]) for repo in set(targets[r]["repo"] for r in targets) if warmups[repo] < WARMUPS_PER_REPO}
    recall = hits / len(targets)
    per_repo = {
        repo: round(hits_by_repo[repo] / total_by_repo[repo], 6)
        for repo in sorted(total_by_repo)
    }
    macro = sum(per_repo.values()) / len(per_repo)
    p95 = percentile_nearest_rank(latencies, 0.95)
    per_dir = {
        d: round(hits_by_dir[d] / total_by_dir[d], 6) for d in sorted(total_by_dir)
    }
    passed = recall >= RETRIEVAL_RECALL_MIN and p95 < RETRIEVAL_P95_MAX_MS and not missing_warm
    return {
        "queries": len(targets),
        "hits": hits,
        "recall_at_10": round(recall, 6),
        "macro_recall_by_repo": round(macro, 6),
        "recall_by_repo": per_repo,
        "recall_by_direction": per_dir,
        "warmups_per_repo": {r: warmups[r] for r in sorted(total_by_repo)},
        "warmup_deficits": missing_warm,
        "p95_ms": round(p95, 6),
        "thresholds": {"recall_at_10_min": RETRIEVAL_RECALL_MIN,
                       "warm_p95_ms_max": RETRIEVAL_P95_MAX_MS,
                       "warmups_per_repo_min": WARMUPS_PER_REPO},
        "passed": bool(passed),
    }


def score_cross_lang(path: Path) -> dict:
    neg_ids = {row["pair_id"] for row in rows(ROOT / "cross_lang_negatives.jsonl.gz")}
    pos_ids = {row["pair_id"] for row in rows(ROOT / "cross_lang_positives.jsonl.gz")}
    all_ids = neg_ids | pos_ids
    seen = set()
    neg_counts = collections.Counter()
    pos_counts = collections.Counter()
    for row in rows(path):
        pid = row.get("pair_id")
        if pid not in all_ids:
            raise SystemExit(f"unknown pair_id {pid!r}")
        if pid in seen:
            raise SystemExit(f"duplicate pair_id {pid}")
        seen.add(pid)
        verdict = row.get("verdict")
        if verdict not in ("Equal", "Different", "Unknown"):
            raise SystemExit(f"invalid verdict {verdict!r}")
        if pid in neg_ids:
            neg_counts[verdict] += 1
        else:
            pos_counts[verdict] += 1
    if len(seen) != len(all_ids):
        raise SystemExit(f"incomplete cross-language predictions: {len(seen)}/{len(all_ids)}")
    false_proofs = neg_counts["Equal"]
    pos_recall = pos_counts["Equal"] / len(pos_ids)
    pos_abstention = pos_counts["Unknown"] / len(pos_ids)
    neg_abstention = neg_counts["Unknown"] / len(neg_ids)
    passed = false_proofs == 0 and pos_recall >= POSITIVE_RECALL_MIN
    return {
        "negatives": {"total": len(neg_ids), **dict(neg_counts),
                      "false_proofs": false_proofs,
                      "abstention_rate": round(neg_abstention, 6)},
        "positives": {"total": len(pos_ids), **dict(pos_counts),
                      "recall": round(pos_recall, 6),
                      "abstention_rate": round(pos_abstention, 6)},
        "thresholds": {"false_proofs_max": 0, "positive_recall_min": POSITIVE_RECALL_MIN},
        "passed": bool(passed),
    }


def score_p58p59(path: Path, mode: str = "combined") -> dict:
    manifest = json.loads((ROOT / "p58_p59_manifest.json").read_text(encoding="utf-8"))
    diffs: dict[str, dict] = {}
    for item in manifest["negative_diffs"]:
        diffs[item["diff_id"]] = {"label": "negative", "repo": item["repo"]}
    for item in manifest["positive_diffs"]:
        diffs[item["diff_id"]] = {"label": "positive", "repo": item["repo"]}
    seen = set()
    warmups = collections.Counter()
    warm_latencies = []
    p95_latencies = []
    tp = fp = fn = 0
    per_repo = collections.defaultdict(lambda: collections.Counter())
    repos = sorted({v["repo"] for v in diffs.values()})
    for row in rows(path):
        phase = row.get("phase", "warmup" if row.get("warmup") else "diff")
        if phase == "warmup":
            repo = row.get("repo")
            if repo not in repos:
                raise SystemExit(f"warmup row needs a known repo: {repo!r}")
            if not isinstance(row.get("latency_ms"), (int, float)):
                raise SystemExit("warmup row missing numeric latency_ms")
            warmups[repo] += 1
            continue
        did = row.get("diff_id")
        if did not in diffs:
            raise SystemExit(f"unknown diff_id {did!r}")
        if did in seen:
            raise SystemExit(f"duplicate diff_id {did}")
        seen.add(did)
        blocked = row.get("blocked")
        if not isinstance(blocked, bool):
            raise SystemExit(f"blocked must be boolean for {did}")
        lat = row.get("latency_ms")
        if not isinstance(lat, (int, float)):
            raise SystemExit(f"missing numeric latency_ms for {did}")
        p95_latencies.append(float(lat))
        info = diffs[did]
        repo = info["repo"]
        if info["label"] == "negative":
            if blocked:
                fp += 1
                per_repo[repo]["false_blocks"] += 1
            else:
                per_repo[repo]["true_negatives"] += 1
            per_repo[repo]["negatives"] += 1
        else:
            if blocked:
                tp += 1
                per_repo[repo]["true_positives"] += 1
            else:
                fn += 1
                per_repo[repo]["false_negatives"] += 1
            per_repo[repo]["positives"] += 1
    if len(seen) != len(diffs):
        raise SystemExit(f"incomplete P58/P59 predictions: {len(seen)}/{len(diffs)}")
    missing_warm = {repo: max(0, WARMUPS_PER_REPO - warmups[repo]) for repo in repos if warmups[repo] < WARMUPS_PER_REPO}
    precision = (tp / (tp + fp)) if (tp + fp) > 0 else (0.0 if fn == 0 else 0.0)
    # If there were no positive blocks and positives exist, precision is 0.
    recall = tp / (tp + fn) if (tp + fn) > 0 else 1.0
    p95 = percentile_nearest_rank(p95_latencies, 0.95)
    passed = (fp <= FALSE_BLOCKS_MAX and precision >= P58_PRECISION_MIN
              and p95 < P58_P95_MAX_MS and not missing_warm)
    return {
        "negatives": len(manifest["negative_diffs"]),
        "positives": len(manifest["positive_diffs"]),
        "true_positives": tp,
        "false_negatives": fn,
        "false_blocks": fp,
        "precision": round(precision, 6),
        "recall": round(recall, 6),
        "per_repo": {r: dict(per_repo[r]) for r in repos},
        "warmups_per_repo": {r: warmups[r] for r in repos},
        "warmup_deficits": missing_warm,
        "p95_ms": round(p95, 6),
        "thresholds": {"precision_min": P58_PRECISION_MIN,
                       "false_blocks_max": FALSE_BLOCKS_MAX,
                       "p95_ms_max": P58_P95_MAX_MS,
                       "warmups_per_repo_min": WARMUPS_PER_REPO},
        "passed": bool(passed),
    }


def emit_dummy(outdir: Path) -> dict:
    outdir.mkdir(parents=True, exist_ok=True)
    # retrieval perfect predictions with 20 warmups per repo
    ret_path = outdir / "retrieval_predictions.jsonl"
    queries = list(rows(ROOT / "retrieval_queries.jsonl.gz"))
    repos = sorted({q["repo"] for q in queries})
    with ret_path.open("w", encoding="utf-8") as fh:
        for repo in repos:
            for i in range(WARMUPS_PER_REPO):
                fh.write(json.dumps({"phase": "warmup", "repo": repo, "latency_ms": 1.0}) + "\n")
        for q in queries:
            fh.write(json.dumps({
                "query_id": q["query_id"], "results": q["acceptable_targets"][:10],
                "latency_ms": 5.0,
            }, separators=(",", ":")) + "\n")
    # cross-language perfect predictions
    cross_path = outdir / "cross_lang_predictions.jsonl"
    with cross_path.open("w", encoding="utf-8") as fh:
        for row in rows(ROOT / "cross_lang_negatives.jsonl.gz"):
            fh.write(json.dumps({"pair_id": row["pair_id"], "verdict": "Different"}, separators=(",", ":")) + "\n")
        for row in rows(ROOT / "cross_lang_positives.jsonl.gz"):
            fh.write(json.dumps({"pair_id": row["pair_id"], "verdict": "Equal"}, separators=(",", ":")) + "\n")
    # P58/P59 perfect predictions
    manifest = json.loads((ROOT / "p58_p59_manifest.json").read_text(encoding="utf-8"))
    p58_path = outdir / "p58p59_predictions.jsonl"
    repos58 = sorted({d["repo"] for d in manifest["negative_diffs"] + manifest["positive_diffs"]})
    with p58_path.open("w", encoding="utf-8") as fh:
        for repo in repos58:
            for i in range(WARMUPS_PER_REPO):
                fh.write(json.dumps({"phase": "warmup", "repo": repo, "latency_ms": 1.0}) + "\n")
        for d in manifest["negative_diffs"]:
            fh.write(json.dumps({"diff_id": d["diff_id"], "blocked": False, "latency_ms": 2.0}, separators=(",", ":")) + "\n")
        for d in manifest["positive_diffs"]:
            fh.write(json.dumps({"diff_id": d["diff_id"], "blocked": True, "latency_ms": 2.0}, separators=(",", ":")) + "\n")
    return {"outdir": str(outdir), "files": [str(ret_path), str(cross_path), str(p58_path)]}


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--verify-corpus", action="store_true")
    parser.add_argument("--retrieval", type=Path)
    parser.add_argument("--cross-lang", type=Path)
    parser.add_argument("--p58p59", "--p58-p59", dest="p58p59", type=Path)
    parser.add_argument("--emit-dummy", type=Path)
    args = parser.parse_args(argv)
    actions = [args.verify_corpus, args.retrieval, args.cross_lang, args.p58p59, args.emit_dummy]
    if not any(actions):
        parser.print_help()
        return 2
    result = {}
    ok = True
    if args.verify_corpus:
        result["verify_corpus"] = verify_corpus()
    if args.retrieval:
        check_manifest()
        result["retrieval"] = score_retrieval(args.retrieval)
        ok = ok and result["retrieval"]["passed"]
    if args.cross_lang:
        check_manifest()
        result["cross_lang"] = score_cross_lang(args.cross_lang)
        ok = ok and result["cross_lang"]["passed"]
    if args.p58p59:
        check_manifest()
        result["p58p59"] = score_p58p59(args.p58p59)
        ok = ok and result["p58p59"]["passed"]
    if args.emit_dummy:
        result["emit_dummy"] = emit_dummy(args.emit_dummy)
    print(json.dumps(result, indent=2, sort_keys=True))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
