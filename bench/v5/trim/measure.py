#!/usr/bin/env python3
"""Does a project still build, type-check and pass its tests without what `sci unused` takes out?

    REPAIR_ENV=<empty folder> [AGENTS=agents.json] measure.py <sci> <out> <repo of ../../v4/repair/repos.json or of agents.json>...
    measure.py report <out>...

One removal is one thing that sci says unused, with all that falls with it. All
are taken out at once, in a container without network; when something breaks,
the removals are cut in two until each cause is alone. A removal is right when
nothing fails that did not fail before: the build, the tests, and what the
checker of the language says of the whole project (CHECK), its lines left out.
"""
import collections, json, os, pathlib, re, shlex, shutil, subprocess, sys

HERE = pathlib.Path(__file__).parent
V4 = HERE.parent.parent / "v4/repair"
sys.path.insert(0, str(V4))
import importlib.util  # noqa: E402
import setup  # noqa: E402

# That of the corrections has the same name.
_spec = importlib.util.spec_from_file_location("v4measure", V4 / "measure.py")
measure = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(measure)

TSC = """for c in $(find . -name tsconfig.json -not -path '*/node_modules/*' | head -12); do npx --no-install tsc --noEmit --pretty false -p $c; done
npx --no-install tsc --noEmit --pretty false --allowJs --checkJs --skipLibCheck --jsx preserve --module esnext --moduleResolution bundler --target esnext --types node $(git ls-files 2>/dev/null | grep -E '\\.(ts|tsx|js|mjs|jsx)$' | grep -v '\\.d\\.ts$' | head -1500)"""
CHECK = {
    "go": "go build ./... ; go vet ./... ; true",
    "rust": "export CARGO_HOME=/deps/rust CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0; cargo check --keep-going --offline --workspace --all-targets --all-features --message-format short || cargo check --keep-going --offline --workspace --all-targets --message-format short",
    "ts": TSC, "js": TSC,
    "python": "python -m mypy --version >/dev/null && python -m mypy --cache-dir=/tmp/mypy --ignore-missing-imports --check-untyped-defs --no-error-summary --explicit-package-bases --namespace-packages --exclude '(^|/)(docs?|examples?|build)/' . ; python -m pyflakes .",
    "c": "ninja -C /b -t deps | sed 's/^/DEP /'", "cpp": "ninja -C /b -t deps | sed 's/^/DEP /'",
}
SAYS = {
    "go": r"^\S+\.go:\d+:\d+: .*|^vet: .*",
    "rust": r"^\S+\.rs:\d+:\d+: error.*|^error.*",
    "ts": r"^\S+\(\d+,\d+\): error .*", "js": r"^\S+\(\d+,\d+\): error .*",
    "python": r"^\S+\.py:\d+(?::\d+)?: .*(?:error|undefined name|syntax).*",
}


def sh(*cmd, **more):
    return subprocess.run([str(c) for c in cmd], **more)


def ask(sci, folder, *args):
    out = sh(sci, "--repo", folder, "unused", *args, "--json", capture_output=True, text=True, timeout=1200)
    if out.returncode > 1 or not out.stdout:
        raise RuntimeError(out.stderr[-400:])
    return json.loads(out.stdout)


ENV = measure.ENV


class Box(measure.Box):
    lang = None

    def said(self, name):
        """What the checker says, without line numbers."""
        if self.lang not in CHECK:
            return set()
        self.sh("cd /w; " + CHECK[self.lang], f"{name}.check", 900)
        text = (self.res / f"{name}.check.log").read_text(errors="replace")
        if self.lang in ("c", "cpp"):
            return set()
        return {re.sub(r"[:(]\d+[:,]?\d*\)?", "", m.group(0)) for m in re.finditer(SAYS[self.lang], text, re.M)}

    def look(self, name, gone=()):
        """The files of the variant put in, tested, the old ones put back."""
        at = measure.ENV / "var" / self.repo / name
        files = [str(f.relative_to(at)) for f in at.rglob("*") if f.is_file()] if at.exists() else []
        put = "".join(f"cat {shlex.quote(f'/variants/{name}/{f}')} > {shlex.quote(f)}; " for f in files) + "".join(f"rm {shlex.quote(f)}; " for f in gone)
        back = "".join(f"cat {shlex.quote('/src/' + f)} > {shlex.quote(f)}; " for f in [*files, *gone])
        self.sh(f"cd /w; {put}", "put")
        code = self.sh(f"cd /w; ( {self.conf['test']} )", name, 900)
        said = self.said(name)
        self.sh(f"cd /w; {back}", "back")
        return measure.passes(self.repo, name, code), said


def one(sci, out, repo):
    env, conf = measure.ENV, dict(measure.REPOS[repo])
    at, result = env / "work" / repo, {"repo": repo, "lang": conf["lang"]}
    at.mkdir(parents=True)
    git = ["git", "-C", at]
    sh(*git, "init", "-q", check=True)
    sh(*git, "fetch", "-q", "--depth", "1", conf.get("from") or f"https://github.com/{repo.removeprefix('php_').replace('__', '/', 1)}", conf.get("commit", "HEAD"), check=True)
    sh(*git, "checkout", "-q", "FETCH_HEAD", check=True)
    # Its own settings of git may ask for other programs.
    clean = env / "clean" / repo
    clean.parent.mkdir(exist_ok=True)
    sh("cp", "-r", at, clean, check=True)
    shutil.rmtree(at / ".git")
    if "patch" in conf:
        sh("sh", "-c", conf["patch"], cwd=at, check=True)
    answer = ask(sci, clean, "--patch")
    tops = [g for g in answer["gone"] if not g["fell"]]
    result |= {"gone": answer["gone"], "kept": answer["kept"], "removes": answer["removes"], "files": answer["files"]}
    (out / f"{repo}.diff").write_text(answer["diff"])
    # What tests alone use, and these tests: counted apart.
    more = ask(sci, clean, "--patch", "--tests")
    # Asked alone, what only falls with another is not taken out: nothing would be measured.
    tested = [g for g in more["gone"] if g.get("tests") and not g["fell"]]
    result |= {"tested": tested, "tested_kept": len([k for k in more["kept"] if k["why"].startswith("only tests use")])}
    (out / f"{repo}.tests.diff").write_text(more["diff"])
    done = lambda how: (result.update(how), (out / f"{repo}.json").write_text(json.dumps(result, indent=1)))
    done({"state": "found"})
    if not tops and not tested:
        return done({"state": "nothing to remove"})
    setup_deps(repo, conf, at)

    def variant(name, ids, *how):
        folder = env / "var" / repo / name
        shutil.rmtree(folder, ignore_errors=True)
        folder.mkdir(parents=True)
        copy = env / "copy"
        shutil.rmtree(copy, ignore_errors=True)
        sh("cp", "-r", clean, copy, check=True)
        made = {g["id"] for g in ask(sci, copy, "--apply", *how, *[a for i in ids for a in ("--only", i)])["gone"]}
        gone = []
        for line in sh("git", "-C", copy, "status", "--porcelain", "-z", "--no-renames", capture_output=True, text=True).stdout.split("\0"):
            path = line[3:]
            if line[:2].strip() == "D":
                gone.append(path)
            elif line and not path.startswith(".sci"):
                (folder / path).parent.mkdir(parents=True, exist_ok=True)
                new = (copy / path).read_bytes()
                # The settings of the measure changed this file: only code is taken out of the others.
                assert (at / path).read_bytes() == (clean / path).read_bytes(), path
                (folder / path).write_bytes(new)
        # Nothing changed: the tests would pass, and say nothing.
        return gone, made if gone or any(folder.iterdir()) else set()

    (env / "var" / repo).mkdir(parents=True, exist_ok=True)
    Box.lang = conf["lang"]
    box = Box(repo, conf)
    unsteady = []
    try:
        ok, before = box.look("base")
        # No tests that run: what the compiler or the checker says is all there is, and it is counted apart.
        alone = not ok
        if alone:
            if conf["lang"] not in CHECK or conf["lang"] in ("c", "cpp"):
                return done({"state": "its own tests do not run"})
            result["alone"] = True
        if not alone and (box.res / "base.log").exists() and measure.failed(repo, "base"):
            # Some fail one time in two: what fails in either run did so before.
            shutil.copy(box.res / "base.log", box.res / "first.log")
            _, said = box.look("base")
            before |= said
            with open(box.res / "base.log", "a") as log:
                log.write("\n" + (box.res / "first.log").read_text(errors="replace"))
        done({"checker": len(before)})

        def judge(some, right, bad, *how):
            name = "-".join(how) + some[0]["id"] + (f"-and-{len(some) - 1}" if len(some) > 1 else "")
            gone, made = variant(name, [g["id"] for g in some], *how)
            result.setdefault("unmade", []).extend(g["id"] for g in some if g["id"] not in made)
            some = [g for g in some if g["id"] in made]
            if not some:
                return done({"state": "stopped before the end"})
            ok, said = box.look(name, gone)
            more, ok = sorted(said - before), ok or alone
            if not ok and len(some) == 1:
                again, _ = box.look(name, gone)
                if again:
                    unsteady.append(some[0]["id"])
                ok = again
            if ok and not more:
                right.extend(g["id"] for g in some)
            elif len(some) == 1:
                bad[some[0]["id"]] = {"tests": ok, "says": more[:6]}
                for log in (box.res / f"{name}.log", box.res / f"{name}.check.log"):
                    (out / f"{repo}.{log.name}").write_bytes(log.read_bytes()[-20000:] if log.exists() else b"")
            else:
                judge(some[: len(some) // 2], right, bad, *how)
                judge(some[len(some) // 2:], right, bad, *how)
            done({"tested_bad" if how else "bad": bad, "tested_right" if how else "right": right, "unsteady": unsteady, "state": "stopped before the end"})

        if tops:
            judge(tops, [], {})
        if tested:
            judge(tested, [], {}, "--tests")
        if conf["lang"] in ("c", "cpp"):
            text = (box.res / "base.check.log").read_text(errors="replace")
            built = {pathlib.PurePosixPath(l[4:].strip()).name for l in text.splitlines() if l.startswith("DEP ")}
            done({"unbuilt": [g["id"] for g in tops if pathlib.PurePosixPath(g["path"]).name not in built]})
        done({"state": "judged"})
    finally:
        box.close()
        (out / f"{repo}.base.log").write_bytes((box.res / "base.log").read_bytes()[-6000:] if (box.res / "base.log").exists() else b"")


def setup_deps(repo, conf, at):
    """The part of setup.py that fetches."""
    env = measure.ENV
    for d in ("deps", "go", "rust", "ruby", "nuget", "php"):
        (env / d).mkdir(parents=True, exist_ok=True)
    images = dict(setup.IMAGES)
    images["sci-repair-python"] += "RUN pip install -q mypy pyflakes\n"
    if conf["image"] in images:
        sh("docker", "build", "-q", "-t", conf["image"], "-", input=images[conf["image"]].encode(), check=True)
    image, fetch = conf["image"], conf.get("fetch")
    if fetch == "bundle":
        shutil.copytree(V4 / "ruby", env / "ruby/set", dirs_exist_ok=True)
        image, fetch = "ruby:3.4", "cd /deps/ruby/set && BUNDLE_PATH=/deps/ruby/gems bundle install -j4"
    if fetch:
        mounts = [x for v in conf.get("mounts", []) if v != "go:/deps" for x in ("-v", f"{env}/{v}")]
        sh("docker", "run", "--rm", "--user", "0", "-e", "HOME=/tmp", *mounts, "-v", f"{env}/go:/deps/go", "-v", f"{at}:/w", "-w", "/w", "--entrypoint", "sh", image, "-c", fetch, check=True)
        sh("sudo", "chown", "-R", str(os.getuid()), env, check=True)


def clear():
    """The next one needs the room."""
    for part in ("work", "clean", "var", "copy", "asked", "told", "res", "deps", "rust", "nuget", "go"):
        sh("sudo", "rm", "-rf", ENV / part)
    sh("sh", "-c", "docker ps -aq | xargs -r docker rm -f > /dev/null; df -h / | tail -1")


def first(repo, conf, at):
    """Do its own tests pass, once installed?"""
    conf = {"commit": None} | conf
    setup_deps(repo, conf, at)
    measure.REPOS[repo] = conf
    (ENV / "var" / repo).mkdir(parents=True, exist_ok=True)
    box = Box(repo, conf)
    try:
        code = box.sh(f"cd /w; ( {conf['test']} )", "base", 900)
        if code:
            print((box.res / "base.log").read_text(errors="replace")[-600:], flush=True)
        return "passes" if code == 0 else f"tests end with {code}"
    finally:
        box.close()


# What the build or the checker of each kind of project reads. A page in TypeScript
# beside a program in Rust passes whatever is taken out of it: that says nothing.
READ = {"rust": ".rs", "go": ".go", "python": ".py .pyi", "ruby": ".rb", "csharp": ".cs", "c": ".c .h", "cpp": ".c .h .cc .cpp .cxx .hpp .hh", "ts": ".ts .tsx .js .jsx .mjs .cjs .mts .cts .vue .svelte .astro"}


def unread(result):
    gone = result.get("gone", []) + result.get("tested", [])
    return {g["id"] for g in gone if pathlib.PurePosixPath(g["path"]).suffix not in READ[result["lang"]].split()} | set(result.get("unbuilt", []))


def report(folders):
    table = collections.defaultdict(collections.Counter)
    for f in sorted(p for d in folders for p in pathlib.Path(d).glob("*__*.json")):
        r = json.loads(f.read_text())
        out = unread(r)
        right, bad, state = len([i for i in r.get("right", []) if i not in out]), r.get("bad", {}), r["state"]
        silent = len(r.get("right", [])) - right
        names = {g["id"]: g for g in r.get("gone", [])}
        if right or bad or silent:
            for t in (table["checked, not tested: " + r["lang"]], table["~ checked, not tested"]) if r.get("alone") else (table[r["lang"]], table["~ all"]):
                t.update(repositories=bool(right or bad), right=right, broken=len(bad), lines=r["removes"], unbuilt=silent)
        print(f"{r['repo']:42} {r['lang']:7} {right:4} right {len(bad):3} broken  -{r.get('removes', 0)} lines, {len(r.get('kept', []))} kept  {'' if state == 'judged' else state}{', by its checker alone' if r.get('alone') else ''}")
        if silent:
            print(f"      {silent} in files that the build does not read: not counted")
        with_tests = len([i for i in r.get("tested_right", []) if i not in out]), len(r.get("tested_bad", {}))
        if any(with_tests) or r.get("tested_kept"):
            print(f"      with their tests: {with_tests[0]} right, {with_tests[1]} broken, {r.get('tested_kept')} stay for a test shared with other code")
        if r.get("unmade"):
            print(f"      {len(set(r['unmade']))} asked for and not made: not counted")
        if any(with_tests):
            for t in (table["~ with tests"],):
                t.update(repositories=1, right=with_tests[0], broken=with_tests[1])
        names |= {g["id"]: g for g in r.get("tested", [])}
        for i, b in {**bad, **r.get("tested_bad", {})}.items():
            g = names[i]
            print(f"      {g['path']}:{g['line']} {g['name']} ({g['kind']})  {'tests fail' if not b['tests'] else ''} {b['says'][:2]}")
    for lang, t in sorted(table.items()):
        print(f"{lang:29} {t['repositories']:3} repositories, {t['right']:4} right of {t['right'] + t['broken']:4} = {100 * t['right'] / max(1, t['right'] + t['broken']):.1f} %, -{t['lines']} lines, {t['unbuilt']} more in files that the build does not read, not counted")


if __name__ == "__main__":
    if sys.argv[1] == "report":
        report(sys.argv[2:])
    else:
        sci, out = sys.argv[1], pathlib.Path(sys.argv[2])
        # Those that `draw.py keep` chose, by their names.
        if os.environ.get("AGENTS"):
            measure.REPOS.update(json.loads(pathlib.Path(os.environ["AGENTS"]).read_text()))
        for repo in sys.argv[3:]:
            try:
                one(sci, out, repo)
            except Exception as why:
                at = out / f"{repo}.json"
                was = json.loads(at.read_text()) if at.exists() else {"repo": repo, "lang": measure.REPOS[repo]["lang"]}
                at.write_text(json.dumps(was | {"state": f"stopped: {type(why).__name__}: {str(why)[-300:]}"}, indent=1))
            clear()
        report([out])
