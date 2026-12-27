#!/usr/bin/env python3
"""Lay a task out on disk, and judge what an agent made of it.

    judge.py witnesses <tasks.jsonl> --repos <dir> --dump <reuse binary> [--env <envs.json>] [--write]
    judge.py show <tasks.jsonl> <id>

Reuse is decided on the call targets of `sci-resolve`, not on resemblance: starting from F, follow
the calls through the functions that did not exist before. Reaching H is `direct` or `through`;
reaching a function of the repository that itself leads to H is `wrapper`; reaching one that a
reader accepted for this task is `equivalent`. A call the resolver cannot settle counts when it
spells the name of H (`by name`). Anything else is `none`.

Every task is checked with witnesses before use: the original body must count as reuse and pass the
tests; the removed body must count as none and, when the task is said to be covered, fail them;
the original with a copy of H beside it, under another name, must count as none.
"""
import argparse
import json
import re
import shutil
import subprocess
import tempfile
from pathlib import Path

import mine

HERE = Path(__file__).parent
IGNORED = shutil.ignore_patterns(".git")
STUBS = ("NotImplementedError", "not implemented", "NotImplementedException", "todo!", "abort()")


def source_dir(task, repos):
    return Path(repos) / task["split"] / task["lang"] / task["repo"].replace("/", "__")


def lay(task, repos, to):
    """The repository without F's body and without history, committed once."""
    shutil.copytree(source_dir(task, repos), to, ignore=IGNORED, symlinks=True)
    path = Path(to) / task["file"]
    path.write_bytes(mine.splice(path.read_bytes(), [(a, b, t.encode()) for a, b, t in task["edits"]]))
    commit(to)


def commit(to):
    """One commit and nothing else in .git: agents do look for older versions in its loose objects."""
    shutil.rmtree(Path(to) / ".git", ignore_errors=True)
    git = ["git", "-C", str(to), "-c", "user.name=agent", "-c", "user.email=agent@localhost", "-c", "core.hooksPath=/dev/null"]
    subprocess.run([*git, "init", "-q", "-b", "main"], check=True)
    subprocess.run([*git, "add", "-A", "-f"], check=True)
    subprocess.run([*git, "commit", "-q", "-m", "start"], check=True)


def dump(binary, root):
    run = subprocess.run([str(binary), "dump", str(root)], capture_output=True, text=True)
    if run.returncode:
        raise RuntimeError("dump failed: " + run.stderr[-200:])
    with tempfile.NamedTemporaryFile("w+", suffix=".jsonl") as f:
        f.write(run.stdout)
        f.flush()
        return mine.load(f.name)[0]


def leads_to(table, start, goal, depth=3):
    """Does an existing function reach H within a few calls?"""
    seen, edge = {start}, [start]
    for _ in range(depth):
        edge = [n for k in edge for n in (mine.goals(c) for c in table.get(k, {"calls": []})["calls"]) if n and n not in seen]
        if goal in edge:
            return True
        seen.update(edge)
    return False


def reuse(task, before, after, text_of):
    """How the new F reaches H: (kind, what it calls)."""
    me, goal = (task["file"], task["function"]), (task["helper"]["file"], task["helper"]["function"])
    accepted = {tuple(e) for e in task["equivalents"]}
    if me not in after:
        return "missing", []
    name = goal[1].split(".")[-1]
    queue, seen, reached, best = [(me, True)], {me}, [], "none"
    rank = ["none", "wrapper", "equivalent", "by name", "through", "direct"]
    while queue:
        key, first = queue.pop(0)
        for c in after[key]["calls"]:
            to = mine.goals(c)
            kind = None
            if to == goal:
                kind = "direct" if first else "through"
            elif to in accepted:
                kind = "equivalent"
            elif to and to in after and to not in before:
                if to not in seen:
                    seen.add(to)
                    queue.append((to, False))
            elif to and to != me:
                reached.append(list(to))
                if leads_to(before, to, goal):
                    kind = "wrapper"
            elif c["kind"] in ("unknown", "one-of", "class") and (
                    re.search(rf"(?<![\w$]){re.escape(name)}\s*(\(|<|$)", text_of(key[0], c["span"]).split("(")[0] + "(")):
                kind = "by name"
            if kind and rank.index(kind) > rank.index(best):
                best = kind
    return best, reached


def judge(task, repos, binary, root, before=None):
    """The verdict on a working copy the agent has left."""
    root = Path(root)
    before = before or dump(binary, source_dir(task, repos))
    after = dump(binary, root)
    raw = {}

    def text_of(file, span):
        raw.setdefault(file, (root / file).read_bytes())
        return raw[file][span[0]:span[1]].decode(errors="replace")

    kind, reached = reuse(task, before, after, text_of)
    f = after.get((task["file"], task["function"]))
    code = text_of(task["file"], f["span"]) if f else ""
    new = sorted(k for k in after if k not in before)
    return {
        "reuse": kind, "reused": kind not in ("none", "missing"), "calls": reached,
        "written": bool(f) and not (len(code) < 2500 and any(s in code for s in STUBS) and not any(s in task["original"] for s in STUBS)),
        "code": code,
        "added": [{"file": k[0], "function": k[1], "code": text_of(k[0], after[k]["span"])} for k in new][:12],
    }


def tests(task, envs, root, select=None, timeout=900):
    """Names of the tests that pass, or None when this repository has no offline environment."""
    env = envs.get(task["repo"])
    if not env:
        return None
    if env.get("related") and not select:
        # A suite too long to run whole: the files that name the module of F.
        word = re.compile(rf"\b{re.escape(Path(task['file']).stem)}\b")
        src = source_dir(task, envs["repos"])
        select = [str(f.relative_to(src)) for d in env["tests"] for f in sorted((src / d).rglob("test*.py")) if word.search(f.read_text(errors="replace"))]
        if not select:
            return set()
    with tempfile.TemporaryDirectory(dir=envs["scratch"]) as scratch:
        s = Path(scratch)
        (s / "root").mkdir()
        (s / "home").mkdir()
        # The tests are those of the repository, whatever the agent did to them.
        for kept in env["restore"]:
            shutil.rmtree(Path(root) / kept, ignore_errors=True)
            shutil.copytree(source_dir(task, envs["repos"]) / kept, Path(root) / kept, symlinks=True)
        subprocess.run([str(HERE / "sandbox.sh"), str(s / "root"), str(root), str(s / "home"), env["env"], "-", "-",
                        "env", *env["set"], "timeout", str(timeout), "python", "-m", "pytest", "-q", "-p", "no:cacheprovider",
                        "--continue-on-collection-errors", "--junitxml=/home/agent/out.xml", *env["args"], *(select or env["tests"])],
                       capture_output=True, text=True)
        out = s / "home" / "out.xml"
        if not out.exists():
            return set()
        import xml.etree.ElementTree as xml
        cases = xml.parse(out).getroot().iter("testcase")
        return {f"{c.get('classname')}::{c.get('name')}" for c in cases if not any(x.tag in ("failure", "error", "skipped") for x in c)}


def files_of(names, root):
    """The files that hold tests given as `package.module.Class::name`."""
    out = set()
    for n in names:
        parts = n.split("::")[0].split(".")
        for k in range(len(parts), 0, -1):
            f = Path(*parts[:k]).with_suffix(".py")
            if (Path(root) / f).exists():
                out.add(str(f))
                break
    return sorted(out)


def copied(task, repos):
    """F as it was, calling a private copy of H: what a reuse check must not accept."""
    h, name = task["helper"], task["helper"]["function"].split(".")[-1]
    path = source_dir(task, repos)
    file = (path / task["file"]).read_bytes()
    lines = (path / h["file"]).read_text().split("\n")[h["lines"][0] - 1:h["lines"][1]]
    other = re.compile(rf"(?<![\w$]){re.escape(name)}(?![\w$])")
    body = other.sub("copyOfIt", "\n".join(lines))
    edited = file.replace(task["original"].encode(), other.sub("copyOfIt", task["original"]).encode())
    return edited, body


def witnesses(args):
    rows = [json.loads(x) for x in args.tasks.read_text().splitlines()]
    envs = json.loads(args.env.read_text()) if args.env else {}
    known, baseline = {}, {}
    for t in rows:
        if "valid" in t:
            continue
        src = source_dir(t, args.repos)
        before = known.setdefault(t["repo"], None) or dump(args.dump, src)
        known[t["repo"]] = before
        report = {"original": judge(t, args.repos, args.dump, src, before)["reuse"]} if t["helper"] else {}
        with tempfile.TemporaryDirectory(dir=args.scratch) as d:
            root = Path(d) / "repo"
            lay(t, args.repos, root)
            if t["helper"]:
                v = judge(t, args.repos, args.dump, root, before)
                report["empty"] = v["reuse"] if not v["written"] else "written?"
            if t["helper"] and not t["helper"]["method"]:
                file, body = copied(t, args.repos)
                target = root / t["file"]
                target.write_bytes(file)
                if t["helper"]["file"] == t["file"] or t["lang"] in ("python", "javascript", "typescript", "ruby", "php", "go", "rust", "c", "cpp"):
                    target.write_bytes(file + b"\n\n" + body.encode() + b"\n")
                report["copied"] = judge(t, args.repos, args.dump, root, before)["reuse"]
            t["valid"] = not t["helper"] or report["original"] in ("direct", "through") and report["empty"] == "none" and report.get("copied", "none") == "none"
            if t["repo"] in envs and t["valid"]:
                full = Path(d) / "full"
                about = t["file"] if envs[t["repo"]].get("related") else ""
                if (t["repo"], about) not in baseline:
                    shutil.copytree(src, full, symlinks=True)
                    baseline[t["repo"], about] = tests(t, envs, full)
                base = baseline[t["repo"], about]
                shutil.rmtree(root)
                lay(t, args.repos, root)
                lost = sorted(base - (tests(t, envs, root) or set()))
                files = files_of(lost, src)
                if lost:
                    # Unstable tests are not the function's: the original must pass them again.
                    shutil.rmtree(full, ignore_errors=True)
                    shutil.copytree(src, full, symlinks=True)
                    lost = sorted(set(lost) & tests(t, envs, full, files))
                t["tests"], t["test_files"] = lost or None, files
                report["tests that see F"] = f"{len(lost)} of {len(base)}"
        print(t["id"], report, "" if t["valid"] else "INVALID", flush=True)
        if args.write:
            args.tasks.write_text("".join(json.dumps(x) + "\n" for x in rows))


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    s = p.add_subparsers(dest="what", required=True)
    w = s.add_parser("witnesses")
    w.add_argument("tasks", type=Path)
    w.add_argument("--repos", type=Path, required=True)
    w.add_argument("--dump", type=Path, required=True)
    w.add_argument("--env", type=Path)
    w.add_argument("--scratch", type=Path, required=True)
    w.add_argument("--write", action="store_true")
    x = s.add_parser("show")
    x.add_argument("tasks", type=Path)
    x.add_argument("id")
    args = p.parse_args()
    if args.what == "witnesses":
        return witnesses(args)
    t = next(t for t in map(json.loads, args.tasks.read_text().splitlines()) if t["id"] == args.id)
    print(t["request"], "\n\n" + t["original"], "\n\n", {k: t[k] for k in ("file", "function", "helper", "tests")})


if __name__ == "__main__":
    main()
