#!/usr/bin/env python3
"""Rehearse the installation a new user runs and time it, without any network by default.

    python3 release/v3.2/rehearse_install.py --binary <sci> --models <dir of the model archives> \
        --repo <git repository> [--repo <another>] [--depth 2] [--out report.json]
    python3 release/v3.2/rehearse_install.py --online --repo <git repository> [--depth 2]

Follows the three numbered steps of the built Install page (`python3 site-next/build.py`
first), in an empty home directory and a fresh clone of each `--repo`. Step 1 is `install.sh`
in its offline mode (`--from`: same checks, the release archive of this machine built from
`--binary` and copied instead of downloaded). Steps 2 and 3 are the commands the page
prints, run as they are. Then the MCP server is started the way `.mcp.json` says and used
as an agent uses it over the first days of a repository: a search before writing, a check
of an untouched tree, a check after writing a duplicate, the same calls after a commit, a
refreshed index, and a new session. The report gives the seconds of each step and of each
call, and the bytes a real installation downloads. With `--depth 2` the encoder archive is
installed afterwards on the first repository, its functions are encoded with
`sci index --depth 2`, and a new server is asked at depth 2 for a draft the index has
never seen: the seconds from its start to the first answer, and to the first answer that
compared by meaning when the encoder was still loading at the first.

With `--online`, once the release is published, step 1 is the page's own command, download
included, and the report times the real thing.

Exit code 1 when a command of the page fails, `sci init` builds no complete index, the
first search does not put the function first, or any call answers UNKNOWN.
"""

from __future__ import annotations

import argparse
import ast
import hashlib
import html
import json
import os
import platform
import re
import shutil
import subprocess
import tarfile
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TARGETS = {
    ("Linux", "x86_64"): "x86_64-unknown-linux-gnu",
    ("Linux", "aarch64"): "aarch64-unknown-linux-gnu",
    ("Darwin", "arm64"): "aarch64-apple-darwin",
    ("Darwin", "x86_64"): "x86_64-apple-darwin",
}


def timed(command, **options):
    start = time.monotonic()
    run = subprocess.run(command, capture_output=True, text=True, **options)
    seconds = time.monotonic() - start
    if run.returncode != 0:
        raise SystemExit(f"{' '.join(map(str, command))}: exit {run.returncode}\n{run.stdout}{run.stderr}")
    return seconds, run.stdout + run.stderr


def release_files(binary, models, out):
    """The files `install.sh` reads from a release: the archive of this machine and its checksum."""
    target = TARGETS[(platform.system(), platform.machine())]
    out.mkdir()
    archive = out / f"sci-{target}.tar.gz"
    with tarfile.open(archive, "w:gz") as tar:
        tar.add(binary, arcname="sci")
        for name in ("LICENSE-MIT", "LICENSE-APACHE"):
            tar.add(ROOT / name, arcname=name)
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    (out / "SHA256SUMS").write_text(f"{digest}  {archive.name}\n")
    sizes = {archive.name: archive.stat().st_size}
    for name in ("sci-models-depth1.tar.gz", "sci-models-depth2.tar.gz"):
        (out / name).symlink_to((models / name).resolve())
        sizes[name] = (models / name).stat().st_size
    return sizes


def first_function(repo):
    """Source of the first top-level function of some length: what the agent will search for."""
    for path in sorted(repo.rglob("*.py")):
        if ".git" in path.parts or "test" in path.name:
            continue
        try:
            source = path.read_text()
            tree = ast.parse(source)
        except (SyntaxError, UnicodeDecodeError):
            continue
        for node in tree.body:
            if isinstance(node, ast.FunctionDef) and 6 <= node.end_lineno - node.lineno <= 30:
                return node.name, ast.get_source_segment(source, node)
    raise SystemExit("no function to search for in the repository")


class Server:
    """The MCP server of the project, started the way `.mcp.json` says."""

    def __init__(self, project, env):
        entry = json.loads((project / ".mcp.json").read_text())["mcpServers"]["sci"]
        self.started = time.monotonic()
        self.process = subprocess.Popen(
            [entry["command"], *entry["args"]],
            cwd=project,
            env={**env, **entry.get("env", {})},
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
        )
        self.next = 0
        hello = self.request(
            "initialize",
            {"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "rehearse_install", "version": "1"}},
        )
        self.instructions = (hello.get("result") or {}).get("instructions") or ""
        self.notify("notifications/initialized")
        self.tools = len(self.request("tools/list")["result"]["tools"])

    def request(self, method, params=None):
        self.next += 1
        self.process.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.next, "method": method, "params": params or {}}) + "\n")
        self.process.stdin.flush()
        while True:
            line = self.process.stdout.readline()
            if not line:
                raise SystemExit("the MCP server closed its output")
            reply = json.loads(line)
            if reply.get("id") == self.next:
                return reply

    def notify(self, method):
        self.process.stdin.write(json.dumps({"jsonrpc": "2.0", "method": method}) + "\n")
        self.process.stdin.flush()

    def call(self, tool, arguments, since_start=False):
        """One tool call: its seconds (from the start of the server when asked) and its answer."""
        start = self.started if since_start else time.monotonic()
        reply = self.request("tools/call", {"name": tool, "arguments": {"repo": ".", **arguments}})
        seconds = time.monotonic() - start
        text = "".join(block.get("text", "") for block in (reply.get("result") or {}).get("content") or [])
        answer = json.loads(text) if text.strip().startswith("{") else {}
        return {
            "seconds": round(seconds, 2),
            "verdict": answer.get("verdict"),
            "reason": (answer.get("reason") or {}).get("code"),
            "cache_state": answer.get("cache_state"),
            "recommendation": answer.get("recommendation"),
        }, answer

    def search(self, name, source, depth=None, since_start=False):
        arguments = {"query": {"language": "python", "source": source}}
        if depth is not None:
            arguments["depth"] = depth
        row, answer = self.call("find_existing_implementation", arguments, since_start)
        names = [hit.get("name") for hit in answer.get("similar_candidates") or []]
        row.pop("recommendation")
        row["candidates"] = len(names)
        row["rank_of_the_function"] = names.index(name) + 1 if name in names else None
        if depth is not None:
            # Whether the encoder took part: a server that is still loading it answers without it and says so.
            row["by_meaning"] = bool(((answer.get("data") or {}).get("g3") or {}).get("available"))
        return row

    def check(self, base, head, name=None):
        row, answer = self.call("check_diff", {"base": base, "head": head})
        data = answer.get("data") or {}
        row["complete"] = data.get("complete")
        # A rules file not committed yet is a warning of its own.
        row["policy_changed"] = data.get("policy_changed")
        row["findings"] = len(data.get("gates") or []) + len(data.get("unclassified") or [])
        if name:
            # Whether the answer points at the function the new code repeats.
            row["names_the_function"] = name in json.dumps(answer)
        return row

    def close(self):
        self.process.stdin.close()
        self.process.wait(timeout=60)


def documented_steps(page):
    """The commands of the Install page, one list per numbered step, comments removed."""
    steps = page.read_text().split('<ol class="steps">', 1)[1].split("</ol>", 1)[0]
    blocks = re.findall(r"<pre>(.*?)</pre>", steps, flags=re.S)
    return [[html.unescape(line).split("  #")[0].strip() for line in block.splitlines() if line.strip()] for block in blocks]


def first_days(project, env, name, source, report):
    """The calls of an agent from the first session to the one after a commit."""
    calls = report["calls"] = {}
    git = ["git", "-c", "user.name=rehearsal", "-c", "user.email=rehearsal@example.invalid"]
    server = Server(project, env)
    report["server"] = {"tools": server.tools, "instructions_words": len(server.instructions.split())}
    # Server start, handshake, tool list and the first search, as one wait.
    calls["first_search"] = server.search(name, source, since_start=True)
    calls["check_untouched_tree"] = server.check("HEAD", "WORKTREE")
    # The agent writes a function that repeats the one it searched for.
    draft = re.sub(rf"\bdef {re.escape(name)}\b", f"def {name}_again", source, count=1)
    (project / "sci_rehearsal_draft.py").write_text(draft + "\n")
    calls["check_after_a_duplicate"] = server.check("HEAD", "WORKTREE", name)
    calls["search_after_an_edit"] = server.search(name, source)
    # The work is committed: the index was built before this commit existed.
    subprocess.run([*git, "add", "-A"], cwd=project, check=True, capture_output=True)
    subprocess.run([*git, "commit", "-qm", "rehearsal"], cwd=project, check=True, capture_output=True)
    calls["search_after_a_commit"] = server.search(name, source)
    calls["check_of_the_commit"] = server.check("HEAD~1", "HEAD", name)
    calls["check_after_the_commit"] = server.check("HEAD", "WORKTREE")
    server.close()
    # The person refreshes the index, and a new session starts.
    seconds, said = timed(["sci", "index"], cwd=project, env=env)
    report["steps"]["refresh_index"] = round(seconds, 2)
    report["refresh_said"] = said.strip().splitlines()
    server = Server(project, env)
    calls["first_search_of_a_new_session"] = server.search(name, source, since_start=True)
    calls["check_in_the_new_session"] = server.check("HEAD", "WORKTREE")
    server.close()


def rehearse(args, repo, depth, steps):
    """One installation, in its own empty home directory, on a fresh clone of `repo`."""
    install, connect, check = steps
    work = Path(tempfile.mkdtemp(prefix="sci_install_"))
    try:
        sizes = None if args.online else release_files(args.binary, args.models, work / "release")
        home = work / "home"
        home.mkdir()
        bin_dir = home / ".local" / "bin"
        env = {"HOME": str(home), "PATH": f"{bin_dir}:/usr/local/bin:/usr/bin:/bin", "LANG": "C.UTF-8"}
        report = {"download_bytes": sizes, "steps": {}}
        if args.online:
            # Step 1 as the page prints it: the published script, downloads included.
            installer = ["sh", "-c", install[0] + ' -s -- "$@"', "sh"]
            seconds, said = timed(["sh", "-c", install[0]], env=env)
        else:
            # Step 1 of the page, with the release files read from a directory instead of the network.
            installer = ["sh", str(ROOT / "install.sh"), "--from", str(work / "release")]
            seconds, said = timed([*installer, "--depth", "1"], env=env)
        report["steps"]["install_depth1"] = round(seconds, 2)
        report["installer_said"] = [line.replace(str(work), "…") for line in said.strip().splitlines()]
        # Which executable answered: the one the installer put in place.
        report["installed_sci_sha256"] = hashlib.sha256((bin_dir / "sci").read_bytes()).hexdigest()
        project = work / "project"
        subprocess.run(["git", "clone", "-q", str(repo), str(project)], check=True, capture_output=True)
        report["python_lines"] = sum(
            len(path.read_text(errors="replace").splitlines()) for path in project.rglob("*.py") if ".git" not in path.parts
        )
        # Step 2: the page's own command, after its `cd`. It writes the configuration and builds the index.
        seconds, said = timed(["sh", "-c", "\n".join(connect[1:])], cwd=project, env=env)
        report["steps"]["connect"] = round(seconds, 2)
        report["connect_said"] = said.strip().splitlines()
        built = re.search(r"index: (\d+) functions in (\d+) files", said)
        report["index"] = {"functions": int(built[1]), "files": int(built[2])} if built else None
        # Step 3: the page's check.
        seconds, said = timed(["sh", "-c", "set -e\n" + "\n".join(check)], cwd=project, env=env)
        report["steps"]["check"] = round(seconds, 2)
        report["check_said"] = [line.replace(str(work), "…") for line in said.strip().splitlines()]
        name, source = first_function(project)
        report["searched_function"] = name
        first_days(project, env, name, source, report)
        report["steps"]["first_answer"] = report["calls"]["first_search"]["seconds"]
        report["install_to_first_answer_seconds"] = round(
            sum(report["steps"][key] for key in ("install_depth1", "connect", "check", "first_answer")), 2
        )
        if depth == 2:
            seconds, _ = timed([*installer, "--depth", "2"], env=env)
            report["steps"]["install_depth2"] = round(seconds, 2)
            seconds, said = timed(["sci", "index", "--depth", "2"], cwd=project, env=env)
            report["steps"]["index_depth2"] = round(seconds, 2)
            report["index_depth2_said"] = said.strip().splitlines()
            # A draft the index has never seen, as an agent would send: the encoder has to read it.
            draft = re.sub(rf"\bdef {re.escape(name)}\b", f"def {name}_draft", source, count=1)
            server = Server(project, env)
            calls = report["calls"]
            calls["first_search_at_depth2"] = server.search(name, draft, depth=2, since_start=True)
            attempts = 1
            while not calls["first_search_at_depth2"]["by_meaning"] and attempts < 60:
                # The server was still loading the encoder: ask again, as its answer says to.
                time.sleep(1)
                attempts += 1
                calls["first_search_by_meaning_at_depth2"] = server.search(name, draft, depth=2, since_start=True)
                if calls["first_search_by_meaning_at_depth2"]["by_meaning"]:
                    break
            report["searches_until_by_meaning"] = attempts
            calls["second_search_at_depth2"] = server.search(name, draft, depth=2)
            server.close()
        _, status = timed(["sci", "models", "status", "--json"], env=env)
        report["depths_available"] = [level["depth"] for level in json.loads(status)["levels"] if level["available"]]
        _, version = timed(["sci", "--version"], env=env)
        report["version"] = version.strip()
    finally:
        shutil.rmtree(work, ignore_errors=True)
    unknown = [key for key, row in report["calls"].items() if row["verdict"] in (None, "UNKNOWN")]
    # At depth 2 the last search must have compared by meaning and listed the function.
    deep = report["calls"].get("second_search_at_depth2")
    report["passed"] = (
        bool(report["index"])
        and report["calls"]["first_search"]["rank_of_the_function"] == 1
        and not unknown
        and (deep is None or bool(deep["by_meaning"] and deep["rank_of_the_function"]))
    )
    return report


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--binary", type=Path)
    parser.add_argument("--models", type=Path)
    parser.add_argument("--online", action="store_true", help="run the page's installer as printed, downloads included")
    parser.add_argument("--repo", required=True, type=Path, action="append", help="a Git repository; may be repeated")
    parser.add_argument("--page", type=Path, default=ROOT / "site-next" / "dist" / "en" / "install" / "index.html")
    parser.add_argument(
        "--depth", type=int, default=1, choices=(1, 2), help="2: also install and time depth 2, on the first repository"
    )
    parser.add_argument("--out", type=Path)
    args = parser.parse_args(argv)
    if not args.online and not (args.binary and args.models):
        parser.error("--binary and --models are required unless --online")
    steps = documented_steps(args.page)
    if len(steps) != 3 or "install.sh | sh" not in steps[0][0]:
        raise SystemExit(f"{args.page} does not hold the three expected steps: {steps}")
    report = {
        "how": "python3 release/v3.2/rehearse_install.py: the steps of the Install page run "
        + ("as printed, downloads included" if args.online else "offline (release files copied, not downloaded)")
        + ", each repository in an empty home directory, then the calls of an agent's first days.",
        "online": args.online,
        "sci_sha256": None if args.online else hashlib.sha256(args.binary.read_bytes()).hexdigest(),
        "machine": f"{platform.system()} {platform.machine()}, {os.cpu_count()} cores",
        "commands": {"connect": steps[1][1:], "check": steps[2]},
        "repositories": {},
    }
    for position, repo in enumerate(args.repo):
        report["repositories"][repo.name] = rehearse(args, repo, args.depth if position == 0 else 1, steps)
    text = json.dumps(report, indent=1, ensure_ascii=False)
    if args.out:
        args.out.write_text(text + "\n")
    print(text)
    return 0 if all(run["passed"] for run in report["repositories"].values()) else 1


if __name__ == "__main__":
    raise SystemExit(main())
