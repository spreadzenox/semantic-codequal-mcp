#!/usr/bin/env python3
"""Twin files of a history: how many, and how often an edit made on one side only was brought to the other later.

    python3 bench/v5/twins.py <past.pickle> [--out <file.jsonl>]
"""
import argparse
import json
import pickle
from collections import Counter
from pathlib import Path

from past import twins


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("past", type=Path)
    p.add_argument("--out", type=Path)
    args = p.parse_args()
    with args.past.open("rb") as f:
        pickle.load(f)
        past = pickle.load(f)
    rows, pairs = twins.edits(past)
    print("pairs of files that were twins:", dict(pairs))
    for kind in ("system", "built", "copy"):
        mine = [r for r in rows if r["kind"] == kind and not r["test"]]
        if mine:
            late = sorted(r["then"] - r["at"] for r in mine if r["outcome"] == "done later on the other side")
            print(f"  {kind}: {len(mine)} edits of a function the twin held alike, {dict(Counter(r['outcome'] for r in mine).most_common())}"
                  + (f"; brought after {late[len(late) // 2]} commits (median), {sum(x <= 10 for x in late)} within 10" if late else ""))
    if args.out:
        with args.out.open("w") as f:
            for r in rows:
                f.write(json.dumps({**r, "commit": past.commits[r["at"]][0], "then_commit": past.commits[r["then"]][0] if r["then"] is not None else None}) + "\n")


if __name__ == "__main__":
    main()
