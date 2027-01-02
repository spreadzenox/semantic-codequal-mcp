#!/usr/bin/env python3
"""Turns the commits chosen by hand into tasks, and tries the grader on what really happened: it must say `copy` of each.

    build.py <chosen.json> --clones <dir> --found <dir of mine.py's files> --out <tasks.jsonl>

One task: the repository at the parent commit, the request in the words of its time, and what existed (`targets`, with the
functions that say the same thing in `equivalents`). `words` is `original` when the request is the commit's own message,
trailers aside, and `edited` when real text was cut or joined. A request that names a target, or its file, is refused.
"""
import argparse
import json
import re
from collections import Counter
from pathlib import Path

import grade
from past.repo import is_test

LANGUAGE = {"tsx": "typescript"}


def clone(folder, repo):
    return folder / repo.replace("/", "__")


def hints(task):
    """What in the request points at the answer: the name of a target or of its file, whole."""
    text, out = task["request"], []
    for t in task["targets"]:
        for place in [t["existing"], *t["equivalents"]]:
            name, stem = place["name"].split(".")[-1], Path(place["path"]).stem
            if len(name) > 3 and re.search(rf"(?<![\w$]){re.escape(name)}(?![\w$])", text):
                out.append(name)
            if not re.search(r"^(index|main|mod|lib|server)$", stem) and re.search(rf"(?<![\w$/.-]){re.escape(stem)}\.\w+", text):
                out.append(stem)
    return sorted(set(out))


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("chosen", type=Path)
    p.add_argument("--clones", type=Path, required=True)
    p.add_argument("--found", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    a = p.parse_args()
    out, said, seen = [], Counter(), Counter()
    for c in json.loads(a.chosen.read_text()):
        rows = [json.loads(x) for x in clone(a.found, c["repo"]).with_suffix(".jsonl").read_text().splitlines()]
        row = next(r for r in rows if r["commit"].startswith(c["commit"]))
        git = clone(a.clones, c["repo"])
        before, after = grade.Tree(git, row["parent"]), grade.Tree(git, row["commit"])
        targets = []
        for wanted in c["new"]:
            name, _, where = wanted.partition("@")
            hit = next((x for x in row["copies"] if (x["new"]["name"] == name or x["new"]["name"].endswith("." + name)) and where in x["new"]["path"]), None)
            if hit is None and name in c.get("old", {}):  # further apart than what mine.py keeps, proved by a later merge
                new = next(f for path in grade.Change(before, after).paths for f in after.file(path)[0] if f.full == name)
                path, old = c["old"][name]
                hit = {"new": {"path": new.path, "name": new.full, "lines": [new.first, new.last], "tokens": new.body.size}, "existing": {"path": path, "name": old, "lines": [0, 0]},
                       "close": round(grade.source.close(new.body, grade.find(before, {"path": path, "name": old, "lines": [0, 0]}).body), 2)}
            if hit is None:
                raise SystemExit(f"{c['repo']} {c['commit']}: no {wanted} among {[x['new']['name'] for x in row['copies']]}")
            place = dict(hit["existing"])
            if c.get("existing"):
                place["path"], place["name"] = c["existing"]
                place["lines"] = [0, 0]
            e = grade.find(before, place)
            twins = []
            for path in sorted(before.paths()):
                if is_test(path) or source_far(e, path):
                    continue
                data = before.data(path)
                rare = max(e.body.refs, key=len, default="")
                if rare.encode() in data:
                    twins += [f for f in before.file(path)[0] if f is not e and f.body.same == e.body.same]
            spot = lambda f: {"path": f.path, "name": f.full, "lines": [f.first, f.last], "tokens": f.body.size}
            targets.append({"existing": {**spot(e), "code": e.body.text}, "equivalents": [spot(f) for f in twins],
                            "written": {**hit["new"], "close": hit["close"], "code": next(f for f in after.file(hit["new"]["path"])[0] if f.full == hit["new"]["name"]).body.text}})
        lang = grade.source.language(targets[0]["written"]["path"])
        lang = LANGUAGE.get(lang, lang)
        seen[lang] += 1
        task = {"id": f"{lang}-{c['repo'].split('/')[1].lower()}-{row['commit'][:7]}", "repo": c["repo"], "lang": lang, "commit": row["commit"], "parent": row["parent"], "date": row["date"],
                "words": c["words"], "request": c["request"], "why": c["why"], "targets": targets, "sources changed": row["sources"], "functions touched": row["functions"]}
        task["hints"] = hints(task)
        verdict = grade.grade(task, before, after)
        task["really"] = {"verdict": verdict["verdict"], "targets": [t["verdict"] for t in verdict["targets"]]}
        said[verdict["verdict"]] += 1
        out.append(task)
        print(f"{task['id']:45} {verdict['verdict']:6} {[t['verdict'] for t in verdict['targets']]} hints={task['hints']} twins={[len(t['equivalents']) for t in targets]}", flush=True)
        for t in verdict["targets"]:
            if t["verdict"] != "copy":
                print("      ", t["existing"], t["why"], [(n["name"], n["close"]) for n in t.get("read", [])])
    a.out.write_text("".join(json.dumps(t, ensure_ascii=False) + "\n" for t in out))
    print(len(out), dict(said), dict(seen))


def source_far(e, path):
    """Whether a file is of another family of languages than E."""
    web = {"javascript", "typescript", "tsx"}
    x, y = grade.source.language(e.path), grade.source.language(path)
    return x != y and not {x, y} <= web


if __name__ == "__main__":
    main()
