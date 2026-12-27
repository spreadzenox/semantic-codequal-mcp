"""Task 1, second half: choose settings, draw the blind sample, count.

    python evaluate.py tune <raw> <trees> <pairs dir>          best setting of each rival -> settings.json
    python evaluate.py sample <raw> <trees> <out dir>          what is left to judge, tool names hidden
    python evaluate.py add <raw> <trees> <out dir> first|second <answers.jsonl>...
    python evaluate.py report <raw> <trees>                    tables, from judgments.jsonl
"""

import collections
import functools
import hashlib
import json
import random
import sys
from pathlib import Path

import tools as T

HERE = Path(__file__).resolve().parent
JUDGED = HERE / "judgments.jsonl"
SETTINGS = HERE / "settings.json"
PER_REPOSITORY = collections.defaultdict(lambda: 2, sci=4)  # families read per tool and repository
SHOWN = 45  # lines of a place shown to a judge


def digest(*parts):
    return hashlib.sha256("|".join(map(str, parts)).encode()).hexdigest()


def common(a, b):
    return min(a[2], b[2]) - max(a[1], b[1]) + 1 if a[0] == b[0] else 0


def alike(a, b, least=0.5):
    """Two places are one: shared lines over all their lines."""
    shared = common(a, b)
    return shared > 0 and shared >= least * (a[2] - a[1] + b[2] - b[1] + 2 - shared)


def covers(finding, a, b):
    """The finding says that a and b are the same code: half of each lies in two of its places."""
    def hit(place, target):
        return common(place, target) >= 0.5 * (target[2] - target[1] + 1)
    left = [i for i, m in enumerate(finding["members"]) if hit(m, a)]
    right = [i for i, m in enumerate(finding["members"]) if hit(m, b)]
    return any(i != j for i in left for j in right)


def families(findings):
    """Pairs that share a place are one family, for every tool alike."""
    parent = list(range(len(findings)))

    def root(i):
        while parent[i] != i:
            parent[i] = parent[parent[i]]
            i = parent[i]
        return i

    owners = collections.defaultdict(list)  # place -> findings that name it
    for i, finding in enumerate(findings):
        for m in finding["members"]:
            owners[tuple(m)].append(i)
    before = []  # places of the same file that may still overlap the next one
    for place in sorted(owners):
        first = owners[place][0]
        for i in owners[place][1:]:
            parent[root(i)] = root(first)
        before = [p for p in before if p[0] == place[0] and p[2] >= place[1]]
        for other in before:
            if root(owners[other][0]) != root(first) and alike(place, other):
                parent[root(owners[other][0])] = root(first)
        before.append(place)
    groups = collections.defaultdict(list)
    for i, finding in enumerate(findings):
        groups[root(i)].append(finding)
    return [sorted(g, key=lambda f: digest("finding", sorted(map(str, f["members"])))) for g in groups.values()]


class Raw:
    def __init__(self, raw, trees):
        self.raw = raw
        self.trees = sorted("__".join(p.parts[-3:]) for p in trees.glob("*/*/*") if p.is_dir())

    @functools.lru_cache(None)
    def _read(self, tool, run, tree):
        path = self.raw / T.program(tool) / run / tree
        found = json.loads((path / "findings.json").read_text())
        cost = json.loads((path / "cost.json").read_text())
        return [dict(f, members=[m[:3] for m in f["members"]]) for f in found if len(f["members"]) > 1], cost

    def findings(self, tool, setting, tree):
        run, keep = T.KEPT.get(T.program(tool), {}).get(setting, (setting, None))
        found = self._read(tool, run, tree)[0]
        return [f for f in found if keep(f)] if keep else found

    @functools.lru_cache(None)
    def _by_path(self, tool, setting, tree):
        out = collections.defaultdict(list)
        for f in self.findings(tool, setting, tree):
            for path in {m[0] for m in f["members"]}:
                out[path].append(f)
        return out

    def says(self, tool, setting, tree, a, b):
        """The tool reports a and b as the same code."""
        return any(covers(f, a, b) for f in self._by_path(tool, setting, tree)[a[0]])

    def cost(self, tool, setting, tree):
        return self._read(tool, T.KEPT.get(T.program(tool), {}).get(setting, (setting,))[0], tree)[1]


def settings_of(tool):
    return [*T.SCANS[tool][2], *T.KEPT.get(tool, {})]


def tune(raw, pairs_dir):
    """Best setting on the `dev` trees: mean of two F1.

    One on pairs labelled before by the jury (open models, not Claude), which sci's first pass had
    proposed; the other on the blind judgments, once there are some, which come from all tools.
    """
    sys.path.insert(0, str(HERE.parent))
    from jury import key
    votes = collections.defaultdict(list)
    for path in sorted(pairs_dir.glob("votes-[123].jsonl")):
        for line in path.open():
            vote = json.loads(line)
            votes[vote["key"]].append(vote["vote"])
    trees = {tuple(t.split("__", 2)[1:]): t for t in raw.trees if t.startswith("dev__")}
    pairs = {}
    for path in sorted(pairs_dir.glob("pairs-[123].jsonl")):
        for line in path.open():
            pair = json.loads(line)
            tree = trees.get((pair["lang"], pair["repo"]))
            said = votes.get(key(pair), [])
            if tree is None or len(said) < 2 or not all((ARGS_TREES / tree.replace("__", "/", 2) / pair[s]["path"]).exists() for s in "ab"):
                continue
            pairs[key(pair)] = (tree, *([pair[s]["path"], pair[s]["start_line"], pair[s]["end_line"]] for s in "ab"),
                                2 * said.count("dup") > len(said))
    truth = sum(p[3] for p in pairs.values())
    print(f"{len(pairs)} labelled pairs in {len({p[0] for p in pairs.values()})} trees, {truth} duplicates\n")
    blind = [(tree, *row["places"], row["verdict"] == "merge") for tree, rows in judgments().items() if tree.startswith("dev__")
             for row in rows if row["judge"] == "first"]
    print(f"{len(blind)} blind judgments, {sum(b[3] for b in blind)} worth merging\n")
    print("| Tool | Setting | Duplicates found | Others reported | Precision | Recall | F1 | Blind: useful found | others reported | F1 | Mean F1 |")
    print("|---|---|---|---|---|---|---|---|---|---|---|")
    chosen, table = {}, []
    for tool in T.SCANS:
        best = None
        for setting in settings_of(tool):
            scores = []
            for labelled in (list(pairs.values()), blind):
                hits = collections.Counter(good for tree, a, b, good in labelled if raw.says(tool, setting, tree, a, b))
                precision = hits[True] / max(1, hits[True] + hits[False])
                recall = hits[True] / max(1, sum(x[3] for x in labelled))
                scores.append((hits[True], hits[False], precision, recall, 2 * precision * recall / max(1e-9, precision + recall)))
            (found, others, precision, recall, f1), (useful, useless, *_, blind_f1) = scores
            mean = (f1 + blind_f1) / 2 if blind else f1
            print(f"| {tool} | {setting} | {found} | {others} | {precision:.2f} | {recall:.2f} | {f1:.3f} | {useful} | {useless} | {blind_f1:.3f} | {mean:.3f} |")
            table.append(dict(tool=tool, setting=setting, found=found, others=others, f1=round(f1, 4), blind_f1=round(blind_f1, 4)))
            if best is None or mean > best[0]:
                best = (mean, setting)
        chosen[tool] = best[1] if tool != "sci" else "default"
    chosen.update({row: setting for row, (_, setting) in T.ALSO.items()})
    SETTINGS.write_text(json.dumps(dict(chosen=chosen, pairs=len(pairs), duplicates=truth, tried=table), indent=1) + "\n")
    print(chosen)


@functools.lru_cache(None)
def drawn(raw):
    """(tool, tree, families, families read) with the same dice for every tool."""
    out = []
    for tool, setting in json.loads(SETTINGS.read_text())["chosen"].items():
        for tree in raw.trees:
            groups = families(raw.findings(tool, setting, tree))
            groups.sort(key=lambda g: min(digest("draw", tree, m[0], m[1]) for f in g for m in f["members"]))
            out.append((tool, tree, groups, groups[:PER_REPOSITORY[tool]]))
    return out


def shown_pair(tree, group):
    """The two places a judge sees for a family: taken from one answer of the tool, by hash."""
    members = sorted(group[0]["members"], key=lambda m: digest("place", tree, *m))
    first = members[0]
    second = next((m for m in members[1:] if not alike(m, first)), members[1])
    return sorted([first, second])


def judgments():
    out = collections.defaultdict(list)
    if JUDGED.exists():
        for line in JUDGED.open():
            row = json.loads(line)
            out[row["tree"]].append(row)
    return out


def verdict(known, tree, pair, judge="first"):
    """The judgment of this pair, or of one that shows nearly the same lines."""
    for row in known[tree]:
        a, b = row["places"]
        if row["judge"] == judge and (alike(a, pair[0], 0.7) and alike(b, pair[1], 0.7) or alike(a, pair[1], 0.7) and alike(b, pair[0], 0.7)):
            return row
    return None


def excerpt(root, place):
    path, first, last = place
    lines = (root / path).read_text(errors="replace").split("\n")[first - 1:last]
    if len(lines) > SHOWN:
        cut = len(lines) - SHOWN
        lines = [*lines[:SHOWN * 2 // 3], f"    [... {cut} lines not shown ...]", *lines[-(SHOWN // 3):]]
    return "\n".join(line[:180] for line in lines)


def sample(raw, out):
    known, items = judgments(), []
    waiting = collections.defaultdict(list)
    for tool, tree, _, read in drawn(raw):
        for group in read:
            pair = shown_pair(tree, group)
            row = dict(tree=tree, places=pair, judge="first")
            if not verdict(known, tree, pair) and not verdict(waiting, tree, pair):
                waiting[tree].append(row)
                items.append(row)
    items.sort(key=lambda r: digest("order", r["tree"], *map(str, r["places"])))
    out.mkdir(parents=True, exist_ok=True)
    index = []
    texts = []
    for i, row in enumerate(items):
        root = ARGS_TREES / row["tree"].replace("__", "/", 2)
        name = f"P{i:03}"
        index.append(dict(id=name, **row))
        a, b = row["places"]
        texts.append(f"##### {name}  ({row['tree'].split('__')[1]})\n--- {a[0]}:{a[1]}-{a[2]}\n{excerpt(root, a)}\n--- {b[0]}:{b[1]}-{b[2]}\n{excerpt(root, b)}\n")
    (out / "index.json").write_text(json.dumps(index))
    for old in out.glob("sheet*.txt"):
        old.unlink()
    for k in range(0, len(texts), 40):
        (out / f"sheet{k // 40:02}.txt").write_text("\n".join(texts[k:k + 40]))
    print(len(items), "pairs left to judge in", out)


def add(folder, judge, answers):
    """Judgments of a drawn sample, with the pair they are about, into judgments.jsonl."""
    index = {row["id"]: row for row in json.loads((folder / "index.json").read_text())}
    if judge == "second":  # its sheets had other numbers
        index = {new: index[old] for new, old in json.loads((folder / "second.json").read_text()).items()}
    with JUDGED.open("a") as out:
        for path in answers:
            for line in path.open():
                said = json.loads(line)
                row = index.pop(said["id"])
                a, b = row["places"]
                if common(a, b) > 0:  # one block shifted onto itself is no copy, whoever reads it
                    said.update(verdict="false", why="the two places overlap (rule)")
                assert said["verdict"] in ("merge", "same", "false"), said
                out.write(json.dumps(dict(tree=row["tree"], places=row["places"], judge=judge, verdict=said["verdict"], why=said["why"])) + "\n")
    print(len(index), "pairs without an answer")


def interval(rows, draws=4000):
    """95 % interval of the share of useful ones: repositories are drawn again, then their pairs kept."""
    rng, groups = random.Random(7), collections.defaultdict(list)
    for tree, good in rows:
        groups[tree].append(good)
    names, shares = sorted(groups), []
    for _ in range(draws):
        picked = [x for _ in names for x in groups[rng.choice(names)]]
        shares.append(sum(picked) / len(picked))
    shares.sort()
    return shares[int(draws * 0.025)], shares[int(draws * 0.975)]


def report(raw):
    known = collections.defaultdict(list, {tree: rows for tree, rows in judgments().items() if tree in raw.trees})
    chosen = json.loads(SETTINGS.read_text())["chosen"]
    result = {}
    for part, trees in (("dev", "dev__"), ("fresh", "fresh__"), ("all", "")):
        rows, sizes, missing = collections.defaultdict(list), collections.defaultdict(dict), 0
        pool = [(tree, row) for tree, judged in known.items() if tree.startswith(trees) for row in judged
                if row["judge"] == "first" and row["verdict"] == "merge"]
        for tool, tree, groups, read in drawn(raw):
            if not tree.startswith(trees):
                continue
            sizes[tool][tree] = len(groups)
            for group in read:
                pair = shown_pair(tree, group)
                row = verdict(known, tree, pair)
                if row is None:
                    missing += 1
                    continue
                rows[tool].append((tree, row["verdict"]))
        found = {tool: [raw.says(tool, setting, tree, *row["places"]) for tree, row in pool]
                 for tool, setting in chosen.items()}
        print(f"\n### {part}: {len({t for s in sizes.values() for t in s})} repositories, {len(pool)} useful families known, {missing} pairs not judged\n")
        print("| Tool | Setting | Families | Read | Worth merging | Same text, not worth it | False | Useful share (95 %) | Useful in all, estimate | Of the known useful, found | …drawn from other tools | Only this tool |")
        print("|---|---|---|---|---|---|---|---|---|---|---|---|")
        for tool, setting in chosen.items():
            read = rows[tool]
            if not read:
                continue
            count = collections.Counter(v for _, v in read)
            low, high = interval([(t, v == "merge") for t, v in read])
            by_tree = collections.defaultdict(list)
            for tree, v in read:
                by_tree[tree].append(v == "merge")
            useful = sum(sizes[tool][tree] * sum(v) / len(v) for tree, v in by_tree.items())
            others = [ok for ok, (tree, row) in zip(found[tool], pool) if not any(
                verdict({tree: [row]}, tree, shown_pair(tree, g)) for t, tr, _, r in drawn(raw) if t == tool and tr == tree for g in r)]
            alone = sum(ok and not any(found[o][i] for o in chosen if T.program(o) != T.program(tool)) for i, ok in enumerate(found[tool]))
            line = dict(setting=setting, families=sum(sizes[tool].values()), read=len(read), merge=count["merge"], same=count["same"],
                        false=count["false"], low=round(low, 3), high=round(high, 3), useful=round(useful), found=sum(found[tool]),
                        pool=len(pool), others_found=sum(others), others=len(others), alone=alone)
            result[f"{part}/{tool}"] = line
            print(f"| {tool} | {setting} | {line['families']} | {line['read']} | {line['merge']} | {line['same']} | {line['false']} | "
                  f"{count['merge'] / len(read):.0%} ({low:.0%}–{high:.0%}) | {line['useful']} | {line['found']}/{len(pool)} | "
                  f"{line['others_found']}/{line['others']} | {alone} |")
    second = [(verdict(known, tree, row["places"]), row) for tree, rs in known.items() for row in rs if row["judge"] == "second"]
    if second:
        same = sum(a["verdict"] == b["verdict"] for a, b in second)
        useful = sum((a["verdict"] == "merge") == (b["verdict"] == "merge") for a, b in second)
        table = collections.Counter((a["verdict"], b["verdict"]) for a, b in second)
        print(f"\nSecond judge: {len(second)} pairs read again, {same} with the same verdict, {useful} agree on worth merging or not. {dict(table)}")
        result["second"] = dict(read=len(second), same=same, useful=useful, table={"/".join(k): v for k, v in table.items()})
    return result


if __name__ == "__main__":
    command, raw_dir, ARGS_TREES = sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3])
    RAW = Raw(raw_dir, ARGS_TREES)
    if command == "tune":
        tune(RAW, Path(sys.argv[4]))
    elif command == "add":
        add(Path(sys.argv[4]), sys.argv[5], [Path(p) for p in sys.argv[6:]])
    elif command == "sample":
        sample(RAW, Path(sys.argv[4]))
    else:
        out = report(RAW)
        if len(sys.argv) > 4:
            Path(sys.argv[4]).write_text(json.dumps(out, indent=1) + "\n")
