#!/usr/bin/env python3
"""Tasks whose helper is hard to find, chosen by rule, from what is known before any trial.

    hard.py <tasks.jsonl…> --dumps <dir> --repos <dir> --out <ids.txt> [--lines 20000]

A task is kept when the helper is in another directory than the file to edit, its name shares no word with the
request nor with the function to write, and the repository holds at least 20,000 lines of code.
"""
import argparse
import json
from collections import Counter
from pathlib import Path

from build import words


def size(task, dumps, repos, known={}):
    key = f"{task['split']}-{task['lang']}-{task['repo'].replace('/', '__')}"
    if key not in known:
        root = repos / task["split"] / task["lang"] / task["repo"].replace("/", "__")
        known[key] = sum((root / json.loads(x)["file"]).read_bytes().count(b"\n") for x in (dumps / f"{key}.jsonl").open())
    return known[key]


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("tasks", type=Path, nargs="+")
    p.add_argument("--dumps", type=Path, required=True)
    p.add_argument("--repos", type=Path, required=True)
    p.add_argument("--lines", type=int, default=20000)
    p.add_argument("--out", type=Path, required=True)
    a = p.parse_args()
    kept, why = [], Counter()
    for f in a.tasks:
        for t in map(json.loads, f.read_text().splitlines()):
            h = t["helper"]
            far = Path(h["file"]).parent != Path(t["file"]).parent
            silent = not words(h["function"].split(".")[-1]) & (words(t["request"]) | words(t["function"]))
            large = size(t, a.dumps, a.repos) >= a.lines
            why[t["split"], "another directory"] += far
            why[t["split"], "name not said"] += silent
            why[t["split"], "large"] += large
            why[t["split"], "tasks"] += 1
            if far and silent and large:
                kept.append(t)
                why[t["split"], "kept"] += 1
    a.out.write_text("".join(t["id"] + "\n" for t in kept))
    for k, v in sorted(why.items()):
        print(*k, v)
    print(Counter((t["split"], t["lang"]) for t in kept))


if __name__ == "__main__":
    main()
