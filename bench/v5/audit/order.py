#!/usr/bin/env python3
"""Compare the orders of ORDER.md on judged answers. Numbers only: no code is opened.

    order.py <say folder> [--ready <file>]     the folder of useful.py: key-*.jsonl, answers of sci and of the judges
                                               file: one JSON line for each judged id, {"id":…, "ready": true}
"""
import argparse
import collections
import json
import math
import random
from pathlib import Path

SOURCES = {"copies401": ("rules1", "families"), "rules1": ("rules1", "data")}


def lines(item, source):
    return item["saved"] if source == "families" else item["shared"] * (item["count"] - 1)


def ease(x):
    return 1.0 if x["ready"] else 0.5


ORDERS = {
    "A  chance x lines x ease": lambda x: x["chance"] * x["lines"] * ease(x),
    "A' chance x log lines x ease": lambda x: x["chance"] * math.log1p(x["lines"]) * ease(x),
    "B  chance": lambda x: x["chance"],
    "C  lines": lambda x: x["lines"],
}


def read(say, ready):
    out = []
    for name, (folder, field) in SOURCES.items():
        votes = collections.defaultdict(dict)
        for path in (say / "judge" / "answers").glob(f"{name}-*-*.txt"):
            for line in path.open():
                mark, _, said = line.partition(":")
                votes[mark.strip()][path.stem.rsplit("-", 1)[1]] = said.strip()
        for line in (say / f"key-{name}.jsonl").open():
            k = json.loads(line)
            v = votes.get(k["id"], {})
            if len(v) < 2:
                continue
            item = json.loads((say / folder / f"{k['repo']}.json").read_text())[field][k["rank"] - 1]
            good = [s == "useful" for s in v.values()]
            out.append({"id": k["id"], "repo": k["repo"], "source": field, "kind": k["kind"], "chance": item["chance"], "lines": lines(item, field),
                        "count": item["count"], "both": all(good), "one": any(good), "ready": ready.get(k["id"], False), "rank": item.get("rank"),
                        "drift": bool(item.get("drift"))})
    return out


def counts(items, order):
    """What one repository adds to the three measures: (won, of) for each."""
    said = [(order(x), x) for x in items]
    won = pairs = 0
    for a, x in said:
        for b, y in said:
            if x["both"] and not y["both"]:
                pairs += 1
                won += 1.0 if a > b else 0.5 if a == b else 0.0
    top = [x for _, x in sorted(said, key=lambda s: -s[0])[: max(1, round(len(said) / 3))]]
    return (won, pairs, sum(x["both"] for x in top), len(top), sum(x["lines"] for x in top if x["both"]), sum(x["lines"] for x in items if x["both"]))


def measures(parts):
    total = [sum(p[n] for p in parts) for n in range(6)]
    return [total[n] / max(total[n + 1], 1) for n in (0, 2, 4)]


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("say", type=Path)
    p.add_argument("--ready", type=Path)
    a = p.parse_args()
    ready = {j["id"]: j["ready"] for j in map(json.loads, a.ready.open())} if a.ready else {}
    items = read(a.say, ready)
    for part in ("all", "families", "data"):
        kept = [x for x in items if part in ("all", x["source"])]
        by = collections.defaultdict(list)
        for x in kept:
            by[x["repo"]].append(x)
        repos = [by[r] for r in sorted(by)]
        print(f"\n{part}: {len(kept)} groups of {len(repos)} repositories, useful for both {sum(x['both'] for x in kept) / len(kept):.0%}, for one {sum(x['one'] for x in kept) / len(kept):.0%}")
        rng = random.Random(5)
        draws = [[rng.randrange(len(repos)) for _ in repos] for _ in range(2000)]
        each = {name: [counts(r, order) for r in repos] for name, order in ORDERS.items()}
        base = [measures([each["B  chance"][r] for r in d]) for d in draws]
        for name in ORDERS:
            got = measures(each[name])
            drawn = [measures([each[name][r] for r in d]) for d in draws]
            apart = []
            for n in range(3):
                d = sorted(s[n] - b[n] for s, b in zip(drawn, base))
                apart.append(f"[{d[50]:+.2f} {d[1949]:+.2f}]")
            print(f"  {name:30}" + "  ".join(f"{g:.2f} {i}" for g, i in zip(got, apart)))
        print("  in brackets: against B, 95 %; order, first third, lines brought")
        for low in (0.5, 0.6, 0.7, 0.75, 0.8, 0.85, 0.9):
            told = [x for x in kept if x["chance"] >= low]
            if told:
                print(f"  chance from {low:.2f}: {len(told):4}  both {sum(x['both'] for x in told) / len(told):4.0%}  one {sum(x['one'] for x in told) / len(told):4.0%}")


if __name__ == "__main__":
    main()
