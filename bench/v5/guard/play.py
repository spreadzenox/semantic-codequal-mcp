#!/usr/bin/env python3
"""`sci guard` at real commits: see PROTOCOL.md. What it says goes to `verdict.py`.

    play.py draw <repositories.json> --out <list> [--leave <file that names repositories>]… [--count 20]
    play.py play <git folder> --sci <program> --name <repository> --last <commit> --out <file.jsonl> [--count 20]

Nothing of a repository is run. `play` may stand on a clone made with `--filter=blob:none --no-checkout`: it brings the files it needs.
"""
import argparse
import hashlib
import json
import os
import re
import subprocess
import time
from collections import Counter, defaultdict
from pathlib import Path

SIGN = re.compile(r"co-authored-by:[^\n]*(claude|cursor|codex|copilot|aider|devin|opencode|gemini|jules|amp@|openhands|windsurf)|generated with[^\n]*claude|noreply@anthropic", re.I)
BOT = re.compile(r"dependabot|renovate|github-actions|release-please|semantic-release", re.I)
READ = re.compile(r"\.(pyi?|[mc]?tsx?|[mc]?jsx?|go|rs|c|h|cc|cpp|cxx|hpp|hh|hxx|swift|cs|java|kts?|rb|rake|php)$")

def mark(*words):
    return hashlib.sha256("".join(words).encode()).hexdigest()


def draw(args):
    named = set()
    for path in args.leave:
        named |= set(re.findall(r"[\w.-]+/[\w.-]+", path.read_text()))
    known = [r for r in json.loads(args.repositories.read_text()) if r["repo"] not in named and (r["stars"] == 0 or r["created"] >= "2026-10-15")]
    known.sort(key=lambda r: mark("guard", r["repo"]))
    langs, out = Counter(), []
    for r in known:
        if r["lang"] in args.languages.split(",") and langs[r["lang"]] < 3:
            langs[r["lang"]] += 1
            out.append(r)
    # The first `count` are played; the others stand in for those that cannot be.
    args.out.write_text("".join(f"{r['repo']} {r['commit']}\n" for r in out))
    print(len(known), "known,", len(out), "in order;", dict(Counter(r["lang"] for r in out[:args.count])), "in the first", args.count)


class Git:
    def __init__(self, folder):
        self.folder = folder

    def __call__(self, *args):
        quiet = ["-c", "core.hooksPath=/dev/null", "-c", "advice.detachedHead=false", "-c", "core.quotePath=false", "-c", "gc.auto=0"]
        out = subprocess.run(["git", "-C", self.folder, *quiet, *args], capture_output=True, env={**os.environ, "GIT_LFS_SKIP_SMUDGE": "1", "GIT_TERMINAL_PROMPT": "0"})
        if out.returncode:
            raise RuntimeError(f"git {args[0]}: {out.stderr.decode(errors='replace')[-300:]}")
        return out.stdout.decode(errors="replace")


def commits(git, last, count):
    """Those that count, in the order of the history."""
    out = []
    for text in git("log", "--no-merges", "--no-renames", "--name-status", "--format=%x01%H%x00%P%x00%an %ae%x00%B%x00", last).split("\x01")[1:]:
        commit, parents, who, message, files = text.split("\0", 4)
        files = [line.split("\t", 1) for line in files.strip().splitlines() if "\t" in line]
        if len(parents.split()) == 1 and not BOT.search(who) and any(how in "AM" and READ.search(path) for how, path in files):
            out.append({"commit": commit, "parent": parents, "signed": bool(SIGN.search(message) or SIGN.search(who)), "subject": message.strip().split("\n")[0][:200], "at": len(out)})
    drawn = sorted(out, key=lambda c: (not c["signed"], mark("guard", c["commit"])))[:count]
    return sorted(drawn, key=lambda c: -c["at"]), len(out)


def added(git, parent):
    """The lines that differ from `parent`, by file."""
    out, path = defaultdict(set), None
    for line in git("diff", "-U0", "-M", "--no-color", "--no-ext-diff", "--no-textconv", parent).split("\n"):
        if line.startswith("+++ "):
            path = line[6:].rstrip("\t")
        elif m := re.match(r"@@ -\S+ \+(\d+)(?:,(\d+))? @@", line):
            out[path] |= set(range(int(m[1]), int(m[1]) + int(m[2] or 1)))
    return out


def shown(folder, at, new):
    """The code of `path:10-30 name`, each line with whether the commit writes it."""
    m = re.match(r"(.+?):(\d+)(?:-(\d+))?(?: (.*))?$", at)
    if not m:
        return None
    path, first, last = m[1], int(m[2]), int(m[3] or m[2])
    lines = (Path(folder) / path).read_text(errors="replace").split("\n")[first - 1:last]
    return {"path": path, "name": m[4] or "", "lines": [first, last], "code": [("+ " if first + i in new[path] else "| ") + line for i, line in enumerate(lines)]}


def play(args):
    git, sci = Git(args.repository), str(Path(args.sci).resolve())
    drawn, among = commits(git, args.last, args.count)
    if len(drawn) < args.count:
        raise SystemExit(f"{args.name}: only {len(drawn)} commits count")
    ask = lambda *what: subprocess.run([sci, "--repo", args.repository, *what], capture_output=True, text=True, timeout=600)
    with args.out.open("w") as out:
        for c in drawn:
            git("checkout", "-q", "-f", "--detach", c["parent"])
            git("clean", "-ffdxq")
            ask("index")
            git("checkout", "-q", "-f", "--detach", c["commit"])
            git("reset", "-q", "--soft", c["parent"])
            start = time.monotonic()
            answer = ask("guard", "--json")
            seconds = round(time.monotonic() - start, 3)
            strict = ask("guard", "--json", "--strict")
            row = {"repo": args.name, "among": among, **c, "seconds": seconds}
            if answer.returncode > 1:
                row["failed"] = answer.stderr[-300:]
                said = {}
            else:
                said = json.loads(answer.stdout)
            row.update(checked=said.get("checked"), more=said.get("more"), part_failed=said.get("failed"), stop=said.get("stop", []), strict=json.loads(strict.stdout)["stop"] if strict.returncode < 2 else None)
            row["files"] = json.loads(ask("index", "--json").stdout or "{}").get("files")
            told = row["stop"] + (row["strict"] or [])
            new = added(git, c["parent"]) if told else {}
            for alert in told:
                alert["shown"] = [s for at in alert["at"] if (s := shown(args.repository, at, new))]
            out.write(json.dumps(row, ensure_ascii=False) + "\n")
            out.flush()


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    s = p.add_subparsers(required=True)
    a = s.add_parser("draw")
    a.add_argument("repositories", type=Path)
    a.add_argument("--leave", type=Path, action="append", default=[])
    a.add_argument("--languages", default="TypeScript,Python,JavaScript,Rust,Go,Java,C#,Kotlin,C++,C,Swift,PHP,Ruby")
    a.set_defaults(do=draw)
    b = s.add_parser("play")
    b.add_argument("repository")
    for name in ("--sci", "--name", "--last"):
        b.add_argument(name, required=True)
    b.set_defaults(do=play)
    for q in (a, b):
        q.add_argument("--out", type=Path, required=True)
        q.add_argument("--count", type=int, default=20)
    args = p.parse_args()
    args.do(args)


if __name__ == "__main__":
    main()
