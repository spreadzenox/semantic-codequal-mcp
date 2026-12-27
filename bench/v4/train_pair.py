"""One model for ten languages: is this pair of functions worth merging?

    python bench/v4/train_pair.py --pairs p.jsonl --features f.jsonl --votes v.jsonl [--out model.json]

Boosted trees on the numbers of `sci_engine::pair`. Scores come from models that never
saw the repository (or, second table, the language) they are scored on. A pair is
positive when most of its voters said `dup`.
"""

import argparse
import collections
import json
import struct
from pathlib import Path

import lightgbm as lgb
import numpy as np
from sklearn.metrics import average_precision_score, roc_auc_score

from jury import key

PARAMS = dict(objective="binary", learning_rate=0.04, num_leaves=12, min_data_in_leaf=25,
              feature_fraction=0.6, bagging_fraction=0.8, bagging_freq=1, lambda_l2=5.0, verbose=-1, seed=7,
              deterministic=True, num_threads=2)
ROUNDS = 220
FOLDS = 8


def load(args):
    votes = collections.defaultdict(dict)
    for path in args.votes:
        for line in path.open():
            vote = json.loads(line)
            votes[vote["key"]][vote["model"].split("/")[-1].removesuffix("-free")] = vote["vote"]
    rows, names = [], None
    for pairs, features in zip(args.pairs, args.features):
        lines = features.read_text().splitlines()
        names = json.loads(lines[0])["names"]
        for pair, line in zip(pairs.open(), lines[1:]):
            pair, x = json.loads(pair), json.loads(line)
            said = votes.get(key(pair), {})
            if x and len(said) >= args.least_votes:
                rows.append((pair, x, said))
    return names, rows


def precision_at(y, p, floor):
    """Largest share of the positives found while at least `floor` of the alerts are right."""
    order = np.argsort(-p, kind="stable")
    right = np.cumsum(y[order]) / np.arange(1, len(y) + 1)
    good = np.nonzero(right >= floor)[0]
    return (y[order][: good[-1] + 1].sum() / max(y.sum(), 1)) if len(good) else 0.0


def table(title, y, p, groups):
    print(f"\n{title}\n{'':12} pairs  dup   AP   AUC  found at 90 % right")
    for g in ["all", *sorted(set(groups))]:
        m = np.ones(len(y), bool) if g == "all" else groups == g
        if 0 < y[m].sum() < m.sum():
            print(f"{g:12} {m.sum():5} {int(y[m].sum()):4} {average_precision_score(y[m], p[m]):.3f} "
                  f"{roc_auc_score(y[m], p[m]):.3f} {precision_at(y[m], p[m], 0.9):.2f}")


def held_out(X, t, groups):
    out = np.zeros(len(t))
    for g in sorted(set(groups)):
        m = groups == g
        out[m] = lgb.train(PARAMS, lgb.Dataset(X[~m], t[~m]), ROUNDS).predict(X[m])
    return out


def packed(model, features, share=1.0):
    """The format read by crates/sci-engine/src/model.rs. `share`: what each leaf counts for."""
    out = struct.pack("<H", features)
    for tree in model.dump_model()["tree_info"]:
        nodes, leaves = [], []

        def walk(node):
            if "leaf_value" in node:
                leaves.append(node["leaf_value"] * share)
                return -len(leaves)
            at = len(nodes)
            nodes.append(None)
            left, right = walk(node["left_child"]), walk(node["right_child"])
            # Rounded down: `x <= threshold` stays true in single precision. `float`: numpy would compare in single precision too.
            threshold = np.float32(node["threshold"])
            if float(threshold) > node["threshold"]:
                threshold = np.nextafter(threshold, np.float32(-np.inf))
            nodes[at] = struct.pack("<Bfhh", node["split_feature"], threshold, left, right)
            return at

        walk(tree["tree_structure"])
        out += struct.pack("<H", len(nodes)) + b"".join(nodes) + struct.pack(f"<{len(leaves)}f", *leaves)
    return out


def main():
    p = argparse.ArgumentParser()
    for name in ("pairs", "features", "votes"):
        p.add_argument(f"--{name}", type=Path, action="append", required=True)
    p.add_argument("--least-votes", type=int, default=2)
    p.add_argument("--out", type=Path)
    args = p.parse_args()
    names, rows = load(args)
    X = np.array([r[1]["features"] for r in rows], dtype=np.float32)
    y = np.array([np.mean([v == "dup" for v in r[2].values()]) > 0.5 for r in rows]).astype(int)
    lang = np.array([r[0]["lang"] for r in rows])
    repos = sorted({r[0]["repo"] for r in rows})
    fold = np.array([repos.index(r[0]["repo"]) % FOLDS for r in rows])
    at = names.index
    ran = np.array([r[1].get("verdict", "").startswith("Equal") for r in rows])
    rule = np.where(ran, 3, 0) + np.where(X[:, at("renamed")] > 0, 2, 0) + X[:, at("grams")]
    table("grams alone", y, X[:, at("grams")], lang)
    table("rules: executed equal, then renamed, then grams", y, rule, lang)
    mine = held_out(X, y, fold)
    table("model, repository never seen", y, mine, lang)
    table("model, language never seen", y, held_out(X, y, lang), lang)
    # The sample is even over similarity; a repository is not. Each pair counts
    # for all those it was drawn from.
    w = np.array([r[0].get("weight", 1.0) for r in rows])
    print("\nsaid -> true (repository never seen), as sampled and as in a repository")
    for low in np.arange(0, 1, 0.1):
        m = (mine >= low) & (mine < low + 0.1)
        if m.sum():
            print(f"  {low:.1f}-{low + 0.1:.1f}: {m.sum():5} pairs, said {mine[m].mean():.2f}, true {y[m].mean():.2f}"
                  f"   {w[m].sum():8.0f} pairs, said {np.average(mine[m], weights=w[m]):.2f}, true {np.average(y[m], weights=w[m]):.2f}")
    model = lgb.train(PARAMS, lgb.Dataset(X, y, feature_name=names), ROUNDS)
    gain = sorted(zip(model.feature_importance("gain"), names), reverse=True)
    print("\n", ", ".join(f"{n} {g / sum(x for x, _ in gain):.0%}" for g, n in gain[:14]))
    if args.out:
        args.out.write_bytes(packed(model, len(names)))


if __name__ == "__main__":
    main()
