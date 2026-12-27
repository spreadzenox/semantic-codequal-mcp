#!/usr/bin/env python3
"""Repositories rebuilt from their functions, with the questions of examples/rewrites.rs.

    rewritten_repos.py <rewr.json.zst> <out dir>

`rewr.json.zst`: for each repository its functions, and some of them written again by an open
model that read one sentence about them. Each function goes back to its file; a method gets a
class around it, which is all a reader needs.
"""
import json
import re
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

EXT = {"python": "py", "typescript": "ts", "javascript": "js", "go": "go", "csharp": "cs", "ruby": "rb", "php": "php", "rust": "rs", "c": "c", "cpp": "cpp"}
FAMILY = {"python": {"py", "pyi"}, "typescript": {"ts", "tsx"}, "javascript": {"js", "jsx", "mjs", "cjs"}, "go": {"go"}, "csharp": {"cs"}, "ruby": {"rb"},
          "php": {"php"}, "rust": {"rs"}, "c": {"c", "h"}, "cpp": {"cpp", "cc", "cxx", "hpp", "h", "hh"}}


def whole(code, lang, n):
    """The function as its file may hold it."""
    lines = code.split("\n")
    margin = min((len(l) - len(l.lstrip()) for l in lines[1:] if l.strip()), default=0)
    last = len(lines[-1]) - len(lines[-1].lstrip()) if len(lines) > 1 else 0
    margin = min(margin, last) if lang != "python" else max(margin - 4, 0)
    code = "\n".join([lines[0]] + [l[margin:] if not l[:margin].strip() else l for l in lines[1:]])
    if lang in ("csharp", "php"):
        return f"class Holder{n} {{\n{code}\n}}\n"
    if lang in ("typescript", "javascript") and not re.match(r"(export|default|async\s+function|function|const|let|var|\(|async\s*\()", code):
        return f"class Holder{n} {{\n{code}\n}}\n"
    if lang == "rust" and re.search(r"\(\s*(&\s*('\w+\s+)?)?(mut\s+)?self\b", code[:400]):
        return f"impl Holder{n} {{\n{code}\n}}\n"
    return code + "\n"


def main():
    data = json.loads(subprocess.run(["zstd", "-dc", sys.argv[1]], check=True, capture_output=True).stdout)
    out, asked = Path(sys.argv[2]), 0
    questions = defaultdict(list)
    for repo in data:
        lang, name = repo["lang"], re.sub(r"[^\w.-]", "_", repo["name"])
        files = defaultdict(list)
        for f in repo["functions"]:
            files[f["p"]].append(f)
        root = out / lang / name
        for path, functions in files.items():
            ext = path.rsplit(".", 1)[-1]
            own = next((l for l, e in FAMILY.items() if ext in e and l == lang), next((l for l, e in FAMILY.items() if ext in e), None))
            if own is None or ".." in path:
                continue
            at = root / path
            at.parent.mkdir(parents=True, exist_ok=True)
            at.write_text(("<?php\n" if own == "php" else "package p\n\n" if own == "go" else "") + "\n".join(whole(f["c"], own, n) for n, f in enumerate(functions)))
        for q in repo["questions"]:
            f = repo["functions"][q["at"]]
            if f["p"].rsplit(".", 1)[-1] in FAMILY[lang]:
                code = ("<?php\n" if lang == "php" and "<?php" not in q["c"] else "") + q["c"]
                questions[lang].append({"bench": "gen", "repo": f"{lang}/{name}", "file": f["p"], "name": f["n"], "ext": EXT[lang], "code": code, "description": q["d"]})
                asked += 1
    for lang, list_ in questions.items():
        (out / f"{lang}.json").write_text(json.dumps(list_))
    print(asked, "questions", {l: len(q) for l, q in questions.items()})


if __name__ == "__main__":
    main()
