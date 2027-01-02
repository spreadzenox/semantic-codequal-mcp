"""What an agent spent on a run, read in the log its own client keeps. Nothing here starts an agent.

Every reader gives {model, began, ended, times (seconds), input, cached, output, reasoning, calls: [(tool, what)], text}, `input` with the
cached part in it, or None when the client left nothing for that folder.
"""
import json
import re
import sqlite3
from datetime import datetime
from pathlib import Path


def lines(path):
    for x in Path(path).read_text(errors="replace").splitlines():
        if x.startswith("{"):
            try:
                yield json.loads(x)
            except ValueError:
                pass  # the last line of a client that was cut


def when(text):
    return datetime.fromisoformat(text.replace("Z", "+00:00")).timestamp()


def total(rows, times, calls, model, text):
    if not times:
        return None
    spent = {k: sum(r.get(k) or 0 for r in rows) for k in ("input", "cached", "output", "reasoning")}
    return {"model": model, "began": min(times), "ended": max(times), "times": times, **spent, "calls": calls, "text": text}


def claude(folder, home, log=None):
    slug = re.sub(r"[^A-Za-z0-9]", "-", str(folder))
    at = home / ".claude/projects" / slug
    files = [log] if log else sorted(at.rglob("*.jsonl"))  # the main session and those of its helpers
    use, tools, times, model, text = {}, {}, [], None, []
    for f in files:
        for r in lines(f):
            if r.get("type") not in ("user", "assistant"):
                continue
            times.append(when(r["timestamp"]))
            m = r["message"]
            text.append(json.dumps(m.get("content"), ensure_ascii=False))
            if r["type"] == "assistant" and m.get("usage"):
                u = m["usage"]  # one message is written once for each of its blocks: the last count is the whole
                cached = u.get("cache_read_input_tokens") or 0
                use[m["id"]] = {"input": (u.get("input_tokens") or 0) + (u.get("cache_creation_input_tokens") or 0) + cached, "cached": cached, "output": u.get("output_tokens"),
                                "reasoning": (u.get("output_tokens_details") or {}).get("thinking_tokens")}
                model = m.get("model") or model
                for b in m["content"]:
                    if b.get("type") == "tool_use":
                        tools[b["id"]] = (b["name"], json.dumps(b.get("input"), ensure_ascii=False)[:400])
    return total(use.values(), times, list(tools.values()), model, "\n".join(text))


def codex(folder, home, log=None):
    files = [log] if log else []
    if not log:
        for f in sorted((home / ".codex/sessions").rglob("rollout-*.jsonl")):
            head = next(lines(f), {})
            if (head.get("payload") or {}).get("cwd") == str(folder):
                files.append(f)
    rows, tools, times, model, text = [], [], [], None, []
    for f in files:
        last = {}
        for r in lines(f):
            p = r.get("payload") or {}
            times.append(when(r["timestamp"]))
            if r.get("type") == "turn_context":
                model = p.get("model") or model
            elif p.get("type") == "token_count" and p.get("info"):
                last = p["info"]["total_token_usage"]
            elif r.get("type") == "response_item":
                text.append(json.dumps(p, ensure_ascii=False))
                if p.get("type", "").endswith("_call"):
                    tools.append((p.get("name") or p["type"], str(p.get("arguments") or p.get("input") or p.get("action"))[:400]))
        rows.append({"input": last.get("input_tokens"), "cached": last.get("cached_input_tokens"), "output": last.get("output_tokens"), "reasoning": last.get("reasoning_output_tokens")})
    return total(rows, times, tools, model, "\n".join(text))


def opencode(folder, home, log=None):
    db = Path(log or home / ".local/share/opencode/opencode.db")
    if not db.exists():
        return None
    base = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    ids = [i for i, in base.execute("select id from session where directory = ?", (str(folder),))]
    rows, tools, times, model, text = [], [], [], None, []
    for s in ids:
        for data, in base.execute("select data from message where session_id = ? order by time_created", (s,)):
            m = json.loads(data)
            times += [t / 1000 for t in (m.get("time") or {}).values() if t]
            if m.get("role") == "assistant" and m.get("tokens"):
                t = m["tokens"]
                read = (t.get("cache") or {}).get("read") or 0
                rows.append({"input": (t.get("input") or 0) + ((t.get("cache") or {}).get("write") or 0) + read, "cached": read, "output": (t.get("output") or 0) + (t.get("reasoning") or 0), "reasoning": t.get("reasoning")})
                model = m.get("modelID") or model
        for data, in base.execute("select data from part where session_id = ? order by time_created", (s,)):
            q = json.loads(data)
            text.append(data)
            if q.get("type") == "tool":
                tools.append((q["tool"], json.dumps((q.get("state") or {}).get("input"), ensure_ascii=False)[:400]))
    return total(rows, times, tools, model, "\n".join(text))


def antigravity(folder, home, log=None):
    """Only from `agy -p … --output-format stream-json > log`: the conversation it keeps itself is not in a documented form."""
    if not log:
        return None
    use, tools, times, model, text = {}, {}, [], None, []
    for n, r in enumerate(lines(log)):
        text.append(json.dumps(r, ensure_ascii=False))
        stack = [r]
        while stack:
            x = stack.pop()
            if isinstance(x, list):
                stack.extend(x)
            elif isinstance(x, dict):
                stack.extend(x.values())
                model = x.get("model") if isinstance(x.get("model"), str) else model
                if isinstance(x.get("timestamp"), str):
                    times.append(when(x["timestamp"]))
                if x.get("type") == "tool_use":
                    tools[x.get("id") or x.get("tool_id") or len(tools)] = (x.get("name") or x.get("tool_name"), json.dumps(x.get("input") or x.get("parameters"), ensure_ascii=False)[:400])
        whole = r.get("usage") or r.get("stats")
        if whole and r.get("type") == "result":  # the count of the whole run
            use = {"all": {"input": whole.get("input_tokens"), "cached": whole.get("cached") or whole.get("cache_read_input_tokens"), "output": whole.get("output_tokens"), "reasoning": whole.get("reasoning_tokens")}}
            if whole.get("duration_ms") and times:
                times.append(min(times) + whole["duration_ms"] / 1000)
    return total(use.values(), times, list(tools.values()), model, "\n".join(text))


READERS = {"claude": claude, "codex": codex, "opencode": opencode, "antigravity": antigravity}
