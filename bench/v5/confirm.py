#!/usr/bin/env python3
"""The figures of goal 2 on histories nobody tuned on: how many warnings are right, how many needless rewrites are warned of, for two programs.

    python3 bench/v5/confirm.py <folder of replays> --old <program> --new <program> --to <judge folder> --judges <judge>,<judge> [--only <history>,…]
    python3 bench/v5/confirm.py … --draw <name>        the batches of what the new program announces and no batch holds

A warning is a refusal of the hook or an alert of `sci check`; a quiet line is none. A needless rewrite is a copy the history proves, of three lines or
more, or a pair one of the programs announced, that every judge would share; the same is said for one judge at least. A setting is a
program: each has its own replay and its own run of this script. Taking the long copies of `rule.py` out of the replay of the program that lets them
through does not give back the program without: it also lets through copies whose chance is low.
Right: of the first announcements of each program in an order of chance (`--few` of the old one, `--most` of the new one).
Warned of: what was not judged is stood for by what was, history by history, in four groups that share nothing: proved copies; what the new program
announced besides; its quiet lines besides; what the old one alone announced besides. Copies come from every commit of a history, announcements from those drawn at random.

`--functions` counts only functions newly written, one decision for each: right when the first function a program names is one the judges would share. A
function that was only edited is no rewrite; asked whether it was useful to hear of a likeness at that moment, two readers said yes 2 times in 40. Added
after the pair figures of `confirm` were seen, and given beside them, never in their place.

Since 2026-12-29 a function told of itself (`itself` in `batches.py`) is no pair: 14 of those judged, 144 of the 1,001 needless rewrites estimated, all from 4.0.1.

Fixed on 2026-12-28 at 15:21 UTC, before any answer on the second five histories was read. The two figures above stay the main ones. Beside them:
- `with quiet lines`: the lines `small` of `sci check` counted as warnings in both figures, never in one alone;
- `acted on`, not made here: the warnings, and of the quiet lines that are right the share that agents acted on in runs watched for it: in the same run,
  after the line, the function named is called or shared, or both are changed. Runs without sci are the control. Whether a line is right is judged by
  someone who does not see what the agent did. With fewer than 10 right lines shown, it is not known.
"""
import argparse
import re
from collections import defaultdict
from pathlib import Path

from batches import PAIRS, itself, mark, pairs, rows, told, write
from levels import copies
from rule import heard, share

last = lambda name: name.split(".")[-1]


def spoken(folder, quiet=False):
    """`{(commit, path, name)}` of each function the program warned of, or only gave a quiet line."""
    out = set()
    for row in rows(folder / "raw.jsonl"):
        if quiet:
            out |= {(row["at"], one["path"], last(one["name"])) for one in (row["check"] or {}).get("small", ())}
            continue
        for hook in row["hook"]:
            out |= {(row["at"], hook["path"], last(one["name"])) for one in hook.get("refused", ())}
        for alert in (row["check"] or {}).get("alerts", ()):
            out |= {(row["at"], one["path"], last(one["name"])) for one in (alert, *alert.get("also", ()))}
    return out


def fresh(folder):
    """The pairs whose first function was not there before the commit."""
    return {r["pair"] for r in rows(folder / "signs.jsonl") if r["signs"]["new"]}


def drawn(folder, most, label="announced", among=None):
    """`[(place, pair id)]` of the first announcements, or quiet lines (`noted`), and how many there are in all."""
    keys = [k for k in rows(folder / f"key/{label}.jsonl") if "pair" in k]
    found = [((k["at"], p["a"]["path"], last(p["a"]["name"])), None if itself(p) else mark(p["a"], p["b"])) for k, p in zip(keys, rows(folder / f"jury/{label}.jsonl"), strict=True)]
    pool = int(re.search(rf"jury/{label}\.jsonl`: \d+ announcements in code drawn from (\d+)", (folder / "report.md").read_text())[1])
    found = found[:most]
    if not found:
        return found, pool
    kept = [one for one in found if one[1] and (among is None or one[1] in among)]
    return kept, pool * len(kept) / len(found)


class History:
    def __init__(self, folder, args, said):
        self.name = folder.name
        old, new = (next(iter(sorted(folder.glob(f"{p}*-quick200")))) for p in (args.old, args.new))
        self.answers = lambda name: list(said.get(name, {}).values()) if len(said.get(name, {})) == len(args.judges.split(",")) else None
        among = fresh(old) | fresh(new) if args.functions else None
        self.old, self.all_old = drawn(old, args.few, among=among)
        self.new, self.all_new = drawn(new, args.most, among=among)
        self.quiet, self.all_quiet = drawn(new, args.quiet, "noted", among)
        self.told = {"old": spoken(old), "new": spoken(new), "quiet": spoken(new, quiet=True)}
        self.copies = []
        cases = [c for c in rows(new / "truth/copies.jsonl") if c["read"] and not (c["test"] or c["only_in_tests"] or c["with_its_file"]) and c["new"]["lines"][1] - c["new"]["lines"][0] >= 2]
        for case, (name, level, _), (_, was, _) in zip(cases, copies(new, False), copies(old, False), strict=True):
            self.copies.append(((case["at"], case["new"]["path"], last(case["new"]["name"])), name, {"old": was in ("refused", "alert"), "new": level in ("refused", "alert"), "quiet": level == "quiet"}))

    def right(self, program, good):
        """`(right, judged)` among the announcements drawn."""
        read = [a for _, name in (self.old if program == "old" else self.new) if (a := self.answers(name))]
        return sum(map(good, read)), len(read)

    def with_quiet(self, good):
        """`(right, all)` of the new program, quiet lines counted: as many as it said, by the share right of those judged."""
        out = [0.0, 0.0]
        for mine, pool in ((self.new, self.all_new), (self.quiet, self.all_quiet)):
            read = [a for _, name in mine if (a := self.answers(name))]
            if read:
                out[0] += pool * sum(map(good, read)) / len(read)
                out[1] += pool
        return out

    def warned(self, good):
        """`{program: needless rewrites it warned of}` and how many there are, estimated."""
        out, whole = defaultdict(float), 0.0
        known = {place for place, *_ in self.copies}
        groups = [[(name, told["old"], told["new"], told["quiet"]) for _, name, told in self.copies]]
        sizes = [len(self.copies)]
        loud, low = self.told["new"], self.told["quiet"]
        for mine, pool, keep in ((self.new, self.all_new, lambda place: True), (self.quiet, self.all_quiet, lambda place: place not in loud),
                                 (self.old, self.all_old, lambda place: place not in loud | low)):
            kept = [(name, place in self.told["old"], place in loud, place in low) for place, name in mine if place not in known and keep(place)]
            groups.append(kept)
            sizes.append(pool * len(kept) / len(mine) if mine else 0)
        for group, size in zip(groups, sizes):
            read = [one for one in group if self.answers(one[0])]
            for name, old, new, quiet in read:
                if good(self.answers(name)):
                    each = size / len(read)
                    whole += each
                    out["old"] += each * old
                    out["new"] += each * new
                    out["new with quiet lines"] += each * (new or quiet)
        return out, whole


def draw(histories, folders, to, name, args):
    known = {m for f in to.glob("*.txt") for m in re.findall(r"^=== Pair (\w+)", f.read_text(), re.M)}
    texts = {}
    for history, folder in zip(histories, folders):
        wanted = {n for _, n in history.new + history.quiet} - known
        texts.update((k, told(k, p)) for k, (p, _) in pairs(next(iter(folder.glob(f"{args.new}*-quick200")))).items() if k in wanted)
    for batch, n in write(to, f"{name}-pairs", PAIRS, [texts[k] for k in sorted(texts)], 120_000):
        print(to / f"{batch}.txt", n)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("replays", type=Path)
    p.add_argument("--old", required=True)
    p.add_argument("--new", required=True)
    p.add_argument("--to", type=Path, required=True)
    p.add_argument("--judges", required=True)
    p.add_argument("--only")
    p.add_argument("--few", type=int, default=20)
    p.add_argument("--most", type=int, default=40)
    p.add_argument("--quiet", type=int, default=8)
    p.add_argument("--functions", action="store_true", help="only functions newly written")
    p.add_argument("--draw", metavar="NAME")
    args = p.parse_args()
    folders = [f for f in sorted(args.replays.iterdir()) if any(f.glob(f"{args.new}*-quick200")) and (not args.only or f.name in args.only.split(","))]
    histories = [History(f, args, heard(args.to, args.judges)) for f in folders]
    if args.draw:
        return draw(histories, folders, args.to.resolve(), args.draw, args)
    programs = ("old", "new")
    for label, good in (("every judge", lambda a: all(x == "reuse" for x in a)), ("one judge at least", lambda a: "reuse" in a)):
        print(f"\n{label}: right / needless rewrites warned of")
        right, warned, whole, low = defaultdict(lambda: [0, 0]), defaultdict(float), 0.0, [0.0, 0.0]
        for h in histories:
            told, total = h.warned(good)
            whole += total
            cells = []
            for program in programs:
                a, b = h.right(program, good)
                right[program][0] += a
                right[program][1] += b
                warned[program] += told[program]
                cells.append(f"{program} {share(a, b)} / {told[program]:.0f} of {total:.0f}")
            mine = h.with_quiet(good)
            low = [x + y for x, y in zip(low, mine)]
            warned["quiet"] += told["new with quiet lines"]
            cells.append(f"with quiet lines {share(*map(round, mine))} / {told['new with quiet lines']:.0f} of {total:.0f}")
            print(f"  {h.name[:32]:32} " + "; ".join(cells))
        print(f"  {'all':32} " + "; ".join(f"{p} {share(*right[p])} / {share(round(warned[p]), round(whole))}" for p in programs)
              + f"; with quiet lines {share(*map(round, low))} / {share(round(warned['quiet']), round(whole))}")


if __name__ == "__main__":
    main()
