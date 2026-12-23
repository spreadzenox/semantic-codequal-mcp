#!/usr/bin/env python3
"""Run the M1.5 latency benchmark against a built sci executable on Linux."""

import argparse
import json
import math
from pathlib import Path
import resource
import subprocess
import tempfile
from time import perf_counter

from acceptance import git, init


def workload(root):
    for package in range(52):
        source = ['"""Pricing and inventory helpers for one product category."""\n']
        for field in range(20):
            serial = package * 20 + field
            source.append(f"""
def adjust_{field}(items, multiplier):
    total = {serial + 100}
    for item in items:
        if item > {serial + 10}:
            total += item * multiplier
    return total
""")
        (root / f"category_{package:02}.py").write_text("".join(source))
    (root / ".sci-gate.toml").write_text(
        'version = 1\nmode = "advisory"\nfast_timeout_ms = 10000\n'
    )
    git(root, "add", ".")
    git(root, "commit", "-qm", "fixture")
    return git(root, "rev-parse", "HEAD")


def sample(binary, root, tool, arguments):
    start = perf_counter()
    run = subprocess.run(
        [str(binary), "--repo-root", str(root), tool, "--input", "-", "--json"],
        input=json.dumps({"repo": "app", **arguments}), text=True, capture_output=True, timeout=15,
    )
    elapsed = (perf_counter() - start) * 1000
    if run.returncode != 0:
        raise RuntimeError((run.returncode, run.stdout, run.stderr))
    value = json.loads(run.stdout)
    return elapsed, value


def summarize(series):
    delays = sorted(elapsed for elapsed, _ in series)
    return {
        "n": len(delays),
        **{f"p{q}_ms": round(delays[math.ceil(q / 100 * len(delays)) - 1], 2) for q in (50, 95, 99)},
        "timeouts": sum(result["reason"]["code"] == "TIMEOUT" for _, result in series),
        "unknown": sum(result["verdict"] == "UNKNOWN" for _, result in series),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("sci", type=Path)
    parser.add_argument("--samples", type=int, default=300)
    parser.add_argument("--cold-samples", type=int, default=10)
    parser.add_argument("--warmups", type=int, default=5)
    opts = parser.parse_args()
    binary = opts.sci.resolve()
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory) / "fixture"
        root.mkdir()
        init(root)
        revision = workload(root)
        cold, index = [], []
        for i in range(opts.cold_samples):
            repo = Path(directory) / f"cold-{i}"
            git(root, "clone", "-q", "--local", str(root), str(repo))
            cold.append(sample(binary, repo, "get-analysis-coverage", {}))
            index.append(sample(binary, repo, "index-repository", {"head": revision}))
        latest = index[-1][1]
        assert latest["data"]["indexed_functions"] >= 1000, latest
        snapshot = sample(binary, root, "index-repository", {"head": revision})[1]["snapshot_id"]
        hot = [sample(binary, root, "get-analysis-coverage", {"snapshot_id": snapshot})
               for _ in range(opts.samples + opts.warmups)][opts.warmups:]
        assert all(result["cache_state"] == "HIT" for _, result in hot)
        for i in range(3):
            path = root / f"category_{i:02}.py"
            source = path.read_text()
            path.write_text(source.replace(f"total = {i * 20 + 100}\n", f"total = {i * 20 + 5000}\n", 1))
        sample(binary, root, "update-index", {"base": revision, "head": "WORKTREE"})
        warm_diff = [sample(binary, root, "check-diff", {"base": revision, "head": "WORKTREE"})
                     for _ in range(opts.samples + opts.warmups)][opts.warmups:]
        output = {
            "functions": latest["data"]["indexed_functions"],
            "diff_files": 3,
            "changed_lines": 3,
            "initial_index": summarize(index),
            "cold_read": summarize(cold),
            "warm_read": summarize(hot),
            "warm_diff": summarize(warm_diff),
            "peak_child_rss_kib": resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss,
        }
        print(json.dumps(output, indent=2))


if __name__ == "__main__":
    main()
