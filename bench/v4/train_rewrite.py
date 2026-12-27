#!/usr/bin/env python3
"""Does this existing function do the job of this draft? Trained on functions written again.

    train_rewrite.py <candidates.jsonl of examples/rewrites.rs> [--out rewrite.model]

An open model wrote functions of the project from their description alone. The original is
right; the other candidates are not. Each draft counts twice: as it is, and with its original
taken out of the project, so that the chance also says when nothing is there. Repositories
are held out for every figure printed; the questions with names of their own are only judged.
"""
import argparse
import json
from pathlib import Path

import lightgbm as lgb
import numpy as np
from sklearn.metrics import average_precision_score

from train_pair import packed

PARAMS = dict(objective="binary", learning_rate=0.04, num_leaves=12, min_data_in_leaf=40, feature_fraction=0.5, bagging_fraction=0.7,
              bagging_freq=1, lambda_l2=5.0, verbose=-1, seed=7, num_threads=8)
PAIR = 45
# Written by open models. Every other set only judges.
LEARNT = ("drafts", "gen")


def rows(line, without, wide):
    """Numbers of the candidates; the last three place one among the others."""
    found = [c for c in line["found"] if not (without and c["right"])]
    close = [c["close"] for c in found]
    out = []
    for i, c in enumerate(found):
        rest = close[:i] + close[i + 1:]
        out.append((c["f"] if wide else c["f"][:PAIR]) + [c["close"], c["close"] - max(rest, default=0.0), sum(x > c["close"] for x in rest)])
    return found, np.array(out, "f4").reshape(len(found), len(out[0]) if out else 1)


def fold(repo):
    return sum(map(ord, repo)) * 7 % 6


def main():
    args = argparse.ArgumentParser()
    args.add_argument("candidates", type=Path, nargs="+")
    args.add_argument("--wide", action="store_true", help="also the numbers of the helpers")
    args.add_argument("--out", type=Path)
    args = args.parse_args()
    lines = [l for f in args.candidates for l in map(json.loads, f.open()) if "set" in l]
    for wide in [args.wide] if args.out else (False, True):
        asked = [(l, without, *rows(l, without, wide)) for l in lines for without in (False, True)]
        asked = [a for a in asked if len(a[2])]
        learn = [a for a in asked if a[0]["set"] in LEARNT]
        model = lambda some: lgb.train(PARAMS, lgb.Dataset(np.concatenate([a[3] for a in some]), np.array([c["right"] for a in some for c in a[2]], int)), 260)
        kept = {f: model([a for a in learn if fold(a[0]["repo"]) != f]) for f in range(6)}
        for title in (*LEARNT, "never learnt"):
            some = [a for a in asked if (a[0]["set"] if a[0]["set"] in LEARNT else "never learnt") == title]
            said = [kept[fold(a[0]["repo"])].predict(a[3]) for a in some]
            y = np.concatenate([[c["right"] for c in a[2]] for a in some])
            p = np.concatenate(said)
            pair = np.concatenate([[c["pair"] for c in a[2]] for a in some])
            print(f"\n== {title}, {'all numbers' if wide else 'pair only'}: AP {average_precision_score(y, p):.3f}, pair model {average_precision_score(y, pair):.3f}")
            for lo, hi in ((0, .1), (.1, .3), (.3, .5), (.5, .7), (.7, .9), (.9, 1.01)):
                m = (p >= lo) & (p < hi)
                print(f"  said {lo:.1f}-{hi:.1f}: {m.sum():6} candidates, right {y[m].mean() if m.any() else 0:.2f}")
            whole = [(a, s) for a, s in zip(some, said) if not a[1]]
            gone = [(a, s) for a, s in zip(some, said) if a[1]]
            for least in (.2, .3, .5, .7):
                hit = sum(any(c["right"] and x >= least for c, x in zip(a[2], s)) for a, s in whole)
                first = sum(a[2][int(np.argmax(s))]["right"] and s.max() >= least for a, s in whole)
                false = sum(s.max() >= least for a, s in gone)
                print(f"  from {least}: original said {hit}/{len(whole)}, first {first}; original gone, another said {false}/{len(gone)}")
            top = [sum(any(c["right"] for c in np.array(a[2], object)[np.argsort(-s)[:n]]) for a, s in whole) for n in (1, 3, 5)]
            near = [sum(any(c["right"] for c in sorted(a[2], key=lambda c: -c["close"])[:n]) for a, s in whole) for n in (1, 3, 5)]
            print(f"  in the first 1/3/5: {top}, by the search {near}, of {len(whole)}")
        if args.out and wide == args.wide:
            last = model(learn)
            args.out.write_bytes(packed(last, learn[0][3].shape[1]))


if __name__ == "__main__":
    main()
