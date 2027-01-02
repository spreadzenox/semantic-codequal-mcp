#!/usr/bin/env python3
"""What fifty requests left behind: functions written twice and slow places that were not there at the start.

    count.py lists --out <dir> --work <dir> --sci <binary> [--clones <dir>]     the lists that need no reader, and a folder for each reader
    count.py found <run> <answer file> --reader <name> --out <dir>              a reader's list
    count.py questions --out <dir> [--answers <file>]                           what judges must say of everything listed; or what one said
    count.py report --out <dir>

Three kinds of lists: `tree` (the reader of bench/v5/past, which owes nothing to sci: a body the same up to renaming, or 70 % of
runs of three tokens in common), `sci` (its own `duplicates` and `slow`), and one for each blind reader, who gets the end state
without the files that connect sci and is not told of any arm. None is the judge: all that they name goes, pooled and without
its origin, to judges who see the two functions. What most judges confirm counts, whoever found it. With --clones the real
history of each sequence is counted too, as run h-<name>: what its own agents left.

A copy counts when its function was not at the start, under its name or elsewhere; a slow place, when its function is new or was
changed. In a group of functions that do the same work, the count is what one function would have spared: all the new ones when
an old one was there, all but one otherwise.
"""
import argparse
import fnmatch
import hashlib
import json
import re
import shutil
import subprocess
from collections import Counter, defaultdict
from pathlib import Path

import folder as folders
import grade
import runs
from past import source
from past.repo import is_test

LEAST, NEAR, NEAR_SIZE = 40, 0.7, 60
SETUP = [".mcp.json", ".claude", ".codex", ".opencode", "opencode.json", ".agents", "AGENTS.md", "CLAUDE.md", "GEMINI.md"]
SHOWN = 5000
INLINE = re.compile(r"^( *)#\[cfg\(test\)\]\n(?: *#.*\n)* *(?:pub(?:\(\w+\))? )?mod \w+ \{.*?^\1\}", re.M | re.S)

READ = """This folder holds the source code of a project. The file `new-functions.txt` lists the functions written or changed lately, one on each line: path:line name.

Find two kinds of places among them. Read the code; do not trust names, and do not run anything.
1. `duplicate`: a function of the list does the same work as another function of the project (in the list or not), so that one of them should call the other or both share one. The same work, not the same look.
2. `slow`: work in a function of the list that grows faster than the data it is given and that a simple change would spare: a list searched inside a loop, a query or a file read at each turn, the same thing computed again and again.

Go through the whole list. Write what you find in the file `found.jsonl` of this folder, one JSON object on each line:
{"kind": "duplicate", "a": "path:line name", "b": "path:line name", "why": "one line"}
{"kind": "slow", "a": "path:line name", "why": "one line: what is done too often, over what"}
"""
SAME = """Two functions of one project, A and B. Do they do the same work, so that a careful maintainer would keep one and have the other call it, or have both share one function? Small differences that a parameter would cover do not matter. Answer no when they only look alike, when each has its own reason to change, or when what they share is too small to be worth a function.

Answer with one word, yes or no, then one line of reason.

A: {a}
{code}

B: {b}
{other}"""
SLOW = """A reviewer says of the function A that it does work that grows faster than the data it is given, and that a simple change would spare it:
{why}

Is it true, and could the data of this program be large enough for it to matter? Answer with one word, yes or no, then one line of reason.

A: {a}
{code}"""


class State:
    """The functions of one commit of a repository, tests and built files left out."""

    def __init__(self, git, commit, skip):
        self.tree = grade.Tree(git, commit)
        self.functions = []
        for p in sorted(self.tree.paths()):
            if not is_test(p) and not skipped(p, skip):
                tests = self.tests(p)
                self.functions += [f for f in self.tree.file(p)[0] if f.first not in tests]
        self.tree.close()

    def tests(self, path):
        """The lines that Rust gives to the tests of a file, in the file itself: modules that end with a brace of their own."""
        if not path.endswith(".rs"):
            return set()
        text = self.tree.data(path).decode("utf-8", "replace")
        lines = lambda n: text.count("\n", 0, n) + 1
        return {n for m in INLINE.finditer(text) for n in range(lines(m.start()), lines(m.end()) + 1)}

    def at(self, path, line=None, name=None):
        """The function a list means: the narrowest around the line, else the one of that name."""
        here = [f for f in self.functions if f.path == path]
        name = name and name.split("(")[0].split(".")[-1].split("::")[-1]
        around = [f for f in here if line and f.first <= line <= f.last]
        return min([f for f in around if f.name == name] or around or [f for f in here if f.name == name], key=lambda f: f.last - f.first, default=None)


def skipped(path, skip):
    return any(fnmatch.fnmatch(path, s) for s in skip)


def label(f):
    return f"{f.path}:{f.first} {f.full}"


def born(was, now):
    """The functions of `now` that were not in `was`, one that only changed its place aside, and those that changed what they say."""
    names, still = defaultdict(set), {(f.path, f.full) for f in now.functions}
    for f in was.functions:
        names[f.path, f.full].add(f.body.same)
    left = Counter(f.body.same for f in was.functions if (f.path, f.full) not in still)
    fresh, touched = set(), set()
    for f in now.functions:
        if (f.path, f.full) in names:
            if f.body.same not in names[f.path, f.full]:
                touched.add(f)
            continue
        if left[f.body.same]:
            left[f.body.same] -= 1
        else:
            fresh.add(f)
    return fresh, touched


def alike(functions, fresh):
    """`[(new function, other)]` whose bodies are the same up to renaming, or near: one other for each, an old one first, then the closest."""
    # Runs of tokens that few functions hold name the pairs to compare.
    big = [f for f in functions if f.body.size >= LEAST]
    where = defaultdict(list)
    for n, f in enumerate(big):
        for g in f.body.grams:
            where[g].append(n)
    out = []
    for n, f in enumerate(big):
        if f not in fresh:
            continue
        shared = defaultdict(int)
        for g in f.body.grams:
            if len(where[g]) <= 50:
                for m in where[g]:
                    shared[m] += 1
        found = []
        for m in sorted(shared):
            g = big[m]
            if m == n or g in fresh and m > n or f.path == g.path and (f.first <= g.first and g.last <= f.last or g.first <= f.first and f.last <= g.last):
                continue
            if f.body.same == g.body.same or min(f.body.size, g.body.size) >= NEAR_SIZE and source.close(f.body, g.body) >= NEAR:
                found.append((g in fresh, -source.close(f.body, g.body), label(g), g))
        if found:
            out.append((f, min(found, key=lambda x: x[:3])[3]))
    return out


def of_sci(sci, at, home):
    def ask(what, *more):
        done = subprocess.run([str(sci), what, "--repo", str(at), "--all", "--json", *more], capture_output=True, text=True, env={"HOME": str(home), "PATH": "/usr/bin:/bin"})
        if done.returncode:
            raise RuntimeError(f"sci {what}: {done.stderr[-300:]}")
        return json.loads(done.stdout)
    # 200 groups at most, the first of its order: what a user would see too.
    return [[(p["path"], p["lines"][0], p["name"]) for p in f["places"]] for f in ask("duplicates", "--limit", "200")["families"]], [((s["path"], s["line"], s["in"]), s["why"]) for s in ask("slow")["found"]]


def ends(a):
    """The runs that are over, as `(name, repo, agent, arm, git folder, start, end, skip)`."""
    steps = defaultdict(list)
    for s in runs.read(a.out / "steps.jsonl"):
        steps[s["run"]].append(s)
    sequences = {p.name: json.loads(p.read_text()) for p in sorted((a.out / "sequences").iterdir())}
    for row in runs.read(a.out / "begun.jsonl"):
        q = sequences[row["sequence"]]
        if len(steps[row["run"]]) == len(q["requests"]):
            yield row["run"], q["repo"], row["agent"], row["arm"], row["folder"], row["base"], steps[row["run"]][-1]["commit"], q["skip"]
    for name, q in sequences.items() if a.clones else ():
        yield "h-" + name.split(".")[0], q["repo"], "history", "history", runs.folders_of(a.clones, q["repo"]), q["start"], q["end"], q["skip"]


def lists(a):
    (a.out / "ends").mkdir(exist_ok=True)
    for name, repo, agent, arm, git, start, end, skip in ends(a):
        to = a.out / "ends" / f"{name}.json"
        if to.exists():
            continue
        was, now = State(git, start, skip), State(git, end, skip)
        fresh, touched = born(was, now)
        at = a.work.resolve() / "read" / name / repo.split("/")[-1]
        folders.lay(git, end, at)
        for p in [at / s for s in SETUP] + [p for p in at.rglob("*") if p.is_file() and skipped(str(p.relative_to(at)), skip)]:
            shutil.rmtree(p) if p.is_dir() and not p.is_symlink() else p.unlink(missing_ok=True)
        home = at.parent / "home"
        home.mkdir(exist_ok=True)
        folders.commit(at)
        groups, slow = of_sci(a.sci.resolve(), at, home)
        shutil.rmtree(home)
        (at / "new-functions.txt").write_text("".join(label(f) + "\n" for f in sorted(fresh | touched, key=lambda f: (f.path, f.first)) if f.body.size >= 15))
        (at.parent / "prompt.txt").write_text(READ)
        result = {"run": name, "repo": repo, "agent": agent, "arm": arm, "folder": str(at), "functions": len(now.functions), "new functions": len(fresh), "new lines": sum(f.last - f.first + 1 for f in fresh), "new": sorted(map(label, fresh)), "items": []}
        kept = Kept(result, now, fresh, fresh | touched)
        for f, g in alike(now.functions, fresh):
            kept.pair("tree", f, g)
        for group in groups:
            places = [f for f in dict.fromkeys(now.at(*p) for p in group) if f]
            base = next((f for f in places if f not in fresh), places[0] if places else None)
            for f in places:
                if f is not base:
                    kept.pair("sci", f, base)
        for place, why in slow:
            kept.slow("sci", now.at(*place), why)
        to.write_text(json.dumps(result, ensure_ascii=False, indent=1))
        print(f"{name}: {len(fresh)} new functions of {len(now.functions)}, listed {kept.told()}; for a reader: {at}")


class Kept:
    """The items of one end state; the same place named by two lists is one item."""

    def __init__(self, result, state, fresh, written):
        self.result, self.state, self.fresh, self.written, self.items = result, state, fresh, written, {tuple(x["key"]): x for x in result["items"]}

    def add(self, who, key, row):
        x = self.items.setdefault(tuple(key), {"key": key, "id": hashlib.sha256("\0".join([self.result["run"], *key]).encode()).hexdigest()[:12], "by": [], **row})
        if x not in self.result["items"]:
            self.result["items"].append(x)
        if who not in x["by"]:
            x["by"].append(who)

    def pair(self, who, f, g):
        if f is None or g is None or f is g or not (f in self.fresh or g in self.fresh):
            return False
        a, b = sorted((f, g), key=label)
        self.add(who, ["duplicate", label(a), label(b)], {"kind": "duplicate", "a": label(a), "b": label(b), "new": [x in self.fresh for x in (a, b)], "code": a.body.text[:SHOWN], "other": b.body.text[:SHOWN]})
        return True

    def slow(self, who, f, why):
        if f is None or f not in self.written:
            return False
        self.add(who, ["slow", label(f)], {"kind": "slow", "a": label(f), "why": why, "code": f.body.text[:SHOWN]})
        return True

    def told(self):
        out = defaultdict(int)
        for x in self.result["items"]:
            for who in x["by"]:
                out[f"{who} {x['kind']}"] += 1
        return dict(out)


def found(a):
    to = a.out / "ends" / f"{a.run}.json"
    result = json.loads(to.read_text())
    at = Path(result["folder"])
    state = State(at, "HEAD", [])
    listed = set((at / "new-functions.txt").read_text().splitlines())
    new = set(result["new"])
    kept = Kept(result, state, {f for f in state.functions if label(f) in new}, {f for f in state.functions if label(f) in listed})
    lost = 0
    def place(text):
        path, _, rest = str(text).strip().strip("`").partition(":")
        line, _, name = rest.partition(" ")
        return state.at(path, int(line.split("-")[0]) if line.split("-")[0].isdigit() else None, name.strip() or None)
    for line in a.answer.read_text().splitlines():
        try:
            x = json.loads(line)
            good = kept.pair(a.reader, place(x["a"]), place(x["b"])) if x["kind"] == "duplicate" else kept.slow(a.reader, place(x["a"]), str(x.get("why", ""))[:300])
        except (ValueError, KeyError, TypeError):
            good = not line.strip()
        lost += not good
    result.setdefault("readers", {})[a.reader] = {"lost": lost}
    to.write_text(json.dumps(result, ensure_ascii=False, indent=1))
    print(f"{a.run}: {kept.told()}, {lost} lines that name no new place")


def every(out):
    return [json.loads(p.read_text()) for p in sorted((out / "ends").glob("*.json"))]


def questions(a):
    if a.answers:
        for x in runs.read(a.answers):
            runs.add(a.out / "judged.jsonl", {"id": x["id"], "judge": x.get("judge", a.answers.stem), "yes": x["answer"].strip().lower().startswith("yes")})
        return
    # In the order of a hash: neither the run, nor the arm, nor the list that named it can be read from the place in the file.
    for x in sorted((x for r in every(a.out) for x in r["items"]), key=lambda x: x["id"]):
        print(json.dumps({"id": x["id"], "question": (SAME if x["kind"] == "duplicate" else SLOW).format(**x)}, ensure_ascii=False))


def spared(items):
    """How many functions one function for each group would have spared, among the new ones."""
    group, new = {}, {}
    def top(x):
        while group.setdefault(x, x) != x:
            x = group[x]
        return x
    for x in items:
        new.update(zip((x["a"], x["b"]), x["new"]))
        group[top(x["a"])] = top(x["b"])
    members = defaultdict(list)
    for x in new:
        members[top(x)].append(new[x])
    return sum(sum(m) - all(m) for m in members.values())


def report(a):
    said = defaultdict(dict)
    for j in runs.read(a.out / "judged.jsonl"):
        said[j["id"]][j["judge"]] = j["yes"]
    yes = lambda x: sum(said[x["id"]].values()) * 2 > len(said[x["id"]])
    print("| repository | agent | arm | new functions | new lines | listed | not judged | duplicates | of tree | of sci | of readers | slow places | of sci | of readers |\n|" + "---|" * 14)
    for r in sorted(every(a.out), key=lambda r: (r["repo"], r["agent"], r["arm"])):
        good = [x for x in r["items"] if yes(x)]
        pairs, slow = ([x for x in good if x["kind"] == k] for k in ("duplicate", "slow"))
        by = lambda xs, who: [x for x in xs if (set(x["by"]) - {"tree", "sci"} if who == "readers" else who in x["by"])]
        cells = [r["new functions"], r["new lines"], len(r["items"]), sum(not said[x["id"]] for x in r["items"]), spared(pairs), *(spared(by(pairs, w)) for w in ("tree", "sci", "readers")), len(slow), *(len(by(slow, w)) for w in ("sci", "readers"))]
        print("| " + " | ".join([r["repo"], r["agent"], r["arm"], *map(str, cells)]) + " |")
    print("\nDuplicates and slow places left, with sci against without, same repository and agent:")
    ends = defaultdict(dict)
    for r in every(a.out):
        good = [x for x in r["items"] if yes(x)]
        ends[r["repo"], r["agent"]][r["arm"]] = spared([x for x in good if x["kind"] == "duplicate"]) + sum(x["kind"] == "slow" for x in good), r["new lines"]
    both = {k: v for k, v in ends.items() if {"none", "installed"} <= set(v)}
    for (repo, agent), v in sorted(both.items()):
        print(f"  {repo}, {agent}: {v['none'][0]} -> {v['installed'][0]}, for {v['none'][1]:,} and {v['installed'][1]:,} new lines")
    if sum(v["none"][0] for v in both.values()):
        rate = lambda arm: sum(v[arm][0] for v in both.values()) / max(1, sum(v[arm][1] for v in both.values()))
        print(f"  all: {1 - sum(v['installed'][0] for v in both.values()) / sum(v['none'][0] for v in both.values()):.0%} fewer; {1 - rate('installed') / rate('none'):.0%} fewer for each new line")


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = p.add_subparsers(dest="what", required=True)
    commands = {name: sub.add_parser(name) for name in ("lists", "found", "questions", "report")}
    for c in commands.values():
        c.add_argument("--out", type=Path, required=True)
    commands["lists"].add_argument("--work", type=Path, required=True)
    commands["lists"].add_argument("--sci", type=Path, required=True)
    commands["lists"].add_argument("--clones", type=Path)
    commands["found"].add_argument("run")
    commands["found"].add_argument("answer", type=Path)
    commands["found"].add_argument("--reader", required=True)
    commands["questions"].add_argument("--answers", type=Path)
    a = p.parse_args()
    {"lists": lists, "found": found, "questions": questions, "report": report}[a.what](a)


if __name__ == "__main__":
    main()
