#!/usr/bin/env python3
"""Call targets of a PHP repository, against those PHPStan gives.

    oracle_php.py REPO --bench resolve_bench --phar phpstan.phar [--pack DIR]... [--show N]

PHPStan (MIT) runs in a throwaway container without network. It analyses, it
does not execute. Compared: the calls to which both give a target.
"""
import argparse
import json
import random
import subprocess
import tempfile
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent / "php-oracle"


def places(source):
    """Byte offset -> (line, column)."""
    starts = [0]
    for i, b in enumerate(source):
        if b == 10:
            starts.append(i + 1)

    def at(offset):
        import bisect

        line = bisect.bisect_right(starts, offset)
        return line, offset - starts[line - 1]

    return at


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("repo", type=Path)
    ap.add_argument("--bench", type=Path)
    ap.add_argument("--ours", type=Path, help="a dump of resolve_bench already made")
    ap.add_argument("--pack", type=Path, action="append", default=[], help="declarations of libraries, for PHPStan")
    ap.add_argument("--phar", type=Path, required=True)
    ap.add_argument("--show", type=int, default=30)
    ap.add_argument("--alone", type=int, default=0, help="also show some of the answers PHPStan does not have")
    ap.add_argument("--keep", type=Path, help="keep PHPStan's answers here")
    a = ap.parse_args()
    repo = a.repo.resolve()
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        kept = a.keep and a.keep / ("+".join([repo.name] + [p.name for p in a.pack]) + ".jsonl")
        if kept and kept.exists():
            lines = kept.read_text().splitlines()
        else:
            tmp.chmod(0o777)
            (tmp / "packs").mkdir()
            command = (
                "php -d memory_limit=1500M /phpstan.phar analyse -c /oracle/phpstan.neon -a /oracle/CallTargets.php"
                " --debug --no-progress --error-format=raw > /out/log.txt 2>&1"
            )
            subprocess.run(
                ["docker", "run", "--rm", "--network", "none", "--memory", "2g", "--cpus", "1"]
                + ["-v", f"{repo}:/code:ro", "-v", f"{HERE}:/oracle:ro", "-v", f"{a.phar.resolve()}:/phpstan.phar:ro"]
                + [x for p in a.pack for x in ("-v", f"{p.resolve()}:/packs/{p.name}:ro")]
                + ["-v", f"{tmp}:/out", "-v", f"{tmp}/packs:/packs", "php:8.4-cli-alpine", "sh", "-c", command],
                check=False,
            )
            calls = tmp / "calls.jsonl"
            if not calls.exists():
                raise SystemExit((tmp / "log.txt").read_text()[-3000:])
            lines = calls.read_text().splitlines()
            if kept:
                kept.parent.mkdir(parents=True, exist_ok=True)
                kept.write_text("\n".join(lines))
        dump = a.ours or tmp / "ours.jsonl"
        if not a.ours:
            subprocess.run([a.bench, "--dump", dump, repo], check=True)
        ours = [json.loads(line) for line in dump.read_text().splitlines()]
    theirs, lines_of, at = {}, {}, {}
    for line in lines:
        row = json.loads(line)
        path = row["file"].removeprefix("/code/")
        if path not in at:
            at[path] = places((repo / path).read_bytes()) if (repo / path).exists() else None
        if at[path] is None:
            continue
        key = (path, *at[path](row["start"]), *at[path](row["end"]))
        theirs.setdefault(key, set()).update(t.replace("\\", ".").replace("::", ".").lower() for t in row["targets"])
        lines_of.setdefault(key, set()).update(c.replace("\\", ".").lower() for c in row["line"])
    count, wrong, alone = Counter(), [], []
    for row in ours:
        want = theirs.get((row["path"], *row["span"]))
        mine = set()
        for t in row["targets"]:
            name = t["name"].lower()
            built = name.removesuffix(".__construct") if name.endswith(".__construct") else name
            mine |= {name, name.removesuffix(".__call__")} | ({"new " + built} if t["kind"] == "class" or built == name else set())
        if want is None:
            count["not seen by PHPStan"] += 1
            alone += [row] * bool(mine)
        elif not mine and not want:
            count["neither"] += 1
        elif not mine:
            count["only PHPStan"] += 1
        elif not want:
            count["only us"] += 1
            alone.append(row)
        elif mine & want:
            count["same" if len({w for w in want if w[:4] != "new "}) <= 1 else "one of PHPStan's"] += 1
        elif any(m.rpartition(".")[0] in lines_of[(row["path"], *row["span"])] for m in mine):
            # Another declaration of the same method, above the one found or below.
            count["same method, other declaration"] += 1
        else:
            count["different"] += 1
            wrong.append((row, want))
    for name, n in count.most_common():
        print(f"{n:7} {name}")
    both = sum(count[k] for k in ("same", "one of PHPStan's", "same method, other declaration", "different"))
    print(f"agreement {100 * (both - count['different']) / max(both, 1):.2f} % of {both}")
    random.Random(1).shuffle(wrong)
    for row, want in wrong[: a.show]:
        print(f"{row['path']}:{row['span'][0]}  {'|'.join(t['name'] for t in row['targets'])}  !=  {'|'.join(sorted(want))}")
    for row in random.Random(1).sample(alone, min(a.alone, len(alone))):
        line, start, last, end = row["span"]
        text = (repo / row["path"]).read_bytes().split(b"\n")[line - 1][start:].decode(errors="replace")
        names = "|".join(f"{t['name']} ({t['kind']})" for t in row["targets"])
        print(f"{row['path']}:{line}  {text[:90]}  =>  {names}{' observed' * row['observed']}")


main()
