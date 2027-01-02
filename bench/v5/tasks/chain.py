#!/usr/bin/env python3
"""Long runs: fifty real requests in a row on one repository, one agent, one arm. Prepared here, answered elsewhere, read back here.

    chain.py plan <sequence.json>… --out <dir> [--agents claude,codex,opencode] [--arms none,installed]
    chain.py next --out <dir> --clones <dir> --work <dir> [--sci <binary>] [-n 1]      the next request of each run that waits for one
    chain.py done <run> --out <dir> [--log <file>]                                     the request was answered: keep the state, count the cost
    chain.py report --out <dir>

Every request is a new session in the same folder. After it the folder is committed, whatever it holds: the next request finds the
code as the agent left it, and the end state is what fifty requests made of it. The steps are listed in steps.jsonl; a run stopped
in the middle goes on from its last commit. Nothing here starts an agent.
"""
import argparse
import json
import os
import random
from collections import defaultdict
from pathlib import Path

import folder as folders
import logs
import runs


def plan(a):
    if (a.out / "chains.jsonl").exists():
        raise SystemExit(f"{a.out}/chains.jsonl exists: a plan is not changed under way")
    (a.out / "sequences").mkdir(parents=True, exist_ok=True)
    rows = []
    for path in a.sequences:
        text = path.read_text()
        (a.out / "sequences" / path.name).write_text(text)
        rows += [{"sequence": path.name, "repo": json.loads(text)["repo"], "agent": agent, "arm": arm} for agent in a.agents.split(",") for arm in a.arms.split(",")]
    random.Random("chains").shuffle(rows)
    for n, r in enumerate(rows):
        runs.add(a.out / "chains.jsonl", {"run": f"c{n:03}", **r})
    print(f"{len(rows)} runs, {sum(len(json.loads((a.out / 'sequences' / r['sequence']).read_text())['requests']) for r in rows)} sessions")


def following(a):
    begun = {r["run"]: r for r in runs.read(a.out / "begun.jsonl")}
    steps = defaultdict(int)
    for s in runs.read(a.out / "steps.jsonl"):
        steps[s["run"]] = s["step"]
    left = a.n
    for row in runs.read(a.out / "chains.jsonl"):
        sequence = json.loads((a.out / "sequences" / row["sequence"]).read_text())
        step = steps[row["run"]]
        if not left or step == len(sequence["requests"]):
            continue
        if row["run"] not in begun:
            if row["arm"] == "installed" and not a.sci:
                raise SystemExit("--sci: the binary to install")
            begun[row["run"]] = runs.prepare(row, {"repo": row["repo"], "parent": sequence["start"], "request": ""}, a)
            runs.add(a.out / "begun.jsonl", begun[row["run"]])
        ready = begun[row["run"]]
        Path(ready["prompt"]).write_text(runs.FRAME.format(request=sequence["requests"][step]["request"]))
        print(json.dumps({"run": row["run"], "step": step + 1, "agent": row["agent"], "arm": row["arm"], "folder": ready["folder"], "prompt": ready["prompt"]}))
        left -= 1


def outcome(a):
    row = next((r for r in runs.read(a.out / "begun.jsonl") if r["run"] == a.run), None)
    if not row:
        raise SystemExit(f"{a.run} was not begun")
    before = [s for s in runs.read(a.out / "steps.jsonl") if s["run"] == a.run]
    at = Path(row["folder"])
    spent = logs.READERS[row["agent"]](at, Path(os.environ.get("AGENT_HOME") or Path.home()), a.log)
    if spent is None:
        raise SystemExit(f"{a.run}: no log of {row['agent']} for {at}; give it with --log")
    # The logs of a folder add up: what this request cost is what was not there before it. A log given by hand holds one session.
    keys = ("input", "cached", "output")
    past = {k: 0 if a.log else sum(s[k] for s in before) for k in keys}
    calls = 0 if a.log else sum(s["tool_calls"] for s in before)
    last = 0 if a.log else max((s["ended"] for s in before), default=0)
    head = folders.commit(at, f"request {len(before) + 1}")
    was = before[-1]["commit"] if before else row["base"]
    step = {"run": a.run, "step": len(before) + 1, **{k: row[k] for k in ("repo", "agent", "arm")}, "model": spent["model"], **{k: spent[k] - past[k] for k in keys}, "tool_calls": len(spent["calls"]) - calls,
            "seconds": round(spent["ended"] - max(spent["began"], first_after(spent, last)), 1), "ended": spent["ended"], "commit": head,
            "files": len(folders.git(at, "diff", "--name-only", was, head).split()), "elsewhere": runs.leak(spent["text"], row["repo"])}
    runs.add(a.out / "steps.jsonl", step)
    print(json.dumps(step))


def first_after(spent, last):
    return min((t for t in spent["times"] if t > last), default=spent["began"])


def report(a):
    steps, sums = runs.read(a.out / "steps.jsonl"), defaultdict(lambda: defaultdict(float))
    for s in steps:
        for k in ("input", "cached", "output", "seconds", "tool_calls"):
            sums[s["repo"], s["agent"], s["arm"]][k] += s[k]
        sums[s["repo"], s["agent"], s["arm"]]["steps"] += 1
        sums[s["repo"], s["agent"], s["arm"]]["nothing"] += not s["files"]
    print("| repository | agent | arm | requests | without a change | input | cached | output | seconds | tool calls |\n|---|---|---|---|---|---|---|---|---|---|")
    for key, v in sorted(sums.items()):
        print("| " + " | ".join(key) + " | " + " | ".join(f"{v[k]:,.0f}" for k in ("steps", "nothing", "input", "cached", "output", "seconds", "tool_calls")) + " |")


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = p.add_subparsers(dest="what", required=True)
    commands = {name: sub.add_parser(name) for name in ("plan", "next", "done", "report")}
    for c in commands.values():
        c.add_argument("--out", type=Path, required=True)
    commands["plan"].add_argument("sequences", type=Path, nargs="+")
    commands["plan"].add_argument("--agents", default="claude,codex,opencode")
    commands["plan"].add_argument("--arms", default="none,installed")
    commands["next"].add_argument("--clones", type=Path, required=True)
    commands["next"].add_argument("--work", type=Path, required=True)
    commands["next"].add_argument("--sci", type=Path)
    commands["next"].add_argument("-n", type=int, default=1)
    commands["done"].add_argument("run")
    commands["done"].add_argument("--log", type=Path)
    a = p.parse_args()
    {"plan": plan, "next": following, "done": outcome, "report": report}[a.what](a)


if __name__ == "__main__":
    main()
