#!/usr/bin/env python3
"""The count of unused_fresh.md: unused_fresh.py list|items|sheets|score, see there."""
import collections
import hashlib
import json
import random
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import useful

WANTED, EACH, LEAST, BAR, SIZE = 150, 4, 100, 0.9, 110000


def order(name):
    return hashlib.sha256(f"unused-fresh:{name}".encode()).hexdigest()


def folder(repo):
    return repo.replace("/", "__")


def names(pool, to):
    rows = {}
    for line in open(pool):
        row = json.loads(line)
        rows.setdefault(row["repo"], row)
    rows = sorted(rows.values(), key=lambda r: order(r["repo"]))
    Path(to).mkdir(parents=True, exist_ok=True)
    (Path(to) / "list.txt").write_text("".join(f"{folder(r['repo'])} {r['repo']} {r['commit']}\n" for r in rows))
    print(len(rows), "repositories", dict(collections.Counter(r["lang"] for r in rows)))


def items(name, root, audit):
    root = Path(root)
    try:
        found = [p for p in json.loads(Path(audit).read_text())["problems"] if p["kind"] == "unused"]
    except (OSError, ValueError, KeyError):
        print(json.dumps({"repo": name, "failed": True}))
        return
    print(json.dumps({"repo": name, "failed": False, "total": len(found)}))
    random.Random(f"unused-fresh:{name}").shuffle(found)
    for item in found[:EACH]:
        at = [useful.place(a) for a in item["at"]]
        text = f"What the tool says: {item['why']}\nProposed: {item['next']}\n" + "".join(f"With it: {m}\n" for m in item.get("also", []))
        for n, p in enumerate(at[:4], 1):
            text += f"--- {n}: {p['path']}:{p['lines'][0]}, {p['name']}\n{excerpt(root, p)}\n"
        count = item.get("places", len(at))
        text += f"--- and {count - 4} more\n" if count > 4 else ""
        # A finding on a whole file or folder: the word by which it is loaded.
        asked = list(dict.fromkeys(useful.bare(p["name"]) if p["name"] and p["name"] != p["path"].rsplit("/", 1)[-1] else p["path"].rsplit("/", 1)[-1].split(".")[0] for p in at[:4]))
        useful.search(root, set(asked))
        for word in asked:
            lines = [line for line in useful.SEEN[(root, word)]]
            text += f"Lines of the repository with the word `{word}`: {len(lines)}{', the first 25' if len(lines) > 25 else ''}\n" + "".join(f"  {line[:220]}\n" for line in lines[:25])
        print(json.dumps({"repo": name, "places": at[:12], "told": item.get("chance"), "text": text}))


def excerpt(root, place, most=60):
    try:
        lines = (root / place["path"]).read_text(errors="replace").splitlines()
    except OSError:
        return "(a folder, or a file that cannot be read)"
    part = [line[:240] for line in lines[place["lines"][0] - 1 : place["lines"][1]]]
    if len(part) > most:
        part = part[: most * 2 // 3] + [f"… {len(part) - most} lines cut …"] + part[-most // 3 :]
    return "\n".join(part)


def sheets(home):
    home, got, state = Path(home), [], collections.Counter()
    for line in (home / "list.txt").open():
        name = line.split()[0]
        if len(got) >= WANTED:
            break
        source = home / "items" / f"{name}.jsonl"
        rows = [json.loads(row) for row in source.open()] if source.exists() else []
        state["not copied" if not rows else "not read" if rows[0]["failed"] else "none told" if len(rows) == 1 else "with findings"] += 1
        got += rows[1:][: WANTED - len(got)]
    assert len(got) >= LEAST, f"{len(got)} findings only"
    print(len(got), "findings;", dict(state))
    rng = random.Random("unused-fresh")
    rng.shuffle(got)
    (home / "ask/answers").mkdir(parents=True, exist_ok=True)
    key, files, size = [], [[]], 0
    for x in got:
        mark = f"{rng.getrandbits(40):010x}"
        text = f"\n=== Group {mark} ===\n{x['text']}"
        if files[-1] and size + len(text) > SIZE:
            files.append([])
            size = 0
        files[-1].append(text)
        size += len(text)
        key.append({"id": mark, "repo": x["repo"], "language": x["places"][0]["path"].rsplit(".", 1)[-1], "told": x["told"], "at": x["places"][0]})
    for n, part in enumerate(files, 1):
        name = f"fresh-{n:02}"
        ask = useful.UNUSED.format(answers=home.resolve() / "ask/answers" / f"{name}-JUDGE.txt (JUDGE stands for the name given to you)", n=len(part))
        (home / "ask" / f"{name}.txt").write_text(ask + "".join(part))
    (home / "key.jsonl").write_text("".join(json.dumps(k) + "\n" for k in key))
    print(len(files), "sheets", hashlib.sha256((home / "key.jsonl").read_bytes()).hexdigest())


def score(home):
    home = Path(home)
    key = {k["id"]: k for k in map(json.loads, (home / "key.jsonl").open())}
    votes = collections.defaultdict(dict)
    for path in sorted((home / "ask/answers").glob("fresh-*-*.txt")):
        for line in path.open():
            said = re.match(r"\W*([0-9a-f]{10})\W+(useful|minor|wrong)\b", line)
            if said and said[1] in key:
                votes[path.stem.rsplit("-", 1)[1]][said[1]] = said[2]
    held = len(votes) >= 2
    for reader, said in votes.items():
        right = {i: said.get(i, "wrong") != "wrong" for i in key}
        by = collections.defaultdict(list)
        for i, k in key.items():
            by[k["repo"]].append(right[i])
        rng = random.Random(8)
        draws = sorted(sum(map(sum, s)) / sum(map(len, s)) for s in (rng.choices(list(by.values()), k=len(by)) for _ in range(4000)))
        share = sum(right.values()) / len(key)
        held &= share >= BAR
        print(f"{reader}: {sum(right.values())} of {len(key)} right, {share:.1%} ({draws[100]:.1%} to {draws[-101]:.1%}); useful {sum(v == 'useful' for v in said.values()) / len(key):.1%}; "
              f"mean of {len(by)} repositories {sum(sum(v) / len(v) for v in by.values()) / len(by):.1%}; without an answer {len(key) - len(said)}")
        lang = collections.defaultdict(list)
        for i, k in key.items():
            lang[k["language"]].append(right[i])
        print("  ", ", ".join(f"{name} {sum(v)} of {len(v)}" for name, v in sorted(lang.items(), key=lambda x: -len(x[1])) if len(v) >= 10))
    wrong = collections.Counter(sum(said.get(i, "wrong") == "wrong" for said in votes.values()) for i in key)
    print("called wrong by", dict(sorted(wrong.items())), "readers")
    for i, k in key.items():
        who = [r for r, said in votes.items() if said.get(i, "wrong") == "wrong"]
        if who:
            print("  ", i, k["repo"], f"{k['at']['path']}:{k['at']['lines'][0]} {k['at']['name']}", ", ".join(who))
    print("goal 8:", "HELD" if held else "NOT HELD" if len(votes) >= 2 else "two readers are asked")


if __name__ == "__main__":
    {"list": names, "items": items, "sheets": sheets, "score": score}[sys.argv[1]](*sys.argv[2:])
