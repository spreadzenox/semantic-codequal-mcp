#!/usr/bin/env python3
"""Find reuse tasks in real repositories: a function F that calls an existing helper H.

    mine.py candidates <dump.jsonl> <repo dir>          what a repository offers, one JSON line each

`dump` is the output of `reuse dump <repo>` (crates/sci-find/examples/reuse.rs), which names the
exact target of each call. Nothing here knows a language, except the statement that stands for a
removed body and the test directories.
"""
import json
import re
import sys
from collections import defaultdict
from pathlib import Path

STUB = {
    "python": "raise NotImplementedError",
    "typescript": '{\n%throw new Error("not implemented");\n}',
    "javascript": '{\n%throw new Error("not implemented");\n}',
    "go": '{\n%panic("not implemented")\n}',
    "php": "{\n%throw new \\LogicException('not implemented');\n}",
    "ruby": "raise NotImplementedError",
    "csharp": "{\n%throw new System.NotImplementedException();\n}",
    "rust": "{\n%todo!()\n}",
    "c": "{\n%abort();\n}",
    "cpp": "{\n%std::abort();\n}",
}
NOT_PRODUCT = re.compile(
    r"(^|/)(tests?|specs?|__tests__|testing|e2e|examples?|samples?|demos?|docs?|vendor|third[_-]?party|external|extern|"
    r"dist|build|node_modules|migrations|generated|fixtures?|benchmarks?|bench|mocks?|\.github|labs)(/|$)"
    r"|(^|/)[^/]*(Examples|Tests)/|(^|/)(tests?_impl[^/]*|test_[^/]*|conftest\.py|setup\.py|[^/]*(_test|_spec|\.test|\.spec|Tests?|\.min|\.pb|\.g|\.designer)\.[^/]+)$",
    re.I,
)
# Limits of a task. H is worth calling, few know it, and F's file does not show it.
H_NODES, H_LINES, F_NODES, F_LINES, OTHERS, FAR = 55, 5, 25, (4, 70), 4, 150


def load(dump):
    """{(file, path): function}, {file: row}; functions sharing a name inside a file are dropped."""
    table, files, twice = {}, {}, set()
    for line in Path(dump).read_text().splitlines():
        row = json.loads(line)
        files[row["file"]] = row
        for f in row["functions"]:
            key = (row["file"], f["path"])
            if key in table:
                twice.add(key)
            table[key] = {**f, "file": row["file"], "lang": row["lang"]}
    for key in twice:
        table[key]["ambiguous"] = True
    return table, files


def goals(call):
    return (call["file"], call["path"]) if call["kind"] == "function" else None


def stubbed(source, f, imports, helper, homes=frozenset()):
    """How to remove F's body, and the import of H when nothing else uses it: `[start, end, text]` in
    bytes; and whether the file still names H."""
    raw = source.encode()
    a, b = f["body"]
    start = raw.rfind(b"\n", 0, f["span"][0]) + 1
    indent = re.match(rb"[ \t]*", raw[start:]).group().decode()
    # `body` may begin after the first token of the block; take the code of the function to its end.
    unit = "\t" if "\t" in indent or b"\n\t" in raw else ("  " if b"\n  " in raw and b"\n    " not in raw[:4000] else "    ")
    text = STUB[f["lang"]]
    if text.startswith("{"):
        text = text.replace("\n%", "\n" + indent + unit).replace("\n}", "\n" + indent + "}")
        if raw[a : a + 1] != b"{":
            return None
    edits = [(a, b, text.encode())]
    word = re.compile(rb"(?<![\w$])" + re.escape(helper.encode()) + rb"(?![\w$])")
    body = raw[a:b]

    def used(name, text):
        return re.search(rb"(?<![\w$])" + re.escape(name.encode()) + rb"(?![\w$])", text)

    for row in imports:
        s, e = row["span"]
        if a <= s < b:
            continue  # goes with the body
        whole = whole_line(raw, s, e)
        if not row["names"]:
            # A module: gone when only the body spoke of it and it leads to H, or when the
            # compiler refuses what is not used.
            line = raw[whole[0]:whole[1]].decode()
            alias = re.match(r"\s*(?:import\s+)?([A-Za-z_]\w*)\s+[\"'`]", line) if f["lang"] == "go" else None
            own = [p for p in re.split(r"[./\\]", row["module"]) if p]
            name = alias.group(1) if alias else (own[-2] if len(own) > 1 and re.fullmatch(r"v\d+", own[-1]) else own[-1] if own else "")
            if name and used(name, body) and not used(name, splice(raw, edits + [(*whole, b"")])) and (f["lang"] == "go" or name in homes):
                edits.append((*whole, b""))
            continue
        for n in row["names"]:
            seen = n["alias"] or n["name"]
            if not seen or seen == "*" or not ({n["name"], n["alias"]} & ({helper} | homes)):
                continue
            if used(seen, splice(raw, edits + [(s, e, b"")])):
                continue
            if len(row["names"]) == 1:
                edits.append((*whole, b""))
            else:
                x, y = n["span"]
                after = re.match(rb"\s*,[ \t]*", raw[y:e])
                if after:
                    y += after.end()
                    line = re.match(rb"\n[ \t]*", raw[y:e])
                    if line and re.search(rb"\n[ \t]*$", raw[s:x]):
                        y += line.end()
                else:
                    before = re.search(rb",\s*$", raw[s:x])
                    x = s + before.start() if before else x
                edits.append((x, y, b""))
    out = splice(raw, edits)
    return [[a, b, new.decode()] for a, b, new in edits], bool(word.search(out))


def whole_line(raw, s, e):
    """The lines of an import statement when it stands alone on them, or its own span."""
    first, last = raw.rfind(b"\n", 0, s) + 1, raw.find(b"\n", e)
    last = len(raw) if last < 0 else last + 1
    around = raw[first:s] + b" " + raw[e:last]
    alone = re.fullmatch(rb"(\s|[;,(){}]|\b(use|import|using|from|require|function|const|static|type|[a-zA-Z_]\w*(?=\s*$))\b)*", around)
    return (first, last) if alone and b"(" not in raw[first:s] else (s, e)


def splice(raw, edits):
    for s, e, new in sorted(edits, reverse=True):
        raw = raw[:s] + new + raw[e:]
    return raw


def candidates(dump, repo, lang=None):
    table, files = load(dump)
    callers = defaultdict(set)
    for key, f in table.items():
        for c in f["calls"]:
            if goals(c):
                callers[goals(c)].add(key)
    out = []
    for key, f in table.items():
        n = f["lines"][1] - f["lines"][0] + 1
        if (NOT_PRODUCT.search(key[0]) or lang not in (None, f["lang"]) or f.get("ambiguous") or not f["body"] or f["nodes"] < F_NODES
                or not F_LINES[0] <= n <= F_LINES[1] or f["fixture"] or f["constructor"] or re.fullmatch("__.*__|main", f["name"])):
            continue
        for goal in sorted({goals(c) for c in f["calls"] if goals(c) and not c["observed"]}):
            h = table.get(goal)
            if (not h or goal == key or h.get("ambiguous") or NOT_PRODUCT.search(goal[0]) or not h["body"]
                    or h["constructor"] or h["accessor"] or h["fixture"] or h["nodes"] < H_NODES
                    or h["lines"][1] - h["lines"][0] + 1 < H_LINES or re.fullmatch("__.*__|main", h["name"])):
                continue
            if key in {goals(c) for c in h["calls"]}:
                continue
            distance = None
            if goal[0] == key[0]:
                distance = max(h["lines"][0] - f["lines"][1], f["lines"][0] - h["lines"][1])
                if distance < FAR:
                    continue
            others = {c for c in callers[goal] - {key} if not NOT_PRODUCT.search(c[0])}
            if len(others) > OTHERS:
                continue
            source = (Path(repo) / key[0]).read_text()
            homes = {Path(goal[0]).stem, Path(goal[0]).parent.name, goal[1].split(".")[0]} - {"", "src", "lib"}
            made = stubbed(source, f, files[key[0]]["imports"], h["name"], homes)
            if not made:
                continue
            edits, shown = made
            if shown and distance is None:
                continue
            near = [c for c in others if c[0] == key[0]]
            if near:
                continue
            raw = source.encode()
            theirs = (Path(repo) / goal[0]).read_bytes()
            out.append({
                "lang": f["lang"], "file": key[0], "function": key[1], "lines": f["lines"],
                "helper": {"file": goal[0], "function": goal[1], "lines": h["lines"], "nodes": h["nodes"], "method": h["method"],
                           "other_callers": len(others), "distance": distance,
                           "source": theirs[h["span"][0]:h["span"][1]].decode()},
                "original": raw[f["span"][0]:f["span"][1]].decode(),
                "signature": raw[f["span"][0]:f["body"][0]].decode().strip(),
                "edits": edits,
            })
    return out


def controls(dump, repo):
    """Functions that call nothing of their repository: writing them whole is the right answer."""
    table, files = load(dump)
    out = []
    for key, f in table.items():
        n = f["lines"][1] - f["lines"][0] + 1
        if (NOT_PRODUCT.search(key[0]) or f.get("ambiguous") or not f["body"] or f["nodes"] < 70 or not 8 <= n <= 45 or f["fixture"]
                or f["constructor"] or re.fullmatch("__.*__|main", f["name"])
                or any(c["kind"] in ("function", "one-of") or c.get("likely") for c in f["calls"])):
            continue
        source = (Path(repo) / key[0]).read_text()
        raw = source.encode()
        made = stubbed(source, f, [], f["name"])
        if made:
            out.append({"lang": f["lang"], "file": key[0], "function": key[1], "lines": f["lines"], "helper": None,
                        "original": raw[f["span"][0]:f["span"][1]].decode(),
                        "signature": raw[f["span"][0]:f["body"][0]].decode().strip(), "edits": made[0]})
    return out


if __name__ == "__main__":
    for c in candidates(sys.argv[2], sys.argv[3]):
        print(json.dumps(c))
