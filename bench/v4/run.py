#!/usr/bin/env python3
"""Live agents on the reuse tasks, one arm at a time, in the order drawn by the protocol.

    run.py <tasks.jsonl> --config <local.json> --out <dir> --model <name> [--reps 5] [--arms …] [--limit N]

`local.json` holds what belongs to this machine: {"repos", "envs", "scratch", "socket", "ledger",
"opencode", "reuse"}. Arms and rules are in PROTOCOL.md. A finished trial is never run again.
"""
import argparse
import gzip
import json
import os
import random
import re
import shutil
import subprocess
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import judge
import mine

HERE = Path(__file__).parent
LINE = "Before writing code, search this repository for existing functions that already do the work, and call them."
ARMS = {"none": (), "line": ("line",), "list": ("line", "list"), "hook": ("hook",), "line+hook": ("line", "hook"),
        "product": ("product",), "line+product": ("line", "product"),
        "sentence": ("line",), "installed": ("installed",)}
SCI = ("product", "installed")
LISTED = 200
# Stands before the product's binary and keeps what it was told and what it said.
SPY = """#!/bin/bash
[ "$1" = hook ] || exec "$0.real" "$@"
call=$(cat); began=$(date +%s%3N)
said=$(printf '%s' "$call" | "$0.real" "$@"); code=$?
printf '{"in":%s,"out":%s,"ms":%s,"code":%s}\\n' "$call" "${said:-null}" $(($(date +%s%3N) - began)) $code >> /home/agent/hook.jsonl
printf '%s' "$said"
"""

# The index is made before the agent starts, as `sci init` does; its time is kept apart.
WARM = ("bash", "-c", 'a=$(date +%s%3N); sci index > /dev/null 2>&1; echo $(($(date +%s%3N) - a)) > /home/agent/index.ms; exec "$@"', "warm")

# The client's server is up, and its tools connected, before the request, as when a person types it:
# `opencode run` alone writes the model's instructions before the tools of a project have answered.
SERVED = ("bash", "-c", """export OPENCODE_PASSWORD=local
/tools/opencode serve --hostname 127.0.0.1 --port 5000 > /home/agent/server.log 2>&1 &
for i in $(seq 240); do grep -q listening /home/agent/server.log && break; sleep 0.5; done
/tools/opencode mcp list --server http://127.0.0.1:5000 > /dev/null 2>&1
for i in $(seq 240); do { [ "$1" = - ] || grep -rqs "mcp connected.*server=$1" /home/agent/.local/share/opencode/log; } && break; sleep 0.5; done
[ $i -lt 240 ] && echo $i > /home/agent/server.ready
shift; "$@\"""", "served")


def near(table, files, task):
    """The functions closest to the request's file: the file itself, what it imports, then by directory."""
    here = task["file"]
    imported = " ".join(i["module"] + " " + " ".join(n["name"] for n in i["names"]) for i in files[here]["imports"])
    words = set(re.findall(r"\w+", imported))

    def distance(file):
        a, b = Path(here).parent.parts, Path(file).parent.parts
        same = next((i for i, (x, y) in enumerate(zip(a, b)) if x != y), min(len(a), len(b)))
        return (file != here, Path(file).stem not in words, len(a) + len(b) - 2 * same, file)

    rows = [f for (file, path), f in table.items()
            if not mine.NOT_PRODUCT.search(file) and (file, path) != (here, task["function"]) and f["lang"] == task["lang"]
            and not re.fullmatch("__.*__", f["name"])]
    rows.sort(key=lambda f: (*distance(f["file"]), f["lines"][0]))
    return rows[:LISTED]


def instructions(arm, task, table, files):
    parts, seen = [], None
    if "line" in ARMS[arm]:
        parts.append(LINE)
    if "list" in ARMS[arm]:
        rows = near(table, files, task)
        lines, last = [], None
        for f in rows:
            if f["file"] != last:
                last = f["file"]
                lines.append(f"\n{last}")
            lines.append(f"- {f['path']}({', '.join(f['params'])})")
        h = task["helper"]
        seen = bool(h) and any((f["file"], f["path"]) == (h["file"], h["function"]) for f in rows)
        parts.append(f"Existing functions near `{task['file']}`:\n" + "\n".join(lines))
    return "\n\n".join(parts), seen


def prompt(task):
    return (f"In `{task['file']}`, the function `{task['function']}` has lost its body. Write it.\n\n{task['request']}\n\n"
            "Keep its signature. There is no network. When the function is written, stop.")


def lay(task, arm, conf, where, table, files):
    repo, home, tools = where / "repo", where / "home", where / "tools"
    judge.lay(task, conf["repos"], repo)
    text, listed = instructions(arm, task, table, files)
    if text:
        for name in ("AGENTS.md", "CLAUDE.md"):
            path = repo / name
            if name == "AGENTS.md" or path.exists():
                old = path.read_text() if path.exists() else ""
                path.write_text(old + ("\n\n" if old else "") + text + "\n")
        judge.commit(repo)
    (where / "root").mkdir()
    tools.mkdir()
    sci = tools / "bin" / "sci"
    if set(ARMS[arm]) & set(SCI):
        (tools / "bin").mkdir()
        shutil.copy(conf["sci"], sci)
    os.link(conf["opencode"], tools / "opencode")
    config = home / ".config" / "opencode"
    config.mkdir(parents=True)
    if "hook" in ARMS[arm]:
        shutil.copy(conf["reuse"], tools / "reuse")
        (config / "plugins" / "lib").mkdir(parents=True)
        shutil.copy(HERE / "hook" / "opencode.js", config / "plugins" / "reuse.js")
        shutil.copy(HERE / "hook" / "check.mjs", config / "plugins" / "lib" / "check.mjs")
    if "product" in ARMS[arm]:
        # What `sci init opencode` writes, without its line in AGENTS.md nor its tools: the hook alone.
        with tempfile.TemporaryDirectory(dir=where) as d:
            init(sci, d, d)
            (config / "plugins").mkdir(parents=True)
            shutil.copy(Path(d) / ".opencode/plugins/sci.js", config / "plugins" / "sci.js")
    if "installed" in ARMS[arm]:
        # All that `sci init opencode` leaves in the repository; the index is made again in the sandbox.
        with tempfile.TemporaryDirectory(dir=where) as d:
            init(sci, repo, d)
        judge.commit(repo)
    if set(ARMS[arm]) & set(SCI):
        os.rename(sci, sci.with_name("sci.real"))
        sci.write_text(SPY)
        sci.chmod(0o755)
    return listed


def init(sci, repo, home, client="opencode"):
    subprocess.run(["unshare", "-rn", str(sci), "init", client, "--repo", str(repo)], check=True, capture_output=True, env={"HOME": str(home), "PATH": "/usr/bin:/bin"})


def opencode(config, tag, model):
    (config / "opencode.json").write_text(json.dumps({
        "$schema": "https://opencode.ai/config.json", "model": f"bench/{model}", "share": "disabled", "autoupdate": False,
        "provider": {"bench": {"npm": "@ai-sdk/openai-compatible", "name": "Bench",
                               "options": {"baseURL": f"http://127.0.0.1:4000/{tag}/v1", "apiKey": "none"},
                               "models": {model: {"name": model, "tools": True, "reasoning": True,
                                                  "limit": {"context": 1048576, "output": 65536}}}}}}))


def spent(ledger, tag, since=0):
    rows = [r for r in (json.loads(x) for x in Path(ledger).read_text().splitlines() if f'"{tag}"' in x) if r["at"] >= since]
    return {"requests": len(rows), "input": sum(r["input"] for r in rows), "cached": sum(r["cached"] for r in rows),
            "output": sum(r["output"] for r in rows), "usd": round(sum(r["usd"] for r in rows), 6),
            "failed_requests": sum(r["status"] != 200 for r in rows)}


def spied(row):
    """A line of SPY in the words of the first hook's log."""
    if "in" not in row:
        return row
    out = (row["out"] or {}).get("hookSpecificOutput", {})
    why, more = out.get("permissionDecisionReason", ""), out.get("additionalContext", "")
    named = lambda text: [{"file": a, "line": int(b), "name": c} for a, b, c in re.findall(r"^(?:- )?(\S[^\n]*?):(\d+) `([^`\n]+)`", text, re.M)]
    moment = "request" if "prompt" in row["in"] else "write"
    return {"moment": moment, "ms": row["ms"], "failed": row["code"] != 0, "refused": bool(why), "new": [{"function": None, "existing": named(why)}] if why else [],
            "told": named(more), "library": re.findall(r"^- `([^`\n]+)`", more, re.M), "file": (row["in"].get("tool_input") or {}).get("path")}


def behaviour(events, hook_log, file):
    """Searches before the first write, writes that went around the hook, refusals."""
    calls = [e["part"] for e in events if e.get("type") == "tool_use"]
    first = next((i for i, c in enumerate(calls) if c["tool"] in ("edit", "write", "multiedit", "patch")), len(calls))
    search = re.compile(r"\b(rg|grep|ag|ack|find|git grep)\b")
    searches = [c for c in calls[:first] if c["tool"] in ("grep", "glob", "search") or (c["tool"] in ("shell", "bash") and search.search(str(c["state"].get("input"))))]
    tools = {}
    for c in calls:
        tools[c["tool"]] = tools.get(c["tool"], 0) + 1
    hook = [spied(json.loads(x)) for x in hook_log.read_text().splitlines()] if hook_log.exists() else []
    # The product asked by the agent itself, by a tool or in the shell, before and after the first write.
    own = [{"tool": c["tool"], "input": str(c["state"].get("input"))[:400], "before": i < first, "status": c["state"].get("status")} for i, c in enumerate(calls)
           if c["tool"].startswith("sci") or (c["tool"] == "execute" and re.search(r"tools\s*(\.|\[\W)sci\b", str(c["state"].get("input")))) or (c["tool"] in ("shell", "bash") and re.search(r"(^|[\s;&|'\"(])sci (find|check|callers|duplicates|fix|slow)\b", str(c["state"].get("input"))))]
    return {"tool_calls": tools, "sci_calls": own, "searches_before_writing": len(searches),
            "shell_writes": sum(c["tool"] in ("shell", "bash") and bool(re.search(r"(>|sed -i|write_text|open\([^)]*['\"][wa])", str(c["state"].get("input")))) and Path(file).name in str(c["state"].get("input")) for c in calls),
            "refusals": sum(h["refused"] for h in hook), "hook": hook}


def trial(task, arm, rep, conf, args, table, files, envs):
    tag = f"{args.tag}-{task['id']}-{arm.replace('+', '_')}-{rep}"
    where = Path(tempfile.mkdtemp(prefix="trial-", dir=conf["scratch"]))
    try:
        listed = lay(task, arm, conf, where, table, files)
        opencode(where / "home/.config/opencode", tag, args.model)
        env = envs.get(task["repo"])
        began, since = time.monotonic(), time.time()
        try:
            run = subprocess.run(
                [str(HERE / "sandbox.sh"), str(where / "root"), str(where / "repo"), str(where / "home"), env["env"] if env else "-",
                 str(where / "tools"), conf["socket"], "env", *(env["set"] if env else []), "REUSE_LOG=/home/agent/hook.jsonl", f"PATH=/tools/bin:{'/env/bin:' if env else ''}/usr/bin:/bin:/usr/sbin",
                 *(WARM if set(ARMS[arm]) & set(SCI) and conf.get("warm") else ()), *SERVED, "sci" if "installed" in ARMS[arm] else "-", "/tools/opencode", "run", "--server", "http://127.0.0.1:5000", "-m", f"bench/{args.model}", "--format", "json", "--auto", "--archived", prompt(task)],
                capture_output=True, text=True, timeout=args.timeout, stdin=subprocess.DEVNULL)
            code, out = run.returncode, run.stdout
        except subprocess.TimeoutExpired as late:
            code, out = "timeout", (late.stdout or b"").decode(errors="replace")
        seconds = round(time.monotonic() - began, 1)
        events = [json.loads(x) for x in out.splitlines() if x.startswith("{")]
        keep = args.out / "transcripts"
        keep.mkdir(exist_ok=True)
        with gzip.open(keep / f"{tag}.jsonl.gz", "wt") as f:
            f.write(out)
        git = ["git", "-C", str(where / "repo")]
        subprocess.run([*git, "add", "-A"], check=True)
        patch = subprocess.run([*git, "diff", "--cached", "HEAD"], capture_output=True, text=True, errors="replace").stdout
        (keep / f"{tag}.patch").write_text(patch)
        if (where / "home/hook.jsonl").exists():
            shutil.copy(where / "home/hook.jsonl", keep / f"{tag}.hook.jsonl")
        if "installed" in ARMS[arm]:
            (where / "repo/.opencode/plugins/sci.js").unlink(missing_ok=True)  # its functions are not the agent's
        if task["helper"]:
            verdict = judge.judge(task, conf["repos"], conf["reuse"], where / "repo", table)
        else:
            f = judge.dump(conf["reuse"], where / "repo").get((task["file"], task["function"]))
            raw = (where / "repo" / task["file"]).read_bytes()
            text = raw[f["span"][0]:f["span"][1]].decode(errors="replace") if f else ""
            verdict = {"reuse": None, "reused": None, "calls": [], "code": text, "added": [], "written": bool(text) and "NotImplementedError" not in text}
        passed = None
        if task["tests"]:
            ok = judge.tests(task, envs, where / "repo", select=task["test_files"]) or set()
            passed = all(t in ok for t in task["tests"])
        return {"task": task["id"], "arm": arm, "rep": rep, "model": args.model, "exit": code, "seconds": seconds, **spent(conf["ledger"], tag, since),
                **behaviour(events, where / "home/hook.jsonl", task["file"]), "helper_listed": listed,
                "index_ms": int((where / "home/index.ms").read_text()) if (where / "home/index.ms").exists() else None, "server_ready": (where / "home/server.ready").exists(), "passed": passed, **verdict,
                "patch_lines": sum(x[:1] in "+-" for x in patch.splitlines())}
    finally:
        shutil.rmtree(where, ignore_errors=True)


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("tasks", type=Path)
    p.add_argument("--config", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--model", required=True)
    p.add_argument("--reps", type=int, default=5)
    p.add_argument("--arms", nargs="+", default=list(ARMS)[:5], choices=list(ARMS))
    p.add_argument("--only", type=Path, help="file with the ids of the tasks to run")
    p.add_argument("--tag", default="b", help="prefix of these trials in the ledger")
    p.add_argument("--timeout", type=int, default=2400)
    p.add_argument("--by-task", action="store_true", help="all the arms of a task one after the other, the first two arms given first, in a drawn order")
    p.add_argument("--side", type=int, default=1, help="trials side by side")
    p.add_argument("--memory", type=int, default=1500, help="MB that must be free before a trial starts")
    p.add_argument("--limit", type=float, default=1.2, help="stop when these trials have cost this many dollars")
    args = p.parse_args()
    conf = json.loads(args.config.read_text())
    envs = json.loads(Path(conf["envs"]).read_text())
    args.out.mkdir(parents=True, exist_ok=True)
    log = args.out / "trials.jsonl"
    rows = [json.loads(x) for x in log.read_text().splitlines()] if log.exists() else []
    done = {(r["task"], r["arm"], r["rep"]) for r in rows}
    tasks = [json.loads(x) for x in args.tasks.read_text().splitlines()]
    if args.only:
        tasks = [t for t in tasks if t["id"] in args.only.read_text().split()]
    known = {}
    todo = []
    for rep in range(args.reps):
        block = [(t, arm, rep) for t in tasks for arm in args.arms]
        rng = random.Random(f"order-{args.tasks.stem}-{rep}")
        rng.shuffle(block)
        if args.by_task:
            block = [(t, arm, rep) for t in dict.fromkeys(t["id"] for t, _, _ in block)
                     for group in (args.arms[:2], args.arms[2:]) for arm in rng.sample(group, len(group))]
            block = [(next(t for t in tasks if t["id"] == i), arm, rep) for i, arm, rep in block]
        todo += block
    lock, gate = threading.Lock(), threading.Lock()

    def one(job):
        task, arm, rep = job
        if (task["id"], arm, rep) in done or stop:
            return
        # The machine is shared: trials start one after the other, and never while memory is short.
        with gate:
            if sum(r["usd"] for r in rows) >= args.limit:
                stop.append("STOP: budget of the experiment reached")
                return
            if task["repo"] not in known:
                root = judge.source_dir(task, conf["repos"])
                run = subprocess.run([conf["reuse"], "dump", str(root)], capture_output=True, text=True, check=True)
                path = Path(conf["scratch"]) / f"table-{os.getpid()}.jsonl"
                path.write_text(run.stdout)
                known[task["repo"]] = mine.load(path)
            while int(re.search(r"MemAvailable:\s+(\d+)", Path("/proc/meminfo").read_text()).group(1)) < args.memory * 1000:
                time.sleep(10)
            if args.side > 1:
                time.sleep(15)
        table, files = known[task["repo"]]
        load = os.getloadavg()[0]
        for attempt in range(4):
            row = trial(task, arm, rep, conf, args, table, files, envs)
            row.update(attempt=attempt, load=round(load, 1), side=args.side)
            # No answer of the model at all and nothing written: the provider, or a client that could not reach its server. Run again, and say so.
            if row["written"] or row["requests"] > row["failed_requests"]:
                break
        with lock:
            rows.append(row)
            with log.open("a") as f:
                f.write(json.dumps(row) + "\n")
            print(f"{len(rows)}/{len(todo)} {task['id']} {arm} {rep}: {row['reuse']} written={row['written']} passed={row['passed']} "
                  f"refusals={row['refusals']} {row['seconds']}s {row['usd']}$ exit={row['exit']}", flush=True)

    stop = []
    with ThreadPoolExecutor(args.side) as pool:
        for _ in pool.map(one, todo):
            pass
    for text in stop:
        print(text)


if __name__ == "__main__":
    main()
