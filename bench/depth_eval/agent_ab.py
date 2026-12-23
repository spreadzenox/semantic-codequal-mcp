"""Live agent trials: the same tasks with deterministic sci v3.1 and with each depth.

The 12 Python tasks of `bench/agent_ab_oss` (sqlglot, rich, peewee) are given to a
coding agent with one sci server per arm:

    v31     the v3.1 binary, deterministic only
    depth1  the hybrid binary with the small models (SCI_DEPTH=1)
    depth2  the hybrid binary with the encoder (SCI_DEPTH=2, vectors indexed beforehand)

The prompt is the one of the v3.1 benchmark, identical in every arm: the agent is told
to call `find_existing_implementation` before writing and `check_diff` before finishing.
Each patch is judged on a clean checkout by the independent oracles of that benchmark
(tests, duplicate of an existing helper, cost regression).

    python bench/depth_eval/agent_ab.py --model <provider/model> --v31 <sci 3.1> \
        --sci <sci> --models <dir> --out <dir> [--seeds 101 202] [--workers 2] [--vectors <dir>]

Trials are appended to `<out>/trials.jsonl`; a finished trial is never run again.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import json
import os
import shlex
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
BENCH = HERE.parent / "agent_ab_oss"
sys.path.insert(0, str(BENCH))

import runner  # noqa: E402

REPOS = ("sqlglot", "rich", "peewee")
ARMS = {"v31": None, "depth1": 1, "depth2": 2}
LOCK = threading.Lock()


def server(args, arm):
    """(binary, environment lines) of the sci server of one arm."""
    if arm == "v31":
        return args.v31, ["unset SCI_MODEL_DIR SCI_DEPTH SCI_EMBEDDINGS"]
    return args.sci, [
        f"export SCI_MODEL_DIR={shlex.quote(str(args.models))}",
        f"export SCI_DEPTH={ARMS[arm]}",
        "unset SCI_EMBEDDINGS",
    ]


def index_cache(args, arm, repo, commit):
    """`.git/sci-v1` of the repository at the task commit, built once per arm."""
    cache = args.out / "index" / f"{arm}-{repo}-{commit[:10]}"
    with LOCK:
        if (cache / "done").is_file():
            return cache
        binary, _ = server(args, arm)
        work = Path(tempfile.mkdtemp(prefix=f"sci_ab_index_{repo}_"))
        try:
            root = work / "repo"
            runner.copy_repo_at_commit(runner.DEFAULT_CACHE_DIR / repo, commit, root)
            runner._commit_gate_policy(root)
            env = dict(os.environ)
            for name in ("SCI_MODEL_DIR", "SCI_DEPTH", "SCI_EMBEDDINGS"):
                env.pop(name, None)
            payload = {"repo": "app", "head": "HEAD"}
            if ARMS[arm] is not None:
                env.update(SCI_MODEL_DIR=str(args.models), SCI_DEPTH=str(ARMS[arm]))
                payload.update(depth=ARMS[arm], timeout_ms=600000)
            if ARMS[arm] == 2 and args.vectors:
                # Vectors of an earlier index of the same repository: only what differs is encoded.
                (root / ".git" / "sci-v1").mkdir(parents=True, exist_ok=True)
                for saved in sorted((args.vectors / repo).glob("vectors-*.bin")):
                    shutil.copy(saved, root / ".git" / "sci-v1" / saved.name)
            for _ in range(12):
                run = subprocess.run(
                    [str(binary), "--repo-root", str(root), "index-repository", "--input", "-", "--json"],
                    input=json.dumps(payload),
                    env=env,
                    capture_output=True,
                    text=True,
                    timeout=1500,
                )
                answer = json.loads(run.stdout)
                vectors = ((answer.get("data") or {}).get("ml") or {}).get("vectors") or {}
                if not vectors or vectors.get("complete") or not vectors.get("encoded_now"):
                    break
            shutil.rmtree(cache, ignore_errors=True)
            shutil.copytree(root / ".git" / "sci-v1", cache)
            (cache / "done").write_text(json.dumps(vectors) + "\n")
        finally:
            shutil.rmtree(work, ignore_errors=True)
    return cache


def configure(root, binary, lines, log, pid, answers):
    wrapper = root / ".git" / "sci_server.sh"
    wrapper.write_text(
        "#!/usr/bin/env bash\n"
        + "\n".join(lines)
        + f"\nexec {shlex.quote(str(binary))} --repo-root {shlex.quote(str(root))} mcp serve\n"
    )
    wrapper.chmod(0o755)
    command = [
        "python3",
        str(BENCH / "stdio_proxy.py"),
        "--worktree",
        str(root),
        "--log",
        str(log),
        "--pid-file",
        str(pid),
        "--answers",
        str(answers),
        "--",
        str(wrapper),
    ]
    config = {
        "$schema": "https://opencode.ai/config.json",
        "mcp": {"sci": {"type": "local", "command": command, "enabled": True, "timeout": 30000}},
    }
    (root / "opencode.json").write_text(json.dumps(config, indent=2) + "\n")


def walk(node):
    """Every object inside an answer."""
    if isinstance(node, dict):
        yield node
        for value in node.values():
            yield from walk(value)
    elif isinstance(node, list):
        for value in node:
            yield from walk(value)


def learned(answers):
    """What the learned stage showed the agent, read from the answers the proxy kept."""
    seen = {
        "probabilities": 0,
        "abstentions": 0,
        "nearest_review": 0,
        "recommendations": 0,
        "timeouts": 0,
        "depths": [],
        "asked_depths": [],
        "said": [],
    }
    if not answers.is_file():
        return seen
    for line in answers.read_text(errors="replace").splitlines():
        try:
            record = json.loads(line)
        except ValueError:
            continue
        answer = record.get("answer")
        # A depth the agent set itself overrides the one the server was configured with.
        asked = (record.get("arguments") or {}).get("depth")
        if asked is not None and asked not in seen["asked_depths"]:
            seen["asked_depths"].append(asked)
        if isinstance(answer, dict) and (answer.get("reason") or {}).get("code") == "TIMEOUT":
            seen["timeouts"] += 1
        for node in walk(answer):
            if isinstance(node.get("p_duplicate"), (int, float)):
                seen["probabilities"] += 1
            # A pair the model did not decide, with the reason it gives.
            if node.get("decided") is False and node.get("reason"):
                seen["abstentions"] += 1
            if "nearest_existing" in node:
                seen["nearest_review"] += 1
            if isinstance(node.get("effective"), int) and "requested" in node and node["effective"] not in seen["depths"]:
                seen["depths"].append(node["effective"])
        # The sentence `check_diff` writes in `recommendation` for its best learned lead.
        sentence = answer.get("recommendation") if isinstance(answer, dict) else None
        if isinstance(sentence, str) and ("Probable duplicate (learned" in sentence or "is close to the existing" in sentence):
            seen["recommendations"] += 1
            seen["said"].append(sentence)
    return seen


def trial(args, arm, entry, commit, seed):
    work = Path(tempfile.mkdtemp(prefix=f"sci_ab_{arm}_{entry['id']}_{seed}_"))
    try:
        root, clean = work / "repo", work / "eval"
        source = runner.DEFAULT_CACHE_DIR / entry["repo"]
        runner.copy_repo_at_commit(source, commit, root)
        runner._commit_gate_policy(root)
        shutil.copytree(index_cache(args, arm, entry["repo"], commit), root / ".git" / "sci-v1", dirs_exist_ok=True)
        (root / ".git" / "sci-v1" / "done").unlink(missing_ok=True)
        log, pid = work / "proxy.jsonl", work / "proxy.pid"
        answers = args.out / "answers" / f"{arm}-{entry['id']}-{seed}.jsonl"
        answers.unlink(missing_ok=True)
        binary, lines = server(args, arm)
        configure(root, binary, lines, log, pid, answers)
        runner.install_task_tests(runner._task_dir(entry, BENCH), root, entry["test_rel"])
        runner._exclude_paths(root, ["opencode.json", ".sci-gate.toml", entry["test_rel"]])
        command = f"opencode run -m {args.model} --format json --auto --archived --standalone"
        began, timed_out, code, output = time.monotonic(), False, -1, ""
        try:
            run = subprocess.run(
                [*shlex.split(command), runner.build_prompt(entry, "B", BENCH)],
                cwd=str(root),
                capture_output=True,
                text=True,
                timeout=args.timeout,
            )
            code, output = run.returncode, run.stdout
        except subprocess.TimeoutExpired as late:
            timed_out = True
            output = late.stdout.decode("utf-8", "replace") if isinstance(late.stdout, bytes) else (late.stdout or "")
        elapsed = (time.monotonic() - began) * 1000.0
        runner._cleanup_proxy(pid)
        transcript = work / "agent.jsonl"
        transcript.write_text(output)
        usage = runner.parse_opencode_usage(transcript)
        patch = runner._git_diff_head(root)
        calls = runner._parse_proxy_log(log)
        runner.copy_repo_at_commit(source, commit, clean)
        if patch.strip():
            (work / "agent.patch").write_text(patch)
            runner.apply_patch(clean, work / "agent.patch")
        judged = runner._evaluate_workspace(entry, clean, patch, BENCH)
        return {
            "arm": arm,
            "task_id": entry["id"],
            "repo": entry["repo"],
            "category": entry["category"],
            "seed": seed,
            "model": args.model,
            "exit_code": code,
            "timed_out": timed_out,
            "agent_ms": round(elapsed, 1),
            "passed": judged["passed"],
            "duplicates": judged["duplicates"],
            "reused": judged["reused"],
            "regressions": judged["regressions"],
            "find_called": calls.get("find_called"),
            "check_diff_called": calls.get("check_diff_called"),
            "check_diff_verdicts": calls.get("check_diff_verdicts", []),
            "self_repaired": calls.get("self_repaired", False),
            "mcp_ms": round(calls.get("total_mcp_us", 0) / 1000.0, 1),
            "requests": calls.get("requests"),
            "learned": learned(answers),
            "cost_usd": usage.get("cost_usd", 0.0),
            "patch": patch,
        }
    finally:
        shutil.rmtree(work, ignore_errors=True)


def summarize(rows):
    table = {}
    for arm in ARMS:
        mine = [r for r in rows if r["arm"] == arm]
        reuse = [r for r in mine if r["category"] == "reuse"]
        cost = [r for r in mine if r["category"] == "sql_cost"]
        table[arm] = {
            "trials": len(mine),
            "passed": sum(bool(r["passed"]) for r in mine),
            "reuse_trials": len(reuse),
            "reused": sum(r["reused"] is True for r in reuse),
            "duplicates": sum(r["duplicates"] for r in mine),
            "cost_trials": len(cost),
            "regressions": sum(r["regressions"] for r in mine),
            "timed_out": sum(r["timed_out"] for r in mine),
            "find_called": sum(bool(r["find_called"]) for r in mine),
            "saw_probability": sum(r["learned"]["probabilities"] > 0 for r in mine),
            "saw_abstention": sum(r["learned"].get("abstentions", 0) > 0 for r in mine),
            "set_depth_itself": sum(bool(r["learned"].get("asked_depths")) for r in mine),
            "timed_out_calls": sum(r["learned"].get("timeouts", 0) for r in mine),
            "saw_recommendation": sum(r["learned"].get("recommendations", 0) > 0 for r in mine),
            "mcp_ms_median": sorted(r["mcp_ms"] for r in mine)[len(mine) // 2] if mine else None,
            "agent_s_median": round(sorted(r["agent_ms"] for r in mine)[len(mine) // 2] / 1000.0, 1) if mine else None,
            "cost_usd": round(sum(r["cost_usd"] for r in mine), 4),
        }
    return table


def reuse_by_task(rows):
    """Per task that has a helper to reuse: in how many of its runs each arm reused it."""
    table = {}
    for row in rows:
        if row["category"] == "reuse":
            cell = table.setdefault(row["task_id"], {}).setdefault(row["arm"], {"reused": 0, "trials": 0})
            cell["trials"] += 1
            cell["reused"] += bool(row["reused"])
    return table


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--model", required=True)
    parser.add_argument("--v31", required=True, type=Path)
    parser.add_argument("--sci", required=True, type=Path)
    parser.add_argument("--models", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--arms", nargs="*", default=list(ARMS), choices=list(ARMS))
    parser.add_argument("--seeds", nargs="*", type=int, default=[101, 202])
    parser.add_argument("--tasks", nargs="*")
    parser.add_argument("--timeout", type=int, default=420)
    parser.add_argument("--workers", type=int, default=2)
    parser.add_argument("--vectors", type=Path, help="per-repository encoder vectors of an earlier index")
    args = parser.parse_args(argv)
    args.out.mkdir(parents=True, exist_ok=True)
    trials = args.out / "trials.jsonl"
    rows = [json.loads(line) for line in trials.read_text().splitlines() if line.strip()] if trials.exists() else []
    done = {(r["arm"], r["task_id"], r["seed"]) for r in rows}
    manifest = [e for e in runner.load_manifest(BENCH) if e["repo"] in REPOS]
    if args.tasks:
        manifest = [e for e in manifest if e["id"] in set(args.tasks)]
    lock = runner.load_repos_lock(BENCH)
    # Arms alternate inside a task so that provider load affects them alike.
    todo = [
        (arm, entry, seed)
        for seed in args.seeds
        for entry in manifest
        for arm in args.arms
        if (arm, entry["id"], seed) not in done
    ]
    for arm in args.arms:
        for repo in REPOS:
            if any(a == arm and e["repo"] == repo for a, e, _ in todo):
                print("index", arm, repo, index_cache(args, arm, repo, lock[repo]["commit"]), flush=True)

    def one(job):
        arm, entry, seed = job
        try:
            row = trial(args, arm, entry, lock[entry["repo"]]["commit"], seed)
        except Exception as error:  # a failed trial is reported, not retried silently
            print("ERROR", arm, entry["id"], seed, repr(error)[:300], flush=True)
            return
        with LOCK:
            with trials.open("a") as handle:
                handle.write(json.dumps(row, ensure_ascii=False) + "\n")
            rows.append(row)
        print(
            arm,
            entry["id"],
            seed,
            f"pass={row['passed']} reused={row['reused']} dup={row['duplicates']} "
            f"reg={row['regressions']} verdicts={row['check_diff_verdicts']} mcp={row['mcp_ms']}ms "
            f"p_seen={row['learned']['probabilities']}",
            flush=True,
        )

    with concurrent.futures.ThreadPoolExecutor(args.workers) as pool:
        list(pool.map(one, todo))
    report = {"model": args.model, "seeds": args.seeds, "arms": summarize(rows), "reuse_by_task": reuse_by_task(rows)}
    (args.out / "report.json").write_text(json.dumps(report, indent=1, sort_keys=True) + "\n")
    print(json.dumps(report, indent=1))


if __name__ == "__main__":
    main()
