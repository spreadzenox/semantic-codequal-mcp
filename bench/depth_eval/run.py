"""Measure what each `depth` buys and what it costs, on real Python repositories.

The three repositories are those of `bench/agent_ab_oss` (sqlglot, rich, peewee, pinned
by `repos.lock`). `drafts.json` holds every distinct change the benchmark's agents wrote
for the Python tasks, plus the reference and naive solutions: drafts that re-implement a
helper the repository already has, drafts that call it, cost drafts and controls.

For each repository and each depth, on a fresh clone:

1. `index_repository`, repeated until the index is complete: wall time, and at depth 2
   the encoding of every function.
2. For each reuse draft, written at the path its task names:
   `find_existing_implementation` (rank of the helper the task expects),
   `compare_chunks` against that helper (calibrated probability and decision),
   `check_diff` (verdict, and whether the advisory probable duplicates name the helper).
3. For each cost and control draft: `estimate_resource_cost` on each of its functions
   and `check_diff`.
4. `find_duplicates` over the repository.

Usage:

    python bench/depth_eval/run.py --sci target/release/sci --models ~/.local/share/sci/models \
        --repos-dir ~/.cache/sci_oss_repos --out report.json

Nothing here reads a network. The clones live under `--work` (default: a directory next
to the report) and are removed at the end unless `--keep` is given.
"""

from __future__ import annotations

import argparse
import ast
import contextlib
import json
import os
import shutil
import statistics
import subprocess
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPOS = ("sqlglot", "rich", "peewee")
RANKS = (1, 5, 10)


def sci(binary, root, tool, payload, env, timeout=1200):
    """One CLI call: (response, wall milliseconds)."""
    begin = time.monotonic()
    try:
        run = subprocess.run(
            [str(binary), "--repo-root", str(root), tool, "--input", "-", "--json"],
            input=json.dumps(payload),
            env=env,
            capture_output=True,
            text=True,
            timeout=timeout,
        )
        text, error = run.stdout, run.stderr[-400:]
    except subprocess.TimeoutExpired:
        text, error = "", "harness timeout"
    wall = (time.monotonic() - begin) * 1000.0
    try:
        return json.loads(text), wall
    except json.JSONDecodeError:
        return {"error": error or text[-400:]}, wall


def git(root, *args):
    return subprocess.run(["git", "-C", str(root), *args], check=True, capture_output=True, text=True).stdout


def clone(source, target, fast_ms):
    shutil.rmtree(target, ignore_errors=True)
    subprocess.run(["git", "clone", "-q", str(source), str(target)], check=True)
    # The widest interactive budget the policy allows: quality is measured apart from
    # the default 3 s budget, and every latency is reported.
    (target / ".sci-gate.toml").write_text(f"version = 1\nfast_timeout_ms = {fast_ms}\n")
    git(target, "add", ".sci-gate.toml")
    git(target, "-c", "user.email=bench@localhost", "-c", "user.name=bench", "commit", "-qm", "bench policy")


def python_lines(root):
    total = 0
    for name in git(root, "ls-files", "*.py").splitlines():
        with contextlib.suppress(OSError):
            total += (root / name).read_bytes().count(b"\n")
    return total


def functions(code):
    """(name, start byte, end byte) of every function of a draft, outermost first."""
    try:
        tree = ast.parse(code)
    except SyntaxError:
        return []
    lines = code.splitlines(keepends=True)
    starts = [0]
    for line in lines:
        starts.append(starts[-1] + len(line.encode()))
    found = []
    for node in ast.walk(tree):
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            first = min([node.lineno] + [d.lineno for d in node.decorator_list])
            found.append((node.name, starts[first - 1], starts[node.end_lineno]))
    return sorted(found, key=lambda f: (f[1], -f[2]))


def helper_span(root, draft):
    lines = (root / draft["helper_file"]).read_text().splitlines(keepends=True)
    start = sum(len(x.encode()) for x in lines[: draft["helper_start_line"] - 1])
    end = sum(len(x.encode()) for x in lines[: draft["helper_end_line"]])
    return start, end


def helper_rank(response, draft):
    """Rank of the expected helper among the candidates that are not the draft itself.

    The draft is already written and indexed when the question is asked, so its own
    functions come back first: an agent does not need to be told that its code exists.
    """
    rank = 0
    for candidate in response.get("similar_candidates") or []:
        path = (candidate.get("location") or {}).get("path", "")
        identity = candidate.get("id", "")
        if candidate.get("name") == draft["helper_name"] or (
            path == draft["helper_file"] and f"::{draft['helper_name']}#" in identity
        ):
            return rank + 1
        if path != draft["target_file"]:
            rank += 1
    return None


def names_helper(findings, draft, span):
    """Best probable duplicate that pairs the draft's file with the expected helper."""
    best = None
    for finding in findings or []:
        sides = [finding.get("left") or {}, finding.get("right") or {}]
        paths = {side.get("path") for side in sides}
        if draft["target_file"] not in paths:
            continue
        for side in sides:
            if (
                side.get("path") == draft["helper_file"]
                and side.get("start_byte", 0) < span[1]
                and side.get("end_byte", 0) > span[0]
                and (best is None or finding["p_duplicate"] > best["p_duplicate"])
            ):
                best = finding
    return best


def nearest_helper(report, draft, span):
    """The expected helper among the nearest existing functions of the draft's functions:
    {rank, cosine, called, p_duplicate, review}, best rank first. `review` says the
    draft's function uses none of its nearest functions, which is what sci points out."""
    best = None
    for function in (report or {}).get("functions") or []:
        if (function.get("function") or {}).get("path") != draft["target_file"]:
            continue
        for rank, item in enumerate(function.get("nearest") or [], 1):
            where = item.get("location") or {}
            if (
                where.get("path") == draft["helper_file"]
                and where.get("start_byte", 0) < span[1]
                and where.get("end_byte", 0) > span[0]
                and (best is None or rank < best["rank"])
            ):
                best = {
                    "rank": rank,
                    "review": not function.get("uses_one"),
                    **{k: item.get(k) for k in ("cosine", "called", "p_duplicate")},
                }
    return best


def review(report):
    """Highest similarity among the changed functions sci asks to review (those that
    use none of their nearest existing functions); None when it asks for none."""
    values = [
        function["nearest"][0]["cosine"]
        for function in (report or {}).get("functions") or []
        if not function.get("uses_one") and function.get("nearest")
    ]
    return max(values) if values else None


def ml(response):
    return (response.get("data") or {}).get("ml") or {}


def surest(response):
    """Highest duplicate probability of an answer: the model of the depth asked, or the
    depth-1 model that answers beside an abstention of depth 2."""
    pair = ml(response)
    return max(pair.get("p_duplicate") or 0, (pair.get("depth1") or {}).get("p_duplicate") or 0)


def unique(drafts, keep):
    seen, out = set(), []
    for draft in drafts:
        key = (draft["task_id"], draft["code"])
        if keep(draft) and key not in seen:
            seen.add(key)
            out.append(draft)
    return out


def refresh(binary, root, env, depth):
    """What an agent does after an edit: `update_index` from HEAD to the working tree."""
    out, wall = sci(binary, root, "update-index", {"repo": "app", "base": "HEAD", "head": "WORKTREE", "depth": depth}, env)
    return out, wall


def reuse_row(binary, root, env, depth, draft):
    target = root / draft["target_file"]
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(draft["code"])
    try:
        span = helper_span(root, draft)
        updated, updated_ms = refresh(binary, root, env, depth)
        found, found_ms = sci(
            binary,
            root,
            "find-existing-implementation",
            {"repo": "app", "query": {"source": draft["code"], "language": "python"}, "limit": 10, "depth": depth},
            env,
        )
        # The draft's function closest to the helper, by the calibrated probability.
        compared, compared_ms = {}, 0.0
        for _, start, end in functions(draft["code"]) or [("", 0, len(draft["code"].encode()))]:
            out, wall = sci(
                binary,
                root,
                "compare-chunks",
                {
                    "repo": "app",
                    "left": {"path": draft["target_file"], "start_byte": start, "end_byte": end},
                    "right": {"path": draft["helper_file"], "start_byte": span[0], "end_byte": span[1]},
                    "depth": depth,
                },
                env,
            )
            compared_ms += wall
            if not compared or surest(out) > surest(compared):
                compared = out
        checked, checked_ms = sci(
            binary, root, "check-diff", {"repo": "app", "base": "HEAD", "head": "WORKTREE", "depth": depth}, env
        )
    finally:
        target.unlink(missing_ok=True)
    pair = ml(compared)
    hit = names_helper(ml(checked).get("probable_duplicates"), draft, span)
    near = nearest_helper(ml(checked).get("nearest_existing"), draft, span)
    return {
        "task_id": draft["task_id"],
        "label": draft["label"],
        "duplicates": bool(draft["duplicates"]),
        "rank": helper_rank(found, draft),
        "find_verdict": found.get("verdict"),
        "find_reason": (found.get("reason") or {}).get("code"),
        "find_ms": found_ms,
        "update_ms": updated_ms,
        "update_vectors": ml(updated).get("vectors"),
        "functions": len(functions(draft["code"])),
        "find_depth": ml(found).get("depth"),
        "g3": (found.get("data") or {}).get("g3") or ml(found).get("g3"),
        "compare_verdict": compared.get("verdict"),
        "compare_ms": compared_ms,
        "p_duplicate": pair.get("p_duplicate"),
        "is_duplicate": pair.get("is_duplicate"),
        "abstained": pair.get("abstained"),
        "compare_reason": pair.get("reason"),
        # At depth 2, what the depth-1 model says beside an abstention.
        "depth1_is_duplicate": (pair.get("depth1") or {}).get("is_duplicate"),
        "depth1_p_duplicate": (pair.get("depth1") or {}).get("p_duplicate"),
        "check_verdict": checked.get("verdict"),
        "check_reason": (checked.get("reason") or {}).get("code"),
        "check_ms": checked_ms,
        "probable_duplicates": len(ml(checked).get("probable_duplicates") or []),
        "helper_named": hit and {k: hit.get(k) for k in ("p_duplicate", "decided", "is_duplicate", "reason")},
        "helper_nearest": near,
        "review_cosine": review(ml(checked).get("nearest_existing")),
    }


def cost_row(binary, root, env, depth, draft):
    name = draft.get("target_file") or "sci_depth_eval_draft.py"
    target = root / name
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(draft["code"])
    estimates = []
    try:
        updated, updated_ms = refresh(binary, root, env, depth)
        for function, start, end in functions(draft["code"]):
            out, wall = sci(
                binary,
                root,
                "estimate-resource-cost",
                {"repo": "app", "target": {"path": name, "start_byte": start, "end_byte": end}, "depth": depth},
                env,
            )
            data = out.get("data") or {}
            estimates.append(
                {
                    "function": function,
                    "verdict": out.get("verdict"),
                    "reason": (out.get("reason") or {}).get("code"),
                    "ms": wall,
                    "cpu": (data.get("cpu") or {}).get("class"),
                    "ml_cost": {
                        k: (ml(out).get("cost") or {}).get(k)
                        for k in (
                            "verdict",
                            "eligible_alert",
                            "opaque_dominant",
                            "prob_already_optimal",
                            "cpu_class",
                            "peak_class",
                            "reason",
                        )
                    }
                    if ml(out).get("cost")
                    else None,
                    "ml_hotspot": ml(out).get("hotspot"),
                    "ml_reason": ml(out).get("reason"),
                }
            )
        checked, checked_ms = sci(
            binary, root, "check-diff", {"repo": "app", "base": "HEAD", "head": "WORKTREE", "depth": depth}, env
        )
    finally:
        target.unlink(missing_ok=True)
    return {
        "task_id": draft["task_id"],
        "label": draft["label"],
        "category": draft["category"],
        "regressions": draft.get("regressions"),
        "update_ms": updated_ms,
        "functions": len(functions(draft["code"])),
        "costly": draft["category"] == "sql_cost" and (draft["label"] == "naive" or bool(draft.get("regressions"))),
        "estimates": estimates,
        "check_verdict": checked.get("verdict"),
        "check_reason": (checked.get("reason") or {}).get("code"),
        "check_ms": checked_ms,
        "probable_duplicates": len(ml(checked).get("probable_duplicates") or []),
        "review_cosine": review(ml(checked).get("nearest_existing")),
    }


def index(binary, root, env, depth):
    """Index until complete: total wall seconds and the last response."""
    total, calls, last = 0.0, 0, {}
    while calls < 12:
        last, wall = sci(
            binary, root, "index-repository", {"repo": "app", "head": "HEAD", "depth": depth, "timeout_ms": 600000}, env
        )
        total += wall / 1000.0
        calls += 1
        vectors = ml(last).get("vectors")
        if not vectors or vectors.get("complete") or not vectors.get("encoded_now"):
            break
    return {
        "seconds": total,
        "calls": calls,
        "verdict": last.get("verdict"),
        "functions": (last.get("data") or {}).get("indexed_functions"),
        "vectors": ml(last).get("vectors"),
        "depth": ml(last).get("depth"),
    }


def median(values):
    values = [v for v in values if v is not None]
    return statistics.median(values) if values else None


def percentile(values, q):
    values = sorted(v for v in values if v is not None)
    return values[min(len(values) - 1, int(q * len(values)))] if values else None


def summarize(report):
    summary = {}
    for depth, runs in report["depths"].items():
        reuse = [row for run in runs.values() for row in run["reuse"]]
        cost = [row for run in runs.values() for row in run["cost"]]
        # A run whose vectors were copied from an earlier index says nothing of its speed.
        timed = [run for run in runs.values() if not run["index"].get("seeded")]
        lines = sum(run["python_lines"] for run in timed)
        seconds = sum(run["index"]["seconds"] for run in timed)

        def said(rows):
            return {
                "duplicate": sum(1 for r in rows if r["is_duplicate"] is True),
                "not_duplicate": sum(1 for r in rows if r["is_duplicate"] is False),
                "no_answer": sum(1 for r in rows if r["is_duplicate"] is None),
                # Among the pairs with no answer, those the depth-1 model calls duplicates.
                "no_answer_depth1_duplicate": sum(
                    1 for r in rows if r["is_duplicate"] is None and r.get("depth1_is_duplicate") is True
                ),
            }

        def ranked(rows):
            return [sum(1 for r in rows if r["rank"] and r["rank"] <= k) for k in RANKS]

        duplicating = [r for r in reuse if r["duplicates"]]
        clean = [r for r in reuse if not r["duplicates"]]
        controls = [r for r in cost if r["category"] == "control"]
        estimates = [e for row in cost for e in row["estimates"]]
        summary[depth] = {
            "index_seconds": seconds,
            "python_lines": lines,
            "index_seeded": sorted(name for name, run in runs.items() if run["index"].get("seeded")),
            "index_seconds_per_100k_lines": seconds * 100000 / lines if lines else None,
            "reuse_drafts": len(reuse),
            "helper_top_1_5_10": ranked(reuse),
            "helper_top_1_5_10_duplicating": ranked(duplicating),
            "helper_top_1_5_10_clean": ranked(clean),
            "update_ms_median": median(r["update_ms"] for r in reuse + cost),
            "update_ms_p90": percentile([r["update_ms"] for r in reuse + cost], 0.9),
            "update_ms_per_function_median": median(r["update_ms"] / r["functions"] for r in reuse + cost if r["functions"]),
            "find_ms_median": median(r["find_ms"] for r in reuse),
            "find_ms_p90": percentile([r["find_ms"] for r in reuse], 0.9),
            "compare_ms_median": median(r["compare_ms"] for r in reuse),
            "check_ms_median": median(r["check_ms"] for r in reuse + cost),
            "check_ms_p90": percentile([r["check_ms"] for r in reuse + cost], 0.9),
            "check_verdicts": {
                verdict: sum(1 for r in reuse + cost if r["check_verdict"] == verdict)
                for verdict in sorted({str(r["check_verdict"]) for r in reuse + cost})
            },
            "duplicating_drafts": len(duplicating),
            # compare_chunks, asked whether the draft and the helper are duplicates.
            "duplicating_compare": said(duplicating),
            "duplicating_helper_named_by_check_diff": sum(1 for r in duplicating if r["helper_named"]),
            "duplicating_warned_or_named": sum(
                1 for r in duplicating if r["helper_named"] or r["check_verdict"] in ("WARN", "FAIL")
            ),
            "clean_drafts": len(clean),
            "clean_compare": said(clean),
            "clean_helper_named_by_check_diff": sum(1 for r in clean if r["helper_named"]),
            # check_diff at depth 2 asks to review a changed function that uses none of
            # its nearest existing functions.
            "duplicating_review_names_helper": sum(
                1 for r in duplicating if r["helper_nearest"] and r["helper_nearest"]["review"]
            ),
            "duplicating_review_helper_first": sum(
                1
                for r in duplicating
                if r["helper_nearest"] and r["helper_nearest"]["review"] and r["helper_nearest"]["rank"] == 1
            ),
            "duplicating_review_any": sum(1 for r in duplicating if r["review_cosine"] is not None),
            "clean_review_any": sum(1 for r in clean if r["review_cosine"] is not None),
            "clean_review_cosines": sorted(r["review_cosine"] for r in clean if r["review_cosine"] is not None),
            "duplicating_review_cosines": sorted(
                r["helper_nearest"]["cosine"] for r in duplicating if r["helper_nearest"] and r["helper_nearest"]["review"]
            ),
            "control_drafts": len(controls),
            "control_with_probable_duplicates": sum(1 for r in controls if r["probable_duplicates"]),
            "control_review_any": sum(1 for r in controls if r["review_cosine"] is not None),
            "control_review_cosines": sorted(r["review_cosine"] for r in controls if r["review_cosine"] is not None),
            "cost_review_any": sum(1 for r in cost if r["category"] != "control" and r["review_cosine"] is not None),
            "cost_functions": len(estimates),
            "cost_ml_answers": sum(1 for e in estimates if e["ml_cost"]),
            "costly_drafts": sum(1 for r in cost if r["costly"]),
            "costly_flagged_by_gate": sum(1 for r in cost if r["costly"] and r["check_verdict"] in ("WARN", "FAIL")),
            "costly_ml_alert": sum(
                1 for r in cost if r["costly"] and any((e["ml_cost"] or {}).get("eligible_alert") for e in r["estimates"])
            ),
            "other_cost_drafts": sum(1 for r in cost if not r["costly"]),
            "other_flagged_by_gate": sum(1 for r in cost if not r["costly"] and r["check_verdict"] in ("WARN", "FAIL")),
            "other_ml_alert": sum(
                1 for r in cost if not r["costly"] and any((e["ml_cost"] or {}).get("eligible_alert") for e in r["estimates"])
            ),
            "cost_ms_median": median(e["ms"] for e in estimates),
            "find_duplicates": {name: run["find_duplicates"] for name, run in runs.items()},
        }
    return summary


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--sci", required=True, type=Path)
    parser.add_argument("--models", required=True, type=Path)
    parser.add_argument("--repos-dir", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--work", type=Path)
    parser.add_argument("--repos", nargs="*", default=list(REPOS))
    parser.add_argument("--depths", nargs="*", type=int, default=[0, 1, 2])
    parser.add_argument("--fast-ms", type=int, default=10000)
    parser.add_argument("--limit", type=int, help="first N drafts of each kind per repository")
    parser.add_argument("--keep", action="store_true")
    parser.add_argument("--resume", action="store_true", help="keep the runs already in --out")
    parser.add_argument(
        "--vectors", type=Path, help="per-repository encoder vectors, saved after an index and reused by the next"
    )
    args = parser.parse_args(argv)

    drafts = json.loads((HERE / "drafts.json").read_text())
    work = args.work or args.out.parent / (args.out.stem + ".work")
    work.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, SCI_MODEL_DIR=str(args.models))
    env.pop("SCI_EMBEDDINGS", None)
    env.pop("SCI_DEPTH", None)
    report = {"sci": str(args.sci), "models": str(args.models), "fast_timeout_ms": args.fast_ms, "depths": {}}
    if args.resume and args.out.exists():
        report["depths"] = json.loads(args.out.read_text())["depths"]
    for depth in args.depths:
        runs = report["depths"].setdefault(str(depth), {})
        for name in args.repos:
            if name in runs:
                continue
            root = work / f"{name}-depth{depth}"
            clone(args.repos_dir / name, root, args.fast_ms)
            run = {"python_lines": python_lines(root), "commit": git(root, "rev-parse", "HEAD~1").strip()}
            saved = sorted((args.vectors / name).glob("vectors-*.bin")) if args.vectors and depth == 2 else []
            store = root / ".git" / "sci-v1"
            for vectors in saved:
                store.mkdir(exist_ok=True)
                shutil.copy(vectors, store / vectors.name)
            run["index"] = index(args.sci, root, env, depth)
            run["index"]["seeded"] = bool(saved)
            if args.vectors and depth == 2 and not saved:
                (args.vectors / name).mkdir(parents=True, exist_ok=True)
                for vectors in store.glob("vectors-*.bin"):
                    shutil.copy(vectors, args.vectors / name / vectors.name)
            print(depth, name, "index", json.dumps(run["index"]), flush=True)
            mine = [d for d in drafts if d["repo"] == name]
            reuse = unique(mine, lambda d: d["category"] == "reuse")[: args.limit]
            cost = unique(mine, lambda d: d["category"] != "reuse")[: args.limit]
            run["reuse"] = [reuse_row(args.sci, root, env, depth, d) for d in reuse]
            print(depth, name, "reuse", len(run["reuse"]), flush=True)
            run["cost"] = [cost_row(args.sci, root, env, depth, d) for d in cost]
            print(depth, name, "cost", len(run["cost"]), flush=True)
            refresh(args.sci, root, env, depth)
            found, wall = sci(
                args.sci, root, "find-duplicates", {"repo": "app", "limit": 50, "depth": depth, "timeout_ms": 600000}, env
            )
            run["find_duplicates"] = {
                "seconds": wall / 1000.0,
                "verdict": found.get("verdict"),
                "reason": (found.get("reason") or {}).get("code"),
                "deterministic": len((found.get("data") or {}).get("findings") or []),
                "deterministic_truncated": (found.get("data") or {}).get("truncated"),
                "probable_duplicates": len(ml(found).get("probable_duplicates") or []),
                "summary": ml(found).get("probable_duplicates_summary"),
                "top": (ml(found).get("probable_duplicates") or [])[:10],
            }
            print(depth, name, "find_duplicates", json.dumps(run["find_duplicates"])[:300], flush=True)
            runs[name] = run
            args.out.write_text(json.dumps(report, indent=1, sort_keys=True) + "\n")
            if not args.keep:
                shutil.rmtree(root, ignore_errors=True)
    report["summary"] = summarize(report)
    args.out.write_text(json.dumps(report, indent=1, sort_keys=True) + "\n")
    print(json.dumps(report["summary"], indent=1, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
