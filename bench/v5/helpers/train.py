"""train.py <found folder> <pairs folder> <cache.npz>: puts the small functions in order for a few lines written, and says when to speak.
Learnt from what commits did, not from what a model said. One open repository in five (`choose`) is never trained on."""
import collections
import glob
import gzip
import hashlib
import json
import os
import sys

import lightgbm as lgb
import numpy as np

SHARED = dict(learning_rate=.05, num_leaves=15, min_data_in_leaf=60, feature_fraction=.5, bagging_fraction=.7, bagging_freq=1, lambda_l2=10, verbose=-1, num_threads=3, seed=1, deterministic=True)
key = lambda r: hashlib.sha1(f"{r['repo']} {r['commit']} {r['path']} {r['name']} {r['helper']['name']}".encode()).hexdigest()[:12]
choose = lambda repo: int(hashlib.sha256(("choose:" + repo.lower()).encode()).hexdigest(), 16) % 5 == 0


def load(found, pairs, cache):
    if os.path.exists(cache):
        z = np.load(cache, allow_pickle=True)
        return list(z["names"]), z["asks"].tolist(), z["X"], z["y"], z["q"]
    known = {}
    for p in glob.glob(pairs + "/*.gz"):
        for l in gzip.open(p, "rt"):
            r = json.loads(l)
            known[key(r)] = {k: r[k] for k in ("repo", "commit", "lang", "held", "covered", "there_before", "run", "first", "path", "name", "statements")} | {"helper": r["helper"]["name"]}
    names, asks, X, y, q = None, [], [], [], []
    for p in sorted(glob.glob(found + "/*.gz")):
        for l in gzip.open(p, "rt"):
            d = json.loads(l)
            if "names" in d:
                names = d["names"]
                continue
            a = known[d["id"]] | {"id": d["id"]}
            if "why" not in d:
                a |= {"plain": d["whole"]["plain"], "meaning": d["whole"]["meaning"], "today": d["today"], "run_plain": d["run"]["plain"], "run_meaning": d["run"]["meaning"], "functions": d["functions"], "seconds": d["whole"]["seconds"][1]}
                for x in d["whole"]["found"]:
                    X.append(np.array(x["f"], "f4"))
                    y.append(x["right"] or x["twin"])
                    q.append(len(asks))
            asks.append(a)
    X, y, q = np.stack(X), np.array(y, bool), np.array(q)
    np.savez(cache, names=np.array(names), asks=np.array(asks, dtype=object), X=X, y=y, q=q)
    return names, asks, X, y, q


def ranks(score, y, q, n):
    """Place of the first right one for each ask; 0 when it is not among the candidates."""
    out = np.zeros(n, int)
    order = np.lexsort((-score, q))
    start = np.r_[0, np.flatnonzero(np.diff(q[order])) + 1, len(q)]
    for a, b in zip(start[:-1], start[1:]):
        w = np.flatnonzero(y[order[a:b]])
        if len(w):
            out[q[order[a]]] = w[0] + 1
    return out


def commits(asks, good, pick):
    by = collections.defaultdict(list)
    for i in pick:
        by[asks[i]["repo"], asks[i]["commit"]].append(good[i])
    repo = collections.defaultdict(list)
    for (r, _), v in by.items():
        repo[r].append(np.mean(v))
    return repo


def share(repo):
    rng, R = np.random.default_rng(1), list(repo)
    s = np.array([sum(repo[r]) for r in R])
    n = np.array([len(repo[r]) for r in R])
    boot = [s[i].sum() / n[i].sum() for i in (rng.integers(0, len(R), len(R)) for _ in range(500))]
    return f"{100 * s.sum() / n.sum():5.1f} ({100 * np.quantile(boot, .025):.0f}-{100 * np.quantile(boot, .975):.0f})"


def weights(asks, y, q):
    """A repository counts as the square root of its asks."""
    n = collections.Counter(a["repo"] for a in asks)
    return np.array([1 / np.sqrt(n[asks[i]["repo"]]) for i in q])


def fit(X, y, q, w, objective, rounds, **more):
    params = dict(SHARED, objective=objective, **more)
    group = np.bincount(q)[np.unique(q)] if objective == "lambdarank" else None
    return lgb.train(params, lgb.Dataset(X, y.astype(int), weight=w, group=group), rounds)


if __name__ == "__main__":
    names, asks, X, y, q = load(*sys.argv[1:4])
    col = {n: i for i, n in enumerate(names)}
    n, held = len(asks), np.array([choose(a["repo"]) for a in asks])
    print(n, "asks", len({a["repo"] for a in asks}), "repositories;", held.sum(), "kept to choose; read", sum("plain" in a for a in asks))
    can = np.zeros(n, bool)
    can[q[y]] = True
    train = ~held[q] & can[q]
    w = weights(asks, y, q)
    order = fit(X[train], y[train], q[train], w[train], "lambdarank", 300, lambdarank_truncation_level=8)
    f = lambda k: X[:, col[k]]
    ways = {
        "today's suggest": np.array([a.get("today", 0) for a in asks]),
        "words, calls, literals": np.array([a.get("plain", 0) for a in asks]),
        "shipped encoder": np.array([a.get("meaning", 0) for a in asks]),
        "their sum": ranks(f("alike") + .5 * f("meaning"), y, q, n),
        "the first order": ranks(f("alike") + .5 * f("meaning") + .2 * f("same_file") + .1 * f("same_folder") + .15 * f("whole_words"), y, q, n),
        "trees": ranks(order.predict(X), y, q, n),
        "among the candidates": can.astype(int),
    }
    strata = {"all": lambda a: True, "held under .2": lambda a: a["held"] < .2, ".2 to .5": lambda a: .2 <= a["held"] < .5, ".5 and more": lambda a: a["held"] >= .5, "helper older than ten commits": lambda a: a["there_before"]}
    for title, good in strata.items():
        pick = [i for i in np.flatnonzero(held) if good(asks[i])]
        print(f"\n{title}: {len(pick)} asks    first / first 3")
        for name, r in ways.items():
            print(f"  {name:26}", share(commits(asks, r == 1, pick)), share(commits(asks, (r > 0) & (r <= 3), pick)))
    gain = order.feature_importance("gain")
    print("\n" + " ".join(f"{names[i]} {gain[i] / gain.sum():.0%}" for i in np.argsort(-gain)[:20]))
