"""mine.py - <out> <name> <owner/name>: in the history of a repository, the places where a few statements
were replaced by a call of a small function that was there before. RULE.md, "The pairs". Reads git only; runs nothing of theirs."""
import collections
import difflib
import gzip
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from past import source as S
from past.repo import FOREIGN, is_test
from tree_sitter import QueryCursor

MOST, EACH = 12, 420
BLOCK = re.compile(r"(^|_)(block|body|statements|statement_list|then|else|compound_statement|do)$")
CALL = re.compile(r"^(call_expression|call|method_invocation|invocation_expression|function_call_expression|member_call_expression|"
                  r"scoped_call_expression|nullsafe_member_call_expression)$")
ARGS = re.compile(r"^(arguments|argument_list|value_arguments|call_suffix)$")
IDENT = re.compile(r"identifier|^name$|^constant$|^variable_name$|^field_expression$")
HERE = {"self", "this", "cls", "Self", "static", "parent", "super", "$this", "@"}
FAMILY = {"javascript": "js", "typescript": "js", "tsx": "js", "c": "c", "cpp": "c"}
ENDS = collections.defaultdict(list)
for end, lang in S.LANGUAGE.items():
    ENDS[FAMILY.get(lang, lang)].append("*" + end)
family = lambda path: FAMILY.get(S.language(path), S.language(path))
text = lambda n: n.text.decode("utf-8", "replace")
lines = lambda n: n.end_point[0] - n.start_point[0] + 1
tight = lambda t: re.sub(r"\s+", "", t)


class Git:
    def __init__(self, folder):
        self.folder, self.batch, self.trees = folder, None, {}

    def run(self, *a, timeout=240):
        return subprocess.run(["git", "-C", self.folder, *a], capture_output=True, timeout=timeout, env=dict(os.environ, GIT_NO_LAZY_FETCH="1")).stdout.decode("utf-8", "replace")

    def blob(self, what):
        if self.batch is None:
            self.batch = subprocess.Popen(["git", "-C", self.folder, "cat-file", "--batch"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                          env=dict(os.environ, GIT_NO_LAZY_FETCH="1"))
        self.batch.stdin.write(what.encode("utf-8", "surrogateescape") + b"\n")
        self.batch.stdin.flush()
        head = self.batch.stdout.readline().split()
        if len(head) != 3 or not head[2].isdigit():
            return None
        data = self.batch.stdout.read(int(head[2]))
        self.batch.stdout.read(1)
        return data


def parse(path, data):
    if not data or len(data) > 600_000 or b"\0" in data[:8000] or len(data) > 300 * (data.count(b"\n") + 20):
        return None
    return S.grammar(S.language(path))[0].parse(data).root_node


def functions(path, root):
    out = []
    for node in QueryCursor(S.grammar(S.language(path))[1]).captures(root).get("f", ()):
        name = S._own_name(node)
        if name:
            out.append((name, node))
    return out


def blocks(node):
    """The first blocks met under a node; one that only holds another is that other."""
    out, stack = [], list(reversed(node.named_children))
    while stack:
        at = stack.pop()
        if BLOCK.search(at.type) and at.named_child_count:
            while at.named_child_count == 1 and BLOCK.search(at.named_children[0].type):
                at = at.named_children[0]
            out.append(at)
        else:
            stack.extend(reversed(at.named_children))
    return out


statements = lambda b: [c for c in b.named_children if "comment" not in c.type]


def replaced(old, new):
    """Runs of statements of `old` that one of `new` replaces."""
    a, b = blocks(old), blocks(new)
    if len(a) != len(b):
        return
    for x, y in zip(a, b):
        p, q = statements(x), statements(y)
        for how, i, j, k, m in difflib.SequenceMatcher(None, [tight(text(s)) for s in p], [tight(text(s)) for s in q], autojunk=False).get_opcodes():
            if how != "replace":
                continue
            if j - i == m - k and all(s.type == t.type and len(blocks(s)) == len(blocks(t)) > 0 for s, t in zip(p[i:j], q[k:m])):
                for s, t in zip(p[i:j], q[k:m]):
                    yield from replaced(s, t)
            elif m - k == 1:
                yield p[i:j], q[k:m]


def under(nodes, good):
    stack = list(nodes)
    while stack:
        at = stack.pop()
        if good(at):
            yield at
        stack.extend(at.children)


def called(nodes):
    """{name: (what it is called on, names given)} of the calls under some nodes."""
    out = {}
    for c in under(nodes, lambda n: CALL.match(n.type)):
        f = c.child_by_field_name("function") or c.child_by_field_name("name") or c.child_by_field_name("method") or (c.named_children[0] if c.named_child_count else None)
        if f is None:
            continue
        whole = text(f)
        on = c.child_by_field_name("object") or c.child_by_field_name("receiver") or c.child_by_field_name("scope")
        if on is not None and f is not on:
            whole = text(on) + "." + whole
        m = re.match(r"^(.*?)(?:\.|::|->|\?\.|!\.|)([A-Za-z_$][\w$]*[?!]?)(?:<.*>)?$", whole.strip(), re.S)
        if not m:
            continue
        args = c.child_by_field_name("arguments") or next((x for x in c.named_children if ARGS.match(x.type)), None)
        given = set()
        if args is not None:
            for x in under([args], lambda n: n.child_count == 0 and ("identifier" in n.type or n.type in ("name", "constant"))):
                before = x.prev_sibling
                if before is None or text(before) not in (".", "?.", "->", "::"):
                    given.add(text(x))
        out.setdefault(m[2], (m[1].rstrip("?.:->! "), sorted(given)))
    return out


ASSIGNED = re.compile(r"^([^()=]*?[^=!<>:+*/|&()-])\s*(:=|=)(?![=>])", re.S)
KEYWORDS = {"const", "let", "var", "val", "final", "auto", "mut", "static", "public", "private", "readonly", "lateinit", "override", "await", "async", "export"}


def main_call(put, run):
    """The name whose call is all that a statement put in place does, but for what it is assigned to; None when what comes of the run
    is not what comes of the call."""
    whole = text(put)
    given = ASSIGNED.match(whole)
    value = tight(whole[given.end():] if given else whole)
    returns = bool(re.match(r"\s*return\b", whole))
    value = re.sub(r"^(return|co_await|await|yield|try|&mut|&|\*)+", "", value)
    value = re.sub(r"(\.await|[?!;,])+$", "", value)
    was = " ".join(text(s) for s in run)
    if given:
        names = [n for n in re.findall(r"[A-Za-z_$][\w$]*", given[1]) if n not in KEYWORDS]
        if not names or not set(names) & set(re.findall(r"[A-Za-z_$][\w$]*", was)):
            return None
    elif not returns and re.search(r"\breturn\b", was) or returns and "return" not in was:
        return None
    for c in under([put], lambda n: CALL.match(n.type)):
        t = re.sub(r"[?!;,]+$", "", tight(text(c)))
        if len(value) - 2 <= len(t) <= len(value) + 12:
            return next(iter(names_called(c)), None)
    return None


def names_called(c):
    """The name that this very call calls."""
    f = c.child_by_field_name("function") or c.child_by_field_name("name") or c.child_by_field_name("method") or (c.named_children[0] if c.named_child_count else None)
    m = re.search(r"([A-Za-z_$][\w$]*[?!]?)(?:<.*>)?$", text(f).strip(), re.S) if f is not None else None
    return [m[1]] if m else []


def in_tests(node):
    """Inside a module of tests, or marked as one."""
    before = node.prev_named_sibling
    while before is not None and "attribute" in before.type:
        if "test" in text(before):
            return True
        before = before.prev_named_sibling
    while node is not None:
        name = node.child_by_field_name("name") if node.type in ("mod_item", "class_definition", "class_declaration") else None
        if name is not None and re.search(r"(^|_)tests?$|^Test|Tests?$", text(name)):
            return True
        node = node.parent
    return False


def grams(nodes, bound):
    plain, before = [], ""
    for n in nodes:
        for leaf in S._leaves(n):
            t = text(leaf)
            if t == ";":
                continue
            plain.append("§" if t in bound and before not in (".", "?.", "->", "::") else t)
            before = t
    return {tuple(plain[i:i + 3]) for i in range(max(1, len(plain) - 2))}, len(plain)


def defined(git, at, name, path, words, cache):
    """The functions of that name in the repository at a commit, in the files of the same languages; None when it is written everywhere."""
    paths = [l.split(":", 1)[1] for l in git.run("grep", "-lwF", "-e", name, at, "--", *ENDS[family(path)], timeout=90).splitlines() if ":" in l]
    paths = [p for p in paths if not is_test(p) and not FOREIGN.intersection(p.split("/")[:-1])]
    if len(paths) > 120:
        return None
    found = []
    for p in paths:
        key = at, p
        if key not in cache:
            data = git.blob(f"{at}:{p}")
            root = parse(p, data)
            cache[key] = functions(p, root) if root is not None else []
        found += [(p, node) for n, node in cache[key] if n == name and not in_tests(node)]
    return found


def can_mean(path, words, there, name):
    if there == path:
        return True
    lang = S.language(path)
    stem = [w for w in re.split(r"\W+", there.rsplit("/", 1)[-1].rsplit(".", 1)[0]) if w and w not in ("index", "mod", "__init__", "lib")]
    folder = there.rsplit("/", 2)[-2] if "/" in there else ""
    if lang in ("swift", "ruby", "c", "cpp", "php", "csharp"):
        return True
    if family(path) != "js" and lang != "python" and there.rsplit("/", 1)[0] == path.rsplit("/", 1)[0]:
        return True
    return all(w in words for w in stem) if stem else folder in words


def candidates(git):
    """(commit, parent, date, path) of the changes where a longer run of lines gives way to a shorter one that calls something."""
    out, commit, path, gone, come = {}, None, None, [], []
    globs = [g for v in ENDS.values() for g in v]
    p = subprocess.Popen(["git", "-C", git.folder, "log", "--no-merges", "-n", "15000", "-p", "-U0", "--no-color", "--no-ext-diff", "--no-renames", "--diff-filter=M",
                          "--format=%x01%H %P %x02%ct", "--", *globs], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=dict(os.environ, GIT_NO_LAZY_FETCH="1"))
    number, t0 = 0, time.time()

    def close():
        if path and commit and 2 <= len(gone) and come and len(come) < len(gone) <= 60:
            new = set(re.findall(rb"([A-Za-z_$][\w$]*[?!]?)\s*(?:<[^()]*>)?\(", b"\n".join(come))) - set(re.findall(rb"[A-Za-z_$][\w$]*[?!]?", b"\n".join(gone)))
            if new:
                out[commit[0], path] = commit
    for raw in p.stdout:
        first = raw[:1]
        if first == b"\x01":
            close(); gone, come, path = [], [], None
            head, _, date = raw[1:].decode().partition("\x02")
            ids = head.split()
            number += 1
            commit = (ids[0], ids[1], int(date)) if len(ids) == 2 else None
            if time.time() - t0 > 150:
                p.kill()
                break
        elif raw.startswith(b"--- "):
            close(); gone, come = [], []
            path = None
            if raw.startswith(b"--- a/"):
                q = raw[6:].rstrip(b"\n").rstrip(b"\t").decode("utf-8", "surrogateescape")
                if S.language(q) and not is_test(q) and not FOREIGN.intersection(q.split("/")[:-1]):
                    path = q
        elif raw.startswith(b"@@"):
            close(); gone, come = [], []
        elif first == b"-" and path and len(gone) < 80:
            gone.append(raw[1:])
        elif first == b"+" and path and not raw.startswith(b"+++ ") and len(come) < 80:
            come.append(raw[1:])
    close()
    p.stdout.close()
    p.wait()
    per = collections.Counter(c for c, _ in out)
    return number, [(v[0], v[1], v[2], k[1]) for k, v in out.items() if per[k[0]] <= 40]


def one(name, repo):
    t0 = time.time()
    folder = f"/tmp/m/{name}"
    os.makedirs(folder, exist_ok=True)
    subprocess.run(["git", "clone", "-q", "--bare", "--single-branch", f"https://github.com/{repo}", folder], capture_output=True, timeout=420,
                   env=dict(os.environ, GIT_TERMINAL_PROMPT="0"))
    git = Git(folder)
    number, found = candidates(git)
    found.sort(key=lambda c: hashlib.sha1((c[0] + c[3]).encode()).hexdigest())
    rows, cache, why, helpers = [], {}, collections.Counter(), set()
    for commit, parent, date, path in found:
        if len(rows) >= MOST or time.time() - t0 > EACH:
            break
        if len(cache) > 600:
            cache.clear()
        old_data, new_data = git.blob(f"{parent}:{path}"), git.blob(f"{commit}:{path}")
        old, new = parse(path, old_data), parse(path, new_data)
        if old is None or new is None:
            continue
        before, after = collections.defaultdict(list), collections.defaultdict(list)
        for side, root in ((before, old), (after, new)):
            for n, node in functions(path, root):
                side[".".join([*S._scope(node), n])].append(node)
        words = set(re.findall(r"[A-Za-z_$][\w$]*", old_data.decode("utf-8", "replace") + new_data.decode("utf-8", "replace")))
        for full, nodes in before.items():
            if len(nodes) != 1 or len(after.get(full, ())) != 1 or nodes[0].text == after[full][0].text or lines(nodes[0]) > 400 or in_tests(nodes[0]):
                continue
            for run, put in replaced(nodes[0], after[full][0]):
                long = run[-1].end_point[0] - run[0].start_point[0] + 1
                short = put[-1].end_point[0] - put[0].start_point[0] + 1
                was, now = "".join(tight(text(s)) for s in run), "".join(tight(text(s)) for s in put)
                if not (2 <= len(run) <= 10 and 2 <= long <= 25 or len(run) == 1 and 3 <= long <= 25) or short >= long or len(now) > .8 * len(was):
                    continue
                had, names = called(run), set(re.findall(r"[A-Za-z_$][\w$]*", " ".join(text(s) for s in run)))
                why["run"] += 1
                main = main_call(put[0], run) if len(put) == 1 else None
                if main is None:
                    why["more than a call"] += 1
                    continue
                for call, (on, given) in called(put).items():
                    if call != main or call in had or (commit, call) in helpers or len(rows) >= MOST or len(call) < 3:
                        continue
                    if given and 3 * len(names.intersection(given)) < 2 * len(given):
                        why["given"] += 1
                        continue
                    there = defined(git, parent, call, path, words, cache)
                    if not there:
                        why["not there before" if there == [] else "everywhere"] += 1
                        continue
                    last = on.rsplit(".", 1)[-1].rsplit("::", 1)[-1].lstrip("*&(").strip()
                    good = []
                    for p, node in there:
                        holder = {*S._scope(node), *re.split(r"\W+", p.rsplit(".", 1)[0]), p.rsplit("/", 1)[-1].rsplit(".", 1)[0]}
                        if not can_mean(path, words, p, call) or on and last not in HERE and last.lower() not in {h.lower() for h in holder if h}:
                            continue
                        good.append((p, node))
                    if not good:
                        why["on another"] += 1
                        continue
                    same = [g for g in good if g[0] == path]
                    good = same if same else good
                    bodies = {S.Body(node, call).same for _, node in good}
                    if len(bodies) != 1:
                        why["several"] += 1
                        continue
                    p, node = good[0]
                    if lines(node) > 40 or node.start_byte <= nodes[0].start_byte and node.end_byte >= nodes[0].end_byte and p == path:
                        why["long"] += 1
                        continue
                    if {q for q, _ in defined(git, commit, call, path, words, cache) or ()} - {q for q, _ in there}:
                        why["one more made"] += 1
                        continue
                    body = node.child_by_field_name("body") or node
                    g, n = grams(run, S._bound(nodes[0], full))
                    h, k = grams([body], S._bound(node, call))
                    old10 = git.run("rev-parse", "--verify", "-q", parent + "~10").strip()
                    ago = [x for x in defined(git, old10, call, path, words, {}) or [] if x[0] == p or S.Body(x[1], call).same in bodies] if old10 else []
                    helpers.add((commit, call))
                    rows.append(dict(
                        repo=repo, commit=commit, parent=parent, at=date, lang=S.language(path), path=path, name=full,
                        first=nodes[0].start_point[0] + 1, last=nodes[0].end_point[0] + 1, code=text(nodes[0]),
                        run=[run[0].start_point[0] + 1, run[-1].end_point[0] + 1], bytes=[run[0].start_byte - nodes[0].start_byte, run[-1].end_byte - nodes[0].start_byte],
                        statements=len(run), put="\n".join(text(s) for s in put), called_before=call in called([nodes[0]]), on=on, given=given,
                        helper=dict(name=call, path=p, first=node.start_point[0] + 1, last=node.end_point[0] + 1, scope=S._scope(node), code=text(node)),
                        held=round(len(g & h) / max(1, len(h)), 3), covered=round(len(g & h) / max(1, len(g)), 3), tokens=[n, k], there_before=bool(ago), twins=len(good)))
                    why["kept"] += 1
    if rows:
        with gzip.open(f"{sys.argv[2]}/{name}.jsonl.gz", "wt") as o:
            o.writelines(json.dumps(r) + "\n" for r in rows)
    if git.batch:
        git.batch.kill()
    shutil.rmtree(folder, ignore_errors=True)
    return name, f"{number} commits, {len(found)} places, {len(rows)} kept, {dict(why)}, {time.time() - t0:.0f} s"


if __name__ == "__main__":
    # One process a repository, stopped from outside when it hangs: `xargs -P 4 -L 1 timeout 900 python mine.py`.
    os.makedirs(sys.argv[2], exist_ok=True)
    name, repo = sys.argv[3:5]
    try:
        print(*one(name, repo), flush=True)
    except Exception as e:
        shutil.rmtree(f"/tmp/m/{name}", ignore_errors=True)
        print(name, f"failed {type(e).__name__} {str(e)[:100]}", flush=True)
