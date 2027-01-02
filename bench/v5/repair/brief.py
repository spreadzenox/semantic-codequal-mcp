#!/usr/bin/env python3
"""Does a brief help a small model to remove a duplicate that `sci fix` leaves? This script calls
no model.

    python3 -I brief.py write <fixes.json> --repo <clean git copy> --work <folder> [--n 10]
    python3 -I brief.py check <fixes.json> --sci <binary> --work <folder>
    python3 -I brief.py diffs <fixes.json> --sci <binary> --work <folder>

`write` takes problems that `sci fix --json` refused, spread evenly over its list, and makes for
each two copies of the repository, `<i>-without` and `<i>-with`, and what to ask an agent there,
`<i>-<arm>.txt`: the places only, or the brief of `sci fix` (all places, where the function goes,
what differs, what must stay). The agent may read and edit, not run a command. Then `check` looks
at what the arm with a brief wrote, and makes `<i>-with-again.txt` where it does not hold. `diffs`
writes `without.json` and `with.json`, that `jury.py` reads.
"""
import argparse
import json
import re
import shutil
import subprocess
from pathlib import Path

HEAVY = ("png", "jpg", "jpeg", "webp", "gif", "ico", "woff2", "ttf", "glb", "bin", "wasm", "mp4", "mp3", "pdf", "onnx", "tflite", "task", "jar")

TASK = """The code below is repeated in this repository. Remove the duplication the way a good developer of this repository would, without changing what the code does, and touch nothing else. You can read and edit files, not run them. Make the edits, then stop.

{told}
"""


def git(at, *args):
    return subprocess.run(["git", "-C", at, *args], capture_output=True, text=True, check=True).stdout


def brief(problem):
    b = problem["brief"]
    out = ["Places (all of them must change):", *("- " + p for p in b["places"])]
    out.append("Goal: one function that all of them call, in " + (" or ".join(b["where"]) if b["where"] else "a file they can all take it from") + ".")
    if b.get("differs"):
        out += ["What differs, and must be a parameter or stay outside:", *("- " + d for d in b["differs"])]
    out += ["What must stay true:", *("- " + k for k in b["keep"])]
    out.append("No automatic correction, because: " + problem["why"])
    return "\n".join(out)


def names(source):
    return set(re.findall(r"^export (?:default )?(?:async )?(?:function|const|class|let) (\w+)", source, re.M))


def wrong(at, problem, sci):
    """What the edits did that a correction must not do."""
    out = []
    changed = [l.split("\t") for l in git(at, "diff", "--cached", "--name-status").splitlines()]
    for state, path, *_ in changed:
        if state == "D":
            out.append(f"{path} is deleted")
            continue
        if state == "M":
            old, new = git(at, "show", f"HEAD:{path}"), (Path(at) / path).read_text()
            for name in sorted(names(old) - names(new)):
                used = subprocess.run(["git", "-C", at, "grep", "-lw", name], capture_output=True, text=True).stdout.split()
                if any(u != path for u in used) and not re.search(rf"\b{name}\b", new):
                    out.append(f"{path} no longer exports {name}, that {used[0]} names")
    if not changed:
        return ["nothing changed"]
    told = subprocess.run([sci, "duplicates", "--all", "--json"], cwd=at, capture_output=True, text=True, timeout=600)
    want = {(p.split(":")[0], p.partition(" ")[2]) for p in problem["places"]}
    try:
        found = json.loads(told.stdout)["families"]
    except (ValueError, KeyError):
        return out
    for family in found:
        same = [p for p in family["places"] if (p["path"], p["name"]) in want]
        if len(same) > 1:
            out.append("still the same code in " + ", ".join(f"{p['path']}:{p['lines'][0]} {p['name']}" for p in same))
            break
    return out


def chosen(args):
    left = [r for r in json.loads(args.fixes.read_text())["refused"] if r.get("brief")]
    return [left[k * len(left) // args.n] for k in range(min(args.n, len(left)))]


def told(problem, arm):
    return brief(problem) if arm == "with" else "\n".join("- " + p for p in problem["places"])


def write(args):
    args.work.mkdir(parents=True, exist_ok=True)
    for i, problem in enumerate(chosen(args)):
        for arm in ("without", "with"):
            at = args.work / f"{i}-{arm}"
            shutil.rmtree(at, ignore_errors=True)
            subprocess.run(["git", "clone", "-qn", "--shared", str(args.repo), str(at)], check=True)
            # Pictures and the like would be most of its size, and nobody reads them here.
            git(at, "sparse-checkout", "set", "--no-cone", "/*", *("!*." + e for e in HEAVY))
            git(at, "checkout", "-q")
            at.with_name(at.name + ".txt").write_text(TASK.format(told=told(problem, arm)))
            print(at)


def check(args):
    for i, problem in enumerate(chosen(args)):
        at = args.work / f"{i}-with"
        git(str(at), "add", "-A")
        bad = wrong(str(at), problem, args.sci)
        print(i, bad or "holds")
        if bad:
            again = "\nA first try is already in the files. What is wrong with it:\n" + "\n".join("- " + b for b in bad)
            at.with_name(at.name + "-again.txt").write_text(TASK.format(told=told(problem, "with")) + again)


def diffs(args):
    for arm in ("without", "with"):
        out = []
        for i, problem in enumerate(chosen(args)):
            at = str(args.work / f"{i}-{arm}")
            git(at, "add", "-A")
            out.append({"places": problem["places"], "how": f"{i}: {problem['places'][0]}", "diff": git(at, "diff", "--cached"), "bad": wrong(at, problem, args.sci)})
        (args.work / f"{arm}.json").write_text(json.dumps({"fixes": out}, indent=1, ensure_ascii=False))
        print(arm, sum(not o["bad"] for o in out), "hold, of", len(out))


def main():
    p = argparse.ArgumentParser()
    p.add_argument("step", choices=("write", "check", "diffs"))
    p.add_argument("fixes", type=Path)
    p.add_argument("--work", type=Path, required=True)
    p.add_argument("--repo", type=Path)
    p.add_argument("--sci", type=Path)
    p.add_argument("--n", type=int, default=10)
    args = p.parse_args()
    {"write": write, "check": check, "diffs": diffs}[args.step](args)


if __name__ == "__main__":
    main()
