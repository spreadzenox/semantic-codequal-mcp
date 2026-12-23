#!/usr/bin/env python3
"""Replay one benchmark draft and print what the agent reads, for the documentation.

    python3 bench/depth_eval/example.py --sci <sci> --models <dir> --repos-dir <dir> \
        --task rich_reuse_02 --label naive --depth 1 [--vectors <dir>] [--full]

The draft is written into a fresh clone, the index is refreshed as an agent would
do after an edit, and the answers of `find_existing_implementation` and `check_diff`
are printed, shortened to the fields a reader needs unless `--full` is given.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import tempfile
from pathlib import Path

from run import clone, index, refresh, sci

HERE = Path(__file__).resolve().parent


def place(side):
    return {key: side[key] for key in ("path", "start_line", "end_line") if key in side}


def short(found, checked):
    learned = (checked.get("data") or {}).get("ml") or {}
    out = {
        "tool": "check_diff",
        "verdict": checked.get("verdict"),
        "reason": (checked.get("reason") or {}).get("message"),
        "recommendation": checked.get("recommendation"),
        "data": {
            "ml": {
                "depth": learned.get("depth"),
                "probable_duplicates": [
                    {
                        "names": pair.get("names"),
                        "left": place(pair.get("left") or {}),
                        "right": place(pair.get("right") or {}),
                        "p_duplicate": pair.get("p_duplicate"),
                        "is_duplicate": pair.get("is_duplicate"),
                        "evidence": pair.get("evidence"),
                        "proof_level": pair.get("proof_level"),
                    }
                    for pair in learned.get("probable_duplicates") or []
                ],
                "nearest_existing": [
                    {
                        "name": function.get("name"),
                        "nearest": [
                            {key: item.get(key) for key in ("name", "location", "cosine", "called", "p_duplicate")}
                            for item in (function.get("nearest") or [])[:2]
                        ],
                    }
                    for function in (learned.get("nearest_existing") or {}).get("functions") or []
                ],
            }
        },
    }
    candidates = [
        {key: item.get(key) for key in ("name", "path", "start_line", "end_line", "score", "cosine", "p_duplicate")}
        for item in (found.get("similar_candidates") or [])[:3]
    ]
    search = {"verdict": found.get("verdict"), "similar_candidates": candidates}
    return {"find_existing_implementation": search, "check_diff": out}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--sci", required=True, type=Path)
    parser.add_argument("--models", required=True, type=Path)
    parser.add_argument("--repos-dir", required=True, type=Path)
    parser.add_argument("--task", required=True)
    parser.add_argument("--label", default="naive")
    parser.add_argument("--depth", type=int, default=1)
    parser.add_argument("--vectors", type=Path, help="per-repository encoder vectors of an earlier index")
    parser.add_argument("--full", action="store_true")
    args = parser.parse_args()
    drafts = json.loads((HERE / "drafts.json").read_text())
    draft = next(item for item in drafts if item["task_id"] == args.task and item["label"] == args.label)
    env = dict(os.environ, SCI_MODEL_DIR=str(args.models))
    env.pop("SCI_EMBEDDINGS", None)
    env.pop("SCI_DEPTH", None)
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp) / draft["repo"]
        clone(args.repos_dir / draft["repo"], root, 10000)
        if args.vectors and args.depth == 2:
            for vectors in sorted((args.vectors / draft["repo"]).glob("vectors-*.bin")):
                (root / ".git" / "sci-v1").mkdir(exist_ok=True)
                shutil.copy(vectors, root / ".git" / "sci-v1" / vectors.name)
        index(args.sci, root, env, args.depth)
        target = root / draft["target_file"]
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(draft["code"])
        refresh(args.sci, root, env, args.depth)
        found, _ = sci(
            args.sci,
            root,
            "find-existing-implementation",
            {"repo": "app", "query": {"source": draft["code"], "language": "python"}, "limit": 10, "depth": args.depth},
            env,
        )
        checked, _ = sci(
            args.sci, root, "check-diff", {"repo": "app", "base": "HEAD", "head": "WORKTREE", "depth": args.depth}, env
        )
    answer = {"find_existing_implementation": found, "check_diff": checked} if args.full else short(found, checked)
    print(json.dumps(answer, indent=2))


if __name__ == "__main__":
    main()
