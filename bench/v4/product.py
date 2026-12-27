#!/usr/bin/env python3
"""The product measured from outside, by its command line.

    product.py search <search dir> --repos <repos/dev> --sci <binary> --out <out.json> [--only go rust]
    product.py drafts <drafts.jsonl> --repos <repos> --sci <binary> --out <out.json>

`search`: the blind rewrites (`sci find --code`) and their descriptions (`sci find <words>`); rank of the original.
`drafts`: the hook on the drafts of `calibrate.py`, each in a session of its own.
"""
import argparse
import json
import re
import shutil
import subprocess
import tempfile
from collections import defaultdict
from pathlib import Path

import mine

SHOWN = re.compile(r"^(\S[^\n]*?):(\d+) `([^`\n]+)` \((?:(\d+) % likely|close)", re.M)


def last(name):
    return re.split(r"[.:#]+", name)[-1]


def found(sci, repo, args, code=None):
    run = subprocess.run([sci, "find", *args, "--json", "--limit", "10", "--repo", str(repo)], input=code, capture_output=True, text=True, timeout=600)
    try:
        return json.loads(run.stdout)["found"]
    except (ValueError, KeyError):
        return None


def rank(rows, q):
    """A copy of the original, same name in a file of the same name, is as good an answer."""
    return next((i + 1 for i, r in enumerate(rows or []) if Path(r["path"]).name == Path(q["file"]).name and last(r["name"]) == last(q["name"])), 0)


def search(args):
    out = []
    for path in sorted(args.input.glob("*.json")):
        bench = path.stem
        if args.only and bench.removesuffix("-short") not in args.only:
            continue
        for q in json.loads(path.read_text()):
            repo = args.repos / q["repo"]
            code = found(args.sci, repo, ["--code", "-", "--path", f"x.{q['ext']}"], q["code"])
            words = found(args.sci, repo, q["description"].replace("\n", " ").split(" "))
            out.append({"bench": bench, "repo": q["repo"], "file": q["file"], "name": q["name"], "code": rank(code, q), "words": rank(words, q),
                        "failed": [k for k, v in (("code", code), ("words", words)) if v is None],
                        "first": [[r["path"], r["name"], r.get("chance")] for r in (code or [])[:3]],
                        "chance": next((r.get("chance") for r in code or [] if r["path"] == q["file"] and last(r["name"]) == last(q["name"])), None)})
        mine_ = [r for r in out if r["bench"] == bench]
        for kind in ("code", "words"):
            print(f"{bench:18} {kind:5} n={len(mine_)} " + " ".join(f"top{k} {sum(0 < r[kind] <= k for r in mine_)}" for k in (1, 3, 5, 10)),
                  "failed", sum(kind in r["failed"] for r in mine_), flush=True)
        args.out.write_text(json.dumps(out, indent=0))


def drafts(args):
    rows, copies = [], {}
    scratch = tempfile.TemporaryDirectory(dir=args.input.parent)
    for i, r in enumerate(map(json.loads, args.input.read_text().splitlines())):
        root = Path(scratch.name) / r["repo"]
        if r["repo"] not in copies:
            copies[r["repo"]] = shutil.copytree(args.repos / "dev" / "python" / r["repo"], root, symlinks=True)
        path = root / r["file"]
        saved = path.read_bytes()
        path.write_bytes(mine.splice(saved, [(a, b, t.encode()) for a, b, t in r["edits"]]))
        call = {"session_id": f"draft-{i}", "tool_name": "Write", "cwd": str(root), "tool_input": {"file_path": str(path), "content": r["content"]}}
        run = subprocess.run([args.sci, "hook", "--repo", str(root)], input=json.dumps(call), capture_output=True, text=True)
        path.write_bytes(saved)
        text = json.loads(run.stdout)["hookSpecificOutput"]["permissionDecisionReason"] if run.stdout.strip() else ""
        shown = [[a, c, int(d or 0)] for a, _, c, d in SHOWN.findall(text)]
        h = r["helper"]
        rows.append({"kind": r["kind"], "repo": r["repo"], "file": r["file"], "function": r["function"], "helper": h, "status": run.returncode, "refused": bool(text), "shown": shown,
                     "useful": bool(h) and any(p == h[0] and last(n) == last(h[1]) for p, n, _ in shown)})
    good, bad = [r for r in rows if r["kind"] == "positive"], [r for r in rows if r["kind"] == "negative"]
    print(f"{len(good)} drafts whose helper exists: refused with it shown {sum(r['useful'] for r in good)}, refused without it {sum(r['refused'] and not r['useful'] for r in good)}; "
          f"{len(bad)} controls: refused {sum(r['refused'] for r in bad)}; failures {sum(r['status'] != 0 for r in rows)}")
    args.out.write_text(json.dumps(rows, indent=0))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("what", choices=["search", "drafts"])
    p.add_argument("input", type=Path)
    p.add_argument("--repos", type=Path, required=True)
    p.add_argument("--sci", required=True)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--only", nargs="+")
    a = p.parse_args()
    {"search": search, "drafts": drafts}[a.what](a)
