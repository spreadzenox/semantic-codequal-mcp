#!/usr/bin/env python3
"""The fifth run: Codex on the reuse tasks, without the product and with what `sci init codex` leaves.

    run_codex.py <tasks.jsonl> --config <local.json> --out <dir> [--side 2] [--week 50] [--only <ids>]

`local.json`: {"repos", "scratch", "reuse", "sci", "socket" (door_codex.py), "codex" (folder of the release), "login"}.
Rules are in PROTOCOL.md. The two arms of a task run one after the other, in a drawn order; a finished
trial is never run again. The login is bound inside the sandbox, never copied, and nothing is kept that
holds a piece of it.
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
import run

HERE = Path(__file__).parent
ARMS = ("none", "installed")
MODEL = re.search(r'^model = "(.*)"', (HERE / "codex.toml").read_text(), re.M).group(1)
CODEX = "/tools/codex/bin/codex"
SEARCH = re.compile(r"\b(rg|grep|ag|ack|find|git grep)\b")
OWN = re.compile(r"(^|[\s;&|'\"(])sci (find|check|callers|duplicates|fix|slow)\b")


def lay(task, arm, conf, where):
    repo, home, tools = where / "repo", where / "home", where / "tools"
    judge.lay(task, conf["repos"], repo)
    (where / "root").mkdir()
    (home / ".codex").mkdir(parents=True)
    shutil.copy(HERE / "codex.toml", home / ".codex" / "config.toml")
    (tools / "bin").mkdir(parents=True)
    for file in ("codex-package.json", "bin/codex", "bin/codex-code-mode-host", "bin/codex-exec-server", "codex-path/rg", "codex-resources/bwrap"):
        to = tools / "codex" / file
        to.parent.mkdir(parents=True, exist_ok=True)
        os.link(Path(conf["codex"]) / file, to)
    if arm == "installed":
        sci = tools / "bin" / "sci"
        shutil.copy(conf["sci"], sci)
        with tempfile.TemporaryDirectory(dir=where) as d:
            run.init(sci, repo, d, "codex")
        judge.commit(repo)
        os.rename(sci, sci.with_name("sci.real"))
        sci.write_text(run.SPY)
        sci.chmod(0o755)


def secrets(login):
    """The tokens of the login, whole and by their last part (a token's signature)."""
    def walk(x):
        if isinstance(x, dict):
            for v in x.values():
                yield from walk(v)
        elif isinstance(x, str) and len(x) >= 20:
            yield x
            yield x.split(".")[-1][:40]
    tokens = json.loads(Path(login).read_text())["tokens"]
    return {s for s in walk({k: v for k, v in tokens.items() if k != "account_id"}) if len(s) >= 20}


def keep(path, text, login):
    # Codex heads its session with the account and the user: no secret, but nobody's business.
    text = re.sub(r'"(creator_user_id|creator_account_id|account_id)": ?"[^"]*"', r'"\1": ""', text)
    for s in secrets(login):
        text = text.replace(s, "[login removed]")
    with gzip.open(path, "wt") as f:
        f.write(text)
    return "[login removed]" in text


def rollout(home):
    return [json.loads(x) for p in sorted((home / ".codex/sessions").rglob("rollout-*.jsonl")) for x in p.read_text().splitlines() if x.startswith("{")]


def quota(lines):
    """The last state of the plan the server gave: {minutes of the window: {used, resets}}."""
    last = {}
    for x in lines:
        limits = (x.get("payload") or {}).get("rate_limits") if x.get("type") == "event_msg" else None
        for w in ("primary", "secondary"):
            if limits and limits.get(w):
                last[str(limits[w]["window_minutes"])] = {"used": limits[w]["used_percent"], "resets": limits[w].get("resets_at")}
    return last


def reached(lines):
    """What of the product stands in the messages the model received before its first answer."""
    said = ""
    for x in lines:
        p = x.get("payload") or {}
        if x.get("type") == "response_item" and p.get("role") == "assistant":
            break
        if x.get("type") == "response_item" and p.get("type") == "message":
            said += json.dumps(p["content"])
    return {"list": "sci: functions of this project" in said, "tools": "mcp__sci" in said, "text": "<!-- sci -->" in said}


def behaviour(events, hook_log, file):
    items = [e["item"] for e in events if e.get("type") == "item.completed"]
    kinds = {}
    for i in items:
        kinds[i["type"]] = kinds.get(i["type"], 0) + 1
    acts = [i for i in items if i["type"] in ("command_execution", "file_change", "mcp_tool_call")]
    first = next((n for n, i in enumerate(acts) if i["type"] == "file_change"), len(acts))
    own = [{"tool": f"{i['server']}.{i['tool']}", "input": json.dumps(i.get("arguments"))[:400], "before": n < first, "status": i.get("status")} if i["type"] == "mcp_tool_call"
           else {"tool": "shell", "input": i["command"][:400], "before": n < first, "status": i.get("status")}
           for n, i in enumerate(acts) if (i["type"] == "mcp_tool_call" and i.get("server") == "sci") or (i["type"] == "command_execution" and OWN.search(i["command"]))]
    hook = [run.spied(json.loads(x)) for x in hook_log.read_text().splitlines()] if hook_log.exists() else []
    return {"tool_calls": kinds, "sci_calls": own, "searches_before_writing": sum(i["type"] == "command_execution" and bool(SEARCH.search(i["command"])) for i in acts[:first]),
            "shell_writes": sum(i["type"] == "command_execution" and bool(re.search(r"(>|sed -i|write_text|open\([^)]*['\"][wa])", i["command"])) and Path(file).name in i["command"] for i in acts),
            "refusals": sum(h["refused"] for h in hook), "hook": hook}


def trial(task, arm, conf, args, table):
    tag = f"{args.tag}-{task['id']}-{arm}"
    where = Path(tempfile.mkdtemp(prefix="trial-", dir=conf["scratch"]))
    try:
        lay(task, arm, conf, where)
        home, repo = where / "home", where / "repo"
        began = time.monotonic()
        try:
            done = subprocess.run(
                [str(HERE / "sandbox.sh"), str(where / "root"), str(repo), str(home), "-", str(where / "tools"), conf["socket"],
                 "env", "HTTPS_PROXY=http://127.0.0.1:4000", "PATH=/tools/bin:/usr/bin:/bin:/usr/sbin", *(run.WARM if arm == "installed" else ()),
                 CODEX, "exec", "--json", "--color", "never", run.prompt(task)],
                capture_output=True, text=True, errors="replace", timeout=args.timeout, stdin=subprocess.DEVNULL, start_new_session=True, env={**os.environ, "LEND": conf["login"]})
            code, out, err = done.returncode, done.stdout, done.stderr
        except subprocess.TimeoutExpired as late:
            code, out, err = "timeout", (late.stdout or b"").decode(errors="replace"), (late.stderr or b"").decode(errors="replace")
        seconds = round(time.monotonic() - began, 1)
        events = [json.loads(x) for x in out.splitlines() if x.startswith("{")]
        lines = rollout(home)
        folder = args.out / "transcripts"
        folder.mkdir(exist_ok=True)
        stamp = f"{tag}-{int(time.time())}"
        leaked = keep(folder / f"{stamp}.jsonl.gz", out + "\n" + "\n".join(json.dumps({"stderr": x}) for x in err.splitlines()), conf["login"])
        leaked |= keep(folder / f"{stamp}.rollout.gz", "\n".join(json.dumps(x) for x in lines), conf["login"])
        hook_log = home / "hook.jsonl"
        if hook_log.exists():
            leaked |= keep(folder / f"{stamp}.hook.gz", hook_log.read_text(), conf["login"])
        git = ["git", "-C", str(repo), "-c", "core.safecrlf=false"]
        subprocess.run([*git, "add", "-A"], check=True)
        patch = subprocess.run([*git, "diff", "--cached", "HEAD"], capture_output=True, text=True, errors="replace").stdout
        leaked |= keep(folder / f"{stamp}.patch.gz", patch, conf["login"])
        verdict = judge.judge(task, conf["repos"], conf["reuse"], repo, table)
        ends = [e for e in events if e.get("type") in ("turn.completed", "turn.failed", "error")]
        usage = next((e["usage"] for e in reversed(events) if e.get("type") == "turn.completed"), {})
        if not usage:  # cut by the clock: the last count the client wrote
            usage = next((x["payload"]["info"]["total_token_usage"] for x in reversed(lines) if x.get("type") == "event_msg" and x["payload"].get("type") == "token_count" and x["payload"].get("info")), {})
        end = "clock" if code == "timeout" else ends[-1]["type"] if ends else "silent"
        index = home / "index.ms"
        return {"task": task["id"], "arm": arm, "rep": 0, "model": MODEL, "exit": code, "end": end, "failure": json.dumps(ends[-1])[:300] if end in ("turn.failed", "error") else None, "seconds": seconds,
                "input": usage.get("input_tokens"), "cached": usage.get("cached_input_tokens"), "output": usage.get("output_tokens"), "reasoning": usage.get("reasoning_output_tokens"),
                "quota": quota(lines), "reached": reached(lines), **behaviour(events, hook_log, task["file"]), "index_ms": int(index.read_text()) if index.exists() else None, "login_seen": leaked, "transcript": stamp,
                **verdict, "patch_lines": sum(x[:1] in "+-" for x in patch.splitlines())}
    finally:
        shutil.rmtree(where, ignore_errors=True)


def failed(row):
    """Why this run says nothing about the agent; None when it counts."""
    if row["end"] not in ("turn.completed", "clock"):
        return row["failure"] or "no answer"
    if row["arm"] == "installed" and not any(h["moment"] == "request" for h in row["hook"]):
        return "the hook was not called at the request"
    if row["arm"] == "installed" and not (row["reached"]["tools"] and row["reached"]["text"]):
        return "the tools or the text of the product did not reach the model"


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("tasks", type=Path)
    p.add_argument("--config", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--only", help="ids of tasks, separated by commas")
    p.add_argument("--tag", default="c")
    p.add_argument("--timeout", type=int, default=2400)
    p.add_argument("--side", type=int, default=2)
    p.add_argument("--memory", type=int, default=1800, help="MB that must be free before a trial starts")
    p.add_argument("--week", type=float, default=50, help="stop at this share of the plan's week, in percent")
    args = p.parse_args()
    conf = json.loads(args.config.read_text())
    args.out.mkdir(parents=True, exist_ok=True)
    log = args.out / "trials.jsonl"
    rows = [json.loads(x) for x in log.read_text().splitlines()] if log.exists() else []
    done = {(r["task"], r["arm"]) for r in rows}
    tasks = [json.loads(x) for x in args.tasks.read_text().splitlines()]
    if args.only:
        tasks = [t for t in tasks if t["id"] in args.only.split(",")]
    rng = random.Random(f"order-{args.tasks.stem}-codex")
    rng.shuffle(tasks)
    todo = [(t, rng.sample(ARMS, 2)) for t in tasks]
    lock, gate = threading.Lock(), threading.Lock()
    plan, stop = {}, []
    if rows:
        plan.update(rows[-1]["quota"])

    def ready():
        """Waits for memory and for the plan; False when the week's share is spent."""
        while True:
            if plan.get("10080", {}).get("used", 0) >= args.week:
                stop.append(f"STOP: {plan['10080']['used']} % of the week used")
                return False
            short = plan.get("300", {})
            if short.get("used", 0) >= 97 and (short.get("resets") or 0) > time.time():
                print(f"window full, asleep until {time.strftime('%H:%M', time.gmtime(short['resets']))} UTC", flush=True)
                time.sleep(short["resets"] - time.time() + 60)
                plan.pop("300", None)
            if int(re.search(r"MemAvailable:\s+(\d+)", Path("/proc/meminfo").read_text()).group(1)) >= args.memory * 1000:
                return True
            time.sleep(15)

    def one(job):
        task, arms = job
        arms = [a for a in arms if (task["id"], a) not in done]
        if not arms or stop:
            return
        with gate:
            dumped = Path(conf["scratch"]) / f"table-{os.getpid()}.jsonl"
            dumped.write_text(subprocess.run([conf["reuse"], "dump", str(judge.source_dir(task, conf["repos"]))], capture_output=True, text=True, check=True).stdout)
            table = mine.load(dumped)[0]
            dumped.unlink()
        for arm in arms:
            tries = 0
            while True:
                with gate:
                    if stop or not ready():
                        return
                    time.sleep(5)
                load = os.getloadavg()[0]
                row = trial(task, arm, conf, args, table)
                why = failed(row)
                row.update(attempt=tries, load=round(load, 1), side=args.side, at=int(time.time()), void=why)
                with lock:
                    plan.update(row["quota"])
                    if not why:
                        rows.append(row)
                    with (args.out / "void.jsonl" if why else log).open("a") as f:
                        f.write(json.dumps(row) + "\n")
                    q = {k: v["used"] for k, v in row["quota"].items()}
                    print(f"{len(rows)}/{2 * len(todo)} {task['id']} {arm}: {why or row['reuse']} written={row['written']} refusals={row['refusals']} {row['seconds']}s in={row['input']} out={row['output']} quota={q} end={row['end']}", flush=True)
                if row["login_seen"]:
                    stop.append("STOP: a piece of the login was in a transcript (removed before keeping it)")
                    return
                if not why:
                    break
                if re.search("usage.?limit", why, re.I):  # the plan, not the agent: wait for its reset, however often
                    resets = plan.get("300", {}).get("resets") or 0
                    plan["300"] = {"used": 100, "resets": resets if resets > time.time() else time.time() + 1800}
                    continue
                tries += 1
                if tries == 4:
                    stop.append(f"STOP: four failures in a row on {task['id']} {arm}")
                    return

    with ThreadPoolExecutor(args.side) as pool:
        for _ in pool.map(one, todo):
            pass
    print(stop[0] if stop else "DONE", flush=True)


if __name__ == "__main__":
    main()
