"""Task 1, first half: every tool and setting on every tree, once.

    python scan.py <tools> <trees> <raw> [--bare] [--jobs n] [--only tool] [--again]

Writes raw/<tool>/<run>/<set>__<language>__<repository>/{findings,cost}.json. What is there
is kept: the rivals do not change, so a new sci costs only its own runs. `--bare` is for a
container that is already cut from the network.
"""

import argparse
import json
import os
import queue
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import tools as T

HERE = Path(__file__).resolve().parent
CORES = queue.Queue()
LIMIT = 3000  # seconds for one tool on one repository


def run(args, script, tree, out, writable=False, keep=False):
    """`script(tools, tree, out)` in the cage; returns its cost."""
    if not keep:
        shutil.rmtree(out, ignore_errors=True)
    out.mkdir(parents=True, mode=0o755, exist_ok=True)
    (out / "cost.json").unlink(missing_ok=True)
    if args.bare:
        places = (str(args.tools), str(tree), str(out))
        cores = CORES.get()
        prefix = ["taskset", "-c", f"{cores}-{cores + args.pin - 1}"]
        # Vectors of `jscpd --semantic` are shared by the runs on one repository.
        env = dict(T.environment(places[0], places[2]), SHARED=f"/var/tmp/shared/{tree.parent.name}-{tree.name}")
    else:
        places = ("/mnt/tools", "/mnt/tree", "/mnt/out")
        prefix = [str(HERE / "cage.sh"), str(args.tools), str(tree), str(out)]
        env = {"RW": "1"} if writable else {}
        env["PATH"] = "/usr/bin:/bin"
        prefix += ["/usr/bin/env", *(f"{k}={v}" for k, v in T.environment(places[0], places[2]).items())]
    shutil.copy(HERE / "measure.py", out / "measure.py")
    command = [*prefix, "python3", "-I", f"{places[2]}/measure.py", f"{places[2]}/cost.json", "/bin/sh", "-c", script(*places)]
    try:
        with (out / "log").open("wb") as log:
            subprocess.run(command, env=env, stdout=log, stderr=log, timeout=LIMIT, cwd=tree)
        return json.loads((out / "cost.json").read_text())
    except (subprocess.TimeoutExpired, FileNotFoundError) as error:
        return dict(code=-1, error=str(error)[-300:])
    finally:
        if args.bare:
            CORES.put(cores)


def one(args, tool, name, tree):
    command, read, runs = T.SCANS[tool]
    kind, lang, repo = tree.parts[-3:]
    target = args.raw / tool / name / f"{kind}__{lang}__{repo}"
    if (target / "findings.json").exists() and not args.again:
        return
    work = args.raw / "work" / f"{tool}-{name}-{lang}-{repo}".replace(" ", "")
    cost = run(args, lambda t, r, o: command(t, r, o, lang, *runs[name]), tree, work)
    try:
        found = read(work)
    except Exception as error:  # a tool that fails is reported, not hidden
        found, cost["error"] = [], cost.get("error") or f"{error!r}: " + (work / "log").read_text(errors="replace")[-400:]
    target.mkdir(parents=True, exist_ok=True)
    (target / "cost.json").write_text(json.dumps(cost))
    (target / "findings.json").write_text(json.dumps(found))
    shutil.rmtree(work, ignore_errors=True)
    print(tool, name, kind, lang, repo, len(found), cost, flush=True)


def start(args):
    """Several runs at once in a container: each has its own processors."""
    for first in range(0, os.cpu_count() - args.pin + 1, args.pin):
        CORES.put(first)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("tools", type=Path)
    parser.add_argument("trees", type=Path)
    parser.add_argument("raw", type=Path)
    parser.add_argument("--bare", action="store_true")
    parser.add_argument("--again", action="store_true")
    parser.add_argument("--jobs", type=int, default=1)
    parser.add_argument("--pin", type=int, default=2, help="processors of one run, with --bare")
    parser.add_argument("--only", nargs="*")
    parser.add_argument("--chosen", action="store_true", help="only the settings kept in settings.json")
    parser.add_argument("--skip", nargs="*", default=[])
    args = parser.parse_args()
    args.tools, args.trees, args.raw = args.tools.resolve(), args.trees.resolve(), args.raw.resolve()
    start(args)
    trees = sorted(p for p in args.trees.glob("*/*/*") if p.is_dir())
    if not trees:
        sys.exit("no trees")
    chosen = json.loads((HERE / "settings.json").read_text())["chosen"] if args.chosen else {}
    needed = {(tool, T.KEPT.get(tool, {}).get(name, (name,))[0]) for tool, name in chosen.items()}
    jobs = [
        (tool, name, tree) for tool, (_, _, runs) in T.SCANS.items() for name in runs for tree in trees
        if (not args.only or tool in args.only) and tool not in args.skip and (not args.chosen or (tool, name) in needed)
    ]
    with ThreadPoolExecutor(args.jobs) as pool:
        for done in [pool.submit(one, args, *job) for job in jobs]:
            done.result()
