"""fit.py <folder> <file for the numbers>: a small order of the list learnt from the functions their authors merged. RULE.md, "Is there room". Folds only."""
import collections
import hashlib
import heapq
import json
import os
import re
import sys

import lightgbm as lgb
import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from count import holds, rows

KINDS, RANKS, LANGUAGES = {}, {}, {}
# Entries whose places are functions: what the miner can meet. The others are parts, lines, values or whole files.
WHOLE = {"job", "exact", "renamed", "gapped", "shape"}
fold = lambda repo: int(hashlib.sha256(("choose:" + repo.lower()).encode()).hexdigest(), 16) % 5
NAMES = ("at kind rank chance saved statements count also lines shortest files folders same_name named near depth among_kind chance_place share_kind length "
         "script page both_long saved_chance language ratio alike_names apart test example of_pair pairs share_chance whole").split()
CODE = re.compile(r"\.(jsx?|tsx?|mjs|cjs|py|java|kts?|swift|go|rs|rb|php|cc?|cpp|cxx|hh?|hpp|cs)$", re.I)


TEST = re.compile(r"(^|/)(tests?|spec|e2e|fixtures?|mocks?)(/|_)|[._-](test|spec)s?\.|Tests?\.\w+$", re.I)
EXAMPLE = re.compile(r"(^|/)(examples?|samples?|demos?|migrations?|scripts?|docs?|benchmarks?|playground)/", re.I)
pair = lambda e: tuple(sorted((p[0], p[1]) for p in e["places"][:2]))


def close(a, b):
    """How much of two names is the same at their start and at their end."""
    a, b = a.rsplit(".", 1)[-1].lower(), b.rsplit(".", 1)[-1].lower()
    k = len(os.path.commonprefix([a, b]))
    m = len(os.path.commonprefix([a[k:][::-1], b[k:][::-1]]))
    return 2 * (k + m) / max(1, len(a) + len(b))


def far(a, b):
    a, b = a.split("/"), b.split("/")
    k = len(os.path.commonprefix([a, b]))
    return len(a) + len(b) - 2 * k


def numbers(list_):
    """What each entry of a list carries, and its place now."""
    n = len(list_)
    kinds = collections.Counter(e["kind"] if isinstance(e["kind"], str) else json.dumps(e["kind"]) for e in list_)
    seen, order = collections.Counter(), {i: k for k, i in enumerate(sorted(range(n), key=lambda i: -(list_[i].get("chance") or 0)))}
    out, pairs = np.zeros((n, len(NAMES)), np.float32), collections.defaultdict(list)
    top = max((e.get("chance") or 0 for e in list_), default=1) or 1
    for i, e in enumerate(list_):
        pairs[pair(e)].append(i)
    nth = {i: k for v in pairs.values() for k, i in enumerate(v)}
    for i, e in enumerate(list_):
        kind = e["kind"] if isinstance(e["kind"], str) else json.dumps(e["kind"])
        places = e["places"] or [["", "", 1, 1]]
        long = [p[3] - p[2] + 1 for p in places]
        paths = [p[0] for p in places]
        folders = {p.rpartition("/")[0] for p in paths}
        names = {p[1].rsplit(".", 1)[-1] for p in places}
        near = min((abs(a[2] - b[2]) for a, b in zip(places, places[1:]) if a[0] == b[0]), default=-1)
        seen[kind] += 1
        chance = e.get("chance") or 0
        out[i] = (i, KINDS.setdefault(kind, len(KINDS)), RANKS.setdefault(str(e.get("rank")), len(RANKS)), chance, e.get("saved") or 0, e.get("statements") or 0, e.get("count") or len(places),
                  len(e.get("also", ())), np.mean(long), min(long), len(set(paths)), len(folders), len(names) == 1, all(p[1] for p in places), near,
                  max(p.count("/") for p in paths), seen[kind], order[i], kinds[kind] / n, n, all(CODE.search(p) for p in paths), any(re.search(r"\.(html?|css|scss|vue|svelte|md|ya?ml|json)$", p) for p in paths),
                  min(long[:2]), chance * (e.get("saved") or 0), LANGUAGES.setdefault(paths[0].rsplit(".", 1)[-1].lower()[:5], len(LANGUAGES)), min(long[:2]) / max(long[:2]),
                  close(places[0][1], places[1][1]) if len(places) > 1 else 0, far(paths[0], paths[1]) if len(paths) > 1 else 0, any(TEST.search(p) for p in paths),
                  any(EXAMPLE.search(p) for p in paths), nth[i], len(pairs[pair(e)]), chance / top, kind in WHOLE)
    return out


def read(folder):
    lists, kept = [], open(sys.argv[2], "wb")
    for r in rows(folder):
        if not r.get("list"):
            continue
        fams = [f["places"] for f in r["families"] if not any(a is not b and a["path"] == b["path"] and a["first"] <= b["last"] and b["first"] <= a["last"] for a in f["places"] for b in f["places"])]
        if not fams:
            continue
        wanted = {p["path"] for f in fams for p in f}
        hits = [set() for _ in fams]
        for i, e in enumerate(r["list"]):
            places = [(p[0], p[2], p[3]) for p in e["places"] + e["also"] if p[0] in wanted]
            if len(places) > 1:
                for h, f in zip(hits, fams):
                    if holds(places, f, True) >= 2:
                        h.add(i)
        known, ends, files = {}, [0], []
        for e in r["list"]:
            files += sorted({known.setdefault(p[0], len(known)) for p in e["places"]})
            ends.append(len(files))
        x, ids = numbers(r["list"]), {}
        pairs = np.array([ids.setdefault(pair(e), len(ids)) for e in r["list"]], np.int32)
        x.tofile(kept)
        lists.append(dict(repo=r["repo"], n=len(x), pair=pairs, hits=[np.array(sorted(h), int) for h in hits], files=np.array(files, np.int32), ends=np.array(ends, np.int32)))
    kept.close()
    every, at = np.memmap(sys.argv[2], np.float32, "r", shape=(sum(l["n"] for l in lists), len(NAMES))), 0
    for l in lists:
        l["x"], at = every[at:at + l["n"]], at + l["n"]
    return lists


def varied(score, l, most=300):
    """The best first, each worth less the more entries of the same files were taken: what the list does now."""
    files = lambda i: l["files"][l["ends"][i]:l["ends"][i + 1]].tolist()
    place = np.empty(len(score), int)
    place[np.argsort(-score, kind="stable")] = np.arange(len(score))
    taken, heap, out = collections.Counter(), [(float(p + 1), i, 0) for i, p in enumerate(place)], []
    heapq.heapify(heap)
    while heap and len(out) < most:
        _, i, k = heapq.heappop(heap)
        now = max((taken[f] for f in files(i)), default=0)
        if now != k:
            heapq.heappush(heap, (float((place[i] + 1) * (1 + now)), i, now))
            continue
        out.append(i)
        taken.update(files(i))
    return np.array(out)


def shares(lists, orders, tops=(10, 20, 50, 300)):
    by = collections.defaultdict(list)
    for l, order in zip(lists, orders):
        place = np.full(l["n"], 10**9)
        place[order] = np.arange(len(order))
        first = [place[h].min() if len(h) else 10**9 for h in l["hits"]]
        by[l["repo"]].append([np.mean([f < k for f in first]) for k in tops])
    return np.array([np.mean(v, 0) for v in by.values()])


def learn(lists, kept, every, train, cols, objective, leaves, trees):
    x = np.concatenate([lists[i]["x"][kept[i][0]][:, cols] for i in train])
    y = np.concatenate([kept[i][1][kept[i][0]] for i in train])
    w = np.concatenate([np.full(len(kept[i][0]), 1 / every[lists[i]["repo"]] / (max(1, kept[i][1].sum()) if objective == "binary" else 1)) for i in train])
    data = lgb.Dataset(x, y, weight=w / w.mean(), group=[len(kept[i][0]) for i in train] if objective == "lambdarank" else None)
    return lgb.train(dict(objective=objective, num_leaves=leaves, learning_rate=.08, min_data_in_leaf=60, lambda_l2=5, verbosity=-1, num_threads=2, seed=1, lambdarank_truncation_level=30,
                           feature_fraction=.8, bagging_fraction=.8, bagging_freq=1, deterministic=True), data, trees)


def main():
    lists = read(sys.argv[1])
    every = collections.Counter(l["repo"] for l in lists)
    print(len(lists), "lists,", len(every), "repositories,", sum(len(l["x"]) for l in lists), "entries; kinds", KINDS, RANKS)
    folds = np.array([fold(l["repo"]) for l in lists])
    say = lambda name, s: print(f"{name:76}" + "  ".join(f"{100 * v:5.1f}" for v in s.mean(0)), flush=True)
    now = shares(lists, [np.arange(len(l["x"])) for l in lists])
    say("now", now)
    col = {n: i for i, n in enumerate(NAMES)}
    for name, value in (("chance", lambda x: x[:, col["chance"]]), ("chance x saved", lambda x: x[:, col["saved_chance"]]), ("saved", lambda x: x[:, col["saved"]]), ("shortest", lambda x: x[:, col["shortest"]])):
        say(name, shares(lists, [np.argsort(-value(l["x"]), kind="stable") for l in lists]))
    kept, rng = [], np.random.default_rng(7)
    for l in lists:
        y = np.zeros(len(l["x"]), np.int8)
        for h in l["hits"]:
            y[h] = 1
        # All that is right, the first two hundred, and two hundred of the others.
        pick = np.unique(np.concatenate([np.flatnonzero(y), np.arange(min(200, len(y))), rng.permutation(len(y))[:200]]))
        kept.append((pick, y))
    best, first = None, len(NAMES) - 10
    wanted = sys.argv[3] if len(sys.argv) > 3 else None
    grid = [("numbers of the first grid", list(range(first)), "lambdarank", 8, 200), ("all", list(range(len(NAMES))), "lambdarank", 8, 200), ("all", list(range(len(NAMES))), "binary", 8, 200),
            ("all", list(range(len(NAMES))), "lambdarank", 16, 300), ("all but kind", [i for i, n in enumerate(NAMES) if n not in ("kind", "whole", "among_kind", "share_kind")], "lambdarank", 8, 200)]
    whole = col["whole"]
    if wanted:
        # The setting chosen, taught on every fold, written for judged.py and closed.py.
        title, cols, objective, leaves, trees = grid[int(wanted)]
        model = learn(lists, kept, every, [i for i in range(len(lists)) if kept[i][1].any()], cols, objective, leaves, trees)
        model.save_model(sys.argv[4])
        json.dump(dict(columns=cols, kinds=KINDS, ranks=RANKS, languages=LANGUAGES, setting=[title, objective, leaves, trees]), open(sys.argv[4] + ".json", "w"))
        return
    for title, cols, objective, leaves, trees in grid:
        scores, gain = [None] * len(lists), np.zeros(len(cols))
        for k in range(5):
            train = [i for i in range(len(lists)) if folds[i] != k and kept[i][1].any()]
            model = learn(lists, kept, every, train, cols, objective, leaves, trees)
            gain += model.feature_importance("gain")
            for i in np.flatnonzero(folds == k):
                scores[i] = model.predict(lists[i]["x"][:, cols])
        print("  most used:", ", ".join(f"{NAMES[cols[i]]} {100 * gain[i] / gain.sum():.0f}" for i in np.argsort(-gain)[:10]))
        for how in ("plain", "pairs once", "functions among themselves"):
            orders = []
            for s, l in zip(scores, lists):
                o = np.argsort(-s, kind="stable")
                if how == "pairs once":
                    # An entry that tells again two functions already told waits for the others.
                    again = np.ones(l["n"], bool)
                    again[np.unique(l["pair"][o], return_index=True)[1]] = False
                    o = np.concatenate([o[~again], o[again]])
                elif how != "plain":
                    # The places of the list that hold functions keep holding functions: only their order changes.
                    is_whole = l["x"][:, whole] > 0
                    now_ = np.arange(l["n"])
                    now_[is_whole] = o[is_whole[o]]
                    o = now_
                orders.append(o)
            s = shares(lists, orders)
            name = f"{title}, {objective} {leaves}x{trees}, {how}"
            say(name[:75], s)
            if how != "functions among themselves" and (best is None or s[:, 1].mean() > best[1][:, 1].mean()):
                best = name, s
    d = best[1][:, 1] - now[:, 1]
    rng = np.random.default_rng(3)
    low, high = np.percentile(d[rng.integers(0, len(d), (4000, len(d)))].mean(1), [2.5, 97.5])
    print(f"best: {best[0]}, first 20 {100 * d.mean():+.1f} ({100 * low:+.1f} to {100 * high:+.1f})")


if __name__ == "__main__":
    main()
