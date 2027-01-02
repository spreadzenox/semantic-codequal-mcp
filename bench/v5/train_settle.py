#!/usr/bin/env python3
"""How often is a family of copies worth merging? The numbers `settled` of crates/sci-engine/src/model.rs is made of.

    train_settle.py <rows.jsonl> [--write crates/sci-engine/src]

One row for each family that was read: `id`, `repo`, `kind` (exact, renamed, shape, gapped, region, job, class, module, block), `text`
(what the reader was shown, or its digest), `numbers` (those of `Candidate`, then its score), `before` (what worth.model says of it),
`weight` (how many families it stands for) and `said`, a list of [session, place in it, word]: useful, minor or wrong. A session is one
list of families given to a reader at once; some are milder than others, and each has a start of its own.

Everything printed comes from models that never saw the repository. Written before any answer: the limit is the lowest chance from which 80 %
of the copies told are useful, each counted for those it stands for, with a tenth of the useful ones told at least; else 0.5, and the goal is
missed. `LEAST` stayed at 0.5: the curve passed 80 % at one point only, on some thirty families, and fell again below it.
"""
import argparse
import json
import re
import struct
import sys
import warnings
from pathlib import Path

import lightgbm as lgb
import numpy as np
from sklearn.linear_model import LogisticRegression

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "v4"))
from train_pair import packed  # noqa: E402

warnings.filterwarnings("ignore")
FOLDS, LEAVES, ROUNDS, PULL = 10, 4, 200, 30
PARAMS = dict(objective="binary", min_data_in_leaf=25, learning_rate=0.03, feature_fraction=0.4, bagging_fraction=0.8,
              bagging_freq=1, lambda_l2=10, verbose=-1, num_threads=1, seed=1, boost_from_average=False)
EXTRA = ["words", "meaning", "rank_near", "rank_far", "ahead", "said", "twins", "score"]
WIDE, APART = ("class", "module"), ("job", "class", "module", "block")


def names():
    source = (HERE.parents[1] / "crates/sci-dup/src/worth.rs").read_text()
    return re.findall(r'"(\w+)"', re.search(r"pub const NAMES: \[&str; \d+\] = \[(.*?)\];", source, re.S)[1]) + EXTRA


def odds(p, least=1e-3):
    p = np.clip(p, least, 1 - least)
    return np.log(p / (1 - p))


def sure(z):
    return 1 / (1 + np.exp(-z))


def read(path):
    """The rows, in the order of their ids. Two families under one id would give one the answers of the other."""
    rows = {}
    for line in open(path):
        row = json.loads(line)
        if row["id"] in rows:
            raise ValueError(f"{row['id']} is the id of two families")
        rows[row["id"]] = row
    return [rows[i] for i in sorted(rows)]


class Data:
    def __init__(self, rows):
        said = sorted((s, place, n, word == "useful") for n, r in enumerate(rows) for s, place, word in r["said"])
        self.sessions = sorted({s for s, *_ in said})
        self.of = np.array([self.sessions.index(s) for s, *_ in said])
        self.item = np.array([n for *_, n, _ in said])
        self.said = np.array([u for *_, u in said], float)
        count = np.bincount(self.item)
        self.true, self.part = np.bincount(self.item, self.said) / count, 1 / count[self.item]
        self.repo, self.kind = np.array([r["repo"] for r in rows]), np.array([r["kind"] for r in rows])
        self.weight, self.before = np.array([r["weight"] for r in rows]), np.array([r["before"] for r in rows])
        self.numbers = np.array([r["numbers"] for r in rows], np.float32)
        self.few = few(self.numbers, self.before, self.kind)

    def folds(self, seed):
        order = np.random.RandomState(seed).permutation(sorted(set(self.repo))).tolist()
        return np.array([order.index(r) % FOLDS for r in self.repo])


def few(numbers, before, kind):
    """The line's: in the order of LINE in model.rs."""
    of = {n: numbers[:, i] for i, n in enumerate(names())}
    apart, start = np.isin(kind, APART), odds(before, 0.01)

    def log(n):
        return np.log1p(np.maximum(of[n], 0))

    return np.column_stack([
        start, start * apart, apart, kind == "block", np.isin(kind, WIDE), np.where(apart, of["score"], 0), np.maximum(of["meaning"], 0),
        log("statements_least"), log("saved_statements"), log("tokens_least"), of["test_both"], of["twins"], of["same_file"],
        of["same_name"], log("members"), of["alike"], np.maximum(of["ahead"], -1), of["control_share"], of["calls_share"],
        of["trivial"]]).astype(float)


def trees(d, rows, starts, leaves=LEAVES):
    base = odds(np.average(d.said[rows], weights=d.part[rows]))
    seen = lgb.Dataset(d.numbers[d.item[rows]], d.said[rows], weight=d.part[rows], init_score=base + starts[d.of[rows]])
    return base, lgb.train(PARAMS | {"num_leaves": leaves}, seen, ROUNDS)


def line(d, rows):
    x = d.few[d.item[rows]]
    mean, spread = x.mean(0), x.std(0) + 1e-6
    fit = LogisticRegression(C=0.1, max_iter=3000).fit((x - mean) / spread, d.said[rows], sample_weight=d.part[rows])
    slopes = fit.coef_[0] / spread
    return float(fit.intercept_[0] - (slopes * mean).sum()), slopes


def milder(d):
    """How far each session is from what its families should get, pulled toward nothing."""
    none, p, fold = np.zeros(len(d.sessions)), np.zeros(len(d.true)), d.folds(1)
    for f in range(FOLDS):
        base, model = trees(d, np.flatnonzero(fold[d.item] != f), none, 6)
        p[fold == f] = sure(base + model.predict(d.numbers[fold == f], raw_score=True))
    out = none.copy()
    for s in range(len(out)):
        m = d.of == s
        should = p[d.item[m]].mean()
        out[s] = odds((d.said[m].sum() + PULL * should) / (m.sum() + PULL)) - odds(should)
    return out


def held_out(d, starts, seed):
    p, fold = np.zeros(len(d.true)), d.folds(seed)
    for f in range(FOLDS):
        rows, m = np.flatnonzero(fold[d.item] != f), fold == f
        (base, model), (start, slopes) = trees(d, rows, starts), line(d, rows)
        p[m] = (sure(base + model.predict(d.numbers[m], raw_score=True)) + sure(d.few[m] @ slopes + start)) / 2
    return p


def show(name, d, p):
    order = np.argsort(-p, kind="stable")
    good = np.cumsum(d.true[order])
    share = good / np.arange(1, len(p) + 1)
    loss = -np.mean(d.true * np.log(np.clip(p, 1e-3, 1)) + (1 - d.true) * np.log(np.clip(1 - p, 1e-3, 1)))
    kept = {s: round(float(max(np.append(good[share >= s], 0)) / good[-1]), 2) for s in (0.8, 0.7, 0.6)}
    print(f"{name}: log loss {loss:.3f}, useful in the first 50, 100, 200 {[round(float(share[min(n, len(p)) - 1]), 2) for n in (50, 100, 200)]}, useful kept at {kept}")


def limit(d, p, wanted=0.8, some=0.1):
    """What is told from each chance on, and the lowest that the rule accepts, or None."""
    copies = np.flatnonzero(~np.isin(d.kind, APART))
    order = copies[np.argsort(-p[copies], kind="stable")]
    good, weight = np.cumsum((d.true * d.weight)[order]), np.cumsum(d.weight[order])
    for least in (0.3, 0.4, 0.5, 0.6, 0.7):
        n = int((p[order] >= least).sum())
        if n:
            said = np.average(p[order[:n]], weights=d.weight[order[:n]])
            print(f"  from {least}: {n} read, {good[n - 1] / weight[n - 1]:.2f} useful, said {said:.2f}, {good[n - 1] / good[-1]:.2f} of the useful copies told")
    fit = np.flatnonzero((good / weight >= wanted) & (good / good[-1] >= some))
    return float(p[order[fit[-1]]]) if len(fit) else None


def write(d, starts, folder):
    every = np.arange(len(d.item))
    (base, model), (start, slopes) = trees(d, every, starts), line(d, every)
    raw = packed(model, d.numbers.shape[1])
    # The start goes in the leaves of the first tree.
    nodes = struct.unpack_from("<H", raw, 2)[0]
    at = 4 + 9 * nodes
    leaves = np.frombuffer(raw, "<f4", nodes + 1, at) + np.float32(base)
    (folder / "settle.model").write_bytes(raw[:at] + leaves.astype("<f4").tobytes() + raw[at + 4 * (nodes + 1):])
    p = (sure(d.few @ slopes + start) + sure(base + model.predict(d.numbers, raw_score=True))) / 2
    pick = np.random.RandomState(1).permutation(len(p))[:24]
    rows = [[str(d.kind[i]), [float(v) for v in d.numbers[i]], round(float(p[i]), 6)] for i in pick]
    (folder / "settle.test.json").write_text(json.dumps(rows))
    print("const LINE: [f32; %d] = [%s];" % (len(slopes) + 1, ", ".join(repr(float(np.float32(x))) for x in [start, *slopes])))


def main():
    ask = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ask.add_argument("rows")
    ask.add_argument("--write", type=Path)
    a = ask.parse_args()
    d = Data(read(a.rows))
    print(len(d.true), "families,", len(d.said), "readings,", len(set(d.repo)), "repositories,", round(float(d.true.mean()), 3), "useful")
    starts = milder(d)
    show("before", d, d.before)
    p = np.mean([held_out(d, starts, seed) for seed in (1, 2, 3)], 0)
    show("now, mean of three draws", d, p)
    print("limit", limit(d, p))
    if a.write:
        write(d, starts, a.write)


if __name__ == "__main__":
    main()
