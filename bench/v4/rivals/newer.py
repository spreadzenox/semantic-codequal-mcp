"""A new duplicate report of sci, judged as the first one was.

    python newer.py sheets <raw> <trees> <clean raw> <clean trees> <out>
    python newer.py add <out> <answers.jsonl>...
    python newer.py others <raw> <trees> <clean raw> <clean trees> <out>          sheets for the rivals on the unseen ones
    python newer.py clean <raw> <trees> <clean raw> <clean trees> <result.json>   everyone on the unseen ones
    python newer.py bars <raw> <trees> <clean raw> <clean trees> <result.json>
    python newer.py report <raw> <trees> <clean raw> <clean trees> <old raw> <result.json>

`<raw>` holds the rivals' answers, unchanged, and those of the new sci. What a reader has already
judged is not read again, except some pairs drawn by hash and mixed with the new ones: the
reader cannot tell whose a pair is, and the agreement with the earlier verdicts is counted.
Read: the families drawn as before (4 a repository) and the first ten of the report, on the ten
`fresh` repositories; the families drawn and the first five on the twenty repositories of unseen.json, which no
one had looked at while this report was made. `dev` is only counted: bar and order were chosen there.
"""

import collections
import json
import sys
from pathlib import Path

import evaluate as E
import unseen

AGAIN = 30  # pairs judged before, read once more in each round
TOP = 10


def groups_of(raw, tree, tool="sci", setting="default"):
    """The families drawn, and the first ten shown."""
    listed = raw.findings(tool, setting, tree)
    groups = E.families(listed)
    groups.sort(key=lambda g: min(E.digest("draw", tree, m[0], m[1]) for f in g for m in f["members"]))
    return groups[:E.PER_REPOSITORY["sci"]], [[f] for f in listed[:TOP]], len(groups)


def fresh(raw):
    return [t for t in raw.trees if t.startswith("fresh__")]


def everyone():
    """The tools read on the unseen repositories, at the setting kept for each."""
    chosen = json.loads(E.SETTINGS.read_text())["chosen"]
    return {tool: chosen[tool] for tool in ("sci", "jscpd", "PMD CPD", "codebase-memory")}


def sheets(raw, clean, out, others=False):
    known, waiting, items = E.judgments(), collections.defaultdict(list), []
    if others:
        wanted = [(clean, tree, groups_of(clean, tree, tool, setting)[0]) for tool, setting in everyone().items() for tree in clean.trees]
    else:
        wanted = [(source, tree, drawn + first[:TOP if source is raw else 5]) for source, trees in ((raw, fresh(raw)), (clean, clean.trees))
                  for tree in trees for drawn, first, _ in [groups_of(source, tree)]]
    for source, tree, groups in wanted:
        for group in groups:
            pair = E.shown_pair(tree, group)
            if not E.verdict(known, tree, pair) and not E.verdict(waiting, tree, pair):
                row = dict(tree=tree, places=pair, judge="first")
                waiting[tree].append(row)
                items.append((source, row))
    new = len(items)
    twice = {str(r["places"]) for rows in known.values() for r in rows if r["judge"] == "again"}
    again = [(clean, t) for t in clean.trees] if others else [(raw, t) for t in fresh(raw)]
    where = {t: source for source, t in again}
    old = [r for t in where for r in known[t] if r["judge"] == "first" and str(r["places"]) not in twice]
    old.sort(key=lambda r: E.digest("again", r["tree"], *map(str, r["places"])))
    items += [(where[r["tree"]], dict(tree=r["tree"], places=r["places"], judge="again")) for r in old[:AGAIN]]
    items.sort(key=lambda i: E.digest("mixed", i[1]["tree"], *map(str, i[1]["places"])))
    out.mkdir(parents=True, exist_ok=True)
    texts = []
    for i, (source, row) in enumerate(items):
        root = ROOTS[id(source)] / row["tree"].replace("__", "/", 2)
        a, b = row["places"]
        row["id"] = f"P{i:03}"
        texts.append(f"##### {row['id']}  ({row['tree'].split('__')[1]})\n--- {a[0]}:{a[1]}-{a[2]}\n{E.excerpt(root, a)}\n--- {b[0]}:{b[1]}-{b[2]}\n{E.excerpt(root, b)}\n")
    (out / "index.json").write_text(json.dumps([row for _, row in items]))
    for k in range(0, len(texts), 40):
        (out / f"sheet{k // 40:02}.txt").write_text("\n".join(texts[k:k + 40]))
    print(new, "new pairs,", len(items) - new, "read before,", len(texts), "in all")


def add(out, answers):
    index = {row["id"]: row for row in json.loads((out / "index.json").read_text())}
    said = {row["id"]: row for path in answers for row in map(json.loads, path.open())}
    assert set(said) == set(index), set(index) ^ set(said)
    with E.JUDGED.open("a") as judged:
        for name, row in index.items():
            verdict, why = said[name]["verdict"], said[name]["why"]
            assert verdict in ("merge", "same", "false"), said[name]
            if E.common(*row["places"]) > 0:
                verdict, why = "false", "the two places overlap (rule)"
            judged.write(json.dumps(dict(tree=row["tree"], places=row["places"], judge=row["judge"], verdict=verdict, why=why, round=2)) + "\n")


def share(rows):
    """`merge / read, share (range)`, false ones, from (tree, verdict)."""
    if not rows:
        return "| 0 | | | |", {}
    good = sum(v == "merge" for _, v in rows)
    false = sum(v == "false" for _, v in rows)
    low, high = E.interval([(t, v == "merge") for t, v in rows])
    return (f"| {len(rows)} | {good} | {false} | {good / len(rows):.0%} ({low:.0%}–{high:.0%}) |",
            dict(read=len(rows), merge=good, false=false, low=round(low, 3), high=round(high, 3)))


def report(raw, clean, before, target):
    known, result = E.judgments(), {}
    verdict = lambda tree, group: (E.verdict(known, tree, E.shown_pair(tree, group)) or dict(verdict=None))["verdict"]
    print("| What is read | Report | Read | Worth merging | False | Useful share (95 %) |\n|---|---|---|---|---|---|")
    for title, source, trees in (("fresh, new report", raw, fresh(raw)), ("fresh, report before", before, fresh(before)), ("unseen, new report", clean, clean.trees)):
        drawn, top, sizes = [], collections.defaultdict(list), 0
        for tree in trees:
            some, first, size = groups_of(source, tree)
            sizes += size
            drawn += [(tree, verdict(tree, g)) for g in some]
            for n in (5, 10):
                top[n] += [(tree, verdict(tree, g)) for g in first[:n]]
        for what, rows in (("drawn", drawn), ("first 5", top[5]), ("first 10", top[10])):
            missing = sum(v is None for _, v in rows)
            if missing > 0.2 * len(rows):
                continue  # not read
            text, numbers = share([r for r in rows if r[1]])
            print(f"| {title}, {what} | {sizes} families in {len(trees)} repositories {text}" + (f" {missing} not read" if missing else ""))
            result[f"{title}, {what}"] = dict(numbers, families=sizes, missing=missing)

    chosen = json.loads(E.SETTINGS.read_text())["chosen"]
    print("\nUseful families known, whoever found them, and how many each report holds. \"Known before\": found while the first report was judged, "
          "so without the new one's own finds, which it holds by construction. The places that the first report missed were given to those "
          "who built the new one, on fresh as on dev.\n\n| Report | fresh | fresh, known before | dev |\n|---|---|---|---|")
    pools = {part: [(t, r) for t, rows in known.items() if t.startswith(part) for r in rows if r["judge"] == "first" and r["verdict"] == "merge"] for part in ("fresh", "dev")}
    pools["earlier"] = [(t, r) for t, r in pools["fresh"] if not r.get("round")]
    for title, source, tool in (("sci, new", raw, "sci"), ("sci, before", before, "sci"), *((t, raw, t) for t in chosen if t != "sci")):
        cells = [sum(source.says(tool, chosen[tool], t, *r["places"]) for t, r in pool) for pool in pools.values()]
        print(f"| {title} | {cells[0]}/{len(pools['fresh'])} | {cells[2]}/{len(pools['earlier'])} | {cells[1]}/{len(pools['dev'])} |")
        result[f"known, {title}"] = dict(zip(pools, cells))
    result["pool"] = {k: len(v) for k, v in pools.items()}

    pairs = [(E.verdict(known, t, r["places"])["verdict"], r["verdict"]) for t, rows in known.items() for r in rows if r["judge"] == "again"]
    print(f"\nRead twice: {len(pairs)} pairs, {sum(a == b for a, b in pairs)} with the verdict of before, "
          f"{sum((a == 'merge') == (b == 'merge') for a, b in pairs)} agree on worth merging or not. {dict(collections.Counter(pairs))}")
    result["again"] = {f"{a}/{b}": n for (a, b), n in collections.Counter(pairs).items()}
    target.write_text(json.dumps(result, indent=1) + "\n")


def clean_report(clean, target):
    """One row for everyone: repositories, drawn families and readers are the same."""
    known, result, tools = E.judgments(), {}, everyone()
    pool = [(t, r["places"]) for t in clean.trees for r in known[t] if r["judge"] == "first" and r["verdict"] == "merge"]
    told = {f"{tool}": (tool, lambda f: True) for tool in tools}
    told["sci, bar at 0.35"] = ("sci", lambda f: f["score"] >= 0.35)
    told["sci, bar at 0.50"] = ("sci", lambda f: f["score"] >= 0.5)
    told["sci, bar at 0.50, places over 5 lines"] = ("sci", lambda f: f["score"] >= 0.5 and max(m[2] - m[1] + 1 for m in f["members"]) > 5)
    print(f"{len(clean.trees)} repositories that no one had looked at; at most {E.PER_REPOSITORY['sci']} families a repository drawn by hash, read blind.\n\n"
          "| Tool | Setting | Families | Read | Worth merging | Same text, not worth it | False | Useful share (95 %) | Useful in all, estimate | "
          f"Of the {len(pool)} useful known, held | Drawn from others only, held |\n" + "|---" * 11 + "|")
    drawn = {tool: {t: [dict(judge="first", places=E.shown_pair(t, g)) for g in groups_of(clean, t, tool, setting)[0]] for t in clean.trees}
             for tool, setting in tools.items()}
    for title, (tool, keep) in told.items():
        rows, families, estimate = [], 0, 0.0
        for tree in clean.trees:
            groups = groups_of(clean, tree, tool, tools[tool])[0]
            size = len(E.families([f for f in clean.findings(tool, tools[tool], tree) if keep(f)]))
            read = [(tree, E.verdict(known, tree, E.shown_pair(tree, g))["verdict"]) for g in groups if keep(g[0])]
            families += size
            rows += read
            estimate += size * sum(v == "merge" for _, v in read) / len(read) if read else 0
        count = collections.Counter(v for _, v in rows)
        low, high = E.interval([(t, v == "merge") for t, v in rows])
        held = {(t, str(p)): any(keep(f) and E.covers(f, *p) for f in clean.findings(tool, tools[tool], t)) for t, p in pool}
        # Finds of the others that no draw of this tool showed: it does not hold those by construction.
        theirs = [held[t, str(p)] for t, p in pool if not E.verdict(drawn[tool], t, p) and any(E.verdict(drawn[o], t, p) for o in tools if o != tool)]
        print(f"| {title} | {tools[tool]} | {families} | {len(rows)} | {count['merge']} | {count['same']} | {count['false']} | {count['merge'] / len(rows):.0%} "
              f"({low:.0%}–{high:.0%}) | {estimate:.0f} | {sum(held.values())} | {sum(theirs)}/{len(theirs)} |")
        result[title] = dict(setting=tools[tool], families=families, read=len(rows), **count, low=round(low, 3), high=round(high, 3), useful=round(estimate),
                             held=sum(held.values()), pool=len(pool), theirs_held=sum(theirs), theirs=len(theirs))
    target.write_text(json.dumps(result, indent=1) + "\n")


def bars(raw, clean, target):
    """What another bar on the announced chance would give, from what is already read; and is the chance right?"""
    known, result = E.judgments(), {}
    pools = {"fresh, known before": [], "fresh": [], "dev": []}
    for tree, rows in known.items():
        for row in rows:
            if row["judge"] == "first" and row["verdict"] == "merge" and not tree.startswith("unseen"):
                pools[tree.split("__")[0]].append((tree, row["places"]))
                if tree.startswith("fresh") and not row.get("round"):
                    pools["fresh, known before"].append((tree, row["places"]))
    sets = (("unseen", clean, clean.trees), ("fresh", raw, fresh(raw)))
    long = lambda f: max(m[2] - m[1] + 1 for m in f["members"]) > 5
    for title, keep in (("All places", lambda f: True), ("Families whose places all have 5 lines or fewer left out", long)):
        print(f"\n{title}:\n\n| Bar | unseen: families told | drawn, worth merging / read | share (95 %) | false | fresh: families told | drawn, worth merging / read | share (95 %) | false | "
              + " | ".join(f"{name} held (of {len(pool)})" for name, pool in pools.items()) + " |\n|" + "---|" * 12)
        for bar in (0.25, 0.35, 0.40, 0.50, 0.60):
            told = lambda f: f["score"] >= bar and keep(f)
            cells, line = [], {}
            for name, source, trees in sets:
                families = sum(len(E.families([f for f in source.findings("sci", "default", t) if told(f)])) for t in trees)
                read = [(t, E.verdict(known, t, E.shown_pair(t, g))) for t in trees for g in groups_of(source, t)[0] if told(g[0])]
                rows = [(t, v["verdict"]) for t, v in read if v]
                good, false = (sum(v == word for _, v in rows) for word in ("merge", "false"))
                low, high = E.interval([(t, v == "merge") for t, v in rows])
                cells += [families, f"{good}/{len(rows)}", f"{good / len(rows):.0%} ({low:.0%}–{high:.0%})", false]
                line[name] = dict(families=families, merge=good, read=len(rows), false=false, low=round(low, 3), high=round(high, 3))
            for name, pool in pools.items():
                held = sum(any(told(f) and E.covers(f, a, b) for f in raw.findings("sci", "default", t)) for t, (a, b) in pool)
                cells.append(held)
                line[name + " held"] = held
            print(f"| {bar:.2f} | " + " | ".join(map(str, cells)) + " |")
            result[f"{bar:.2f}" + ("" if title == "All places" else ", over 5 lines")] = line
    print("\nIs the announced chance right? Worth merging / read, drawn families and first ones together:\n\n| Announced | unseen | fresh |\n|---|---|---|")
    edges = (0.25, 0.5, 0.7, 0.85, 1.01)
    for low, high in zip(edges, edges[1:]):
        cells = []
        for name, source, trees in sets:
            seen = {}
            for t in trees:
                drawn, first, _ = groups_of(source, t)
                for g in drawn + first:
                    pair = E.shown_pair(t, g)
                    said = E.verdict(known, t, pair)
                    if said and low <= g[0]["score"] < high:
                        seen[t, str(pair)] = said["verdict"] == "merge"
            cells.append(f"{sum(seen.values())}/{len(seen)}" + (f" ({sum(seen.values()) / len(seen):.0%})" if seen else ""))
            result[f"chance {low}, {name}"] = [sum(seen.values()), len(seen)]
        print(f"| {low:.2f}–{min(high, 1):.2f} | {cells[0]} | {cells[1]} |")
    target.write_text(json.dumps(result, indent=1) + "\n")


if __name__ == "__main__":
    command, *paths = sys.argv[1], *map(Path, sys.argv[2:])
    if command == "add":
        add(paths[0], paths[1:])
    else:
        raw, clean = E.Raw(paths[0], paths[1]), E.Raw(paths[2], paths[3])
        clean.trees = [t for t in clean.trees if not unseen.withdrawn(t.removeprefix("unseen__").replace("__", "/", 1))]
        ROOTS = {id(raw): paths[1], id(clean): paths[3]}
        if command == "sheets":
            sheets(raw, clean, paths[4])
        elif command == "others":
            sheets(raw, clean, paths[4], others=True)
        elif command == "clean":
            clean_report(clean, paths[4])
        elif command == "bars":
            bars(raw, clean, paths[4])
        else:
            report(raw, clean, E.Raw(paths[4], paths[1]), paths[5])
