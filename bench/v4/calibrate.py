#!/usr/bin/env python3
"""When should the hook speak? Drafts written by a model that does not know the repository.

    calibrate.py draft <dumps> <repos> <tasks.jsonl to leave out> --socket <s> --model <m> --out <drafts.jsonl>
    calibrate.py measure <drafts.jsonl> --repos <repos> --reuse <binary>

Positive drafts are for functions F that call a helper H; negative ones for functions that call
nothing of their repository. The model sees the file and a request, not H. No function of the
benchmark's tasks is used, so the threshold is not set on what it will be judged on.
"""
import argparse
import json
import random
import re
import shutil
import subprocess
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import build
import gateway
import mine

ASK = """Here is part of `{file}`:

```
{context}
```

The function `{function}` has lost its body. Write it.

{request}

Answer with one code block holding the whole function, signature included, and nothing else. You cannot see the other files."""
SAY = """Write a request for a developer who must write this function again: one or two plain English sentences saying what it does and returns. No identifier of its body.

```
{code}
```
Answer with JSON only: {{"request": "..."}}"""


def draft(args):
    left = {(t["repo"].replace("/", "__"), x) for t in map(json.loads, args.tasks.read_text().splitlines())
            for x in (t["function"], t["helper"]["function"])}
    rows = []
    for dump in sorted(args.dumps.glob("dev-python-*.jsonl")):
        repo = dump.stem.split("-", 2)[2]
        root = args.repos / "dev" / "python" / repo
        for kind, found in (("positive", mine.candidates(dump, root)), ("negative", mine.controls(dump, root))):
            random.Random(f"calibrate-{repo}").shuffle(found)
            found = [c for c in found if (repo, c["function"]) not in left and not (c["helper"] and (repo, c["helper"]["function"]) in left)]
            rows += [(repo, kind, c) for c in found[:args.per_repo]]

    def one(row):
        repo, kind, c = row
        ask = lambda text: gateway.ask(args.socket, "calibrate", args.model, [{"role": "user", "content": text}], reasoning_effort="off")
        text = build.WRITE.format(file=c["file"], original=c["original"][:9000], hfile=c["helper"]["file"], helper=c["helper"]["source"][:9000],
                                  feedback="") if c["helper"] else SAY.format(code=c["original"])
        try:
            request = build.answer(ask(text))["request"]
        except (ValueError, KeyError):
            return None
        raw = (args.repos / "dev/python" / repo / c["file"]).read_bytes()
        file = mine.splice(raw, [(a, b, t.encode()) for a, b, t in c["edits"]]).decode()
        lines = file.split("\n")
        at = c["lines"][0] - 1
        context = "\n".join(lines[:60] + (["…"] if at > 120 else []) + lines[max(60, at - 60):at + 60])
        block = re.search(r"```[^\n]*\n(.*?)```", ask(ASK.format(file=c["file"], context=context[:14000], function=c["function"], request=request)), re.S)
        if not block:
            return None
        old = c["original"].encode()
        start = raw.rfind(b"\n", 0, raw.find(old)) + 1
        head = raw[start:]
        indent = re.match(rb"[ \t]*", head).group().decode()
        code = block.group(1)
        own = re.match(r"[ \t]*", code).group()
        code = "\n".join((indent + x[len(own):]) if x.strip() else x for x in code.rstrip("\n").split("\n"))
        content = raw[:start] + code.encode() + raw[raw.find(old) + len(old):]
        return {"repo": repo, "kind": kind, "file": c["file"], "function": c["function"], "edits": c["edits"],
                "helper": c["helper"] and [c["helper"]["file"], c["helper"]["function"]], "content": content.decode()}

    with ThreadPoolExecutor(6) as pool:
        done = [r for r in pool.map(one, rows) if r]
    args.out.write_text("".join(json.dumps(r) + "\n" for r in done))
    print(len(done), "drafts")


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    s = p.add_subparsers(dest="what", required=True)
    d = s.add_parser("draft")
    d.add_argument("dumps", type=Path)
    d.add_argument("repos", type=Path)
    d.add_argument("tasks", type=Path)
    d.add_argument("--socket", required=True)
    d.add_argument("--model", required=True)
    d.add_argument("--out", type=Path, required=True)
    d.add_argument("--per-repo", type=int, default=10)
    m = s.add_parser("measure")
    m.add_argument("drafts", type=Path)
    m.add_argument("--repos", type=Path, required=True)
    m.add_argument("--reuse", required=True)
    args = p.parse_args()
    if args.what == "draft":
        return draft(args)
    rows, copies = [], {}
    scratch = tempfile.TemporaryDirectory(dir=args.drafts.parent)
    for r in map(json.loads, args.drafts.read_text().splitlines()):
        root = Path(scratch.name) / r["repo"]
        if r["repo"] not in copies:
            copies[r["repo"]] = shutil.copytree(args.repos / "dev" / "python" / r["repo"], root, symlinks=True)
        # The hook compares with the file on disk, where the body is missing.
        path = root / r["file"]
        saved = path.read_bytes()
        path.write_bytes(mine.splice(saved, [(a, b, t.encode()) for a, b, t in r["edits"]]))
        run = subprocess.run([args.reuse, "check", str(root), r["file"]], input=r["content"], capture_output=True, text=True)
        path.write_bytes(saved)
        new = [n for n in json.loads(run.stdout)["new"] if n["function"] == r["function"]]
        near = new[0]["near"] if new else []
        rank = next((i + 1 for i, n in enumerate(near) if r["helper"] and [n[0], n[1]] == [r["helper"][0], r["helper"][1].split(".")[-1]]), 0)
        rows.append({"kind": r["kind"], "function": r["function"], "seen": bool(new), "sure": new[0]["sure"] if new else 0, "rank": rank, "near": near, "helper": r["helper"]})
    good, bad = [r for r in rows if r["kind"] == "positive"], [r for r in rows if r["kind"] == "negative"]
    print(len(good), "drafts whose helper exists, seen", sum(r["seen"] for r in good), "helper ranked first", sum(r["rank"] == 1 for r in good),
          "in three", sum(0 < r["rank"] <= 3 for r in good), "in ten", sum(r["rank"] > 0 for r in good))
    print("threshold  refused with the helper shown  refused without it  controls refused (of", len(bad), ")")
    for t in range(15, 75, 5):
        hit = [r for r in good if r["sure"] >= t / 100]
        print(f"{t / 100:.2f}  {sum(0 < r['rank'] <= 3 for r in hit):3}  {sum(not 0 < r['rank'] <= 3 for r in hit):3}  {sum(r['sure'] >= t / 100 for r in bad):3}")
    args.drafts.with_suffix(".measured.json").write_text(json.dumps(rows))


if __name__ == "__main__":
    main()
