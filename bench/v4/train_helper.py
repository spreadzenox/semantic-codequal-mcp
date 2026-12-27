#!/usr/bin/env python3
"""Which existing function does a part of this work? Trained on what authors called.

    train_helper.py <candidates.jsonl of examples/helpers.rs> [--out <file>]

Two models on the same numbers: one orders the candidates, one says how likely the best is, so
that the product knows when to speak. Repositories are held out for every figure printed.
Modes: the draft and the request, the draft alone, the request with its file, the request alone.
"""
import argparse
import json
from collections import defaultdict
from pathlib import Path

import lightgbm as lgb
import numpy as np

from train_pair import packed

MODES = ("draft and request", "draft", "request and file", "request")
SHARED = dict(learning_rate=0.05, num_leaves=12, min_data_in_leaf=40, feature_fraction=0.6, bagging_fraction=0.7, bagging_freq=1,
              lambda_l2=5, verbose=-1, num_threads=8, seed=1)
ORDER = dict(SHARED, objective="lambdarank", lambdarank_truncation_level=8)
SPEAK = dict(SHARED, objective="binary")
ROUNDS = 260


def fold(row):
    return sum(map(ord, row["repo"])) * 7 % 5


def right(row):
    return np.array([x["right"] or x["also"] for x in row["found"]], bool)


def numbers(rows):
    return np.array([x["f"] for r in rows for x in r["found"]], "f4")


def fit(rows):
    """The two models, each draft seen in every mode."""
    known = [r for r in rows if right(r).any()]
    order = lgb.train(ORDER, lgb.Dataset(numbers(known), np.concatenate([right(r) for r in known]).astype(int), group=[len(r["found"]) for r in known]), ROUNDS)
    speak = lgb.train(SPEAK, lgb.Dataset(numbers(rows), np.concatenate([right(r) for r in rows]).astype(int)), ROUNDS)
    return order, speak


def report(rows, order, speak):
    for mode, title in enumerate(MODES):
        mine = [r for r in rows if r["mode"] == mode]
        good, bad = [r for r in mine if r["kind"] == "positive"], [r for r in mine if r["kind"] != "positive"]
        print(f"== {title}: {len(good)} drafts whose author called a helper, {len(bad)} controls")
        for lang in ("all", *sorted({r["lang"] for r in good})):
            some = [r for r in good if lang in ("all", r["lang"])]
            top = defaultdict(int)
            for r in some:
                s = order[id(r)]
                y, also = np.array([x["right"] for x in r["found"]], bool), np.array([x["also"] for x in r["found"]], bool)
                rank = int(((s > s[y].max()) & ~also).sum()) if y.any() else 999
                for n in (1, 3, 5, 10):
                    top[n] += rank < n
            print(f"  {lang:12} n={len(some):4} in the lot {np.mean([any(x['right'] for x in r['found']) for r in some]):.2f}  "
                  + "  ".join(f"top{n} {top[n] / len(some):.3f}" for n in top))
        if not good or not bad:
            continue
        print("  speaks at: a helper among three shown | none of them is one | controls spoken to")
        for t in (0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7):
            said = [r for r in good if speak[id(r)].max() >= t]
            hit = sum(right(r)[np.argsort(-order[id(r)])[:3]].any() for r in said)
            print(f"  {t:.1f}  {hit / len(good):.3f} | {(len(said) - hit) / len(good):.3f} | {np.mean([speak[id(r)].max() >= t for r in bad]):.3f}")
    said = np.concatenate([speak[id(r)] for r in rows])
    true = np.concatenate([right(r) for r in rows])
    print("announced -> true:", "  ".join(f"{said[m].mean():.2f} -> {true[m].mean():.2f} ({m.sum()})" for a in np.arange(0.1, 1, 0.1) if (m := (said >= a) & (said < a + 0.1)).sum() > 20))


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("candidates")
    p.add_argument("--out")
    args = p.parse_args()
    lines = open(args.candidates)
    names = json.loads(next(lines))["names"]
    every = [json.loads(line) for line in lines]
    rows = [r for r in every if r["found"] and not r["done"]]
    print(len(every) // 4, "drafts;", sum(r["done"] for r in every) // 4, "call the helper by its name already and are left out")
    order, speak = {}, {}
    for f in range(5):
        a, b = fit([r for r in rows if fold(r) != f])
        for r in rows:
            if fold(r) == f:
                x = numbers([r])
                order[id(r)], speak[id(r)] = a.predict(x), b.predict(x)
    report(rows, order, speak)
    if args.out:
        for model, name in zip(fit(rows), ("order", "speak")):
            Path(f"{args.out}.{name}").write_bytes(packed(model, len(names)))


main()
