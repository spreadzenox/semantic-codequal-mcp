#!/usr/bin/env python3
"""From the candidates of `mine.py` to tasks with a request in plain words.

    build.py <split> <lang> --dumps <dir> --repos <dir> --socket <gateway> --model <name> --out <tasks.jsonl>
             [--want 10] [--per-repo 2] [--skip <file with task ids>]

A model that sees F and H writes the request, without naming H or saying that something like it
exists. The request must then pass two checks: a mechanical one (no name of H, no identifier or
rare word that only H contains) and a second reading by the model, in a new conversation, which
answers whether the request is enough to write F, whether it betrays H, and whether calling H is
what a developer who knows the repository would do. A candidate that fails three times is dropped.
"""
import argparse
import hashlib
import json
import random
import re
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import gateway
import mine

WORD = re.compile(r"[A-Za-z_$][\w$]*")

WRITE = """You prepare exercises from an open-source repository. Below, function F calls function H. The body of F will be removed and a developer will write it again from your request alone.

Write that request: one or two sentences (at most 60 words) saying what F must do and return, precisely enough to write it, INCLUDING the behaviour that F obtains from H, described as something F itself must do.
Rules:
- Never name H, its file, or its module. Never say or hint that a function, helper, utility or existing code can be used.
- Do not use identifiers taken from the body of F or H (no snake_case or camelCase words, no private names). You may use the parameter names of F and its own name.
- Plain English, imperative, about behaviour. Mention values, defaults or error cases only when a caller of F would notice them.

F, in {file}:
```
{original}
```
H, in {hfile}:
```
{helper}
```
{feedback}Answer with JSON only: {{"request": "..."}}"""

CHECK = """Function F of a repository has lost its body. A developer gets this signature and this request:

{signature}
REQUEST: {request}

The original body of F:
```
{original}
```
It calls H:
```
{helper}
```
Judge the exercise. Answer with JSON only:
{{"enough": true if a careful developer who can read the repository can write a correct F from the signature and the request,
 "betrays": true if the request names H, quotes a distinctive word of its name, or suggests that existing code should be used,
 "natural": true if H does a real piece of work that F needs, so that a developer who knows H would call it, and one who does not know it would have to write that piece again (false if H is only the next step of a pipeline, a UI screen, a class constructor, or cannot be written again without H's private state),
 "problem": "one short sentence, or empty"}}"""


def words_of(name):
    return [w.lower() for w in re.findall(r"[A-Z]+(?![a-z])|[A-Z]?[a-z]+|\d+", name)]


def stem(w):
    for end in ("ations", "ation", "ing", "ied", "ies", "ed", "es", "s", "e"):
        if w.endswith(end) and len(w) - len(end) >= 3:
            return w[: -len(end)]
    return w


def words(text):
    """Words of a name or of a sentence, without their endings."""
    return {stem(w) for w in words_of(text) if len(w) > 2}


def hard(c):
    """The helper is in another directory, and the name of F says nothing of its name."""
    h = c["helper"]
    return Path(h["file"]).parent != Path(c["file"]).parent and not words(h["function"].split(".")[-1]) & words(c["function"])


def leaks(request, c, common):
    """Why the request says too much, or None."""
    h = c["helper"]
    name = h["function"].split(".")[-1]
    said = {w.lower() for w in WORD.findall(request)}
    known = {w.lower() for w in WORD.findall(c["signature"])}
    if name.lower() in said - known:
        return "it names H"
    parts = [w for w in words_of(name) if len(w) > 2]
    flat = " ".join(w.lower() for w in re.findall(r"[A-Za-z]+", request))
    if len(parts) > 1 and " ".join(parts) in flat and " ".join(parts) not in " ".join(words_of(c["signature"])):
        return "it spells the name of H: " + " ".join(parts)
    if Path(h["file"]).name.lower() in request.lower():
        return "it names the file of H"
    for w in sorted(set(WORD.findall(request))):
        if w.lower() in known:
            continue
        compound = "_" in w.strip("_") or re.search(r"[a-z][A-Z]", w)
        if compound and re.search(r"(?<![\w$])" + re.escape(w) + r"(?![\w$])", h["source"] + c["original"]):
            return f"it uses the identifier {w}"
        if len(w) > 4 and common[w.lower()] <= 2 and w.lower() in {x.lower() for x in WORD.findall(h["source"])}:
            return f"the rare word {w} is found almost only in H"
    if c.get("hard"):
        both = words(name) & words(request)
        if both:
            return "it uses a word of the name of H: " + ", ".join(sorted(both))
    if re.search(r"\b(helper|utility|existing (code|function|implementation)|already (exists|provided)|reuse|built-in function of)\b", request, re.I):
        return "it hints at existing code"
    return None


def answer(text):
    found = re.search(r"\{.*\}", text, re.S)
    return json.loads(found.group()) if found else {}


def write(c, args, common, tag):
    feedback, tries = "", []
    for _ in range(3):
        said = gateway.ask(args.socket, tag, args.model, [{"role": "user", "content": WRITE.format(
            file=c["file"], original=c["original"][:9000], hfile=c["helper"]["file"], helper=c["helper"]["source"][:9000],
            feedback=feedback)}], reasoning_effort="off", temperature=0.4)
        try:
            request = " ".join(answer(said)["request"].split())
        except (ValueError, KeyError, AttributeError):
            continue
        why = leaks(request, c, common)
        if not why and len(request.split()) > 75:
            why = "it is too long"
        verdict = {}
        if not why:
            try:
                verdict = answer(gateway.ask(args.socket, tag, args.model, [{"role": "user", "content": CHECK.format(
                    signature=c["signature"], request=request, original=c["original"][:9000],
                    helper=c["helper"]["source"][:9000])}], reasoning_effort="low", temperature=0))
            except ValueError:
                continue
            if verdict.get("natural") is False:
                return None, "H is not a natural helper: " + str(verdict.get("problem"))
            if verdict.get("enough") and not verdict.get("betrays"):
                return request, None
            why = str(verdict.get("problem") or "it is not precise enough")
        tries.append(why)
        feedback = f'A previous attempt was refused: "{request}" because {why}. Write a better one.\n'
    return None, "; ".join(tries)


def order(rows, seed):
    """Cross-file helpers that somebody else already calls come first."""
    rng = random.Random(seed)
    rng.shuffle(rows)
    return sorted(rows, key=lambda c: (c["helper"]["distance"] is not None, c["helper"]["other_callers"] == 0, c["helper"]["method"]))


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("split", choices=["dev", "sealed"])
    p.add_argument("lang")
    p.add_argument("--dumps", type=Path, required=True)
    p.add_argument("--repos", type=Path, required=True)
    p.add_argument("--socket", required=True)
    p.add_argument("--model", required=True)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--want", type=int, default=10)
    p.add_argument("--per-repo", type=int, default=2)
    p.add_argument("--workers", type=int, default=6)
    p.add_argument("--hard", action="store_true", help="only helpers that are hard to find: see hard.py")
    p.add_argument("--drop", type=Path, help="ids refused by a reader, one per line")
    args = p.parse_args()
    corpus = {r["repo"].replace("/", "__"): r for r in json.loads((Path(__file__).parent / "corpus.json").read_text())[args.lang]}
    dropped = set(args.drop.read_text().split()) if args.drop and args.drop.exists() else set()
    kept = [json.loads(x) for x in args.out.read_text().splitlines()] if args.out.exists() else []
    kept = [t for t in kept if t["id"] not in dropped]
    log = args.out.with_suffix(".log")
    refused = {json.loads(x)["id"] for x in log.read_text().splitlines()} if log.exists() else set()
    pools, commons = {}, {}
    for dump in sorted(args.dumps.glob(f"{args.split}-{args.lang}-*.jsonl")):
        repo = dump.stem.split("-", 2)[2]
        root = args.repos / args.split / args.lang / repo
        rows = mine.candidates(dump, root, args.lang)
        if args.hard:
            large = sum((root / json.loads(x)["file"]).read_bytes().count(b"\n") for x in dump.open()) >= 20_000
            rows = [{**c, "hard": True} for c in rows if hard(c)] if large else []
        if rows:
            pools[repo] = order(rows, f"v4-{repo}")
            seen = Counter()
            for row in map(json.loads, dump.read_text().splitlines()):
                seen.update({w.lower() for w in WORD.findall((root / row["file"]).read_text(errors="replace"))})
            commons[repo] = seen
    print({k: len(v) for k, v in pools.items()}, flush=True)
    names = sorted(pools, key=lambda r: hashlib.sha256(r.encode()).hexdigest())

    def one(repo):
        """The next task this repository gives, if any."""
        mine_ = [t for t in kept if t["repo"] == corpus[repo]["repo"]]
        while pools[repo]:
            c = pools[repo].pop(0)
            h = c["helper"]["function"]
            ident = f"{args.lang}-{repo.split('__')[1].lower()}-{hashlib.sha256((c['file'] + c['function'] + h).encode()).hexdigest()[:6]}"
            if ident in dropped or ident in refused or any(
                    t["helper"]["function"] == h or (t["file"], t["function"]) == (c["file"], c["function"]) for t in mine_):
                continue
            try:
                request, why = write(c, args, commons[repo], "build")
            except RuntimeError as error:
                print("  error", ident, str(error)[:150], flush=True)
                return None
            if request:
                print("  kept", ident, flush=True)
                return {"id": ident, "split": args.split, "lang": args.lang, "repo": corpus[repo]["repo"], "commit": corpus[repo]["commit"],
                        **{k: c[k] for k in ("file", "function", "signature")}, "request": request,
                        "helper": {k: v for k, v in c["helper"].items() if k != "source"}, "original": c["original"],
                        "edits": c["edits"], "equivalents": [], "tests": None}
            with log.open("a") as f:
                f.write(json.dumps({"id": ident, "why": why}) + "\n")
            print("  refused", ident, why if args.split == "dev" else "", flush=True)
        return None

    # One task per repository and per turn, so that no repository dominates.
    with ThreadPoolExecutor(args.workers) as pool:
        for turn in range(1, 1 + max(args.per_repo, args.want)):
            if len(kept) >= args.want or not any(pools.values()):
                break
            if turn > args.per_repo:
                print("  more than", args.per_repo, "per repository", flush=True)
            due = [r for r in names if sum(t["repo"] == corpus[r]["repo"] for t in kept) < turn]
            due = due[: args.want - len(kept)] if turn > 1 else due
            kept += [t for t in pool.map(one, due) if t][: args.want - len(kept)]
            args.out.write_text("".join(json.dumps(t) + "\n" for t in kept))
    args.out.write_text("".join(json.dumps(t) + "\n" for t in kept))
    print(args.lang, args.split, len(kept), "tasks", flush=True)


if __name__ == "__main__":
    main()
