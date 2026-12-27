#!/usr/bin/env python3
"""The calls that the agents of finished trials made to sci, sent again to another build.

    again.py run <dir of run.py>… --tag <prefix>… --tasks <tasks.jsonl> --config <local.json> --sci <binary> --out <dir> [--only <id>…]
    again.py compare <dir of run.py>… --tag <prefix>… --tasks <tasks.jsonl> --new <dir> --control <dir> [--read reading.json] [--out out.json]

Rules in PROTOCOL.md, "What the live trials are worth for the published program". No model is called. The repository is laid out as for
the trial, in the same sandbox; edits are made as the agent made them; nothing of the project is built or run.
"""
import argparse
import gzip
import json
import re
import shutil
import subprocess
import sys
import tempfile
from collections import Counter
from pathlib import Path

HERE = Path(__file__).parent
SHELL = re.compile(r"(?:^|[\s;&|'\"(])sci (?:find|check|callers|duplicates|fix|slow)\b")
# Lines that change files of the project by themselves, without building anything.
TIDY = re.compile(r"^cd /work && rm -f \S+ && git status --short$")


def steps(events):
    """What is replayed, in the order in which it began."""
    calls = sorted((e["part"] for e in events if e.get("type") == "tool_use"), key=lambda p: p["state"]["time"]["start"])
    for p in calls:
        s, given = p["state"], p["state"].get("input") or {}
        if p["tool"] in ("edit", "write"):
            yield {"kind": "write", "input": given, "done": s["status"] == "completed"}
        elif p["tool"] in ("shell", "bash") and (SHELL.search(given.get("command", "")) or TIDY.match(given.get("command", ""))):
            yield {"kind": "shell" if SHELL.search(given["command"]) else "tidy", "command": given["command"], "dir": given.get("workdir") or "/work", "was": s.get("output", "")}
        elif p["tool"] == "execute":
            inner = [t for t in ((s.get("metadata") or {}).get("metadata") or {}).get("toolCalls") or [] if t["tool"].startswith("sci.")]
            if s.get("output", "").startswith("Error: Invalid arguments for tool"):
                continue  # refused by the client: sci was not asked
            for n, t in enumerate(inner):
                yield {"kind": "tool", "name": t["tool"][4:], "input": t.get("input") or {}, "was": s.get("output", ""), "of": len(inner), "n": n, "code": given.get("code", "")}


def inside(plan):
    """In the sandbox: the driver."""
    plan = json.loads(Path(plan).read_text())
    subprocess.run(["sci", "index"], capture_output=True)
    server = subprocess.Popen(["sci", "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    count = 0

    def ask(method, params, wait=True):
        nonlocal count
        count += 1
        server.stdin.write(json.dumps({"jsonrpc": "2.0", "method": method, "params": params, **({"id": count} if wait else {})}) + "\n")
        server.stdin.flush()
        while wait:
            line = server.stdout.readline()
            if not line:
                return {"error": "the server stopped"}
            said = json.loads(line)
            if said.get("id") == count and "method" not in said:
                return said.get("result", said)

    hello = ask("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "opencode", "version": "1"}})
    ask("notifications/initialized", {}, wait=False)
    said = {"hello": hello, "tools": ask("tools/list", {}), "steps": []}

    takes = {t["name"]: set(t["inputSchema"].get("properties", {})) for t in said["tools"].get("tools", [])}

    def hook(call):
        run = subprocess.run(["sci", "hook"], input=json.dumps(call), capture_output=True, text=True)
        return {"code": run.returncode, "out": json.loads(run.stdout) if run.stdout.strip() else None}

    said["steps"].append(hook(plan["prompt"]))
    for s in plan["steps"]:
        if s["kind"] == "write":
            given = s["input"]
            said["steps"].append(hook({"session_id": plan["prompt"]["session_id"], "tool_input": given}))
            if not s["done"]:
                continue
            path = Path("/work") / given["path"]
            if "content" in given:
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(given["content"])
            else:
                old = path.read_bytes().decode()
                if given["oldString"] not in old:
                    said["steps"][-1]["edit"] = "not found as it is"
                path.write_bytes(old.replace(given["oldString"], given["newString"], -1 if given.get("replaceAll") else 1).encode())
        elif s["kind"] in ("shell", "tidy"):
            run = subprocess.run(["bash", "-c", s["command"]], cwd=s["dir"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
            said["steps"].append({"code": run.returncode, "out": run.stdout})
        else:
            said["steps"].append({"out": ask("tools/call", {"name": s["name"], "arguments": {k: v for k, v in s["input"].items() if k in takes[s["name"]]}})})  # the client leaves out what a tool does not take
    server.kill()
    Path("/home/agent/said.json").write_text(json.dumps(said))


NAMED = re.compile(r"^(?:- )?(\S[^\n]*?):(\d+) `([^`\n]+)`", re.M)
PLACE = re.compile(r"(?:^|\s)([^\s:]+):(\d+)  (\S+)", re.M)
FIELD = re.compile(r'"(name|path)":\s*"((?:[^"\\]|\\.)*)"|"(lines)":\s*\[\s*(\d+),\s*(\d+)\s*\]')
CHANCE = re.compile(r'"chance":\s*([\d.]+)|(\d+) %|(likely the same job|likely to do a part)')


def heard(step, answer):
    """What the agent was told, in words, and the part of it that decides: (text, signature)."""
    if step["kind"] == "hook":
        out = ((answer or {}).get("hookSpecificOutput") or {}) if isinstance(answer, dict) else {}
        why, more = out.get("permissionDecisionReason") or "", out.get("additionalContext") or ""
        text = why or more
        decision = "refused" if out.get("permissionDecision") == "deny" else "note" if more else "silent"
        return text, [decision, [list(x) for x in NAMED.findall(text)], re.findall(r"^- `([^`\n]+)`", text, re.M)]
    text = answer
    if step["kind"] == "shell" and re.search(r"sci check", step["command"]):
        return text, ["check", [list(x) for x in PLACE.findall(text)] or ["no alert" if " 0 to look at" in text else re.sub(r"\S*bash: ", "", text[:200])], []]
    if step["kind"] == "shell":
        libraries = re.findall(r"^ +\d+ %  (\S+)", text.split("from libraries:")[1], re.M) if "from libraries:" in text else []
        return text, ["command", [list(x) for x in PLACE.findall(text)] or [text[:200]], libraries]
    if re.search(r"give (either )?`code`[^\n]*`words`", text):
        return text, ["error", ["neither a draft nor words"], []]
    # What is said of libraries stands between "libraries" and "parts".
    before, _, after = text.partition('"libraries"')
    libraries, _, parts = after.partition('"parts"')
    fields = lambda t: [list(filter(None, x)) for x in FIELD.findall(t)]
    return text, ["tool", fields(before + parts) or [re.sub(r"\s", "", text)[:300]], fields(libraries)]


def spoken(step, said):
    """The answer of a replayed step as the agent would have read it."""
    if step["kind"] != "tool":
        return said["out"]
    out = said["out"]
    text = "\n".join(c.get("text", "") for c in out.get("content") or []) or json.dumps(out)
    if out.get("isError"):
        return text
    code = step["code"]
    try:
        if "null, 1" in code:
            text = json.dumps(json.loads(text), indent=1, ensure_ascii=False)
    except ValueError:
        pass
    cut = re.search(r"slice\(0,\s*(\d+)\)", code)
    return text[: int(cut[1])] if cut else text


def same(step, was, now):
    """same, words, order, or what changed."""
    (a, x), (b, y) = heard(step, was), heard(step, now)
    if a.strip() == b.strip():
        return "same text"
    if x == y or step["kind"] == "tool" and b.strip() and b.strip() in a:
        return "other words"
    if x[0] != y[0]:
        return f"{x[0]}, now {y[0]}"
    if sorted(map(str, x[1])) == sorted(map(str, y[1])) and sorted(map(str, x[2])) == sorted(map(str, y[2])):
        return "another order"
    if x[1] == y[1]:
        return "other library functions"
    return "other functions"


def compare(a):
    from product import last
    tasks = {t["id"]: t for t in map(json.loads, a.tasks.read_text().splitlines())}
    read = json.loads(a.read.read_text()) if a.read else {}
    rows, calls = [], []
    for name, r, hook, plan, _ in trials(a):
        new, control = (json.loads((d / f"{name}.json").read_text()) for d in (a.new, a.control))
        prompt = next(i for i, x in enumerate(hook) if "prompt" in x["in"])
        writes = iter([x for i, x in enumerate(hook) if i != prompt])
        steps_ = [{"kind": "hook", "what": "request", "was": hook[prompt]["out"]}]
        for s in plan:
            steps_.append({"kind": "hook", "what": "write", "was": next(writes)["out"]} if s["kind"] == "write" else {**s, "what": {"shell": "command", "tool": "tool"}.get(s["kind"])})
        mine = []
        for i, s in enumerate(steps_):
            if s["what"] is None:
                continue
            now, then = spoken(s, new["steps"][i]), spoken(s, control["steps"][i])
            mine.append({"trial": name, "step": i, "what": s["what"], "new": same(s, s["was"], now), "control": same(s, s["was"], then), "new to control": same(s, then, now),
                         "decision": heard(s, s["was"])[1][0], "chances": [["".join(c) for c in CHANCE.findall(heard(s, x)[0])] for x in (s["was"], now)], "text": [heard(s, x)[0] for x in (s["was"], then, now)]})
        calls += mine
        h = tasks[r["task"]]["helper"]
        key = (h["file"], last(h["function"]))
        listed = [any((f, last(n)) == key for f, _, n in heard(steps_[0], x)[1][1]) for x in (steps_[0]["was"], new["steps"][0]["out"], control["steps"][0]["out"])]
        rows.append({"trial": name, "model": r["model"], "ok": bool(r["reused"]) or read.get(f"{r['model']}|{r['task']}|{r['arm']}|{r['rep']}") == "equivalent", "listed": listed,
                     "patch": [new["patch as kept"], control["patch as kept"]], "calls": mine, "around": [new["hello"] == control["hello"], new["tools"] == control["tools"]]})
    alike = ("same text", "other words")
    report = {"trials": len(rows), "calls": len(calls), "calls by kind": dict(Counter(c["what"] for c in calls)),
              "control": dict(Counter(c["control"] for c in calls)), "published": dict(Counter(c["new"] for c in calls)),
              "published, where the control is right": dict(Counter(c["new"] for c in calls if c["control"] in alike)),
              "published, by kind": {k: dict(Counter(c["new"] for c in calls if c["what"] == k)) for k in ("request", "write", "command", "tool")},
              "repository at the end as kept": sum(r["patch"][0] for r in rows), "tools described alike": sum(r["around"][1] for r in rows), "instructions alike": sum(r["around"][0] for r in rows),
              "list holds the function": {"recorded": sum(r["listed"][0] for r in rows), "published": sum(r["listed"][1] for r in rows), "control": sum(r["listed"][2] for r in rows)}}
    libraries = (*alike, "other library functions")
    report["same but other words"] = dict(Counter("another chance or likeness" if c["chances"][0] != c["chances"][1] else "the rest" for c in calls if c["new"] == "other words"))
    for label, fine, who in (("same answers, published", alike, "new"), ("same text, published", ("same text",), "new"), ("same answers, control", alike, "control"),
                             ("same answers but for library functions, published", libraries, "new"),
                             ("same answers as the replay of the control, published", alike, "new to control"),
                             ("the last two together", libraries, "new to control")):
        keep = [r for r in rows if all(c[who] in fine for c in r["calls"])]
        sure = sum(r["ok"] for r in keep)
        report[label] = {"trials": len(keep), "of which reused": sure, "others": len(rows) - len(keep), "others, reused in the trial": sum(r["ok"] for r in rows) - sure,
                                                                              "lowest": sure, "highest": sure + len(rows) - len(keep)}
    print(json.dumps(report, indent=1))
    if a.out:
        a.out.write_text(json.dumps({"report": report, "rows": rows}))


def trials(a):
    for d, tag in zip(a.dirs, a.tag):
        for r in map(json.loads, (d / "trials.jsonl").read_text().splitlines()):
            if r["arm"] != "installed":
                continue
            name = f"{tag}-{r['task']}-installed-{r['rep']}"
            kept = d / "transcripts" / name
            hook = [json.loads(x) for x in Path(f"{kept}.hook.jsonl").read_text().splitlines()]
            with gzip.open(f"{kept}.jsonl.gz", "rt") as f:
                yield name, r, hook, list(steps([json.loads(x) for x in f if x.startswith("{")])), Path(f"{kept}.patch").read_text()


def replay(a):
    import run as live
    conf = {**json.loads(a.config.read_text()), "sci": str(a.sci)}
    envs = json.loads(Path(conf["envs"]).read_text())
    tasks = {t["id"]: t for t in map(json.loads, a.tasks.read_text().splitlines())}
    a.out.mkdir(parents=True, exist_ok=True)
    for name, r, hook, plan, patch in trials(a):
        if (a.out / f"{name}.json").exists() or a.only and not any(o in name for o in a.only):
            continue
        task = tasks[r["task"]]
        where = Path(tempfile.mkdtemp(prefix="again-", dir=conf["scratch"]))
        try:
            live.lay(task, "installed", conf, where, None, None)
            shutil.copy(__file__, where / "tools" / "again.py")
            (where / "home/plan.json").write_text(json.dumps({"prompt": next(x["in"] for x in hook if "prompt" in x["in"]), "steps": plan}))
            env = envs.get(task["repo"])
            done = subprocess.run([str(HERE / "sandbox.sh"), str(where / "root"), str(where / "repo"), str(where / "home"), env["env"] if env else "-", str(where / "tools"), "-",
                                   "env", *(env["set"] if env else []), f"PATH=/tools/bin:{'/env/bin:' if env else ''}/usr/bin:/bin:/usr/sbin", "/usr/bin/python3", "/tools/again.py", "inside", "/home/agent/plan.json"],
                                  capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=1800)
            if not (where / "home/said.json").exists():
                print("FAILED", name, done.stderr[-600:], flush=True)
                continue
            said = json.loads((where / "home/said.json").read_text())
            git = ["git", "-C", str(where / "repo")]
            subprocess.run([*git, "add", "-A"], check=True)
            said["patch as kept"] = subprocess.run([*git, "diff", "--cached", "HEAD"], capture_output=True, text=True, errors="replace").stdout == patch
            said["ms"] = [json.loads(x)["ms"] for x in (where / "home/hook.jsonl").read_text().splitlines()]
            (a.out / f"{name}.json").write_text(json.dumps(said))
            print(name, len(said["steps"]), "patch", said["patch as kept"], flush=True)
        finally:
            shutil.rmtree(where, ignore_errors=True)


if __name__ == "__main__":
    if sys.argv[1] == "inside":
        inside(sys.argv[2])
        sys.exit()
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("what", choices=["run", "compare"])
    p.add_argument("dirs", type=Path, nargs="+")
    p.add_argument("--tag", nargs="+", required=True)
    p.add_argument("--tasks", type=Path, required=True)
    p.add_argument("--config", type=Path)
    p.add_argument("--sci", type=Path)
    p.add_argument("--only", nargs="+")
    p.add_argument("--new", type=Path)
    p.add_argument("--control", type=Path)
    p.add_argument("--read", type=Path)
    p.add_argument("--out", type=Path)
    a = p.parse_args()
    replay(a) if a.what == "run" else compare(a)
