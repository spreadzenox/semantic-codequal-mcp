"""Hand review of the probable duplicates sci reports on real repositories.

`collect` asks `find_duplicates` for its probable duplicates at each depth and
keeps every reported pair with the text of both functions. `show` prints the
pairs that have no label yet. `score` reads the labels in `review_labels.json`
and gives the share of reported pairs a reviewer would act on, per depth and
per scope (production, test).

    python bench/depth_eval/review.py collect --sci <sci> --models <dir> \
        --repos-dir ~/.cache/sci_oss_repos --out review_pairs.json [--vectors <dir>]
    python bench/depth_eval/review.py show --pairs review_pairs.json [--sample 40]
    python bench/depth_eval/review.py score --pairs review_pairs.json

A label is `dup` (the two functions repeat the same logic and one could call the
other, or both a shared helper), `near` (same pattern, merging them is a matter
of taste: parametrised tests, sibling methods) or `no` (they only look alike).
The labels were set by reading the code, by the author of the benchmark: this is
a reading aid, not the audit.
"""

from __future__ import annotations

import argparse
import json
import os
import random
import shutil
from pathlib import Path

from run import clone, index, ml, sci

HERE = Path(__file__).resolve().parent
LABELS = HERE / "review_labels.json"
REPOS = ("sqlglot", "rich", "peewee")
SEED = 20261222
# Same threshold as the engine (`SHARED_VOCABULARY` in sci-core).
SHARED_VOCABULARY = 0.8


def key(repo, pair):
    sides = sorted(f"{side['path']}:{side['start_line']}" for side in (pair["left"], pair["right"]))
    return f"{repo}|{sides[0]}|{sides[1]}"


def text(root, place):
    data = (root / place["path"]).read_bytes()[place["start_byte"] : place["end_byte"]]
    return data.decode("utf-8", "replace")


def collect(args):
    work = args.work or args.out.parent / (args.out.stem + ".work")
    work.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, SCI_MODEL_DIR=str(args.models))
    env.pop("SCI_EMBEDDINGS", None)
    env.pop("SCI_DEPTH", None)
    report = {"depths": {}}
    for depth in args.depths:
        for repo in args.repos:
            root = work / f"{repo}-review-depth{depth}"
            clone(args.repos_dir / repo, root, 10000)
            saved = sorted((args.vectors / repo).glob("vectors-*.bin")) if args.vectors and depth == 2 else []
            for vectors in saved:
                (root / ".git" / "sci-v1").mkdir(exist_ok=True)
                shutil.copy(vectors, root / ".git" / "sci-v1" / vectors.name)
            indexed = index(args.sci, root, env, depth)
            indexed["seeded"] = bool(saved)
            if args.vectors and depth == 2 and not saved:
                (args.vectors / repo).mkdir(parents=True, exist_ok=True)
                for vectors in (root / ".git" / "sci-v1").glob("vectors-*.bin"):
                    shutil.copy(vectors, args.vectors / repo / vectors.name)
            found, wall = sci(
                args.sci, root, "find-duplicates", {"repo": "app", "limit": 100, "depth": depth, "timeout_ms": 600000}, env
            )
            pairs = ml(found).get("probable_duplicates") or []
            for pair in pairs:
                pair["key"] = key(repo, pair)
                pair["texts"] = [text(root, pair["left"]), text(root, pair["right"])]
            report["depths"].setdefault(str(depth), {})[repo] = {
                "index": indexed,
                "seconds": wall / 1000.0,
                "summary": ml(found).get("probable_duplicates_summary"),
                "pairs": pairs,
            }
            print(depth, repo, json.dumps(ml(found).get("probable_duplicates_summary")), flush=True)
            args.out.write_text(json.dumps(report, indent=1, sort_keys=True) + "\n")
            shutil.rmtree(root, ignore_errors=True)


def pairs_of(report):
    for depth, repos in sorted(report["depths"].items()):
        for repo, run in sorted(repos.items()):
            for position, pair in enumerate(run["pairs"]):
                yield depth, repo, position, pair


def labels():
    return json.loads(LABELS.read_text()) if LABELS.exists() else {}


def sample(report, size):
    """The pairs to label: a fixed random draw per depth, repository and scope."""
    chosen = {}
    for depth, repos in sorted(report["depths"].items()):
        for repo, run in sorted(repos.items()):
            for scope in ("production", "test"):
                mine = [pair for pair in run["pairs"] if pair.get("scope", "production") == scope]
                random.Random(f"{SEED}{depth}{repo}{scope}").shuffle(mine)
                for pair in mine[:size]:
                    chosen.setdefault(pair["key"], pair)
    return chosen


def show(args):
    report = json.loads(args.pairs.read_text())
    done = labels()
    left = [pair for name, pair in sample(report, args.sample).items() if name not in done]
    for pair in left[args.skip : args.skip + args.count]:
        print(f"=== {pair['key']}")
        print(
            f"    p={pair['p_duplicate']:.3f} decided={pair['decided']} scope={pair.get('scope')} "
            f"operations={pair.get('operations')} symbols={pair.get('symbol_agreement')} cosine={pair.get('cosine')}"
        )
        for side in pair["texts"]:
            rows = side.splitlines()
            print("\n".join(row[:160] for row in rows[: args.lines]))
            if len(rows) > args.lines:
                print(f"    ... {len(rows) - args.lines} more lines")
            print("  ----")
    print(f"{len(left)} pairs of the sample have no label")


def score(args):
    report = json.loads(args.pairs.read_text())
    done = labels()
    chosen = sample(report, args.sample)
    table = {}
    for depth, repos in sorted(report["depths"].items()):
        for repo, run in sorted(repos.items()):
            for pair in run["pairs"]:
                if pair["key"] not in chosen or pair["key"] not in done:
                    continue
                scope = pair.get("scope", "production")
                names = [f"depth {depth} {scope}", f"depth {depth} {scope} {repo}"]
                if scope == "production":
                    # The engine lists first the pairs whose functions name the same things.
                    shared = (pair.get("symbol_agreement") or 0.0) >= SHARED_VOCABULARY
                    names.append(f"depth {depth} production {'shared' if shared else 'other'} vocabulary")
                for name in names:
                    cell = table.setdefault(name, {"dup": 0, "near": 0, "no": 0})
                    cell[done[pair["key"]]["label"]] += 1
    for cell in table.values():
        total = sum(cell.values())
        cell["n"] = total
        cell["dup_share"] = round(cell["dup"] / total, 3)
        cell["dup_or_near_share"] = round((cell["dup"] + cell["near"]) / total, 3)
    missing = [name for name in chosen if name not in done]
    result = {"sample_per_cell": args.sample, "unlabelled": len(missing), "cells": table}
    print(json.dumps(result, indent=1, sort_keys=True))
    if args.out:
        args.out.write_text(json.dumps(result, indent=1, sort_keys=True) + "\n")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    one = commands.add_parser("collect")
    one.add_argument("--sci", required=True, type=Path)
    one.add_argument("--models", required=True, type=Path)
    one.add_argument("--repos-dir", required=True, type=Path)
    one.add_argument("--out", required=True, type=Path)
    one.add_argument("--work", type=Path)
    one.add_argument("--vectors", type=Path)
    one.add_argument("--repos", nargs="*", default=list(REPOS))
    one.add_argument("--depths", nargs="*", type=int, default=[1, 2])
    one.set_defaults(run=collect)
    two = commands.add_parser("show")
    two.add_argument("--pairs", required=True, type=Path)
    two.add_argument("--sample", type=int, default=10)
    two.add_argument("--skip", type=int, default=0)
    two.add_argument("--count", type=int, default=12)
    two.add_argument("--lines", type=int, default=16)
    two.set_defaults(run=show)
    three = commands.add_parser("score")
    three.add_argument("--pairs", required=True, type=Path)
    three.add_argument("--sample", type=int, default=10)
    three.add_argument("--out", type=Path)
    three.set_defaults(run=score)
    args = parser.parse_args(argv)
    args.run(args)


if __name__ == "__main__":
    main()
