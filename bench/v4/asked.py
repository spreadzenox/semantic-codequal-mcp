#!/usr/bin/env python3
"""When an agent questions sci itself, is the expected function among the answers?

    asked.py <dir of run.py>… --tasks <tasks.jsonl>… --tag <prefix>… [--arm installed]

Counts only, per model. "a result": the function is one of the places answered (JSON `found`, or a line `path:line  name`).
"only quoted": its name and its file are somewhere in the text, in the code of another function for example.
"""
import argparse
import gzip
import json
import re
from collections import Counter, defaultdict
from pathlib import Path

from product import last

ASKS = re.compile(r"tools\.sci\.|(?:^|[\s;&|\"'(])sci (?:find|check|callers)\b")
LINE = re.compile(r"^\s*([^\s:]+):\d+\s+(\S+)", re.M)


def parts(o):
    if isinstance(o, dict):
        if "input" in o and ("output" in o or "error" in o):
            yield json.dumps(o["input"]), str(o.get("output") or o.get("error") or "")
        for v in o.values():
            yield from parts(v)
    elif isinstance(o, list):
        for v in o:
            yield from parts(v)


def places(text):
    """(file, name) of every answer."""
    out = {(m[1], last(m[2])) for m in LINE.finditer(text)}
    try:
        found = json.loads(text[text.index("{"):text.rindex("}") + 1]).get("found", [])
        out |= {(x.get("path"), last(x.get("name") or "")) for x in found if isinstance(x, dict)}
    except (ValueError, AttributeError):
        out |= {(m[2], last(m[1])) for m in re.finditer(r'"name":"([^"]+)","path":"([^"]+)"', text)}
    return out


p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
p.add_argument("dirs", type=Path, nargs="+")
p.add_argument("--tasks", type=Path, nargs="+", required=True)
p.add_argument("--tag", nargs="+", required=True)
p.add_argument("--arm", default="installed")
a = p.parse_args()
tasks = {t["id"]: t for f in a.tasks for t in map(json.loads, f.read_text().splitlines())}
count = defaultdict(Counter)
for d, tag in zip(a.dirs, a.tag):
    for r in map(json.loads, (d / "trials.jsonl").read_text().splitlines()):
        if r["arm"] != a.arm:
            continue
        c, h = count[r["model"]], tasks[r["task"]]["helper"]
        c["trials"] += 1
        text = gzip.open(d / "transcripts" / f"{tag}-{r['task']}-{r['arm']}-{r['rep']}.jsonl.gz", "rt").read()
        asked, best = set(), 0
        for line in text.splitlines():
            try:
                asked |= {(i, o) for i, o in parts(json.loads(line)) if ASKS.search(i)}
            except ValueError:
                pass
        searched = [(i, o) for i, o in asked if re.search(r"find|callers", i)]
        c["asked"] += bool(asked)
        c["searched"] += bool(searched)
        c["checked"] += any("check" in i for i, _ in asked)
        c["questions refused for their arguments"] += sum("give either" in o or "Invalid arguments" in o for _, o in asked)
        for _, o in searched:
            quoted = last(h["function"]) in o and h["file"] in o
            best = max(best, 2 if (h["file"], last(h["function"])) in places(o) else quoted)
        c["the helper is a result"] += best == 2
        c["the helper is only quoted"] += best == 1
for m, c in count.items():
    print(m, dict(c))
