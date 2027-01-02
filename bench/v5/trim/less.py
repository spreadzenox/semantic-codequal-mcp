#!/usr/bin/env python3
"""How many lines leave a repository written by agents when sci does all it can, its tests as before?

    REPAIR_ENV=<empty folder> less.py <sci> <size> <agents.json> <out> <part> <parts>
    less.py report <out>...

Each step starts from the one before: `sci unused --apply`, the same with --tests,
`sci fix --apply`, `sci fix --apply --all` three times, for it writes 50 corrections at most. A step that breaks a test is done again
with --check, which is the tests themselves. Lines and words of code are counted by
`size` (crates/sci-dead/examples): no comment, no empty line, no test.
"""
import json, os, pathlib, re, shutil, subprocess, sys

import measure as m

TEST = re.compile(r"(^|/)(tests?|__tests__|testdata|fixtures|spec|e2e|benches)/|(^|/)test_|_test\.|\.(test|spec)\.|conftest")
STEPS = [("unused", ["unused", "--apply", "--all"]), ("tests", ["unused", "--apply", "--all", "--tests"]), ("fix", ["fix", "--apply"]), *((f"fix all {n}", ["fix", "--apply", "--all"]) for n in (1, 2, 3))]
LAST = STEPS[-1][0]
GIT = ["-c", "user.name=a", "-c", "user.email=a@localhost", "-c", "core.hooksPath=/dev/null"]


def tested(folder, place):
    """Is this place in a test? Those of Rust often close the file they test."""
    path, _, rest = place.partition(":")
    if TEST.search(path):
        return True
    if not path.endswith(".rs"):
        return False
    source = (folder / path).read_text(errors="replace")
    mark = re.search(r"#\[cfg\(test\)\]\s*(#\[[^\]]*\]\s*)*(pub(\(\w+\))? )?mod \w+ \{", source)
    return bool(mark) and int(re.match(r"\d+", rest)[0]) > source[: mark.start()].count("\n")


def size(tool, folder):
    files = json.loads(m.sh(tool, folder, capture_output=True, text=True, check=True).stdout)
    return {"lines": sum(f[0] for f in files.values()), "words": sum(f[1] for f in files.values()), "tests": sum(f[2] for f in files.values())}


def one(sci, tool, out, repo, conf):
    at, copy = m.ENV / "work" / repo, m.ENV / "copy"
    at.mkdir(parents=True)
    git = ["git", "-C", at]
    m.sh(*git, "init", "-q", check=True)
    m.sh(*git, "fetch", "-q", "--depth", "1", f"https://github.com/{repo.replace('__', '/', 1)}", conf["commit"], check=True)
    m.sh(*git, "checkout", "-q", "FETCH_HEAD", check=True)
    m.sh("cp", "-r", at, copy, check=True)
    shutil.rmtree(at / ".git")
    result = {"repo": repo, "lang": conf["lang"], "commit": conf["commit"], "before": size(tool, copy), "steps": {}}
    save = lambda: (out / f"{repo}.json").write_text(json.dumps(result, indent=1))
    m.setup_deps(repo, conf, at)
    m.measure.REPOS[repo] = conf
    (m.ENV / "var" / repo).mkdir(parents=True, exist_ok=True)
    m.Box.lang = conf["lang"]
    box = m.Box(repo, conf)
    first = m.sh("git", "-C", copy, "rev-parse", "HEAD", capture_output=True, text=True).stdout.strip()

    def put():
        """The state of the copy, as a variant of what the container holds."""
        folder = m.ENV / "var" / repo / "now"
        shutil.rmtree(folder, ignore_errors=True)
        folder.mkdir()
        m.sh("git", "-C", copy, "add", "-A")
        gone, new = [], []
        for row in m.sh("git", "-C", copy, "diff", "--cached", "--name-status", "--no-renames", "-z", first, capture_output=True, text=True).stdout.rstrip("\0").split("\0")[:]:
            new.append(row)
        pairs = list(zip(new[::2], new[1::2]))
        changed = []
        for how, path in pairs:
            if how == "D":
                gone.append(path)
            elif not path.startswith(".sci/"):
                (folder / path).parent.mkdir(parents=True, exist_ok=True)
                shutil.copy(copy / path, folder / path)
                changed.append(path)
        return changed, gone

    def tests(name):
        import shlex
        changed, gone = put()
        script = "".join(f"mkdir -p {shlex.quote(str(pathlib.PurePosixPath(p).parent))}; cat {shlex.quote('/variants/now/' + p)} > {shlex.quote(p)}; " for p in changed) + "".join(f"rm -f {shlex.quote(p)}; " for p in gone)
        back = "".join(f"if [ -e {shlex.quote('/src/' + p)} ]; then cat {shlex.quote('/src/' + p)} > {shlex.quote(p)}; else rm -f {shlex.quote(p)}; fi; " for p in changed + gone)
        box.sh("cd /w; " + script, "put")
        code = box.sh(f"cd /w; ( {conf['test']} )", name, 900)
        said = box.said(name)
        box.sh("cd /w; " + back, "back")
        return code == 0, said

    def asked(*args):
        ran = m.sh("timeout", "900", sci, "--repo", copy, *args, "--json", capture_output=True, text=True)
        try:
            return json.loads(ran.stdout)
        except ValueError:
            return {}

    # What `--check` runs: this very script, in the same container.
    waits, told = m.ENV / "asked", m.ENV / "told"
    try:
        good, before = tests("base")
        if not good:
            result["state"] = "its own tests do not pass"
            return save()
        result["checker"] = len(before)
        found = asked("unused", "--all").get("found", [])
        result["dependencies"] = sum(f["kind"] == "dependency" for f in found)
        save()
        for name, args in STEPS:
            ran = m.sh("timeout", "900", sci, "--repo", copy, *args, "--json", capture_output=True, text=True)
            try:
                answer = json.loads(ran.stdout)
            except ValueError:
                answer = {}
            step = {"done": len(answer.get("gone", answer.get("fixes", []))), "error": ran.stderr[-300:] if not answer else ""}
            ok, said = tests(name)
            step |= {"tests": ok, "says": sorted(said - before)[:8]}
            if not ok or step["says"]:
                (out / f"{repo}.{name.replace(' ', '-')}.log").write_bytes((box.res / f"{name}.log").read_bytes()[-15000:])
                (out / f"{repo}.{name.replace(' ', '-')}.diff").write_bytes(m.sh("git", "-C", copy, "diff", "HEAD", capture_output=True).stdout[:3_000_000])
                step["broke"] = {"after": size(tool, copy)}
                m.sh("git", "-C", copy, "reset", "-q", "--hard")
                m.sh("git", "-C", copy, "clean", "-fdq")
                # The user's way: each change judged by the command.
                check = m.ENV / "check.sh"
                check.write_text(f"#!/bin/sh\necho x > {waits}\nwhile [ ! -s {told} ]; do sleep 1; done\nr=$(cat {told}); rm {told}; exit $r\n")
                waits.unlink(missing_ok=True), told.unlink(missing_ok=True)
                again = subprocess.Popen(["timeout", "7000", str(sci), "--repo", str(copy), *args, "--check", f"sh {check}", "--json"], stdout=open(m.ENV / "again.json", "w"), stderr=subprocess.DEVNULL)
                import time
                while again.poll() is None:
                    if waits.exists():
                        waits.unlink()
                        fine, says = tests("check")
                        told.write_text("0" if fine and not says - before else "1")
                    time.sleep(0.5)
                try:
                    answer = json.loads((m.ENV / "again.json").read_text())
                    step |= {"done": len(answer.get("gone", answer.get("fixes", []))), "undone": len(answer.get("undone", []))}
                except ValueError:
                    # Stopped: nothing half judged stays.
                    m.sh("git", "-C", copy, "reset", "-q", "--hard")
                    m.sh("git", "-C", copy, "clean", "-fdq")
                    step["error"] = "stopped"
                step["checked"], says = tests(name)
                step["checked"] = step["checked"] and not says - before
            m.sh("git", "-C", copy, "add", "-A")
            m.sh("git", "-C", copy, *GIT, "commit", "-qm", name, "--no-verify")
            step["after"] = size(tool, copy)
            # Lines of whole files, among those that nothing uses.
            step["files"] = sum(g["lines"] for g in answer.get("gone", []) if g["kind"] == "file")
            result["steps"][name] = step
            save()
        # Counted, not written: duplicates outside of the tests that wait for a name.
        left = asked("fix", "--all")
        result["named"] = sum(max(0, q.get("removes", 0)) for q in left.get("questions", []) if not any(tested(copy, p) for p in q["places"]))
        result["state"] = "done"
        save()
        (out / f"{repo}.diff").write_bytes(m.sh("git", "-C", copy, "diff", first, capture_output=True).stdout[:6_000_000])
    finally:
        box.close()


def report(folders):
    rows = [json.loads(p.read_text()) for d in folders for p in sorted(pathlib.Path(d).glob("*__*.json"))]
    share = lambda r, step: 100 * (1 - r["steps"][step]["after"]["lines"] / r["before"]["lines"]) if step in r["steps"] else 0.0
    good = []
    print(f"{'repository':44} {'lines':>7} " + " ".join(f"{s:>9}" for s, _ in STEPS) + "   words  tests")
    for r in rows:
        if r.get("state") != "done":
            print(f"{r['repo']:44} {r['before']['lines']:7} {r.get('state', 'stopped')}")
            continue
        good.append(r)
        lines = r["before"]["lines"]
        r["more"] = {"files": 100 * sum(s.get("files", 0) for s in r["steps"].values()) / lines, "named": 100 * r.get("named", 0) / lines}
        words = 100 * (1 - r["steps"][LAST]["after"]["words"] / r["before"]["words"])
        said = " ".join(f"[{n}: {'tests fail' if not s['tests'] else 'checker'}, then {'nothing done: --check took too long' if s.get('error') == 'stopped' else 'right' if s.get('checked') else 'WRONG'} with --check]" for n, s in r["steps"].items() if "broke" in s)
        print(f"{r['repo']:44} {r['before']['lines']:7} " + " ".join(f"{-share(r, s):8.2f}%" for s, _ in STEPS) + f" {-words:6.2f}%  {said or 'as before'}")
    if good:
        print(f"{'mean of ' + str(len(good)):44} {'':7} " + " ".join(f"{-sum(share(r, s) for r in good) / len(good):8.2f}%" for s, _ in STEPS))
        mean = lambda k: sum(r["more"][k] for r in good) / len(good)
        print(f"of which whole files {mean('files'):.2f} %; not counted above: with a name given {mean('named'):.2f} %; {sum(r.get('dependencies', 0) for r in good)} dependencies")


if __name__ == "__main__":
    if sys.argv[1] == "report":
        report(sys.argv[2:])
    else:
        sci, tool, agents, out, part, parts = sys.argv[1], sys.argv[2], json.load(open(sys.argv[3])), pathlib.Path(sys.argv[4]), int(sys.argv[5]), int(sys.argv[6])
        for repo in list(agents)[part::parts]:
            try:
                one(sci, tool, out, repo, agents[repo])
            except Exception as why:
                print(repo, type(why).__name__, str(why)[-300:], flush=True)
            m.clear()
        report([out])
