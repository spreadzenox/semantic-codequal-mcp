#!/usr/bin/env python3
"""Whether a warning should be loud only when sci can write the call that replaces the function just written by the one that was there.

    python3 bench/v5/call.py <replay folder>… --to <judge folder> --judges <judge>,<judge>

Reads `left.jsonl` (`left.py` with a program that answers `call`: parameters mapped through the alignment of the two bodies, free names that mean the
same in both files, target visible from there; `wider` when the function kept takes a parameter more).

Written on 2026-12-28 at 15:53 UTC, before it was run on any pair. On the ten first histories and the first five of `confirm`, development data all: the filter
is dead when the call is written for fewer than 70 % of the pairs that every judge would share, or when it is written for more than 20 % of the others.
Result, the same day: dead. The call is written for 19 of the 289 pairs both readers would share (18 without a parameter more), and for 22 of the 484 others.
The five last histories of `confirm` are not read. Alive, it still has to be confirmed on histories not seen yet.
"""
import argparse
import re
from collections import Counter, defaultdict
from pathlib import Path

from batches import rows
from rule import SAVED, heard, share


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("replays", type=Path, nargs="+")
    p.add_argument("--to", type=Path, required=True)
    p.add_argument("--judges", required=True, help="those of each history: `<judge>,<judge>`, or `<judge>,<judge>/<judge>,<judge>` when they changed")
    args = p.parse_args()
    teams = [t.split(",") for t in args.judges.split("/")]
    said = heard(args.to, None)
    seen, cases, lost = set(), [], Counter()
    for folder in args.replays:
        for row in rows(folder / "left.jsonl"):
            answers = said.get(row["id"], {})
            team = next((t for t in teams if all(j in answers for j in t)), None)
            if not team or row["id"] in seen:
                continue
            seen.add(row["id"])
            if "call" not in row:
                lost[row.get("error", "no answer")] += 1
                continue
            votes = [answers[j] == "reuse" for j in team]
            built = "edits" in row["call"]
            cases.append({"history": folder.parent.name, "all": all(votes), "one": any(votes), "call": built, "plain": built and not row["call"]["wider"],
                          "sure": built and not row["call"]["doubt"], "any": "fix" in row, "saved": row["numbers"]["saved"] >= SAVED, "why": row["call"].get("none", "")})
    print(f"{len(cases)} pairs, not read: {dict(lost)}")
    ways = {"a call": lambda c: c["call"], "a call, no parameter added": lambda c: c["plain"], "a call without a doubt": lambda c: c["sure"], "any correction": lambda c: c["any"],
            "a call, and saves 40": lambda c: c["call"] and c["saved"], "any correction, and saves 40": lambda c: c["any"] and c["saved"], "saves 40 alone": lambda c: c["saved"]}
    for good, label in (("all", "every judge"), ("one", "one judge at least")):
        right, wrong = [c for c in cases if c[good]], [c for c in cases if not c[good]]
        print(f"\nright for {label}: {len(right)} of {len(cases)}")
        for name, way in ways.items():
            a, b = sum(map(way, right)), sum(map(way, wrong))
            print(f"  {name:30} right kept {share(a, len(right)):16} wrong removed {share(len(wrong) - b, len(wrong)):16} told and right {share(a, a + b)}")
    for name, some in (("right ones without a call", [c for c in cases if c["all"] and not c["call"]]), ("others with one", [c for c in cases if not c["all"] and c["call"]])):
        print(f"\n{name}: {len(some)}")
        for why, n in Counter(re.sub(r"`[^`]*`", "`…`", re.sub(r"^[^ `]+: ", "", c["why"]))[:80] for c in some).most_common(30):
            print(f"  {n:4} {why}")
    by = defaultdict(lambda: [0, 0, 0, 0])
    for c in cases:
        at = 0 if c["all"] else 2
        by[c["history"]][at] += c["call"]
        by[c["history"]][at + 1] += 1
    print("\nby history: right with a call; others with one")
    for name, (a, b, c, d) in sorted(by.items()):
        print(f"  {name[:34]:34} {share(a, b):14} {share(c, d)}")


if __name__ == "__main__":
    main()
