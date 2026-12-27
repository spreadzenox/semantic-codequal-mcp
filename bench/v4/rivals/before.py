"""Task 3: "does this already exist?", asked at the time of the edit on about 100 000 lines.

    python before.py <tools> <dev> <work> <result.json> [--rounds 3] [--bare] [--only tool]

Three moments for each tool: `first` (nothing indexed yet), `again` (the same question, nothing
changed), `edited` (one file of the project has just changed). The tools take turns, round after
round, on the same machine, so that a slow minute is shared by all. The draft is a rewrite of a
function of the repository; `--only sci` runs sci again and keeps the others; `found` says whether its original was in the answer.
"""

import argparse
import json
import shutil
import statistics
import sys
from pathlib import Path

import rewrites
import scan
import tools as T
from trees import sources

LINES = 100_000


def build(dev, tree):
    lines = 0
    for repo in sorted((dev / "python").iterdir()):
        for rel, data in sources(repo, "python"):
            if lines >= LINES:
                return lines
            path = tree / repo.name / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
            lines += data.count(b"\n")
    return lines


def cbm(tools, tree, out):
    call = f"{tools}/cbm/codebase-memory-mcp cli --quiet"
    words = ",".join(json.dumps(w) for w in json.loads((WORK["codebase-memory"] / "words.json").read_text()))
    return (f"{call} index_repository --repo-path {tree} --name p > {out}/index.json && "
            f"{call} search_graph '{{\"project\":\"p\",\"semantic_query\":[{words}],\"semantic_limit\":10,\"format\":\"json\"}}' > {out}/answer")


def jscpd_changed(tools, tree, out):
    # A draft in a file of its own, compared with the whole project.
    return (f"mkdir -p {out}/both && ln -sfn {tree} {out}/both/project && "
            f"{tools}/jscpd/jscpd --silent --follow-symlinks {' '.join(T.JSCPD_ALL)} --min-tokens 30 --reporters json -o {out} {out}/both > /dev/null; "
            f"cp {out}/jscpd-report.json {out}/answer")


def cpd(tools, tree, out):
    return (f"{tools}/pmd/pmd-bin-7.30.0/bin/pmd cpd --language python --minimum-tokens 30 --format csv_with_linecount_per_file "
            f"--no-fail-on-violation --dir {tree} --dir {out}/both > {out}/answer")


def dupehound(tools, tree, out):
    # `check` reads git: the project is a repository, the draft an untracked file made known to it.
    return (f"cd {tree} && git -c safe.directory='*' add -A && "
            f"({tools}/dupehound/dupehound check --json . > {out}/answer || [ $? = 1 ]); git -c safe.directory='*' reset -q")


ASKING = {
    "sci": lambda t, r, o: f"{t}/sci/sci --repo {r} --json find --code {o}/both/draft.py --path new/draft.py > {o}/answer",
    "semble": lambda t, r, o: (f"{t}/semble/bin/python -c 'from semble.cli import main; main()' search \"$(cat {o}/both/draft.py)\" {r} "
                               f"--top-k 5 --max-snippet-lines 0 > {o}/answer"),
    "jscpd": jscpd_changed,
    "PMD CPD": cpd,
    "dupehound": dupehound,
    "codebase-memory": cbm,
}
WORK = {}


def says(answer, original):
    """Is the original in the answer? Reports on the whole project must link it to the draft."""
    answer = answer.replace("\\/", "/")
    try:
        both = [json.dumps(d) for d in json.loads(answer)["duplicates"]]  # jscpd
    except (ValueError, KeyError, TypeError):
        both = answer.split("\n") if answer.startswith("tokens,") else None  # PMD CPD, one group a line
    return original in answer if both is None else any(original in d and "both/draft.py" in d for d in both)

if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    for name in ("tools", "dev", "work", "result"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--bare", action="store_true")
    parser.add_argument("--only", nargs="*")
    args = parser.parse_args()
    args.tools, args.work = args.tools.resolve(), args.work.resolve()
    tree = args.work / "tree"
    if not tree.exists():
        build(args.dev, tree)
        import subprocess
        for command in (["init", "-q", "."], ["add", "-A"], ["-c", "user.name=b", "-c", "user.email=b@b", "commit", "-q", "-m", "base"]):
            subprocess.run(["git", *command], cwd=tree, check=True)
    files = [p for p in tree.rglob("*.py")]
    lines = sum(p.read_bytes().count(b"\n") for p in files)
    row = next(r for r in json.loads((args.work.parent / "rewrites/questions.json").read_text())
               if r["lang"] == "python" and r["size"] == "long" and (tree / r["repo"].split("/")[1] / r["file"]).exists())
    original = f"{row['repo'].split('/')[1]}/{row['file']}"
    edited = tree / original
    index = tree / ".git/sci-v4"  # where sci keeps what it read of a git project
    before = edited.read_bytes()
    kept = json.loads(args.result.read_text())["runs"] if args.only and args.result.exists() else {}
    results = {tool: [] if not args.only or tool in args.only else kept[tool] for tool in ASKING if not args.only or tool in args.only or tool in kept}
    for turn in range(args.rounds):
        for tool in args.only or ASKING:
            out = WORK[tool] = args.work / f"{tool.replace(' ', '')}-{turn}"
            shutil.rmtree(out, ignore_errors=True)
            shutil.rmtree(index, ignore_errors=True)
            out.mkdir(mode=0o755)  # codebase-memory refuses a folder that a group can write
            (out / "both").mkdir()
            (out / "both/draft.py").write_text(row["code"])
            (out / "words.json").write_text(json.dumps(rewrites.keywords(row["code"])[:40]))
            draft_in_tree = tree / "zz_draft.py"
            if tool == "dupehound":
                draft_in_tree.write_text(row["code"])
            for moment in ("first", "again", "edited"):
                edited.write_bytes(before + (b"\n\ndef added_by_the_bench(a):\n    return a + 1\n" if moment == "edited" else b""))
                (out / "answer").unlink(missing_ok=True)
                for attempt in range(3):  # codebase-memory gives up when the machine is too busy: asked again, and counted
                    cost = scan.run(args, ASKING[tool], tree, out, writable=True, keep=True)
                    if cost["code"] == 0:
                        break
                answer = (out / "answer").read_text(errors="replace") if (out / "answer").exists() else ""
                results[tool].append(dict(cost, retries=attempt, round=turn, moment=moment, answered=bool(answer), found=says(answer, original)))
                print(tool, turn, results[tool][-1], file=sys.stderr, flush=True)
            edited.write_bytes(before)
            draft_in_tree.unlink(missing_ok=True)
            shutil.rmtree(out, ignore_errors=True)
            args.result.write_text(json.dumps(dict(lines=lines, files=len(files), original=original, runs=results), indent=1) + "\n")
    print("| Tool | Moment | Wait, s | Processor (user), s | Memory, MB | Original in the answer | Starts that failed |\n|---|---|---|---|---|---|---|")
    for tool, runs in results.items():
        for moment in ("first", "again", "edited"):
            own = [r for r in runs if r["moment"] == moment]
            middle = {k: statistics.median(r.get(k, float("nan")) for r in own) for k in ("wall", "user", "megabytes")}
            print(f"| {tool} | {moment} | {middle['wall']:.2f} | {middle['user']:.2f} | {middle['megabytes']:.0f} | {'yes' if all(r['found'] for r in own) else 'no'} | {sum(r.get('retries', 0) for r in own)} |")
