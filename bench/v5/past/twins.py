"""Files that hold the same functions on purpose, and what happens to one when the other is edited.

Two files are twins when their names say so and their functions agree:
- `system`: the same path but for the name of a system or a processor (`os_thread.c` and `os_thread_win32.c`), two functions of the same name at least;
- `built`: the same name in another ending of the same language (`queue.ts` and `Queue.mjs`), half of the functions of the smaller one at least;
- `copy`: the same name in another folder, 80 % of the functions of the smaller one, half of these word for word.
"""
import re
from collections import Counter, defaultdict

from . import source

SYSTEMS = frozenset("""windows win win32 win64 posix unix linux darwin macos mac osx bsd freebsd android ios wasm arm arm64 aarch64 x86 x64 amd64 neon sse""".split())
SCRIPT = frozenset({"javascript", "typescript", "tsx"})
NATIVE = frozenset({"c", "cpp"})
CLOSE = 0.9  # two functions of twins that say the same before an edit


def words(text):
    """`win32` and `x64` stay whole."""
    return [w.lower() for part in re.split(r"[^A-Za-z0-9]+", text) if part
            for w in ([part] if part.lower() in SYSTEMS else re.findall(r"[A-Z]+(?![a-z])|[A-Z]?[a-z]+|\d+", part))]


def family(path):
    lang = source.language(path)
    return "script" if lang in SCRIPT else "native" if lang in NATIVE else lang


def key(path):
    """`(folder, name, ending, systems)`: the first two without the names of systems."""
    folder, _, name = path.rpartition("/")
    stem, _, ending = name.rpartition(".")
    plain = lambda ws: " ".join(w for w in ws if w not in SYSTEMS)
    mine = words(folder), words(stem)
    return "/".join(plain(words(p)) for p in folder.split("/")), plain(mine[1]), ending.lower(), frozenset(w for ws in mine for w in ws if w in SYSTEMS)


def named(a, b):
    """What their names say two files of one language are to each other, or nothing."""
    if a == b or family(a) != family(b):
        return None
    (fa, na, ea, sa), (fb, nb, eb, sb) = key(a), key(b)
    if na != nb or not na and not (sa and sb):
        return None
    if fa == fb and sa != sb:
        return "system"
    return "built" if ea != eb else "copy"


def shared(one, two):
    """`(functions in common, share of the smaller file, share of these word for word)`."""
    a, b = ({f.full: f for f in fs} for fs in (one, two))
    both = a.keys() & b.keys()
    if not both:
        return 0, 0.0, 0.0
    return len(both), len(both) / min(len(a), len(b)), sum(a[n].body.same == b[n].body.same for n in both) / len(both)


def kind(a, b, one, two):
    """`a`, `b`: paths; `one`, `two`: their functions."""
    said = named(a, b)
    if not said:
        return None
    count, share, same = shared(one, two)
    ok = {"system": count >= 2, "built": share >= 0.5, "copy": share >= 0.8 and same >= 0.5}[said]
    return said if ok else None


def edits(past):
    """Each edit of a function that a twin holds too, alike until then: made on both sides at once, or on one only, and then what became of it."""
    files, groups, seen = {}, defaultdict(set), {}
    where = defaultdict(lambda: ([], []))
    for life in past.lives:
        for at, f in life.versions:
            where[at][0].append((life.id, f))
        if life.died is not None:
            where[life.died][1].append(life.id)
    place = {}  # function -> path
    waiting, out = [], []
    name = lambda path: key(path)[1]
    for at in range(len(past.commits)):
        now, gone = where[at]
        touched = {f.path for _, f in now} | {place[i] for i in gone if i in place} | {place[i] for i, _ in now if i in place}
        before = {p: dict(files.get(p, {})) for p in touched}
        for i in [*gone, *(i for i, _ in now)]:
            if i in place:
                files[place[i]].pop(i, None)
        for i in gone:
            place.pop(i, None)
        for i, f in now:
            place[i] = f.path
            files.setdefault(f.path, {})[i] = f
            groups[name(f.path)].add(f.path)
        for w in list(waiting):
            a, b = (past.lives[w[k]] for k in ("edited", "left"))
            if not a.alive(at) or not b.alive(at):
                w.update(outcome="one of them removed", then=at)
            elif w["left"] in {i for i, _ in now} or w["edited"] in {i for i, _ in now}:
                x, y = a.at(at).body, b.at(at).body
                if x.same == y.same or source.close(x, y) >= max(w["was"] - 0.02, CLOSE):
                    w.update(outcome="undone" if y.same == w["other"] else "done later on the other side", then=at)
            if w["outcome"] != "still apart":
                waiting.remove(w)
        done = set()
        for path in sorted(touched):
            for other in sorted(groups[name(path)] - {path}):
                pair = tuple(sorted((path, other)))
                if pair in done or not files.get(path) or not files.get(other):
                    continue
                done.add(pair)
                one, two = (before.get(p, files[p]) for p in pair)
                what = kind(*pair, one.values(), two.values()) if one and two else None
                seen.setdefault((*pair, what), at)
                if not what:
                    continue
                mine, theirs = ({f.full: (i, f) for i, f in fs.items()} for fs in (one, two))
                for n in sorted(mine.keys() & theirs.keys()):
                    (i, f), (j, g) = mine[n], theirs[n]
                    x, y = files[pair[0]].get(i), files[pair[1]].get(j)
                    was = 1.0 if f.body.same == g.body.same else source.close(f.body, g.body)
                    if was < CLOSE or x is None or y is None:
                        continue
                    a, b = x.body.same != f.body.same, y.body.same != g.body.same
                    if not a and not b:
                        continue
                    row = {"at": at, "kind": what, "files": pair, "name": n, "test": past.lives[i].test, "was": was, "same": f.body.same == g.body.same}
                    if a and b:
                        still = x.body.same == y.body.same or source.close(x.body, y.body) >= was - 0.02
                        out.append({**row, "edited": i, "left": j, "outcome": "both at once" if still else "both, each its own way", "then": at})
                    else:
                        now_close = source.close(x.body, y.body)
                        if not a and x.body.same == y.body.same or not b and x.body.same == y.body.same or now_close >= was:
                            out.append({**row, "edited": i if a else j, "left": j if a else i, "outcome": "brought together", "then": at})
                            continue
                        w = {**row, "edited": i if a else j, "left": j if a else i, "other": (y if a else x).body.same, "outcome": "still apart", "then": None, "close": now_close}
                        waiting.append(w)
                        out.append(w)
    for w in out:
        w.pop("other", None)
    return out, Counter(k[2] for k in seen if k[2])
