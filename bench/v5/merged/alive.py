"""alive.py <lists> <histories> <file for the numbers> <judged lists> <their histories> <rank's folder>: HISTORY.md, 2 and 3."""
import collections
import json
import lzma
import os
import sys

import numpy as np

import fit
import judged as J
from count import holds

HISTORY = "newest oldest two one one_since share_two same_birth youngest most least days_read commits_read one_file".split()
FAR = 400
CODE = len(fit.NAMES)


class Past:
    """What the files of a repository lived through before a commit."""

    def __init__(self, folder, name, commit, most):
        d = json.load(lzma.open(f"{folder}/{name}.json.xz", "rt"))
        h = d["heads"].get(commit)
        self.ok = bool(h)
        if not h:
            return
        order = h["order"][:most]
        self.at, self.read = h["at"], len(order)
        self.when = [d["commits"][c][0] for c in order]
        self.files, self.born = collections.defaultdict(list), {}
        for k, c in enumerate(order):
            for state, f in d["commits"][c][2]:
                self.files[d["files"][f]].append(k)
                if state == "A":
                    self.born[d["files"][f]] = k
        self.took = h["took"]
        self.commits = h["commits"]

    def days(self, k):
        return min(FAR, max(0, (self.at - self.when[k]) / 86400))

    def numbers(self, paths):
        paths = list(dict.fromkeys(paths))[:10]
        touched = [self.files.get(p, []) for p in paths]
        last = [self.days(t[0]) if t else FAR for t in touched]
        if len(paths) == 1:
            two, one, since = len(touched[0]), 0, 0
        else:
            by = collections.Counter(k for t in touched for k in t)
            two = sum(n > 1 for n in by.values())
            one = len(by) - two
            common = min((k for k, n in by.items() if n > 1), default=None)
            since = sum(k < common for k in by) if common is not None else -1
        born = [self.born.get(p) for p in paths]
        same = -1 if all(b is None for b in born) else int(len(set(born)) == 1)
        counts = [len(t) for t in touched]
        return (min(last), max(last), two, one, since, two / max(1, two + one), same, min([self.days(b) for b in born if b is not None], default=FAR), max(counts), min(counts),
                self.days(self.read - 1) if self.read else 0, self.read, len(paths) == 1)


def named(repo):
    return repo.replace("/", "__")


def read(folder, past, most, keep, out):
    """Lists of whole functions, with both sorts of numbers."""
    lists, times = [], []
    for r in fit.rows(folder):
        if not r.get("list"):
            continue
        fams = [f["places"] for f in r["families"] if not any(a is not b and a["path"] == b["path"] and a["first"] <= b["last"] and b["first"] <= a["last"] for a in f["places"] for b in f["places"])]
        p = Past(past, named(r["repo"]), r["parent"], most) if fams else None
        if not fams or not p.ok:
            times.append(None if fams else False)
            continue
        times.append(p.took)
        at = [i for i, e in enumerate(r["list"]) if str(e["kind"]) in fit.WHOLE]
        wanted = {q["path"] for f in fams for q in f}
        hits = [[] for _ in fams]
        for k, i in enumerate(at):
            e = r["list"][i]
            places = [(q[0], q[2], q[3]) for q in e["places"] + e["also"] if q[0] in wanted]
            if len(places) > 1:
                for h, f in zip(hits, fams):
                    if holds(places, f, True) >= 2:
                        h.append(k)
        x = np.hstack([fit.numbers(r["list"])[at], np.array([p.numbers([q[0] for q in r["list"][i]["places"]]) for i in at], np.float32).reshape(len(at), len(HISTORY))]).astype(np.float32)
        x.tofile(out)
        lists.append(dict(repo=r["repo"], n=len(at), hits=[np.array(h, int) for h in hits]))
    return lists, times


def slots(score, kinds):
    """Only entries of the same kind change places."""
    out = np.arange(len(score))
    for k in np.unique(kinds):
        at = np.flatnonzero(kinds == k)
        out[at] = at[np.argsort(-score[at], kind="stable")]
    return out


def learn(lists, kept, every, train, cols, leaves, trees):
    """Each kind of each list is a group of its own: what is asked is who comes first among the same kind."""
    import lightgbm as lgb
    X, Y, W, G = [], [], [], []
    for i in train:
        pick, y = kept[i]
        kinds = lists[i]["x"][pick, fit.NAMES.index("kind")]
        for k in np.unique(kinds):
            at = pick[kinds == k]
            if y[at].any() and len(at) > 1:
                X.append(lists[i]["x"][at][:, cols]), Y.append(y[at]), G.append(len(at)), W.append(np.full(len(at), 1 / every[lists[i]["repo"]]))
    w = np.concatenate(W)
    return lgb.train(dict(objective="lambdarank", num_leaves=leaves, learning_rate=.08, min_data_in_leaf=60, lambda_l2=5, verbosity=-1, num_threads=2, seed=1, lambdarank_truncation_level=30, feature_fraction=.8,
                          bagging_fraction=.8, bagging_freq=1, deterministic=True), lgb.Dataset(np.concatenate(X), np.concatenate(Y), weight=w / w.mean(), group=G), trees)


def spread(d, rng):
    low, high = np.percentile(d[rng.integers(0, len(d), (4000, len(d)))].mean(1), [2.5, 97.5])
    return f"{100 * d.mean():+.1f} ({100 * low:+.1f} to {100 * high:+.1f})"


def main():
    folder, past, store, folder2, past2, rank = sys.argv[1:7]
    most = int(os.environ.get("MOST", 1000))
    with open(store, "wb") as o:
        lists, times = read(folder, past, most, None, o)
    width, at = CODE + len(HISTORY), 0
    every_ = np.memmap(store, np.float32, "r", shape=(sum(l["n"] for l in lists), width))
    for l in lists:
        l["x"], at = every_[at:at + l["n"]], at + l["n"]
    every = collections.Counter(l["repo"] for l in lists)
    print(len(lists), "lists with a history,", sum(t is None for t in times), "without;", len(every), "repositories,", at, "entries that are whole functions", flush=True)
    folds = np.array([fit.fold(l["repo"]) for l in lists])
    rng, kept = np.random.default_rng(7), []
    kind = fit.NAMES.index("kind")
    for l in lists:
        y = np.zeros(l["n"], np.int8)
        for h in l["hits"]:
            y[h] = 1
        kept.append((np.unique(np.concatenate([np.flatnonzero(y), np.arange(min(200, len(y))), rng.permutation(len(y))[:200]])).astype(int), y))
    say = lambda name, s: print(f"{name:60}" + "  ".join(f"{100 * v:5.1f}" for v in s.mean(0)), flush=True)
    base = fit.shares(lists, [np.arange(l["n"]) for l in lists])
    say("whole functions, today's order", base)
    H = {n: CODE + i for i, n in enumerate(HISTORY)}
    # What the right ones look like beside the others of their list and kind.
    for n in HISTORY[:10]:
        v = []
        for l, (_, y) in zip(lists, kept):
            for k in np.unique(l["x"][y > 0, kind]):
                same = l["x"][:, kind] == k
                x, right = l["x"][same, H[n]], y[same] > 0
                if (~right).any():
                    v.append(np.mean([(x[~right] < a).mean() + .5 * (x[~right] == a).mean() for a in x[right]]))
        print(f"   {n:12} of a merged one is above that of {100 * np.mean(v):.0f} in 100 others of its kind")
    for name, sign in (("newest", -1), ("two", 1), ("share_two", 1), ("one_since", 1), ("youngest", -1)):
        s = fit.shares(lists, [slots(sign * l["x"][:, H[name]], l["x"][:, kind]) for l in lists])
        say(f"{name} alone, kind against kind", s)
    hist, code, chance = list(range(CODE, width)), list(range(CODE)), fit.NAMES.index("chance")
    best = None
    for title, cols in (("history", hist), ("history and chance", [chance, *hist]), ("code and history", code + hist), ("code", code)):
        for leaves, trees in ((4, 60), (8, 200)):
            scores, gain = [None] * len(lists), np.zeros(len(cols))
            for k in range(5):
                model = learn(lists, kept, every, [i for i in range(len(lists)) if folds[i] != k and kept[i][1].any()], cols, leaves, trees)
                gain += model.feature_importance("gain")
                for i in np.flatnonzero(folds == k):
                    scores[i] = model.predict(lists[i]["x"][:, cols]) if lists[i]["n"] else np.zeros(0)
            s = fit.shares(lists, [slots(v, l["x"][:, kind]) for v, l in zip(scores, lists)])
            say(f"{title} {leaves}x{trees}, kind against kind", s)
            print("     first 20:", spread(s[:, 1] - base[:, 1], rng), " most used:", ", ".join(f"{(fit.NAMES + HISTORY)[cols[i]]} {100 * gain[i] / gain.sum():.0f}" for i in np.argsort(-gain)[:7]), flush=True)
            free = fit.shares(lists, [np.argsort(-v, kind="stable") for v in scores])
            say("     free among whole functions", free)
            if title != "code" and (best is None or s[:, 1].mean() > best[1][:, 1].mean()):
                best = f"{title} {leaves}x{trees}", s
    print("BEST with history:", best[0], "first 20", spread(best[1][:, 1] - base[:, 1], rng))

    # 3. Useful, or only being worked on.
    signal = learn(lists, kept, every, [i for i in range(len(lists)) if kept[i][1].any()], hist, 4, 60)
    votes, rows, none = J.votes(rank), [], 0
    for r in fit.rows(folder2):
        if not r.get("list") or r["repo"] not in votes:
            continue
        p = Past(past2, r["repo"], r["commit"], most)
        if not p.ok:
            none += 1
            continue
        for fams, share, who in votes[r["repo"]]:
            paths = {q["path"] for q in fams}
            hits = [i for i, e in enumerate(r["list"]) if sum(q[0] in paths for q in e["places"] + e["also"]) > 1 and holds([(q[0], q[2], q[3]) for q in e["places"] + e["also"]], fams, True) >= 2]
            if hits:
                size = lambda i: abs(np.mean([q[3] - q[2] + 1 for q in r["list"][i]["places"]]) - np.mean([q["last"] - q["first"] + 1 for q in fams])) + abs(len(r["list"][i]["places"]) - len(fams))
                e = r["list"][min(hits, key=size)]
                rows.append((r["repo"], who, str(e["kind"]), e.get("chance") or 0, share >= .5, np.array(p.numbers([q["path"] for q in fams]), np.float32)))
    print(len(rows), "judged families with a history,", none, "repositories without")
    x = np.array([r[5] for r in rows])
    signals = {"THE SIGNAL": signal.predict(x), **{n: x[:, i] for i, n in enumerate(HISTORY[:10])}}
    for name, v in signals.items():
        for who in (("blind", "open"), ("blind",), ("open",)) if name == "THE SIGNAL" else (("blind", "open"),):
            for only in (None, fit.WHOLE) if name == "THE SIGNAL" else (None,):
                half = np.zeros(len(rows), int)
                for k in {r[2] for r in rows}:
                    at = np.array([i for i, r in enumerate(rows) if r[2] == k and r[1] in who and (only is None or r[2] in only)], int)
                    if not len(at):
                        continue
                    at = at[np.argsort([rows[i][3] for i in at], kind="stable")]
                    for band in np.array_split(at, 4):
                        o = band[np.lexsort((np.random.default_rng(1).random(len(band)), v[band]))]
                        half[o[:len(o) // 2]], half[o[len(o) - len(o) // 2:]] = -1, 1
                useful = np.array([r[4] for r in rows], float)
                repos = np.array([r[0] for r in rows])
                up, down = useful[half > 0], useful[half < 0]
                names = np.unique(repos[half != 0])
                group = {n: np.flatnonzero((repos == n) & (half != 0)) for n in names}
                d = []
                for _ in range(1000):
                    at = np.concatenate([group[n] for n in rng.choice(names, len(names))])
                    d.append(useful[at][half[at] > 0].mean() - useful[at][half[at] < 0].mean())
                print(f"{name:12} {'+'.join(who):11} {'whole functions' if only else 'all kinds':16} upper {100 * up.mean():5.1f} % of {len(up)}, lower {100 * down.mean():5.1f} % of {len(down)}: {100 * (up.mean() - down.mean()):+.1f} ({100 * np.percentile(d, 2.5):+.1f} to {100 * np.percentile(d, 97.5):+.1f})", flush=True)


if __name__ == "__main__":
    main()
