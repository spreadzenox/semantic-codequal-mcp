"""Families told that are not proven, by reason.

    families proof <repository>... > proof.jsonl
    python3 bench/v4/unproven.py proof.jsonl [before.jsonl]

`families` is an example of sci-engine. A family is proven when its two first
places are the same code, or when executing them showed the same results, as
they are or with parameters.
"""
import collections
import json
import re
import sys


WAYS = ("same code", "one outcome", "executed", "parameters", "an option")


def said(row):
    return row["verdict"] or "None"


def proven(row):
    """`Same` is the same code, of which nothing executed is said. An `Equal`
    of before that rule may have seen one outcome only."""
    outcomes = re.search(r"outcomes: (\d+)", said(row))
    if said(row).startswith("Equal"):
        return "one outcome" if outcomes and int(outcomes[1]) < 2 else "executed"
    if said(row).startswith("Mergeable"):
        return "an option" if "option: true" in said(row) else "parameters"
    return "same code" if said(row) == "Same" else None


def reason(row):
    v = said(row)
    word = v.split(" ")[0]
    if word == "None":
        return "not executed: the lines are not whole statements, or a function was not found"
    if word == "Hollow":
        return "too few useful situations: nothing or one branch reached"
    if word == "Unsupported":
        what = re.sub(r"`.*`", "a value", re.search(r'what: "(.*)"', v, re.S).group(1))
        what = re.sub(r"\d+ of them", "all", what)
        return "not executed: " + what[:70]
    if word == "Different":
        return "executed and different"
    return word


def share(rows):
    return f"{100 * sum(proven(r) is not None for r in rows) / max(1, len(rows)):5.1f} % of {len(rows)}"


def shares(path, least):
    rows = [r for r in map(json.loads, open(path)) if r["chance"] >= least]
    rows.sort(key=lambda r: -r["chance"])
    repos = collections.defaultdict(list)
    for r in rows:
        repos[r["repo"]].append(r)
    parts = {
        "all": rows,
        "blocks": [r for r in rows if r["kind"] == "region"],
        "functions": [r for r in rows if r["kind"] != "region"],
        "first ten": [r for of in repos.values() for r in of[:10]],
    }
    print(f"{path}, from a chance of {least}")
    for name, of in parts.items():
        ways = collections.Counter(map(proven, of))
        parts = ", ".join(f"{way} {100 * ways[way] / max(1, len(of)):.1f} %" for way in WAYS if ways[way])
        print(f"  {name:10} {share(of)}   {parts}")
    return rows


if __name__ == "__main__":
    for path in sys.argv[2:]:
        for least in (0.25, 0.5):
            shares(path, least)
    for least in (0.25, 0.5):
        rows = shares(sys.argv[1], least)
        left = [r for r in rows if not proven(r)]
        print(f"not proven: {len(left)}")
        for why, n in collections.Counter(map(reason, left)).most_common():
            blocks = sum(r["kind"] == "region" for r in left if reason(r) == why)
            print(f"  {n:4} ({blocks} blocks)  {why}")
