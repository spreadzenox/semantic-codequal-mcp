"""What one report on a whole repository costs, on one machine: python cost.py <tools> <trees> <work> <result.json>

Every tool at the setting kept in settings.json, on every repository, one after the other in turn
(the order changes with the repository), so that a slow minute is shared by all. Nothing is kept
from one run to the next. One repository a language: this machine is slow. `--only sci` runs sci
again and keeps the figures of the others. `jscpd --semantic` is left out: hours on this machine (see README.md).
"""

import argparse
import json
import shutil
import sys
from pathlib import Path

import scan
import tools as T

parser = argparse.ArgumentParser()
for name in ("tools", "trees", "work", "result"):
    parser.add_argument(name, type=Path)
parser.add_argument("--bare", action="store_true")
parser.add_argument("--only", nargs="*")
args = parser.parse_args()
args.tools, args.trees, args.work = args.tools.resolve(), args.trees.resolve(), args.work.resolve()

settings = json.loads((scan.HERE / "settings.json").read_text())["chosen"]
rows = [t for t in settings if T.program(t) != "jscpd --semantic" and t != "jscpd, copies and renamed"]  # the last one filters the run of the first
runs = [r for r in json.loads(args.result.read_text()) if r["tool"] not in args.only] if args.only and args.result.exists() else []
trees = [sorted(p for p in lang.iterdir() if p.is_dir())[0] for lang in sorted((args.trees / "dev").iterdir())]
for turn, tree in enumerate(trees):
    lines = sum(p.read_bytes().count(b"\n") for p in tree.rglob("*") if p.is_file())
    for k in range(len(rows)):
        tool = rows[(turn + k) % len(rows)]
        if args.only and tool not in args.only:
            continue
        program, setting = T.program(tool), settings[tool]
        setting = T.KEPT.get(program, {}).get(setting, (setting,))[0]
        command, _, options = T.SCANS[program]
        out = args.work / "cost"
        cost = scan.run(args, lambda t, r, o: command(t, r, o, tree.parts[-2], *options[setting]), tree, out)
        runs.append(dict(cost, tool=tool, tree=tree.name, lines=lines))
        print(runs[-1], file=sys.stderr, flush=True)
        shutil.rmtree(out, ignore_errors=True)
    args.result.write_text(json.dumps(runs, indent=1) + "\n")

print("| Tool | Repositories | Lines | Processor (user), s | Wait, s | Most memory, MB | Failed |\n|---|---|---|---|---|---|---|")
for tool in rows:
    own = [r for r in runs if r["tool"] == tool]
    good = [r for r in own if r["code"] == 0]
    print(f"| {tool} | {len(good)} | {sum(r['lines'] for r in good)} | {sum(r['user'] for r in good):.0f} | {sum(r['wall'] for r in good):.0f} | "
          f"{max((r['megabytes'] for r in good), default=0):.0f} | {len(own) - len(good)} |")
