#!/usr/bin/env python3
"""The product's hook in live trials: what was shown, what the agent did with it. Counts only, by split.

    moments.py <dir of run.py>… --tasks <tasks.jsonl> --seen <gateway --keep dir> --tag <prefix>… [--read reading.json] [--out out.json]
"""
import argparse
import gzip
import json
from collections import Counter, defaultdict
from pathlib import Path

from product import last
from report import summary

p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
p.add_argument("dirs", type=Path, nargs="+")
p.add_argument("--tasks", type=Path, nargs="+", required=True)
p.add_argument("--seen", type=Path, required=True)
p.add_argument("--tag", nargs="+", required=True)
p.add_argument("--read", type=Path)
p.add_argument("--out", type=Path)
a = p.parse_args()
tasks = {t["id"]: t for f in a.tasks for t in map(json.loads, f.read_text().splitlines())}
read = json.loads(a.read.read_text()) if a.read else {}
rows = []
for d, tag in zip(a.dirs, a.tag):
    for r in map(json.loads, (d / "trials.jsonl").read_text().splitlines()):
        t = tasks[r["task"]]
        h, name = t["helper"], f"{tag}-{r['task']}-{r['arm'].replace('+', '_')}-{r['rep']}"
        key = (h["file"], last(h["function"]))
        has = lambda fs: any((f["file"], last(f["name"])) == key for f in fs)
        request = [x for x in r["hook"] if x.get("moment") == "request"]
        writes = [x for x in r["hook"] if x.get("moment") == "write"]
        r.update(split=t["split"], in_list=any(has(x["told"]) for x in request), listed=sum(len(x["told"]) for x in request),
                 in_refusal=any(has(n["existing"]) for x in writes for n in x["new"]), noted=sum(bool(x["told"]) for x in writes), in_note=any(has(x["told"]) for x in writes),
                 said_equivalent=read.get(f"{r['model']}|{r['task']}|{r['arm']}|{r['rep']}") == "equivalent")
        r["ok"] = bool(r["reused"] or r["said_equivalent"])
        seen = a.seen / f"{name}.json.gz"
        r["reached"] = None
        if seen.exists():
            messages = json.load(gzip.open(seen, "rt"))["messages"]
            system = json.dumps([m["content"] for m in messages if m["role"] == "system"])
            r["reached"] = "sci: functions of this project" in system
            r["note_reached"] = "may repeat a part of these functions" in system
            calls = [(c["function"]["name"], c["function"]["arguments"]) for m in messages for c in m.get("tool_calls") or []]
            r["opened"] = any(n in ("read", "grep", "shell", "bash") and (h["file"] in x and n == "read" or key[1] in x) for n, x in calls)
        rows.append(r)
report = {}
arms = [x for x in ("none", "sentence", "product", "installed") if any(r["arm"] == x for r in rows)]
base = ("none", "sentence")
models = list(dict.fromkeys(r["model"] for r in rows))
for model in [*models, *(["all models"] if len(models) > 1 else [])]:
    for split in ("dev", "sealed", None):
        mine = [r for r in rows if model in ("all models", r["model"]) and split in (None, r["split"])]
        if not mine:
            continue
        g = report[f"{model}, {split or 'all'}"] = {"reuse": summary(mine, lambda r: r["ok"], arms, base)}
        for m in ("input", "output", "requests", "seconds", "usd"):
            g[m] = {k: v["value"] for k, v in summary(mine, lambda r: r[m], arms, base).items()}
        g["counts"] = {arm: f"{sum(r['ok'] for r in mine if r['arm'] == arm)}/{sum(r['arm'] == arm for r in mine)}" for arm in arms}
        g["tests"] = {arm: f"{sum(bool(r['passed']) for r in mine if r['arm'] == arm)}/{sum(r['passed'] is not None for r in mine if r['arm'] == arm)}" for arm in arms}
        x = [r for r in mine if r["arm"] in ("product", "installed")]
        g["product"] = {"trials": len(x), "a list was said": sum(r["listed"] > 0 for r in x), "list seen in what the model received": sum(bool(r["reached"]) for r in x),
                        "helper in the list": sum(r["in_list"] for r in x), "a refusal": sum(r["refusals"] > 0 for r in x), "helper in a refusal": sum(r["in_refusal"] for r in x),
                        "a note": sum(r["noted"] > 0 for r in x), "helper in a note": sum(r["in_note"] for r in x),
                        "asked sci itself": sum(bool(r.get("sci_calls")) for r in x), "asked sci itself before writing": sum(any(c["before"] for c in r.get("sci_calls") or []) for r in x),
                        "reused, shown by the hook, sci never asked": sum(r["ok"] and (r["in_list"] or r["in_refusal"] or r["in_note"]) and not r.get("sci_calls") for r in x),
                        "hook failures": sum(h["failed"] for r in x for h in r["hook"])}
        what = Counter()
        for r in x:
            shown = r["in_list"] or r["in_refusal"] or r["in_note"]
            what[("shown" if shown else "not shown") + (", opened" if r.get("opened") else ", not opened") + (", reused" if r["ok"] else ", not reused")] += 1
        g["what happened"] = dict(what)
        g["none, opened"] = sum(bool(r.get("opened")) for r in mine if r["arm"] == "none")
text = json.dumps(report, indent=1)
print(text)
if a.out:
    a.out.write_text(text + "\n")
