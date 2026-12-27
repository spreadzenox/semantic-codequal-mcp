#!/usr/bin/env python3
"""Does a model that reads both functions tell useful alerts from useless ones better than the trees?

    reader.py rows <told.jsonl> --votes … --printed … --found found.jsonl --rewrites … --out rows.pkl
    reader.py renew <rows.pkl> --features f.jsonl --executed e.jsonl     the numbers of another version of sci on the same pairs
    reader.py trees <rows.pkl> --out trees.npz
    reader.py stack <rows.pkl> <trees.npz> --said name=oof.npy … --out stacked.npz
    reader.py known <rows.pkl> --out known.model
    reader.py compare <rows.pkl> <trees.npz> [--said stacked.npz …]

Fixed on 2026-12-27, before any reader was trained:

- Rows: every pair two open models read with `jury.py --ask reuse` (DeepSeek V4.1 Flash, MiniMax M3.1 Flash), as
  `train_chance.py` draws them, in the work repositories. What is right is the average of the two votes: 0, 0.5 or 1.
  No answer of Claude is a label, here or in training.
- Folds: 5, whole repositories, the same for the trees, the reader and the stack of both. The reader never saw a
  function of the repositories it is judged on, in any of its training sets.
- Baseline: the better, by average precision, of the recipes of the trees: the shipped ones (`train_chance.py fit`, `mix`),
  and the learner of the stack without the reader. A gain that comes from learning trees otherwise is not the reader's.
- Average precision counts a pair for its share of votes. Every pair counts the same; `check` weighed as printed is told too.
- Go on only if the stack raises average precision by 0.05 with the 95 % range of a paired bootstrap by repository above 0,
  or if, at the precision the baseline has at 0.5, it finds 1.25 times its useful alerts, with that range above 1.
"""
import argparse
import json
import pickle
from collections import Counter
from pathlib import Path

import numpy as np

import train_chance as tc

FOLDS = 5
DRAWS = 4000


def folds(repos):
    """Repositories dealt by size, each to the fold that has the fewest pairs."""
    many, load, out = Counter(repos), [0] * FOLDS, {}
    for repo, n in sorted(many.items(), key=lambda x: (-x[1], x[0])):
        f = load.index(min(load))
        out[repo] = f
        load[f] += n
    return np.array([out[r] for r in repos])


def rows(a):
    told, y, w, X, now = tc.sample(a)
    answers = {r["key"]: r["found"] for r in map(json.loads, a.found.open())}
    place = []
    for r in told:
        found = [c for c in answers.get(r["key"], ()) if c["path"] != r["path"] or c["lines"][0] > r["lines"][1] or r["lines"][0] > c["lines"][1]]
        same = [i for i, c in enumerate(found) if (c["path"], c["lines"][0]) == (r["best"]["path"], r["best"]["lines"][0])]
        same = same or [i for i, c in enumerate(found) if (c["code"] or "").split() == r["best"]["code"].split()]
        place.append(tc.place(found, same[0]) if same and found[same[0]]["again"] is not None else [np.nan] * 4)
    # A pair that both `check` and `find` tell is one pair.
    first = {}
    for i, r in enumerate(told):
        if r["key"] not in first or (r["by"] == "check" and told[first[r["key"]]]["by"] == "find"):
            first[r["key"]] = i
    kept = sorted(first.values())
    pick = lambda x: np.asarray(x)[kept]
    side = lambda x, code: {"path": x["path"], "name": x["name"], "start_line": x["lines"][0], "code": code[:9000]}
    pairs = [{"key": r["key"], "repo": r["repo"], "lang": r["lang"], "by": r["by"], "told": r["best"]["told"], "a": side(r, r["code"]),
              "b": side(r["best"], r["best"]["code"])} for r in (told[i] for i in kept)]
    U, right, own, gone, _ = tc.rewrites(a.rewrites)
    out = dict(pairs=pairs, y=pick(y), w=pick(w), now=pick(now), X=np.hstack([pick(X), pick(np.array(place, np.float32))]).astype(np.float32),
               fold=folds([p["repo"] for p in pairs]), drafts=(U, right, own, gone), names=[*tc.names(), *tc.PLACE])
    pickle.dump(out, a.out.open("wb"))
    print(len(kept), "pairs,", Counter(p["by"] for p in pairs), "placed", np.isfinite(out["X"][:, -1]).sum(), "useful", out["y"].sum(), "votes split", (out["y"] == .5).sum(), "folds", np.bincount(out["fold"]))


def renew(a):
    """`f.jsonl` from `examples/features.rs`, `e.jsonl` from `examples/executed.rs`; a pair they do not find keeps its old numbers."""
    d = pickle.load(a.rows.open("rb"))
    X, at = d["X"].copy(), {p["key"]: i for i, p in enumerate(d["pairs"])}
    new = [json.loads(x) for x in a.features.read_text().splitlines()[1:]]
    for i, x in enumerate(new):
        if x:
            X[i, :-4] = x["features"]
    placed = 0
    for q in map(json.loads, a.executed.open()):
        i = at[q["key"]]
        p = d["pairs"][i]
        found = [c for c in q["found"] if c["path"] != p["a"]["path"] or c["name"] != p["a"]["name"]]
        same = [k for k, c in enumerate(found) if (c["path"], c["lines"][0]) == (p["b"]["path"], p["b"]["start_line"])]
        X[i, -4:] = tc.place(found, same[0]) if same and found[same[0]]["again"] is not None else [np.nan] * 4
        placed += bool(same)
    print(sum(map(bool, new)), "pairs measured again of", len(new), "; placed", placed, "; numbers that moved", int((np.nan_to_num(X) != np.nan_to_num(d["X"])).any(1).sum()))
    pickle.dump(d | {"X": X}, a.rows.open("wb"))


def grown(X, y, w=None, start=None, rounds=200, seeds=5, **more):
    """A few seeds of small trees: no recipe of the product to follow."""
    import lightgbm as lgb

    params = dict(objective="cross_entropy", learning_rate=0.03, num_leaves=8, min_data_in_leaf=30, lambda_l2=5.0, feature_fraction=0.5,
                  bagging_fraction=0.7, bagging_freq=1, verbose=-1, deterministic=True, num_threads=2) | more
    return [lgb.train(params | {"seed": s}, lgb.Dataset(X, y, weight=w, init_score=start), rounds) for s in range(seeds)]


def stack(X, y, *more, **options):
    """The learner of the stack."""
    trees = grown(X, y, *more, **options)
    return lambda x: np.mean([t.predict(x, raw_score=True) for t in trees], 0)


def stacked(a):
    """The reader beside the numbers of the trees. `oof.npy`: seeds, rows, heads (log odds), each fold said by a reader that never saw it."""
    d = pickle.load(a.rows.open("rb"))
    X, y, f = d["X"], d["y"], d["fold"]
    base, out = np.load(a.trees), {}
    for name, file in (s.split("=") for s in a.said):
        z = np.mean([np.load(x) for x in file.split(",")], 0).mean(0) if "," in file else np.load(file).mean(0)
        out[f"{name} alone"] = chance(z[:, 0])
        # No weight is learnt here: nothing of a fold can reach it.
        out[f"{name} + trees, average"] = chance((z[:, 0] + odds(base["same learner"])) / 2)
        both = np.hstack([X, z]).astype(np.float32)
        out[f"{name} stacked"] = chance(tc.left_out(f, both, lambda m, x: stack(both[m], y[m])(x)))
    np.savez(a.out, **out)


def odds(p):
    p = np.clip(p, 1e-4, 1 - 1e-4)
    return np.log(p / (1 - p))


def known(a):
    """`known.model`: the trees the reader is given, on every row."""
    from train_pair import packed

    d = pickle.load(a.rows.open("rb"))
    X, y = d["X"], d["y"]
    trees = grown(X, y)
    parts = [packed(t, X.shape[1], 1 / len(trees)) for t in trees]
    a.out.write_bytes(parts[0] + b"".join(p[2:] for p in parts[1:]))
    placed = X[np.isfinite(X).all(1)]
    some = placed[::len(placed) // 12][:12]
    said = chance(np.mean([t.predict(some, raw_score=True) for t in trees], 0))
    a.out.with_suffix(".test.json").write_text(json.dumps([[[float(v) for v in x], float(p)] for x, p in zip(some, said)]).replace("]], [[", "]],\n[[") + "\n")
    print(a.out.stat().st_size, "bytes")


def chance(s):
    return 1 / (1 + np.exp(-s))


def trees(a):
    d = pickle.load(a.rows.open("rb"))
    X, y, f, now = d["X"], d["y"], d["fold"], d["now"]
    pair, placed = X[:, :-4], np.isfinite(X[:, -1])
    signs = [tc.SIGNS.get(n, 0) for n in d["names"][:-4]]
    even = np.ones(len(y))
    out = {}
    more = tc.easier(f, pair, y, even, signs, ~now)
    out["chance"] = tc.left_out(f, pair, lambda m, x: tc.Learnt(pair[m], y[m], even[m], signs, more * ~now[m]).predict(x))
    # `reuse.model`, where the search placed the answer; the rewrites hold no repository of the rows' fold apart, which only helps it.
    U, right, own, gone = d["drafts"]
    learnt = own != "names of their own"
    share = np.array([(tc.SHARE if not g else (1 - tc.SHARE) * tc.GONE) for g in gone]) * learnt
    share = share / share.sum() * (tc.SHARE + (1 - tc.SHARE) * tc.GONE)
    p = out["chance"].copy()
    for k in range(FOLDS):
        m, t = placed & (f != k), placed & (f == k)
        real = d["w"][m] / d["w"][m].sum() * (1 - tc.SHARE) * (1 - tc.GONE)
        A, b, c = np.vstack([X[m], U]), np.r_[y[m], right], np.r_[real, share]
        keep = c > 0
        older = more * np.r_[~now[m], np.zeros(len(right), bool)]
        p[t] = tc.Learnt(A[keep], b[keep], c[keep], signs + [1, 1, 1, -1], older[keep], 150).predict(X[t])
    out["shipped"] = p
    out["same learner"] = chance(tc.left_out(f, X, lambda m, x: stack(X[m], y[m])(x)))
    np.savez(a.out, **out)
    for n, p in out.items():
        print(f"{n:14} AP {ap(p, y):.4f}")


def ap(p, y, w=None):
    order = np.argsort(-p, kind="stable")
    w = np.ones(len(y)) if w is None else w
    yes, all_ = np.cumsum((w * y)[order]), np.cumsum(w[order])
    return float(np.sum(yes / all_ * (w * y)[order]) / yes[-1]) if yes[-1] > 0 else 0.0


def at(p, y, w, t):
    m = p >= t
    return ((w * y)[m].sum() / max(w[m].sum(), 1e-9), (w * y)[m].sum() / (w * y).sum())


def found(p, y, w, least):
    """Share of the useful pairs in the longest list whose precision is `least`."""
    order = np.argsort(-p, kind="stable")
    yes, all_ = np.cumsum((w * y)[order]), np.cumsum(w[order])
    good = np.nonzero(yes / np.maximum(all_, 1e-9) >= least)[0]
    return yes[good[-1]] / yes[-1] if len(good) else 0.0


def ranges(p, q, y, w, repo):
    """p against the baseline q, repositories drawn again: difference of average precision, ratio of useful alerts at equal precision."""
    rng, repos = np.random.default_rng(5), sorted(set(repo))
    index = {r: np.nonzero(repo == r)[0] for r in repos}

    def one(i):
        least = at(q[i], y[i], w[i], .5)[0]
        return ap(p[i], y[i], w[i]) - ap(q[i], y[i], w[i]), found(p[i], y[i], w[i], least) / max(found(q[i], y[i], w[i], least), 1e-9)

    whole = one(np.arange(len(y)))
    drawn = np.array([one(np.concatenate([index[repos[j]] for j in rng.integers(0, len(repos), len(repos))])) for _ in range(DRAWS)])
    return [(whole[k], *np.percentile(drawn[:, k], [2.5, 97.5])) for k in (0, 1)]


def compare(a):
    d = pickle.load(a.rows.open("rb"))
    y, repo, w1 = d["y"], np.array([p["repo"] for p in d["pairs"]]), np.ones(len(d["y"]))
    ways = dict(np.load(a.trees))
    base = max(ways, key=lambda n: ap(ways[n], y))
    for file in a.said:
        ways |= dict(np.load(file))
    printed = np.array([p["by"] == "check" for p in d["pairs"]]) & d["now"]
    for title, w in (("every pair", w1), ("check, as printed", d["w"] * printed)):
        m = w > 0
        print(f"\n== {title}: {m.sum()} pairs, {len(set(repo[m]))} repositories, {(w * y).sum() / w.sum():.0%} useful; baseline: {base}")
        for n, p in ways.items():
            (p5, r5), (p7, r7) = at(p[m], y[m], w[m], .5), at(p[m], y[m], w[m], .7)
            line = f"{n:22} AP {ap(p[m], y[m], w[m]):.3f}  at .5 {p5:.2f}/{r5:.2f}  at .7 {p7:.2f}/{r7:.2f}  loss {tc.loss(p[m], y[m], w[m]):.3f}"
            if n != base:
                (g, lo, hi), (x, xl, xh) = ranges(p[m], ways[base][m], y[m], w[m], repo[m])
                line += f"  AP {g:+.3f} ({lo:+.3f} to {hi:+.3f})  useful at equal precision x{x:.2f} ({xl:.2f} to {xh:.2f})"
            print(line)
        for n, p in ways.items():
            print(f"  {n:20}", "  ".join(f"{np.average(p[k], weights=w[k]):.2f}/{np.average(y[k], weights=w[k]):.2f} ({k.sum()})" for lo, hi in tc.BUCKETS for k in [m & (p >= lo) & (p < hi)] if k.any()))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    s = p.add_subparsers(dest="what", required=True)
    r = s.add_parser("rows")
    r.add_argument("told", type=Path)
    for n in ("--votes", "--printed", "--rewrites"):
        r.add_argument(n, type=Path, nargs="+", required=True)
    r.add_argument("--found", type=Path, required=True)
    r.add_argument("--out", type=Path, required=True)
    n = s.add_parser("renew")
    n.add_argument("rows", type=Path)
    n.add_argument("--features", type=Path, required=True)
    n.add_argument("--executed", type=Path, required=True)
    t = s.add_parser("trees")
    t.add_argument("rows", type=Path)
    t.add_argument("--out", type=Path, required=True)
    k = s.add_parser("stack")
    k.add_argument("rows", type=Path)
    k.add_argument("trees", type=Path)
    k.add_argument("--said", nargs="+", required=True)
    k.add_argument("--out", type=Path, required=True)
    n = s.add_parser("known")
    n.add_argument("rows", type=Path)
    n.add_argument("--out", type=Path, required=True)
    c = s.add_parser("compare")
    c.add_argument("rows", type=Path)
    c.add_argument("trees", type=Path)
    c.add_argument("--said", nargs="*", default=[])
    a = p.parse_args()
    {"rows": rows, "renew": renew, "trees": trees, "stack": stacked, "known": known, "compare": compare}[a.what](a)
