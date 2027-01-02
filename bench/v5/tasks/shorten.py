#!/usr/bin/env python3
"""Idea E1, replayed offline on recorded sessions: could a hook shorten what a search returns, so that its own line costs nothing?

    shorten.py <dir of transcripts>… --tasks <tasks.jsonl>… --repos <dir> --sci <program> --work <empty dir> [--out out.json]

The sessions are those of bench/v4 (opencode, which logs each output whole), on its public tasks only. A search is a call of
`grep`, or of a shell whose command names grep or rg, and whose output is made of places (`path:line:text` in any of its layouts).

The output rewritten: each file named once, indents dropped, texts cut at 160 characters, files of tests last, at most `--each` lines
with their text for a file (definitions first), the others by their number only. Nothing is hidden without being counted.

Asked of it: characters lost; of the lines the agent opened afterwards, those still there; and, when no search had shown the
helper before the agent wrote, how often one line of `sci find` on the words searched would have named it.
"""
import argparse
import gzip
import json
import os
import re
import subprocess
import sys
from collections import Counter
from pathlib import Path

PLACE = re.compile(r"^(?P<path>/?[\w@+.\-/\[\]()]*[\w\])]\.\w+)[:-](?P<line>\d+)[:-](?P<text>.*)$")
FILE = re.compile(r"^(/?[\w@+.\-/\[\]()]+\.\w+):$")
UNDER = re.compile(r"^\s+Line (\d+): ?(.*)$")
ALONE = re.compile(r"^(\d+)[:-](.*)$")
DEFINES = re.compile(r"^\s*(export |public |private |protected |static |async |pub(\(\w+\))? |final |abstract |override |default )*(def|class|function|func|fn|interface|struct|enum|trait|type|const [\w$]+ = (async )?(\(|function))\b")
TEST = re.compile(r"(^|/)(tests?|__tests__|spec|e2e)/|(^|/)test_|[._-](test|spec)\.\w+$")
SHELL = re.compile(r"\b(rg|grep)\b")


def places(output, one):
    """`[(path, line, text)]` and the lines that are no place; `one`: the only file a bare `12:text` can mean."""
    out, rest, at = [], [], None
    for row in output.splitlines():
        if m := FILE.match(row):
            at = m[1]
        elif (m := UNDER.match(row)) and at:
            out.append((at, int(m[1]), m[2]))
        elif m := PLACE.match(row):
            out.append((m["path"], int(m["line"]), m["text"]))
        elif one and (m := ALONE.match(row)):
            out.append((one, int(m[1]), m[2]))
        elif row.strip() and row.strip() != "--":
            rest.append(row)
    return out, rest


def shorter(found, rest, each, wide=160):
    files = {}
    for path, line, text in found:
        files.setdefault(path, []).append((line, text.strip()))
    rows, told, numbered = [], set(), set()
    for path, hits in sorted(files.items(), key=lambda f: (bool(TEST.search(f[0])), not any(DEFINES.match(t) for _, t in f[1]))):
        room = each if not TEST.search(path) else max(1, each // 3)
        first = sorted(hits, key=lambda h: not DEFINES.match(h[1]))[:room]
        rows.append(path)
        for line, text in sorted(first):
            rows.append(f" {line}: {text[:wide]}")
            told.add((path, line))
        left = [str(n) for n, _ in hits if (path, n) not in told]
        if left:
            numbered.update((path, int(n)) for n in left[:200])
            rows.append(f" also {', '.join(left[:200])}" + (f" and {len(left) - 200} more" if len(left) > 200 else ""))
    return "\n".join([*rest, *rows]), told, told | numbered


def inside(path):
    return re.sub(r"^/work/|^\./", "", path)


def opened(part):
    """The places a call opens: `(file, first, last)`; last is None when the end is not said."""
    x, tool = part["state"]["input"], part["tool"]
    if tool == "read" and x.get("path", x.get("filePath")):
        first = int(x.get("offset") or 1)
        return [(inside(x.get("path") or x["filePath"]), first, first + int(x["limit"]) - 1 if x.get("limit") else None)]
    if tool in ("bash", "shell"):
        return [(inside(m[3]), int(m[1]), int(m[2])) for m in re.finditer(r"sed -n ['\"]?(\d+),(\d+)p['\"]? ([^\s;|&]+)", x.get("command", ""))]
    return []


def words(pattern):
    """What a hook can ask of sci from a search: its words, names taken apart."""
    text = re.sub(r"\\[a-zA-Z]|[^\w]", " ", pattern)
    text = re.sub(r"([a-z0-9])([A-Z])", r"\1 \2", text.replace("_", " "))
    return " ".join(dict.fromkeys(w for w in text.split() if len(w) > 2))[:300]


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("dirs", type=Path, nargs="+")
    p.add_argument("--tasks", type=Path, nargs="+", required=True)
    p.add_argument("--repos", type=Path, required=True)
    p.add_argument("--sci", required=True)
    p.add_argument("--work", type=Path, required=True)
    p.add_argument("--each", type=int, nargs="+", default=[5, 8, 15, 1000])
    p.add_argument("--out", type=Path)
    a = p.parse_args()
    sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "v4"))
    import judge
    tasks = {t["id"]: t for f in a.tasks for t in map(json.loads, f.read_text().splitlines())}
    sums, kept, sessions = {n: Counter() for n in a.each}, {n: Counter() for n in a.each}, 0
    laid, answers, missed, names = {}, {}, [], Counter()

    def ask(task, query):
        if (task["id"], query) not in answers:
            if task["id"] not in laid:
                laid[task["id"]] = a.work / task["id"]
                if not laid[task["id"]].exists():
                    judge.lay(task, a.repos, laid[task["id"]])
            run = subprocess.run([a.sci, "find", *query.split(), "--json", "--repo", str(laid[task["id"]])], capture_output=True, text=True,
                                 env={**os.environ, "XDG_CACHE_HOME": str(a.work / "cache")})
            try:
                answers[task["id"], query] = [(f["path"], f["name"].replace("#", ".").split(".")[-1]) for f in json.loads(run.stdout)["found"]]
            except (ValueError, KeyError):
                answers[task["id"], query] = None
        return answers[task["id"], query]

    for d in a.dirs:
        for f in sorted(d.glob("*.jsonl.gz")):
            task = next((t for i, t in tasks.items() if f"-{i}-" in f.name), None)
            if not task:
                continue  # not a public task: not read
            sessions += 1
            names[task["id"]] += 1
            calls = [e["part"] for e in map(json.loads, (x for x in gzip.open(f, "rt") if x.startswith("{"))) if e["type"] == "tool_use"]
            helper = task["helper"] and (task["helper"]["file"], task["helper"]["function"].split(".")[-1])
            shown, asked, wrote = False, [], False
            for n, c in enumerate(calls):
                x, output = c["state"]["input"], c["state"].get("output") or ""
                for m in sums.values():
                    m["all"] += len(output)
                if c["tool"] in ("edit", "write", "patch"):
                    wrote = True
                if not wrote and helper and re.search(rf"(?<![\w$]){re.escape(helper[1])}(?![\w$])", output):
                    shown = True
                command = x.get("command", "")
                if not (c["tool"] == "grep" or c["tool"] in ("bash", "shell") and SHELL.search(command)):
                    continue
                target = x.get("path", "") if c["tool"] == "grep" else (re.findall(r"[\w./-]+\.\w+(?=\s*(?:$|[|;&]|2>))", command) or [""])[-1]
                found, rest = places(output, target if re.search(r"\.\w+$", target) else None)
                pattern = x.get("pattern") or " ".join(m[0] or m[1] for m in re.findall(r"(?:grep|rg)\b[^'\"|]*(?:\"([^\"]*)\"|'([^']*)')", command))
                if not wrote and pattern:
                    asked.append(pattern)
                for each, s in sums.items():
                    s["searches"] += 1
                    s["search chars"] += len(output)
                    if len(found) < 3 or len(rest) > len(found):
                        s["left alone"] += 1
                        s["after"] += len(output)
                        continue
                    text, told, placed = shorter(found, rest, each)
                    if len(text) >= len(output):
                        text, told = output, {(p, n) for p, n, _ in found}
                        placed = told
                    s["rewritten"] += 1
                    s["rewritten chars"] += len(output)
                    s["rewritten after"] += len(text)
                    s["after"] += len(text)
                    later = [o for y in calls[n + 1:] for o in opened(y)]
                    for path, line, _ in found:
                        for q, first, last in later:
                            if q == inside(path) and last and first <= line <= last and last - first < 200:
                                kept[each]["opened"] += 1
                                kept[each]["with text"] += (path, line) in told
                                kept[each]["placed"] += (path, line) in placed
                                break
            if helper and not shown and asked:
                missed.append((task, f.name, asked, " ".join(c["state"]["input"].get("command", "") for c in calls[:0])))
    find = Counter()
    for task, name, asked, _ in missed:
        key = (task["helper"]["file"], task["helper"]["function"].split(".")[-1])
        for label, queries in (("words of one search", [words(q) for q in asked]), ("words of the request", [words(task["request"])])):
            got = [ask(task, q) or [] for q in queries if q]
            for top in (1, 3, 5):
                find[f"{label}, first {top}"] += any(key in g[:top] for g in got)
    report = {"sessions": sessions, "tasks": len(names), "repositories": len({tasks[i]["repo"] for i in names}),
              "by lines kept for a file": {n: {**s, "search characters lost": round(1 - s["after"] / s["search chars"], 3), "of those rewritten": round(1 - s["rewritten after"] / max(1, s["rewritten chars"]), 3),
                                               "of all outputs": round((s["search chars"] - s["after"]) / s["all"], 3), "lines opened later": kept[n]["opened"],
                                               "still there, by number at least": round(kept[n]["placed"] / max(1, kept[n]["opened"]), 3), "still with their text": round(kept[n]["with text"] / max(1, kept[n]["opened"]), 3)} for n, s in sums.items()},
              "helper never shown before writing": len(missed), "of tasks": len({t["id"] for t, *_ in missed}), "named by sci find": dict(find),
              "searches asked of sci": len(answers), "failed": sum(v is None for v in answers.values())}
    text = json.dumps(report, indent=1)
    print(text)
    if a.out:
        a.out.write_text(text + "\n")


if __name__ == "__main__":
    main()
