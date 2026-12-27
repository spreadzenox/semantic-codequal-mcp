#!/usr/bin/env python3
"""Which library function does this work? Trained on what people called, repositories held out.

    train.py <candidates.jsonl of examples/eval.rs>... [--out <file>] [--show N]

Two models on the same numbers: one orders, one gives the chance that a function is right. A
question counts when at least one function its author called is indexed and is not already called
by the draft. `common` functions, that every program calls, are neither right nor wrong: left out.
"""
import argparse
import json
import sys
import zlib
from collections import defaultdict
from pathlib import Path

import lightgbm as lgb
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from train_pair import packed

SHARED = dict(learning_rate=0.05, num_leaves=15, min_data_in_leaf=60, feature_fraction=0.5, bagging_fraction=0.7, bagging_freq=1, lambda_l2=10, verbose=-1, num_threads=10, seed=1)
ORDER = dict(SHARED, objective="lambdarank", lambdarank_truncation_level=8)
SPEAK = dict(SHARED, objective="binary")
ROUNDS = 220
FOLDS = 5


def fold(r):
    return zlib.crc32(r["repo"].encode()) % FOLDS


def load(paths):
    rows, names = [], None
    for path in paths:
        for line in open(path):
            r = json.loads(line)
            if "names" in r:
                names = r["names"]
                continue
            called = names.index("called_already")
            done = {i for i, l in enumerate(r["labels"]) if l[1]}
            kept = [x for x in r["found"] if not x["c"] and not x["f"][called] and not (x["r"] is not None and x["r"] in done)]
            r["x"] = np.array([x["f"] for x in kept], "f4").reshape(-1, len(names))
            r["y"] = np.array([x["r"] is not None for x in kept], bool)
            r["hits"] = [x["r"] for x in kept]
            r["names"] = [x["n"] for x in kept]
            r["asks"] = any(not l[1] for l in r["labels"])
            r["found"] = None
            rows.append(r)
    return rows, names


def whole(r):
    """Whether a library function does the work: a short function around one or two calls, or an
    answer to a question. In the others the calls are only a part of it."""
    return r["kind"] in ("asked", "commit") or (r["note"].get("statements") or 99) <= 3 and len(r["labels"]) + r["missing"] <= 2


def fit(rows):
    """Every row teaches both: one where the library does only a part of the work is what a request
    of an agent looks like, and a model that never saw it answered would say nothing."""
    known = [r for r in rows if r["y"].any()]
    order = lgb.train(ORDER, lgb.Dataset(np.concatenate([r["x"] for r in known]), np.concatenate([r["y"] for r in known]).astype(int), group=[len(r["y"]) for r in known]), ROUNDS)
    every = [r for r in rows if len(r["y"])]
    speak = lgb.train(SPEAK, lgb.Dataset(np.concatenate([r["x"] for r in every]), np.concatenate([r["y"] for r in every]).astype(int)), ROUNDS)
    return order, speak


def report(rows):
    groups = defaultdict(list)
    for r in rows:
        if whole(r) or not r["asks"]:
            groups[r["kind"], r["mode"]].append(r)
        if r["note"].get("agreed"):
            keep = {i for i, l in enumerate(r["labels"]) if l[0] in r["note"]["agreed"]}
            if keep:
                groups["asked, two answers name it", r["mode"]].append(dict(r, y=np.array([h in keep for h in r["hits"]], bool)))
        if r["kind"] in ("comment", "draft"):
            groups[r["kind"] + ", any call of the author", r["mode"]].append(r)
        if r["kind"] == "commit" and r["note"].get("gone"):
            groups["commit, helper removed", r["mode"]].append(r)
    for (kind, mode), mine in sorted(groups.items()):
        good, bad = [r for r in mine if r["asks"]], [r for r in mine if not r["asks"]]
        print(f"== {kind}, {mode}: {len(good)} questions, {len(bad)} controls")
        for lang in ("all", *sorted({r["lang"] for r in good})):
            some = [r for r in good if lang in ("all", r["lang"])]
            top = defaultdict(int)
            for r in some:
                y = r["y"][np.argsort(-r["s"], kind="stable")]
                for n in (1, 3, 5, 10):
                    top[n] += y[:n].any()
            print(f"  {lang:11} n={len(some):4} in the lot {np.mean([r['y'].any() for r in some]):.2f}  " + "  ".join(f"top{n} {top[n] / len(some):.3f}" for n in top))
        if good:
            print("  speaks at: a right one among three shown | none is right | controls disturbed")
            for t in (0.05, 0.1, 0.15, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7):
                speaks = lambda r: len(r["p"]) > 0 and r["p"][np.argsort(-r["s"], kind="stable")[:3]].max() >= t
                said = [r for r in good if speaks(r)]
                hit = sum(any(r["y"][i] and r["p"][i] >= t for i in np.argsort(-r["s"], kind="stable")[:3]) for r in said)
                print(f"  {t:.2f}  {hit / len(good):.3f} | {(len(said) - hit) / len(good):.3f} | {np.mean([speaks(r) for r in bad]) if bad else 0:.3f}")
    print("== known by its answers")
    for kind in sorted({r["kind"] for r in rows}):
        mine = [r for r in rows if r["kind"] == kind and r["mode"] == "draft"]
        said = [r for r in mine if r["known"]]
        last = lambda n: n.rsplit(".", 1)[-1].lower()
        right = [r for r in said if {last(k) for k in r["known"]} & {last(l[0]) for l in r["labels"]}]
        print(f"  {kind}: {len(mine)} drafts, {len(said)} recognised, {len(right)} as their author did; the others: " + "; ".join(f"{r['lang']} {r['function'] or r['note'].get('request')} {r['known'][0]} not {[l[0] for l in r['labels']][:3]}" for r in said if not any(r is x for x in right))[:3000])
    p, y = np.concatenate([r["p"] for r in rows]), np.concatenate([r["y"] for r in rows])
    print("announced -> true:", "  ".join(f"{p[m].mean():.2f} -> {y[m].mean():.2f} ({m.sum()})" for a in np.arange(0.05, 1, 0.1) if (m := (p >= a) & (p < a + 0.1)).sum() > 15))


def main():
    a = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    a.add_argument("candidates", nargs="+")
    a.add_argument("--out")
    a.add_argument("--show", type=int, default=0)
    a = a.parse_args()
    rows, names = load(a.candidates)
    print(len(rows), "rows;", sum(r["asks"] for r in rows), "questions; labels not indexed:", sum(r["missing"] for r in rows), "of", sum(r["missing"] + len(r["labels"]) for r in rows))
    for f in range(FOLDS):
        order, speak = fit([r for r in rows if fold(r) != f])
        for r in rows:
            if fold(r) == f:
                r["s"], r["p"] = (order.predict(r["x"]), speak.predict(r["x"])) if len(r["y"]) else (np.zeros(0), np.zeros(0))
    report(rows)
    gain = sorted(zip(order.feature_importance("gain"), names), reverse=True)
    print("order:", ", ".join(f"{n} {g / sum(x for x, _ in gain):.2f}" for g, n in gain[:20]))
    if a.show:
        import random
        some = [r for r in rows if r["asks"] and whole(r)]
        random.Random(1).shuffle(some)
        for r in some[: a.show]:
            best = np.argsort(-r["s"])[:5]
            print(f"\n[{r['kind']} {r['mode']} {r['lang']}] {r['repo']} {r['function']} {(r['note'].get('request') or '')[:90]!r} wants {r['labels']}\n   ", "; ".join(f"{'*' if r['y'][i] else ''}{r['names'][i]} {r['p'][i]:.2f}" for i in best))
        lost = [r for r in rows if r["asks"] and whole(r) and r["mode"] == "request" and not r["y"].any()]
        random.Random(2).shuffle(lost)
        late = [r for r in rows if r["asks"] and r["kind"] == "asked" and r["mode"] == "request" and not r["y"][np.argsort(-r["s"], kind="stable")[:5]].any()]
        random.Random(3).shuffle(late)
        print("\nnone right among the first five:")
        for r in late[: a.show]:
            print(f"  [{r['lang']}] {(r['note'].get('request') or '')[:100]!r} wants {[l[0] for l in r['labels']]}, gives {[r['names'][i] for i in np.argsort(-r['s'], kind='stable')[:5]]}")
        print("\nnot in the lot:")
        for r in lost[: a.show]:
            print(f"  [{r['lang']}] {(r['note'].get('request') or '')[:90]!r} wants {[l[0] for l in r['labels']]}, best {[r['names'][i] for i in np.argsort(-r['s'])[:3]]}")
    if a.out:
        order, speak = fit(rows)
        for model, name in ((order, "order"), (speak, "speak")):
            Path(f"{a.out}.{name}").write_bytes(packed(model, len(names)))


if __name__ == "__main__":
    main()
