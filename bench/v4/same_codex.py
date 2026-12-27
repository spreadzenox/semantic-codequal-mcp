"""The calls that Codex made to sci in finished trials, sent again to two builds.

    python3 same_codex.py <dir of run_codex.py> --tasks <tasks.jsonl> --config <local.json> --before <sci> --after <sci> --out <out.json>

No model is called and nothing of the project is built or run. What was asked before the first change of a file is asked of the
repository as the agent received it, what was asked after of the repository as the agent left it: states between two
changes are not made again, but both builds always see the same one. A command that holds more than one call of sci is
asked call by call, without what follows a pipe. Prints and keeps counts only.
"""
import argparse, collections, gzip, json, os, re, shlex, shutil, subprocess, tempfile
from pathlib import Path

import judge
import run

OWN = re.compile(r"(?:^|[\s;&|'\"(])sci ((?:find|check|callers|duplicates|fix|slow)\b[^|;&\n]*)")


def opened(path):
    with gzip.open(path, "rt") as f:
        return [json.loads(x) for x in f if x.startswith("{")]


def asked(kept):
    """[(after the first change?, kind, what is sent)]"""
    out, changed = [], False
    for e in opened(f"{kept}.hook.gz"):
        call = e["in"]
        out.append((changed, "hook, request" if "prompt" in call else "hook, write", call))
        changed |= "prompt" not in call and '"deny"' not in json.dumps(e["out"])
    changed = False
    for i in (e["item"] for e in opened(f"{kept}.jsonl.gz") if e.get("type") == "item.completed"):
        if i["type"] == "file_change":
            changed = True
        elif i["type"] == "mcp_tool_call" and i.get("server") == "sci":
            out.append((changed, "tool", (i["tool"], i.get("arguments") or {})))
        elif i["type"] == "command_execution":
            for words in OWN.findall(i["command"]):
                try:
                    out.append((changed, "command", shlex.split(words.rstrip("'\" "))))
                except ValueError:
                    out.append((changed, "left out", None))
    return out


def answer(sci, root, home, kind, what):
    env = {**os.environ, "HOME": str(home), "XDG_CACHE_HOME": str(home / "cache")}
    if kind == "tool":
        args, given = [what[0], "--input", "-"], json.dumps(what[1])
    elif kind == "command":
        args, given = what, None
    else:
        args, given = ["hook"], json.dumps({**what, "cwd": str(root)}).replace("/work/", f"{root}/")
    p = subprocess.run([sci, "--repo", str(root), *args], input=given, capture_output=True, text=True, errors="replace", env=env, cwd=root, timeout=600)
    return tuple(re.sub(r'"(ms|took|seconds)": ?[\d.]+', "", x).replace(str(root), "/work") if isinstance(x, str) else x for x in (p.returncode, p.stdout, p.stderr))


def main():
    p = argparse.ArgumentParser()
    p.add_argument("dir", type=Path)
    for name in ("tasks", "config", "before", "after", "out"):
        p.add_argument(f"--{name}", type=Path, required=True)
    a = p.parse_args()
    conf, tasks = json.loads(a.config.read_text()), {t["id"]: t for t in map(json.loads, a.tasks.read_text().splitlines())}
    seen, trials = collections.defaultdict(collections.Counter), 0
    for r in map(json.loads, (a.dir / "trials.jsonl").read_text().splitlines()):
        if r["arm"] != "installed":
            continue
        trials += 1
        calls = asked(a.dir / "transcripts" / r["transcript"])
        with tempfile.TemporaryDirectory(dir=conf["scratch"]) as d:
            root, homes = Path(d) / "repo", [Path(d) / x for x in ("before", "after")]
            # The hook remembers a session beside the repository: each build has its own copy.
            roots = [Path(d) / "repo-before", Path(d) / "repo-after"]
            judge.lay(tasks[r["task"]], conf["repos"], root)
            with tempfile.TemporaryDirectory(dir=d) as t:
                run.init(a.before, root, t, "codex")
            judge.commit(root)
            for to in roots:
                shutil.copytree(root, to, symlinks=True)
            for left in (False, True):
                if left:
                    patch = gzip.open(a.dir / "transcripts" / f"{r['transcript']}.patch.gz", "rb").read()
                    for to in roots if patch.strip() else ():
                        subprocess.run(["git", "-C", str(to), "apply", "--whitespace=nowarn", "-"], input=patch, check=True)
                for root, home, sci in zip(roots, homes, (a.before, a.after)):
                    home.mkdir(exist_ok=True)
                    subprocess.run([sci, "--repo", str(root), "index"], capture_output=True, env={**os.environ, "HOME": str(home), "XDG_CACHE_HOME": str(home / "cache")})
                for after, kind, what in calls:
                    if after != left:
                        continue
                    if what is None:
                        seen[kind]["not asked"] += 1
                        continue
                    old, new = (answer(sci, root, home, kind, what) for root, home, sci in zip(roots, homes, (a.before, a.after)))
                    seen[kind]["same" if old == new else "other"] += 1
                    seen[kind]["ended with an error in both"] += bool(old[0] and new[0] and old[2])
        print(trials, {k: dict(v) for k, v in seen.items()}, flush=True)
    a.out.write_text(json.dumps({"trials": trials, "calls": seen}, indent=1) + "\n")


main()
