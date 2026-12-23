"""Blind re-implementations: does `find_existing_implementation` find the original?

`select` picks documented module-level helpers of the benchmark repositories. `generate`
asks a model to write each of them again from its docstring and parameters only: the
model runs in an empty directory, never sees the repository, and chooses its own function
name. `measure` then asks `sci`, at each depth, for an existing implementation of each
re-implementation and records the rank of the original.

    python bench/depth_eval/blind.py select --repos-dir ~/.cache/sci_oss_repos
    python bench/depth_eval/blind.py generate --model <provider/model>
    python bench/depth_eval/blind.py measure --sci <sci> --models <dir> \
        --repos-dir ~/.cache/sci_oss_repos --out blind_report.json

The re-implementations are not executed: a draft that misreads its docstring still
counts. `blind_tasks.json` and `blind_drafts.json` are committed so the measure can be
repeated without a model.
"""

from __future__ import annotations

import argparse
import ast
import json
import os
import random
import re
import shutil
import subprocess
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
TASKS = HERE / "blind_tasks.json"
DRAFTS = HERE / "blind_drafts.json"
REPOS = ("sqlglot", "rich", "peewee")
SKIP = (
    "test",
    "tests",
    "docs",
    "examples",
    "benchmarks",
    "bench",
    "tools",
    "scripts",
    ".github",
    "pdoc",
    "setup.py",
    "conftest.py",
)
PER_REPO = 25
PER_FILE = 2
SEED = 20261221


def candidates(root):
    files = subprocess.run(
        ["git", "-C", str(root), "ls-files", "*.py"], check=True, capture_output=True, text=True
    ).stdout.splitlines()
    for name in sorted(files):
        if any(part in SKIP for part in Path(name).parts):
            continue
        try:
            source = (root / name).read_text()
            tree = ast.parse(source)
        except (OSError, SyntaxError, UnicodeDecodeError):
            continue
        for node in tree.body:
            if not isinstance(node, ast.FunctionDef) or node.decorator_list:
                continue
            doc = ast.get_docstring(node)
            lines = node.end_lineno - node.lineno + 1
            body = [n for n in node.body if not (isinstance(n, ast.Expr) and isinstance(n.value, ast.Constant))]
            statements = sum(1 for n in ast.walk(ast.Module(body=body, type_ignores=[])) if isinstance(n, ast.stmt))
            if not doc or len(doc) < 40 or not 8 <= lines <= 60 or statements < 5:
                continue
            if node.name.startswith("__") or node.name in ("main", "setup"):
                continue
            arguments = ast.unparse(node.args)
            returns = ast.unparse(node.returns) if node.returns else None
            yield {
                "file": name,
                "name": node.name,
                "start_line": node.lineno,
                "end_line": node.end_lineno,
                "docstring": doc,
                "parameters": arguments,
                "returns": returns,
            }


def select(args):
    tasks = []
    for repo in args.repos:
        root = args.repos_dir / repo
        found = list(candidates(root))
        random.Random(f"{SEED}:{repo}").shuffle(found)
        per_file, kept = {}, []
        for item in found:
            if per_file.get(item["file"], 0) < PER_FILE and len(kept) < PER_REPO:
                per_file[item["file"]] = per_file.get(item["file"], 0) + 1
                kept.append(item)
        commit = subprocess.run(
            ["git", "-C", str(root), "rev-parse", "HEAD"], check=True, capture_output=True, text=True
        ).stdout.strip()
        for i, item in enumerate(sorted(kept, key=lambda x: (x["file"], x["start_line"]))):
            tasks.append({"task_id": f"{repo}_blind_{i + 1:02d}", "repo": repo, "commit": commit, **item})
        print(repo, "documented helpers", len(found), "kept", len(kept))
    TASKS.write_text(json.dumps(tasks, indent=1, sort_keys=True) + "\n")


def prompt(task):
    # The original name never reaches the model: a doctest that uses it is rewritten.
    doc = re.sub(rf"\b{re.escape(task['name'])}\b", "the_function", task["docstring"])
    returns = f"\nReturn annotation: {task['returns']}" if task["returns"] else ""
    return (
        "Reply with only one Python code block. Do not use any tool and do not read any file.\n"
        "Write one Python function that does what this description says. Choose your own function "
        "name (not `the_function`). Write no docstring and no comment. You may import from the "
        "standard library inside or above the function.\n\n"
        f"Description:\n{doc}\n\nParameters: ({task['parameters']}){returns}\n"
    )


def code_block(text):
    blocks = re.findall(r"```(?:python|py)?\n(.*?)```", text, flags=re.S)
    for block in blocks:
        try:
            tree = ast.parse(block)
        except SyntaxError:
            continue
        if any(isinstance(node, ast.FunctionDef) for node in tree.body):
            return block.strip() + "\n"
    return None


def write_again(task, args, empty):
    for _ in range(2):
        try:
            run = subprocess.run(
                [args.opencode, "run", "-m", args.model, "--archived", prompt(task)],
                cwd=empty,
                capture_output=True,
                text=True,
                timeout=240,
            )
        except subprocess.TimeoutExpired:
            continue
        code = code_block(run.stdout)
        if code:
            return code
    return None


def generate(args):
    from concurrent.futures import ThreadPoolExecutor

    tasks = json.loads(TASKS.read_text())
    drafts = json.loads(DRAFTS.read_text()) if DRAFTS.exists() else []
    done = {(d["task_id"], d["model"]) for d in drafts}
    todo = [task for task in tasks if (task["task_id"], args.model) not in done]
    empty = Path(tempfile.mkdtemp(prefix="sci-blind-"))
    try:
        with ThreadPoolExecutor(args.jobs) as pool:
            for task, code in zip(todo, pool.map(lambda t: write_again(t, args, empty), todo), strict=True):
                print(task["task_id"], "ok" if code else "no code", flush=True)
                if code:
                    # A draft that kept the original name would be found by its name alone.
                    leaked = bool(re.search(rf"\bdef {re.escape(task['name'])}\b", code))
                    drafts.append({"task_id": task["task_id"], "model": args.model, "code": code, "same_name": leaked})
                    DRAFTS.write_text(json.dumps(drafts, indent=1, sort_keys=True) + "\n")
    finally:
        shutil.rmtree(empty, ignore_errors=True)


def measure(args):
    from run import clone, index, sci

    tasks = {t["task_id"]: t for t in json.loads(TASKS.read_text())}
    drafts = [d for d in json.loads(DRAFTS.read_text()) if not d["same_name"]]
    work = args.work or args.out.parent / (args.out.stem + ".work")
    work.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, SCI_MODEL_DIR=str(args.models))
    env.pop("SCI_EMBEDDINGS", None)
    env.pop("SCI_DEPTH", None)
    report = {"drafts": len(drafts), "depths": {}}
    for depth in args.depths:
        rows = []
        for repo in args.repos:
            root = work / f"{repo}-blind-depth{depth}"
            if not (args.keep and root.exists()):
                clone(args.repos_dir / repo, root, args.fast_ms)
                # Vectors an earlier index of the same commit computed, when given.
                saved = sorted((args.vectors / repo).glob("vectors-*.bin")) if args.vectors and depth == 2 else []
                for vectors in saved:
                    (root / ".git" / "sci-v1").mkdir(exist_ok=True)
                    shutil.copy(vectors, root / ".git" / "sci-v1" / vectors.name)
            print(depth, repo, "index", json.dumps(index(args.sci, root, env, depth))[:300], flush=True)
            for draft in drafts:
                task = tasks[draft["task_id"]]
                if task["repo"] != repo:
                    continue
                found, wall = sci(
                    args.sci,
                    root,
                    "find-existing-implementation",
                    {"repo": "app", "query": {"source": draft["code"], "language": "python"}, "limit": 10, "depth": depth},
                    env,
                )
                rank = None
                for position, candidate in enumerate(found.get("similar_candidates") or [], 1):
                    where = candidate.get("location") or {}
                    if where.get("path") == task["file"] and candidate.get("name") == task["name"]:
                        rank = position
                        break
                rows.append(
                    {
                        "task_id": draft["task_id"],
                        "model": draft["model"],
                        "rank": rank,
                        "ms": wall,
                        "verdict": found.get("verdict"),
                        "candidates": len(found.get("similar_candidates") or []),
                        # False when the call answered before its encoder was loaded.
                        "by_meaning": ((found.get("data") or {}).get("g3") or {}).get("available"),
                        "first": (found.get("similar_candidates") or [{}])[0].get("name"),
                        "first_score": (found.get("similar_candidates") or [{}])[0].get("score"),
                    }
                )
            if not args.keep:
                shutil.rmtree(root, ignore_errors=True)
        report["depths"][str(depth)] = {
            "rows": rows,
            "top_1_5_10": [sum(1 for r in rows if r["rank"] and r["rank"] <= k) for k in (1, 5, 10)],
            "n": len(rows),
            "ms_median": sorted(r["ms"] for r in rows)[len(rows) // 2] if rows else None,
        }
        print(depth, json.dumps({k: v for k, v in report["depths"][str(depth)].items() if k != "rows"}), flush=True)
        args.out.write_text(json.dumps(report, indent=1, sort_keys=True) + "\n")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="step", required=True)
    step = sub.add_parser("select")
    step.add_argument("--repos-dir", required=True, type=Path)
    step.add_argument("--repos", nargs="*", default=list(REPOS))
    step = sub.add_parser("generate")
    step.add_argument("--model", required=True)
    step.add_argument("--opencode", default="opencode")
    step.add_argument("--jobs", type=int, default=4)
    step = sub.add_parser("measure")
    step.add_argument("--sci", required=True, type=Path)
    step.add_argument("--models", required=True, type=Path)
    step.add_argument("--repos-dir", required=True, type=Path)
    step.add_argument("--out", required=True, type=Path)
    step.add_argument("--work", type=Path)
    step.add_argument("--repos", nargs="*", default=list(REPOS))
    step.add_argument("--depths", nargs="*", type=int, default=[0, 1, 2])
    step.add_argument("--fast-ms", type=int, default=10000)
    step.add_argument("--keep", action="store_true")
    step.add_argument("--vectors", type=Path, help="per-repository encoder vectors of an earlier index")
    args = parser.parse_args(argv)
    {"select": select, "generate": generate, "measure": measure}[args.step](args)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
