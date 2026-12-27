#!/usr/bin/env python3
"""What a hook would have said to the writes the agents really made.

    replay.py <trials dir> --tasks <tasks.jsonl…> --repos <repos> --sci <binary> --scratch <dir> --out <out.json>

Every `edit` and `write` of every trial is sent again, in order, to `sci hook`, on the repository as it then was.
A refused write is applied all the same: the question is what is said, and when.
"""
import argparse
import gzip
import json
import subprocess
import tempfile
from collections import Counter
from pathlib import Path

import judge
from product import SHOWN, last


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("trials", type=Path)
    p.add_argument("--tasks", type=Path, nargs="+", required=True)
    p.add_argument("--repos", type=Path, required=True)
    p.add_argument("--sci", required=True)
    p.add_argument("--scratch", required=True)
    p.add_argument("--out", type=Path, required=True)
    args = p.parse_args()
    tasks = {t["id"]: t for f in args.tasks for t in map(json.loads, f.read_text().splitlines())}
    out = []
    for r in map(json.loads, (args.trials / "trials.jsonl").read_text().splitlines()):
        t = tasks[r["task"]]
        tag = f"b-{r['task']}-{r['arm'].replace('+', '_')}-{r['rep']}"
        with gzip.open(args.trials / "transcripts" / f"{tag}.jsonl.gz", "rt") as f:
            events = [json.loads(x) for x in f if x.startswith("{")]
        said = []
        with tempfile.TemporaryDirectory(dir=args.scratch) as d:
            root = Path(d) / "repo"
            judge.lay(t, args.repos, root)
            for e in events:
                part = e.get("part") or {}
                if e.get("type") != "tool_use" or part.get("tool") not in ("edit", "write"):
                    continue
                given = dict(part["state"].get("input") or {})
                key = next((k for k in ("path", "filePath", "file_path") if k in given), None)
                if not key:
                    continue
                file = root / str(given[key]).removeprefix("/work/")
                given[key] = str(file)
                call = {"session_id": tag, "cwd": str(root), "tool_name": part["tool"], "tool_input": given}
                run = subprocess.run([args.sci, "hook", "--repo", str(root)], input=json.dumps(call), capture_output=True, text=True)
                text = json.loads(run.stdout)["hookSpecificOutput"]["permissionDecisionReason"] if run.stdout.strip() else ""
                said.append({"status": run.returncode, "refused": bool(text), "shown": [[a, c, int(x or 0)] for a, _, c, x in SHOWN.findall(text)]})
                if not file.resolve().is_relative_to(root.resolve()):
                    continue
                old, new = given.get("oldString", given.get("old_string")), given.get("newString", given.get("new_string"))
                if isinstance(given.get("content"), str):
                    file.parent.mkdir(parents=True, exist_ok=True)
                    file.write_text(given["content"])
                elif file.exists() and isinstance(old, str) and isinstance(new, str) and old:
                    now = file.read_text()
                    file.write_text(now.replace(old, new) if given.get("replaceAll") else now.replace(old, new, 1))
        h = t["helper"]
        out.append({"task": r["task"], "arm": r["arm"], "rep": r["rep"], "reused": r["reused"], "writes": len(said), "refused": sum(s["refused"] for s in said),
                    "useful": bool(h) and any(a == h["file"] and last(n) == last(h["function"]) for s in said for a, n, _ in s["shown"]), "said": said})
        args.out.write_text(json.dumps(out, indent=0))
    print(len(out), "trials;", sum(o["refused"] > 0 for o in out), "with a refusal;", sum(o["useful"] for o in out), "showing the helper;",
          "failures", sum(s["status"] != 0 for o in out for s in o["said"]), "; writes", sum(o["writes"] for o in out))
    print(Counter((o["task"], n) for o in out for s in o["said"] for _, n, _ in s["shown"]))


if __name__ == "__main__":
    main()
