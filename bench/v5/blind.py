#!/usr/bin/env python3
"""A blind reading of two rules of `sci check` on histories nobody opened: what both tell, what one tells alone, what neither does.

    blind.py replay <git folder> --name <owner/name> --last <commit> --with <told> --out <file> [--commits 150]
    blind.py draw <file>… --out <folder>             at most 100 pairs: `items.jsonl` for the readers, `key.jsonl` apart
    blind.py batches <folder> --to <judge folder>    the batches, without the key
    blind.py score <folder> --to <judge folder> --judges <judge>,<judge>

`<told>` is `cargo build -p sci-engine --example told`: one program that says of each function written what the rule before (`today`) and the
new one (`new`) decide, so the two rules see the same candidates. Only functions newly written, in code. A pair is drawn once.

Written on 2026-12-29 before any of the histories was chosen. The new rule stays if
- of the warnings it adds (`added`), 60 % or more are right for both readers, history by history weighted by how many it says; and
- it warns of at least 10 points more of the needless rewrites than the rule before.
A needless rewrite is a pair both readers would share. Those warned of are counted against all: what is told by either, and what is silent
and close, each stood for by the pairs drawn of its history and its group. With so few pairs the second figure is wide: its 90 % range, by drawing
the pairs again, is given beside it, and decides nothing by itself.
"""
import argparse
import hashlib
import json
import random
import subprocess
from collections import Counter, defaultdict
from pathlib import Path

from batches import PAIRS, itself, mark, rows, told, votes, write

# What is said of a pair by the rule before and by the new one, and how many are drawn.
GROUPS = {"both": 20, "added": 30, "dropped": 15, "quiet": 20, "close": 15}
CLOSE = (0.2, 10)  # silent for both: worth a look from this chance, or this part


def group(one):
    if one["today"] or one["new"]:
        return "both" if one["today"] and one["new"] else "added" if one["new"] else "dropped"
    if one["quiet"]:
        return "quiet"
    near = (one["told"] or 0) >= CLOSE[0] or (one["part"] or 0) >= CLOSE[1]
    return "close" if near and not one["calls"] and not one["twin"] else None


def replay(args):
    git = lambda *a: subprocess.run(["git", "-C", str(args.repository), "-c", "core.hooksPath=/dev/null", "-c", "core.symlinks=false", *a], check=True, capture_output=True).stdout
    line = git("rev-list", "--first-parent", f"--max-count={args.commits + 1}", args.last).decode().split()[::-1]
    side = lambda s: {"path": s["path"], "name": s["name"], "start_line": s["lines"][0], "end_line": s["lines"][1],
                      "code": "\n".join((args.repository / s["path"]).read_text("utf-8", "replace").splitlines()[s["lines"][0] - 1:s["lines"][1]])}
    failed = 0
    with args.out.open("w") as out:
        for base, commit in zip(line, line[1:]):
            git("checkout", "-q", "-f", "--detach", commit)
            try:
                run = subprocess.run([str(args.program), str(args.repository), base], capture_output=True, timeout=600)
            except subprocess.TimeoutExpired:
                run = None
            if run is None or run.returncode:
                failed += 1
                continue
            for w in map(json.loads, run.stdout.decode().splitlines()):
                kinds = [(group(one), one) for one in w["near"]]
                # One decision for each function: what a rule tells, else the closest.
                spoken = [(kind, one) for kind, one in kinds if kind in ("both", "added", "dropped")]
                for kind, one in spoken or [k for k in kinds[:1] if k[0]]:
                    if not w["fresh"]:
                        continue
                    lang = Path(w["path"]).suffix.lstrip(".")
                    pair = {"repo": args.name, "commit": commit, "lang": lang, "a": side(w), "b": side(one)}
                    if not itself(pair):
                        out.write(json.dumps({"pair": pair, "group": kind, "told": one["told"], "saves": one["saves"], "part": one["part"], "idiom": one["idiom"]}) + "\n")
    print(f"{args.name}: {len(line) - 1} commits, {failed} failed")


def draw(args):
    pool = defaultdict(dict)
    for file in args.files:
        for row in rows(file):
            pool[row["group"], row["pair"]["repo"]].setdefault(mark(row["pair"]["a"], row["pair"]["b"]), row)
    items, key = {}, []
    for kind, most in GROUPS.items():
        # In an order of chance, the histories one after the other: a large one does not speak for all.
        lists = {repo: sorted(pairs, key=lambda k: hashlib.sha256(f"blind {k}".encode()).hexdigest()) for (g, repo), pairs in pool.items() if g == kind}
        turns = [(n, hashlib.sha256(f"blind {repo}".encode()).hexdigest(), repo) for repo, all_ in lists.items() for n in range(len(all_))]
        taken = Counter(repo for _, _, repo in sorted(turns)[:most])
        for repo, n in taken.items():
            for name in lists[repo][:n]:
                items[name] = pool[kind, repo][name]["pair"]
                key.append({"id": name, "group": kind, "repo": repo, "stands_for": len(lists[repo]) / n, **{k: v for k, v in pool[kind, repo][name].items() if k not in ("pair", "group")}})
        silent = {repo: len(all_) for repo, all_ in lists.items() if repo not in taken}
        key.append({"group": kind, "pairs": sum(map(len, lists.values())), "histories not drawn": silent})
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "items.jsonl").write_text("".join(json.dumps({"id": k, "pair": items[k]}) + "\n" for k in sorted(items)))
    (args.out / "key.jsonl").write_text("".join(json.dumps(k) + "\n" for k in key))
    print(len(items), "pairs drawn")


def batches(args):
    to = args.to.resolve()
    (to / "answers").mkdir(parents=True, exist_ok=True)
    for batch, n in write(to, "blind-pairs", PAIRS, [told(r["id"], r["pair"]) for r in rows(args.folder / "items.jsonl")], 120_000, 50):
        print(to / f"{batch}.txt", n)


def figures(cases, good):
    """Of the pairs `(group, how many it stands for, answers)`: what is right among what each rule tells, and the share of the needless rewrites it warns of."""
    right, all_ = Counter(), Counter()
    for kind, weight, answers in cases:
        all_[kind] += weight
        right[kind] += weight * good(answers)
    whole = sum(right.values()) or 1
    of = lambda kinds: (sum(right[k] for k in kinds) / (sum(all_[k] for k in kinds) or 1), sum(right[k] for k in kinds) / whole)
    return {"before": of(("both", "dropped")), "new": of(("both", "added")), "added": of(("added",)), "dropped": of(("dropped",))}


def score(args):
    said, judges = votes(args.to)[0], args.judges.split(",")
    key = [k for k in rows(args.folder / "key.jsonl") if "id" in k]
    read = [(k["group"], k["stands_for"], [said[k["id"]][j] for j in judges]) for k in key if all(j in said.get(k["id"], {}) for j in judges)]
    print(f"{len(read)} of {len(key)} read by all;", ", ".join(f"{k['group']} {k['pairs']}" for k in rows(args.folder / "key.jsonl") if "pairs" in k), "in all")
    percent = lambda x: f"{100 * x:.0f} %"
    for label, good in (("both readers", lambda a: all(x == "reuse" for x in a)), ("one at least", lambda a: "reuse" in a)):
        found, chance = figures(read, good), random.Random(1)
        again = defaultdict(list)
        for case in read:
            again[case[0]].append(case)
        drawn = [figures([chance.choice(g) for g in again.values() for _ in g], good) for _ in range(2000)]
        gains = sorted(d["new"][1] - d["before"][1] for d in drawn)
        print(f"\n{label}")
        for name, (right, warned) in found.items():
            kinds = {"before": ("both", "dropped"), "new": ("both", "added")}.get(name, (name,))
            raw = [good(a) for kind, _, a in read if kind in kinds]
            print(f"  {name:8} right {percent(right)} ({sum(raw)} of {len(raw)} read), warned of {percent(warned)}")
        gain = found["new"][1] - found["before"][1]
        print(f"  gain in warned {100 * gain:+.0f} points (90 %: {100 * gains[100]:+.0f} to {100 * gains[1900]:+.0f})")
        if label == "both readers":
            print("  kept" if found["added"][0] >= 0.6 and gain >= 0.1 else "  not kept", "by the thresholds written before")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    s = p.add_subparsers(dest="what", required=True)
    one = s.add_parser("replay")
    one.add_argument("repository", type=Path)
    one.add_argument("--name", required=True)
    one.add_argument("--last", required=True)
    one.add_argument("--with", dest="program", type=Path, required=True)
    one.add_argument("--commits", type=int, default=150)
    one = s.add_parser("draw")
    one.add_argument("files", type=Path, nargs="+")
    for name in ("batches", "score"):
        s.add_parser(name).add_argument("folder", type=Path)
    for name in ("replay", "draw"):
        s.choices[name].add_argument("--out", type=Path, required=True)
    for name in ("batches", "score"):
        s.choices[name].add_argument("--to", type=Path, required=True)
    s.choices["score"].add_argument("--judges", required=True)
    args = p.parse_args()
    {"replay": replay, "draw": draw, "batches": batches, "score": score}[args.what](args)


if __name__ == "__main__":
    main()
