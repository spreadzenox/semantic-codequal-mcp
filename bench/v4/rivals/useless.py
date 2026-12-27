"""useless.py <raw> <trees>: what sci announced and a blind judge would not merge; and is its chance right?"""

import collections
import json
import sys
from pathlib import Path

import evaluate as E

raw = E.Raw(Path(sys.argv[1]), Path(sys.argv[2]))
known, rows = E.judgments(), []
for tree in raw.trees:
    order = raw.findings("sci", "default", tree)
    groups = E.families(order)
    groups.sort(key=lambda g: min(E.digest("draw", tree, m[0], m[1]) for f in g for m in f["members"]))
    for group in groups[:E.PER_REPOSITORY["sci"]]:
        pair = E.shown_pair(tree, group)
        row = E.verdict(known, tree, pair)
        if row:
            f = group[0]
            rows.append(dict(tree=tree, place=order.index(f) + 1, kind=f["kind"], chance=f["score"], lines=pair[0][2] - pair[0][1] + 1,
                             verdict=row["verdict"], why=row["why"], pair=pair))


def table(title, key):
    print(f"\n| {title} | read | worth merging | same text | false |\n|---|---|---|---|---|")
    groups = collections.defaultdict(collections.Counter)
    for r in rows:
        groups[key(r)][r["verdict"]] += 1
    for k in sorted(groups):
        c = groups[k]
        print(f"| {k} | {sum(c.values())} | {c['merge']} ({c['merge'] / sum(c.values()):.0%}) | {c['same']} | {c['false']} |")


table("Chance announced", lambda r: f"{min(9, int(r['chance'] * 10)) / 10:.1f}–{min(9, int(r['chance'] * 10)) / 10 + 0.1:.1f}")
table("Kind", lambda r: r["kind"])
table("Lines of a place", lambda r: "a 1–5" if r["lines"] <= 5 else "b 6–10" if r["lines"] <= 10 else "c 11–20" if r["lines"] <= 20 else "d 21 and more")
table("Place in the report", lambda r: "a first 5" if r["place"] <= 5 else "b 6–20" if r["place"] <= 20 else "c after 20")
print("\nmean chance", round(sum(r["chance"] for r in rows) / len(rows), 3), "share worth merging", round(sum(r["verdict"] == "merge" for r in rows) / len(rows), 3))
print("\n## Announced, and not worth merging\n")
for r in rows:
    if r["verdict"] != "merge":
        a, b = r["pair"]
        print(f"- {r['verdict']}, {r['kind']} {r['chance']}, {r['lines']} lines, {r['tree'].split('__', 1)[1]}: `{a[0]}:{a[1]}` = `{b[0]}:{b[1]}`: {r['why']}")
