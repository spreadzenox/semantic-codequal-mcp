#!/usr/bin/env python3
"""Do the corrections pass the tests of the repository?

    measure.py <repo>...      names of REPOS below; `all` for every one
    measure.py again <repo>…  read the logs again, run nothing
    measure.py report [<dir>] the table of what was measured

For each repository: every correction alone, then all of them, in a throwaway
container without network. A correction counts as covered when the code it
changes is really run by the tests: a mark is written there first.
"""
import collections, json, os, pathlib, random, re, shlex, shutil, subprocess, sys

HOME = pathlib.Path.home() / ".cache/sci-bench"
ENV = pathlib.Path(os.environ.get("REPAIR_ENV", HOME / "wt/repair-env"))
# Corrections tested alone, for one repository.
MOST = int(os.environ.get("MOST", 25))
CAP = 8
GOENV = "export PATH=$(ls -d /deps/mod/golang.org/toolchain@*/bin):$PATH GOTOOLCHAIN=local GOMODCACHE=/deps/mod GOCACHE=/deps/build GOFLAGS=-modcacherw GOPROXY=off; "

# folder of ENV/work: language, image, folder of dependencies, command, preparation
REPOS = json.loads((pathlib.Path(__file__).parent / "repos.json").read_text())

MARK = {
    "python": 'open("/cov/%s", "w").close()',
    "js": 'process.getBuiltinModule("fs").writeFileSync("/cov/%s", "");',
    "ts": '(globalThis as any).process.getBuiltinModule("fs").writeFileSync("/cov/%s", "");',
    "go": 'println("SCICOV %s");',
    "php": '\\file_put_contents("/cov/%s", "");',
    "ruby": 'File.write("/cov/%s", "")',
    "rust": 'let _ = std::fs::write("/cov/%s", "");',
    "c": '{ extern int creat(const char *, unsigned int); creat("/cov/%s", 420); }',
    "cpp": '{ FILE* sci_f = fopen("/cov/%s", "w"); if (sci_f) fclose(sci_f); }',
    "csharp": 'System.IO.File.WriteAllText("/cov/%s", "");',
}


# Its other files (scripts in Python of a project in C++) say nothing of its language.
FILES = {"python": "py", "js": "js jsx mjs cjs", "ts": "ts tsx mts cts js jsx mjs cjs", "go": "go", "php": "php", "ruby": "rb", "rust": "rs",
         "c": "c h", "cpp": "cc cpp cxx h hpp hxx inl ipp", "csharp": "cs"}


def apply(source, edits):
    out, last = [], 0
    for e in sorted(edits, key=lambda e: (e["start"], e["end"])):
        out += [source[last:e["start"]], e["text"].encode()]
        last = e["end"]
    return b"".join(out + [source[last:]])


def by_path(edits):
    files = collections.defaultdict(list)
    for e in edits:
        files[e["path"]].append(e)
    return files


def variant(repo, name, edits):
    for path, some in by_path(edits).items():
        at = ENV / "var" / repo / name / path
        at.parent.mkdir(parents=True, exist_ok=True)
        at.write_bytes(apply((ENV / "work" / repo / path).read_bytes(), some))


def marks(repo, fixes, lang):
    edits, seen = [], {}
    for f in fixes:
        for k, (path, at) in enumerate(f["places"]):
            source = (ENV / "work" / repo / path).read_bytes()
            ext = path.rsplit(".", 1)[-1]
            kind = "js" if ext in ("js", "jsx", "mjs", "cjs") else "ts" if ext in ("ts", "tsx", "mts", "cts") else lang
            mark = MARK[kind]
            line = source[source.rfind(b"\n", 0, at) + 1:at]
            if line.strip() and not re.search(rb"[{(>;]", line):
                # A declaration: its type comes first.
                at -= len(line.lstrip())
                line = line[:len(line) - len(line.lstrip())]
            text = mark % f"{f['n']}_{k}"
            if source[:at].rstrip().endswith(b"=>"):
                if kind == "csharp":
                    continue  # An expression: nothing can be written before it.
                text = text.rstrip(";") + " || "
            else:
                text += "\n" + (line.decode() if not line.strip() else " " * 4)
            edits.append({"path": path, "start": at, "end": at, "text": text})
    # C90 wants no declaration after a mark; the corrections themselves are built with the project's own settings.
    if lang == "c":
        quiet = "".join(f'#pragma GCC diagnostic ignored "-W{w}"\n' for w in ("declaration-after-statement", "nested-externs", "redundant-decls"))
        edits += [{"path": p, "start": 0, "end": 0, "text": quiet} for p in {e["path"] for e in edits}]
    # Several marks at one place: in any order.
    return edits


class Box:
    """A container without network that holds a copy of the repository."""

    def __init__(self, repo, conf):
        self.repo, self.conf = repo, conf
        self.res = ENV / "res" / repo
        shutil.rmtree(self.res, ignore_errors=True)
        self.res.mkdir(parents=True)
        self.name = f"sci-repair-{repo}"[:60].lower()
        memory = conf.get("mem", "1500m")
        cmd = ["docker", "run", "--rm", "-d", "--network", "none", "--name", self.name, "--pids-limit", "3000",
               "--memory", memory, "--memory-swap", memory, "--cpus", "2", "--user", "0", "-e", "HOME=/tmp", "-e", "CI=1",
               "--tmpfs", "/cov:mode=777", "--entrypoint", "sleep", "-v", f"{ENV}/work/{repo}:/src:ro",
               "-v", f"{ENV}/var/{repo}:/variants:ro", "-v", f"{self.res}:/res"]
        for v in conf.get("mounts", []):
            cmd += ["-v", os.path.expanduser(v) if v.startswith("~") else f"{ENV}/{v}"]
        self.close()
        subprocess.run(cmd + [conf["image"], "infinity"], check=True, stdout=subprocess.DEVNULL)
        self.sh("cp -r /src /w && cd /w && " + conf.get("prep", "true"))

    def sh(self, script, log="prep", limit=600):
        script = (GOENV if self.conf["lang"] == "go" else "") + script
        with open(self.res / f"{log}.log", "wb") as out:
            return subprocess.run(["docker", "exec", self.name, "timeout", str(limit), "sh", "-c", script], stdout=out, stderr=out).returncode

    def test(self, name):
        """Put the files of the variant, test, put the originals back."""
        at = ENV / "var" / self.repo / name
        files = [str(f.relative_to(at)) for f in at.rglob("*") if f.is_file()]
        own = self.conf.get("own")
        test = self.conf["test"]
        # A correction that only touches tests needs no other test.
        if name not in ("base", "marked", "all", "every") and own and files and all(re.search(own[0], f) for f in files):
            # Alone they may lack what another file defines: then all of them.
            test = f"( {own[1].replace('{}', ' '.join(map(shlex.quote, files)))} ) || ( echo ALL; {test} )"
        put = "".join(f"cat {shlex.quote(f'/variants/{name}/{f}')} > {shlex.quote(f)}; " for f in files)
        back = "".join(f"cat {shlex.quote('/src/' + f)} > {shlex.quote(f)}; " for f in files)
        code = self.sh(f"cd /w; {put} ( {test} ); r=$?; {back} exit $r", name)
        with open(self.res / "results", "a") as out:
            out.write(f"{name} {code}\n")
        return passes(self.repo, name, code)

    def close(self):
        subprocess.run(["docker", "rm", "-f", self.name], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


FAILED = re.compile(
    r"^\s+\d+ - (\S+) \((?!Skipped|Disabled|Not Run)|^\s*--- FAIL: (\S+)|^FAIL\s+(\S+/\S+)|^\s*\d+\) (?:Failure|Error):\n\s*([^\s:]+)|^(?:Failure|Error): (\S+?)(?::|$)|^rspec \S+ # (.*)$"
    r"|^\s*FAIL\s+(.* > .*)$|^\s*FAIL\s+(\S+ \[ .*)$|^(?:FAILED|ERROR) (\S+)|^\d+\) (\S+::\S+)|^\s+Failed (\S+) \[|^test (\S+) \.\.\. FAILED|^# (?:fail|cancelled) ([1-9]\d*)$|^not ok \d+ - (.*)$", re.M)


def failed(repo, name):
    """The tests a run says it failed. None: it failed as a whole."""
    text = (ENV / "res" / repo / f"{name}.log").read_text(errors="replace")
    text = re.sub(r"\x1b\[[0-9;]*m", "", text).rsplit("\nALL\n", 1)[-1]
    broken = re.search(r"^ninja: build stopped|^make: \*\*\*|\[(?:build|setup) failed\]|error CS\d+|^!+ Interrupted: ", text, re.M)
    found = {next(g for g in m.groups() if g) for m in FAILED.finditer(text)}
    return None if broken or not found else found


def passes(repo, name, code):
    """A run passes when it fails nothing the repository did not fail before."""
    if re.search(r"^OK, but there", (ENV / "res" / repo / f"{name}.log").read_text(errors="replace"), re.M):
        return True  # PHPUnit has a remark about its own settings.
    if name == "base":
        return code == 0 or bool(failed(repo, "base"))
    before = failed(repo, "base") or set()
    now = failed(repo, name) if code else set()
    return code == 0 or now is not None and now <= before


def once(fixes):
    """Two corrections of the same lines are two ways to say one thing: the first counts."""
    kept, taken = [], []
    for f in fixes:
        mine = [(e["path"], e["start"], e["end"]) for e in f["edits"] if e["start"] < e["end"]]
        if not any(p == q and a < d and c < b for p, a, b in mine for q, c, d in taken):
            kept.append(f)
            taken += mine
    return kept


def together(fixes):
    """Sets of corrections that never touch the same bytes, nor write two functions of one name."""
    groups = []
    named = lambda f: {(e["path"], f["why"].split()[0]) for e in f["edits"]}
    spans = lambda f: [(e["path"], e["start"], e["end"]) for e in f["edits"]]
    for f in fixes:
        mine = spans(f)
        for group in groups:
            others = [s for g in group for s in spans(g)]
            if not any(named(f) & named(g) for g in group) and not any(p == q and a < d and c < b or p == q and (a, b) == (c, d) and a < b for p, a, b in mine for q, c, d in others):
                group.append(f)
                break
        else:
            groups.append([f])
    return groups


def measure(repo):
    """ENV/fix/<repo>/{each,all}: what `fix each` and `fix all` wrote for ENV/work/<repo>."""
    conf = REPOS[repo]
    fixed = ENV / "fix" / repo
    shutil.rmtree(ENV / "var" / repo, ignore_errors=True)
    (ENV / "var" / repo).mkdir(parents=True)
    fixes = json.loads((fixed / "each/fixes.json").read_text()) if MOST else []
    own = FILES[conf["lang"]].split()
    fixes = [f for f in fixes if all(e["path"].rsplit(".", 1)[-1] in own for e in f["edits"])]
    # Always the same ones, whatever their place in the list; first those told without --all.
    random.Random(4).shuffle(fixes)
    fixes = sorted(once(sorted(fixes, key=lambda f: not f["likely"]))[:MOST], key=lambda f: f["n"])
    if fixes:
        variant(repo, "marked", marks(repo, fixes, conf["lang"]))
    whole = [how for how in ("all", "every") if (fixed / how).exists()]
    for how in whole:
        shutil.copytree(fixed / how, ENV / "var" / repo / how)
    result = {}

    def judge(some):
        """What passes together passes alone; the rest is cut in two."""
        name = "-".join(str(f["n"]) for f in some[:4]) + (f"-and-{len(some) - 4}" if len(some) > 4 else "")
        variant(repo, name, [e for f in some for e in f["edits"]])
        if box.test(name):
            result.update({f["n"]: True for f in some})
        elif len(some) == 1:
            # Some tests fail one time in two: only what fails twice is said to fail.
            result[some[0]["n"]] = box.test(name)
            if result[some[0]["n"]]:
                result.setdefault("unsteady", []).append(some[0]["n"])
        else:
            judge(some[:len(some) // 2])
            judge(some[len(some) // 2:])
        # What is known if the time runs out.
        (box.res / "result.json").write_text(json.dumps(result))

    box = Box(repo, conf)
    try:
        if not box.test("base"):
            return print(repo, "its tests do not run", flush=True)
        if not MOST:
            return print(repo, "its tests run", flush=True)
        if fixes:
            if not box.test("marked"):
                print("     the marks break the build or some tests: `not covered` says less", flush=True)
            box.sh("ls /cov", "cov")
        for group in together(fixes):
            judge(group)
        for how in whole:
            result[how] = box.test(how) or box.test(how)
    finally:
        box.close()
    (ENV / "res" / repo / "result.json").write_text(json.dumps(result))
    summary(repo)


def summary(repo):
    conf = REPOS[repo]
    fixed = ENV / "fix" / repo
    got = json.loads((ENV / "res" / repo / "result.json").read_text())
    fixes = [f for f in json.loads((fixed / "each/fixes.json").read_text()) if str(f["n"]) in got]
    less = lambda how: sum((ENV / "work" / repo / p.relative_to(fixed / how)).read_bytes().count(b"\n") - p.read_bytes().count(b"\n")
                           for p in (fixed / how).rglob("*") if p.is_file())
    res = ENV / "res" / repo
    cov = set((res / "cov.log").read_text().split()) if (res / "cov.log").exists() else set()
    if (res / "marked.log").exists():
        text = (res / "marked.log").read_text(errors="replace")
        cov |= {w.split()[1] for w in text.splitlines() if "SCICOV " in w for w in ["SCICOV " + w.split("SCICOV ")[1]]}
    rows = []
    for f in fixes:
        run = {f"{f['n']}_{k}" for k in range(len(f["places"]))}
        rows.append({"n": f["n"], "likely": f["likely"], "kind": f["kind"], "why": f["why"], "removed": f["removed"], "passed": got[str(f["n"])],
                     "covered": bool(run & cov), "fully": run <= cov})
    out = {"repo": repo, "lang": conf["lang"], "all": got.get("all"), "all_lines": less("all"), "every": got.get("every"), "every_lines": less("every"), "unsteady": got.get("unsteady"), "new": conf.get("new", False),
           "lines": int(re.search(r"lines of (\d+)", (fixed / "each.log").read_text())[1]) if (fixed / "each.log").exists() else None, "fixes": rows}
    (ENV / "res" / f"{repo}.json").write_text(json.dumps(out, indent=1))
    show(out)


def show(o):
    for name, how, some in (("", "all", [f for f in o["fixes"] if f["likely"]]), ("  --all", "every", o["fixes"])):
        c = [f for f in some if f["covered"]]
        print(f"{o['repo'] + name:42} | {len(some)} proposed, "
              f"{sum(f['passed'] for f in c)} passed, {sum(not f['passed'] for f in c)} failed, "
              f"{len(some) - len(c)} not covered ({sum(not f['passed'] for f in some if not f['covered'])} of them fail) | "
              f"together {o[how]} -{o[how + '_lines']} of {o['lines']} lines", flush=True)
    if o.get("unsteady"):
        print("     passed at the second try:", o["unsteady"])
    for f in o["fixes"]:
        if not f["passed"]:
            print("     FAILED", f["n"], f["kind"], f["why"], "" if f["covered"] else "(not covered)")


if __name__ == "__main__":
    args = sys.argv[1:]
    if args[:1] == ["again"]:
        for repo in args[1:]:
            summary(repo)
    elif args[:1] == ["report"]:
        # A folder of <repo>.json, here or one folder down (the artifacts of the workflow).
        at = pathlib.Path(args[1]) if args[1:] else ENV / "res"
        all_ = [json.loads(f.read_text()) for f in sorted({*at.glob("*.json"), *at.glob("*/*__*.json")})]
        for title, how, told in (("sci fix --apply", "all", lambda f: f["likely"]), ("sci fix --apply --all", "every", lambda f: True)):
            table = collections.defaultdict(lambda: [0] * 10)
            for o in all_:
                some = [f for f in o["fixes"] if told(f)]
                c = [f for f in some if f["covered"]]
                # At most CAP of one repository, or it would speak for its language.
                few = random.Random(4).sample(c, min(CAP, len(c)))
                row = [1, len(some), sum(f["passed"] for f in c), sum(not f["passed"] for f in c), len(some) - len(c), bool(o[how]), o[how + "_lines"], o["lines"],
                       sum(f["passed"] for f in few), sum(not f["passed"] for f in few)]
                for t in (table[o["lang"]], table["~ all"]):
                    t[:] = [a + b for a, b in zip(t, row)]
            print(f"{title}\nlanguage    repos proposed passed failed uncovered together-pass lines-less of-lines   share  capped: passed failed")
            for lang, t in sorted(table.items()):
                print(f"{lang:12}" + " ".join(f"{n:7}" for n in t[:8]) + f"  {100 * t[6] / max(t[7], 1):.2f} %  {t[8]:7} {t[9]:7}")
    else:
        for repo in REPOS if args == ["all"] else args:
            measure(repo)
