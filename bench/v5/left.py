#!/usr/bin/env python3
"""What two functions of an announcement would become if they were shared: asks the writer of corrections of sci, on the repository as it was.

    python3 bench/v5/left.py <git folder> --past <past.pickle> <replay folder> --with <program> [--first 45]

`<program>` is `cargo build -p sci-fix --example pairs`. Writes `<replay folder>/left.jsonl`: for each pair what differs between the two and
the lines that its correction removes, or why there is none.
"""
import argparse
import json
import pickle
import subprocess
from collections import defaultdict
from pathlib import Path

from batches import mark, rows
from past import repo
from past.replay import Replay


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("repository", type=Path)
    p.add_argument("--past", type=Path, required=True)
    p.add_argument("replay", type=Path)
    p.add_argument("--with", dest="program", required=True)
    p.add_argument("--first", type=int, default=45, help="announcements asked about; the proved copies and repairs all are")
    p.add_argument("--skip", action="append", default=[])
    args = p.parse_args()
    with args.past.open("rb") as f:
        pickle.load(f)
        past = pickle.load(f)
    past.repo = repo.Repo(args.repository, args.skip)
    number = {c[0]: at for at, c in enumerate(past.commits)}
    asked = defaultdict(list)
    side = lambda s: {"path": s["path"], "name": s["name"], "lines": [s["start_line"], s["end_line"]]}
    seen = set()
    for source in ("announced", "copies", "repairs"):
        for pair in rows(args.replay / f"jury/{source}.jsonl")[:args.first if source == "announced" else None]:
            key = mark(pair["a"], pair["b"])
            if key not in seen:
                seen.add(key)
                asked[number[pair["commit"]]].append({"id": key, "a": side(pair["a"]), "b": side(pair["b"])})
    work = Replay(past.repo, args.program, args.replay / "left")
    work.work.mkdir(parents=True, exist_ok=True)
    (work.out / "home/cache").mkdir(parents=True, exist_ok=True)
    work.git("init", "-q")
    done = 0
    with (args.replay / "left.jsonl").open("w") as out:
        for at in sorted(asked):
            state = {}
            for *_, changed in past.commits[done:at + 1]:
                state.update(changed)
            done = at + 1
            for path, blob in state.items():
                work.write(path, blob)
            given = "".join(json.dumps(x) + "\n" for x in asked[at]).encode()
            try:
                run = subprocess.run([str(Path(args.program).resolve()), str(work.work)], env=work.env, input=given, capture_output=True, timeout=900)
                text = run.stdout.decode("utf-8", "replace")
                if run.returncode:
                    print(at, run.stderr.decode("utf-8", "replace")[-300:])
            except subprocess.TimeoutExpired:
                text = "".join(json.dumps({"id": x["id"], "error": "too long"}) + "\n" for x in asked[at])
            out.write(text)
            out.flush()


if __name__ == "__main__":
    main()
