#!/usr/bin/env python3
"""Drafts of the benchmark's functions, by a model that does not see the repository, and what the product says of them.

    drafts.py write --tasks <tasks.jsonl…> --dumps <dir> --repos <dir> --socket <s> --model <m> --out <drafts.jsonl> [--controls 10]
    drafts.py ask <drafts.jsonl> --repos <dir> --sci <binary> --scratch <dir> --out <answers.json>

`write`: one draft for each task, from the file and the request; and for as many functions that call nothing
of their repository (controls). `ask`: a session of the product's hook for each draft: the request of the
experiment (UserPromptSubmit), then the write (PreToolUse). Prints counts only: it may be used on the sealed tasks.
"""
import argparse
import json
import random
import re
import shutil
import subprocess
import tempfile
import time
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import build
import calibrate
import gateway
import mine
from product import last

LISTED = re.compile(r"^- (\S[^\n]*?):(\d+) `([^`\n]+)`", re.M)
SHOWN = re.compile(r"^(\S[^\n]*?):(\d+) `([^`\n]+)` \((?:(\d+) % likely|close)", re.M)


def place(raw, original, code):
    """The file with the draft where the function was, at its indentation."""
    old = original.encode()
    at = raw.find(old)
    start = raw.rfind(b"\n", 0, at) + 1
    indent = re.match(rb"[ \t]*", raw[start:]).group().decode()
    own = re.match(r"[ \t]*", code).group()
    lines = [(indent + x[len(own):]) if x.strip() else x for x in code.rstrip("\n").split("\n")]
    return raw[:start] + "\n".join(lines).encode() + raw[at + len(old):]


def write(args):
    rows = []
    for t in (json.loads(x) for f in args.tasks for x in f.read_text().splitlines()):
        rows.append({**{k: t[k] for k in ("split", "lang", "repo", "file", "function", "request", "original", "edits", "helper")}, "id": t["id"], "kind": "helper"})
    names = {(r["split"], r["lang"]) for r in rows}
    for split, lang in sorted(names):
        pool = []
        for dump in sorted(args.dumps.glob(f"{split}-{lang}-*.jsonl")):
            repo = dump.stem.split("-", 2)[2]
            found = [c for c in mine.controls(dump, args.repos / split / lang / repo) if c["lang"] == lang]
            random.Random(f"controls-{repo}").shuffle(found)
            pool += [(i, repo, c) for i, c in enumerate(found)]
        pool.sort(key=lambda x: x[:2])
        rows += [{**{k: c[k] for k in ("lang", "file", "function", "original", "edits")}, "helper": None, "split": split, "repo": repo, "request": None,
                  "id": f"{split}-{lang}-control-{n}", "kind": "control"} for n, (_, repo, c) in enumerate(pool[:args.controls])]

    def one(r):
        root = args.repos / r["split"] / r["lang"] / r["repo"].replace("/", "__")
        ask = lambda text: gateway.ask(args.socket, "drafts", args.model, [{"role": "user", "content": text}], reasoning_effort=args.effort)
        try:
            r["request"] = r["request"] or build.answer(ask(calibrate.SAY.format(code=r["original"][:9000])))["request"]
            raw = (root / r["file"]).read_bytes()
            file = mine.splice(raw, [(a, b, t.encode()) for a, b, t in r["edits"]]).decode()
            lines, at = file.split("\n"), raw[:raw.find(r["original"].encode())].count(b"\n")
            context = "\n".join(lines[:60] + (["…"] if at > 120 else []) + lines[max(60, at - 60):at + 60])
            block = re.search(r"```[^\n]*\n(.*?)```", ask(calibrate.ASK.format(file=r["file"], context=context[:14000], function=r["function"], request=r["request"])), re.S)
            r["content"] = place(raw, r["original"], block.group(1)).decode()
            return r
        except (ValueError, KeyError, AttributeError, TypeError, RuntimeError):
            return None

    with ThreadPoolExecutor(6) as pool:
        done = [r for r in pool.map(one, rows) if r]
    args.out.write_text("".join(json.dumps(r) + "\n" for r in done))
    print(len(done), "drafts of", len(rows))


def said(text, pattern, h):
    found = [m[0] + "|" + last(m[2]) for m in pattern.findall(text)]
    return {"n": len(found), "helper": bool(h) and h["file"] + "|" + last(h["function"]) in found, "found": found}


def ask(args):
    import run  # the prompt of the experiment
    out, copies = [], {}
    scratch = tempfile.TemporaryDirectory(dir=args.scratch)
    for r in map(json.loads, args.input.read_text().splitlines()):
        name = r["repo"].replace("/", "__")
        root = Path(scratch.name) / r["split"] / r["lang"] / name
        if root not in copies:
            copies[root] = shutil.copytree(args.repos / r["split"] / r["lang"] / name, root, symlinks=True)
            subprocess.run([args.sci, "index", "--repo", str(root)], capture_output=True)
        path = root / r["file"]
        saved = path.read_bytes()
        path.write_bytes(mine.splice(saved, [(a, b, t.encode()) for a, b, t in r["edits"]]))

        slow = []

        def hook(call):
            began = time.monotonic()
            p = subprocess.run([args.sci, "hook", "--repo", str(root)], input=json.dumps({"session_id": r["id"], "cwd": str(root), **call}), capture_output=True, text=True)
            slow.append(round(time.monotonic() - began, 1))
            return json.loads(p.stdout)["hookSpecificOutput"] if p.stdout.strip() else {}

        listed = hook({"hook_event_name": "UserPromptSubmit", "prompt": run.prompt(r)}).get("additionalContext", "")
        answer = hook({"hook_event_name": "PreToolUse", "tool_name": "Write", "tool_input": {"file_path": str(path), "content": r["content"]}})
        path.write_bytes(saved)
        h = r["helper"]
        out.append({"id": r["id"], "split": r["split"], "lang": r["lang"], "kind": r["kind"], "seconds": slow, "list": said(listed, LISTED, h),
                    "refusal": said(answer.get("permissionDecisionReason", ""), SHOWN, h), "note": said(answer.get("additionalContext", ""), LISTED, h)})
    # The answers on sealed tasks go elsewhere: their makers may read the public ones.
    args.out.write_text(json.dumps([r for r in out if r["split"] != "sealed"], indent=0))
    if args.sealed_out:
        args.sealed_out.write_text(json.dumps([r for r in out if r["split"] == "sealed"], indent=0))
    groups = defaultdict(list)
    for r in out:
        for g in ((r["split"], "all"), (r["split"], r["lang"])):
            groups[(*g, r["kind"])].append(r)
    for g, rows in sorted(groups.items()):
        cells = [f"{m}: {sum(r[m]['n'] > 0 for r in rows)} said" + (f", {sum(r[m]['helper'] for r in rows)} with the helper" if g[2] == "helper" else "") for m in ("list", "refusal", "note")]
        either = sum(any(r[m]["helper"] for m in ("list", "refusal", "note")) for r in rows)
        late = [sum(r["seconds"][k] >= 7.8 for r in rows) for k in (0, 1)]
        print(*g, len(rows), "|", " | ".join(cells), f"| shown somehow {either}" if g[2] == "helper" else f"| write disturbed {sum(r['refusal']['n'] + r['note']['n'] > 0 for r in rows)}",
              f"| silent at the time limit: request {late[0]}, write {late[1]}")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("what", choices=["write", "ask"])
    p.add_argument("input", type=Path, nargs="?")
    p.add_argument("--tasks", type=Path, nargs="+")
    p.add_argument("--dumps", type=Path)
    p.add_argument("--repos", type=Path, required=True)
    p.add_argument("--socket")
    p.add_argument("--model")
    p.add_argument("--effort", default="off", help="reasoning effort of the writer; some models refuse `off`")
    p.add_argument("--sci")
    p.add_argument("--scratch")
    p.add_argument("--controls", type=int, default=10)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--sealed-out", type=Path)
    a = p.parse_args()
    {"write": write, "ask": ask}[a.what](a)
