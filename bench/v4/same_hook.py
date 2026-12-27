#!/usr/bin/env python3
"""Do two builds of `sci hook` answer the same writes alike?

    same_hook.py <told.jsonl> --trees <lang>/<repository>... --old <sci> --new <sci> --scratch <dir> [--each 12]

`told.jsonl` comes from `examples/chances.rs`. Each function that a real commit added is taken out of its file, then
written again through the hook of both builds. The chances printed may differ, nothing else. The hook answers with what
it could read in half a second, so the same build may differ from itself: the project is read first, unless `--hurried`.
"""
import argparse
import json
import re
import shutil
import subprocess
import tempfile
from collections import Counter, defaultdict
from pathlib import Path

CHANCE = re.compile(r"\((?:(\d+) % likely to be worth calling or sharing|close to what you write)\)")


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("told", type=Path)
    p.add_argument("--trees", type=Path, required=True)
    p.add_argument("--old", required=True)
    p.add_argument("--new", required=True)
    p.add_argument("--scratch", required=True)
    p.add_argument("--each", type=int, default=12)
    p.add_argument("--only", nargs="+", help="these repositories alone")
    p.add_argument("--hurried", action="store_true", help="do not read the project before each write: what is not read in time is not told")
    a = p.parse_args()
    drafts = defaultdict(dict)
    for r in map(json.loads, a.told.open()):
        chance = r["found"][0]["chance"] if r["found"] else None
        drafts[r["lang"], r["repo"]].setdefault((r["path"], *r["lines"]), (chance or 0, r["code"]))
    seen, printed, apart = Counter(), [], []
    for (lang, repo), functions in sorted(drafts.items()):
        if a.only and repo not in a.only:
            continue
        tree = a.trees / lang / repo
        # Half of the likeliest copies, half of the others.
        order = sorted(functions, key=lambda k: -functions[k][0])
        order = order[: a.each // 2] + order[a.each // 2 :: max(len(order) // (a.each // 2), 1)][: a.each // 2]
        with tempfile.TemporaryDirectory(dir=a.scratch) as d:
            roots = [Path(d) / x for x in ("old", "new")]
            for root in roots:
                shutil.copytree(tree, root, symlinks=True)
            for n, (path, first, last) in enumerate(order):
                file = roots[0] / path
                if not file.is_file() or file.is_symlink():
                    continue
                text = file.read_text(errors="replace")
                lines = text.split("\n")
                if "\n".join(lines[first - 1 : last]) != functions[path, first, last][1]:
                    seen["another version of the file"] += 1
                    continue
                said = []
                for root, sci in zip(roots, (a.old, a.new)):
                    (root / path).write_text("\n".join(lines[: first - 1] + lines[last:]))
                    if not a.hurried:
                        subprocess.run([sci, "index", "--repo", str(root)], capture_output=True)
                    call = {"session_id": str(n), "cwd": str(root), "tool_name": "Write", "tool_input": {"file_path": str(root / path), "content": text}}
                    run = subprocess.run([sci, "hook", "--repo", str(root)], input=json.dumps(call), capture_output=True, text=True)
                    (root / path).write_text(text)
                    said.append(run.stdout)
                chances = [[int(x) for x in CHANCE.findall(s) if x] for s in said]
                printed += zip(*chances)
                seen["refused" if '"deny"' in said[0] else "note" if said[0].strip() else "silent"] += 1
                if CHANCE.sub("(% likely", said[0]) != CHANCE.sub("(% likely", said[1]):
                    apart.append((repo, path, first, said))
    print(sum(seen.values()) - seen["another version of the file"], "writes;", dict(seen), "; answered otherwise:", len(apart))
    print(len(printed), "chances printed, on average", *(round(sum(x) / max(len(x), 1)) for x in zip(*printed)))
    for repo, path, line, said in apart[:5]:
        print(f"--- {repo} {path}:{line}\n{said[0][:1500]}\n+++\n{said[1][:1500]}")


if __name__ == "__main__":
    main()
