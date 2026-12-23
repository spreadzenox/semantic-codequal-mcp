"""Costly-code alerts of two builds on the same repositories, to read what a rule change removes.

    cost_alerts.py scan --sci BINARY --out DIR CLONE [CLONE ...]
    cost_alerts.py compare --before DIR --after DIR --out REPORT.json

`scan` indexes a fresh copy of each clone at depth 0 and keeps every place `scan_repo` lists (at most
100 per repository, the limit of the call) with its first line of code. `compare` counts the alerts of
both builds and lists the places that only the first one reports: those are the ones to read by hand.
"""

import argparse
import json
import os
import pathlib
import shutil
import subprocess
import time

LIMIT = 100
# Past this size the two passes need more memory than the 5 GB the jobs are given.
MAX_LINES = 250_000


def call(binary, root, tool, payload, env):
    try:
        run = subprocess.run(
            [str(binary), "--repo-root", str(root), tool, "--input", "-", "--json"],
            input=json.dumps(payload),
            env=env,
            capture_output=True,
            text=True,
            timeout=900,
        )
        return json.loads(run.stdout)
    except (subprocess.TimeoutExpired, json.JSONDecodeError) as error:
        return {"error": repr(error)[:200]}


def python_lines(root):
    names = subprocess.run(["git", "-C", str(root), "ls-files", "*.py"], capture_output=True, text=True).stdout
    return sum((root / name).read_bytes().count(b"\n") for name in names.splitlines() if (root / name).is_file())


def scan(args):
    env = {key: value for key, value in os.environ.items() if key not in ("SCI_MODEL_DIR", "SCI_DEPTH", "SCI_EMBEDDINGS")}
    args.out.mkdir(parents=True, exist_ok=True)
    for clone in args.clones:
        target = args.out / f"{clone.name}.json"
        if target.exists():
            continue
        lines = python_lines(clone)
        if lines > MAX_LINES:
            print("skip", clone.name, lines, flush=True)
            continue
        shutil.rmtree(args.work, ignore_errors=True)
        subprocess.run(["git", "clone", "-q", str(clone), str(args.work)], check=True, capture_output=True)
        began = time.monotonic()
        call(args.sci, args.work, "index-repository", {"repo": "app", "head": "HEAD", "depth": 0, "timeout_ms": 600000}, env)
        found = call(args.sci, args.work, "scan-repo", {"repo": ".", "depth": 0, "timeout_ms": 600000, "limit": LIMIT}, env)
        rows = []
        for spot in found.get("optimization_hotspots") or []:
            place = spot["location"]
            try:
                data = (args.work / place["path"]).read_bytes()
            except OSError:
                continue
            code = data[place["start_byte"] : place["end_byte"]].decode("utf-8", "replace").splitlines()
            rows.append(
                {
                    "reason": spot.get("reason"),
                    "path": place["path"],
                    "line": data.count(b"\n", 0, place["start_byte"]) + 1,
                    "start": place["start_byte"],
                    "end": place["end_byte"],
                    "code": code[0][:140] if code else "",
                }
            )
        total = (found.get("data") or {}).get("total_optimization_count")
        target.write_text(
            json.dumps({"lines": lines, "total": total, "error": found.get("error"), "rows": rows}, indent=1) + "\n"
        )
        print(clone.name, lines, len(rows), total, f"{time.monotonic() - began:.0f}s", flush=True)
    shutil.rmtree(args.work, ignore_errors=True)


def compare(args):
    repositories, removed, by_kind = [], [], {"before": {}, "after": {}}
    for after_file in sorted(args.after.glob("*.json")):
        before_file = args.before / after_file.name
        if not before_file.exists():
            continue
        before, after = json.loads(before_file.read_text()), json.loads(after_file.read_text())
        if before["total"] is None or after["total"] is None:
            continue
        repositories.append(
            {"name": after_file.stem, "lines": before["lines"], "before": before["total"], "after": after["total"]}
        )
        for side, report in (("before", before), ("after", after)):
            for row in report["rows"]:
                by_kind[side][row["reason"]] = by_kind[side].get(row["reason"], 0) + 1
        kept = {(row["path"], row["start"], row["end"], row["reason"]) for row in after["rows"]}
        for row in before["rows"]:
            key = (row["path"], row["start"], row["end"], row["reason"])
            # One place can be listed twice, once per loop around it: it is read once.
            if key not in kept:
                kept.add(key)
                removed.append({"repository": after_file.stem, **{key: row[key] for key in ("reason", "path", "line", "code")}})
    report = {
        "how": "scan_repo at depth 0 with two builds on a fresh copy of each repository. The call lists at most "
        f"{LIMIT} places per repository: the totals count every alert, `listed` and `removed` only the listed ones.",
        "repositories": len(repositories),
        "lines": sum(item["lines"] for item in repositories),
        "before": sum(item["before"] for item in repositories),
        "after": sum(item["after"] for item in repositories),
        "listed": {side: dict(sorted(kinds.items())) for side, kinds in by_kind.items()},
        "removed_count": len(removed),
        "per_repository": repositories,
        "removed": removed,
    }
    args.out.write_text(json.dumps(report, indent=1) + "\n")
    print(json.dumps({key: report[key] for key in ("repositories", "lines", "before", "after", "removed_count")}))


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    one = commands.add_parser("scan")
    one.add_argument("--sci", required=True, type=pathlib.Path)
    one.add_argument("--out", required=True, type=pathlib.Path)
    one.add_argument("--work", type=pathlib.Path, default=pathlib.Path.home() / ".cache" / "sci-depth-eval" / "cost.work")
    one.add_argument("clones", nargs="+", type=pathlib.Path)
    one.set_defaults(run=scan)
    two = commands.add_parser("compare")
    two.add_argument("--before", required=True, type=pathlib.Path)
    two.add_argument("--after", required=True, type=pathlib.Path)
    two.add_argument("--out", required=True, type=pathlib.Path)
    two.set_defaults(run=compare)
    args = parser.parse_args()
    args.run(args)


if __name__ == "__main__":
    main()
