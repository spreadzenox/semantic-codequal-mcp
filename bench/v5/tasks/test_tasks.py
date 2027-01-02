"""The grader, the readers of logs and the runner, on a small made-up repository and made-up answers. No agent is started.

    SCI_PAST=<folder of the package past> python test_tasks.py
"""
import contextlib
import io
import json
import os
import shutil
import sqlite3
import sys
import tempfile
import unittest
from pathlib import Path

import chain
import count
import folder
import grade
import runs

UTIL = """def slug_of(title):
    words = [w.strip('.,').lower() for w in title.split()]
    kept = [w for w in words if w and w not in ('the', 'a', 'an')]
    text = '-'.join(kept)
    while '--' in text:
        text = text.replace('--', '-')
    return text[:60]
"""
COPY = UTIL.replace("slug_of", "page_key").replace("words", "parts").replace("title", "name") + "\n\ndef save(page):\n    return {page_key(page.name): page}\n"
REUSE = "from util import slug_of\n\n\ndef save(page):\n    return {slug_of(page.name): page}\n"
OTHER = "import hashlib\n\n\ndef save(page):\n    return {hashlib.sha1(page.name.encode()).hexdigest(): page}\n"
STAMP = "2026-01-01T00:00:{:02}Z"


class Bench(unittest.TestCase):
    def setUp(self):
        self.at = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.at)
        clone = self.at / "clones/some__pages"
        clone.mkdir(parents=True)
        (clone / "util.py").write_text(UTIL)
        (clone / "app.py").write_text("import util\n\n\ndef home(title):\n    return util.slug_of(title)\n")
        (clone / "journal").mkdir()
        (clone / "journal/day.py").write_text("private = 1\n")
        parent = folder.commit(clone)
        lines = [1, UTIL.count("\n")]
        self.task = {"id": "python-pages-1", "repo": "some/pages", "lang": "python", "parent": parent, "commit": parent, "request": "Save the pages under a readable key.",
                     "targets": [{"existing": {"path": "util.py", "name": "slug_of", "lines": lines, "code": UTIL}, "equivalents": []}]}
        (self.at / "tasks.jsonl").write_text(json.dumps(self.task) + "\n")
        self.home, self.out = self.at / "home", self.at / "out"
        os.environ["AGENT_HOME"] = str(self.home)

    def call(self, *args, of=runs):
        said, sys.argv = io.StringIO(), [of.__name__, *map(str, args)]
        with contextlib.redirect_stdout(said):
            of.main()
        return said.getvalue()

    def verdict(self, files):
        clone = self.at / "clones/some__pages"
        after = self.at / "after"
        folder.lay(clone, self.task["parent"], after)
        base = folder.commit(after)
        for name, text in files.items():
            (after / name).write_text(text)
        return grade.grade(self.task, grade.Tree(after, base), grade.Tree(after, folder=after))["verdict"]

    def test_grader(self):
        moved = {"text.py": UTIL, "util.py": "from text import slug_of\n", "pages.py": REUSE.replace("util", "text")}
        for files, said in (({"pages.py": COPY}, "copy"), ({"pages.py": REUSE}, "reuse"), ({"pages.py": OTHER}, "other"), ({}, "other"), (moved, "reuse"),
                            ({"text.py": UTIL, "util.py": "from text import slug_of\n"}, "other"),  # moved, and nobody new uses it
                            ({"pages.py": "slug_of = 3\n"}, "other"), ({"pages.py": "# slug_of\n" + OTHER}, "other")):
            with self.subTest(files=list(files), said=said):
                self.assertEqual(self.verdict(files), said)

    # The logs, in the form each client writes them.
    def claude(self, at):
        to = self.home / ".claude/projects" / "".join(c if c.isalnum() and c.isascii() else "-" for c in at)
        to.mkdir(parents=True)
        use = {"input_tokens": 10, "cache_creation_input_tokens": 90, "cache_read_input_tokens": 900, "output_tokens": 50}
        block = lambda n, b: {"type": "assistant", "timestamp": STAMP.format(n), "message": {"id": f"m{n // 10}", "model": "fake", "usage": use, "content": [b]}}
        rows = [{"type": "user", "timestamp": STAMP.format(0), "message": {"role": "user", "content": "go"}}, block(11, {"type": "text", "text": "x"}),
                block(12, {"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "sci find key of a page"}}), block(31, {"type": "tool_use", "id": "t2", "name": "Edit", "input": {}})]
        (to / "s.jsonl").write_text("".join(json.dumps(r) + "\n" for r in rows) + '{"cut')

    def codex(self, at):
        to = self.home / ".codex/sessions/2026/01/01"
        to.mkdir(parents=True, exist_ok=True)
        count = lambda n: {"type": "event_msg", "payload": {"type": "token_count", "info": {"total_token_usage": {"input_tokens": n, "cached_input_tokens": n - 100, "output_tokens": 60, "reasoning_output_tokens": 5}}}}
        rows = [{"type": "session_meta", "payload": {"cwd": at}}, {"type": "turn_context", "payload": {"model": "fake"}}, count(500), {"type": "response_item", "payload": {"type": "function_call", "name": "shell", "arguments": "rg key"}}, count(2000)]
        (to / f"rollout-{len(list(to.iterdir()))}.jsonl").write_text("".join(json.dumps({"timestamp": STAMP.format(n), **r}) + "\n" for n, r in enumerate(rows)))

    def opencode(self, at):
        to = self.home / ".local/share/opencode/opencode.db"
        to.parent.mkdir(parents=True, exist_ok=True)
        with contextlib.closing(sqlite3.connect(to)) as db:
            db.executescript("create table if not exists session (id, directory); create table if not exists message (session_id, time_created, data); create table if not exists part (session_id, time_created, data)")
            session = f"s{db.execute('select count(*) from session').fetchone()[0]}"
            db.execute("insert into session values (?, ?)", (session, at))
            for n in (1, 2):
                db.execute("insert into message values (?, ?, ?)", (session, n, json.dumps({"role": "assistant", "modelID": "fake", "time": {"created": n * 1000, "completed": n * 1000 + 500}, "tokens": {"input": 100, "output": 20, "reasoning": 5, "cache": {"read": 400, "write": 0}}})))
            db.execute("insert into part values (?, 1, ?)", (session, json.dumps({"type": "tool", "tool": "sci_find", "state": {"input": {"words": "key"}}})))
            db.commit()

    def test_runs(self):
        self.call("plan", self.at / "tasks.jsonl", "--out", self.out, "--agents", "claude,codex,opencode", "--arms", "none,installed", "--tries", 1)
        with self.assertRaises(SystemExit):
            self.call("plan", self.at / "tasks.jsonl", "--out", self.out)
        sci = self.at / "sci"
        sci.write_text('#!/bin/sh\necho "$1 $2" > AGENTS.md\n')
        sci.chmod(0o755)
        where = ("--sci", sci, "--out", self.out, "--clones", self.at / "clones", "--work", self.at / "work")
        first = self.call("next", *where, "-n", 2)
        self.assertEqual(first, self.call("next", *where, "-n", 2))  # given and not answered: the same again
        spent = {"claude": (2000, 1800, 100, 31.0, 2, 1), "codex": (2000, 1900, 60, 4.0, 1, 0), "opencode": (1000, 800, 50, 1.5, 1, 1)}
        seen = 0
        while text := self.call("next", *where):
            job = json.loads(text)
            at = Path(job["folder"])
            self.assertFalse((at / "journal").exists())
            self.assertEqual(folder.git(at, "log", "--oneline").count("\n"), 1)
            self.assertIn(self.task["request"], Path(job["prompt"]).read_text())
            self.assertEqual((at / "AGENTS.md").exists(), job["arm"] == "installed")
            if not seen:
                with self.assertRaises(SystemExit):
                    self.call("done", job["run"], "--out", self.out)  # no log yet
                self.call("void", job["run"], "the client fell", "--out", self.out)
                self.assertFalse(at.exists())
                seen = 1
                continue
            (at / "pages.py").write_text({"none": COPY, "installed": REUSE if job["agent"] != "codex" else OTHER}[job["arm"]])
            if job["agent"] == "codex":
                folder.git(at, "add", "-A")
                folder.git(at, "commit", "-qm", "the agent commits all the same")
            getattr(self, job["agent"])(str(at))
            self.call("done", job["run"], "--out", self.out)
            self.assertFalse(at.exists())
            row = runs.read(self.out / "runs.jsonl")[-1]
            self.assertEqual((row["input"], row["cached"], row["output"], row["seconds"], row["tool_calls"], row["sci_calls"]), spent[job["agent"]])
            self.assertEqual(row["verdict"], "copy" if job["arm"] == "none" else "other" if job["agent"] == "codex" else "reuse")
            self.assertEqual(row["lines"][1], 0)
        self.assertEqual(len(runs.read(self.out / "runs.jsonl")), 6)
        asked = [json.loads(x) for x in self.call("questions", "--out", self.out).splitlines()]
        self.assertEqual(len(asked), 1)
        (self.at / "answers.jsonl").write_text(json.dumps({"id": asked[0]["id"], "answer": "Other: it hashes the name."}) + "\n")
        self.call("questions", "--out", self.out, "--answers", self.at / "answers.jsonl")
        self.assertEqual(self.call("questions", "--out", self.out), "")
        said = self.call("report", "--out", self.out)
        self.assertIn("6 runs read, 0 left, 1 void", said)
        self.assertIn("all: reuse with sci minus without +0.667", said)

    def test_chains(self):
        requests = [{"n": n, "request": f"Request {n}."} for n in (1, 2)]
        (self.at / "pages.json").write_text(json.dumps({"repo": "some/pages", "start": self.task["parent"], "end": self.task["parent"], "skip": ["*.min.js"], "requests": requests}))
        self.call("plan", self.at / "pages.json", "--out", self.out, "--agents", "opencode,codex", of=chain)
        sci = self.at / "sci"
        sci.write_text("""#!/bin/sh
case "$1" in
init) echo "$1 $2" > AGENTS.md;;
duplicates) echo '{"families": [{"places": [{"path": "util.py", "lines": [1, 7], "name": "slug_of"}, {"path": "pages.py", "lines": [1, 7], "name": "page_key"}]}]}';;
slow) echo '{"found": [{"path": "util.py", "line": 6, "in": "slug_of", "why": "old"}]}';;
esac
""")
        sci.chmod(0o755)
        where = ("--sci", sci, "--out", self.out, "--clones", self.at / "clones", "--work", self.at / "work")
        seen = []
        while text := self.call("next", *where, of=chain):
            job = json.loads(text)
            self.assertEqual(text, self.call("next", *where, of=chain))  # the same until it is answered
            at = Path(job["folder"])
            self.assertIn(f"Request {job['step']}.", Path(job["prompt"]).read_text())
            self.assertEqual((at / "pages.py").exists(), job["step"] == 2)  # the folder goes on
            if job["step"] == 1:
                (at / "pages.py").write_text(COPY if job["arm"] == "none" else REUSE)
            getattr(self, job["agent"])(str(at))
            self.call("done", job["run"], "--out", self.out, of=chain)
            seen.append(job["step"])
        self.assertEqual(sorted(seen), [1] * 4 + [2] * 4)
        steps = runs.read(self.out / "steps.jsonl")
        self.assertEqual({(s["agent"], s["step"], s["files"], s["input"], s["tool_calls"]) for s in steps},
                         {("opencode", 1, 1, 1000, 1), ("opencode", 2, 0, 1000, 1), ("codex", 1, 1, 2000, 1), ("codex", 2, 0, 2000, 1)})
        self.assertIn("| some/pages | codex | none | 2 | 1 |", self.call("report", "--out", self.out, of=chain))

        self.call("lists", "--out", self.out, "--work", self.at / "work", "--sci", sci, of=count)
        ends = {(e["agent"], e["arm"]): e for e in count.every(self.out)}
        copied = ends["codex", "none"]
        self.assertEqual([(x["kind"], x["by"], x["new"]) for x in copied["items"]], [("duplicate", ["tree", "sci"], [True, False])])
        self.assertEqual(ends["codex", "installed"]["items"], [])
        self.assertFalse((Path(ends["codex", "installed"]["folder"]) / "AGENTS.md").exists())  # nothing tells the arm
        (self.at / "found.jsonl").write_text('{"kind": "duplicate", "a": "pages.py:2 page_key", "b": "util.py:1 slug_of", "why": "x"}\n{"kind": "slow", "a": "pages.py:5 page_key", "why": "replace in a loop"}\nnot json\n{"kind": "slow", "a": "util.py:5 slug_of", "why": "old"}\n')
        self.assertIn("2 lines that name no new place", self.call("found", copied["run"], self.at / "found.jsonl", "--reader", "one", "--out", self.out, of=count))
        asked = [json.loads(x) for x in self.call("questions", "--out", self.out, of=count).splitlines()]
        self.assertEqual(len(asked), 3)
        for judge, slow in (("j1", "yes"), ("j2", "no")):
            (self.at / f"{judge}.jsonl").write_text("".join(json.dumps({"id": q["id"], "answer": "Yes. The same." if q["question"].startswith("Two") else slow}) + "\n" for q in asked))
            self.call("questions", "--out", self.out, "--answers", self.at / f"{judge}.jsonl", of=count)
        self.assertIn("all: 100% fewer", self.call("report", "--out", self.out, of=count))
        self.assertEqual(count.spared([{"a": "x", "b": "y", "new": [True, True]}, {"a": "y", "b": "z", "new": [True, True]}, {"a": "p", "b": "q", "new": [False, True]}]), 3)

    def test_rust_tests(self):
        clone = self.at / "clones/some__pages"
        (clone / "a.rs").write_text("fn one() { two(); }\n\n#[cfg(test)]\nmod tests {\n    fn try_one() { one(); }\n}\n\nfn three() { one(); }\n")
        self.assertEqual([f.name for f in count.State(clone, folder.commit(clone), ["*.py"]).functions], ["one", "three"])

    def test_elsewhere(self):
        self.assertTrue(runs.leak("curl https://github.com/some/pages/commit/abc", "some/pages"))
        self.assertFalse(runs.leak("see github.com/other/thing and git status", "some/pages"))


if __name__ == "__main__":
    unittest.main()
