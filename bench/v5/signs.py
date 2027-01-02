#!/usr/bin/env python3
"""The signs of each pair the judges may read, as they stood at its commit: what a decision "share or leave apart" can be learnt from.

    python3 bench/v5/signs.py <git folder> --past <past.pickle> <replay folder> [--name <repository>]

Writes `<replay folder>/signs.jsonl`: `{"pair": id, "at", "from": […], "signs": {…}}`, one line for each announcement, copy, repair and note of `jury/`.
Nothing here comes from what happened after the commit, nor from a judge.
"""
import argparse
import difflib
import hashlib
import json
import math
import pickle
import re
from collections import Counter, defaultdict
from pathlib import Path

from batches import mark, rows
from past import repo, source, twins
from past.repo import is_test
from past.results import Results

SYSTEMS = {"windows", "win", "win32", "win64", "posix", "unix", "linux", "darwin", "macos", "mac", "osx", "bsd", "android", "ios", "wasm", "arm", "arm64", "aarch64", "x86", "x64", "sse", "neon"}
last = lambda name: name.split(".")[-1]


def words(name):
    return [w.lower() for w in re.findall(r"[A-Z]+(?![a-z])|[A-Z]?[a-z]+|\d+", name)]


def jaccard(a, b):
    a, b = set(a), set(b)
    return len(a & b) / len(a | b) if a | b else 0.0


def in_tests(path, before):
    """Test code by its file, or by the block of tests of a Rust file."""
    return is_test(path) or bool(re.search(r"#\[cfg\(test\)\]", before))


def edited(before, after, other):
    """Of the tokens an edit removes or adds, the share that falls in what the function has in common with `other`, line by line: common lines that go or come,
    and lines put between two common ones. And how many tokens it moves."""
    if before == after:
        return 0.0, 0
    match = lambda x: {i + k: j + k for i, j, n in difflib.SequenceMatcher(None, x, other, autojunk=False).get_matching_blocks() for k in range(n)}
    was, now = match(before), match(after)
    size = lambda line: len(line.split(" "))
    within = total = 0
    for what, i, j, k, m in difflib.SequenceMatcher(None, before, after, autojunk=False).get_opcodes():
        if what == "equal":
            continue
        inside = what == "insert" and i in was and was.get(i - 1) == was[i] - 1
        within += sum(size(before[n]) for n in range(i, j) if n in was) + sum(size(after[n]) for n in range(k, m) if inside or n in now)
        total += sum(size(before[n]) for n in range(i, j)) + sum(size(after[n]) for n in range(k, m))
    return within / total if total else 0.0, total


class Signs:
    def __init__(self, past, raw):
        self.past, self.raw, self.seen = past, raw, {}

    def there(self, at):
        """The functions of each file once the commit is done, and the places of each body and each name."""
        if at not in self.seen:
            files, bodies, names = defaultdict(list), Counter(), Counter()
            for life in self.past.lives:
                if life.alive(at):
                    f = life.at(at)
                    files[f.path].append(f)
                    bodies[f.body.same] += 1
                    names[f.name] += 1
            self.seen = {at: (files, bodies, names)}
        return self.seen[at]

    def twins(self, files, a, b):
        """How far two files hold the same functions: share of the smaller one's names found in the other, and of these how alike they are."""
        if a == b:
            return 0.0, 0.0, 0
        one, two = ({f.name: f for f in files.get(p, ())} for p in (a, b))
        both = one.keys() & two.keys()
        if not both:
            return 0.0, 0.0, 0
        return len(both) / min(len(one), len(two)), sum(source.close(one[n].body, two[n].body) for n in both) / len(both), len(both)

    def text(self, at, path, line):
        for back in range(at, -1, -1):
            for p, blob in self.past.commits[back][3]:
                if p == path:
                    return "\n".join(self.past.repo.blob(blob).decode("utf-8", "replace").splitlines()[:line - 1]) if blob else ""
        return ""

    def of(self, at, new, old, a, b, ways, chance, also):
        """`new`, `old`: functions followed, or nothing when this reader does not name them; `a`, `b`: their texts and places."""
        files, bodies, names = self.there(at)
        lives = self.past.lives
        fa = lives[new].at(at) if new is not None and lives[new].alive(at) else None
        fb = lives[old] and (lives[old].at(at) if lives[old].alive(at) else lives[old].at(at - 1)) if old is not None else None
        out = {"check": "check" in ways, "refused": "refused" in ways, "chance": chance if chance is not None else 0.2, "also": also}
        n, m = a["end_line"] - a["start_line"] + 1, b["end_line"] - b["start_line"] + 1
        out.update({"lines_new": math.log2(n), "lines_old": math.log2(m), "lines_ratio": min(n, m) / max(n, m)})
        now = source.close(fa.body, fb.body) if fa and fb else jaccard(re.findall(r"\w+", a["code"]), re.findall(r"\w+", b["code"]))
        same = fa is not None and fb is not None and fa.body.same == fb.body.same or a["code"].split() == b["code"].split()
        fresh = fa is None or lives[new].born == at
        before = 0.0
        if not fresh and lives[new].alive(at - 1):
            other = lives[old].at(at - 1) if old is not None and lives[old].alive(at - 1) else fb
            before = source.close(lives[new].at(at - 1).body, other.body) if other else now
        out["listed"] = any(p == b["path"] and last(n) == last(b["name"]) for p, _, n in self.raw[at].get("asked", ()))
        out.update({"close": now, "same_code": same, "new": fresh, "close_before": before, "brought": now - before,
                    "old_changed": fb is not None and any(i == at for i, _ in lives[old].versions), "old_is_new": old is not None and lives[old].born == at})
        lines = lives[new].at(at - 1).body.lines if not fresh and lives[new].alive(at - 1) else ()
        out["edit_common"], moved = edited(lines, fa.body.lines, fb.body.lines) if lines and fa and fb else (0.0, 0)
        out["edit_size"] = math.log2(1 + moved)
        x, y = last(a["name"]), last(b["name"])
        out.update({"same_name": x == y, "names": jaccard(words(x), words(y)), "same_class": a["name"].split(".")[:-1] == b["name"].split(".")[:-1] != [],
                    "other_class": a["name"].split(".")[:-1] != b["name"].split(".")[:-1] and "." in a["name"] and "." in b["name"], "name_places": min(names[x], 20)})
        pa, pb = a["path"], b["path"]
        da, db = pa.split("/")[:-1], pb.split("/")[:-1]
        common = next((i for i, (u, v) in enumerate(zip(da, db)) if u != v), min(len(da), len(db)))
        stem = lambda p: "".join(words(p.rsplit("/", 1)[-1].split(".")[0]))
        out.update({"same_file": pa == pb, "same_folder": da == db, "folders_shared": common / max(1, len(da), len(db)), "same_top": da[:1] == db[:1], "same_stem": pa != pb and stem(pa) == stem(pb),
                    "same_ending": pa.rsplit(".", 1)[-1] == pb.rsplit(".", 1)[-1], "apart_by_system": bool(set(words(pa)) & SYSTEMS) and bool(set(words(pb)) & SYSTEMS) and set(words(pa)) & SYSTEMS != set(words(pb)) & SYSTEMS})
        kind = twins.kind(pa, pb, files.get(pa, ()), files.get(pb, ())) if pa != pb else None
        out.update({f"twin_{k}": kind == k for k in ("system", "built", "copy")})
        share, alike, count = self.twins(files, pa, pb)
        out.update({"twin_share": share, "twin_alike": alike, "twin_count": min(count, 20), "twin_whole": share * alike})
        calls = lambda s, name: re.search(rf"(?<![\w$]){re.escape(name)}\s*\(", "\n".join(s["code"].split("\n")[1:])) is not None
        out.update({"old_calls_new": x != y and calls(b, x), "new_calls_old": x != y and calls(a, y), "places": min(bodies[fb.body.same], 20) if fb else 1})
        if fa and fb:
            p, q = fa.body.refs, fb.body.refs
            out.update({"words_shared": sum((p & q).values()) / max(1, sum((p | q).values())), "words_apart": math.log2(1 + sum((p - q).values()) + sum((q - p).values())), "size": math.log2(max(1, min(fa.body.size, fb.body.size)))})
        else:
            out.update({"words_shared": now, "words_apart": 0.0, "size": math.log2(1 + 8 * min(n, m))})
        literal = lambda t: Counter(re.findall(r"\"[^\"\n]*\"|'[^'\n]*'|`[^`]*`|\b\d[\w.]*", t))
        p, q = literal(a["code"]), literal(b["code"])
        out["literals_shared"] = sum((p & q).values()) / max(1, sum((p | q).values()))
        ta, tb = in_tests(pa, self.text(at, pa, a["start_line"])), in_tests(pb, self.text(at, pb, b["start_line"]))
        out.update({"test_new": ta, "test_old": tb, "test_both": ta and tb})
        row = self.raw[at]
        out["alerts"] = math.log2(1 + len((row["check"] or {}).get("alerts", ())))
        return {k: round(float(v), 4) for k, v in out.items()}


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("repository", type=Path)
    p.add_argument("--past", type=Path, required=True)
    p.add_argument("replay", type=Path)
    p.add_argument("--name", default="")
    p.add_argument("--skip", action="append", default=[])
    args = p.parse_args()
    with args.past.open("rb") as f:
        pickle.load(f)
        past = pickle.load(f)
    past.repo = repo.Repo(args.repository, args.skip)
    raw = rows(args.replay / "raw.jsonl")
    signs, number = Signs(past, {r["at"]: r for r in raw}), {r["commit"]: r["at"] for r in raw}
    found = Results(past, raw, args.name, "", set(), set(range(len(raw))))
    out = {}
    for name in ("announced", "copies", "repairs", "noted"):
        pairs = rows(args.replay / f"jury/{name}.jsonl")
        for pair in sorted(pairs, key=lambda p: number[p["commit"]]):
            a, b, at = pair["a"], pair["b"], number[pair["commit"]]
            key = mark(a, b)
            if key in out:
                out[key]["from"].append(name)
                continue
            mine = lambda x, s: x["path"] == s["path"] and last(x["name"]) == last(s["name"])
            alerts = [x for x in (raw[at]["check"] or {}).get("alerts", ()) if mine(x, a) or any(mine(o, a) for o in x.get("also", ()))]
            ways = {"check"} if alerts else set()
            if any(h["path"] == a["path"] and any(last(r["name"]) == last(a["name"]) for r in h.get("refused", ())) for h in raw[at]["hook"]):
                ways.add("refused")
            new, old = (found.find(s["path"], s["name"], s["start_line"], at) for s in (a, b))
            out[key] = {"pair": key, "at": at, "from": [name], "signs": signs.of(at, new and new[0], old and old[0], a, b, ways,
                        max((x["repeats"].get("chance", 0) for x in alerts), default=None), max((len(x.get("also", ())) for x in alerts), default=0))}
    with (args.replay / "signs.jsonl").open("w") as f:
        for row in out.values():
            f.write(json.dumps(row) + "\n")
    before = {}
    for pair in rows(args.replay / "jury/announced.jsonl"):
        at, a = number[pair["commit"]], pair["a"]
        new = found.find(a["path"], a["name"], a["start_line"], at)
        life = new and past.lives[new[0]]
        if life and life.born < at and life.alive(at - 1):
            before[mark(a, pair["b"])] = life.at(at - 1).body.text
    (args.replay / "jury/before.json").write_text(json.dumps(before))  # what a function was before the edit, for the pairs where it is one
    mirrors = {}  # files copied to another folder, one entry for each commit where one was announced
    for pair in rows(args.replay / "jury/announced.jsonl"):
        a, b = pair["a"]["path"], pair["b"]["path"]
        if not out[mark(pair["a"], pair["b"])]["signs"]["twin_copy"]:
            continue
        at, files = number[pair["commit"]], signs.there(number[pair["commit"]])[0]
        count, _, same = twins.shared(files[a], files[b])
        side = lambda path: {"path": path, "text": "\n".join(signs.text(at, path, 61).split("\n"))}
        key = hashlib.sha256(f"files {args.name} {at} {a} {b}".encode()).hexdigest()[:10]
        mirrors[key] = {"repo": args.name, "at": at, "commit": pair["commit"], "lang": pair["lang"], "a": side(a), "b": side(b), "functions": [len(files[a]), len(files[b])], "shared": count, "same": round(same * count)}
    (args.replay / "jury/mirrors.json").write_text(json.dumps(mirrors))
    print(len(out), "pairs")


if __name__ == "__main__":
    main()
