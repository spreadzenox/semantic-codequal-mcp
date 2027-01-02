#!/usr/bin/env python3
"""Does a change leave the repository's own tests standing? Run offline, in bench/v4/sandbox.sh.

    check.py <recipes.json> <repo> --before <folder> --after <folder> --work <dir>

A recipe, by repository: `env` and `tools` (folders seen as /env and /tools, read only), `run` (a shell command that ends by
itself and leaves out.json or out.xml in its home) and `read` (`vitest`, `junit`, `go`, `exit`). `CHANGED` in `run` stands for
the changed sources, told from the folder `in`: a long suite is then asked only for what depends on them.
Every test that passed before the change and does not pass after it is `broken`.
"""
import argparse
import json
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
from pathlib import Path

HERE = Path(__file__).resolve().parent
SANDBOX = HERE.parents[1] / "v4/sandbox.sh"


def read(kind, home, code, text):
    """`{test: passed}`."""
    out = {}
    if kind == "vitest":
        for suite in json.loads((home / "out.json").read_text())["testResults"]:
            name = re.sub(r"^/work/", "", suite["name"])
            if not suite["assertionResults"]:
                out[name] = suite["status"] == "passed"
            for t in suite["assertionResults"]:
                if t["status"] in ("passed", "failed"):
                    out[f"{name} > {t['fullName']}"] = t["status"] == "passed"
    elif kind == "junit":
        for case in ET.parse(home / "out.xml").iter("testcase"):
            if case.find("skipped") is None:
                out[f"{case.get('file') or case.get('classname')} > {case.get('name')}"] = case.find("failure") is None and case.find("error") is None
    elif kind == "go":
        for line in text.splitlines():
            row = json.loads(line) if line.startswith("{") else {}
            if row.get("Action") in ("pass", "fail"):
                out[f"{row.get('Package')} > {row.get('Test', '')}"] = row["Action"] == "pass"
    else:
        out["exit"] = code == 0
    return out


def run(recipe, folder, work, changed=()):
    home = Path(tempfile.mkdtemp(dir=work))
    root = Path(tempfile.mkdtemp(dir=work))
    base = recipe.get("in", "")
    there = [shlex.quote(p[len(base):]) for p in changed if p.startswith(base) and (Path(folder) / p).is_file()]
    command = recipe["run"].replace("CHANGED", " ".join(there) or "none")
    try:
        try:
            done = subprocess.run([str(SANDBOX), str(root), str(folder), str(home), recipe.get("env", "-"), recipe.get("tools", "-"), "-", "bash", "-c", command],
                                  capture_output=True, text=True, errors="replace", timeout=recipe.get("seconds", 600))
        except subprocess.TimeoutExpired:
            return {}, "too long"
        try:
            return read(recipe["read"], home, done.returncode, done.stdout), (done.stdout[-1500:] + done.stderr[-1500:])
        except (OSError, ValueError, ET.ParseError) as e:
            return {}, f"{type(e).__name__}: {e}\n{done.stdout[-1500:]}{done.stderr[-1500:]}"
    finally:
        shutil.rmtree(home, ignore_errors=True)
        shutil.rmtree(root, ignore_errors=True)


def compare(before, after):
    # A suite that passed nothing before says nothing: see `passed before`.
    broken = sorted(t for t, ok in before.items() if ok and not after.get(t))
    return {"passed before": sum(before.values()), "passed after": sum(after.values()), "broken": len(broken), "which": broken[:20]}


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("recipes", type=Path)
    p.add_argument("repo")
    p.add_argument("--before", type=Path, required=True)
    p.add_argument("--after", type=Path, required=True)
    p.add_argument("--work", type=Path, required=True)
    a = p.parse_args()
    recipe = json.loads(a.recipes.read_text()).get(a.repo)
    if not recipe:
        sys.exit(f"no recipe for {a.repo}")
    names = subprocess.run(["git", "diff", "--no-index", "--name-only", "-z", str(a.before), str(a.after)], capture_output=True, text=True).stdout.split("\0")
    changed = sorted({n.removeprefix(str(f).lstrip("/") + "/").removeprefix(str(f) + "/") for n in names for f in (a.before, a.after)} - set(names))
    results = [run(recipe, f.resolve(), a.work.resolve(), changed) for f in (a.before, a.after)]
    print(json.dumps({**compare(results[0][0], results[1][0]), **({} if results[0][0] and results[1][0] else {"said": results[1][1][-800:]})}, indent=1, ensure_ascii=False))


if __name__ == "__main__":
    main()
