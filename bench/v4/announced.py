#!/usr/bin/env python3
"""Is what the product announces at 90 % right 90 % of the time? On functions that real commits have added.

    announced.py collect <history dir> --sci <binary> --out <alerts.jsonl> [--back 80]
    announced.py find <history dir> --sci <binary> --dumps <dir> --out <found.jsonl> [--back 80] [--each 12]
    announced.py sheet <alerts.jsonl> [--found <found.jsonl>] --out <sheet.jsonl> [--per-bucket 30] [--read 30] [--not <sheet.jsonl>…]
    announced.py pairs <sheet.jsonl> --out <pairs.jsonl>           the sheet as `jury.py --ask reuse` reads it
    announced.py table <sheet.jsonl> <answers.json> [--votes <votes.jsonl>]

`collect`: in each repository, `sci check` against the commit `--back` first-parent steps before the pinned one.
`find`: functions those commits added (their file changed, and its old text never says their name), drawn with a
fixed seed; the first answer of `sci find --code` that is not the function itself.
`sheet`: about as many alerts as asked for each bucket of announced chance, at most three from one repository, shuffled,
for a reader who sees two functions and neither the chance nor the reason. With `--read`, the reader has the first ones of
each bucket, at the head of the sheet, and the models vote on all. `--not`: sheets of any kind already read. `answers.json`: {"number": "yes" | "partly" | "no"}.
"""
import argparse
import json
import random
import subprocess
from collections import Counter, defaultdict
from pathlib import Path

import mine
from jury import key as pair_key

BUCKETS = ((0.25, 0.4), (0.4, 0.5), (0.5, 0.7), (0.7, 1.01))


def source(root, path, lines):
    return "\n".join((root / path).read_text(errors="replace").split("\n")[lines[0] - 1:lines[1]])


def collect(a):
    with a.out.open("a") as out:
        done = {json.loads(x)["repo"] for x in a.out.read_text().splitlines()}
        for mark in sorted(a.input.glob("*/*/.done")):
            root = mark.parent
            repo = f"{root.parent.name}/{root.name}"
            if repo in done:
                continue
            log = subprocess.run(["git", "-C", str(root), "log", "--first-parent", "--format=%H"], capture_output=True, text=True).stdout.split()
            base = log[min(a.back, len(log) - 1)] if len(log) > 1 else None
            row = {"repo": repo, "steps": min(a.back, len(log) - 1), "alerts": []}
            if base:
                try:
                    run = subprocess.run([a.sci, "check", "--base", base, "--json", "--repo", str(root)], capture_output=True, text=True, timeout=900)
                    said = json.loads(run.stdout)
                    row["said"] = {k: v for k, v in said.items() if not isinstance(v, (list, dict))}
                    for x in said["alerts"]:
                        r = x["repeats"]
                        row["alerts"].append({**{k: x[k] for k in ("path", "name", "lines", "new")}, "repeats": r,
                                              "code": source(root, x["path"], x["lines"]), "existing": source(root, r["path"], r["lines"])})
                except (ValueError, KeyError, OSError, subprocess.TimeoutExpired) as e:
                    row["failed"] = repr(e)[:80]
            out.write(json.dumps(row) + "\n")
            out.flush()
            print(root.parent.name, len(row["alerts"]), "alerts", row.get("failed", ""), flush=True)


def find(a):
    done = {json.loads(x)["repo"] for x in a.out.read_text().splitlines()} if a.out.exists() else set()
    with a.out.open("a") as out:
        for mark in sorted(a.input.glob("*/*/.done")):
            root = mark.parent
            repo, dump = f"{root.parent.name}/{root.name}", a.dumps / f"sealed-{root.parent.name}-{root.name}.jsonl"
            if repo in done or not dump.exists():
                continue
            git = lambda *x: subprocess.run(["git", "-C", str(root), *x], capture_output=True, text=True, errors="replace").stdout
            log = git("log", "--first-parent", "--format=%H").split()
            rows, base = [], log[min(a.back, len(log) - 1)]
            changed, old = set(git("diff", "--name-only", base, "HEAD").splitlines()), {}
            new = []
            for f in map(json.loads, dump.read_text().splitlines()):
                if f["file"] not in changed or mine.NOT_PRODUCT.search(f["file"]):
                    continue
                before = old.setdefault(f["file"], git("show", f"{base}:{f['file']}"))
                new += [(f["file"], x) for x in f["functions"] if x["nodes"] >= 40 and x["name"] and x["name"] not in before]
            random.Random(f"added-{repo}" + (f"-{a.seed}" if a.seed else "")).shuffle(new)
            for file, x in new[:a.each]:
                code = source(root, file, x["lines"])
                try:
                    run = subprocess.run([a.sci, "find", "--code", "-", "--path", file, "--json", "--limit", "4", "--repo", str(root)], input=code,
                                         capture_output=True, text=True, timeout=300)
                    found = json.loads(run.stdout)["found"]
                except (ValueError, KeyError, subprocess.TimeoutExpired):
                    continue
                r = next((r for r in found if not (r["path"] == file and r["lines"][0] <= x["lines"][1] and x["lines"][0] <= r["lines"][1])), None)
                if r:
                    rows.append({"path": file, "name": x["name"], "lines": x["lines"], "new": True, "code": code,
                                 "repeats": {k: r.get(k) for k in ("path", "name", "lines", "chance", "why")}, "existing": source(root, r["path"], r["lines"])})
            out.write(json.dumps({"repo": repo, "added": len(new), "alerts": rows}) + "\n")
            out.flush()
            print(root.parent.name, len(new), "added,", len(rows), "asked", flush=True)


def bucket(chance):
    return next((f"{lo:g}-{min(hi, 1):g}" for lo, hi in BUCKETS if lo <= chance < hi), None)


def reason(why):
    return "other words" if "other words" in why else "executed" if "generated situations" in why and "same results" in why else "text"


def pair(x):
    """The two places of a row of any sheet: `announced.py`, `equal.py` or `proven.py`."""
    if "repeats" in x:
        return x["repo"], *sorted([(x["path"], x["lines"][0]), (x["repeats"]["path"], x["repeats"]["lines"][0])])
    return f"{x['lang']}/{x['repo'].split('/')[-1]}", *sorted((p[0], p[1]) for p in (x.get("members") or [(s["path"], s["lines"][0]) for s in x["shown"]])[:2])


def already(sheets):
    return {pair(x) for f in sheets for x in map(json.loads, f.read_text().splitlines())}


def sheet(a):
    pools, seen = defaultdict(list), already(a.no)
    rng, exist = random.Random(12 + len(seen)), Counter()
    for by, file in (("check", a.input), ("find", a.found)):
        for row in map(json.loads, file.read_text().splitlines()) if file else ():
            for x in row["alerts"]:
                b, key = bucket(x["repeats"]["chance"] or 0), pair({**x, "repo": row["repo"]})
                if b:
                    exist[by, b] += 1
                if b and key not in seen:
                    seen.add(key)
                    pools[by, b].append({**x, "repo": row["repo"], "bucket": b, "by": by, "reason": reason(x["repeats"].get("why") or "")})
    first, picked = [], []
    for b, rows in sorted(pools.items()):
        rng.shuffle(rows)
        used, chosen = Counter(), []
        for most in (3, 6, 1000):
            for x in rows:
                if len(chosen) < a.per_bucket and used[x["repo"]] < most and x not in chosen:
                    used[x["repo"]] += 1
                    chosen.append(x)
        first += chosen[:a.read]
        picked += chosen[a.read:]
        print(b, exist[b], "in all,", len(rows), "never read, in", len({x["repo"] for x in rows}), "repositories;", len(chosen), "to read,", dict(Counter(x["reason"] for x in chosen)))
    rng.shuffle(first)
    rng.shuffle(picked)
    print(len(first), "for the reader, at the head")
    a.out.write_text("".join(json.dumps(x) + "\n" for x in first + picked))


def pairs(a):
    side = lambda x, code: {"path": x["path"], "start_line": x["lines"][0], "end_line": x["lines"][1], "name": x["name"], "code": code[:9000]}
    rows = [json.loads(x) for x in a.input.read_text().splitlines()]
    a.out.write_text("".join(json.dumps({"repo": x["repo"], "lang": x["repo"].split("/")[0], "a": side(x, x["code"]),
                                         "b": side(x["repeats"], x["existing"])}) + "\n" for x in rows))


def share(rows, says):
    """How often, from 0 to 1, and between what bounds when the repositories are drawn again."""
    by = defaultdict(list)
    for i, x in rows:
        by[x["repo"]].append(says(i))
    groups, rng = list(by.values()), random.Random(1)
    drawn = sorted(sum(map(sum, d)) / sum(map(len, d)) for d in (rng.choices(groups, k=len(groups)) for _ in range(10000)))
    return f"{100 * sum(map(sum, groups)) / len(rows):.0f} % ({100 * drawn[250]:.0f} to {100 * drawn[9750]:.0f})"


def jury(a, rows, answers):
    """The reader and the two models beside what was announced; the average of the two votes is what the chance was fitted on."""
    pairs(argparse.Namespace(input=a.input, out=a.votes.with_suffix(".pairs")))
    keys = [pair_key(json.loads(x)) for x in a.votes.with_suffix(".pairs").read_text().splitlines()]
    votes = defaultdict(dict)
    for x in map(json.loads, a.votes.read_text().splitlines()):
        votes[x["model"]][x["key"]] = x["vote"] == "reuse"
    models = sorted(votes)
    whole = [(i, x) for i, x in enumerate(rows) if all(keys[i] in votes[m] for m in models)]
    print(len(rows) - len(whole), "pairs without every vote, left out")
    mine_ = lambda i: answers[str(i)] == "yes"
    says = {"reader": mine_, **{m: (lambda i, m=m: votes[m][keys[i]]) for m in models},
            "average of the models": lambda i: sum(votes[m][keys[i]] for m in models) / len(models),
            "both models": lambda i: all(votes[m][keys[i]] for m in models)}
    for g in sorted({(x["by"], x["bucket"]) for _, x in whole}):
        of = [(i, x) for i, x in whole if (x["by"], x["bucket"]) == g]
        read = [(i, x) for i, x in of if str(i) in answers]
        announced = lambda rows: f"announced {100 * sum(x['repeats']['chance'] for _, x in rows) / len(rows):.1f} %"
        print(*g, len(of), "voted in", len({x["repo"] for _, x in of}), "repositories,", announced(of), *(f"| {n} {share(of, s)}" for n, s in says.items() if n != "reader"))
        if read:
            print("    of which", len(read), "read,", announced(read), *(f"| {n} {share(read, says[n])}" for n in ("reader", "average of the models", "both models")))
    for by in sorted({x["by"] for _, x in whole}):
        of = [(i, x) for i, x in whole if x["by"] == by and str(i) in answers]
        print(by, "both models agree with the reader", sum(says["both models"](i) == mine_(i) for i, _ in of), "of", len(of))


def table(a):
    rows, answers = [json.loads(x) for x in a.input.read_text().splitlines()], json.loads(a.answers.read_text())
    groups = defaultdict(Counter)
    for i, x in enumerate(rows):
        if str(i) not in answers:
            continue
        for g in (((x["by"], x["bucket"]), "all"), ((x["by"], x["bucket"]), x["reason"])):
            groups[g][answers[str(i)]] += 1
    for g, c in sorted(groups.items()):
        print(*g[0], g[1], f"yes {c['yes']} partly {c['partly']} no {c['no']} of {sum(c.values())}")
    if a.votes:
        jury(a, rows, answers)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("what", choices=["collect", "find", "sheet", "pairs", "table"])
    p.add_argument("input", type=Path)
    p.add_argument("answers", type=Path, nargs="?")
    p.add_argument("--sci")
    p.add_argument("--out", type=Path)
    p.add_argument("--dumps", type=Path)
    p.add_argument("--found", type=Path)
    p.add_argument("--votes", type=Path, help="answers of jury.py --ask reuse on the same sheet")
    p.add_argument("--each", type=int, default=12)
    p.add_argument("--read", type=int, default=0, help="of each bucket, for the reader; the others are only voted on")
    p.add_argument("--back", type=int, default=80)
    p.add_argument("--per-bucket", type=int, default=30)
    p.add_argument("--not", dest="no", type=Path, nargs="*", default=[], help="sheets whose pairs were already read")
    p.add_argument("--seed", type=int, default=0, help="another draw of functions for `find`")
    a = p.parse_args()
    {"collect": collect, "find": find, "sheet": sheet, "pairs": pairs, "table": table}[a.what](a)
