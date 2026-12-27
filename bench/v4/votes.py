#!/usr/bin/env python3
"""Rules alone against what sci tells, on the pairs of the sealed half that two models voted on.

    votes.py pairs <pairs of announced.py…> --votes <votes.jsonl…> --out <pairs.jsonl>        every pair with its votes, for the example `features`
    votes.py names <pairs.jsonl> --functions <search_bench --dump> --out <pairs.jsonl>      `check` says `run` where the index says `Task.run`: the name of the index
    votes.py report <pairs.jsonl> <features.jsonl> --check <answers…> --find <answers…> --out results/votes.json

`features` is the example of sci-engine. The rules are those of both/settle.py: renamed copies first, then the share
of common pieces. `--check` and `--find`: what the published program answered (announced.py collect, find). Only
pairs that some build told were ever voted on, so the rules are not asked what they would have told by themselves.
"""
import argparse
import json
import os
import random
from collections import defaultdict
from pathlib import Path

from announced import pair
from jury import key

ROUNDS, LEAST = 2000, 30


def lines(file):
    return [json.loads(x) for x in file.read_text().splitlines()]


def pairs(a):
    votes, seen = defaultdict(dict), {}
    for v in (v for f in a.votes for v in lines(f)):
        votes[v["key"]][v["model"]] = v["vote"] == "reuse"
    for p in (p for f in a.input for p in lines(f)):
        said = votes.get(key(p), {})
        if len(said) >= 2:
            seen.setdefault(key(p), {**p, "full": p["repo"], "repo": p["repo"].split("/")[1], "said": sum(said.values()) / len(said)})
    a.out.write_text("".join(json.dumps(p) + "\n" for p in seen.values()))
    print(len(seen), "pairs")


def names(a):
    bare, at, changed = (lambda text: "".join(text.split())), defaultdict(list), 0
    for x in lines(a.functions):
        at[x["repo"], x["path"]].append((x["name"], bare(x["code"])))
    rows = lines(a.input[0])
    for s, repo in ((s, p["full"]) for p in rows for s in (p["a"], p["b"])):
        text, last = bare(s["code"]), s["name"].split(".")[-1]
        same = [(len(os.path.commonprefix([text, c])), -abs(len(c) - len(text)), n) for n, c in at[repo, s["path"]] if n.split(".")[-1] == last and (text.startswith(c[:80]) or c.startswith(text[:80]))]
        if same and all(n != s["name"] for *_, n in same):
            s["name"], changed = max(same)[2], changed + 1
    a.out.write_text("".join(json.dumps(p) + "\n" for p in rows))
    print(changed, "names")


def precision(scores, truth, weight):
    """Average precision; a pair that one model of two would reuse is half right."""
    order = sorted(range(len(scores)), key=lambda i: -scores[i])
    right = all_ = total = 0.0
    for i in order:
        right += weight[i] * truth[i]
        all_ += weight[i]
        if weight[i]:
            total += weight[i] * truth[i] * right / all_
    return total / right if right else None


def compare(rows):
    truth = [r["said"] for r in rows]
    names = sorted({r["full"] for r in rows})
    score = lambda what, w: precision([r[what] for r in rows], truth, w)
    one = [1] * len(rows)
    rng, gaps = random.Random(5), []
    for _ in range(ROUNDS):
        drawn = defaultdict(int)
        for n in rng.choices(names, k=len(names)):
            drawn[n] += 1
        w = [drawn[r["full"]] for r in rows]
        a, b = score("told", w), score("rules", w)
        if None not in (a, b):
            gaps.append(a - b)
    gaps.sort()
    return {"pairs": len(rows), "repositories": len(names), "would reuse": round(sum(truth) / len(rows), 3), "rules": round(score("rules", one), 3), "told": round(score("told", one), 3),
            "told minus rules, 95 % range": [round(gaps[int(len(gaps) * q)], 3) for q in (0.025, 0.975)]}


def report(a):
    head, *found = lines(a.features)
    at = head["names"].index
    told = {}
    for by, files in (("check", a.check), ("find", a.find)):
        for row in (r for f in files for r in lines(f)):
            for x in row["alerts"]:
                told.setdefault(pair({**x, "repo": row["repo"]}), {}).setdefault(by, x["repeats"]["chance"])
    rows, lost = [], defaultdict(int)
    for p, f in zip(lines(a.input[0]), found, strict=True):
        places = p["full"], *sorted((s["path"], s["start_line"]) for s in (p["a"], p["b"]))
        said = told.get(places)
        if not said or not f:
            lost["no longer told" if f else "not found by features"] += 1
            continue
        f = f["features"]
        rows.append({**p, "by": "check" if "check" in said else "find", "told": said.get("check", said.get("find")), "rules": 2 * (f[at("renamed")] > 0) + max(f[at("grams")] or 0, 0)})
    langs = sorted({r["lang"] for r in rows})
    of = {lang: [r for r in rows if r["lang"] == lang] for lang in langs}
    out = {"about": " ".join(__doc__.split("\n\n")[2].split()), "left out": lost, "all": compare(rows), "told by check": compare([r for r in rows if r["by"] == "check"]), "told by find only": compare([r for r in rows if r["by"] == "find"]),
           "by language": {lang: compare(x) for lang, x in of.items() if len(x) >= LEAST}, "too few": {lang: len(x) for lang, x in of.items() if len(x) < LEAST}}
    a.out.write_text(json.dumps(out, indent=1) + "\n")
    print(a.out.read_text())


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("what", choices=["pairs", "names", "report"])
    p.add_argument("input", type=Path, nargs="+")
    for name in ("votes", "check", "find"):
        p.add_argument(f"--{name}", type=Path, nargs="+", default=[])
    p.add_argument("--functions", type=Path)
    p.add_argument("--out", type=Path, required=True)
    a = p.parse_args()
    if a.what == "report":
        a.features = a.input.pop()
    {"pairs": pairs, "names": names, "report": report}[a.what](a)
