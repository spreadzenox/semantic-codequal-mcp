#!/usr/bin/env python3
"""Did the change use the function that was there, or write it again? Decided on two trees, without sci and without a model.

    grade.py <tasks.jsonl> <id> --base <git folder> --after <folder or commit> [--json]

`--base`: a git folder that holds the task's parent commit (or, in a run, the first commit). `--after`: a working copy, or a commit of it.
For each target of the task (what existed: E):

- `copy`: a function the change adds or edits holds E once more: its body up to renaming, half of its runs of three tokens
  in common, or seven tenths of E's inside a longer one;
- `reuse`: no such copy, and code that the change adds names E where that name can only mean E (its file, a file that imports it,
  its package or class), or E was moved or taken apart so that both the old and the new code use one function;
- `doubt`: nothing named, and a function a third alike, or one that holds four tenths of E: for a reader;
- `other`: nothing alike and nothing named: written otherwise, done with something else, or not done. For a reader too.

The task is a `copy` when one of its targets is, a `reuse` when at least one is and none is copied.
Needs the packages of `bench/v5/requirements.txt` and `bench/v5/past` (or its parent folder in SCI_PAST).
"""
import argparse
import json
import os
import re
import subprocess
import sys
from collections import Counter, defaultdict
from pathlib import Path

sys.path.insert(0, os.environ.get("SCI_PAST") or str(Path(__file__).resolve().parents[1]))
from past import repo as past_repo  # noqa: E402
from past import source  # noqa: E402

COPY, PART, DOUBT = 0.5, 0.7, 0.3
IMPORTS = re.compile(r"^(import|use_declaration|using_directive|preproc_include|namespace_use|package_)|^(import_statement|import_from_statement|import_declaration|import_spec)$")
READER = source.Reader()
BINDS = re.compile(r"assignment|declarator|let_declaration|parameter|var_spec|for_statement|for_in_statement")
ACCESS = {".", "?.", "&.", "::", "->", "?->", "!."}


class Tree:
    """The sources of one state of a repository: a commit, or a folder on disk."""

    def __init__(self, git, commit=None, folder=None):
        self.git, self.commit, self.folder = str(git), commit, folder and Path(folder)
        self.kept, self.names, self.blobs, self.batch = {}, None, {}, None

    def run(self, *args, **kw):
        return subprocess.run(["git", "-C", self.git, *args], capture_output=True, check=True, **kw).stdout

    def paths(self):
        if self.names is None:
            if self.folder:
                out = subprocess.run(["git", "-C", str(self.folder), "ls-files", "-z", "-c", "-o", "--exclude-standard"], capture_output=True, check=True).stdout
                self.names = {p for p in out.decode("utf-8", "replace").split("\0") if p and (self.folder / p).is_file()}
            else:
                rows = [row.partition("\t") for row in self.run("ls-tree", "-r", "-z", self.commit).decode("utf-8", "replace").split("\0") if row]
                self.blobs = {path: head.split()[2] for head, _, path in rows if head.split()[1] == "blob"}
                self.names = set(self.blobs)
            self.names = {p for p in self.names if source.language(p) and not past_repo.FOREIGN.intersection(p.split("/")[:-1]) and "journal" not in p.split("/")[:-1]}
        return self.names

    def close(self):
        if self.batch:
            self.batch.stdin.close()
            self.batch.stdout.close()
            self.batch.wait()
            self.batch = None

    def data(self, path):
        if path not in self.paths():
            return None
        if self.folder:
            return (self.folder / path).read_bytes()
        if self.batch is None:
            self.batch = subprocess.Popen(["git", "-C", self.git, "cat-file", "--batch"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.batch.stdin.write(self.blobs[path].encode() + b"\n")
        self.batch.stdin.flush()
        size = int(self.batch.stdout.readline().split()[2])
        return self.batch.stdout.read(size + 1)[:-1]

    def file(self, path):
        """`(functions, names used outside the imports, aliases)` of a file."""
        if path not in self.kept:
            data = self.data(path)
            if data is None:
                self.kept[path] = ([], Counter(), {}, frozenset())
            else:
                functions, words = READER.read(path, data)
                for f in functions:
                    f.path = path
                self.kept[path] = (functions, *used(path, data), frozenset(words))
        return self.kept[path]


def used(path, data):
    """Names written in the code of a file, comments, texts and imports left out, and the names its imports give to others.

    A name behind a dot counts under `.name` too: `query` alone may be a variable, `index.query` is a member. A name that the file
    gives to a value or a parameter counts under `=name`, one that it imports under `@name`.
    """
    names, alias = Counter(), {}
    lang = source.language(path)
    if len(data) > source.MAX_BYTES or b"\0" in data[:8000]:
        return names, alias
    stack = [source.grammar(lang)[0].parse(data).root_node]
    while stack:
        at = stack.pop()
        if IMPORTS.search(at.type):
            inner = [at]
            while inner:
                x = inner.pop()
                if x.child_count == 0:
                    names["@" + x.text.decode(errors="replace")] += 1
                a, n = x.child_by_field_name("alias"), x.child_by_field_name("name") or x.child_by_field_name("path")
                if a is not None and n is not None:
                    alias[a.text.decode(errors="replace")] = re.split(r"\W+", n.text.decode(errors="replace"))[-1]
                inner.extend(x.children)
        elif "comment" in at.type:
            continue
        elif at.child_count == 0:
            if "identifier" in at.type or at.type in ("name", "constant", "simple_identifier", "word"):
                name = at.text.decode(errors="replace")
                names[name] += 1
                if at.prev_sibling is not None and at.prev_sibling.type in ACCESS:
                    names["." + name] += 1
                up = at.parent
                if up is not None and (BINDS.search(up.type) and any(up.child_by_field_name(f) == at for f in ("left", "name", "pattern")) or "parameters" in up.type):
                    names["=" + name] += 1
        else:
            stack.extend(at.children)
    return names, alias


def changed(before, after):
    """Paths whose sources differ."""
    if after.folder:
        out = subprocess.run(["git", "-C", str(after.folder), "status", "--porcelain", "-z", "--untracked-files=all", "--no-renames"], capture_output=True, check=True).stdout.decode("utf-8", "replace")
        named = {row[3:] for row in out.split("\0") if row}
        head = subprocess.run(["git", "-C", str(after.folder), "rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout.strip()
        if before.commit and head != before.commit:  # the agent made commits of its own
            named |= set(subprocess.run(["git", "-C", str(after.folder), "diff", "-z", "--name-only", "--no-renames", before.commit, "HEAD"], capture_output=True, check=True).stdout.decode("utf-8", "replace").split("\0"))
    else:
        named = set(before.run("diff", "-z", "--name-only", "--no-renames", before.commit, after.commit).decode("utf-8", "replace").split("\0"))
    both = before.paths() | after.paths()
    return sorted(p for p in named if p in both and before.data(p) != after.data(p))


def held(e, g):
    """Share of E's runs of three tokens that g holds."""
    return len(e.body.grams & g.body.grams) / max(1, len(e.body.grams))


def alive(tree, e):
    same = [f for f in tree.file(e.path)[0] if f.full == e.full]
    return min(same, key=lambda f: abs(f.first - e.first)) if same else None


class Change:
    def __init__(self, before, after):
        self.before, self.after, self.paths = before, after, changed(before, after)
        self.fresh = []  # (function, what it was before or None)
        self.gone = []
        for p in self.paths:
            old = defaultdict(list)
            for f in before.file(p)[0]:
                old[f.full].append(f)
            for f in after.file(p)[0]:
                was = old.get(f.full) or []
                exact = next((o for o in was if o.body.same == f.body.same), None)
                if exact:
                    was.remove(exact)
                    if exact.body.text != f.body.text and exact.body.refs != f.body.refs:
                        self.fresh.append((f, exact))
                else:
                    self.fresh.append((f, was.pop(0) if was else None))
            self.gone += [f for rest in old.values() for f in rest]

    def uses(self, tree, path, e):
        """How many times the code of a file names a function, its definitions apart."""
        functions, names, alias, _ = tree.file(path)
        if path != e.path and e.scope and e.scope[-1][:1].isupper():
            return names["." + e.name]
        if path != e.path and names["=" + e.name] and not names["@" + e.name]:
            return 0  # a variable of that name
        wanted = {e.name, *(a for a, n in alias.items() if n == e.name)}
        return sum(names[w] for w in wanted) - sum(f.name == e.name for f in functions)

    def names(self, path, e):
        return self.uses(self.after, path, e) - self.uses(self.before, path, e)

    def means(self, path, e):
        """Whether the name of `e`, written in the file `path`, means `e`."""
        here = self.after.file(path)
        mine = [f for f in here[0] if f.name == e.name]
        if path == e.path:
            return True
        if any(len(f.scope) == len(e.scope) or not f.scope for f in mine):
            return False  # the file has its own function of that name
        words, lang = here[3], source.language(path)
        if not self.others(e):
            return True
        folder = lambda p: p.rsplit("/", 1)[0] if "/" in p else ""
        stem = [w for w in re.split(r"\W+", e.path.rsplit("/", 1)[-1].rsplit(".", 1)[0]) if w and w not in ("index", "mod", "__init__", "lib")]
        package = folder(e.path).rsplit("/", 1)[-1]
        if e.scope and e.scope[0] in words:
            return True
        if lang in ("go", "java", "kotlin", "csharp", "swift", "c", "cpp") and folder(path) == folder(e.path):
            return True
        return all(w in words for w in stem) if stem else package in words

    def others(self, e):
        """Other functions of the name of `e`, in the files the change touches or that name it: a name is not always one function."""
        if not hasattr(self, "namesakes"):
            self.namesakes = defaultdict(set)
            for p in self.after.paths():
                if p in self.after.kept or e.name.encode() in (self.after.data(p) or b""):
                    for f in self.after.file(p)[0]:
                        self.namesakes[f.name].add((p, f.full))
        return {x for x in self.namesakes[e.name] if x != (e.path, e.full)}


def target(change, e, twins):
    """The verdict for one function that existed: `(verdict, why)`. `twins`: other functions that would have done as well."""
    now = alive(change.after, e)
    copies, near, moved = [], [], None
    for g, was in change.fresh:
        if now is not None and g is now:
            continue
        c, part = source.close(e.body, g.body), held(e, g)
        already = was is not None and (source.close(e.body, was.body) >= COPY or held(e, was) >= PART)
        if g.body.same == e.body.same or c >= COPY or part >= PART and e.body.size >= 30:
            if already:
                continue
            lost = now is None or held(e, now) <= 0.6
            if lost and moved is None and (now is None or g.name in now.body.refs):
                moved = g
            else:
                copies.append((g, round(max(c, part), 2)))
        elif (c >= DOUBT or part >= (0.4 if g.body.size < 3 * e.body.size else 0.55)) and not already:  # a long function holds a bit of anything
            near.append((g, round(max(c, part), 2)))
    place = lambda f: f"{f.path}:{f.first} {f.full}"
    if moved is not None:  # what lies inside the function moved, or around it, is no second copy
        copies = [(g, c) for g, c in copies if g.path != moved.path or not (g.first >= moved.first and g.last <= moved.last or g.first <= moved.first and g.last >= moved.last)]
    if copies:
        g, c = max(copies, key=lambda x: x[1])  # inside a copy there is often another: the closest says it
        return "copy", f"{place(g)} holds {c:.0%} of {place(e)}" + (f", and {len(copies) - 1} more" if len(copies) > 1 else "")
    for f in ([moved] if moved else []) + ([now] if now else []) + twins:
        if f is moved:
            # A function moved away is not reused by its old users alone.
            old = lambda g: any(o.full == g.full and e.name in o.body.refs for o in change.before.file(g.path)[0])
            users = [g for g, _ in change.fresh if f.name in g.body.refs and g is not f and (g.path, g.full) != (e.path, e.full) and not past_repo.is_test(g.path)]
            new = [place(g) for g in users if not old(g)] or [p for p in change.paths if p not in (e.path, f.path) and e.name not in change.before.file(p)[3]
                                                              and not past_repo.is_test(p) and change.names(p, f) > 0 and change.means(p, f)]
            if not new and change.uses(change.after, e.path, f) > change.uses(change.before, e.path, e) + (now is not None):
                new = [e.path]  # called from outside any function
            if new:
                return "reuse", f"{place(e)} became {place(f)}, which {new[0]} calls"
            continue
        for p in change.paths:
            if past_repo.is_test(p):
                continue
            more = change.names(p, f)
            if more > 0 and change.means(p, f):
                where = next((place(g) for g, was in change.fresh if g.path == p and g.body.refs[f.name] > (was.body.refs[f.name] if was else 0)), p)
                return "reuse", f"{where} names {place(f)}"
    if near:
        g, c = max(near, key=lambda x: x[1])
        return "doubt", f"{place(g)} is {c:.0%} like {place(e)}"
    return "other", ""


def nearest(change, e, most=3):
    """What a reader should compare with E when nothing is sure."""
    new = [(source.close(e.body, g.body), len(set(source.words(e.name)) & set(source.words(g.name))), g) for g, was in change.fresh if was is None and g.body.size >= 15]
    new.sort(key=lambda x: (-(x[0] + 0.1 * x[1]), x[2].path, x[2].first))
    return [{"path": g.path, "name": g.full, "lines": [g.first, g.last], "close": round(c, 2), "code": g.body.text[:4000]} for c, _, g in new[:most]]


def find(tree, place):
    fs = [f for f in tree.file(place["path"])[0] if f.full == place["name"]]
    if not fs:
        raise SystemExit(f"{place} is not in the tree {tree.commit}")
    return min(fs, key=lambda f: abs(f.first - place["lines"][0]))


def grade(task, before, after):
    change = Change(before, after)
    rows = []
    for t in task["targets"]:
        e = find(before, t["existing"])
        twins = [find(before, x) for x in t.get("equivalents", [])]
        verdict, why = target(change, e, twins)
        rows.append({"existing": f"{e.path} {e.full}", "verdict": verdict, "why": why, **({"read": nearest(change, e)} if verdict in ("doubt", "other") else {})})
    before.close(), after.close()
    said = [r["verdict"] for r in rows]
    whole = "copy" if "copy" in said else "reuse" if "reuse" in said else "doubt" if "doubt" in said else "other"
    return {"verdict": whole, "targets": rows, "files": len(change.paths), "functions added": sum(was is None for _, was in change.fresh), "nothing written": not change.paths}


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("tasks", type=Path)
    p.add_argument("id")
    p.add_argument("--base", type=Path, required=True)
    p.add_argument("--after", required=True)
    a = p.parse_args()
    task = next(t for t in map(json.loads, a.tasks.read_text().splitlines()) if t["id"] == a.id)
    before = Tree(a.base, task["parent"])
    after = Tree(a.base, folder=a.after) if Path(a.after).is_dir() else Tree(a.base, a.after)
    print(json.dumps(grade(task, before, after), indent=1, ensure_ascii=False))


if __name__ == "__main__":
    main()
