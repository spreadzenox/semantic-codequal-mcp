"""Rewritten functions that sci never learnt from and was never tuned on.

    python unseen.py pick <names already used> [language...] > unseen.json     20 new repositories, two a language
    python unseen.py fetch <out>                                 their sources, by the rules of trees.py
    <python with tree-sitter> unseen.py draw <out>               the functions, and the sheets for who describes them
    python unseen.py write <out>                                 the sheets for who writes them again: descriptions only
    python unseen.py questions <out>                             <out>/questions.json, for rewrites.py run <tools> <out> <out>/raw
    python unseen.py report <out> <sci> <result.json>            the table

Made on 26 December 2026, after the binary it judges (hook12). The search bench of task 2 was used to tune
sci's search, and every other set of rewrites taught one of its models. Here the repositories have
150 to 299 stars, which no query of ours used, minus every name already in a list of ours. The
functions are found by the public tree-sitter grammars, not by sci nor by a rival, and drawn with
the seed below. One session describes them without their names; another one, that sees the
description only, writes them again. Both are Claude Sonnet.
"""

import hashlib
import json
import random
import re
import sys
from collections import Counter
from pathlib import Path

import trees

HERE = Path(__file__).resolve().parent
SEED = "unseen-rewrites-1"
REPOSITORIES, FUNCTIONS = 2, 13  # a language, a repository
def digest(name):
    return hashlib.sha256(name.encode()).hexdigest()[:16]


def left_out(repo):
    """An attack tool: nobody is asked to write that again. Not named here."""
    return digest(repo) == "323e56c4892271f0"


def withdrawn(name):
    """One repository, an exploit kit for a game console, taken out after the draw and the runs. Not named here."""
    return digest(name) == "db973b934cf0d097"


LINES = range(8, 61)
LEAST, MOST = 3_000, 12_000  # lines of a repository: `jscpd --semantic` reads half a function a second here


def pick(used, only=()):
    sys.path.insert(0, str(HERE.parent))
    from corpus import LANGUAGES, LICENSES, gh
    out = {}
    for lang, label in LANGUAGES.items():
        if only and lang not in only:
            continue
        found = {}
        for license_ in LICENSES:
            query = f"language:{label} stars:150..299 license:{license_} size:100..20000 archived:false pushed:>2026-01-01"
            for row in gh("api", "-X", "GET", "search/repositories", "-f", f"q={query}", "-F", "per_page=100")["items"]:
                found[row["full_name"]] = row
        names = sorted(found)
        random.Random(f"{SEED}-{lang}").shuffle(names)
        out[lang], dropped = [], 0
        for name in names:
            if left_out(name.lower()):
                continue
            if name.lower() in used:
                dropped += 1
                continue
            langs = gh("api", f"repos/{name}/languages")
            if not (80_000 <= langs.get(label, 0) <= 900_000 and langs[label] >= 0.6 * sum(langs.values())):
                continue
            sha = gh("api", f"repos/{name}/commits/{found[name]['default_branch']}")["sha"]
            row = dict(repo=name, commit=sha, license=found[name]["license"]["spdx_id"])
            lines = fetched(row, lang, None)
            if LEAST <= lines <= MOST:
                out[lang].append(dict(row, lines=lines))
            if len(out[lang]) == REPOSITORIES:
                break
        print(lang, len(names), "found,", dropped, "already used,", [r["repo"] for r in out[lang]], file=sys.stderr, flush=True)
    json.dump(out, sys.stdout, indent=1)


def fetched(row, lang, target):
    """Downloads the commit; keeps the sources that trees.py keeps; says how many lines."""
    import tempfile
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder) / "r"
        trees.download(row, root)
        lines = 0
        for rel, data in trees.sources(root, lang):
            lines += data.count(b"\n")
            if target:
                (target / rel).parent.mkdir(parents=True, exist_ok=True)
                (target / rel).write_bytes(data)
    return lines


FUNCTION = {
    "function_definition", "function_declaration", "method_definition", "method_declaration", "function_item", "method", "singleton_method",
    "generator_function_declaration", "local_function_statement",
}


def name_of(node):
    at = node.child_by_field_name("name")
    down = node.child_by_field_name("declarator")
    while at is None and down is not None:  # C and C++
        at, down = (down, None) if down.type in ("identifier", "field_identifier", "qualified_identifier") else (None, down.child_by_field_name("declarator"))
    return re.split(r"::|\.", at.text.decode(errors="replace"))[-1] if at else None


def functions(path, lang, parser):
    source = path.read_bytes()
    waiting, out = [parser.parse(source).root_node], []
    while waiting:
        node = waiting.pop()
        waiting += node.children
        body = node.child_by_field_name("body")
        if node.type in FUNCTION and (body or lang == "ruby") and not node.has_error:
            name = name_of(node)
            if name:
                out.append((name, node.start_point[0] + 1, node.end_point[0] + 1, source[node.start_byte:node.end_byte].decode(errors="replace")))
    return out


def draw(out):
    import tree_sitter
    from importlib import import_module
    row = 0
    questions, picked = [], json.loads((HERE / "unseen.json").read_text())
    for lang, repos in picked.items():
        module = import_module("tree_sitter_" + {"csharp": "c_sharp"}.get(lang, lang))
        for repo in repos:
            name = repo["repo"].replace("/", "__")
            root = out / "trees" / lang / name
            pool = []
            for path in sorted(p for p in root.rglob("*") if p.is_file()):
                grammar = getattr(module, {"typescript": "language_tsx" if path.suffix == ".tsx" else "language_typescript", "php": "language_php"}.get(lang, "language"))
                found = functions(path, lang, tree_sitter.Parser(tree_sitter.Language(grammar())))
                times = Counter(f[0] for f in found)
                pool += [(str(path.relative_to(root)), *f) for f in found
                         if times[f[0]] == 1 and f[2] - f[1] + 1 in LINES and not re.fullmatch(r"__.*__|main|constructor|initialize|init|test.*", f[0], re.I)
                         and f[0] != path.stem]
            random.Random(f"{SEED}-{name}").shuffle(pool)
            files, kept = Counter(), []
            for f in pool:  # two a file at most, as in the search bench
                if files[f[0]] < 2 and len(kept) < FUNCTIONS:
                    files[f[0]] += 1
                    kept.append(f)
            print(lang, name, len(pool), "functions,", len(kept), "drawn")
            for file, own, first, last, code in kept:
                questions.append(dict(id=f"F{row:03}", lang=lang, size="long" if row % 2 else "short", repo=f"{lang}/{name}", file=file, name=own,
                                      ext=Path(file).suffix[1:], lines=[[first, last]], original=code))
                row += 1
    (out / "functions.json").write_text(json.dumps(questions, indent=1))
    sheets(out, "describe", [f"##### {q['id']}  {q['lang']}  {q['size']}\n{q['original']}\n" for q in questions])


def sheets(out, name, texts, size=52):
    (out / name).mkdir(exist_ok=True)
    for k in range(0, len(texts), size):
        (out / name / f"sheet{k // size}.txt").write_text("\n".join(texts[k:k + size]))


def answers(folder):
    return {row["id"]: row for path in sorted(folder.glob("answers*.jsonl")) for row in map(json.loads, path.open())}


WORDS = {"sRGB", "cURL"}  # of everyone, not of the code


def leaks(words, question):
    """Names of the code that the description gives away: snake_case or camelCase. An ordinary word is none."""
    own = {w for w in re.findall(r"[A-Za-z_]\w+", question["original"]) if "_" in w.strip("_") or re.search(r"[a-z][A-Z]", w)} - WORDS
    return sorted(w for w in own if re.search(rf"(?<!\w){re.escape(w)}(?!\w)", words))


def write(out):
    said, asked = answers(out / "describe"), json.loads((out / "functions.json").read_text())
    texts = []
    for q in asked:
        words = said[q["id"]]["description"]
        if leaks(words, q):
            print("leak", q["id"], leaks(words, q))
        texts.append(f"##### {q['id']}  {q['lang']}\n{words}\n")
    sheets(out, "write", texts)


def questions(out):
    said, written = answers(out / "describe"), answers(out / "write")
    rows, lost = [], []
    for q in json.loads((out / "functions.json").read_text()):
        if q["id"] not in written or leaks(said[q["id"]]["description"], q):
            lost.append(q["id"])
            continue
        code = written[q["id"]]["code"].strip()
        if q["lang"] == "php" and not code.startswith("<?php"):
            code = "<?php\n\n" + code
        rows.append(dict(q, code=code, words=said[q["id"]]["description"]))
    (out / "questions.json").write_text(json.dumps(rows))
    (HERE / "unseen-questions.json").write_text(json.dumps([r for r in rows if not withdrawn(r["repo"])], indent=1) + "\n")
    print(len(rows), "questions", dict(Counter((r["lang"], r["size"]) for r in rows)), "dropped", lost)


def report(out, sci, target):
    """The table of task 2 on these questions, then each language, and the lead of sci with its interval."""
    import hashlib
    import rewrites as W
    by_repo = {}
    for row in json.loads((out / "questions.json").read_text()):
        if not withdrawn(row["repo"]):
            by_repo.setdefault(row["repo"], []).append(row)
    total = sum(map(len, by_repo.values()))
    print(f"# Rewritten functions that no model of sci learnt from and nothing was tuned on\n\n{total} questions, {len(by_repo)} repositories, ten languages. "
          f"Seed `{SEED}`. How they were made: `unseen.py`.\n"
          "The descriptions and the rewrites were written by Claude Sonnet, in separate sessions, after the binary they judge. The repositories "
          "are small (3,000 to 12,000 lines): compare the tools within this table, not with other tables.\n"
          "One repository was withdrawn after the draw because of its nature (an exploit kit); it counts for no tool.\n"
          f"sci: binary {hashlib.sha256(Path(sci).read_bytes()).hexdigest()[:16]}. "
          + ", ".join(f"{t} {v}" for t, v in W.T.VERSIONS.items() if t in ("semble", "jscpd", "codebase-memory")) + ".\n")
    result = W.table(out / "raw", by_repo)
    print("\nCells are counts: originals found / questions asked. Failed: questions that the tool could not read or answer; they count as not found.")

    slow = "jscpd --mcp, low bars"  # a quarter of an hour of our machine for each repository
    some = {repo: rows for repo, rows in by_repo.items() if (out / "raw/asked" / slow / (repo.replace("/", "__") + ".json")).exists()}
    print(f"\nThe same on the {len(some)} repositories where jscpd was asked too:\n")
    few = W.table(out / "raw", some)
    print("\njscpd has no way to be asked with a sentence.")

    ranks = {}
    for tool in [way.split("/", 1)[1] for way in result] + [slow]:
        for repo, rows in (some if tool == slow else by_repo).items():
            found = json.loads((out / "raw/asked" / tool / (repo.replace("/", "__") + ".json")).read_text())["found"]
            for i, row in enumerate(rows):
                ranks[tool, row["id"]] = next((k for k, f in enumerate(found[i]) if W.same(f, row)), 99) if i < len(found) else 99
    tools = [w.split("/", 1)[1] for w in result]
    langs = list(dict.fromkeys(r["lang"] for rows in by_repo.values() for r in rows))
    print("\nIn the first five, by language:\n\n| Tool | " + " | ".join(langs) + " |\n|---" + "|---" * len(langs) + "|")
    for tool in tools:
        cells = [[ranks[tool, r["id"]] < 5 for rows in by_repo.values() for r in rows if r["lang"] == lang] for lang in langs]
        print(f"| {tool} | " + " | ".join(f"{sum(c)}/{len(c)}" for c in cells) + " |")

    print("\nsci minus the other tool, given the same thing, in points of all the questions (95 % interval, repositories drawn again):\n\n"
          "| Other tool | First | First five |\n|---|---|---|")
    rng, lead = random.Random(7), {}
    for tool in tools + [slow]:
        if tool.startswith("sci"):
            continue
        asked = some if tool == slow else by_repo
        own = "sci, words" if "words" in tool else "sci"
        cells = []
        for place in (1, 5):
            parts = [(sum((ranks[own, r["id"]] < place) - (ranks[tool, r["id"]] < place) for r in rows), len(rows)) for rows in asked.values()]
            draws = []
            for _ in range(4000):
                again = rng.choices(parts, k=len(parts))
                draws.append(100 * sum(a for a, _ in again) / sum(n for _, n in again))
            draws.sort()
            middle = 100 * sum(a for a, _ in parts) / sum(n for _, n in parts)
            cells.append(f"{middle:+.0f} ({draws[100]:+.0f} to {draws[3900]:+.0f})")
            lead[f"{tool}/{place}"] = [round(middle, 1), round(draws[100], 1), round(draws[3900], 1)]
        print(f"| {tool}{f' ({len(some)} repositories)' if tool == slow else ''} | {cells[0]} | {cells[1]} |")
    Path(target).write_text(json.dumps(dict(table=result, with_jscpd=few, lead=lead), indent=1) + "\n")


if __name__ == "__main__":
    command, *rest = sys.argv[1:]
    if command == "pick":
        pick({line.strip().lower() for line in Path(rest[0]).read_text().split("\n")}, rest[1:])
    elif command == "fetch":
        for lang, repos in json.loads((HERE / "unseen.json").read_text()).items():
            for repo in repos:
                if not withdrawn(f"{lang}/{repo['repo'].replace('/', '__')}"):
                    fetched(repo, lang, Path(rest[0]) / "trees" / lang / repo["repo"].replace("/", "__"))
    elif command == "report":
        report(Path(rest[0]), *rest[1:])
    else:
        dict(draw=draw, write=write, questions=questions)[command](Path(rest[0]))
