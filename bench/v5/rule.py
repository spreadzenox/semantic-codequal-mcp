#!/usr/bin/env python3
"""A stricter rule for what interrupts, tried on judged announcements before it is built.

    python3 bench/v5/rule.py <replay folder>… --to <judge folder> [--draw 40 --lost 60 --notes 10 --round <name>]

`--draw` writes the batches for the judges: announcements drawn from what was said, as it was, so that one set of answers gives the figure with and
without each part of the rule; and copies the history proves, announced and dropped by the rule, to know its price.

Written on 2026-12-28 from one private history of 1,495 commits and its judged pairs, before any pair of the ten public histories was
judged. Of these, the rates and the recall had been seen, and no pair. Those ten confirm it or not. Added since, before any was judged: a function that
an alert lists in `also` is one that `check` names; it changes nothing for the first history. An announcement stays when all of these hold; what is dropped becomes a note, or
a line of the group `tests`:

1. `short`: the function written has three lines or more.
2. `check`: `sci check` alerts on it, or lists it with the others of an alert. The hook refuses nothing that `check` would not say.
3. `tests`: not a function of the tests that repeats one of the code.
4. `split`: the function that existed, when it has another name, does not call the new one. If it does, the work was just shared, not repeated.
5. `sure`: a function of 3 to 7 lines is the same code up to the names of its locals, or its chance is 60 % or more.

The rule proposed was the five together. Success, set beforehand: on the ten histories, 80 % of what stays is judged worth sharing by every judge, and
the copies so judged that are no longer announced are told. They did not confirm it (46 %), and 5 is given up.
Put in its place, tuned on these ten:

5. `twin`: the function repeats one of a twin file (`past/twins.py`): any of a file for another system, or the one of its name in a file built from
   the other or written beside it in another ending. `copied`: the one of its name in a file copied to another folder; told once for the two files,
   when the second is written, not for each function.
6. `saved`: one of the two would lose 40 tokens or more if they were shared: the share of statements that line up, times the tokens of the shorter one, less
   four for the call and four for each name, value or type that differs (`saved` of `sci-engine/src/pair.rs`, read by `left.py`). And the same code that
   saves as much is told whatever its chance: part 2 lets it pass.

6 was chosen on the pairs of the ten histories judged by two readers, where it told 76 of 154 alerts, 57 right for both, 66 for one at least. It was written
here, with its 40, on 2026-12-28 at 11:57 UTC, before any answer, pair or figure of the ten histories of `confirm` was seen. These say whether it holds.

A second setting, `--long-copies`, written on 2026-12-28 at 14:02 UTC, before any answer on the ten histories of `confirm`, and before any figure of the second
five was seen: of the first five it was seen that the rule tells few of the copies the history proves. 6 lets through, whatever it saves, a copy of ten lines
or more, the same text but for the names of its locals. On the pairs judged in the ten first histories it adds 6, 5 of them right for both readers; the 3 of
eight or nine lines were right for none. The choice between the two was made on the first five histories of `confirm`, read by both readers: the first setting is kept. Its warnings were right for
both 91 times in 136, for one 100; the 69 the second adds, 7 times for both and 11 for one. The program does the first.
"""
import argparse
import hashlib
import re
from pathlib import Path

from batches import PAIRS, itself, mark, rows, told, votes, write
from past.repo import is_test

STEPS = ("short", "check", "tests", "split", "twin", "copied", "saved")
SAVED, COPY = 40, 10


def dropped(new, old, ways, signs=None, numbers=None, long_copies=False):
    """The first part of the rule that drops an announcement, or nothing."""
    saved = numbers and numbers["saved"]
    lines = new["end_line"] - new["start_line"] + 1
    after = "\n".join(old["code"].split("\n")[1:])
    if lines < 3:
        return "short"
    long = long_copies and copied(numbers)
    worth = saved is not None and saved >= SAVED or long
    if "check" not in ways and not (long or worth and signs and signs["same_code"]):
        return "check"
    if is_test(new["path"]) and not is_test(old["path"]):
        return "tests"
    name, known = (s["name"].split(".")[-1] for s in (new, old))
    if name != known and re.search(rf"(?<![\w$]){re.escape(name)}\s*\(", after):
        return "split"
    if signs and signs["twin_system"]:
        return "twin"
    if signs and name == known and (signs["twin_built"] or signs["twin_copy"]):
        return "twin" if signs["twin_built"] else "copied"
    return "saved" if saved is not None and not worth else None


def copied(numbers):
    """The same text but for the names of its locals, ten lines or more."""
    return bool(numbers) and numbers["renamed"] == 1 and not any(numbers[f"swap_{n}"] for n in ("name", "literal", "type")) and numbers["lines_least"] >= COPY


def checked(row, side):
    """The best chance of the alerts of `check` that name this function, or nothing."""
    last = lambda name: name.split(".")[-1]
    mine = lambda x: x["path"] == side["path"] and last(x["name"]) == last(side["name"])
    alerts = [a for a in (row["check"] or {}).get("alerts", ()) if mine(a) or any(map(mine, a.get("also", ())))]
    return max((a["repeats"].get("chance", 0) for a in alerts), default=None)


def signs_of(folder):
    """The signs of each pair, when `signs.py` wrote them."""
    path = folder / "signs.jsonl"
    return {r["pair"]: r["signs"] for r in rows(path)} if path.exists() else {}


def numbers_of(folder):
    """What sci compares each pair by, when `left.py` asked."""
    return {r["id"]: r["numbers"] for r in rows(folder / "left.jsonl") if "numbers" in r}


def announced(folder, long_copies=False):
    """`(pair, what drops it or nothing)` of each announcement drawn."""
    raw = {r["at"]: r for r in rows(folder / "raw.jsonl")}
    signs, numbers = signs_of(folder), numbers_of(folder)
    keys = [k for k in rows(folder / "key/announced.jsonl") if "pair" in k]
    for key, pair in zip(keys, rows(folder / "jury/announced.jsonl"), strict=True):
        if itself(pair):
            continue
        chance = key["chance"] if "check" in key["ways"] else checked(raw[key["at"]], pair["a"])
        name = mark(pair["a"], pair["b"])
        yield pair, dropped(pair["a"], pair["b"], key["ways"] if chance is None else {"check"}, signs.get(name), numbers.get(name), long_copies)


def proved(folder, long_copies=False):
    """`(pair, what drops it or nothing)` of each copy or repair the history proves and sci announced."""
    raw, signs, numbers = {r["at"]: r for r in rows(folder / "raw.jsonl")}, signs_of(folder), numbers_of(folder)
    for source in ("copies", "repairs"):
        cases = [c for c in rows(folder / f"truth/{source}.jsonl") if not c["test"]]
        if source == "copies":
            cases = [c for c in cases if c["read"] and not c["only_in_tests"] and not c["with_its_file"]]
        for case, pair in zip(cases, rows(folder / f"jury/{source}.jsonl"), strict=True):
            ways = {w for w, what in case["said"].items() if what == "right"} & {"refused", "check"}
            if ways:
                chance = checked(raw[case["at"]], case["new"])
                name = mark(pair["a"], pair["b"])
                yield pair, dropped(pair["a"], pair["b"], ways if chance is None else {"check"}, signs.get(name), numbers.get(name), long_copies)


def draw(folders, to, most, lost, notes, name):
    """Batches of `most` announcements of each replay, or of as many as its name ends with (`<folder>:20`), `lost` copies the rule drops, drawn among those of all, and `notes` quiet lines of each
    replay by a program that writes them (`small` in `sci check`)."""
    to = to.resolve()
    (to / "answers").mkdir(parents=True, exist_ok=True)
    texts, gone = {}, {}
    for folder in folders:
        few = re.fullmatch(r"(.+):(\d+)", str(folder))
        folder, count = (Path(few[1]), int(few[2])) if few else (folder, most)
        mine = [p for p, _ in announced(folder)]  # their order is already one of chance
        texts.update((mark(p["a"], p["b"]), p) for p in mine[:count])
        quiet = rows(folder / "jury/noted.jsonl")[:notes] if any((r["check"] or {}).get("small") for r in rows(folder / "raw.jsonl")) else []
        texts.update((mark(p["a"], p["b"]), p) for p in quiet)
        some = {mark(p["a"], p["b"]): p for p, why in proved(folder) if why}
        print(f"{folder.parent.name}: {len(mine[:count])} announcements of {len(mine)}, {len(some)} proved copies dropped, {len(quiet)} quiet lines")
        gone.update(some)
    texts.update((k, gone[k]) for k in sorted(gone, key=lambda k: hashlib.sha256(f"lost {k}".encode()).hexdigest())[:lost])
    for batch, n in write(to, f"{name}-pairs", PAIRS, [told(k, texts[k]) for k in sorted(texts)], 120_000):
        print(to / f"{batch}.txt", n)


def heard(to, judges):
    """The answers of the judges asked for."""
    said, _ = votes(to.resolve())
    return {k: {j: a for j, a in v.items() if not judges or j in judges.split(",")} for k, v in said.items()}


def share(good, total):
    return f"{good}/{total}" + (f" = {100 * good / total:.0f} %" if total else "")


def table(cases):
    """What stays after each part of the rule, for every judge and for one at least."""
    every = lambda answers: bool(answers) and all(a == "reuse" for a in answers)
    one = lambda answers: "reuse" in answers
    left = list(cases)
    print(f"  {'as it is':22} every judge {share(sum(every(a) for _, a in left), len(left)):16} one at least {share(sum(one(a) for _, a in left), len(left))}")
    for step in STEPS:
        gone = [c for c in left if c[0] == step]
        left = [c for c in left if c[0] != step]
        print(f"  {'without `' + step + '`':22} every judge {share(sum(every(a) for _, a in left), len(left)):16} one at least {share(sum(one(a) for _, a in left), len(left)):16}"
              f" `{step}` drops {len(gone)}, of them right for every judge {sum(every(a) for _, a in gone)}, for one {sum(one(a) for _, a in gone)}")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("replays", type=Path, nargs="+")
    p.add_argument("--to", type=Path, required=True)
    p.add_argument("--draw", type=int, metavar="N", help="write batches instead: N announcements of each history")
    p.add_argument("--lost", type=int, default=60)
    p.add_argument("--notes", type=int, default=0)
    p.add_argument("--round", default="rule")
    p.add_argument("--judges", help="the judges counted, all when left out: those whose answers train are not to measure")
    p.add_argument("--long-copies", action="store_true", help="the second setting")
    args = p.parse_args()
    if args.draw:
        return draw(args.replays, args.to, args.draw, args.lost, args.notes, args.round)
    said = heard(args.to, args.judges)
    all_said, all_lost = [], []
    for folder in args.replays:
        answers = lambda pair: list(said.get(mark(pair["a"], pair["b"]), {}).values())
        mine = [(why, answers(p)) for p, why in announced(folder, args.long_copies) if answers(p)]
        copies = [(why, answers(p)) for p, why in proved(folder, args.long_copies)]
        print(f"{folder}\n announcements"), table(mine)
        all_said += mine
        all_lost += copies
    if len(args.replays) > 1:
        print("all together\n announcements"), table(all_said)
    print(" copies and repairs proved by the history and announced (not judged ones count in the total only)"), table(all_lost)


if __name__ == "__main__":
    main()
