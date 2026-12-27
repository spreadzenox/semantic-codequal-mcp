#!/usr/bin/env python3
"""The contract of a complete language (docs/research/v4-plan.md), one row per language.

    contract.py <repositories> <binaries> <work> [--pair <report of train_pair.py, results/pair.txt>]

<repositories> is `dev/` of corpus.py: the sealed half is never opened. <binaries> holds
`sci` and the examples uast, fuzz, resolve_bench, names, search_bench and runs. What each
says is kept in <work>, and not asked again. The table goes to results/contract.md.
"""
import argparse
import collections
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).parent
LANGS = {"python": "Python", "typescript": "TypeScript", "javascript": "JavaScript", "go": "Go", "rust": "Rust",
         "c": "C", "cpp": "C++", "csharp": "C#", "ruby": "Ruby", "php": "PHP"}
EXT = {"python": ".py", "typescript": ".ts", "javascript": ".js", "go": ".go", "rust": ".rs", "c": ".c", "cpp": ".cpp", "csharp": ".cs", "ruby": ".rb", "php": ".php"}
PACK = {"javascript": "typescript", "cpp": "c"}
NONE = "not measured"
FUNCTIONS = 1500


def out(command, code=(0,), stream="stdout", **more):
    p = subprocess.run([str(c) for c in command], stdout=subprocess.PIPE, stderr=subprocess.PIPE, **more)
    if p.returncode not in code:
        raise SystemExit(f"{command}: exit {p.returncode}\n{p.stderr.decode(errors='replace')[-800:]}")
    return getattr(p, stream).decode(errors="replace")


def kept(path, make):
    if not path.exists():
        text = make()
        path.write_text(text)
    return path.read_text()


def reading(bins, repos, work, lang):
    """Files listed and named as not read, by the index of each repository."""
    total, skipped = collections.Counter(), collections.Counter()
    for repo in repos:
        cache = work / "cache"
        shutil.rmtree(cache, ignore_errors=True)
        copy = work / "tree"
        shutil.rmtree(copy, ignore_errors=True)
        shutil.copytree(repo, copy, symlinks=True)
        said = json.loads(out([bins / "sci", "--repo", copy, "index", "--json"], env={**os.environ, "HOME": str(work), "XDG_CACHE_HOME": str(cache)}))
        total["files"] += said["files"]
        for why, n, _ in said["skipped"]:
            skipped[why] += n
    return json.dumps({"files": total["files"], "skipped": skipped})


def damaged(bins, root, files):
    """Files cut, spliced and swapped, in a random order: each once, or more often where there are few."""
    return out([bins / "fuzz", root, 90, 1 + 500 // files, 20261226])


def library_calls(bins, repos, work, lang):
    """How often each library function is the target of a call."""
    dumps = work / "dumps"
    shutil.rmtree(dumps, ignore_errors=True)
    dumps.mkdir()
    table = out([bins / "resolve_bench", "--lang", lang, "--dump", f"{dumps}/{{}}.jsonl", *repos])
    asked = collections.Counter()
    for file in dumps.iterdir():
        for line in file.open():
            call = json.loads(line)
            if call["answer"] in ("Library", "Observed"):
                for t in call["targets"][:1]:
                    if t.get("library"):
                        asked[(t["name"], t.get("file") or "")] += 1
    shutil.rmtree(dumps)
    return json.dumps({"table": table, "calls": [[*k, n] for k, n in asked.most_common()]})


def product(bins, repos, work, lang):
    """The commands on the smallest repository, and the exit codes that differ from what they promise."""
    def sources(root):
        """Tests and generated bundles aside."""
        return [p for p in root.rglob(f"*{EXT[lang]}") if p.is_file() and p.stat().st_size < 60_000
                and not re.search(r"test|spec|dist|vendor|\.min\.|/\.", str(p.relative_to(root)))]

    repo = min((r for r in repos if len(sources(r)) > 2), key=lambda r: sum(p.stat().st_size for p in r.rglob("*") if p.is_file()))
    home, tree = work / "home", work / "small"
    for d in (home, tree):
        shutil.rmtree(d, ignore_errors=True)
    home.mkdir()
    shutil.copytree(repo, tree, symlinks=True)
    env = {**os.environ, "HOME": str(home), "XDG_CACHE_HOME": str(home / "cache")}
    git = ["git", "-C", tree, "-c", "user.name=t", "-c", "user.email=t@t"]
    out([*git, "init", "-q"]), out([*git, "add", "-Af"]), out([*git, "commit", "-qm", "one"])
    steps = {}

    def sci(name, want, *args, stdin=b""):
        p = subprocess.run([str(bins / "sci"), "--repo", str(tree), *map(str, args)], input=stdin, capture_output=True, env=env, timeout=300)
        steps[name] = [p.returncode, want, p.stderr.decode(errors="replace")[-200:]]
        return p.stdout.decode(errors="replace")

    sci("init", 0, "init", "claude")
    out([*git, "add", "-A"]), out([*git, "commit", "-qm", "init", "--allow-empty"])
    sci("check, nothing new", 0, "check")
    sci("find", 0, "find", "read", "or", "write", "a", "value")
    # The file with the most calls and definitions.
    file = max(sources(tree), key=lambda p: p.read_bytes().count(b"("))
    sci("find a draft", 0, "find", "--code", file, "--path", file.relative_to(tree))
    shutil.copyfile(file, file.with_name(f"again_{file.name}"))
    said = sci("check, a file copied", 1, "check")
    sci("duplicates", 0, "duplicates")
    name = re.search(r"repeats \S+ +(\S+)", said)
    sci("callers", 0, "callers", name[1] if name else "main")
    sci("hook", 0, "hook", stdin=json.dumps({"session_id": "a", "prompt": "add a function that reads a value"}).encode())
    sci("a wrong command", 2, "find")
    return json.dumps({"repo": repo.name, "copied": str(file.relative_to(tree)), "check": said[:400], "steps": steps})


def model(report):
    """Average precision of the rules and of the model, by language."""
    found, title = {}, ""
    for line in (report.read_text() if report else "").splitlines():
        row = re.match(r"(\w+) +(\d+) +(\d+) ([\d.]+) ", line)
        if row and row[1] in LANGS:
            found.setdefault(row[1], {})[title] = (float(row[4]), int(row[2]))
        elif not row and line and not line.startswith(" "):
            title = line.split(",")[0].split(":")[0] if "never" not in line or "repository" in line else "other"
    return found


def percent(part, whole, digits=1):
    return f"{100 * part / whole:.{digits}f} %" if whole else NONE


def standard(lang, name, file):
    """Whether a target comes with the language; a package, a framework of tests or a keyword does not."""
    if lang == "python":
        return name.split(".")[0] in sys.stdlib_module_names or name.startswith("builtins.")
    first = {"typescript": ("lib/", "node/"), "javascript": ("lib/", "node/"), "rust": ("core/", "alloc/", "std/"),
             "csharp": "Microsoft.NETCore.App.Ref/", "ruby": ("core/", "stdlib/")}
    if lang in first:
        return file.startswith(first[lang])
    return bool(file) and "." not in file.split("/")[0] if lang == "go" else bool(file)


def ends(name):
    """`Path.join` and `join`; a constructor goes by the name of its class."""
    # `std::string` is declared as `basic_string`.
    name = re.sub(r"\bbasic_(?=string|[io]?f?stream|regex)", "", name)
    name = re.sub(r"\.(__init__|__new__|__construct|initialize|new|new\(\)|\(\))$", "", name).replace("[T]", "slice")
    parts = [p for p in re.split(r"[.:#/]+", re.sub(r"(?<=\w)Constructor\b", "", name).lower()) if p]
    return ".".join(parts[-2:]), parts[-1] if parts else ""


def described(name, file, known):
    """By name: the class that declares a method is not always the one its documentation is under."""
    both, own = ends(name)
    around = both.rsplit(".", 1)[0]
    # A module, every type (`T` in Rust), or what Go embeds (`testing.common`).
    module = {"builtins", "builtin", "std", "core", "alloc", "kernel", "t", own, *re.split("[./]", file.lower())}
    return both in known or own in known and (around in module or file.endswith(".go") and name.split(".")[-2:-1] == [around])


def row(args, lang, names, pairs):
    work, bins = args.work, args.binaries
    at = lambda step: work / f"{lang}-{step}"
    root = args.repositories / lang
    dev = {r["repo"].replace("/", "__") for r in json.loads((HERE / "corpus.json").read_text())[lang] if r["split"] == "dev"}
    repos = sorted(p for p in root.iterdir() if p.name in dev)
    print(lang, len(repos), flush=True)
    index = json.loads(kept(at("index.json"), lambda: reading(bins, repos, work, lang)))
    tree = json.loads(kept(at("tree.json"), lambda: out([bins / "uast", "check", *repos])))
    again = json.loads(kept(at("again.json"), lambda: out([bins / "uast", "check", *repos])))
    fuzz = kept(at("fuzz.txt"), lambda: damaged(bins, root, index["files"]))
    calls = json.loads(kept(at("calls.json"), lambda: library_calls(bins, repos, work, lang)))
    questions = [HERE / "search" / f"{lang}{half}.json" for half in ("", "-short")]
    search = kept(at("search.txt"), lambda: out([bins / "search_bench", args.repositories, *questions], stream="stderr"))
    runs = json.loads(kept(at("runs.json"), lambda: out([bins / "runs", FUNCTIONS, *repos])))
    used = json.loads(kept(at("product.json"), lambda: product(bins, repos, work, lang)))

    not_read = {k: n for k, n in index["skipped"].items() if k not in ("Vendored", "Generated")}
    read = re.search(r"(\d+) damaged files read", fuzz)[1]
    bad = sum(line.startswith("BAD") for line in fuzz.splitlines())
    slow = sum(line.startswith("SLOW") for line in fuzz.splitlines())
    all_calls = re.search(r"^ALL \(\d+\) +(\d+) +([\d.]+)%", calls["table"], re.M)
    asked = [(name, file, n) for name, file, n in calls["calls"] if standard(lang, name, file)]
    known = names[PACK.get(lang, lang)]
    said = sum(n for name, file, n in asked if described(name, file, known))
    ranks = {bench: list(map(int, rest.replace("|", " ").split()))
             for bench, rest in re.findall(rf"^({lang}(?:-short)?) +([\d |]+)$", search, re.M)}
    first = lambda bench, i: percent(ranks[bench][i], ranks[bench][0], 0) if bench in ranks else NONE
    scores = pairs.get(lang, {})
    score = lambda title: f"{scores[title][0]:.3f}" if title in scores else NONE
    wrong = [name for name, (code, want, _) in used["steps"].items() if code != want]
    return [
        LANGS[lang], len(repos), index["files"], tree["panics"] + index["skipped"].get("Failed", 0),
        percent(index["files"], index["files"] + sum(n for k, n in not_read.items() if k != "NotText"), 2), sum(not_read.values()), percent(tree["files_fully_read"], 1), f"{read}: {bad}" + (f", {slow} slow" if slow else ""),
        percent(tree["files"] - tree["contract_faults"], tree["files"], 2), "yes" if tree["digest"] == again["digest"] and not tree["unstable"] else "NO",
        f"{all_calls[2]} % of {int(all_calls[1]):,}", percent(said, sum(n for *_, n in asked)),
        first(lang, 5), first(f"{lang}-short", 5), score("rules"), score("model"),
        percent(runs["said"].get("equal", 0), runs["tried"], 0), percent(runs["said"].get("same", 0), runs["tried"], 0),
        f"{len(used['steps']) - len(wrong)} of {len(used['steps'])}" + (f" ({', '.join(wrong)})" if wrong else ""),
    ]


HEAD = ["Language", "Repos", "Files", "1. Crashes", "Files read", "Named as not read", "Files without an unread zone", "Damaged files: crashes",
        "2. Valid trees", "Same twice", "3. Exact target", "4. Standard calls whose function is described", "5. First five, long", "First five, short",
        "6. Rules", "Model", "7. Compared with itself: run, two results at least", "The same text, no more seen", "9. Commands as expected"]

NOTES = """Column 4 in C++: what is not described is what the pack leaves out on purpose, because no agent needs to be told: constructors, `begin`, `end`, `size`, `push_back`, `c_str`.

Column 7: each function is compared with itself. The first figure counts those that were run and gave at least two different results, so that "same results" means something. For the others sci only says that the text is the same: too little was seen, or the function could not be run.
"""


def main():
    p = argparse.ArgumentParser()
    for name in ("repositories", "binaries", "work"):
        p.add_argument(name, type=lambda s: Path(s).expanduser().resolve())
    p.add_argument("--pair", type=Path, default=HERE / "results/pair.txt")
    args = p.parse_args()
    args.work.mkdir(parents=True, exist_ok=True)
    packed = sorted((HERE / "../../crates/sci-libs/std").glob("*.bin"))
    names = collections.defaultdict(set)
    for line in kept(args.work / "names.jsonl", lambda: out([args.binaries / "names", *packed])).splitlines():
        path, name, described = json.loads(line)
        if described:
            names[Path(path).stem].update(ends(name))
    pairs = model(args.pair)
    rows = [row(args, lang, names, pairs) for lang in LANGS if (args.repositories / lang).is_dir()]
    table = ["| " + " | ".join(map(str, r)) + " |" for r in [HEAD, ["---"] * len(HEAD), *rows]]
    to = HERE / "results/contract.md"
    to.parent.mkdir(exist_ok=True)
    to.write_text("\n".join(table) + "\n\n" + NOTES)
    print(to.read_text())


if __name__ == "__main__":
    main()
