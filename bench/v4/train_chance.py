#!/usr/bin/env python3
"""The chance `check` and `find` announce: should this new function call the existing one, or both share one body?

    train_chance.py draw <told.jsonl> --printed w.jsonl --out pairs.jsonl [--most 300]
    train_chance.py asked <told.jsonl> --votes v.jsonl --printed w.jsonl --out asked.jsonl
    train_chance.py fit <told.jsonl> --votes v.jsonl --printed w.jsonl [--out chance.model]
    train_chance.py mix <told.jsonl> --votes v.jsonl --printed w.jsonl --found found.jsonl --rewrites a.jsonl b.jsonl [--share 0.1] [--out reuse.model]

`told.jsonl` comes from `examples/chances.rs`: every function that real commits wrote in the `dev` repositories, and
the first answer given for it. Two open models read the pairs with `jury.py --ask reuse`; what is right is the average
of their votes.

What counts is what somebody meets in one repository: the alerts `check` really prints, one for a family of copies,
and three at most of one repository for each chance announced, as `announced.py` draws them. `draw` takes the pairs
still to be read that way, and every figure is weighed that way, on repositories left out.

`--printed` are the votes on those pairs. `--votes` are older ones, on pairs drawn from every answer, right or not:
read among them, a doubtful pair is called `reuse` more often than among alerts alone. They teach what matters, and
how much easier they were is measured and taken away (`easier`). No figure on `check` comes from them.

`fit` learns on the numbers of `pair.rs` alone: what running both showed changes nothing once they are known, and the
hook, which runs nothing, says the same.

`mix` fits what is told once functions written in other words are looked for too: by `find`, and by `check` for a
change of a few functions. Such rewrites are nearly absent from the commits, so they are added in a share that is
stated, `SHARE`: one function in ten that an agent wrote in our runs was already there in other words. `asked`
writes what `chances found` answers for the judged pairs; the rewrites are those of `train_rewrite.py`.
"""
import argparse
import json
import re
import struct
from collections import Counter, defaultdict
from pathlib import Path

import numpy as np

from jury import key

FOLDS = 8
BUCKETS = ((0, .1), (.1, .3), (.3, .5), (.5, .7), (.7, 1.01))
# Alerts of one repository read, or counted, for each chance announced.
A_REPO = 3
# Under this, nothing is worth a reading.
LEAST = 0.1


def bucket(chance):
    return next(i for i, (lo, hi) in enumerate(BUCKETS) if lo <= chance < hi)


def pair(row):
    side = lambda x, code: {"path": x["path"], "start_line": x["lines"][0], "end_line": x["lines"][1], "name": x["name"], "code": code[:9000]}
    return {"repo": row["repo"], "lang": row["lang"], "a": side(row, row["code"]), "b": side(row["best"], row["best"]["code"])}


def rows(path):
    """The functions written, with the first answer for each."""
    for row in map(json.loads, path.open()):
        best = next(iter(row["found"]), None)
        if best and best["f"] and best["code"]:
            row["best"], row["found"] = best, None
            row["key"] = key(pair(row))
            yield row


def alerts(told):
    """What is printed: every answer of `find`, and one alert of `check` for each family, the likeliest, as `alerts` of `tools.rs`."""
    out, by_repo = [r for r in told if r["by"] == "find"], defaultdict(list)
    for r in told:
        if r["by"] == "check":
            by_repo[r["repo"]].append(r)
    for written in by_repo.values():
        family = {}
        for r in sorted(written, key=lambda r: -r["best"]["told"]):
            places = [(x["path"], x["name"], x["lines"][0]) for x in (r, r["best"])]
            known = [family[p] for p in places if p in family]
            if not known:
                out.append(r)
            for p in places:
                family[p] = known[0] if known else r["key"]
    return out


def votes(paths):
    said = defaultdict(dict)
    for v in (json.loads(x) for path in paths for x in path.open()):
        said[v["key"]][v["model"]] = v["vote"] == "reuse"
    return {k: float(np.mean(list(v.values()))) for k, v in said.items() if len(v) >= 2}


def draw(a):
    read, pools = votes(a.printed), defaultdict(list)
    for r in alerts(list(rows(a.told))):
        if r["by"] == "check" and r["best"]["told"] >= LEAST:
            pools[bucket(r["best"]["told"])].append(r)
    out = {}
    for n, (_, pool) in enumerate(sorted(pools.items(), key=lambda p: -p[0])):
        pool.sort(key=lambda r: r["key"])
        turn, order = Counter(r["repo"] for r in pool if r["key"] in read), []
        for r in (r for r in pool if r["key"] not in read):
            turn[r["repo"]] += 1
            order.append((turn[r["repo"]], r))
        order.sort(key=lambda x: x[0])
        out |= {r["key"]: pair(r) for _, r in order[:(a.most - len(out)) // (len(pools) - n)]}
    a.out.write_text("".join(json.dumps(p) + "\n" for p in out.values()))
    print(len(out), "pairs")


def fold(repo):
    return sum(map(ord, repo)) * 7 % FOLDS


def sample(a):
    """The answers that were read: `(answers, share of the votes that say reuse, weight, numbers, read as printed)`."""
    older, late, told = votes(a.votes), votes(a.printed), list(rows(a.told))
    said, printed = older | late, alerts(told)
    cell = lambda r: (r["by"], r["repo"], bucket(r["best"]["told"]))
    many = Counter(map(cell, printed))
    meets = lambda r: min(many[cell(r)], A_REPO) / many[cell(r)]
    # Each kind counts for what it is among those printed: the pairs were not all drawn alike.
    kept = list({(r["by"], r["key"]): r for r in told if r["key"] in said and many[cell(r)]}.values())
    now = np.array([r["key"] in late for r in kept])
    weight = np.zeros(len(kept))
    for of in (now, ~now):
        kind = lambda r: (r["by"], bucket(r["best"]["told"]), (r["best"]["chance"] or 0) < LEAST)
        there, read = Counter(), Counter()
        for r in printed:
            there[kind(r)] += meets(r)
        # `draw` took each repository in its turn already.
        own = [1.0 if of is now else meets(r) for r in kept]
        for r, much, m in zip(kept, own, of):
            read[kind(r)] += much * m
        weight[of] = [much * there[kind(r)] / read[kind(r)] for r, much, m in zip(kept, own, of) if m]
    weight[now & np.array([r["best"]["told"] < LEAST for r in kept])] = 0
    print(f"{len(kept)} answers read, {now.sum()} of them as `check` prints them, of {len(printed)} in {len({r['repo'] for r in kept})} repositories")
    return kept, np.array([said[r["key"]] for r in kept]), weight, np.array([r["best"]["f"] for r in kept], np.float32), now


# The numbers of `pair.rs` that may move the chance one way only.
UP = "aligned statements_least tokens_ratio saved lines_least exact renamed shape grams grams_least one_to_one"
DOWN = "constructor trivial table test_both only_least only_most changed swap_name swapped_name_uses"
SIGNS = {**dict.fromkeys(UP.split(), 1), **dict.fromkeys(DOWN.split(), -1)}


def names():
    source = (Path(__file__).parents[2] / "crates/sci-engine/src/pair.rs").read_text()
    return re.findall(r'"(\w+)"', source.split("pub const NAMES")[1].split("];")[0])


class Learnt:
    """Trees, on top of what is said before any of them."""

    def __init__(self, X, y, w, signs, easier=None, rounds=120):
        import lightgbm as lgb

        params = dict(objective="cross_entropy", learning_rate=0.05, num_leaves=5, min_data_in_leaf=40, lambda_l2=5.0, feature_fraction=0.7, bagging_fraction=0.8,
                      bagging_freq=1, verbose=-1, seed=7, deterministic=True, num_threads=2, monotone_constraints=signs)
        mean = np.average(y, weights=w)
        self.start = float(np.log(mean / (1 - mean)))
        start = self.start + (0 if easier is None else easier)
        self.trees = lgb.train(params, lgb.Dataset(X, y, weight=w * len(w) / w.sum(), init_score=np.full(len(y), start)), rounds)

    def score(self, X):
        return self.start + self.trees.predict(X, raw_score=True)

    def predict(self, X):
        return 1 / (1 + np.exp(-self.score(X)))


def easier(folds, X, y, w, signs, older, rounds=120):
    """By how much an answer was called right more easily among the older pairs, in log odds, at equal numbers."""
    from sklearn.linear_model import LogisticRegression

    out = 0.0
    for _ in range(3):
        s = left_out(folds, X, lambda m, x: Learnt(X[m], y[m], w[m], signs, out * older[m], rounds).score(x))
        twice, yes, much = np.tile(np.c_[s, older], (2, 1)), np.repeat([1, 0], len(y)), np.r_[w * y, w * (1 - y)]
        out = float(LogisticRegression(C=100).fit(twice, yes, sample_weight=much * len(much) / much.sum()).coef_[0][1])
    return out


def left_out(folds, X, one):
    """What `one(others, X)` says of each repository after learning on the others."""
    out = np.zeros(len(X))
    for f in set(folds):
        out[folds == f] = one(folds != f, X[folds == f])
    return out


def loss(p, y, w):
    p = np.clip(p, 1e-4, 1 - 1e-4)
    return np.average(-(y * np.log(p) + (1 - y) * np.log(1 - p)), weights=w)


def line(name, p, y, w, m):
    cells = [f"{np.average(p[k], weights=w[k]):.2f}/{np.average(y[k], weights=w[k]):.2f} ({k.sum()})" for lo, hi in BUCKETS for k in [m & (w > 0) & (p >= lo) & (p < hi)] if k.any()]
    print(f"  {name:20}{'  '.join(cells)}; log loss {loss(p[m], y[m], w[m]):.3f}")


def told_from(who, p, y, w, m):
    print(f"  {who}:", "; ".join(f"from {t}: {w[k].sum():.0f} told, {(w * y)[k].sum():.0f} to reuse" for t in (.25, .3, .4, .5, .6) for k in [m & (p >= t)]), f"of {(w * y)[m].sum():.0f}")


def fit(a):
    told, y, w, X, now = sample(a)
    # All count alike to learn: a few pairs that stand for many would decide alone.
    even = np.ones(len(y))
    signs = [SIGNS.get(n, 0) for n in names()]
    folds, by = (np.array(x) for x in zip(*((fold(r["repo"]), r["by"]) for r in told)))
    more = easier(folds, X, y, even, signs, ~now)
    print(f"the older votes were easier by {more:.2f}")
    ways = {"announced by the version asked": np.array([r["best"]["told"] for r in told]), "learnt": left_out(folds, X, lambda m, x: Learnt(X[m], y[m], even[m], signs, more * ~now[m]).predict(x))}
    for title, p in ways.items():
        print(f"\n== {title}: announced/right (answers)")
        line("check", p, y, w, now)
        told_from("check", p, y, w, now)
        line("older votes", p, y, w, ~now)
    if a.out:
        save(a.out, Learnt(X, y, even, signs, more * ~now), X, names())


def save(out, model, X, called):
    from train_pair import packed

    gain = sorted(zip(model.trees.feature_importance("gain"), called), reverse=True)
    print("\n", ", ".join(f"{n} {g / sum(x for x, _ in gain):.0%}" for g, n in gain[:12]))
    # What is said before any tree is a tree of one leaf.
    out.write_bytes(packed(model.trees, len(called)) + struct.pack("<Hf", 0, model.start))
    # For the test that Rust reads it the same.
    some = X[::len(X) // 12][:12]
    out.with_suffix(".test.json").write_text(json.dumps([[[float(v) for v in x], float(p)] for x, p in zip(some, model.predict(some))]).replace("]], [[", "]],\n[[") + "\n")


def asked(a):
    pairs = {r["key"]: r for r in sample(a)[0]}
    a.out.write_text("".join(json.dumps({n: r[n] for n in ("key", "lang", "repo", "path", "code")}) + "\n" for r in pairs.values()))
    print(len(pairs), "asked")


# Of the functions asked about: those the project already has in other words, and, of the others, drafts of an open
# model whose original was taken out. The rest are functions real commits added.
SHARE, GONE = 0.10, 0.20
# After the numbers of the pair: the chance of `rewrite.model`, then what the search says of it.
PLACE = ("again", "close", "margin", "before")


def place(found, at):
    """What sets one candidate apart from the others, as `Reader::compare` counts it."""
    own, rest = found[at]["close"], [c["close"] for i, c in enumerate(found) if i != at]
    return [found[at]["again"], own, own - max(rest, default=0.0), sum(x > own for x in rest)]


def rewrites(files):
    """The first answer for each rewrite, its original there then taken out: numbers, right or not, set, gone, fold.
    `again` comes from a model that did not see the repository."""
    import lightgbm as lgb
    import train_rewrite as rewrite

    questions = []
    for line in (json.loads(x) for f in files for x in f.open()):
        for gone in (False, True) if "set" in line else ():
            found, X = rewrite.rows(line, gone, True)
            if found:
                own = line["set"] if line["set"] in rewrite.LEARNT else "names of their own"
                questions.append((own, gone, fold(line["repo"].split("/")[-1]), found, X))
    out = []
    for f in range(FOLDS):
        others = [q for q in questions if q[2] != f and q[0] in rewrite.LEARNT]
        right = np.array([c["right"] for q in others for c in q[3]], int)
        model = lgb.train(rewrite.PARAMS | {"num_threads": 2}, lgb.Dataset(np.concatenate([q[4] for q in others]), right), 260)
        for own, gone, _, found, X in (q for q in questions if q[2] == f):
            for c, again in zip(found, model.predict(X)):
                c["again"] = again
            sure = lambda c: max(c["pair"], c["again"])
            first = min(range(len(found)), key=lambda i: (-sure(found[i]) if sure(found[i]) >= .5 else 0, -found[i]["close"]))
            out.append((np.r_[X[first][:rewrite.PAIR], place(found, first)], found[first]["right"], own, gone, f))
    X, y, own, gone, folds = (np.array(x) for x in zip(*out))
    return X.astype(np.float32), y.astype(float), own, gone, folds


def mix(a):
    told, y, w, X, now = sample(a)
    signs = [SIGNS.get(n, 0) for n in names()] + [1, 1, 1, -1]
    # The same questions, all candidates kept.
    answers = {r["key"]: r["found"] for r in map(json.loads, a.found.open())}
    at = []
    for r in told:
        found = [c for c in answers.get(r["key"], ()) if c["path"] != r["path"] or c["lines"][0] > r["lines"][1] or r["lines"][0] > c["lines"][1]]
        # Of two that say the same, `find` lists one.
        same = [i for i, c in enumerate(found) if (c["path"], c["lines"][0]) == (r["best"]["path"], r["best"]["lines"][0])]
        same = same or [i for i, c in enumerate(found) if (c["code"] or "").split() == r["best"]["code"].split()]
        at.append(place(found, same[0]) if same and found[same[0]]["again"] is not None else None)
    kept = np.array([x is not None for x in at])
    print(f"{kept.sum()} of {len(kept)} judged answers are among those of `find`")
    by, folds = (np.array(x)[kept] for x in zip(*((r["by"], fold(r["repo"])) for r in told)))
    X, y, w = np.hstack([X[kept], np.array([x for x in at if x])]).astype(np.float32), y[kept], w[kept]
    now = now[kept]
    U, right, own, gone, others = rewrites(a.rewrites)

    # What each question weighs: `find` and `check` as much, each with its rewrites.
    real = sum((by == who) / (by == who).sum() for who in ("check", "find")) / 2 * (1 - a.share) * (1 - GONE)
    learnt = [s for s in sorted(set(own)) if s != "names of their own"]
    drafts = sum((own == s) * (gone == g) * much / ((own == s) & (gone == g)).sum() for s in learnt for g, much in ((False, a.share), (True, (1 - a.share) * GONE))) / len(learnt)
    A, b, c, f = np.vstack([X, U]), np.r_[y, right], np.r_[real, drafts], np.r_[folds, others]

    rounds = 150
    more = easier(folds, X, y, w, signs, ~now, rounds)
    print(f"the older votes were easier by {more:.2f}")
    older = more * np.r_[~now, np.zeros(len(right), bool)]

    def fitted(m):
        m = m & (c > 0)
        return Learnt(A[m], b[m], c[m], signs, older[m], rounds)

    p = left_out(f, A, lambda m, x: fitted(m).predict(x))
    kinds, whole = np.r_[np.where((by == "check") & ~now, "older votes", by), own], np.r_[w, np.ones(len(right))]
    print("\n== learnt: announced/right (answers)")
    for kind in ("check", "find", "older votes", *learnt, "names of their own"):
        line(kind, p, b, whole, kinds == kind)
    line("mixture", p, b, c, c > 0)
    told_from("check", p, b, whole, kinds == "check")
    without = np.r_[np.zeros(len(y), bool), gone]
    for kind in (*learnt, "names of their own"):
        there, out = (kinds == kind) & ~without, (kinds == kind) & without
        print(f"  {kind}: original first {b[there].mean():.0%};", "; ".join(f"from {t}: original first and told {np.mean((p[there] >= t) & (b[there] == 1)):.0%}, taken out and another told {np.mean(p[out] >= t):.1%}" for t in (.25, .4, .5)))
    if a.out:
        save(a.out, fitted(np.ones(len(b), bool)), A[:len(y)], (*names(), *PLACE))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("what", choices=["draw", "asked", "fit", "mix"])
    p.add_argument("told", type=Path)
    p.add_argument("--votes", type=Path, nargs="*", default=[])
    p.add_argument("--printed", type=Path, nargs="*", default=[])
    p.add_argument("--most", type=int, default=300)
    p.add_argument("--found", type=Path)
    p.add_argument("--rewrites", type=Path, nargs="+")
    p.add_argument("--share", type=float, default=SHARE)
    p.add_argument("--out", type=Path)
    a = p.parse_args()
    {"draw": draw, "asked": asked, "fit": fit, "mix": mix}[a.what](a)
