"""A small made-up history, and a stand-in for sci that always says the same thing."""
import csv
import json
import pickle
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import batches  # noqa: E402
import blind  # noqa: E402
from past import replay, twins  # noqa: E402
from past.replay import said  # noqa: E402
from past.source import Reader, close  # noqa: E402

SUM = """export function {name}({a}) {{
  let {t} = 0;
  for (const {x} of {a}) {{
    if ({x}.kept) {{
      {t} += {x}.price * {x}.count;
    }}
  }}
  return Math.round({t} * 100) / 100;
}}
"""
FIRST = SUM.format(name="total", a="rows", t="sum", x="row")
AGAIN = SUM.format(name="basketPrice", a="items", t="out", x="item")
SAVE = """export async function {name}(store, value) {{
  const key = `entry:${{value.id}}`;
  const text = JSON.stringify(value);
  await store.put(key, text);
  return key;
}}
"""
SCI = """#!/usr/bin/env python3
import json, sys
if sys.argv[1] == "check":
    found = {"path": "b.js", "name": "basketPrice", "lines": [1, 9], "new": True, "fix": "", "repeats": {"path": "a.js", "name": "total", "lines": [1, 9], "chance": 0.9}}
    there = "basketPrice" in open("b.js").read() if __import__("os").path.exists("b.js") else False
    print(json.dumps({"alerts": [found] if there else [], "tests": [], "checked": {"files": 1, "functions": 1}}))
elif sys.argv[1] == "duplicates":
    print(json.dumps({"total": 3, "saved": 12, "families": []}))
elif sys.argv[1] == "slow":
    print(json.dumps({"found": []}))
"""


def read(source, path="x.js"):
    return {f.full: f for f in Reader().read(path, source.encode())[0]}


class SourceTest(unittest.TestCase):
    def test_only_names_bound_inside_may_differ(self):
        one, two = read(FIRST)["total"], read(AGAIN)["basketPrice"]
        self.assertEqual(one.body.same, two.body.same)
        self.assertEqual(close(one.body, two.body), 1)
        for changed in (AGAIN.replace(".price", ".cost"), AGAIN.replace("Math.round", "Math.floor"), AGAIN.replace("100)", "10)")):
            self.assertNotEqual(one.body.same, read(changed)["basketPrice"].body.same)

    def test_functions_of_each_language(self):
        cases = {"a.py": ("class A:\n    def f(self, x):\n        y = x + 1\n        return y\n", "A.f"), "a.java": ("class A { int f(int x) { int y = x + 1; return y; } }", "A.f"),
                 "a.kt": ("class A { fun f(x: Int): Int { val y = x + 1; return y } }", "A.f"), "a.swift": ("class A { func f(_ x: Int) -> Int { let y = x + 1; return y } }", "A.f"),
                 "a.go": ("package a\nfunc f(x int) int { y := x + 1; return y }", "f"), "a.rs": ("impl A { fn f(x: i32) -> i32 { let y = x + 1; y } }", "A.f"),
                 "a.rb": ("class A\n def f(x)\n  y = x + 1\n  y\n end\nend", "A.f"), "a.php": ("<?php class A { function f($x) { $y = $x + 1; return $y; } }", "A.f"),
                 "a.c": ("static int *f(int x) { int y = x + 1; return y; }", "f"), "a.cpp": ("int f(int x) { int y = x + 1; return y; }", "f"),
                 "a.cs": ("class A { int F(int x) { var y = x + 1; return y; } }", "A.F"), "a.ts": ("const f = (x: number) => { const y = x + 1; return y }", "f"),
                 "a.tsx": ("const F = memo(({x}: P) => { const y = x + 1; return <b>{y}</b> })", "F")}
        for path, (text, name) in cases.items():
            found = read(text, path)
            self.assertEqual(list(found), [name], path)
            renamed = read(text.replace("y", "zz"), path)
            self.assertEqual(found[name].body.same, renamed[name].body.same, path)


class HookTest(unittest.TestCase):
    def test_refusals_and_notes_are_read(self):
        reason = ("Write not applied, once: this project already has a part of this code.\n\nYou are writing `b`. This project already has:\n"
                  "\nsrc/a.js:3 `a` (81 % likely to be worth calling or sharing)\n```\nx\n```\n\nsrc/c.js:9 `c` (close to what you write)\n```\ny(\n)\n```\n\nIf one of these")
        self.assertEqual(said(json.dumps({"hookSpecificOutput": {"permissionDecisionReason": reason}})),
                         {"refused": [{"name": "b", "shown": [["src/a.js", 3, "a", "81 % likely to be worth calling or sharing", "x"], ["src/c.js", 9, "c", "close to what you write", "y(\n)"]]}]})
        reason = "Write not applied, once: this project already has this code. Call it:\n- instead of `b`: src/a.js:3 `a`: function a(x)\nIf it is being moved"
        self.assertEqual(said(json.dumps({"hookSpecificOutput": {"permissionDecisionReason": reason}})),
                         {"refused": [{"name": "b", "shown": [["src/a.js", 3, "a", "", "function a(x)"]]}]})
        note = "sci: `b` may repeat a part of these functions of the project. If one fits, call it instead.\n- a.js:3 `a`: function a(x) (close to it)\n- c.js:9 `c`: c(y)"
        self.assertEqual(said(json.dumps({"hookSpecificOutput": {"additionalContext": note}})),
                         {"noted": [{"name": "b", "shown": [["a.js", 3, "a", "close to it"], ["c.js", 9, "c", ""]]}]})
        self.assertEqual(said(""), {})

    def test_the_answers_do_not_depend_on_the_time_left(self):
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(replay, "CUT", 0.3):
            out = Path(tmp)
            mark = out / "work/.git/sci-v4/all/finishing"
            mark.parent.mkdir(parents=True)
            (out / "sci").write_text(f"""#!/bin/sh
echo $1 >> {out}/calls
[ $1 = index ] && exit
if [ $(grep -c hook {out}/calls) = 1 ]; then sleep 0.4; exit; fi
touch {mark}; echo said""")
            (out / "sci").chmod(0o755)
            ours = replay.Replay(None, out / "sci", out)
            ours.stale = True
            self.assertEqual(ours.hook({})[::2], ("said\n", {}))
            self.assertEqual((out / "calls").read_text().split(), ["index", "hook", "hook"])
            (out / "calls").unlink()
            theirs = replay.Replay(None, out / "sci", out, as_installed=True)
            self.assertEqual([theirs.hook({})[2] for _ in range(2)], [{"cut": True}, {"late": True}])


class HistoryTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.repo = self.root / "repo"
        self.repo.mkdir()
        self.git("init", "-q", "-b", "main")

    def git(self, *args):
        subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid", *args], cwd=self.repo, check=True, capture_output=True)

    def commit(self, subject, **files):
        for name, text in files.items():
            path = self.repo / name.replace("__", "/").replace("_js", ".js")
            path.parent.mkdir(exist_ok=True)
            path.write_text(text) if text is not None else path.unlink()
        self.git("add", "-A")
        self.git("commit", "-qm", subject)

    def replay(self, *more):
        sci = self.root / "sci"
        sci.write_text(SCI)
        sci.chmod(0o755)
        subprocess.run([sys.executable, str(HERE / "history.py"), str(self.repo), "--sci", str(sci), "--out", str(self.root / "out"), "--every", "2", "--skip", "journal", *more],
                       check=True, capture_output=True)
        return next(p for p in (self.root / "out").iterdir() if p.is_dir() and p.name.endswith("-quick1") == bool(more))

    def rows(self, out, name):
        return [json.loads(x) for x in (out / name).read_text().splitlines()]

    def test_a_copy_later_replaced_by_a_call(self):
        self.commit("start", a_js=FIRST, journal__secret_js="export function secret(a, b) { return a + b }")
        self.commit("again", b_js=AGAIN + "export const show = (rows) => `${basketPrice(rows)} in all, for ${rows.length} rows of this basket today`;\n")
        self.commit("move", a_js=None, lib_js=FIRST)
        self.commit("share", b_js="import { total } from './lib.js';\nexport const show = (rows) => `${total(rows)} in all, for ${rows.length} rows of this basket today`;\n")
        out = self.replay()
        copy, = self.rows(out, "truth/copies.jsonl")
        self.assertEqual((copy["at"], copy["new"]["name"], copy["existing"]["path"], copy["said"]), (1, "basketPrice", "a.js", {"check": "right"}))
        repair, = self.rows(out, "truth/repairs.jsonl")
        self.assertEqual((repair["at"], repair["repair"]["at"], repair["repair"]["kept"]["path"], repair["repair"]["how"]), (1, 3, "lib.js", "its users call the other"))
        removed, = self.rows(out, "share/removed.jsonl")  # the move is not a removal
        self.assertEqual((removed["function"]["name"], removed["replaced_by"]["name"], removed["came_back"]), ("basketPrice", "total", None))
        pair, = self.rows(out, "jury/repairs.jsonl")
        self.assertIn("basketPrice", pair["a"]["code"])
        self.assertNotIn("chance", (out / "jury/announced.jsonl").read_text())
        with (out / "curve.csv").open() as f:
            points = list(csv.DictReader(f))
        self.assertEqual([(p["commits"], p["copies_same_code"], p["sci_duplicates"]) for p in points], [("2", "1", "3"), ("4", "0", "3")])
        self.assertFalse((out / "work/journal").exists())

    def test_a_correction_its_sibling_waits_for(self):
        self.commit("start", a_js=SAVE.format(name="saveMeal"), b_js=SAVE.format(name="saveSleep"))
        fixed = lambda name: SAVE.format(name=name).replace("await store.put(key, text);", "await store.put(key, text, { retry: true });")
        self.commit("fix: retry", a_js=fixed("saveMeal"))
        self.commit("other", c_js="export function other(a, b) { return a.first + b.second }")
        self.commit("fix: retry here too", b_js=fixed("saveSleep"))
        out = self.replay()
        row, = self.rows(out, "share/corrections.jsonl")
        self.assertEqual((row["at"], row["changed"]["name"], row["sibling"]["name"], row["outcome"], row["then"]["at"]), (1, "saveMeal", "saveSleep", "corrected later", 3))
        pair, = self.rows(out, "share/pairs.jsonl")
        self.assertEqual((pair["together"], pair["a_alone"], pair["b_alone"], [c["then_the_other"]["at"] for c in pair["caught_up"]]), (0, 1, 1, [3]))

    def test_a_quick_replay_asks_about_the_same_copies(self):
        self.commit("start", a_js=FIRST)
        for i in range(4):
            self.commit("more", **{f"c{i}_js": f"export function other{i}(a, b) {{ return a.first{i} + b.second }}"})
        self.commit("again", b_js=AGAIN)
        out = self.replay("--quick", "1")
        copy, = self.rows(out, "truth/copies.jsonl")
        self.assertEqual(copy["said"], {"check": "right"})
        self.assertLessEqual(sum(not r.get("unasked") for r in self.rows(out, "raw.jsonl")), 2)

    def test_a_file_copied_whole_is_told_apart(self):
        self.commit("start", a_js=FIRST)
        self.commit("mirror", plugin__a_js=FIRST)
        copy, = self.rows(self.replay(), "truth/copies.jsonl")
        self.assertTrue(copy["with_its_file"])

    def test_names_say_which_files_are_twins(self):
        for a, b, kind in (("src/os_thread.c", "src/os_thread_win32.c", "system"), ("native/launcher-macos.cc", "native/launcher-win.cc", "system"), ("src/linux.rs", "src/macos.rs", "system"),
                           ("message-queue.ts", "MessageQueue.mjs", "built"), ("scripts/guard.py", "plugin/scripts/guard.py", "copy"), ("app/prices_win32.py", "plugin/prices.py", "copy"),
                           ("python/updater.go", "java/python_updater.go", None), ("a/one.go", "a/two.go", None), ("a/one.go", "a/one.py", None)):
            self.assertEqual((twins.named(a, b), twins.named(b, a)), (kind, kind), (a, b))

    def test_an_edit_of_one_twin_is_followed(self):
        fixed = FIRST.replace("return ", "return 1 + ", 1)
        self.commit("start", a_js=FIRST, plugin__a_js=FIRST)
        self.commit("one side", a_js=fixed)
        self.commit("other", c_js="export function other(a, b) { return a.first + b.second }")
        self.commit("the other side", plugin__a_js=fixed)
        out = self.replay()
        with (out.parent / "past.pickle").open("rb") as f:
            pickle.load(f)
            rows, pairs = twins.edits(pickle.load(f))
        self.assertEqual(([(r["at"], r["outcome"], r["then"]) for r in rows], dict(pairs)), ([(1, "done later on the other side", 3)], {"copy": 1}))

    def test_batches_hide_the_key_and_read_the_answers(self):
        self.commit("start", a_js=FIRST)
        self.commit("again", b_js=AGAIN)
        out, judge = self.replay(), self.root / "judge"
        ask = lambda what: subprocess.run([sys.executable, str(HERE / "batches.py"), what, str(out), "--to", str(judge)], check=True, capture_output=True, text=True).stdout
        self.assertIn("r1-pairs-01.txt 1 pairs", ask("make"))
        self.assertEqual(ask("make"), "")  # nothing is asked twice
        text = (judge / "r1-pairs-01.txt").read_text()
        self.assertNotIn("announced", text)
        key = re.search(r"=== Pair (\w+)", text)[1]
        (judge / "answers/r1-pairs-01-one.txt").write_text(f"{key}: reuse\n")
        (judge / "answers/r1-pairs-01-two.txt").write_text(f"{key}: apart\n")
        self.assertIn("announced    pairs 1, read by all 1, every judge 0, at least one 1, one 1, two 0", ask("score"))

    def test_a_function_told_of_itself_is_no_pair(self):
        self.commit("start", a_js=FIRST)
        self.commit("again", b_js=AGAIN)
        out = self.replay()
        file = out / "jury/copies.jsonl"
        pair, = self.rows(out, "jury/copies.jsonl")
        self.assertEqual(len(batches.pairs(out)), 1)
        file.write_text(json.dumps({**pair, "a": pair["b"]}) + "\n")
        kept = {source for _, sources in batches.pairs(out).values() for source in sources}
        self.assertNotIn("copies", kept)

    def test_a_blind_draw_counts_what_it_did_not_draw(self):
        near = {"told": 0.1, "part": None, "calls": False, "twin": False, "quiet": False}
        self.assertEqual([blind.group({**near, "today": t, "new": n}) for t, n in ((1, 1), (0, 1), (1, 0), (0, 0))], ["both", "added", "dropped", None])
        self.assertEqual(blind.group({**near, "today": 0, "new": 0, "part": 12}), "close")
        right = lambda answers: all(x == "reuse" for x in answers)
        # Two of four right among what both tell, one added pair right that stands for three, and one silent that stands for two.
        cases = [("both", 1, ["reuse"] * 2)] * 2 + [("both", 1, ["reuse", "leave"])] * 2 + [("added", 3, ["reuse"] * 2), ("close", 2, ["reuse"] * 2)]
        found = blind.figures(cases, right)
        self.assertEqual((found["before"], found["new"], found["added"]), ((0.5, 2 / 7), (5 / 7, 5 / 7), (1.0, 3 / 7)))

    def test_an_interrupted_replay_goes_on(self):
        self.commit("start", a_js=FIRST)
        self.commit("again", b_js=AGAIN)
        out = self.replay()
        before = (out / "raw.jsonl").read_text()
        (out / "raw.jsonl").write_text(before.splitlines(keepends=True)[0] + '{"at": 1, "comm')
        self.replay()
        mine = [{k: v for k, v in r.items() if k != "seconds"} for r in self.rows(out, "raw.jsonl")]
        self.assertEqual(mine, [{k: v for k, v in json.loads(x).items() if k != "seconds"} for x in before.splitlines()])


if __name__ == "__main__":
    unittest.main()
