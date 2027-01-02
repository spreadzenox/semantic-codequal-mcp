"""What sci says at each commit: the hook before each file is written, `sci check` once all are, and every so many
commits what the whole repository repeats and does slowly.

One folder goes from commit to commit, in a small repository of its own that holds the source files only, so that
the index of sci is reused. An interrupted run goes on from the last commit written down.

The hook gives up on files changed since its last reading after 500 ms, and on everything after 8 s: on a busy machine it
would say less. So the index is brought up to date before each call, and a call cut is made again. `as_installed` leaves
the hook as a user has it, and notes the calls that did not have the time.
"""
import json
import os
import re
import resource
import shutil
import subprocess
import time
from pathlib import Path

from .repo import is_test

REFUSED = re.compile(r"^You are writing `(.+?)`\. This project already has:$", re.M)
SHOWN = re.compile(r"^(\S[^\n]*?):(\d+) `([^`\n]+)` \(([^\n]*)\)\n```\n(.*?)\n```$", re.M | re.S)
# Since the refusal is one line for each function.
CALL = re.compile(r"^- instead of `(.+?)`: (\S[^\n]*?):(\d+) `([^`\n]+)`: (.*)$", re.M)
NOTED = re.compile(r"^sci: `(.+?)` may repeat a part of these functions", re.M)
LISTED = re.compile(r"^- (\S[^\n]*?):(\d+) `([^`\n]+)`: (.*)$", re.M)
PATIENCE = 600
CUT = 7.9  # seconds: the hook ends at 8, saying nothing


def parts(text, head):
    """`(name, what follows it)` for each function written that the message is about."""
    found = list(head.finditer(text))
    return [(m[1], text[m.end():n.start() if n else None]) for m, n in zip(found, [*found[1:], None])]


def said(answer):
    """The answer of the hook: what it refused, what it only noted."""
    if not answer.strip():
        return {}
    out = json.loads(answer)["hookSpecificOutput"]
    refused = [{"name": name, "shown": [[p, int(line), other, why, text] for p, line, other, why, text in SHOWN.findall(rest)]}
               for name, rest in parts(out.get("permissionDecisionReason", ""), REFUSED)]
    refused += [{"name": name, "shown": [[p, int(line), other, "", text]]} for name, p, line, other, text in CALL.findall(out.get("permissionDecisionReason", ""))]
    noted = []
    for name, rest in parts(out.get("additionalContext", ""), NOTED):
        rest = rest.split("\nsci: a library", 1)[0]
        noted.append({"name": name, "shown": [[p, int(line), other, why.rsplit("(", 1)[-1].rstrip(")") if why.endswith(("(close to it)", "(nearly the same name)")) else ""]
                                              for p, line, other, why in LISTED.findall(rest)]})
    return {k: v for k, v in (("refused", refused), ("noted", noted), ("library", "sci: a library" in out.get("additionalContext", ""))) if v}


def listed(answer):
    """The functions of the project named when a request arrives: `[[path, line, name]]`."""
    if not (answer or "").strip():
        return []
    text = json.loads(answer)["hookSpecificOutput"].get("additionalContext", "")
    return [[p, int(line), name] for p, line, name, _ in LISTED.findall(text.split("sci: in the libraries", 1)[0])]


def short(alert):
    """An alert without the text of its correction."""
    out = {k: alert[k] for k in ("path", "name", "lines", "new", "repeats", "also") if k in alert}
    out["corrected"] = "correction" in alert
    return out


class Replay:
    def __init__(self, repo, sci, out, as_installed=False):
        self.repo, self.sci, self.out = repo, str(Path(sci).resolve()), Path(out).resolve()
        self.as_installed = as_installed
        self.work = self.out / "work"
        self.env = {"PATH": os.environ["PATH"], "LC_ALL": "C.UTF-8", "HOME": str(self.out / "home"), "XDG_CACHE_HOME": str(self.out / "home/cache"),
                    "GIT_CONFIG_NOSYSTEM": "1", "GIT_AUTHOR_NAME": "replay", "GIT_AUTHOR_EMAIL": "replay@example.invalid",
                    "GIT_COMMITTER_NAME": "replay", "GIT_COMMITTER_EMAIL": "replay@example.invalid"}

    def git(self, *args):
        subprocess.run(["git", "-c", "core.autocrlf=false", "-c", "gc.auto=0", *args], cwd=self.work, env=self.env, check=True, stdout=subprocess.DEVNULL)

    def ask(self, *args, given=None):
        """`(answer or None, seconds)`."""
        start = time.monotonic()
        try:
            run = subprocess.run([self.sci, *args], cwd=self.work, env=self.env, input=given, capture_output=True, timeout=PATIENCE)
            answer = run.stdout.decode("utf-8", "replace") if run.returncode in (0, 1) else None
        except subprocess.TimeoutExpired:
            answer = None
        return answer, round(time.monotonic() - start, 2)

    def json(self, *args):
        answer, seconds = self.ask(*args, "--json")
        try:
            return json.loads(answer), seconds
        except (TypeError, ValueError):
            return None, seconds

    def hook(self, call):
        """What the hook answers, whatever else the machine does: `(answer or None, seconds, what went wrong)`."""
        given = json.dumps(call).encode()
        if self.as_installed:
            for mark in self.work.glob(".git/sci-*/*/finishing"):
                mark.unlink(missing_ok=True)
            answer, seconds = self.ask("hook", "--repo", str(self.work), given=given)
            late = any(self.work.glob(".git/sci-*/*/finishing"))  # written when files were left for later
            return answer, seconds, {"cut": True} if not answer and seconds >= CUT else {"late": True} if late else {}
        if self.stale:
            self.ask("index")
            self.stale = False
        for _ in range(3):
            answer, seconds = self.ask("hook", "--repo", str(self.work), given=given)
            if answer or seconds < CUT:
                return answer, seconds, {}
        return None, seconds, {"cut": True}

    def write(self, path, blob):
        self.stale = True
        file = self.work / path
        if blob is None:
            file.unlink(missing_ok=True)
            return
        for parent in reversed(file.relative_to(self.work).parents):  # a file may have become a folder
            if (self.work / parent).is_file():
                (self.work / parent).unlink()
        if file.is_dir():
            shutil.rmtree(file)
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(self.repo.blob(blob))

    def run(self, commits, where, every, log, asked=None):
        """`where[i]`: the files of commit `i` where a function is added or changed; the others are written unasked.

        `asked`: the only commits sci is asked about, when not all. Then the tests of a commit are put in place first, and nothing is asked of them.
        """
        raw = self.out / "raw.jsonl"
        done = 0
        if raw.exists():
            text = raw.read_bytes()
            text = text[:text.rfind(b"\n") + 1]  # a line cut by the interruption is done again
            raw.write_bytes(text)
            done = text.count(b"\n")
        if done >= len(commits):
            return
        shutil.rmtree(self.work, ignore_errors=True)
        self.work.mkdir(parents=True)
        (self.out / "home/cache").mkdir(parents=True, exist_ok=True)
        self.git("init", "-q")
        state = {}
        for *_, changed in commits[:done]:
            state.update(changed)
        for path, blob in state.items():
            if blob:
                self.write(path, blob)
        self.git("add", "-A")
        self.git("commit", "-q", "--allow-empty", "-m", "start")
        if done:
            self.ask("index")
        self.behind, self.stale = False, True
        with raw.open("a") as out:
            for at in range(done, len(commits)):
                snapshot = (at + 1) % every == 0 or at + 1 == len(commits)
                if asked is None or at in asked:
                    row = self.step(at, commits[at], where[at], snapshot, asked is not None)
                else:
                    for path, blob in commits[at][3]:
                        self.write(path, blob)
                        self.behind = True
                    row = {"at": at, "commit": commits[at][0], "hook": [], "check": None, "seconds": {}, "unasked": True}
                    if snapshot:
                        self.snapshot(row)
                out.write(json.dumps(row, ensure_ascii=False) + "\n")
                out.flush()
                if at % 50 == 0:
                    spent = resource.getrusage(resource.RUSAGE_CHILDREN)
                    log(f"replayed {at}/{len(commits)}, {spent.ru_utime + spent.ru_stime:.0f} s of processor")

    def catch_up(self):
        """After commits passed over: the folder as it is becomes the base, and the index knows it."""
        self.git("add", "-A")
        self.git("commit", "-q", "--allow-empty", "-m", "before")
        self.ask("index")
        self.behind = self.stale = False

    def step(self, at, commit, where, snapshot, code_only):
        name, _, _, changed = commit
        row = {"at": at, "commit": name, "hook": [], "check": None, "seconds": {"hook": 0, "check": 0}}
        if code_only:
            for path, blob in changed:
                if is_test(path):
                    self.write(path, blob)
                    self.behind = True
            changed = [c for c in changed if not is_test(c[0])]
            where = [p for p in where if not is_test(p)]
        if self.behind:
            self.catch_up()
        if where:
            # What the agent was asked is not in the history: its subject stands for it.
            answer, _, _ = self.hook({"session_id": name, "cwd": str(self.work), "prompt": commit[2]})
            row["asked"] = listed(answer)
        for path, blob in changed:
            if blob and path in where:
                text = self.repo.blob(blob).decode("utf-8", "replace")
                call = {"session_id": name, "cwd": str(self.work), "tool_name": "Write",
                        "tool_input": {"file_path": str(self.work / path), "content": text}}
                answer, seconds, wrong = self.hook(call)
                row["seconds"]["hook"] += seconds
                row["hook"].append({"path": path, **(said(answer) if answer is not None else {"failed": True}), **wrong})
            self.write(path, blob)
        if where:
            answer, row["seconds"]["check"] = self.json("check", "--base", "HEAD")
            self.stale = False  # it reads all that changed, however long that takes
            row["check"] = {"failed": True} if answer is None else {
                "alerts": [short(a) for a in answer["alerts"]], "tests": [short(a) for a in answer["tests"]], "small": answer.get("small", []), "copied": answer.get("copied", []),
                "checked": answer["checked"]}
        if changed:
            self.git("add", "-A")
            self.git("commit", "-q", "--allow-empty", "-m", name)
        if snapshot:
            self.snapshot(row)
        return row

    def snapshot(self, row):
        row["snapshot"] = {}
        for kind, args in (("duplicates", ["duplicates", "--limit", "1"]), ("duplicates_all", ["duplicates", "--limit", "1", "--all"]),
                           ("slow", ["slow"]), ("slow_all", ["slow", "--all"])):
            answer, seconds = self.json(*args)
            count = None if answer is None else {"found": answer["total"], "statements": answer["saved"]} if "total" in answer else {"found": len(answer["found"])}
            row["snapshot"][kind] = count
            row["seconds"][kind] = seconds
