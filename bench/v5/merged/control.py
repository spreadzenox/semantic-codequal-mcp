"""control.py <folder> <file for the numbers>: is what the learnt order gains a better choice, or only that the miner sees whole functions and nothing else?
Written after the second grid had shown it (functions among themselves: nothing gained)."""
import collections
import sys

import numpy as np

import fit


def main():
    lists = fit.read(sys.argv[1])
    every = collections.Counter(l["repo"] for l in lists)
    folds = np.array([fit.fold(l["repo"]) for l in lists])
    col = {n: i for i, n in enumerate(fit.NAMES)}
    say = lambda name, s: print(f"{name:76}" + "  ".join(f"{100 * v:5.1f}" for v in s.mean(0)), flush=True)
    whole = [l["x"][:, col["whole"]] > 0 for l in lists]
    now = fit.shares(lists, [np.arange(l["n"]) for l in lists])
    say("now", now)
    print("share of the first 20 that are whole functions", round(float(np.mean([w[:20].mean() for w in whole])), 3), "of the list", round(float(np.mean([w.mean() for w in whole])), 3))
    first = fit.shares(lists, [np.concatenate([np.flatnonzero(w), np.flatnonzero(~w)]) for w in whole])
    say("nothing learnt: whole functions first, today's order in both", first)
    # Lists of whole functions only: today's order against one taught on them alone.
    small = []
    for l, w in zip(lists, whole):
        at = np.flatnonzero(w)
        back = {int(a): i for i, a in enumerate(at)}
        small.append(dict(repo=l["repo"], n=len(at), x=l["x"][at], hits=[np.array(sorted(back[int(h)] for h in hs if int(h) in back), int) for hs in l["hits"]], pair=l["pair"][at]))
    rng, kept = np.random.default_rng(7), []
    for l in small:
        y = np.zeros(l["n"], np.int8)
        for h in l["hits"]:
            y[h] = 1
        kept.append((np.unique(np.concatenate([np.flatnonzero(y), np.arange(min(200, len(y))), rng.permutation(len(y))[:200]])).astype(int), y))
    base = fit.shares(small, [np.arange(l["n"]) for l in small])
    say("functions only, today's order", base)
    say("functions only, by the chance", fit.shares(small, [np.argsort(-l["x"][:, col["chance"]], kind="stable") for l in small]))
    cols = list(range(len(fit.NAMES)))
    for objective, leaves, trees in (("lambdarank", 8, 200), ("binary", 8, 200), ("lambdarank", 4, 60)):
        scores = [None] * len(small)
        for k in range(5):
            model = fit.learn(small, kept, every, [i for i in range(len(small)) if folds[i] != k and kept[i][1].any()], cols, objective, leaves, trees)
            for i in np.flatnonzero(folds == k):
                scores[i] = model.predict(small[i]["x"]) if small[i]["n"] else np.zeros(0)
        s = fit.shares(small, [np.argsort(-v, kind="stable") for v in scores])
        say(f"functions only, taught on them alone, {objective} {leaves}x{trees}", s)
        d = s[:, 1] - base[:, 1]
        low, high = np.percentile(d[rng.integers(0, len(d), (4000, len(d)))].mean(1), [2.5, 97.5])
        print(f"  first 20 against today's {100 * d.mean():+.1f} ({100 * low:+.1f} to {100 * high:+.1f})", flush=True)


if __name__ == "__main__":
    main()
