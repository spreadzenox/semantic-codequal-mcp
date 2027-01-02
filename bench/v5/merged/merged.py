"""merged.py <out> <name> <owner/name>: the commits of a repository that make one function of two or more, told by the code alone,
and, with FAMILIES and SCI set, what `sci duplicates --list` and `sci audit` say of the repository just before. RULE.md. Runs nothing of theirs."""
import collections
import difflib
import hashlib
import json
import lzma
import os
import re
import shutil
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from helpers.mine import ENDS, FOREIGN, HERE, Git, S, called, can_mean, defined, family, functions, in_tests, is_test, lines, parse, text

COMMITS, FAMILIES, EACH, LIKE = 4, 3, 400, .4
ENV = dict(os.environ, GIT_NO_LAZY_FETCH="1", GIT_TERMINAL_PROMPT="0")
WORD = re.compile(r"[A-Za-z_$][\w$]*")
AGENT = re.compile(r"(co-authored-by|generated (with|by)|assisted-by)[^\n]*(claude|copilot|cursor|codex|devin|aider|gemini|opencode|amp\b|jules|windsurf|openhands|\bagent)", re.I)
# What lets a folder act by itself, or speak to a program that opens it.
ACTS = (".claude", ".mcp.json", ".codex", ".gemini", ".agents", ".opencode", "opencode.json", ".cursor", ".vscode", "CLAUDE.md")
ours = lambda p: S.language(p) and not is_test(p) and not FOREIGN.intersection(p.split("/")[:-1])
stem = lambda p: p.rsplit("/", 1)[-1].rsplit(".", 1)[0]
sha = lambda s: hashlib.sha256(s.encode("utf-8", "replace")).hexdigest()


def candidates(git):
    """The commits that take away four lines or more in one go and put less in their place, with something written too."""
    globs = [g for v in ENDS.values() for g in v]
    p = subprocess.Popen(["git", "-C", git.folder, "log", "--no-merges", "-n", "15000", "-p", "-U0", "--no-color", "--no-ext-diff", "--no-renames",
                          "--format=%x01%H %P %x02%ct", "--", *globs], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=ENV)
    out, commit, good, path, gone, come, wrote, number, t0 = [], None, False, None, 0, 0, 0, 0, time.time()

    def hunk():
        return bool(path) and gone >= 4 and 2 * come <= gone
    for raw in p.stdout:
        first = raw[:1]
        if first == b"\x01":
            good = good or hunk()
            if commit and good and wrote:
                out.append(commit)
            head, _, date = raw[1:].decode().partition("\x02")
            ids = head.split()
            commit, good, path, gone, come, wrote = (ids[0], ids[1], int(date)) if len(ids) == 2 else None, False, None, 0, 0, 0
            number += 1
            if time.time() - t0 > 150:
                p.kill()
                break
        elif raw.startswith(b"diff --git "):
            good, gone, come = good or hunk(), 0, 0
            q = raw.rstrip(b"\n").rpartition(b" b/")[2].decode("utf-8", "surrogateescape")
            path = q if ours(q) else None
        elif raw.startswith(b"@@"):
            good, gone, come = good or hunk(), 0, 0
        elif path and first == b"-" and not raw.startswith(b"--- "):
            gone += 1
        elif path and first == b"+" and not raw.startswith(b"+++ "):
            come += 1
            wrote += 1
    if commit and (good or hunk()) and wrote:
        out.append(commit)
    p.stdout.close()
    p.wait()
    return number, out


class Side:
    """The functions of the changed files at one commit."""

    def __init__(self, git, at, paths):
        self.at, self.files, self.texts, self.several = at, {}, {}, set()
        for p in paths:
            data = git.blob(f"{at}:{p}")
            root = parse(p, data)
            if root is None:
                continue
            self.texts[p] = data.decode("utf-8", "replace")
            many = collections.defaultdict(list)
            for n, node in functions(p, root):
                many[".".join([*S._scope(node), n])].append((n, node))
            self.files[p] = {k: Function(p, k, *v[0]) for k, v in many.items() if len(v) == 1 and not in_tests(v[0][1])}
            self.several.update((p, k) for k, v in many.items() if len(v) > 1)


class Function:
    def __init__(self, path, key, name, node):
        self.path, self.key, self.name, self.node, self._body, self._words = path, key, name, node, None, None

    @property
    def body(self):
        self._body = self._body or S.Body(self.node, self.name)
        return self._body

    @property
    def words(self):
        self._words = self._words or collections.Counter(WORD.findall(text(self.node)))
        return self._words

    def large(self):
        return lines(self.node) >= 4 and self.body.size >= 25

    def said(self, **more):
        return dict(path=self.path, name=self.key, first=self.node.start_point[0] + 1, last=self.node.end_point[0] + 1, tokens=self.body.size, code=text(self.node)[:6000], **more)


def owns(t, on):
    """Whether what a call is made on may be the holder of the function."""
    last = re.split(r"\.|::|->", on)[-1].strip("*&( ")
    holders = {*S._scope(t.node), stem(t.path), *t.path.split("/")[:-1]}
    return not last or last in HERE or last.lower() in {h.lower() for h in holders} or last[:1].islower()


def swapped(a, b, was, now, least=.6):
    """Whether a line of `a` that names one thing gives way to a line of `b` that names the other and says nearly the same otherwise."""
    mask = lambda text, other, name: [re.sub(r"\s+", "", re.sub(rf"(?<![\w$]){re.escape(name)}(?![\w$])", "§", l)) for l in set(text) - set(other) if re.search(rf"(?<![\w$]){re.escape(name)}(?![\w$])", l)][:40]
    return any(difflib.SequenceMatcher(None, x, y, autojunk=False).ratio() >= least for y in mask(b, a, now) for x in mask(a, b, was))


def like(a, b):
    g, h = a.body.grams, b.body.grams
    return 2 * len(g & h) / max(1, len(g) + len(h))


def families(git, commit, parent):
    raw = [l.split("\t") for l in git.run("diff-tree", "-r", "--raw", "--no-renames", "--no-abbrev", parent, commit).splitlines()]
    code = [(r[0].split()[4], r[1]) for r in raw if len(r) == 2 and ours(r[1])]
    if not code or len(code) > 40:
        return []
    old, new = Side(git, parent, [p for m, p in code if m != "A"]), Side(git, commit, [p for m, p in code if m != "D"])
    dropped = {p for m, p in code if m == "D"}
    cache, asked = {}, [0]

    def named(name, path, but=None):
        """The functions of that name after the commit that the file can mean."""
        key = name, family(path)
        if key not in cache:
            here = [f for p, fs in new.files.items() if family(p) == family(path) for f in fs.values() if f.name == name]
            if not here and asked[0] < 12:
                asked[0] += 1
                here = [Function(p, ".".join([*S._scope(node), name]), name, node) for p, node in defined(git, commit, name, path, None, {}) or ()]
            cache[key] = here
        words = set(WORD.findall(old.texts.get(path, "") + " " + new.texts.get(path, "")))
        own = [f for f in cache[key] if f.path == path]
        if own and name != but:
            return own
        return [f for f in cache[key] if path not in new.texts or can_mean(path, words, f.path, name)]

    def before(f):
        """The target as it was before, or nothing when the commit made it."""
        if f.path in old.files:
            return old.files[f.path].get(f.key)
        return None if f.path in new.files else f

    def stands(f):
        scope = S._scope(f.node)
        return not scope or bool(re.search(rf"(class|struct|impl|extension|object|interface|trait|module|enum|func|function|def|fn)\b[^\n;]*(?<![\w$]){re.escape(scope[-1])}(?![\w$])", new.texts[f.path]))

    def taken(f, t):
        """Whether what named the class of a method names the class of the other one instead, in a line that says the same."""
        a, b = (S._scope(f.node) or [""])[-1], (S._scope(t.node) or [""])[-1]
        return bool(a and b) and a != b and any(swapped(old.texts[q].splitlines(), new.texts[q].splitlines(), a, b, .8) for q in new.texts if q in old.texts and q not in (f.path, t.path))

    def imported(f, t):
        """Whether a changed file that took the function from its file takes it from the other one."""
        for q in new.texts:
            if q in old.texts and q not in (f.path, t.path):
                a, b = old.texts[q].splitlines(), new.texts[q].splitlines()
                if S._scope(f.node):
                    if taken(f, t):
                        return q
                    continue
                last = lambda p: stem(p) if stem(p) not in ("index", "mod", "__init__", "lib") else p.split("/")[-2] if "/" in p else stem(p)
                x, y = last(f.path), last(t.path)
                if x == y:
                    x, y = f.path.split("/")[-2:-1] or [""], t.path.split("/")[-2:-1] or [""]
                    x, y = x[0], y[0]
                gone, come = [l for l in set(a) - set(b) if x in l], [l for l in set(b) - set(a) if y in l]
                if x and y and x != y and f.name in old.texts[q] and f.name in new.texts[q] and (any(f.name in l for l in gone) and any(f.name in l for l in come) or swapped(gone, come, x, y, .8)):
                    return q
        return None
    held = collections.Counter(f.body.same for fs in old.files.values() for f in fs.values())
    after = collections.defaultdict(list)
    for fs in new.files.values():
        for f in fs.values():
            after[f.body.same].append(f)
    goes, tried = collections.defaultdict(list), 0
    for path, fs in old.files.items():
        for key, f in fs.items():
            now = new.files.get(path, {}).get(key)
            if now is not None and now.node.text == f.node.text or (path, key) in new.several or path not in new.files and path not in dropped or not f.large():
                continue
            tried += 1
            if tried > 120:
                break
            found = {}
            if now is not None:
                if 2 * now.body.size <= f.body.size:
                    calls, had, lost = called([now.node]), called([f.node]), f.body.grams - now.body.grams
                    for name in [n for n in calls if n not in had and len(n) > 2]:
                        for t in named(name, path, f.name):
                            if (t.path, t.key) != (path, key) and owns(t, calls[name][0]) and 2 * len(lost & ((before(t) or t).body.grams | t.body.grams)) >= len(lost):
                                found[t.path, t.key] = t, "call", text(now.node)[:3000]
            else:
                # The same name elsewhere: the file still names it, or who imported it from here imports it from there.
                still = path in new.texts and re.search(rf"(?<![\w$]){re.escape(f.name)}(?![\w$])", new.texts[path])
                for t in named(f.name, path, f.name):
                    if (t.path, t.key) == (path, key):
                        continue
                    # A method that went with its class went to nobody, unless what named the class names the other one.
                    near = [x for x in S._scope(t.node)[-1:] if x not in S._scope(f.node)] if S._scope(f.node) else []
                    if still and (stands(f) and all(x in WORD.findall(new.texts[path]) for x in near) or taken(f, t)):
                        found[t.path, t.key] = t, "same name", ""
                        continue
                    q = imported(f, t)
                    if q:
                        found[t.path, t.key] = t, "imported from there", q
                for q, gs in old.files.items():
                    for k, g in gs.items():
                        h = new.files.get(q, {}).get(k)
                        if h is None or f.name not in g.words or f.name in h.words:
                            continue
                        for name in [n for n in h.words if h.words[n] > g.words[n] and len(n) > 2][:12]:
                            for t in named(name, q):
                                sure = like(f, before(t) or t) >= .6 or swapped(text(g.node).splitlines(), text(h.node).splitlines(), f.name, t.name)
                                if (t.path, t.key) not in ((path, key), (q, k)) and sure:
                                    found.setdefault((t.path, t.key), (t, "called instead", f"{q} {k}"))
            best = None
            for (p, k), (t, how, seen) in found.items():
                was = before(t)
                # What was a call of it already repeated nothing; what is itself a call now is not where the work is done.
                if t.name in called([f.node]) and t.name != f.name or was and 2 * t.body.size <= was.body.size:
                    continue
                alike = like(f, was or t)
                if alike >= LIKE and t.name not in ("constructor", "__init__", "init", "main") and (best is None or alike > best[0]):
                    best = alike, t, was, how, seen
            if best is None:
                continue
            moved = [g for g in after[f.body.same] if (g.path, g.key) != (best[1].path, best[1].key)]
            if now is None and len(moved) > held[f.body.same] - 1:
                continue
            goes[best[1].path, best[1].key].append((f, *best))
    out = []
    for all_ in goes.values():
        t, was = all_[0][2], all_[0][3]
        if was is not None and not was.large():
            continue
        # Each was a near copy of another one before the commit.
        bodies = [x[0] for x in all_] + ([was] if was is not None else [])
        all_ = [x for x in all_ if any(like(x[0], b) >= LIKE for b in bodies if b is not x[0])]
        if len(all_) + (was is not None) < 2:
            continue
        places = [f.said(how=how, seen=seen, like=round(alike, 3)) for f, alike, _, _, how, seen in all_] + ([was.said(how="kept", like=1.)] if was is not None else [])
        out.append(dict(places=places, target=t.said(made=was is None), like=min(p["like"] for p in places)))
    return sorted(out, key=lambda f: sha(f["target"]["path"] + f["target"]["name"]))[:FAMILIES]


def lists(git, parent, name):
    """What sci says of the repository at a commit."""
    w, home = f"/tmp/m/{name}.tree", f"/tmp/m/{name}.home"
    out = {}
    try:
        shutil.rmtree(w, ignore_errors=True)
        os.makedirs(w), os.makedirs(home, exist_ok=True)
        if subprocess.run(f"git -C {git.folder} archive {parent} | tar x -C {w}", shell=True, capture_output=True, timeout=300, env=ENV).returncode:
            return dict(failed="archive")
        for l in ACTS:
            shutil.rmtree(f"{w}/{l}", ignore_errors=True)
            if os.path.lexists(f"{w}/{l}"):
                os.remove(f"{w}/{l}")
        subprocess.run("git init -q . && git add -A -f . && git -c user.name=a -c user.email=a@example.com commit -qm a", shell=True, cwd=w, capture_output=True, timeout=300, env=ENV)
        env, t = dict(ENV, HOME=home), time.time()
        r = subprocess.run([os.environ["LISTED"], "sort", w], capture_output=True, text=True, errors="replace", timeout=420, env=env)
        if r.returncode:
            return dict(failed="list: " + r.stderr[-200:])
        rows = [json.loads(l) for l in r.stdout.split("\n") if l]
        slim = lambda ps: [[p["path"], p["name"], *p["lines"]] for p in ps]
        out["list"] = [dict({k: v for k, v in e.items() if k not in ("repo", "places", "also", "shares")}, places=slim(e["places"]), also=slim(e.get("also", ()))) for e in rows]
        out["took"] = round(time.time() - t, 1)
        for way in ("", "--all"):
            r = subprocess.run([os.environ["SCI"], "audit", "--json", "--repo", w, "--limit", "200", *way.split()], capture_output=True, text=True, errors="replace", timeout=420, env=env)
            if r.returncode or not r.stdout.startswith("{"):
                out["audit" + way] = None
                continue
            out["audit" + way] = [{k: p.get(k) for k in ("kind", "at", "also", "held")} for p in json.loads(r.stdout).get("problems", ())]
        return out
    except subprocess.TimeoutExpired:
        return dict(out, failed="time")
    finally:
        shutil.rmtree(w, ignore_errors=True)
        shutil.rmtree(home, ignore_errors=True)


def one(out, name, repo):
    t0, folder = time.time(), f"/tmp/m/{name}"
    os.makedirs("/tmp/m", exist_ok=True)
    subprocess.run(["git", "clone", "-q", "--bare", "--single-branch", f"https://github.com/{repo}", folder], capture_output=True, timeout=420, env=ENV)
    git = Git(folder)
    number, found = candidates(git)
    rows, read = [], 0
    for commit, parent, at in sorted(found, key=lambda c: sha(c[0])):
        if len(rows) >= COMMITS or time.time() - t0 > EACH:
            break
        read += 1
        got = families(git, commit, parent)
        if not got:
            continue
        old10 = git.run("rev-parse", "--verify", "-q", parent + "~10").strip()
        for f in got:
            sides = Side(git, old10, {p["path"] for p in f["places"]}).files if old10 else {}
            f["old"] = all(p["name"] in sides.get(p["path"], ()) for p in f["places"])
        rows.append(dict(repo=repo, commit=commit, parent=parent, at=at, agent=bool(AGENT.search(git.run("log", "-1", "--format=%B%n%an", commit))), families=got))
    mined = time.time() - t0
    if "LISTED" in os.environ:
        for r in rows:
            r.update(lists(git, r["parent"], name))
    if rows:
        with lzma.open(f"{out}/{name}.jsonl.xz", "wt") as o:
            o.writelines(json.dumps(r) + "\n" for r in rows)
    if git.batch:
        git.batch.kill()
    shutil.rmtree(folder, ignore_errors=True)
    failed = [r["failed"][:60] for r in rows if r.get("failed")]
    return name, f"{number} commits, {len(found)} seen, {read} read, {len(rows)} kept, {sum(len(r['families']) for r in rows)} families, failed {failed}, {mined:.0f} + {time.time() - t0 - mined:.0f} s"


if __name__ == "__main__":
    out, name, repo = sys.argv[1:4]
    os.makedirs(out, exist_ok=True)
    try:
        print(*one(out, name, repo), flush=True)
    except Exception as e:
        for end in ("", ".tree", ".home"):
            shutil.rmtree(f"/tmp/m/{name}{end}", ignore_errors=True)
        print(name, f"failed {type(e).__name__} {str(e)[:160]}", flush=True)
