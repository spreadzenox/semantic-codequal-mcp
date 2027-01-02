#!/usr/bin/env python3
"""Learns whether a pair is worth an interruption from the signs of `signs.py` and the answers of judges, one history left out at a time.

    python3 bench/v5/learn.py <replay folder>… --to <judge folder> --learn <judge> --measure <judge>,<judge> [--drop sign,…]

The answers it learns from and those it is measured on come from different judges: only labels of open-weight models may train what is shipped.
The level that decides is chosen without the history left out, on the labels learnt from: the lowest at which 80 % of the announcements of the
others are right, each history of these scored by a model that never saw it. The result is said for each history, on all pairs and on the clear
ones, where the measuring judges say the same.
Needs numpy and lightgbm.
"""
import argparse
import json
from collections import defaultdict
from pathlib import Path

import numpy as np

from batches import rows, votes

WANTED = 0.8


def load(folders, to, learn, measure, engine=False):
    """One row for each pair with an answer: `y` to learn from, `votes` to measure, each nothing when it was not read."""
    said, _ = votes(to.resolve())
    out = []
    for g, folder in enumerate(folders):
        numbers = {r["id"]: {f"e_{n}": x for n, x in r["numbers"].items()} for r in rows(folder / "left.jsonl") if "numbers" in r} if engine else {}
        for row in rows(folder / "signs.jsonl"):
            if engine:
                if row["pair"] not in numbers:
                    continue
                row["signs"].update(numbers[row["pair"]])
            answers = {j: a == "reuse" for j, a in said.get(row["pair"], {}).items()}
            read = [answers[j] for j in measure if j in answers]
            if learn in answers or len(read) == len(measure):
                out.append({"g": g, "announced": "announced" in row["from"], "signs": row["signs"], "y": answers.get(learn), "votes": read if len(read) == len(measure) else None})
    return out


def models():
    import lightgbm as lgb

    class Trees:
        def fit(self, x, y, w):
            self.m = lgb.train({"objective": "binary", "num_leaves": 6, "min_data_in_leaf": 12, "learning_rate": 0.05, "lambda_l2": 5, "feature_fraction": 0.5, "bagging_fraction": 0.7,
                                "bagging_freq": 1, "seed": 1, "deterministic": True, "num_threads": 1, "verbose": -1}, lgb.Dataset(x, y, weight=w), 120)
            return self

        def score(self, x):
            return self.m.predict(x)

    class Line:
        def fit(self, x, y, w):
            self.mean, self.spread = x.mean(0), x.std(0) + 1e-9
            z = np.c_[np.ones(len(x)), (x - self.mean) / self.spread]
            b, held = np.zeros(z.shape[1]), np.r_[0, np.full(x.shape[1], 20.0)]
            for _ in range(12):  # Newton
                q = 1 / (1 + np.exp(-z @ b))
                b += np.linalg.solve((z * (w * q * (1 - q))[:, None]).T @ z + np.diag(held + 1e-6), z.T @ (w * (y - q)) - held * b)
            self.b = b
            return self

        def score(self, x):
            return 1 / (1 + np.exp(-np.c_[np.ones(len(x)), (x - self.mean) / self.spread] @ self.b))

    class Both:
        def fit(self, x, y, w):
            self.a, self.b = Trees().fit(x, y, w), Line().fit(x, y, w)
            return self

        def score(self, x):
            return (self.a.score(x) + self.b.score(x)) / 2

    return {"line": Line, "trees": Trees, "both": Both}


def level(score, y, wanted=WANTED):
    """The lowest level from which `wanted` of what is told is right."""
    order = np.argsort(-score)
    good = np.cumsum(y[order]) / np.arange(1, len(y) + 1)
    ok = np.flatnonzero(good >= wanted)
    return score[order][ok[-1]] if len(ok) else 2.0


def left_out(make, x, y, w, g, groups, known):
    """`score[h][i]`: what a model that saw neither the history `h` nor that of the pair `i` says of it."""
    out = {h: np.zeros(len(y)) for h in groups}
    for i, h in enumerate(groups):
        for o in groups[i:]:
            seen = known & (g != h) & (g != o)
            model = make().fit(x[seen], y[seen], w[seen])
            out[h][g == o] = model.score(x[g == o])
            out[o][g == h] = model.score(x[g == h])
    return out


def share(good, total):
    return f"{int(good)}/{int(total)}" + (f" = {100 * good / total:.0f} %" if total else "")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("replays", type=Path, nargs="+")
    p.add_argument("--to", type=Path, required=True)
    p.add_argument("--learn", required=True, help="the judge whose answers train")
    p.add_argument("--measure", required=True, help="the judges whose answers measure, never among those that train")
    p.add_argument("--wanted", type=float, default=WANTED, help="share right the level aims at")
    p.add_argument("--drop", default="")
    p.add_argument("--only", default="")
    p.add_argument("--engine", action="store_true", help="also the numbers sci compares two functions by, of `left.jsonl`; only the pairs it holds")
    args = p.parse_args()
    measure = args.measure.split(",")
    if args.learn in measure:
        p.error("a judge cannot both train and measure")
    data = load(args.replays, args.to, args.learn, measure, args.engine)
    drop, only = set(filter(None, args.drop.split(","))), set(filter(None, args.only.split(",")))
    names = [n for n in data[0]["signs"] if n not in drop and (not only or n in only)]
    x, g = np.array([[d["signs"][n] for n in names] for d in data]), np.array([d["g"] for d in data])
    known, y = np.array([d["y"] is not None for d in data]), np.array([bool(d["y"]) for d in data])
    told, read = np.array([d["announced"] for d in data]), np.array([d["votes"] is not None for d in data])
    every, one = (np.array([bool(d["votes"]) and f(d["votes"]) for d in data]) for f in (all, any))
    size = np.bincount(g[known], minlength=len(args.replays))
    w = np.where(known, known.sum() / np.maximum(1, size[g]) / max(1, (size > 0).sum()), 0.0)  # each history weighs the same
    groups = [h for h in range(len(args.replays)) if size[h]]
    print(f"{int(known.sum())} pairs to learn from, {int((y & known).sum())} right; {int((told & read).sum())} announcements measured, right for all judges {int((every & told).sum())}, for one {int((one & told).sum())}; {len(names)} signs")
    for kind, make in models().items():
        kept, score, scores = np.zeros(len(y), bool), np.zeros(len(y)), left_out(make, x, y, w, g, groups, known)
        for h in groups:
            mask = told & known & (g != h)
            score[g == h] = scores[h][g == h]
            kept[g == h] = score[g == h] >= level(scores[h][mask], y[mask], args.wanted)
        t = told & read & np.isin(g, groups)
        clear = t & (every == one)
        pos, neg = score[t & every], score[t & ~every]
        print(f"\n{kind}: order {(pos[:, None] > neg[None]).mean():.2f} (0.5 is chance), in histories never seen")
        for h in [*groups, None]:
            m = t if h is None else t & (g == h)
            k = m & kept
            print(f"  {'all' if h is None else args.replays[h].parent.name[:34]:34} as it is {share((every & m).sum(), m.sum()):15} stays: all judges {share((every & k).sum(), k.sum()):15} one {share((one & k).sum(), k.sum()):15}"
                  f" clear pairs {share((every & k & clear).sum(), (k & clear).sum()):15} useful kept {share((every & k).sum(), (every & m).sum())}")
        for want in (0.65, 0.7, 0.8, 0.9):
            for name, among in (("all pairs", t), ("clear pairs", clear)):
                k = among & (score >= level(score[among], every[among], want))
                print(f"     best level, read on the answer itself, {want:.0%} of {name} right: {int(k.sum())} told, useful kept {share((every & k).sum(), (every & among).sum())}")
    trees = models()["trees"]().fit(x[known], y[known], w[known]).m
    print("\nsigns by weight:", ", ".join(f"{names[i]} {v:.0f}" for i, v in sorted(enumerate(trees.feature_importance("gain")), key=lambda t: -t[1])[:18]))


if __name__ == "__main__":
    main()
