"""Time one edit as an agent lives it: a long-running MCP server, one draft after another.

`run.py` starts a new `sci` process for every call, so each of its timings includes the
start of the process and, at depth 2, the loading of the encoder. An agent talks to one
server for a whole session. This script starts `sci mcp serve` once per repository and
depth, keeps the servers of a repository alive together, and for each reuse draft of
`drafts.json` does, at each depth in turn, what the agent does after writing a function:

1. `update_index` from HEAD to the working tree,
2. `find_existing_implementation` on the draft,
3. `check_diff` from HEAD to the working tree.

The first draft of a server is reported apart (`first`): it pays the loading of the
models. The others are the `warm` timings. What a depth adds is the difference to depth 0
taken draft by draft, a few seconds apart, because the load of a shared machine drifts.

    python bench/depth_eval/latency.py --sci <sci> --models <dir> \
        --repos-dir ~/.cache/sci_oss_repos --out latency.json [--vectors DIR]
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import time
from pathlib import Path

from mcp_check import Server
from run import HERE, REPOS, clone, functions, index, median, percentile, unique

STEPS = ("update_index", "find_existing_implementation", "check_diff")


def call(server, tool, arguments):
    begin = time.monotonic()
    reply = server.request("tools/call", {"name": tool, "arguments": arguments})
    wall = (time.monotonic() - begin) * 1000.0
    result = reply.get("result") or {}
    text = "".join(block.get("text", "") for block in result.get("content") or [])
    read = json.loads(text) if text.strip().startswith("{") else {}
    return read, wall


def one(server, root, draft, depth):
    target = root / draft["target_file"]
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(draft["code"])
    try:
        span = {"repo": ".", "base": "HEAD", "head": "WORKTREE", "depth": depth}
        query = {
            "repo": ".",
            "query": {"source": draft["code"], "language": "python"},
            "limit": 10,
            "depth": depth,
        }
        row = {"task_id": draft["task_id"], "label": draft["label"], "functions": len(functions(draft["code"])) or 1}
        for tool, arguments in zip(STEPS, (span, query, span), strict=True):
            read, wall = call(server, tool, arguments)
            row[tool] = wall
            row[tool + "_verdict"] = read.get("verdict")
        row["total"] = sum(row[tool] for tool in STEPS)
        return row
    finally:
        target.unlink(missing_ok=True)


def peak_rss_mb(pid):
    """Peak resident memory of the server so far (Linux), else None."""
    try:
        for line in Path(f"/proc/{pid}/status").read_text().splitlines():
            if line.startswith("VmHWM:"):
                return int(line.split()[1]) / 1024.0
    except OSError:
        pass
    return None


def summarize(report):
    summary = {}
    for depth, runs in report["depths"].items():
        warm = [row for run in runs.values() for row in run["warm"]]
        first = [run["first"] for run in runs.values() if run["first"]]
        summary[depth] = {
            "drafts": len(warm) + len(first),
            "server_peak_rss_mb": {name: run["server_peak_rss_mb"] for name, run in runs.items()},
            "first_total_ms_median": median(row["total"] for row in first),
            "warm_total_ms_median": median(row["total"] for row in warm),
            "warm_total_ms_p90": percentile([row["total"] for row in warm], 0.9),
            "warm_total_ms_per_function_median": median(row["total"] / row["functions"] for row in warm),
            **{f"warm_{tool}_ms_median": median(row[tool] for row in warm) for tool in STEPS},
            **{f"warm_{tool}_ms_p90": percentile([row[tool] for row in warm], 0.9) for tool in STEPS},
        }
    # The same draft is timed at every depth within seconds, so the difference to
    # depth 0 is taken draft by draft: the load of the machine drifts between drafts.
    base = {
        (name, row["task_id"], row["label"]): row for name, run in report["depths"].get("0", {}).items() for row in run["warm"]
    }
    for depth, runs in report["depths"].items():
        if depth == "0" or not base:
            continue
        pairs = [
            (row, base[name, row["task_id"], row["label"]])
            for name, run in runs.items()
            for row in run["warm"]
            if (name, row["task_id"], row["label"]) in base
        ]
        more = [(row["total"] - zero["total"]) / row["functions"] for row, zero in pairs]
        summary[depth]["paired_drafts"] = len(more)
        summary[depth]["extra_ms_per_function_median"] = median(more)
        summary[depth]["extra_ms_per_function_p90"] = percentile(more, 0.9)
        for tool in STEPS:
            summary[depth][f"extra_{tool}_ms_median"] = median(row[tool] - zero[tool] for row, zero in pairs)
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
    parser.add_argument("--limit", type=int, help="first N reuse drafts per repository")
    parser.add_argument("--vectors", type=Path, help="per-repository encoder vectors of an earlier index")
    args = parser.parse_args(argv)

    drafts = json.loads((HERE / "drafts.json").read_text())
    work = args.work or args.out.parent / (args.out.stem + ".work")
    work.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, SCI_MODEL_DIR=str(args.models))
    env.pop("SCI_EMBEDDINGS", None)
    env.pop("SCI_DEPTH", None)
    report = {"sci": str(args.sci), "fast_timeout_ms": args.fast_ms, "depths": {}}
    for name in args.repos:
        reuse = unique([d for d in drafts if d["repo"] == name], lambda d: d["category"] == "reuse")[: args.limit]
        # One server per depth, all alive: each draft is timed at every depth in turn.
        servers = {}
        for depth in args.depths:
            root = work / f"{name}-latency-depth{depth}"
            clone(args.repos_dir / name, root, args.fast_ms)
            saved = sorted((args.vectors / name).glob("vectors-*.bin")) if args.vectors and depth == 2 else []
            for vectors in saved:
                (root / ".git" / "sci-v1").mkdir(exist_ok=True)
                shutil.copy(vectors, root / ".git" / "sci-v1" / vectors.name)
            indexed = index(args.sci, root, env, depth)
            server = Server(str(args.sci), str(root), env)
            server.request(
                "initialize",
                {"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "latency", "version": "1"}},
            )
            server.notify("notifications/initialized")
            servers[depth] = (server, root, indexed, [])
        for position, draft in enumerate(reuse):
            # The depth that goes first changes with each draft.
            turn = position % len(args.depths)
            for depth in args.depths[turn:] + args.depths[:turn]:
                server, root, _, rows = servers[depth]
                rows.append(one(server, root, draft, depth))
        for depth, (server, root, indexed, rows) in servers.items():
            peak = peak_rss_mb(server.process.pid)
            server.close()
            report["depths"].setdefault(str(depth), {})[name] = {
                "index_complete": (indexed.get("vectors") or {}).get("complete"),
                "server_peak_rss_mb": peak,
                "first": rows[0] if rows else None,
                "warm": rows[1:],
            }
            shutil.rmtree(root, ignore_errors=True)
        print(name, len(reuse), "drafts", flush=True)
        args.out.write_text(json.dumps(report, indent=1, sort_keys=True) + "\n")
    report["summary"] = summarize(report)
    args.out.write_text(json.dumps(report, indent=1, sort_keys=True) + "\n")
    print(json.dumps(report["summary"], indent=1, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
