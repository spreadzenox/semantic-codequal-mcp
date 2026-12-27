"""The report of duplicated code: labels for its model, and sci against the kept answers of the others.

    python worth.py judged <trees> > pairs.jsonl             the `dev` pairs already judged blind, for the jury
    python worth.py drawn <raw> <trees> <n> [<told.jsonl>] > pairs.jsonl
                                                             `n` families a tool and repository, for the jury:
                                                             the others', or sci's when its report is given
    python worth.py agree <pairs.jsonl> <votes.jsonl>...     the jury against the blind judge
    python worth.py report <raw> <trees> <n> <told.jsonl> <votes.jsonl>...
    python worth.py heads <trees> <told.jsonl> <least chance> > pairs.jsonl     the first ten in several orders, for the jury
    python worth.py orders <trees> <told.jsonl> <least chance> <votes.jsonl>... which order puts the useful ones first

`told.jsonl` is what `families told` (crates/sci-engine/examples) prints for the `dev` trees; the
others' answers are those of `rivals/scan.py`. Only `dev` is ever read: the other half of the
blind judgments belongs to those who judge the result.
"""

import collections
import itertools
import json
import math
import random
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE / "rivals"))
import evaluate as E  # noqa: E402
from jury import key  # noqa: E402

LIMIT = 200  # families of sci's report that are read, as `sci duplicates --limit 200`
RIVALS = ("jscpd", "PMD CPD", "codebase-memory", "dupehound", "fossil", "jscpd --semantic", "jscpd, as shipped", "jscpd, copies and renamed")


def rows(path):
    with Path(path).open() as lines:
        return [json.loads(line) for line in lines]


def blind():
    """The blind judgments of the `dev` repositories."""
    with E.JUDGED.open() as lines:
        kept = [json.loads(line) for line in lines if '"tree": "dev__' in line]
    return [row for row in kept if row["judge"] == "first"]


def as_pair(trees, tree, places):
    """Two places as `jury.py` reads them."""
    _, lang, repo = tree.split("__", 2)
    root = trees / tree.replace("__", "/", 2)
    side = [dict(path=p[0], start_line=p[1], end_line=p[2], code=E.excerpt(root, p)) for p in places]
    return dict(repo=repo, lang=lang, tree=tree, a=side[0], b=side[1])


def votes(paths):
    out = collections.defaultdict(dict)
    for row in itertools.chain.from_iterable(map(rows, paths)):
        out[row["key"]][row["model"].split("/")[-1]] = row["vote"]
    return out


def merges(said):
    """Every voter would merge; `None` when one is missing. The jury is kinder than the blind judge, and
    is closest to it when it is unanimous (see `agree`)."""
    return None if len(said) < 2 else all(v == "merge" for v in said.values())


class Told(E.Raw):
    """The kept answers of the others, and a new report of sci."""

    def __init__(self, raw, trees, told=None):
        super().__init__(raw, trees)
        self.trees = [t for t in self.trees if t.startswith("dev__")]
        self.told = collections.defaultdict(list)
        for row in rows(told) if told else ():
            self.told[f"dev__{row['lang']}__{row['repo']}"].append(row)
        self.settings = json.loads(E.SETTINGS.read_text())["chosen"]

    def findings(self, tool, setting, tree):
        return self.told[tree][:LIMIT] if tool == "sci" else super().findings(tool, setting, tree)

    def tools(self):
        return ["sci", *RIVALS]

    def drawn(self, tool, tree, count):
        """Families of a tool, and the first of them by the dice of `evaluate.py`."""
        groups = E.families(self.findings(tool, self.settings[tool], tree))
        groups.sort(key=lambda g: min(E.digest("draw", tree, m[0], m[1]) for f in g for m in f["members"]))
        return len(groups), [E.shown_pair(tree, g) for g in groups[:count]]


def drawn(raw, trees, count):
    """The others' families, or those of a new report of sci: the others' do not change."""
    seen = collections.defaultdict(list)
    for tree in raw.trees:
        for tool in ["sci"] if raw.told else RIVALS:
            for pair in raw.drawn(tool, tree, count)[1]:
                row = dict(tree=tree, places=pair, judge="first")
                if not E.verdict(seen, tree, pair):
                    seen[tree].append(row)
                    print(json.dumps(as_pair(trees, tree, pair)))


def agree(pairs, said):
    """The jury against the blind judge, on the pairs both have read."""
    judge = {(r["tree"], *map(str, r["places"])): r["verdict"] for r in blind()}
    table, each = collections.Counter(), collections.defaultdict(collections.Counter)
    for pair in pairs:
        places = [[pair[s]["path"], pair[s]["start_line"], pair[s]["end_line"]] for s in "ab"]
        verdict, own = judge[(pair["tree"], *map(str, places))], said.get(key(pair), {})
        for model, vote in own.items():
            each[model][verdict == "merge", vote == "merge"] += 1
        table[verdict == "merge", merges(own)] += 1
    for name, t in [*each.items(), ("jury", table)]:
        right, all_ = t[True, True], sum(v for k, v in t.items() if k[1] is not None)
        print(f"{name}: {all_} read, agree {(right + t[False, False]) / all_:.0%}, says merge {right + t[False, True]}: "
              f"{right / max(1, right + t[False, True]):.0%} right, finds {right / max(1, right + t[True, False]):.0%}; {dict(t)}")


def report(raw, trees, count, said):
    known, missing = collections.defaultdict(list), 0
    lines, useful = {}, collections.defaultdict(list)
    for tree in raw.trees:
        for tool in raw.tools():
            total, pairs = raw.drawn(tool, tree, count)
            line = lines.setdefault(tool, dict(families=0, read=[], all=0.0))
            line["families"] += total
            verdicts = []
            for pair in pairs:
                row = E.verdict(known, tree, pair)
                if row is None:
                    verdict = merges(said.get(key(as_pair(trees, tree, pair)), {}))
                    missing += verdict is None
                    if verdict is None:
                        continue
                    row = dict(tree=tree, places=pair, judge="first", verdict="merge" if verdict else "same")
                    known[tree].append(row)
                    if verdict and E.common(*pair) <= 0:
                        useful[tree].append(row)
                row.setdefault("by", set()).add(tool)
                verdicts.append(row["verdict"] == "merge")
            line["read"] += [(tree, v) for v in verdicts]
            line["all"] += total * sum(verdicts) / max(1, len(verdicts))
    pool = [r for rs in useful.values() for r in rs]
    judged = [r for r in blind() if r["verdict"] == "merge"]
    print(f"{len(raw.trees)} repositories; {len(pool)} families the jury would merge, {len(judged)} the blind judge would; {missing} pairs not judged\n")
    print("| Tool | Families | Read | Useful share, jury (95 %) | Useful in all, estimate | Of the jury's useful | drawn from others | Of the blind judge's useful |")
    print("|---|---|---|---|---|---|---|---|")
    for tool, line in lines.items():
        says = lambda r: raw.says(tool, raw.settings[tool], r["tree"], *r["places"])  # noqa: E731
        low, high = E.interval(line["read"])
        others = [r for r in pool if tool not in r["by"]]
        good = sum(v for _, v in line["read"]) / len(line["read"])
        print(f"| {tool} | {line['families']} | {len(line['read'])} | {good:.0%} ({low:.0%}–{high:.0%}) | {line['all']:.0f} | "
              f"{sum(map(says, pool))}/{len(pool)} | {sum(map(says, others))}/{len(others)} | {sum(map(says, judged))}/{len(judged)} |")
    return known


ORDERS = {
    "code to remove x chance": lambda f: f["saved"] * f["chance"],
    "chance": lambda f: (f["chance"], f["saved"]),
    "chance squared x logarithm of the code": lambda f: math.log2(1 + f["saved"]) * f["chance"] ** 2,
    "chance cubed x logarithm of the code": lambda f: math.log2(1 + f["saved"]) * f["chance"] ** 3,
    "chance x logarithm of the code": lambda f: math.log2(1 + f["saved"]) * f["chance"],
    "code to remove": lambda f: (f["saved"], f["chance"]),
}


def heads(trees, told, least):
    """The first families of each report in several orders: `(order, tree, rank, pair)`."""
    of = collections.defaultdict(list)
    for row in rows(told):
        if row["chance"] >= least and row["rank"] != "foreign":
            of[f"dev__{row['lang']}__{row['repo']}"].append(row)
    for order, by in ORDERS.items():
        for tree, families in of.items():
            for n, f in enumerate(sorted(families, key=by, reverse=True)[:10]):
                yield order, tree, n, f, as_pair(trees, tree, f["members"][:2])


def orders(trees, told, least, said):
    """What is read first is what is believed: useful families among the first of each report."""
    read = collections.defaultdict(list)
    for order, _, n, f, pair in heads(trees, told, least):
        good = merges(said.get(key(pair), {}))
        if good is None:
            read[order, "missing"].append(n)
            continue
        read[order, 10].append((good, f["saved"]))
        if n < 5:
            read[order, 5].append((good, f["saved"]))
    print("| Order | Useful, first 5 | first 10 | Statements to remove in the useful of the first 10 | not judged |")
    print("|---|---|---|---|---|")
    for order in ORDERS:
        share = [f"{sum(g for g, _ in read[order, k]) / len(read[order, k]):.0%} of {len(read[order, k])}" for k in (5, 10)]
        print(f"| {order} | {share[0]} | {share[1]} | {sum(s for g, s in read[order, 10] if g)} | {len(read[order, 'missing'])} |")


if __name__ == "__main__":
    command, *args = sys.argv[1:]
    random.seed(7)
    if command == "judged":
        for row in blind():
            print(json.dumps(as_pair(Path(args[0]), row["tree"], row["places"])))
    elif command == "drawn":
        drawn(Told(Path(args[0]), Path(args[1]), args[3] if len(args) > 3 else None), Path(args[1]), int(args[2]))
    elif command == "heads":
        for line in {json.dumps(pair) for *_, pair in heads(Path(args[0]), args[1], float(args[2]))}:
            print(line)
    elif command == "orders":
        orders(Path(args[0]), args[1], float(args[2]), votes(args[3:]))
    elif command == "agree":
        agree(rows(args[0]), votes(args[1:]))
    else:
        report(Told(Path(args[0]), Path(args[1]), args[3]), Path(args[1]), int(args[2]), votes(args[4:]))
