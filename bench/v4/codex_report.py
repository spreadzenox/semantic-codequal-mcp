#!/usr/bin/env python3
"""Counts of a run with Codex (run_codex.py): no repository and no function is named.

    codex_report.py <dir of run_codex.py> --tasks <tasks.jsonl> [--read reading.json] [--version 4.0.1] [--with <earlier dir> <its reading.json>] [--out out.json]

`--with` adds the figures of both series together: a task drawn again brings its trials of both.
"""
import argparse
import gzip
import json
from collections import Counter
from pathlib import Path
from statistics import mean, median

from product import last
from report import summary

p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
p.add_argument("dir", type=Path)
p.add_argument("--tasks", type=Path, required=True)
p.add_argument("--read", type=Path)
p.add_argument("--out", type=Path)
p.add_argument("--version", default="4.0.0")
p.add_argument("--with", dest="earlier", type=Path, nargs=2)
a = p.parse_args()
load = lambda f: [json.loads(x) for x in f.read_text().splitlines()] if f.exists() else []
tasks = {t["id"]: t for t in load(a.tasks)}
read = json.loads(a.read.read_text()) if a.read else {}
rows, void = load(a.dir / "trials.jsonl"), load(a.dir / "void.jsonl")
arms = ("none", "installed")
both = {t for t in tasks if all(any(r["task"] == t and r["arm"] == arm for r in rows) for arm in arms)}
alone = sum(r["task"] not in both for r in rows)
rows = [r for r in rows if r["task"] in both]
for r in rows:
    h = tasks[r["task"]]["helper"]
    key = (h["file"], last(h["function"]))
    has = lambda fs: any((f["file"], last(f["name"])) == key for f in fs)
    r["said"] = read.get(f"{r['task']}|{r['arm']}|{r['rep']}")
    r["ok"] = bool(r["reused"]) or r["said"] == "equivalent"
    r["in_list"] = any(has(x["told"]) for x in r["hook"] if x["moment"] == "request")
    r["in_note"] = any(has(x["told"]) for x in r["hook"] if x["moment"] == "write")
    r["in_refusal"] = any(has(n["existing"]) for x in r["hook"] for n in x["new"])
    # What the agent was told when it asked the product itself, before its first write.
    r["in_answer"], r["shown_by_caller"], r["alerts"], before = False, False, False, True
    for e in map(json.loads, (y for y in gzip.open(a.dir / "transcripts" / f"{r['transcript']}.jsonl.gz", "rt") if y.startswith("{"))):
        i = e.get("item") or {}
        before = before and i.get("type") != "file_change"
        if i.get("type") == "mcp_tool_call" and i.get("server") == "sci" and i.get("result"):
            answer = json.loads(i["result"]["content"][0]["text"])
            if i["tool"] == "check_diff":
                r["alerts"] |= bool(answer.get("alerts"))
            elif before:
                r["in_answer"] |= any((f["path"], last(f["name"])) == key for f in answer.get("found") or [])
                r["shown_by_caller"] |= any(key[1] in (f.get("source") or "") for f in answer.get("found") or [])
of = {arm: [r for r in rows if r["arm"] == arm] for arm in arms}
count = lambda what: {arm: sum(bool(what(r)) for r in of[arm]) for arm in arms}
won = {arm: {r["task"]: r["ok"] for r in of[arm]} for arm in arms}
x = of["installed"]
report = {
    "about": f"Experiment {6 if a.earlier else 5}: Codex CLI 0.177.4 on the 31 hard sealed tasks of experiment 4, without the product and with what `sci init codex` of the published v{a.version} leaves. One trial per task and arm. Seconds were measured on a shared machine, two tasks side by side.",
    "model": sorted({r["model"] for r in rows}), "effort": "medium", "tasks in both arms": len(both), "trials left out, without their pair": alone,
    "reused": count(lambda r: r["ok"]), "reused, resolver only": count(lambda r: r["reused"]),
    "reuse": summary(rows, lambda r: r["ok"], arms, ("none",)), "reuse, resolver only": summary(rows, lambda r: r["reused"], arms, ("none",)),
    "tasks": dict(Counter({(True, True): "both", (True, False): "without only", (False, True): "with only", (False, False): "neither"}[won["none"][t], won["installed"][t]] for t in both)),
    "how": {arm: dict(Counter(r["reuse"] for r in of[arm])) for arm in arms}, "read": {arm: dict(Counter(r["said"] for r in of[arm] if r["said"])) for arm in arms},
    "nothing written": count(lambda r: not r["written"]), "cut by the clock": count(lambda r: r["end"] == "clock"),
    "run again, not counted": dict(Counter(f"{r['arm']}: {'quota' if 'limit' in r['void'].lower() else 'failure'}" for r in void)),
    "seconds": {"mean": summary(rows, lambda r: r["seconds"], arms, ("none",)), "median": {arm: median(r["seconds"] for r in of[arm]) for arm in arms},
                "index before the agent, mean": round(mean(r["index_ms"] for r in x) / 1000, 1)},
    "tokens": {k: {**{arm: round(mean(r[k] for r in of[arm] if r[k] is not None)) for arm in arms}, "difference": summary([r for r in rows if r[k] is not None], lambda r: r[k], arms, ("none",))["installed"]["minus none"]} for k in ("input", "cached", "output", "reasoning")},
    "searched before writing": count(lambda r: r["searches_before_writing"] > 0),
    "tasks won by installed": [{"helper in the list": r["in_list"], "in an answer": r["in_answer"], "in the code of an answer": r["shown_by_caller"]} for r in x if r["ok"] and not won["none"][r["task"]]],
    "installed": {"trials": len(x), "a list was said": sum(any(h["told"] for h in r["hook"] if h["moment"] == "request") for r in x), "list seen in what the model received": sum(r["reached"]["list"] for r in x),
                  "helper in the list": sum(r["in_list"] for r in x), "helper in the list, reused": sum(r["in_list"] and r["ok"] for r in x),
                  "a refusal": sum(r["refusals"] > 0 for r in x), "helper in a refusal": sum(r["in_refusal"] for r in x), "helper in a note": sum(r["in_note"] for r in x),
                  "asked sci itself": sum(bool(r["sci_calls"]) for r in x), "asked sci itself before writing": sum(any(c["before"] for c in r["sci_calls"]) for r in x),
                  "calls of sci": dict(Counter(c["tool"] for r in x for c in r["sci_calls"])), "helper in an answer to the agent, before writing": sum(r["in_answer"] for r in x), "helper called in the code of an answer, not itself found": sum(r["shown_by_caller"] and not r["in_answer"] for r in x),
                  "check_diff told something": sum(r["alerts"] for r in x), "hook failures": sum(h["failed"] for r in x for h in r["hook"]), "hook calls": sum(len(r["hook"]) for r in x)},
}
if a.earlier:
    before = [r for r in load(a.earlier[0] / "trials.jsonl") if r["task"] in both]
    label = json.loads(a.earlier[1].read_text())
    for r in before:
        r["ok"] = bool(r["reused"]) or label.get(f"{r['task']}|{r['arm']}|{r['rep']}") == "equivalent"
    all_ = [*before, *rows]

    def whole(what):
        """A task is drawn whole: one value, the mean of its trials in an arm."""
        kept = [r for r in all_ if what(r) is not None]
        return summary([{"arm": arm, "task": t, "mean": mean([float(what(r)) for r in kept if r["arm"] == arm and r["task"] == t])} for arm in arms for t in both if any(r["arm"] == arm and r["task"] == t for r in kept)],
                       lambda r: r["mean"], arms, ("none",))

    shown = whole(lambda r: r["ok"])
    low, high = shown["installed"]["minus none"][1]
    report["both series"] = {
        "tasks": len(both), "trials": len(all_), "reused": {arm: sum(r["ok"] for r in all_ if r["arm"] == arm) for arm in arms}, "reuse": shown, "a difference is shown": low > 0 or high < 0,
        "reuse, resolver only": whole(lambda r: r["reused"]), "seconds, mean": whole(lambda r: r["seconds"]),
        "input tokens, mean": whole(lambda r: r["input"]),
        "tasks that ended otherwise in the second series": {arm: sum(len({r["ok"] for r in all_ if r["arm"] == arm and r["task"] == t}) > 1 for t in both) for arm in arms}}
text = json.dumps(report, indent=1)
print(text)
if a.out:
    a.out.write_text(text + "\n")
