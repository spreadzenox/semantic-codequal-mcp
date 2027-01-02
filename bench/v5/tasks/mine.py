#!/usr/bin/env python3
"""Functions a real commit wrote although the repository had them: the raw material of the single tasks.

    mine.py <git folder> --name <owner/name> --history <folder that holds the package `past`> --out <candidates.jsonl> [--skip <folder>]… [--least 40]

Reads the history with the reader of `bench/v5/past`, which owes nothing to sci. A function counts when it was born with
the body of one that was there before (`copy`), up to renaming, or with at least 70 % of it (`near`). One line for each commit.
The git folder is a clone made with `--filter=blob:none --no-checkout`; missing sources are fetched.
"""
import argparse
import json
import sys
import time
from collections import defaultdict
from pathlib import Path

NEAR, NEAR_SIZE = 0.7, 60


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("repository", type=Path)
    p.add_argument("--name", required=True)
    p.add_argument("--history", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--skip", action="append", default=[])
    p.add_argument("--least", type=int, default=40)
    p.add_argument("--last", help="stop at this commit")
    a = p.parse_args()
    sys.path.insert(0, str(a.history))
    from past import lineage, repo, source
    began = time.monotonic()
    log = lambda text: print(f"{time.monotonic() - began:6.0f} s  {text}", file=sys.stderr, flush=True)
    r = repo.Repo(a.repository, a.skip)
    commits = r.commits(a.last)
    log(f"{a.name}: {r.fetch(commits)} blobs fetched")
    past = lineage.Past(r, commits, 20, log)
    found = defaultdict(dict)

    def add(at, new, old, close):
        n, o = past.lives[new].at(at), past.lives[old].at(at)
        if n is None or o is None or n.body.size < a.least or past.lives[new].test or past.lives[old].test:
            return
        best = found[at].get(new)
        if best is None or close > best[1]:
            found[at][new] = (old, close)

    for c in past.copies:
        for old in c["existing"][:1]:
            add(c["at"], c["new"], old, 1.0)
    for (i, j), since in past.pairs.items():
        x, y = past.lives[i], past.lives[j]
        if since == y.born and x.born < y.born and y.at(since).body.size >= NEAR_SIZE and x.alive(since):
            c = source.close(x.at(since).body, y.at(since).body)
            if c >= NEAR:
                add(since, j, i, c)
    place = lambda i, at: (lambda f: {"path": f.path, "name": f.full, "lines": [f.first, f.last], "tokens": f.body.size})(past.lives[i].at(at))
    with a.out.open("w") as f:
        for at in sorted(found):
            commit, date, subject, changed = commits[at]
            # A function moved with its file is no rewriting: the old place must still stand, which `at(at)` said.
            rows = [{"new": place(n, at), "existing": place(o, at), "close": round(c, 2), "died": None if past.lives[n].died is None else commits[past.lives[n].died][0]}
                    for n, (o, c) in sorted(found[at].items())]
            if rows:
                body = r.git("log", "-1", "--format=%b", commit).decode(errors="replace").strip()
                parent = r.git("rev-parse", commit + "^").decode().strip() if at else None
                f.write(json.dumps({"repo": a.name, "at": at, "commit": commit, "parent": parent, "date": date[:10], "subject": subject, "body": body,
                                    "sources": len(changed), "functions": past.touched[at], "copies": rows}, ensure_ascii=False) + "\n")
    log(f"{a.name}: {sum(map(len, found.values()))} functions in {len(found)} commits of {len(commits)}")


if __name__ == "__main__":
    main()
