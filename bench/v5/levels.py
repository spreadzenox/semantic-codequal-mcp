#!/usr/bin/env python3
"""Of the functions a history proves were written again, how many was the agent told of, before or at the commit, and how loudly.

    python3 bench/v5/levels.py <replay folder>… --to <judge folder> --judges <judge>,<judge> [--short] [--draw <name>]

Each function written again counts once, at the loudest level that names the right one:

- `refused`: the hook stops the write; `alert`: `sci check` alerts at the commit;
- `quiet`: a quiet line of `sci check` (`small`), or a note of the hook;
- `listed`: named by the hook when the request came, before anything was written. The request is the subject of the commit, poorer than what a person asks.

What the agent would have found by searching itself is not here: a history does not say what it would have asked.
Said of all copies of three lines or more, then of those the judges would share. Written on 2026-12-28 at 14:12 UTC, before any answer on the histories
of `confirm`: a needless rewrite is a copy, or an announced pair, that every judge would share; warned of is `refused` or `alert`, no quiet line; the
figures for one judge at least and for all copies are given beside it. Written at 14:42 UTC, before their answers were seen: the two readers of `confirm` are
Codex and Claude Sonnet 5.6, a blind one of the family of those who built this; it says "share" less often than the second reader of the ten first histories
(Kimi), so programs are compared inside these batches, where 4.0.1 is mixed in, and not with the figures of the first ten.
"""
import argparse
import hashlib
import re
from collections import Counter, defaultdict
from pathlib import Path

from batches import PAIRS, mark, pairs, rows, told, write
from rule import copied, heard, numbers_of, share

LEVELS = (("refused", "refused"), ("check", "alert"), ("noted", "quiet"), ("listed", "listed"))


def copies(folder, short):
    """`(pair, level, its numbers)` of each copy in code that sci reads; one or two lines left out unless asked for."""
    numbers = numbers_of(folder)
    cases = [c for c in rows(folder / "truth/copies.jsonl") if c["read"] and not (c["test"] or c["only_in_tests"] or c["with_its_file"])]
    for case, pair in zip(cases, rows(folder / "jury/copies.jsonl"), strict=True):
        if short or case["new"]["lines"][1] - case["new"]["lines"][0] >= 2:
            ways = {w for w, what in case["said"].items() if what == "right"}
            name = mark(pair["a"], pair["b"])
            yield name, next((level for way, level in LEVELS if way in ways), "nothing"), numbers.get(name)


def draw(folders, to, short, name, most):
    (to / "answers").mkdir(parents=True, exist_ok=True)
    known = {m for f in to.glob("*.txt") for m in re.findall(r"^=== Pair (\w+)", f.read_text(), re.M)}
    texts = {}
    for folder in folders:
        # In an order of chance, the same each time: of a history with more than `most`, those are a sample.
        wanted = set(sorted({k for k, *_ in copies(folder, short)}, key=lambda k: hashlib.sha256(f"copy {k}".encode()).hexdigest())[:most]) - known
        texts.update((k, told(k, p)) for k, (p, _) in pairs(folder).items() if k in wanted)
    for batch, n in write(to, f"{name}-pairs", PAIRS, [texts[k] for k in sorted(texts)], 120_000):
        print(to / f"{batch}.txt", n)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("replays", type=Path, nargs="+")
    p.add_argument("--to", type=Path, required=True)
    p.add_argument("--judges")
    p.add_argument("--short", action="store_true", help="also functions of one or two lines")
    p.add_argument("--draw", metavar="NAME", help="write batches instead: the copies that are in no batch yet")
    p.add_argument("--most", type=int, default=60, help="copies drawn in one history")
    args = p.parse_args()
    if args.draw:
        return draw(args.replays, args.to.resolve(), args.short, args.draw, args.most)
    said, sums = heard(args.to, args.judges), defaultdict(Counter)
    for folder in args.replays:
        found = defaultdict(Counter)
        for name, level, numbers in copies(folder, args.short):
            answers = list(said.get(name, {}).values())
            groups = ["all"] + ["judged"] * bool(answers) + ["every judge"] * bool(answers and all(a == "reuse" for a in answers)) + ["one judge at least"] * ("reuse" in answers)
            for group in groups:
                found[group][level] += 1
                # Told by the second setting alone.
                found[group]["long copy"] += level in ("refused", "alert") and copied(numbers) and numbers["saved"] < 40
        for group, count in found.items():
            sums[(folder.name, group)].update(count)
        print(f"{folder.parent.name}, {folder.name}")
        show(found)
    for program in sorted({k[0] for k in sums}):
        print(f"all together, {program}")
        show({k[1]: v for k, v in sums.items() if k[0] == program})


def show(found):
    for group in ("all", "judged", "every judge", "one judge at least"):
        count = found.get(group)
        if count:
            total = sum(v for k, v in count.items() if k != "long copy")
            loud = count["refused"] + count["alert"]
            print(f"  {group:19} {total:4}: refused or alert {share(loud, total)} (without long copies {share(loud - count['long copy'], total)}), or a quiet line {share(loud + count['quiet'], total)},"
                  f" or listed before {share(total - count['nothing'], total)}")


if __name__ == "__main__":
    main()
