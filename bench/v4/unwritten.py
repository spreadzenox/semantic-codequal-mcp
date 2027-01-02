#!/usr/bin/env python3
"""The three models of the chance, on numbers counted as if the function asked about were not written yet.

    chances found <directory of repositories> < asked.jsonl > found.jsonl        (crates/sci-engine/examples/chances.rs)
    unwritten.py <rows.pkl> --found found.jsonl --votes votes.jsonl… --out <directory>

`rows.pkl` comes from `reader.py rows`: the repositories, their folds and the rewrites stay. The numbers of each pair, and the place of the
answer in its search, are those of `found.jsonl`; what is right is the vote of DeepSeek V4.1 Flash alone. A pair whose answer the search no
longer gives has no place counted the new way: it is left out. Before the models are written, both ways are measured on the same pairs with
the same learner, whole repositories left out.
"""
import argparse
import json
import pickle
from pathlib import Path

import numpy as np

import reader
import train_chance as tc


def placed_again(d, file):
    """`{key: numbers and place}` of the pairs whose answer is found again."""
    pairs, out = {p["key"]: p for p in d["pairs"]}, {}
    for line in file.open():
        q = json.loads(line)
        p = pairs.get(q["key"])
        if p is None:
            continue
        a, b, first = p["a"], p["b"], lambda s: s["start_line"]
        last = first(a) + a["code"].count("\n")
        found = [c for c in q["found"] if c["path"] != a["path"] or c["lines"][0] > last or first(a) > c["lines"][1]]
        same = [i for i, c in enumerate(found) if (c["path"], c["lines"][0]) == (b["path"], first(b))]
        same = same or [i for i, c in enumerate(found) if (c["code"] or "").split() == b["code"].split()]
        if same and found[same[0]]["again"] is not None:
            out[q["key"]] = np.r_[found[same[0]]["f"], tc.place(found, same[0])]
    return out


def tell(name, p, y, w):
    said = [f"{t}: {(p >= t).sum()} told, {np.average(y[p >= t], weights=w[p >= t]):.2f} right, finds {np.sum((w * y)[p >= t]) / np.sum(w * y):.2f}" for t in (0.4, 0.5)]
    print(f"{name:24} average precision {reader.ap(p, y, w):.3f} | {' | '.join(said)}")


def main():
    a = argparse.ArgumentParser()
    a.add_argument("rows", type=Path)
    a.add_argument("--found", type=Path, required=True)
    a.add_argument("--votes", type=Path, nargs="+", required=True)
    a.add_argument("--out", type=Path, required=True)
    a = a.parse_args()
    d = pickle.load(a.rows.open("rb"))
    votes = [v for f in a.votes for v in map(json.loads, f.open()) if "deepseek" in v["model"].lower()]
    vote, new = {v["key"]: float(v["vote"] == "reuse") for v in votes}, placed_again(d, a.found)
    kept = np.array([p["key"] in vote and (p["key"] in new or not np.isfinite(x[-1])) for p, x in zip(d["pairs"], d["X"])])
    keys = [p["key"] for p, k in zip(d["pairs"], kept) if k]
    old, y, w, now, f = d["X"][kept], np.array([vote[k] for k in keys]), d["w"][kept], d["now"][kept].astype(bool), d["fold"][kept]
    X = np.array([new.get(k, x) for k, x in zip(keys, old)], np.float32)
    print(f"{len(y)} pairs of {len(kept)}, {sum(k in new for k in keys)} with their new place, {y.mean():.0%} to reuse")
    pairs, even, placed = X.shape[1] - 4, np.ones(len(y)), np.isfinite(X[:, -1])
    signs = [tc.SIGNS.get(n, 0) for n in d["names"][:pairs]]
    U, right, own, gone = d["drafts"]
    share = np.array([1 - tc.SHARE if g else tc.SHARE for g in gone]) * np.where(gone, tc.GONE, 1) * (own != "names of their own")
    share = share / share.sum() * (tc.SHARE + (1 - tc.SHARE) * tc.GONE)

    def taught(X, more, m):
        """`reuse.model`, on the pairs `m` and the rewrites."""
        c = np.r_[w[m] / w[m].sum() * (1 - tc.SHARE) * (1 - tc.GONE), share]
        older = more * np.r_[~now[m], np.zeros(len(right), bool)]
        return tc.Learnt(np.vstack([X[m], U])[c > 0], np.r_[y[m], right][c > 0], c[c > 0], signs + [1, 1, 1, -1], older[c > 0], 150)

    for way, x in (("already there", old), ("not yet written", X)):
        pair = x[:, :pairs]
        more = tc.easier(f, pair, y, even, signs, ~now)
        said = tc.left_out(f, pair, lambda m, z: tc.Learnt(pair[m], y[m], even[m], signs, more * ~now[m]).predict(z))
        tell(f"{way}, chance", said, y, even)
        tell(f"{way}, known", reader.chance(tc.left_out(f, x, lambda m, z: reader.stack(x[m], y[m])(z))), y, even)
        for k in range(reader.FOLDS):
            said[placed & (f == k)] = taught(x, more, placed & (f != k)).predict(x[placed & (f == k)])
        tell(f"{way}, reuse", said, y, even)
    a.out.mkdir(exist_ok=True)
    tc.save(a.out / "chance.model", tc.Learnt(X[:, :pairs], y, even, signs, more * ~now), X[:, :pairs], d["names"][:pairs])
    tc.save(a.out / "reuse.model", taught(X, more, placed), X[placed], d["names"])
    pickle.dump(d | {"X": X, "y": y}, (a.out / "rows.pkl").open("wb"))
    reader.known(argparse.Namespace(rows=a.out / "rows.pkl", out=a.out / "known.model"))


if __name__ == "__main__":
    main()
