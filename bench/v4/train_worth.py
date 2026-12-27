"""One model for functions and blocks in ten languages: is this family worth merging?

    python bench/v4/train_worth.py --sample sample.jsonl --votes votes.jsonl [--out worth.model]
                                   [--all all.jsonl --told told.jsonl]

`sample.jsonl` comes from `families sample` (crates/sci-engine/examples), read by the jury with
`jury.py --ask places`. A family is positive when every voter would merge it: the question tells
who hesitates to take the less favourable answer, and so does the jury as a whole. Scores come
from models that never saw the repository. With `--all`, the candidates of other repositories
(`families all`) are put in the order of the report, without building the program again.
"""

import argparse
import collections
import json
import re
from pathlib import Path

import lightgbm as lgb
import numpy as np

from jury import key
from train_pair import FOLDS, PARAMS, ROUNDS, held_out, packed, table
from worth import rows, votes

PARAMS.update(num_threads=1)  # the machine is shared


def place(row):
    return row["repo"], row["kind"], json.dumps(row["members"][:2])


def load(args):
    said, kept = votes(args.votes), []
    # The numbers of today for families read before.
    today = {place(row): row["features"] for row in rows(args.features)} if args.features else None
    for row in {key(r): r for path in args.sample for r in rows(path)}.values():
        own = said.get(key(row), {})
        if today is not None:
            row["features"] = today.get(place(row))
        if len(own) >= args.least_votes and row["features"]:
            kept.append((row, own))
    return kept


def told(families, chances):
    """The report, as `Engine::copies` makes it: by code to remove, nothing said twice."""
    saved = [f["statements"] * (f["count"] - 1) for f in families]
    places, out = collections.defaultdict(list), []
    for i in sorted(range(len(families)), key=lambda i: -saved[i] * chances[i]):
        near = [
            {(n, *of) for n, of in places[path] if 2 * (min(of[1], last) + 1 - max(of[0], first)) > last - first}
            for path, first, last in families[i]["members"]
        ]
        same = set.intersection(*({n for n, *_ in e} for e in near))
        if any(len({of for e in near for of in e if of[0] == n}) > 1 for n in same):
            continue
        for path, first, last in families[i]["members"]:
            places[path].append((i, (first, last)))
        out.append(dict({k: families[i][k] for k in ("repo", "lang", "kind", "rank", "members")}, saved=saved[i], chance=float(chances[i])))
    return out


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--sample", type=Path, action="append", required=True)
    p.add_argument("--votes", type=Path, action="append", required=True)
    p.add_argument("--features", type=Path, help="`families all` of the same repositories, when what is measured changed")
    p.add_argument("--least-votes", type=int, default=2)
    p.add_argument("--without", nargs="*", default=[], help="numbers left out, to know what they bring")
    p.add_argument("--rounds", type=int, default=ROUNDS)
    p.add_argument("--out", type=Path)
    p.add_argument("--all", type=Path)
    p.add_argument("--told", type=Path)
    args = p.parse_args()
    source = (Path(__file__).parents[2] / "crates/sci-dup/src/worth.rs").read_text()
    names = re.findall(r'"(\w+)"', source[source.index("pub const NAMES"):source.index("];")])
    kept = load(args)
    X = np.array([row["features"] for row, _ in kept], dtype=np.float32)
    used = np.array([n not in args.without for n in names], np.float32)
    X = X * used
    y = np.array([all(v == "merge" for v in own.values()) for _, own in kept]).astype(int)
    lang = np.array([row["lang"] for row, _ in kept])
    kind = np.array([row["kind"] for row, _ in kept])
    repos = sorted({row["repo"] for row, _ in kept})
    fold = np.array([repos.index(row["repo"]) % FOLDS for row, _ in kept])
    print(len(kept), "families,", len(repos), "repositories; votes", collections.Counter(tuple(sorted(own.values())) for _, own in kept).most_common(8))
    table("statements saved alone", y, X[:, names.index("saved_statements")], kind)
    mine = held_out(X, y, fold)
    table("model, repository never seen", y, mine, kind)
    table("the same, by language", y, mine, lang)
    print("\nsaid -> true (repository never seen)")
    for low in np.arange(0, 1, 0.1):
        m = (mine >= low) & (mine < low + 0.1)
        if m.sum():
            print(f"  {low:.1f}-{low + 0.1:.1f}: {m.sum():5} families, said {mine[m].mean():.2f}, true {y[m].mean():.2f}")
    model = lgb.train(PARAMS, lgb.Dataset(X, y, feature_name=names), args.rounds)
    gain = sorted(zip(model.feature_importance("gain"), names), reverse=True)
    print("\n", ", ".join(f"{n} {g / sum(x for x, _ in gain):.0%}" for g, n in gain[:24]))
    if args.out:
        args.out.write_bytes(packed(model, len(names)))
    if args.all:
        groups = collections.defaultdict(list)
        for row in rows(args.all):
            groups[row["repo"]].append(row)
        with args.told.open("w") as out:
            for families in groups.values():
                chances = model.predict(np.array([f["features"] for f in families], dtype=np.float32) * used)
                for f in told(families, chances):
                    out.write(json.dumps(f) + "\n")


if __name__ == "__main__":
    main()
