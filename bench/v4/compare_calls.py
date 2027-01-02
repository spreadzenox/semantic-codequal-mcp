#!/usr/bin/env python3
"""Precision and coverage of `resolve_bench --dump` against a type checker.

    compare_calls.py <checker.tsv> <ours.jsonl> [--wrong N] [--missed N] [--repo DIR]

The checker: file, start, end, target, place of the definition, kind.
"""
import argparse
import collections
import json
import random
from pathlib import Path

ap = argparse.ArgumentParser()
ap.add_argument("truth")
ap.add_argument("ours")
ap.add_argument("--wrong", type=int, default=0)
ap.add_argument("--missed", type=int, default=0)
ap.add_argument("--followed", type=int, default=0)
ap.add_argument("--repo")
opts = ap.parse_args()


def rows(path):
    out = {}
    for line in open(path):
        file, start, end, name, place, kind = line.rstrip("\n").split("\t")
        out[file, int(start), int(end)] = (name, place, kind)
    return out


def answers(path):
    out = {}
    for line in open(path):
        a = json.loads(line)
        found, place = a["targets"], ""
        if len(found) == 1 and not found[0]["library"]:
            place = f"{found[0]['file']}:{found[0]['line'] if found[0]['kind'] == 'function' else 0}"
        name = "? " + a["why"] if a["why"] else " | ".join(t["name"] for t in found)
        out[(a["path"], *a["bytes"])] = (name, place, a["answer"])
    return out


truth, ours = rows(opts.truth), answers(opts.ours)
files = {k[0] for k in truth}
ours = {k: v for k, v in ours.items() if k[0] in files}


def text(key):
    if not opts.repo:
        return ""
    data = (Path(opts.repo) / key[0]).read_bytes()
    line = data[: key[1]].count(b"\n") + 1
    return f"{key[0]}:{line}  " + data[key[1] : key[2]].decode(errors="replace")[:90].replace("\n", " ")


def right(want, got):
    # A definition in the repository is known by its place, the rest by name.
    if want[2] == "closure" or want[1] and got[1] and not got[1].endswith(":0"):
        return want[1] == got[1]
    return want[0] == got[0]


count = collections.Counter()
by_kind = collections.defaultdict(collections.Counter)
wrong, missed, followed, observed = [], [], [], collections.Counter()
for key, got in ours.items():
    want = truth.get(key)
    if want is None or want[2] == "invalid":
        count["not judged"] += 1
        continue
    if got[0].startswith("? ") or " | " in got[0]:
        verdict = "unknown"
        missed.append((key, want, got))
    elif want[2] == "value":
        # The checker only knows a variable: following it further cannot be judged
        # here, except that a type is never what a variable holds.
        verdict = "wrong" if got[1].endswith(":0") else "followed"
        (wrong if verdict == "wrong" else followed).append((key, want, got))
    elif want[0].startswith("builtin.") and want[2] == "builtin" and got[0].split(".")[-1] == want[0].split(".")[-1]:
        verdict = "right"
    elif want[0] == "builtin.new":
        verdict = "new"
    elif right(want, got):
        verdict = "right"
    elif got[2] in ("Library", "Observed") and not got[1] and want[2] in ("method", "interface") and got[0].split(".")[-1] == want[0].split(".")[-1]:
        # The type of the receiver in a library nobody described: the method may
        # come from what that type embeds. Wrong when strict.
        verdict = "inherited?"
        wrong.append((key, want, got))
    else:
        verdict = "wrong"
        wrong.append((key, want, got))
    if got[2] == "Observed":
        observed[verdict] += 1
    count[verdict] += 1
    by_kind[want[2]][verdict] += 1
judged = count["right"] + count["wrong"]
strict = judged + count["inherited?"]
print(f"{len(ours)} calls, {len(set(truth) - set(ours))} of the checker's not seen as calls")
print(dict(count), "of which observed only:", dict(observed))
print(f"precision {100 * count['right'] / max(judged, 1):.2f} %, strict {100 * count['right'] / max(strict, 1):.2f} %, right on {100 * count['right'] / max(sum(count.values()) - count['not judged'], 1):.1f} % of the judged calls")
for kind, c in by_kind.items():
    print(f"  {kind:11} {dict(c)}")
rng = random.Random(1)
for title, rows_, n in (("wrong", wrong, opts.wrong), ("missed", missed, opts.missed), ("followed", followed, opts.followed)):
    for key, want, got in sorted(rng.sample(rows_, min(n, len(rows_)))):
        print(f"{title}: {text(key)}\n     is {want}\n    got {got}")
