#!/usr/bin/env python3
"""Are pairs said to give the same results really equal?

    equal.py sheet <dir of families-proof .jsonl> --repos <repos> --out <sheet.jsonl> [--each 80] [--straight 0] [--same 20] [--not <sheet.jsonl>…]
    equal.py granted <sheet.jsonl> <answers.json>
    equal.py table <sheet.jsonl> <answers.json>

Pairs said Equal whose text is not the same up to a renaming, at most three from one repository when there are enough, languages in turn; with them,
unannounced, pairs shown different and pairs said mergeable with a parameter, so that the reader cannot answer "equal" by habit.
`--straight`: at least so many of the pairs said Equal have no branch, if they exist. `--same` adds pairs said to be the same code; `--not` leaves out the pairs of earlier sheets.
The reader sees both codes and nothing else. Once every answer is written, `granted` shows what the report takes for granted
("if ...", "once ... is a parameter") for the pairs answered "different", which may then become "equal if granted".
`answers.json`: {"number": "equal" | "different" (some input gives another result or effect) | "equal if granted" | "unsure"}.
"""
import argparse
import json
import random
import re
from collections import Counter, defaultdict
from pathlib import Path

from announced import already, pair
from equal_read import same

DECOYS = ("Different", "Mergeable")


def granted(a):
    answers = json.loads(a.answers.read_text())
    for i, x in enumerate(map(json.loads, a.input.read_text().splitlines())):
        if answers[str(i)] == "different" and x["granted"]:
            print(i, x["granted"])


def sheet(a):
    seen = already(a.no)
    pools, count, left, rng = defaultdict(list), Counter(), Counter(), random.Random(f"equal-{len(seen)}")
    for f in sorted(a.input.glob("*.jsonl")):
        lang, repo = f.stem.split("-", 1)
        for x in map(json.loads, f.read_text().splitlines()):
            said = (x["verdict"] or "none").split()[0]
            count[said] += 1
            if said not in ("Equal", "Same") and said not in DECOYS:
                continue
            code = ["\n".join((a.repos / lang / repo / p).read_text(errors="replace").split("\n")[one - 1:last]) for p, one, last in x["members"][:2]]
            kind = said
            if same(*code):
                count[said, "same text"] += 1
                if said not in ("Equal", "Same"):
                    continue
                kind = "Same" if said == "Same" else "Equal, same text"
            if pair({"lang": lang, "repo": repo, "members": x["members"]}) in seen:
                continue
            straight = kind == "Equal" and "branches: 0," in x["verdict"]
            left[kind, "without a branch" if straight else ""] += 1
            pools["straight" if straight else kind].append({**x, "lang": lang, "repo": repo, "said": kind, "trees": None,
                                "shown": [{"name": "", "path": m[0], "lines": m[1:], "code": c} for m, c in zip(x["members"], code)]})
    print(dict(count))
    print("never read:", dict(left))
    picked = []

    def draw(rows, most, used):
        chosen = []
        rng.shuffle(rows)
        for limit in (3, 1000):
            by = defaultdict(list)
            for x in rows:
                by[x["lang"]].append(x)
            while len(chosen) < most and any(by.values()):
                for lang in sorted(by):
                    while by[lang]:
                        x = by[lang].pop()
                        if used[x["repo"]] < limit and x not in chosen:
                            used[x["repo"]] += 1
                            chosen.append(x)
                            break
        return chosen[:most]

    used = Counter()
    picked += draw(pools["straight"], a.straight, used)
    picked += draw([x for x in pools["Equal"] + pools["straight"] if x not in picked], a.each - len(picked), used)
    for said, most in {"Same": a.same, "Mergeable": a.decoys if a.mergeable is None else a.mergeable, "Different": a.decoys}.items():
        picked += draw(pools[said], most, Counter())
    rng.shuffle(picked)
    for x in picked:
        granted = re.search(r"assuming: (\[.*\])", x["verdict"]) or re.search(r"parameters: (\[.*?\]), shared", x["verdict"])
        x["granted"] = granted.group(1)[:400] if granted and granted.group(1) != "[]" else ""
    a.out.write_text("".join(json.dumps(x) + "\n" for x in picked))
    print(Counter(x["said"] for x in picked), "to read")


def table(a):
    answers, c = json.loads(a.answers.read_text()), Counter()
    for i, x in enumerate(map(json.loads, a.input.read_text().splitlines())):
        c[x["said"], answers[str(i)]] += 1
        if x["said"] == "Equal":
            c["Equal in " + x["lang"], answers[str(i)]] += 1
    for (said, answer), n in sorted(c.items()):
        print(said, answer, n)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("what", choices=["sheet", "granted", "table"])
    p.add_argument("input", type=Path)
    p.add_argument("answers", type=Path, nargs="?")
    p.add_argument("--repos", type=Path)
    p.add_argument("--out", type=Path)
    p.add_argument("--each", type=int, default=80)
    p.add_argument("--same", type=int, default=20)
    p.add_argument("--decoys", type=int, default=20)
    p.add_argument("--straight", type=int, default=0)
    p.add_argument("--mergeable", type=int, help="pairs said mergeable with a parameter, when not as many as --decoys")
    p.add_argument("--not", dest="no", type=Path, nargs="*", default=[])
    a = p.parse_args()
    {"sheet": sheet, "granted": granted, "table": table}[a.what](a)
