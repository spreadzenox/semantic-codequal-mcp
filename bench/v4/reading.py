#!/usr/bin/env python3
"""The trials that did not reuse, shuffled and without their arm, for a reader.

    reading.py show <trials.jsonl> --tasks <tasks.jsonl> --out <sheet.json>       identical codes appear once
    reading.py close <sheet.json> <labels.json> --out <reading.json>              labels: {"number": "rewritten" | "omitted" | "equivalent"}
"""
import argparse
import json
import random
from pathlib import Path

p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
p.add_argument("what", choices=["show", "close"])
p.add_argument("input", type=Path)
p.add_argument("labels", type=Path, nargs="?")
p.add_argument("--tasks", type=Path)
p.add_argument("--out", type=Path, required=True)
a = p.parse_args()
if a.what == "show":
    tasks = {t["id"]: t for t in map(json.loads, a.tasks.read_text().splitlines())}
    seen = {}
    for r in map(json.loads, a.input.read_text().splitlines()):
        if tasks[r["task"]]["helper"] and not r["reused"]:
            text = r["code"] + "".join("\n\n# added elsewhere\n" + (x if isinstance(x, str) else json.dumps(x)) for x in r["added"])
            seen.setdefault((r["task"], text), []).append(f"{r['task']}|{r['arm']}|{r['rep']}")
    rows = [{"task": t, "code": c, "trials": k} for (t, c), k in seen.items()]
    random.Random(9).shuffle(rows)
    rows.sort(key=lambda r: r["task"])
    a.out.write_text(json.dumps(rows, indent=1))
    print(len(rows), "codes to read,", sum(len(r["trials"]) for r in rows), "trials")
else:
    labels = json.loads(a.labels.read_text())
    rows = json.loads(a.input.read_text())
    a.out.write_text(json.dumps({k: labels[str(i)] for i, r in enumerate(rows) for k in r["trials"]}, indent=0, sort_keys=True) + "\n")
