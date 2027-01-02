#!/usr/bin/env python3
"""How often is an answer of sci-rules worth acting on? One small model for every kind and language.

    train_rules.py <folder> <name...> [--least 0.8] [--out rules.model]

Not shipped: on 250 answers of 98 other repositories, the order it learnt did not follow what two
other readers said (correlation 0.02).

<folder> holds what `examples/rules --json` said (asked-<name>/, one file for each repository, each
answer with its numbers and the `weight` it stands for), the keys written by `useful.py draw`
(key-<name>.jsonl) and the answers of the judges (jury/answers/<name>-*). An answer is good for the
share of the judges who said useful. Everything printed comes from models that never saw the
repository. The threshold is chosen by a rule fixed beforehand: the lowest chance from which --least
of at least 40 answers are useful; if there is none, the lowest one whose share is at most a point under
the best share of 200 answers or more: past it, fewer answers are told and they are no better.
Only the answers of --judge teach; those of --measure are only compared with what comes out.
"""
import argparse
import collections
import json
import sys
from pathlib import Path

import lightgbm as lgb
import numpy as np

sys.path.insert(0, str(Path(__file__).parents[1] / "v4"))
from train_pair import packed  # noqa: E402

FOLDS = 10
PARAMS = dict(objective="cross_entropy", num_leaves=6, min_data_in_leaf=20, learning_rate=0.03, feature_fraction=0.4, bagging_fraction=0.8,
              bagging_freq=1, lambda_l2=10, verbose=-1, num_threads=1, seed=5, deterministic=True)


def load(folder, names, judges, skip=()):
    """The answers, each with its readings: who read it, in which file, and whether it said useful."""
    rows = []
    for name in names:
        key = {k["id"]: k for k in map(json.loads, (folder / f"key-{name}.jsonl").open())}
        read = collections.defaultdict(list)
        for path in sorted(p for f in ("answers", "again") for p in (folder / "jury" / f).glob(f"{name}-*-*.txt")):
            sheet, judge = path.stem.rsplit("-", 1)
            if judge not in judges or f"{path.parent.name}/{sheet}" in skip:
                continue
            for line in path.open():
                mark, _, said = line.partition(":")
                if mark.strip() in key and said.strip() in ("useful", "minor", "wrong"):
                    read[mark.strip()].append((f"{path.parent.name}/{path.stem}", said.strip() == "useful"))
        for mark, own in sorted(read.items()):
            k = key[mark]
            item = json.loads((folder / f"asked-{name}" / f"{k['repo']}.json").read_text())["data"][k["rank"] - 1]
            rows.append(dict(item, repo=k["repo"], own=own, good=np.mean([v for _, v in own])))
    return rows


def levels(rows):
    """How much more readily than the others each sheet was called useful, in log odds. The answers
    were shuffled before they were cut in sheets, so a sheet that differs had a reader of another
    severity; as if twenty answers of the mean were added, for the part that is chance."""
    odds = lambda p: np.log(p / (1 - p))
    sheets = collections.defaultdict(list)
    for r in rows:
        for sheet, v in r["own"]:
            sheets[sheet].append(v)
    mean = np.mean([v for s in sheets.values() for v in s])
    return {s: odds((sum(v) + 20 * mean) / (len(v) + 20)) - odds(mean) for s, v in sheets.items()}


def told(name, chance, good, weight, mark):
    if mark.any():
        print(f"  {name:24} {mark.sum():4} said {np.average(chance[mark], weights=weight[mark]):4.0%} useful {np.average(good[mark], weights=weight[mark]):4.0%}  unweighted {good[mark].mean():4.0%}")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("folder", type=Path)
    p.add_argument("name", nargs="+")
    p.add_argument("--least", type=float, default=0.8)
    p.add_argument("--judge", nargs="+", required=True, help="open-weight models only")
    p.add_argument("--measure", nargs="*", default=[])
    p.add_argument("--rounds", type=int, default=250)
    p.add_argument("--skip", nargs="*", default=[], help="files whose reader was not in the same mood as for the others")
    p.add_argument("--without", nargs="*", default=[])
    p.add_argument("--out", type=Path)
    args = p.parse_args()
    rows = load(args.folder, args.name, args.judge, args.skip)
    names = json.loads(next((args.folder / "now").glob("*.json")).read_text())["names"]
    X = np.array([r["numbers"] for r in rows], np.float32) * np.array([n not in args.without for n in names], np.float32)
    y = np.array([r["good"] for r in rows])
    level = levels(rows)
    # One line for each reading: an answer read twice weighs as much as one read once.
    at = np.array([i for i, r in enumerate(rows) for _ in r["own"]])
    said = np.array([v for r in rows for _, v in r["own"]], float)
    start = np.array([level[s] for r in rows for s, _ in r["own"]])
    part_of = np.array([1 / len(r["own"]) for r in rows for _ in r["own"]])
    old = np.array([r["chance"] for r in rows])
    kind = np.array([r["what"] for r in rows])
    repo = np.array([r["repo"] for r in rows])
    # What it stands for, without letting one answer speak for a hundred.
    whole = np.array([r["weight"] for r in rows])
    weight = whole**0.5
    repos = sorted(set(repo))
    fold = np.array([repos.index(r) % FOLDS for r in repo])
    print(len(rows), "answers,", len(repos), "repositories, useful", f"{y.mean():.0%}")
    twice = np.array([len(r["own"]) == 2 for r in rows])
    if twice.any():
        print(twice.sum(), "read twice, the two readings agree on", f"{np.mean(y[twice] != 0.5):.0%}")
    print("level of each sheet:", ", ".join(f"{s} {v:+.2f}" for s, v in level.items()))

    def learn(seen, rounds, **more):
        r = seen[at]
        return lgb.train(PARAMS | more, lgb.Dataset(X[at[r]], said[r], weight=(weight[at] * part_of)[r], init_score=start[r], feature_name=names), rounds)

    def held_out(rounds, every=None):
        """What a model says of the repositories it has not seen; in `every`, of all their answers."""
        out = np.zeros(len(y))
        for f in range(FOLDS):
            model = learn(fold != f, rounds)
            out[fold == f] = model.predict(X[fold == f])
            for r in repos[f::FOLDS] if every is not None else ():
                found = json.loads((args.folder / "now" / f"{r}.json").read_text())["data"]
                every.append(model.predict(np.array([x["numbers"] for x in found], np.float32)))
        return out

    def loss(c):
        c = np.clip(c, 1e-3, 1 - 1e-3)
        return -np.average(y * np.log(c) + (1 - y) * np.log(1 - c), weights=weight)

    print("log loss, repository never seen: by hand", round(loss(old), 3), "constant", round(loss(np.full(len(y), np.average(y, weights=weight))), 3),
          "model", {n: round(float(loss(held_out(n))), 3) for n in (100, 200, 400)})
    every = []
    mine = held_out(args.rounds, every)
    every = np.concatenate(every)
    print("more repositories to learn from: share useful in the first tenth, fifth, third")
    for part in (0.25, 0.5, 0.75, 1.0):
        out = []
        for seed in range(3):
            rng, chance = np.random.default_rng(seed), np.zeros(len(y))
            for f in range(FOLDS):
                left = [r for i, r in enumerate(repos) if i % FOLDS != f]
                seen = np.isin(repo, rng.choice(left, int(len(left) * part), replace=False))
                chance[fold == f] = learn(seen, args.rounds, min_data_in_leaf=max(5, int(20 * part))).predict(X[fold == f])
            first = np.argsort(-chance)
            out.append([y[first[: int(len(y) * s)]].mean() for s in (0.1, 0.2, 0.33)] + [loss(chance)])
        print(f"  {part:.0%}: " + ", ".join(f"{v:.0%}" for v in np.mean(out, 0)[:3]) + f"; log loss {np.mean(out, 0)[3]:.3f}")
    print("by chance told")
    for low in np.arange(0, 1, 0.1):
        told(f"{low:.1f} to {low + 0.1:.1f}", mine, y, whole, (mine >= low) & (mine < low + 0.1))
    order = np.argsort(-mine)
    for share in (0.1, 0.2, 0.3, 0.4, 0.5):
        top = order[: int(len(order) * share)]
        print(f"  first {share:.0%}: useful {y[top].mean():.0%} (by hand {y[np.argsort(-old)[: len(top)]].mean():.0%}), from {mine[top].min():.2f}")
    def share(mark, of=y):
        return of[mark].mean() if mark.any() else float("nan")

    others = {j: {(r["repo"], json.dumps(r["places"])): r["good"] for r in load(args.folder, args.name, [j])} for j in args.measure}
    other = {j: np.array([v.get((r["repo"], json.dumps(r["places"])), np.nan) for r in rows]) for j, v in others.items()}
    print("curve: from, answers a repository (all of them, read or not), useful" + "".join(f", for {j}" for j in other) + ", share of the useful ones by the chances told | the same number by hand")
    for t in np.arange(0.4, 0.86, 0.03):
        m, h = mine >= t, np.zeros(len(y), bool)
        h[np.argsort(-old)[: m.sum()]] = True
        if m.any():
            seen = "".join(f" {share(m & ~np.isnan(o), o):4.0%}" for o in other.values())
            print(f"  {t:.2f} {(every >= t).sum() / len(repos):5.1f} {share(m):4.0%}{seen} of {m.sum():4}; {every[every >= t].sum() / every.sum():4.0%} | {share(h):4.0%}")
    good = [t for t in np.arange(0.3, 0.95, 0.01) if (mine >= t).sum() >= 40 and share(mine >= t) >= args.least]
    many = {t: share(mine >= t) for t in np.arange(0.3, 0.95, 0.01) if (mine >= t).sum() >= 200}
    first = good[0] if good else min(t for t, v in many.items() if v >= max(many.values()) - 0.01)
    shown = mine >= first
    print(f"threshold {first:.2f} ({'useful enough' if good else 'no better past it'}): {shown.sum()} told, useful {share(shown):.0%}")
    for k, _ in collections.Counter(kind).most_common():
        told(k, mine, y, whole, shown & (kind == k))
    print("by kind, all")
    for k, _ in collections.Counter(kind).most_common():
        told(k, mine, y, whole, kind == k)
    model = learn(np.ones(len(y), bool), args.rounds)
    gain = sorted(zip(model.feature_importance("gain"), names), reverse=True)
    print(", ".join(f"{n} {g / sum(x for x, _ in gain):.0%}" for g, n in gain[:24]))
    if args.out:
        args.out.write_bytes(packed(model, len(names)))
        picked = [i for i in order[:: max(1, len(order) // 12)]]
        rows_ = [[[float(v) for v in X[i]], float(model.predict(X[i : i + 1])[0])] for i in picked]
        args.out.with_suffix(".test.json").write_text(json.dumps(rows_))


if __name__ == "__main__":
    main()
