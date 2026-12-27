"""Task 2: does the tool find the original of a function rewritten blind?

    python rewrites.py build <search dir> <dev> <out>           the repositories and the 699 questions
    python rewrites.py run <tools> <out> <raw> [--bare] [--jobs n] [--only tool]
    python rewrites.py report <out> <raw> <result.json>

Two ways, as each tool allows. "Asked": the tool takes a draft (or a sentence) and answers with
places. "Written": the drafts are added to the repository, one file each, as an agent would
leave them (a method in a class), and the tool looks for duplicates; long and short rewrites apart, so that two
rewrites of one function never help each other.
"""

import argparse
import json
import re
import shutil
import subprocess
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import scan
import tools as T
from trees import sources

LANGUAGES = "python typescript javascript go ruby php csharp".split()
DRAFTS = "zz_drafts"
JSCPD_FORMAT = dict(rust="rust", c="c", cpp="cpp", python="python", typescript="typescript", javascript="javascript", go="go", ruby="ruby", php="php", csharp="csharp")
STOP = set("the a an and or of to in on for it its is are be by with from as at that this then if when into each any all "
           "returns return function also not no which their they them given using used uses".split())


def jscpd_format(row):
    return row["ext"] if row["ext"] in ("tsx", "jsx") else JSCPD_FORMAT[row["lang"]]


def few(repos):
    """Two repositories a language: enough for the slow tools and for the controls."""
    return {repo for lang in LANGUAGES for repo in sorted(r for r in repos if r.startswith(lang + "/"))[:2]}


def last(name):
    return re.split(r"[.:#]+", name)[-1]


def build(search, dev, out):
    wanted, repos = [], {}
    for lang in LANGUAGES:
        for size in ("", "-short"):
            for row in json.loads((search / f"{lang}{size}.json").read_text()):
                wanted.append(dict(row, lang=lang, size=size[1:] or "long"))
    originals = {}
    for line in (search / "functions.jsonl").open():
        f = json.loads(line)
        originals.setdefault((f["repo"], f["path"], last(f["name"])), []).append(f["code"])
    rows = []
    for row in wanted:
        target = out / "trees" / row["repo"]
        source = dev / row["repo"]
        if row["repo"] not in repos:
            repos[row["repo"]] = True
            if not target.exists():
                for rel, data in sources(source, row["lang"]):
                    (target / rel).parent.mkdir(parents=True, exist_ok=True)
                    (target / rel).write_bytes(data)
        if not (target / row["file"]).exists():
            (target / row["file"]).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(source / row["file"], target / row["file"])
        text = (source / row["file"]).read_bytes().decode("utf-8", "replace")
        # Methods of two types, or overloads, may share the name: any of them is accepted.
        lines = []
        for code in originals.get((row["repo"], row["file"], last(row["name"])), []):
            at = text.find(code)
            if at >= 0:
                first = text.count("\n", 0, at) + 1
                lines.append([first, first + code.count("\n")])
        if not lines:
            print("no original", row["repo"], row["file"], row["name"])
            continue
        rows.append(dict(lang=row["lang"], size=row["size"], repo=row["repo"], file=row["file"], name=row["name"], ext=row["ext"],
                         lines=lines, code=row["code"], words=row["description"],
                         original=max(originals[(row["repo"], row["file"], last(row["name"]))], key=len)))
    (out / "questions.json").write_text(json.dumps(rows))
    print(len(repos), "repositories", len(rows), "questions")


# --- asked ---------------------------------------------------------------------------------

def payload(answer):
    """The JSON of an MCP answer, wherever the server put it."""
    result = answer["result"]
    if "structuredContent" in result:
        return result["structuredContent"]
    text = "".join(c.get("text", "") for c in result.get("content", []))
    try:
        return json.loads(text)
    except ValueError:
        return {"text": text}


def keywords(text):
    return [w for w in dict.fromkeys(re.findall(r"[A-Za-z_]{3,}", text)) if w.lower() not in STOP]


def ask(tools, tree, out, server):
    return f"cd {tree} && python3 -I {out}/ask.py {out}/questions.json {out}/answers.json {server}"


def sci_find(tools, tree, out):
    return ask(tools, tree, out, f"{tools}/sci/sci mcp --repo {tree}")


def places_sci(answer):
    return [[f["path"], *f["lines"], f.get("chance", f.get("close", 0))] for f in payload(answer).get("found", [])]


def jscpd_mcp(*options):
    def script(tools, tree, out):
        return f"{T.jscpd_model(tools, out)} && " + ask(tools, tree, out, f"{tools}/jscpd/jscpd --mcp {' '.join(options)} {tree}")
    return script


def places_jscpd(answer):
    found = []
    for d in payload(answer).get("duplications", []):
        found.append([T.plain(d["file"]), d["fileStartLine"], d["fileEndLine"], d.get("similarity", 1.0), d["kind"]])
    return found


def semble_search(tools, tree, out):
    return f"PYTHONPATH= {tools}/semble/bin/python {out}/semble_ask.py {tree} {out}/questions.json {out}/answers.json"


def codebase_memory(tools, tree, out):
    return (f"{tools}/cbm/codebase-memory-mcp cli --quiet index_repository --repo-path {tree} --name p > {out}/index.json && "
            + ask(tools, tree, out, f"{tools}/cbm/codebase-memory-mcp"))


def places_codebase_memory(answer):
    """The search by meaning gives no lines, only names: the name is then what is compared."""
    found = payload(answer)
    if "error" in found:
        raise ValueError(found["error"])
    table = found["semantic"] if "semantic" in found else found
    places = []
    for row in (dict(zip(table["cols"], r)) for r in table["rows"]):
        first, end = map(int, row["lines"].split("-")) if row.get("lines") else (0, 0)
        places.append([T.plain(row["file"]), first, end, float(row.get("score", row.get("rank", 0))), row["qn"]])
    return places


def semgrep(tools, tree, out):
    return f"{tools}/semgrep/bin/python {out}/semgrep_ask.py {tree} {out}/questions.json {out}/answers.json"


def places_semgrep(answer):
    return [[T.plain(p), *rest] for p, *rest in answer["result"]]


KINDS = ["exact", "renamed", "similar", "semantic"]
# tool -> (script, reader of one answer, question from a row, what it is given)
ASKED = {
    "sci": (sci_find, places_sci, lambda r: ["find_existing_implementation", dict(code=r["code"], path=f"{DRAFTS}/new.{r['ext']}")]),
    "sci, words": (sci_find, places_sci, lambda r: ["find_existing_implementation", dict(words=r["words"])]),
    "semble": (semble_search, lambda a: a["result"], lambda r: r["code"]),
    "semble, words": (semble_search, lambda a: a["result"], lambda r: r["words"]),
    "jscpd --mcp": (jscpd_mcp("--semantic"), places_jscpd,
                    lambda r: ["check_duplication", dict(code=r["code"], format=jscpd_format(r), kinds=KINDS)]),
    "jscpd --mcp, low bars": (jscpd_mcp("--semantic --min-tokens 30 --semantic-threshold 0.3 --semantic-same-threshold 0.4"), places_jscpd,
                    lambda r: ["check_duplication", dict(code=r["code"], format=jscpd_format(r), kinds=KINDS, similarity=0.5)]),
    "codebase-memory": (codebase_memory, places_codebase_memory,
                        lambda r: ["search_graph", dict(project="p", semantic_query=keywords(r["code"])[:40], semantic_limit=20, format="json",
                                                        max_output_tokens=100000)]),
    "codebase-memory, words": (codebase_memory, places_codebase_memory,
                               lambda r: ["search_graph", dict(project="p", query=r["words"], limit=20, format="json", max_output_tokens=100000)]),
    "codebase-memory, keywords": (codebase_memory, places_codebase_memory,
                                  lambda r: ["search_graph", dict(project="p", semantic_query=keywords(r["words"])[:20], semantic_limit=20,
                                                                  format="json", max_output_tokens=100000)]),
    "codebase-memory, few words": (codebase_memory, places_codebase_memory,
                                   lambda r: ["search_graph", dict(project="p", semantic_query=keywords(r["code"])[:8], semantic_limit=20,
                                                                   format="json", max_output_tokens=100000)]),
    "codebase-memory, as text": (codebase_memory, places_codebase_memory,
                                 lambda r: ["search_graph", dict(project="p", query=" ".join(keywords(r["code"])), limit=20,
                                                                 format="json", max_output_tokens=100000)]),
    "semgrep": (semgrep, places_semgrep, lambda r: [r["lang"], r["code"]]),
    "semgrep, control": (semgrep, places_semgrep, lambda r: [r["lang"], r["original"]]),
}


# --- written -------------------------------------------------------------------------------

def dupehound_check(tools, tree, out, lang, *options):
    git = "git -c user.name=b -c user.email=b@b -c init.defaultBranch=main -c safe.directory='*'"
    return (f"cd {tree} && mv {DRAFTS} {out}/{DRAFTS} && {git} init -q . && {git} add -A && {git} commit -q -m base && "
            f"mv {out}/{DRAFTS} . && {git} add -A && "
            f"({tools}/dupehound/dupehound check --json --no-default-excludes --include-tests {' '.join(options)} . > {out}/check.json || [ $? = 1 ])")


def read_dupehound_check(out):
    # `check` names the first line of the original only.
    return [
        dict(members=[[T.plain(f["file"]), f["line"], f["line"]], [T.plain(f["original_file"]), f["original_line"], f["original_line"]]])
        for f in json.loads((out / "check.json").read_text())["findings"]
    ]


WRITTEN = {
    "jscpd": (T.jscpd, T.read_jscpd, (*T.JSCPD_ALL, "--min-tokens 30")),
    "PMD CPD": (T.cpd, T.read_cpd, ("--minimum-tokens 30 --ignore-identifiers --ignore-literals",)),
    "dupehound": (dupehound_check, read_dupehound_check, ("--threshold 0.5 --min-tokens 20",)),
    "fossil": (T.fossil, T.read_fossil, ("--similarity 0.7 --min-lines 4",)),
    "codebase-memory, similar": (T.codebase_memory, T.read_codebase_memory, ()),
}
# The original itself as the draft: says whether the tool reads such a file at all.
WRITTEN.update({f"{tool}, control": how for tool, how in list(WRITTEN.items())})


def same(place, row):
    """The place is the original: same file, and half of the shorter of the two in common."""
    path, first, end = place[:3]
    if not end:  # codebase-memory by meaning: no lines
        return path == row["file"] and last(place[4]) == last(row["name"])
    return path == row["file"] and any(
        min(end, b) - max(first, a) + 1 >= 0.5 * (min(end - first, b - a) + 1) for a, b in row["lines"])


def answered(path):
    """An error (codebase-memory gives up when the machine is too busy) is tried again at the next run."""
    return path.exists() and "error" not in json.loads(path.read_text())["cost"]


def run_asked(args, tools, repo, rows):
    """`tools` are ways to ask one server: it reads the repository once for all of them."""
    script = ASKED[tools[0]][0]
    target = {tool: args.raw / "asked" / tool / (repo.replace("/", "__") + ".json") for tool in tools}
    tools = [t for t in tools if args.again or not answered(target[t])]
    if not tools:
        return
    work = args.raw / "work" / re.sub(r"\W+", "-", f"{tools[0]}-{repo}")

    def prepared(place, tree, out):
        # The caller has just made `work` empty: put the questions there.
        (work / "questions.json").write_text(json.dumps([ASKED[t][2](r) for t in tools for r in rows]))
        for name in ("ask.py", "semble_ask.py", "semgrep_ask.py"):
            shutil.copy(scan.HERE / name, work / name)
        return script(place, tree, out)

    cost = scan.run(args, prepared, args.out / "trees" / repo, work)
    for k, tool in enumerate(tools):
        own = dict(cost, shared_by=len(tools))
        try:
            answers = json.loads((work / "answers.json").read_text())
            part = answers["answers"][k * len(rows):(k + 1) * len(rows)]
            found, seconds, ready = [ASKED[tool][1](a) for a in part], [a["seconds"] for a in part], answers["ready"]
        except Exception as error:
            found, seconds, ready = [], [], None
            own["error"] = f"{error!r} " + (work / "log").read_text(errors="replace")[-400:]
        save(target[tool], dict(cost=own, ready=ready, seconds=seconds, found=found))
        print(tool, repo, len(found), "/", len(rows), own, flush=True)
    shutil.rmtree(work, ignore_errors=True)


def in_a_file(lang, code):
    """A file that parses: a method needs its class, Go its package. What is added counts for no one."""
    code = code.strip()
    in_class = f"class Draft\n{{\n{code}\n}}\n"
    if lang == "csharp":
        return in_class
    if lang == "php":
        return code if code.startswith("<?php") else "<?php\n" + in_class
    if lang == "go":
        return code if code.startswith("package") else "package draft\n\n" + code
    if lang in ("typescript", "javascript") and not re.match(r"(export|function|import|const|let|class|async function)\b", code):
        return "const draft = " + code if re.match(r"(async\s*)?(\(|\w+\s*=>)", code) else in_class
    return code


def run_written(args, tool, repo, rows):
    script, read, options = WRITTEN[tool]
    for size in ("long", "short"):
        target = args.raw / "written" / tool / f"{repo.replace('/', '__')}__{size}.json"
        if answered(target) and not args.again:
            continue
        work = args.raw / "work" / re.sub(r"\W+", "-", f"{tool}-{repo}-{size}")
        tree = args.raw / "work" / re.sub(r"\W+", "-", f"tree-{tool}-{repo}-{size}") / "tree"
        shutil.rmtree(tree.parent, ignore_errors=True)
        shutil.copytree(args.out / "trees" / repo, tree)
        (tree / DRAFTS).mkdir()
        for i, row in enumerate(rows):
            if row["size"] == size:
                (tree / DRAFTS / f"draft{i}.{row['ext']}").write_text(in_a_file(row["lang"], row["original" if "control" in tool else "code"]))
        cost = scan.run(args, lambda t, r, o: script(t, r, o, rows[0]["lang"], *options), tree, work, writable=True)
        found = [[] for _ in rows]
        try:
            for f in read(work):
                members = f["members"]
                for m in members:
                    draft = re.match(rf"{DRAFTS}/draft(\d+)\.", m[0])
                    if draft:
                        found[int(draft[1])] += [o for o in members if not o[0].startswith(DRAFTS)]
        except Exception as error:
            cost["error"] = f"{error!r} " + (work / "log").read_text(errors="replace")[-400:]
        save(target, dict(cost=cost, found=found))
        shutil.rmtree(work, ignore_errors=True)
        shutil.rmtree(tree.parent, ignore_errors=True)
        print(tool, repo, size, sum(map(bool, found)), "drafts matched", cost, flush=True)


def report(out, raw):
    """How many originals each tool finds: first, in the first five, anywhere; and how much it answers."""
    by_repo = {}
    for row in json.loads((out / "questions.json").read_text()):
        by_repo.setdefault(row["repo"], []).append(row)
    result, small = {}, few(by_repo)
    result["all"] = table(raw, by_repo)
    print(f"\nThe same on {len(small)} repositories, two a language, where every tool ran:\n")
    result["few"] = table(raw, {repo: rows for repo, rows in by_repo.items() if repo in small})
    print("\nCells are counts: originals found / questions asked. Asked: all the questions; Failed: those the tool could not read or answer.")
    print("Versions: " + ", ".join(f"{tool} {version}" for tool, version in T.VERSIONS.items()) + ".")
    return result


def table(raw, by_repo):
    """One row for each tool that ran on all these repositories."""
    result = {}
    print("| Tool | Given | Long: first | first 5 | anywhere | Short: first | first 5 | anywhere | Asked | Failed | Places per answer |\n" + "|---" * 11 + "|")
    for way, tools in (("asked", ASKED), ("written", WRITTEN)):
        for tool in tools:
            count, total, places, failed = {}, {"long": 0, "short": 0}, [], 0
            for repo, rows in by_repo.items():
                name = repo.replace("/", "__")
                paths = [raw / way / tool / f"{name}.json"] if way == "asked" else [raw / way / tool / f"{name}__{size}.json" for size in total]
                if not all(p.exists() for p in paths):
                    total = {"long": 0, "short": 0}
                    break
                runs = [json.loads(p.read_text())["found"] for p in paths]
                for i, row in enumerate(rows):
                    total[row["size"]] += 1
                    if any(len(r) <= i for r in runs):
                        failed += 1
                        continue
                    found = [f for r in runs for f in r[i]]
                    places.append(len(found))
                    rank = next((k for k, f in enumerate(found) if same(f, row)), None)
                    for name_, ok in (("first", rank == 0), ("five", rank is not None and rank < 5), ("any", rank is not None)):
                        count[row["size"], name_] = count.get((row["size"], name_), 0) + ok
            if not sum(total.values()):
                continue
            given = "sentence" if re.search(", (key)?words", tool) else "draft, exact copy" if "control" in tool else "draft"
            cells = [f"{count.get((size, k), 0)}/{total[size]}" for size in total for k in ("first", "five", "any")]
            middle = sorted(places)[len(places) // 2] if places else 0
            print(f"| {tool} | {given}{', in a file' if way == 'written' else ''} | " + " | ".join(cells) + f" | {sum(total.values())} | {failed} | {middle} |")
            result[f"{way}/{tool}"] = dict(total=total, failed=failed, places=middle, **{f"{s}-{k}": v for (s, k), v in count.items()})
    return result


def save(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="command", required=True)
    b = commands.add_parser("build")
    for name in ("search", "dev", "out"):
        b.add_argument(name, type=Path)
    r = commands.add_parser("run")
    for name in ("tools", "out", "raw"):
        r.add_argument(name, type=Path)
    r.add_argument("--bare", action="store_true")
    r.add_argument("--again", action="store_true")
    r.add_argument("--jobs", type=int, default=1)
    r.add_argument("--pin", type=int, default=2)
    r.add_argument("--only", nargs="*")
    r.add_argument("--skip", nargs="*", default=[])
    r.add_argument("--repos", nargs="*")
    r.add_argument("--few", action="store_true", help="two repositories a language only")
    s = commands.add_parser("report")
    for name in ("out", "raw", "result"):
        s.add_argument(name, type=Path)
    args = parser.parse_args()
    if args.command == "report":
        save(args.result, report(args.out, args.raw))
    elif args.command == "build":
        build(args.search, args.dev, args.out)
    else:
        args.tools, args.out, args.raw = args.tools.resolve(), args.out.resolve(), args.raw.resolve()
        scan.start(args)
        by_repo = {}
        for row in json.loads((args.out / "questions.json").read_text()):
            by_repo.setdefault(row["repo"], []).append(row)
        with ThreadPoolExecutor(args.jobs) as pool:
            jobs = []
            wanted = [t for t in (*ASKED, *WRITTEN) if (not args.only or t in args.only) and t not in args.skip]
            asked = {}
            for tool in wanted:
                if tool in ASKED:
                    # One server for all the ways to ask it; the others have a time of their own.
                    server = next((name for name in ("codebase-memory", "sci") if tool.startswith(name)), tool)
                    asked.setdefault(server, []).append(tool)
            repos = {repo: rows for repo, rows in by_repo.items() if (not args.few or repo in few(by_repo)) and (not args.repos or repo in args.repos)}
            some = few(by_repo)
            for tools in asked.values():
                jobs += [pool.submit(run_asked, args, tools, repo, rows) for repo, rows in repos.items()]
            for tool in wanted:
                if tool in WRITTEN:  # the control needs no more than two repositories a language
                    jobs += [pool.submit(run_written, args, tool, repo, rows) for repo, rows in repos.items()
                             if "control" not in tool or repo in some]
            for job in jobs:
                job.result()
