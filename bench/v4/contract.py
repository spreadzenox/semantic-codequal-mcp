#!/usr/bin/env python3
"""The contract of a complete language (docs/research/v4-plan.md), one row per language.

    contract.py <repositories> <binaries> <work> [--halves dev sealed] [--pair <report of train_pair.py, results/pair.txt>]
                [--unread <questions.json> <their repositories>] [--votes <report of votes.py>] [--seconds 90]

<repositories> is the folder of `corpus.py fetch`: every half of it that is there is measured, `dev/` that anyone
may read while building and `sealed/` that only the judge opens. `dev/` itself can be given: that half alone.
<binaries> holds `sci` and the examples uast, fuzz, resolve_bench, names, search_bench and runs. What each says is
kept in <work>, file names of the sealed half included, and not asked again: <work> is not for publication.
results/contract.json has the counts of each half and of both, without a name; results/contract.md has both together.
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
         "c": "C", "cpp": "C++", "csharp": "C#", "ruby": "Ruby", "php": "PHP", "swift": "Swift"}
EXT = {"python": ".py", "typescript": ".ts", "javascript": ".js", "go": ".go", "rust": ".rs", "c": ".c", "cpp": ".cpp", "csharp": ".cs", "ruby": ".rb", "php": ".php", "swift": ".swift"}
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


def damaged(bins, root, files, seconds):
    """Files cut, spliced and swapped, in a random order: each once, or more often where there are few."""
    return out([bins / "fuzz", root, seconds, 1 + 500 // files, 20261226])


# Seconds left to the reader of calls on one repository; ten together take under four minutes.
ENDLESS = 1200


def library_calls(bins, repos, work, lang):
    """How often each library function is the target of a call. A repository that stops the resolver, or that it never finishes, is counted and left out."""
    dumps = work / "dumps"
    asked, rows, crashed, endless = collections.Counter(), [], 0, 0
    for repo in repos:
        shutil.rmtree(dumps, ignore_errors=True)
        dumps.mkdir()
        try:
            p = subprocess.run([str(bins / "resolve_bench"), "--lang", lang, "--dump", f"{dumps}/{{}}.jsonl", str(repo)], capture_output=True, timeout=ENDLESS)
        except subprocess.TimeoutExpired:
            endless += 1
            continue
        said = re.search(rb"^ALL \(1\) +(\d+) +([\d.]+)%", p.stdout, re.M)
        if p.returncode == 101:
            crashed += 1
            continue
        if p.returncode or not said:
            raise SystemExit(f"{repo}: exit {p.returncode}\n{p.stderr.decode(errors='replace')[-800:]}")
        rows.append((int(said[1]), float(said[2])))
        for file in dumps.iterdir():
            for line in file.open():
                call = json.loads(line)
                if call["answer"] in ("Library", "Observed"):
                    for t in call["targets"][:1]:
                        if t.get("library"):
                            asked[(t["name"], t.get("file") or "")] += 1
    shutil.rmtree(dumps)
    return json.dumps({"all": sum(n for n, _ in rows), "exact": round(sum(n * share / 100 for n, share in rows)), "crashed": crashed, "endless": endless, "calls": [[*k, n] for k, n in asked.most_common()]})


def product(bins, repos, work, lang):
    """The commands on the smallest repository, and the exit codes that differ from what they promise."""
    def sources(root):
        """Tests, generated bundles and manifests aside."""
        return [p for p in root.rglob(f"*{EXT[lang]}") if p.is_file() and p.stat().st_size < 60_000
                and not re.search(r"test|spec|dist|vendor|\.min\.|/\.|^(Package|Project)\.swift", str(p.relative_to(root)))]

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
    # The file with the most calls and definitions, tests last: `check` only counts what is new there.
    file = max(sources(tree), key=lambda p: ("test" not in p.relative_to(tree).as_posix().lower(), p.read_bytes().count(b"(")))
    sci("find a draft", 0, "find", "--code", file, "--path", file.relative_to(tree))
    shutil.copyfile(file, file.with_name(f"again_{file.name}"))
    said = sci("check, a file copied", 1, "check")
    sci("duplicates", 0, "duplicates")
    name = re.search(r"repeats \S+ +(\S+)", said)
    sci("callers", 0, "callers", name[1] if name else "main")
    sci("hook", 0, "hook", stdin=json.dumps({"session_id": "a", "prompt": "add a function that reads a value"}).encode())
    sci("a wrong command", 2, "find")
    return json.dumps({"repo": repo.name, "copied": str(file.relative_to(tree)), "check": said[:400], "steps": steps})


def slow(bins, repos, work, lang):
    """How many places `sci slow` tells, by default and with `--all`. Not whether they are right."""
    home, said = work / "slow", collections.Counter()
    for repo in repos:
        shutil.rmtree(home, ignore_errors=True)
        env = {**os.environ, "HOME": str(home), "XDG_CACHE_HOME": str(home)}
        for name, more in (("told", []), ("with --all", ["--all"])):
            found = json.loads(out([bins / "sci", "--repo", repo, "slow", "--json", *more], code=(0, 1), env=env))["found"]
            said[name] += len(found)
            said[f"{name}, repositories"] += bool(found)
    shutil.rmtree(home, ignore_errors=True)
    return json.dumps(said)


def cost(lang):
    """What stands behind point 8 in one language: read from the sources and from the last blind reading of alerts."""
    slow_, shared = HERE / "../../crates/sci-slow", {"typescript": "javascript", "c": "rust", "cpp": "rust", "swift": "rust"}
    timed = {".js": "javascript", ".cs": "csharp", ".go": "go", ".php": "php", ".py": "python", ".rb": "ruby", ".rs": "rust"}
    timed = {timed[p.suffix] for p in (slow_ / "calibrate").iterdir()}
    cases = {name for p in (slow_ / "tests/cases").rglob(f"*{EXT[lang]}") for name in re.findall(r"\b_?(?:get)?_?yes\w*", p.read_text(), re.I)}
    read = json.loads((HERE / "results/slow.json").read_text())["read before"]["of the output of then"]["by language"].get(lang, {"read": 0, "useful": 0})
    return {"times of the basic operations": "measured on its runtime" if lang in timed else f"those of {LANGS[shared[lang]]}", "functions of the tests that must be told": len(cases), "alerts read blind": read["read"], "useful": read["useful"]}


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
    if lang == "swift":
        return bool(file) and not file.startswith(("XCTest/", "Testing/"))
    return bool(file) and "." not in file.split("/")[0] if lang == "go" else bool(file)


def ends(name):
    """`Path.join` and `join`; a constructor goes by the name of its class."""
    # `std::string` is declared as `basic_string`.
    name = re.sub(r"\bbasic_(?=string|[io]?f?stream|regex)", "", name)
    name = re.sub(r"\.(__init__|__new__|__construct|initialize|init|new|new\(\)|\(\))$", "", name).replace("[T]", "slice")
    parts = [p for p in re.split(r"[.:#/]+", re.sub(r"(?<=\w)Constructor\b", "", name).lower()) if p]
    return ".".join(parts[-2:]), parts[-1] if parts else ""


def described(name, file, known):
    """By name: the class that declares a method is not always the one its documentation is under."""
    both, own = ends(name)
    around = both.rsplit(".", 1)[0]
    # A module, every type (`T` in Rust), or what Go embeds (`testing.common`).
    module = {"builtins", "builtin", "std", "core", "alloc", "kernel", "t", own, *re.split("[./]", file.lower())}
    return both in known or own in known and (around in module or file.endswith(".go") and name.split(".")[-2:-1] == [around])


HALVES = ("dev", "sealed")


def searched(bins, root, files):
    """`{long|short: [questions, found in the first five]}`, a draft given."""
    return out([bins / "search_bench", root, *files], stream="stderr")


def first_five(text, lang):
    ranks = {bench: list(map(int, rest.replace("|", " ").split())) for bench, rest in re.findall(rf"^({lang}(?:-short)?) +([\d |]+)$", text, re.M)}
    return {"short" if bench.endswith("-short") else "long": [r[0], r[5]] for bench, r in ranks.items()}


def measure(args, lang, half, root, names):
    """The counts of one half: numbers only."""
    bins, work = args.binaries, args.work / half
    work.mkdir(exist_ok=True)
    at = lambda step: work / f"{lang}-{step}"
    kin = {r["repo"].replace("/", "__") for r in json.loads((HERE / "corpus.json").read_text())[lang] if r["split"] == half}
    repos = sorted(p for p in (root / lang).iterdir() if p.name in kin)
    print(lang, half, len(repos), flush=True)
    index = json.loads(kept(at("index.json"), lambda: reading(bins, repos, work, lang)))
    tree = json.loads(kept(at("tree.json"), lambda: out([bins / "uast", "check", *repos])))
    again = json.loads(kept(at("again.json"), lambda: out([bins / "uast", "check", *repos])))
    fuzz = kept(at("fuzz.txt"), lambda: damaged(bins, root / lang, index["files"], args.seconds))
    calls = json.loads(kept(at("calls.json"), lambda: library_calls(bins, repos, work, lang)))
    runs = json.loads(kept(at("runs.json"), lambda: out([bins / "runs", FUNCTIONS, *repos])))
    used = json.loads(kept(at("product.json"), lambda: product(bins, repos, work, lang)))
    costly = json.loads(kept(at("slow.json"), lambda: slow(bins, repos, work, lang)))
    # Questions were only written on the half that may be read.
    questions = [HERE / "search" / f"{lang}{size}.json" for size in ("", "-short")] if half == "dev" else []
    found = first_five(kept(at("search.txt"), lambda: searched(bins, root, questions)), lang) if questions else {}

    not_read = {k: n for k, n in index["skipped"].items() if k not in ("Vendored", "Generated")}
    asked = [(name, file, n) for name, file, n in calls["calls"] if standard(lang, name, file)]
    known = names[PACK.get(lang, lang)]
    return {
        "repositories": len(repos), "files": index["files"], "not read": not_read, "crashes": tree["panics"] + index["skipped"].get("Failed", 0),
        "trees": tree["files"], "trees without an unread zone": round(tree["files_fully_read"] * tree["files"]), "invalid trees": tree["contract_faults"],
        "same twice": tree["digest"] == again["digest"] and not tree["unstable"],
        "damaged files": int(re.search(r"(\d+) damaged files read", fuzz)[1]), "damaged, crashes": sum(x.startswith("BAD") for x in fuzz.splitlines()),
        "damaged, slow": sum(x.startswith("SLOW") for x in fuzz.splitlines()),
        "repositories whose calls crash": calls["crashed"], "repositories whose calls never end": calls.get("endless", 0), "calls": calls["all"], "calls, exact target": calls["exact"],
        "standard calls": sum(n for *_, n in asked), "standard calls described": sum(n for name, file, n in asked if described(name, file, known)),
        "questions": found, "run": runs["tried"], "run, two results at least": runs["said"].get("equal", 0), "run, the same text": runs["said"].get("same", 0),
        "slow places told": costly["told"], "slow places told with --all": costly["with --all"],
        "commands": len(used["steps"]), "commands wrong": sorted(name for name, (code, want, _) in used["steps"].items() if code != want),
    }


def together(halves):
    """Counts of several halves added; what is true of all."""
    total = {}
    for key, first in halves[0].items():
        values = [h[key] for h in halves]
        if isinstance(first, bool):
            total[key] = all(values)
        elif isinstance(first, dict):
            total[key] = dict(sum((collections.Counter(v) for v in values), collections.Counter())) if key == "not read" else next((v for v in values if v), {})
        else:
            total[key] = sum(values[1:], values[0])
    return total


def row(lang, n, scores, unread, votes):
    listed = n["files"] + sum(k for why, k in n["not read"].items() if why != "NotText")
    share = lambda part, whole, digits=1: percent(n[part], n[whole], digits)
    five = lambda found, size: percent(found[size][1], found[size][0], 0) if size in found else NONE
    score = lambda title: f"{scores[title][0]:.3f}" if title in scores else NONE
    new = [sum(x) for x in zip(*unread.values())] if unread else None
    return [
        LANGS[lang], n["repositories"], n["files"], n["crashes"] + n["repositories whose calls crash"] + n["repositories whose calls never end"], percent(n["files"], listed, 2), sum(n["not read"].values()), share("trees without an unread zone", "trees"),
        f"{n['damaged files']}: {n['damaged, crashes']}" + (f", {n['damaged, slow']} slow" if n["damaged, slow"] else ""),
        percent(n["trees"] - n["invalid trees"], n["trees"], 2), "yes" if n["same twice"] else "NO",
        f"{share('calls, exact target', 'calls')} of {n['calls']:,}", share("standard calls described", "standard calls"),
        five(n["questions"], "long"), five(n["questions"], "short"), f"{new[1]} of {new[0]}" if new else NONE, score("rules"), score("model"),
        f"{votes['rules']:.2f}, {votes['told']:.2f} ({votes['pairs']} pairs)" if votes else NONE,
        share("run, two results at least", "run", 0), share("run, the same text", "run", 0),
        f"{n['slow places told']} ({n['slow places told with --all']})",
        f"{n['commands'] - len(n['commands wrong'])} of {n['commands']}" + (f" ({', '.join(n['commands wrong'])})" if n["commands wrong"] else ""),
    ]


HEAD = ["Language", "Repos", "Files", "1. Crashes", "Files read", "Named as not read", "Files without an unread zone", "Damaged files: crashes",
        "2. Valid trees", "Same twice", "3. Exact target", "4. Standard calls whose function is described", "5. First five, long", "First five, short", "First five, never read",
        "6. Rules", "Model", "Rules, told, by votes on the sealed half", "7. Compared with itself: run, two results at least", "The same text, no more seen", "8. Places told by `sci slow` (with `--all`), not read", "9. Commands as expected"]

NOTES = """Twenty repositories per language, the ten that may be read while building and the ten that only the judge opens; each half apart in `contract.json`. Rules and verdicts: "The contract on twenty repositories" in `PROTOCOL.md`.

Column 4 in C++: what is not described is what the pack leaves out on purpose, because no agent needs to be told: constructors, `begin`, `end`, `size`, `push_back`, `c_str`.
In C it is mostly `assert`: 6,504 of the 8,189 calls whose function is not described.

Column 5: long and short questions are on the first half; "never read" are questions on other repositories, two a language and one in JavaScript, both lengths together. No question exists on the sealed half. In PHP two drafts of 26 are not counted, because sci read no function in them.

Column 6: rules and model on repositories left out of the training; then, on the sealed half, average precision of the rules and of the chance that sci tells, on pairs that two models voted on. JavaScript has too few of these.

Column 7: each function is compared with itself. The first figure counts those that were run and gave at least two different results, so that "same results" means something. For the others sci only says that the text is the same: too little was seen, or the function could not be run.

Column 8: no catalogue of the cost of library functions exists, so none was checked. `sci slow` runs a function on growing inputs and counts its work; the table below says what turns these counts into time, what is tested, and what was read of its output, in the last blind reading. The places told on these repositories were not read.
"""


def main():
    p = argparse.ArgumentParser()
    for name in ("repositories", "binaries", "work"):
        p.add_argument(name, type=lambda s: Path(s).expanduser().resolve())
    p.add_argument("--halves", nargs="+", choices=HALVES, default=HALVES)
    p.add_argument("--pair", type=Path, default=HERE / "results/pair.txt")
    p.add_argument("--unread", type=Path, nargs=2, help="questions on repositories nobody had read (rivals/unseen.py), and the folder of these")
    p.add_argument("--votes", type=Path, default=HERE / "results/votes.json")
    p.add_argument("--about", default="", help="which program each column comes from, said under the table")
    p.add_argument("--seconds", type=int, default=90, help="for the damaged files of a language, each half")
    args = p.parse_args()
    args.work.mkdir(parents=True, exist_ok=True)
    packed = sorted((HERE / "../../crates/sci-libs/std").glob("*.bin"))
    names = collections.defaultdict(set)
    for line in kept(args.work / "names.jsonl", lambda: out([args.binaries / "names", *packed])).splitlines():
        path, name, described = json.loads(line)
        if described:
            names[Path(path).stem].update(ends(name))
    pairs = model(args.pair)
    given = args.repositories
    roots = {h: given / h for h in args.halves if (given / h).is_dir()} or {"dev": given}
    votes = json.loads(args.votes.read_text())["by language"] if args.votes.exists() else {}
    unread = {}
    if args.unread:
        questions = [{**q, "bench": q["lang"] + ("-short" if q["size"] == "short" else ""), "description": q["words"]} for q in json.loads(args.unread[0].read_text())]
        (args.work / "unread.json").write_text(json.dumps(questions))
        text = kept(args.work / "unread.txt", lambda: searched(args.binaries, args.unread[1].resolve(), [args.work / "unread.json"]))
        unread = {lang: first_five(text, lang) for lang in LANGS}
        repositories = {lang: len({q["repo"] for q in questions if q["lang"] == lang}) for lang in LANGS}
    whole, rows = {}, []
    for lang in LANGS:
        halves = {h: measure(args, lang, h, root, names) for h, root in roots.items() if (root / lang).is_dir()}
        if halves:
            both = together(list(halves.values()))
            whole[LANGS[lang]] = {**halves, "together": both, "questions never read": {**unread[lang], "repositories": repositories[lang]} if unread else None, "votes": votes.get(lang), "cost": cost(lang)}
            rows.append(row(lang, both, pairs.get(lang, {}), unread.get(lang), votes.get(lang)))
    table = ["| " + " | ".join(map(str, r)) + " |" for r in [HEAD, ["---"] * len(HEAD), *rows]]
    to = HERE / "results/contract.md"
    to.parent.mkdir(exist_ok=True)
    costs = [["Language", *cost("go")], ["---"] * 5, *([name, *x["cost"].values()] for name, x in whole.items())]
    to.write_text("\n".join(table) + "\n\n" + (args.about + "\n\n" if args.about else "") + NOTES + "\n" + "\n".join("| " + " | ".join(map(str, r)) + " |" for r in costs) + "\n")
    to.with_suffix(".json").write_text(json.dumps({"program": args.about, "halves": list(roots), "languages": whole}, indent=1) + "\n")
    print(to.read_text())


if __name__ == "__main__":
    main()
