#!/usr/bin/env python3
"""How many real duplicates does the product prove by running them?

    proven.py sheet <dir of duplicates/*.json> --repos <repos/sealed> --out <sheet.jsonl> [--each 12]
    proven.py table <sheet.jsonl> <answers.json>
    proven.py again <sheet.jsonl> <answers.json> --found <dir> --repos <repos/sealed>     the same families, as another version proves them

`sci duplicates --json --limit 1000` on each repository gives `<lang>-<repo>.json`. `sheet`: for each language, families drawn
with a fixed seed, at most three from one repository, shown to a reader as two functions, without the chance nor the reason.
`answers.json`: {"number": "yes" (the same job, one could replace the others, with a parameter at most) | "partly" | "no"}.
`again`: <dir> holds `<lang>-<repo>.jsonl` from `families proof <repo>` (crates/sci-engine/examples). A labelled family is
found again when one family has both places shown to the reader; one that is not is counted, not dropped.
"""
import argparse
import json
import random
from collections import Counter, defaultdict
from pathlib import Path

from equal_read import same


def proof(x):
    why = x.get("why")
    if why is None:
        return "a part of functions" if x["kind"] == "region" else "no reason given"
    if "same results in" in why:
        return "proven with a parameter" if "is a parameter" in why else "proven"
    if "same code" in why:
        return "same code"
    return "shown different" if "not interchangeable" in why else "not run"


def sheet(a):
    pools, total = defaultdict(list), Counter()
    for f in sorted(a.input.glob("*.json")):
        lang, repo = f.stem.split("-", 1)
        try:
            families = json.loads(f.read_text())["families"]
        except (ValueError, KeyError):
            print("unreadable:", lang)
            continue
        for x in families:
            total[lang, proof(x)] += 1
            pools[lang].append({**x, "lang": lang, "repo": repo, "proof": proof(x)})
    for (lang, p), n in sorted(total.items()):
        print("all families", lang, p, n)
    picked, rng = [], random.Random(10)
    for lang, rows in sorted(pools.items()):
        rng.shuffle(rows)
        used, chosen = Counter(), []
        for most in (3, 1000):
            for x in rows:
                if len(chosen) < a.each and used[x["repo"]] < most and x not in chosen:
                    used[x["repo"]] += 1
                    chosen.append(x)
        for x in chosen:
            one, two = rng.sample(x["places"], 2)
            root = a.repos / lang / x["repo"]
            x["shown"] = [{**p, "code": "\n".join((root / p["path"]).read_text(errors="replace").split("\n")[p["lines"][0] - 1:p["lines"][1]])} for p in (one, two)]
        picked += chosen
    rng.shuffle(picked)
    a.out.write_text("".join(json.dumps(x) + "\n" for x in picked))
    print(len(picked), "to read")


def table(a):
    rows, answers = [json.loads(x) for x in a.input.read_text().splitlines()], json.loads(a.answers.read_text())
    groups = defaultdict(Counter)
    for i, x in enumerate(rows):
        for g in ("all", x["lang"], *(f"all, told from {bar}" for bar in (0.25, 0.5) if x["chance"] >= bar)):
            groups[g][answers[str(i)], x["proof"]] += 1
    for g, c in sorted(groups.items()):
        real = {p: n for (said, p), n in c.items() if said == "yes"}
        good = sum(n for p, n in real.items() if p.startswith("proven"))
        print(f"{g}: read {sum(c.values())}, real {sum(real.values())}, of which proven {good}", dict(real),
              "| proven but not real", sum(n for (said, p), n in c.items() if said != "yes" and p.startswith("proven")))


def verdict(x):
    said = (x["verdict"] or "none").split()[0]
    return {"Same": "same code", "Equal": "proven", "Mergeable": "proven with a parameter", "Different": "shown different"}.get(said, "not run")


def near(p, q):
    """How much two places of the same file share, from 0 to 1."""
    if p[0] != q[0]:
        return 0.0
    return max(0, min(p[2], q[2]) - max(p[1], q[1]) + 1) / (max(p[2], q[2]) - min(p[1], q[1]) + 1)


def again(a):
    rows, answers = [json.loads(x) for x in a.input.read_text().splitlines()], json.loads(a.answers.read_text())
    families, total = {}, Counter()
    for f in a.found.glob("*.jsonl"):
        families[f.stem] = [json.loads(x) for x in f.read_text().splitlines()]
        for x in families[f.stem]:
            for bar in (0.25, 0.5):
                if x["chance"] >= bar:
                    said = verdict(x)
                    total[bar, said] += 1
                    if said == "proven":
                        code = ["\n".join((a.repos / x["lang"] / x["repo"] / p).read_text(errors="replace").split("\n")[one - 1:last]) for p, one, last in x["members"][:2]]
                        total[bar, "proven, the text differs"] += not same(*code)
    for (bar, p), n in sorted(total.items()):
        print(f"all families told from {bar}: {p} {n} of {sum(v for (b, k), v in total.items() if b == bar and "," not in k)}")
    groups = defaultdict(Counter)
    for i, x in enumerate(rows):
        shown = [(p["path"], *p["lines"]) for p in x["shown"]]
        best = max(((min(max(near(s, m) for m in f["members"]) for s in shown), f["chance"], n)
                    for n, f in enumerate(families.get(f"{x['lang']}-{x['repo']}", []))), default=(0, 0, 0))
        now = families[f"{x['lang']}-{x['repo']}"][best[2]] if best[0] >= 0.7 else None
        for bar in (0.25, 0.5):
            said = "not told" if now is None or now["chance"] < bar else verdict(now)
            groups[f"all, told from {bar}"][answers[str(i)], said] += 1
            if bar == 0.25:
                groups[x["lang"]][answers[str(i)], said] += 1
    for g, c in sorted(groups.items()):
        real = {p: n for (said, p), n in sorted(c.items()) if said == "yes"}
        good, told = sum(n for p, n in real.items() if p.startswith("proven")), sum(n for p, n in real.items() if p != "not told")
        print(f"{g}: real {sum(real.values())}, told {told}, proven {good}, same code {real.get('same code', 0)}", real,
              "| not real but proven", sum(n for (said, p), n in c.items() if said != "yes" and p.startswith("proven")),
              "or same code", sum(n for (said, p), n in c.items() if said != "yes" and p == "same code"))


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("what", choices=["sheet", "table", "again"])
    p.add_argument("input", type=Path)
    p.add_argument("answers", type=Path, nargs="?")
    p.add_argument("--repos", type=Path)
    p.add_argument("--out", type=Path)
    p.add_argument("--found", type=Path)
    p.add_argument("--each", type=int, default=12)
    a = p.parse_args()
    {"sheet": sheet, "table": table, "again": again}[a.what](a)
