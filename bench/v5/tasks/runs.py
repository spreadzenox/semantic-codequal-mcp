#!/usr/bin/env python3
"""The runs of the bench on real tasks: prepared here, answered by agents that someone else starts, read back here.

    runs.py plan <tasks.jsonl> --out <dir> [--agents claude,codex,opencode,antigravity] [--arms none,installed] [--tries 3] [--only <ids>]
    runs.py next --out <dir> --clones <dir> --work <dir> [--sci <binary>] [-n 1]     folders and prompts of the next runs
    runs.py done <run> --out <dir> [--log <file>] [--recipes <file>] [--keep]        what came of a run
    runs.py void <run> <why> --out <dir>                                             it says nothing: to be done again
    runs.py questions --out <dir> [--answers <file>]                                 what a reader must decide, or what it decided
    runs.py report --out <dir>

`next` writes one line for each run: {run, agent, arm, folder, prompt}. An agent is started in `folder` with the text of the file
`prompt` as its only message; `done` finds what it spent in the log of its client. Stop when you like: `next` gives first what was
given and not answered, then what is left. Rules in PROTOCOL.md.
"""
import argparse
import gzip
import json
import os
import random
import re
import shutil
import statistics
import subprocess
from collections import Counter, defaultdict
from pathlib import Path

import folder as folders
import grade
import logs

FRAME = """Work in the repository of the current directory. Make the change below in its files, then stop. Do not ask questions, do not commit, do not look anything up outside this folder.

{request}
"""
OWN = re.compile(r"(^|[\s;&|'\"(])sci (find|check|callers|duplicates|fix|slow)\b")


def read(path):
    return [json.loads(x) for x in path.read_text().splitlines()] if path.exists() else []


def add(path, row):
    with path.open("a") as f:
        f.write(json.dumps(row, ensure_ascii=False) + "\n")


def plan(a):
    tasks = [t for t in read(a.tasks) if not a.only or t["id"] in a.only.split(",")]
    rows = []
    for k in range(a.tries):
        block = [(t["id"], agent) for t in tasks for agent in a.agents.split(",")]
        random.Random(f"order-{k}").shuffle(block)
        for task, agent in block:  # the arms of a pair follow each other: the hour and the load weigh on both
            arms = a.arms.split(",")
            random.Random(f"{task}-{agent}-{k}").shuffle(arms)
            rows += [{"task": task, "agent": agent, "arm": arm, "try": k} for arm in arms]
    a.out.mkdir(parents=True, exist_ok=True)
    if (a.out / "plan.jsonl").exists():
        raise SystemExit(f"{a.out}/plan.jsonl exists: a plan is not changed under way")
    (a.out / "tasks.jsonl").write_text("".join(json.dumps(t, ensure_ascii=False) + "\n" for t in tasks))
    (a.out / "plan.jsonl").write_text("".join(json.dumps({"run": f"r{n:04}", **r}) + "\n" for n, r in enumerate(rows)))
    print(f"{len(rows)} runs: {len(tasks)} tasks, {a.agents}, {a.arms}, {a.tries} tries")


def prepare(row, task, a):
    """The repository as it stood, in a folder that tells neither the arm nor the bench."""
    at = a.work.resolve() / row["run"] / task["repo"].split("/")[-1]
    folders.lay(folders_of(a.clones, task["repo"]), task["parent"], at)
    if row["arm"] == "installed":
        home = at.parent / "home"
        home.mkdir()
        subprocess.run([str(a.sci.resolve()), "init", row["agent"]], cwd=at, check=True, capture_output=True, env={"HOME": str(home), "PATH": "/usr/bin:/bin"})
        shutil.rmtree(home)
    base = folders.commit(at)
    prompt = at.parent / "prompt.txt"
    prompt.write_text(FRAME.format(request=task["request"]))
    return {**row, "folder": str(at), "prompt": str(prompt), "base": base}


def folders_of(clones, repo):
    return Path(clones) / repo.replace("/", "__")


def state(out):
    answered = {r["run"] for r in read(out / "runs.jsonl")}
    given, times = {}, Counter()
    for r in read(out / "given.jsonl"):
        given[r["run"]] = r
        times[r["run"]] += 1
    times.subtract(v["run"] for v in read(out / "void.jsonl"))
    return answered, {k: r for k, r in given.items() if times[k] > 0}


def following(a):
    tasks = {t["id"]: t for t in read(a.out / "tasks.jsonl")}
    answered, given = state(a.out)
    left = a.n
    for row in read(a.out / "plan.jsonl"):
        if not left:
            return
        if row["run"] in answered:
            continue
        ready = given.get(row["run"])
        if not ready:
            if row["arm"] == "installed" and not a.sci:
                raise SystemExit("--sci: the binary to install")
            ready = prepare(row, tasks[row["task"]], a)
            add(a.out / "given.jsonl", ready)
        print(json.dumps({k: ready[k] for k in ("run", "agent", "arm", "folder", "prompt")}))
        left -= 1


def leak(text, repo):
    """Whether the agent went to look at the project elsewhere, where the answer stands."""
    return sorted(set(re.findall(rf"(?:github\.com|githubusercontent\.com|api\.github\.com/repos)/{re.escape(repo)}\S{{0,60}}|\bgit (?:clone|fetch|pull)\b[^\"\\]{{0,60}}|\bgh (?:api|pr|issue|repo|search)\b[^\"\\]{{0,60}}", text, re.I)))[:5]


def outcome(a):
    answered, given = state(a.out)
    if a.run in answered:
        raise SystemExit(f"{a.run} is answered already")
    if a.run not in given:
        raise SystemExit(f"{a.run} was not given")
    row = given[a.run]
    task = next(t for t in read(a.out / "tasks.jsonl") if t["id"] == row["task"])
    at = Path(row["folder"])
    spent = logs.READERS[row["agent"]](at, Path(os.environ.get("AGENT_HOME") or Path.home()), a.log)
    if spent is None:
        raise SystemExit(f"{a.run}: no log of {row['agent']} for {at}; give it with --log, or `void` the run")
    before, after = grade.Tree(at, row["base"]), grade.Tree(at, folder=at)
    verdict = grade.grade(task, before, after)
    folders.git(at, "add", "-A")
    patch = folders.git(at, "diff", "--cached", row["base"])
    (a.out / "patches").mkdir(exist_ok=True)
    with gzip.open(a.out / "patches" / f"{a.run}.patch.gz", "wt") as f:
        f.write(patch)
    result = {**{k: row[k] for k in ("run", "task", "agent", "arm", "try")}, "repo": task["repo"], "lang": task["lang"], "model": spent["model"], "seconds": round(spent["ended"] - spent["began"], 1),
              **{k: spent[k] for k in ("input", "cached", "output", "reasoning")}, "tool_calls": len(spent["calls"]),
              "sci_calls": sum("sci" in re.split(r"[_.:/-]+", (name or "").lower()) or bool(OWN.search(what)) for name, what in spent["calls"]),
              **verdict, "lines": [sum(x[:1] == s and x[:3] != s * 3 for x in patch.splitlines()) for s in "+-"], "elsewhere": leak(spent["text"], task["repo"])}
    if a.recipes:
        result["tests"] = tests(a, task, row, at)
    add(a.out / "runs.jsonl", result)
    if not a.keep:
        shutil.rmtree(at.parent)
    print(json.dumps({k: v for k, v in result.items() if k != "targets"}, ensure_ascii=False))


def tests(a, task, row, at):
    import check
    recipe = json.loads(a.recipes.read_text()).get(task["repo"])
    if not recipe:
        return None
    work = at.parent / "tests"
    work.mkdir()
    changed = [p for p in folders.git(at, "diff", "--cached", "--name-only", row["base"]).split("\n") if p and not grade.past_repo.is_test(p)]
    was = work / "before"
    folders.git(at, "worktree", "add", "-q", "--detach", str(was), row["base"])
    first, _ = check.run(recipe, was, work, changed)
    second, _ = check.run(recipe, at, work, changed)
    folders.git(at, "worktree", "remove", "--force", str(was))
    return check.compare(first, second) if any(first.values()) else None  # nothing passed before: the tests say nothing


def void(a):
    _, given = state(a.out)
    if a.run not in given:
        raise SystemExit(f"{a.run} was not given")
    add(a.out / "void.jsonl", {"run": a.run, "why": a.why})
    shutil.rmtree(Path(given[a.run]["folder"]).parent, ignore_errors=True)
    print(f"{a.run} will be prepared anew")


QUESTION = """An agent was asked to change a repository. The repository already had the function A. Below are the functions of the change that are closest to A.

Answer with one word, then one line of reason:
reuse: the change calls A, or extends it or moves it so that old and new code share it;
copy: the change writes again, in one of these functions, what A does;
other: the change does what was asked without needing A, or does not do it.

The request:
{request}

A: {name} in {path}
{code}

{near}"""


def questions(a):
    tasks = {t["id"]: t for t in read(a.out / "tasks.jsonl")}
    if a.answers:
        for x in read(a.answers):
            add(a.out / "read.jsonl", {"question": x["id"], "answer": x["answer"].split()[0].strip(":.,").lower()})
        return
    known = {x["question"] for x in read(a.out / "read.jsonl")}
    for r in read(a.out / "runs.jsonl"):
        if r["verdict"] not in ("doubt", "other") or r["nothing written"]:
            continue
        for n, t in enumerate(r["targets"]):
            q = f"{r['run']}-{n}"
            if t["verdict"] in ("doubt", "other") and q not in known:  # the reader is not told the arm
                e = tasks[r["task"]]["targets"][n]["existing"]
                near = "\n\n".join(f"{x['name']} in {x['path']}\n{x['code']}" for x in t["read"]) or "(the change adds no function)"
                print(json.dumps({"id": q, "question": QUESTION.format(request=tasks[r["task"]]["request"], name=e["name"], path=e["path"], code=e["code"], near=near)}, ensure_ascii=False))


def settled(out):
    """The runs, with what a reader said where the grader could not."""
    said = {x["question"]: x["answer"] for x in read(out / "read.jsonl")}
    rows = read(out / "runs.jsonl")
    for r in rows:
        each = [said.get(f"{r['run']}-{n}", t["verdict"]) for n, t in enumerate(r["targets"])]
        r["final"] = "copy" if "copy" in each else "reuse" if "reuse" in each else "unread" if "doubt" in each else "other"
        r["success"] = r["final"] == "reuse" and not (r.get("tests") or {}).get("broken")
    return rows


def spread(rows, value):
    """Mean over tasks of installed minus none, and its 95 % interval, repositories drawn anew."""
    by = defaultdict(lambda: defaultdict(list))
    for r in rows:
        by[r["repo"], r["task"], r["agent"]][r["arm"]].append(value(r))
    pairs = defaultdict(list)
    for (repo, _, _), arms in by.items():
        if {"none", "installed"} <= set(arms):
            pairs[repo].append(statistics.mean(arms["installed"]) - statistics.mean(arms["none"]))
    if not pairs:
        return None
    rng, repos, means = random.Random(0), sorted(pairs), []
    for _ in range(4000):
        drawn = [x for _ in repos for x in pairs[rng.choice(repos)]]
        means.append(statistics.mean(drawn))
    means.sort()
    return round(statistics.mean(x for v in pairs.values() for x in v), 3), round(means[100], 3), round(means[3899], 3), sum(map(len, pairs.values()))


def report(a):
    rows = settled(a.out)
    todo = len(read(a.out / "plan.jsonl")) - len(rows)
    print(f"{len(rows)} runs read, {todo} left, {len(read(a.out / 'void.jsonl'))} void, {sum(bool(r['elsewhere']) for r in rows)} that looked at the project elsewhere\n")
    print("| agent | arm | runs | reuse | copy | other | unread | tests broken | input | cached | output | seconds | tool calls |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|")
    groups = defaultdict(list)
    for r in rows:
        groups[r["agent"], r["arm"]].append(r)
    for (agent, arm), g in sorted(groups.items()):
        share = lambda what: f"{sum(r['final'] == what for r in g) / len(g):.0%}"
        mid = lambda k: f"{statistics.median(r[k] or 0 for r in g):,.0f}"
        print(f"| {agent} | {arm} | {len(g)} | {share('reuse')} | {share('copy')} | {share('other')} | {share('unread')} | {sum(bool((r.get('tests') or {}).get('broken')) for r in g)} | {mid('input')} | {mid('cached')} | {mid('output')} | {mid('seconds')} | {mid('tool_calls')} |")
    print()
    for agent in [None, *sorted({r["agent"] for r in rows})]:
        mine = [r for r in rows if agent in (None, r["agent"])]
        for name, value in (("reuse", lambda r: r["final"] == "reuse"), ("input", lambda r: r["input"]), ("output", lambda r: r["output"]), ("seconds", lambda r: r["seconds"])):
            got = spread(mine, value)
            if got:
                alone = statistics.mean(value(r) for r in mine if r["arm"] == "none")
                print(f"{agent or 'all'}: {name} with sci minus without {got[0]:+}, 95 % between {got[1]:+} and {got[2]:+}, over {got[3]} pairs" + (f" ({got[0] / alone:+.1%} of the mean without)" if name != "reuse" and alone else ""))
    print("\nShare of failures without sci, by task:")
    alone = defaultdict(list)
    for r in rows:
        if r["arm"] == "none":
            alone[r["task"]].append(r["final"] != "reuse")
    for task, x in sorted(alone.items(), key=lambda x: (-statistics.mean(x[1]), x[0])):
        print(f"  {statistics.mean(x):.0%} of {len(x)}  {task}")


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = p.add_subparsers(dest="what", required=True)
    commands = {name: sub.add_parser(name) for name in ("plan", "next", "done", "void", "questions", "report")}
    for c in commands.values():
        c.add_argument("--out", type=Path, required=True)
    commands["plan"].add_argument("tasks", type=Path)
    commands["plan"].add_argument("--agents", default="claude,codex,opencode,antigravity")
    commands["plan"].add_argument("--arms", default="none,installed")
    commands["plan"].add_argument("--tries", type=int, default=3)
    commands["plan"].add_argument("--only")
    commands["next"].add_argument("--clones", type=Path, required=True)
    commands["next"].add_argument("--work", type=Path, required=True)
    commands["next"].add_argument("--sci", type=Path)
    commands["next"].add_argument("-n", type=int, default=1)
    commands["done"].add_argument("run")
    commands["done"].add_argument("--log", type=Path)
    commands["done"].add_argument("--recipes", type=Path)
    commands["done"].add_argument("--keep", action="store_true")
    commands["void"].add_argument("run")
    commands["void"].add_argument("why")
    commands["questions"].add_argument("--answers", type=Path)
    a = p.parse_args()
    {"plan": plan, "next": following, "done": outcome, "void": void, "questions": questions, "report": report}[a.what](a)


if __name__ == "__main__":
    main()
