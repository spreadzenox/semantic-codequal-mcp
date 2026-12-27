#!/usr/bin/env python3
"""The search bench: is the original function in the first five for a rewrite made blind?

    search.py <lang> --dumps <dir> --repos <dir> --socket <gateway> --model <name> --out <queries.json> [--want 50]

Each step has its own conversation. A model that sees one function of a `dev` repository
describes its behaviour without any of its names. Another conversation, which sees only that
description and the name of the language, writes the function again. The rewrite is the question;
the original function is the only accepted answer. The description is kept beside each question
so that a reader can look for leaks. With `--short` the description is one sentence, so the
rewrite shares less with the original: the harder half of the bench, on the same functions.

    cargo run --profile bench-fast -p sci-find --example bench_find -- ~/.cache/sci-bench/dev bench/v4/search/<lang>.json
"""
import argparse
import itertools
import json
import random
import re
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import build
import gateway
import mine

NAMES = {"python": ("Python", "py"), "typescript": ("TypeScript", "ts"), "javascript": ("JavaScript", "js"), "go": ("Go", "go"),
         "rust": ("Rust", "rs"), "c": ("C", "c"), "cpp": ("C++", "cpp"), "csharp": ("C#", "cs"), "ruby": ("Ruby", "rb"), "php": ("PHP", "php")}

DESCRIBE = """Describe what this function does so that somebody can write an equivalent one without seeing it.

```
{code}
```
Rules:
- Two to five plain English sentences: the inputs by their role, the result, the order of the steps when it matters, the edge cases.
- Do not write its name, the names of its parameters or variables, or any identifier of the code. No code, no snake_case or camelCase word. Do not quote comments or messages.
- When it uses other functions or fields of its project, say what they provide, in your own words.
{feedback}Answer with JSON only: {{"description": "..."}}"""

SHORT = """What does this function do? Answer with one plain English sentence of at most 25 words, as somebody who asks a colleague for it would say it.

```
{code}
```
Never write its name, the names of its parameters or variables, or any identifier of the code.
{feedback}Answer with JSON only: {{"description": "..."}}"""

REWRITE = """Write one {language} function that does what this description says.

{description}

Choose your own names. No comment, no documentation. If it needs objects of a project you cannot see, invent plausible fields and methods. {extra}Answer with one code block holding only the function."""
EXTRA = {"csharp": "Write it as a method, without the class around it. ", "php": "Start the block with <?php. ",
         "ruby": "", "go": "Leave out the package clause and the imports. "}


def choose(lang, dumps, repos, seed):
    """Functions worth finding, repositories in turn, two per file at most."""
    pools = {}
    for dump in sorted(dumps.glob(f"dev-{lang}-*.jsonl")):
        repo = dump.stem.split("-", 2)[2]
        table, _ = mine.load(dump)
        names, rows = defaultdict(int), []
        for (file, path), f in table.items():
            names[file, f["name"]] += 1
        for (file, path), f in table.items():
            n = f["lines"][1] - f["lines"][0] + 1
            if (mine.NOT_PRODUCT.search(file) or f.get("ambiguous") or names[file, f["name"]] > 1 or not f["body"] or f["constructor"]
                    or f["fixture"] or f["lang"] != lang or not 8 <= n <= 60 or f["nodes"] < 70 or re.fullmatch("__.*__|main", f["name"])):
                continue
            rows.append((file, path, f))
        random.Random(f"search-{seed}-{repo}").shuffle(rows)
        if rows:
            pools[repo] = rows
    used = defaultdict(int)
    while any(pools.values()):
        for repo in sorted(pools):
            while pools[repo]:
                file, path, f = pools[repo].pop()
                if used[repo, file] < 2:
                    used[repo, file] += 1
                    yield repo, file, f, (repos / "dev" / lang / repo / file).read_bytes()[f["span"][0]:f["span"][1]].decode(errors="replace")
                    break


def leak(text, f, code):
    said = {w.lower() for w in build.WORD.findall(text)}
    parts = [w for w in build.words_of(f["name"])]
    if len(parts) > 1 and (f["name"].lower() in said or " ".join(parts) in " ".join(re.findall(r"[a-z]+", text.lower()))):
        return "it contains the name of the function"
    for w in build.WORD.findall(text):
        if ("_" in w.strip("_") or re.search(r"[a-z][A-Z]", w)) and re.search(r"(?<![\w$])" + re.escape(w) + r"(?![\w$])", code):
            return f"it contains the identifier {w}"
    return None


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("lang", choices=list(NAMES))
    p.add_argument("--dumps", type=Path, required=True)
    p.add_argument("--repos", type=Path, required=True)
    p.add_argument("--socket", required=True)
    p.add_argument("--model", required=True)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--want", type=int, default=50)
    p.add_argument("--short", action="store_true", help="describe in one sentence, which leaves more to the writer")
    p.add_argument("--workers", type=int, default=6)
    args = p.parse_args()
    language, ext = NAMES[args.lang]
    done = json.loads(args.out.read_text()) if args.out.exists() else []
    seen = {(q["repo"], q["file"], q["name"]) for q in done}

    def ask(text, **more):
        return gateway.ask(args.socket, "search", args.model, [{"role": "user", "content": text}], **more)

    def one(row):
        repo, file, f, code = row
        feedback, text = "", None
        for _ in range(3):
            try:
                text = " ".join(build.answer(ask((SHORT if args.short else DESCRIBE).format(code=code, feedback=feedback), reasoning_effort="off"))["description"].split())
            except (ValueError, KeyError, AttributeError):
                continue
            why = leak(text, f, code)
            if not why:
                break
            feedback, text = f"A previous attempt was refused because {why}.\n", None
        if not text:
            print("  no clean description", repo, file, f["name"], flush=True)
            return None
        said = ask(REWRITE.format(language=language, description=text, extra=EXTRA.get(args.lang, "")), reasoning_effort="off")
        block = re.search(r"```[^\n]*\n(.*?)```", said, re.S)
        code = block and block.group(1)
        if code and args.lang == "php" and not code.lstrip().startswith("<?"):
            code = "<?php\n" + code
        return block and {"bench": args.lang + "-short" * args.short, "repo": f"{args.lang}/{repo}", "file": file, "name": f["name"], "ext": ext,
                          "code": code, "description": text}

    rows = (r for r in choose(args.lang, args.dumps, args.repos, 4) if (f"{args.lang}/{r[0]}", r[1], r[2]["name"]) not in seen)
    with ThreadPoolExecutor(args.workers) as pool:
        while len(done) < args.want:
            batch = list(itertools.islice(rows, min(args.workers * 2, args.want - len(done))))
            if not batch:
                break
            done += [q for q in pool.map(one, batch) if q]
            args.out.write_text(json.dumps(done, indent=1, ensure_ascii=False) + "\n")
    print(args.lang, len(done), flush=True)


if __name__ == "__main__":
    main()
