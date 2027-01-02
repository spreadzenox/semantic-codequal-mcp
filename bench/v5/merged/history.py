"""history.py <out> <name> <owner/name> <commit,commit…>: which files the last commits before each of these touched. HISTORY.md. Names only, no content."""
import json
import lzma
import os
import shutil
import subprocess
import sys
import time

ENV = dict(os.environ, GIT_NO_LAZY_FETCH="1", GIT_TERMINAL_PROMPT="0")


def log(folder, commit, most):
    """The commits before and with this one, newest first, and how long git took."""
    git = ["git", "-C", folder]
    at = int(subprocess.run([*git, "show", "-s", "--format=%ct", commit], capture_output=True, env=ENV, timeout=60).stdout or 0)
    t = time.time()
    r = subprocess.run([*git, "log", "--no-merges", "--no-renames", "--name-status", "-z", "-n", str(most), f"--since={at - 365 * 86400}", "--format=%x01%H %ct", commit], capture_output=True, env=ENV, timeout=300)
    took = time.time() - t
    return at, took, r.stdout.decode("utf-8", "replace") if not r.returncode else None


def parse(text):
    """[(commit, time, [(state, path)])]"""
    out = []
    for part in text.split("\x01")[1:]:
        head, _, rest = part.partition("\0")
        commit, _, at = head.strip().partition(" ")
        fields = [f for f in rest.lstrip("\n").split("\0") if f]
        out.append((commit, int(at.strip()), [(s.strip()[:1], p) for s, p in zip(fields[::2], fields[1::2])]))
    return out


def main():
    out, name, repo, commits = sys.argv[1:5]
    t0, g = time.time(), f"/tmp/m/{name}"
    commits = commits.split(",")
    os.makedirs(g, exist_ok=True)
    run = lambda *a, t=900: subprocess.run(a, capture_output=True, timeout=t, env=ENV)
    run("git", "init", "-q", "--bare", g)
    if run("git", "-C", g, "fetch", "-q", "--no-tags", "--filter=blob:none", f"https://github.com/{repo}", *commits).returncode:
        for c in commits:
            run("git", "-C", g, "fetch", "-q", "--no-tags", "--filter=blob:none", f"https://github.com/{repo}", c)
    files, seen, heads = {}, {}, {}
    for c in commits:
        number = run("git", "-C", g, "rev-list", "--count", c).stdout.decode().strip()
        times = {}
        for most in (300, 1000):
            at, times[most], text = log(g, c, most)
        if text is None or not number:
            heads[c] = None
            continue
        order = []
        for commit, when, changed in parse(text):
            order.append(commit)
            if commit not in seen:
                seen[commit] = [when, len(changed), [[s, files.setdefault(p, len(files))] for s, p in changed] if len(changed) <= 100 else []]
        heads[c] = dict(at=at, commits=int(number), took=times, order=order)
    ids = {c: i for i, c in enumerate(seen)}
    for h in heads.values():
        if h:
            h["order"] = [ids[c] for c in h["order"]]
    with lzma.open(f"{out}/{name}.json.xz", "wt") as o:
        json.dump(dict(repo=repo, files=list(files), commits=list(seen.values()), heads=heads), o)
    shutil.rmtree(g, ignore_errors=True)
    good = [h for h in heads.values() if h]
    print(name, len(good), "of", len(commits), "heads,", max([h["commits"] for h in good], default=0), "commits,", " ".join(f"{h['took'][300]:.3f}/{h['took'][1000]:.3f}" for h in good), f"{time.time() - t0:.0f} s", flush=True)


if __name__ == "__main__":
    main()
