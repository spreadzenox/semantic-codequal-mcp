#!/usr/bin/env python3
"""Tables of the reuse experiment, with intervals.

    report.py <trials.jsonl> [--controls <trials.jsonl>] [--read <reading.json>] [--out report.json]

The unit is the task: 10,000 resamplings of the tasks, then of the trials inside each task;
differences between arms are resampled on the same tasks. `reading.json` holds what a reader,
blind to the arm, said of the trials that did not reuse: {"task|arm|rep": "rewritten" | "omitted" | "equivalent"}.
"""
import argparse
import json
import random
from collections import defaultdict
from pathlib import Path
from statistics import median

ROUNDS = 10_000


def load(path):
    return [json.loads(x) for x in Path(path).read_text().splitlines()]


def cells(rows, value):
    out = defaultdict(lambda: defaultdict(list))
    for r in rows:
        v = value(r)
        if v is not None:
            out[r["arm"]][r["task"]].append(float(v))
    return out


def mean(tasks):
    """Every task weighs the same."""
    per = [sum(v) / len(v) for v in tasks.values() if v]
    return sum(per) / len(per) if per else None


def interval(draws):
    draws = sorted(d for d in draws if d is not None)
    return [round(draws[int(len(draws) * q)], 3) for q in (0.025, 0.975)] if draws else None


def resample(table, arms, rng):
    names = sorted({t for a in arms for t in table[a]})
    picked = [rng.choice(names) for _ in names]
    out = []
    for a in arms:
        per = []
        for t in picked:
            v = table[a].get(t)
            if v:
                per.append(sum(rng.choice(v) for _ in v) / len(v))
        out.append(sum(per) / len(per) if per else None)
    return out


def summary(rows, value, arms, base):
    table, rng = cells(rows, value), random.Random(4)
    draws = [resample(table, arms, rng) for _ in range(ROUNDS)]
    out = {}
    for i, a in enumerate(arms):
        if not table[a]:
            continue
        out[a] = {"value": round(mean(table[a]), 3), "interval": interval([d[i] for d in draws]),
                  "trials": sum(len(v) for v in table[a].values())}
        for b in base:
            if b in arms and b != a and table[b]:
                j = arms.index(b)
                diff = [d[i] - d[j] for d in draws if None not in (d[i], d[j])]
                out[a][f"minus {b}"] = [round(mean(table[a]) - mean(table[b]), 3), interval(diff)]
    return out


def useful(r):
    """Did a refusal show the helper?"""
    h = r.get("helper")
    shown = [(e["file"], e["name"].split(".")[-1]) for x in r["hook"] if x["refused"] for n in x["new"] for e in n["existing"]]
    return bool(h) and (h["file"], h["function"].split(".")[-1]) in shown


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("trials", type=Path)
    p.add_argument("--tasks", type=Path, nargs="+", required=True)
    p.add_argument("--controls", type=Path)
    p.add_argument("--read", type=Path)
    p.add_argument("--out", type=Path)
    args = p.parse_args()
    tasks = {t["id"]: t for f in args.tasks for t in load(f)}
    read = json.loads(args.read.read_text()) if args.read else {}
    rows = load(args.trials)
    controls = load(args.controls) if args.controls else []
    for r in rows + controls:
        r["helper"] = tasks[r["task"]]["helper"]
        r["said"] = read.get(f"{r['task']}|{r['arm']}|{r['rep']}")
    arms = [a for a in ("none", "line", "list", "hook", "line+hook", "product", "line+product") if any(r["arm"] == a for r in rows)]
    base = ("none", "line")
    reused = lambda r: r["reused"] or r["said"] == "equivalent"
    report = {
        "trials": len(rows), "tasks": len({r["task"] for r in rows}), "usd": round(sum(r["usd"] for r in rows + controls), 4),
        "reuse": summary(rows, reused, arms, base),
        "rewritten": summary(rows, lambda r: r["said"] == "rewritten" if read else r["written"] and not r["reused"], arms, base),
        "tests": summary(rows, lambda r: r["passed"], arms, base),
        "input tokens": summary(rows, lambda r: r["input"], arms, base),
        "output tokens": summary(rows, lambda r: r["output"], arms, base),
        "requests": summary(rows, lambda r: r["requests"], arms, base),
        "seconds": summary(rows, lambda r: r["seconds"], arms, base),
        "searched before writing": summary(rows, lambda r: r["searches_before_writing"] > 0, arms, base),
        "median seconds": {a: median(r["seconds"] for r in rows if r["arm"] == a) for a in arms},
        "usd per trial": {a: round(sum(r["usd"] for r in rows if r["arm"] == a) / sum(r["arm"] == a for r in rows), 6) for a in arms},
        "cut by the clock": {a: sum(r["exit"] == "timeout" for r in rows if r["arm"] == a) for a in arms},
        "by task": {t: {a: f"{sum(bool(reused(r)) for r in rows if r['task'] == t and r['arm'] == a)}/{sum(r['task'] == t and r['arm'] == a for r in rows)}" for a in arms}
                    for t in sorted({r["task"] for r in rows})},
        "how": {a: {k: sum(r["reuse"] == k for r in rows if r["arm"] == a) for k in sorted({r["reuse"] for r in rows})} for a in arms},
        "helper in the list": sorted({(r["task"], r["helper_listed"]) for r in rows if r["arm"] == "list"}),
        "hook": {}, "controls": {},
    }
    for a in arms:
        mine = [r for r in rows if r["arm"] == a and ("hook" in a or "product" in a)]
        if mine:
            report["hook"][a] = {
                "trials": len(mine), "with a refusal": sum(r["refusals"] > 0 for r in mine), "refusal shows the helper": sum(useful(r) for r in mine),
                "refused without showing it": sum(r["refusals"] > 0 and not useful(r) for r in mine),
                "reuse after a refusal that shows it": f"{sum(useful(r) and bool(reused(r)) for r in mine)}/{sum(useful(r) for r in mine)}",
                "reuse otherwise": f"{sum(not useful(r) and bool(reused(r)) for r in mine)}/{sum(not useful(r) for r in mine)}",
                "already calling the helper at first write": sum(bool(reused(r)) and not useful(r) for r in mine),
                "writes by the shell": sum(r["shell_writes"] > 0 for r in mine),
                "median ms per check": median([h["ms"] for r in mine for h in r["hook"]] or [0]),
            }
        c = [r for r in controls if r["arm"] == a]
        if c:
            report["controls"][a] = {"trials": len(c), "refused": sum(r["refusals"] > 0 for r in c), "written": sum(r["written"] for r in c),
                                     "tests": f"{sum(bool(r['passed']) for r in c)}/{sum(r['passed'] is not None for r in c)}",
                                     "median seconds": median(r["seconds"] for r in c), "input tokens": round(sum(r["input"] for r in c) / len(c)),
                                     "output tokens": round(sum(r["output"] for r in c) / len(c))}
    text = json.dumps(report, indent=1)
    if args.out:
        args.out.write_text(text + "\n")
    print(text)


if __name__ == "__main__":
    main()
