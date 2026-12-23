"""Peak memory and wall time of the repository-wide calls, per depth, on one repository.

For each depth, on a fresh clone and with one process per call, as the command line does:

1. `index_repository`, repeated until the index is complete (at depth 2 this encodes
   every function: the time of a first index);
2. `find_duplicates` over the repository, twice: the first call after an index, then
   a second one.

The peak resident memory is that of each `sci` process, read from the kernel when the
process ends.

    python bench/depth_eval/memory.py --sci <sci> --models <dir> \
        --repos-dir ~/.cache/sci_oss_repos --out memory.json [--repo sqlglot] [--vectors DIR]

With `--vectors`, the vectors of the depth-2 index are saved there right after the index,
for the other scripts to start from.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
from pathlib import Path

from run import clone, python_lines


def measured(binary, root, tool, payload, env):
    """One CLI call through a wrapper process whose only child is `sci`, so that the
    kernel's peak for its children is the peak of that call: (answer, seconds, MB)."""
    wrapper = (
        "import json,resource,subprocess,sys,time\n"
        "b=time.monotonic()\n"
        "p=subprocess.run(sys.argv[1:],input=sys.stdin.read(),capture_output=True,text=True)\n"
        "peak=resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss/1024\n"
        "print(json.dumps({'seconds':time.monotonic()-b,'peak_rss_mb':peak,'code':p.returncode,'out':p.stdout}))\n"
    )
    run = subprocess.run(
        ["python3", "-c", wrapper, str(binary), "--repo-root", str(root), tool, "--input", "-", "--json"],
        input=json.dumps(payload),
        capture_output=True,
        text=True,
        env=env,
    )
    try:
        outer = json.loads(run.stdout)
        answer = json.loads(outer["out"]) if outer["out"].strip() else {}
    except (ValueError, KeyError):
        return {}, None, None
    return answer, outer["seconds"], outer["peak_rss_mb"]


def learned(answer):
    return (answer.get("data") or {}).get("ml") or {}


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--sci", required=True, type=Path)
    parser.add_argument("--models", required=True, type=Path)
    parser.add_argument("--repos-dir", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--repo", default="sqlglot")
    parser.add_argument("--depths", nargs="*", type=int, default=[0, 1, 2])
    parser.add_argument("--work", type=Path)
    parser.add_argument("--vectors", type=Path)
    args = parser.parse_args(argv)

    work = args.work or args.out.parent / (args.out.stem + ".work")
    work.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, SCI_MODEL_DIR=str(args.models))
    env.pop("SCI_EMBEDDINGS", None)
    env.pop("SCI_DEPTH", None)
    report = {"sci": str(args.sci), "repo": args.repo, "depths": {}}
    for depth in args.depths:
        root = work / f"{args.repo}-memory-depth{depth}"
        clone(args.repos_dir / args.repo, root, 10000)
        report["python_lines"] = python_lines(root)
        cell = report["depths"].setdefault(str(depth), {})
        # A first index at depth 2 may need several calls: each one continues the last.
        seconds, peak, calls, complete = 0.0, 0.0, 0, False
        while calls < 12 and not complete:
            answer, took, rss = measured(
                args.sci, root, "index-repository", {"repo": "app", "head": "HEAD", "depth": depth, "timeout_ms": 600000}, env
            )
            calls += 1
            seconds += took or 0.0
            peak = max(peak, rss or 0.0)
            vectors = learned(answer).get("vectors")
            complete = answer.get("verdict") == "PASS" and (depth < 2 or bool((vectors or {}).get("complete")))
        cell["index"] = {"seconds": seconds, "peak_rss_mb": peak, "calls": calls, "complete": complete}
        if args.vectors and depth == 2 and complete:
            (args.vectors / args.repo).mkdir(parents=True, exist_ok=True)
            for vectors in (root / ".git" / "sci-v1").glob("vectors-*.bin"):
                shutil.copy(vectors, args.vectors / args.repo / vectors.name)
        cell["find_duplicates"] = []
        for _ in range(2):
            answer, took, rss = measured(
                args.sci, root, "find-duplicates", {"repo": "app", "depth": depth, "limit": 100, "timeout_ms": 600000}, env
            )
            summary = learned(answer).get("probable_duplicates_summary") or {}
            cell["find_duplicates"].append(
                {
                    "seconds": took,
                    "peak_rss_mb": rss,
                    "verdict": answer.get("verdict"),
                    "candidate_pairs": summary.get("candidate_pairs"),
                    "scored_pairs": summary.get("scored_pairs"),
                    "complete": summary.get("complete"),
                }
            )
        print(depth, json.dumps(cell), flush=True)
        args.out.write_text(json.dumps(report, indent=1, sort_keys=True) + "\n")
        shutil.rmtree(root, ignore_errors=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
