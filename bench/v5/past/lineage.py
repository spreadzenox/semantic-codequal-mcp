"""Follows each function from the commit that adds it to the one that removes it, through edits, moves and renames,
and reads in that what the history itself proves: copies, copies repaired later, corrections a sibling missed.

A commit is known by its index on the main line. A function has a `Life`; its text at a commit is a version.
"""
import difflib
import re
from collections import Counter, defaultdict

from . import source
from .repo import is_test

SAME_NAME = 0.35  # closeness from which a function gone here and one of the same name come elsewhere are one
RENAMED = 0.6  # the same for another name in the same file
ALIKE = 0.5  # two functions worth following together
REPAIRED = 0.3  # least closeness between a function and what replaced it, when their names differ
REPAIRED_NAME = 0.1  # the same when the names are equal
PART = 0.6  # share of what a function lost that must be in the one it now calls
LEAST_PART = 15  # runs of three tokens lost, at least
SMALL = 40  # tokens a correction adds and removes, at most
UNUSED_EVERY = 200
FIX = re.compile(r"\b(fix|bug|hotfix|repair|crash|patch|corrig|correct|répar|repar|erreur|régress|regress)", re.I)


class Life:
    __slots__ = ("id", "test", "born", "died", "versions", "language")

    def __init__(self, number, at, function):
        self.id, self.born, self.died = number, at, None
        self.versions = []
        self.test = is_test(function.path)
        self.language = source.language(function.path)

    def at(self, commit):
        """The version in force after `commit`."""
        return next((f for i, f in reversed(self.versions) if i <= commit), None)

    def alive(self, commit):
        return self.born <= commit and (self.died is None or self.died > commit)


class Past:
    def __init__(self, repo, commits, least, log=lambda *_: None):
        self.repo, self.commits, self.least = repo, commits, least
        self.reader = source.Reader()
        self.lives, self.files, self.words = [], {}, {}
        self.total, self.total_test = Counter(), Counter()
        self.touched = []  # functions added, changed or removed by each commit
        self.copies, self.repairs, self.removed, self.unused, self.siblings, self.curve = [], [], [], [], [], []
        self.pairs = {}
        self.by_gram, self.by_line = defaultdict(set), defaultdict(set)
        self.names = defaultdict(set)
        self.gone = defaultdict(list)
        self.open_unused, self.open_siblings = [], []
        for at, (_, _, subject, changed) in enumerate(commits):
            self.step(at, subject, changed)
            if at % 100 == 0:
                log(f"read {at}/{len(commits)}: {len(self.lives)} functions so far")

    # -- one commit ---------------------------------------------------------------------------------------------

    def step(self, at, subject, changed):
        before, after, gained = {}, {}, {}
        moved, moved_test = Counter(), Counter()
        for path, blob in changed:
            before[path] = self.files.get(path, [])
            words_before = self.words.get(path, Counter())
            functions, words = self.reader.read(path, self.repo.blob(blob)) if blob and source.language(path) else ([], Counter())
            for f in functions:
                f.path = path
            after[path] = functions
            gained[path] = words.keys() - words_before.keys()
            for w in words.keys() | words_before.keys():
                if words[w] != words_before[w]:
                    (moved_test if is_test(path) else moved)[w] += words[w] - words_before[w]
            if functions or words:
                self.files[path], self.words[path] = functions, words
            else:
                self.files.pop(path, None)
                self.words.pop(path, None)
        kept, born, dead = self.match(before, after)
        used = {f.id: self.outside(f) for f in dead}
        self.total.update(moved)
        self.total_test.update(moved_test)
        for f in born:
            life = Life(len(self.lives), at, f)
            f.id = life.id
            self.lives.append(life)
            life.versions.append((at, f))
            self.enter(f)
        changes = []
        for old, new in kept:
            new.id = old.id
            life = self.lives[new.id]
            life.versions.append((at, new))
            life.test = is_test(new.path)
            if old.body is not new.body or old.name != new.name:
                self.leave(old)
                self.enter(new)
            if old.body.same != new.body.same:
                changes.append((old, new))
        for f in dead:
            self.lives[f.id].died = at
            self.leave(f)
        self.touched.append(len(born) + len(changes) + len(dead))
        returned = self.returns(at, born)
        self.find_copies(at, born)
        replaced = self.find_repairs(at, changes, dead, gained)
        self.find_removed(at, dead, replaced, used)
        self.find_siblings(at, subject, changes)
        self.follow_unused(at, returned, {*moved, *(f.name for f in [*born, *dead]), *(f.name for old, new in changes for f in (old, new))})
        for f in [*born, *(n for _, n in changes)]:
            self.pair(at, f)
        if (at + 1) % UNUSED_EVERY == 0:
            self.list_unused(at)

    def enter(self, f):
        self.names[f.name].add(f.id)
        if f.body.size >= self.least:
            for g in f.body.grams:
                self.by_gram[g].add(f.id)
        for line in set(f.body.lines):
            self.by_line[line].add(f.id)

    def leave(self, f):
        self.names[f.name].discard(f.id)
        if f.body.size >= self.least:
            for g in f.body.grams:
                self.by_gram[g].discard(f.id)
        for line in set(f.body.lines):
            self.by_line[line].discard(f.id)

    def now(self, number):
        return self.lives[number].versions[-1][1]

    def match(self, before, after):
        kept, old_left, new_left = [], [], []
        for path in after:
            mine = defaultdict(list)
            for f in before[path]:
                mine[f.full].append(f)
            # Several of one name, as the entries of a table: those that kept their text first.
            rest = []
            for f in after[path]:
                same = next((o for o in mine.get(f.full, ()) if o.body is f.body), None)
                if same:
                    mine[f.full].remove(same)
                    kept.append((same, f))
                else:
                    rest.append(f)
            for f in rest:
                same = mine.get(f.full)
                if same:
                    kept.append((same.pop(0), f))
                else:
                    new_left.append(f)
            old_left += [f for rest in mine.values() for f in rest]

        def take(good):
            """Pair what is left, best first; ties go to the first in order of path and line."""
            by_body, by_name, by_path = defaultdict(list), defaultdict(list), defaultdict(list)
            for i, o in enumerate(old_left):
                by_body[o.body.same].append(i)
                by_name[o.name].append(i)
                by_path[o.path].append(i)
            found = []
            for j, n in enumerate(new_left):
                for i in {*by_body[n.body.same], *by_name[n.name], *by_path[n.path]}:
                    score = good(old_left[i], n)
                    if score:
                        found.append((-score, i, j))
            used_old, used_new = set(), set()
            for _, i, j in sorted(found):
                if i not in used_old and j not in used_new:
                    used_old.add(i)
                    used_new.add(j)
                    kept.append((old_left[i], new_left[j]))
            old_left[:] = [o for i, o in enumerate(old_left) if i not in used_old]
            new_left[:] = [n for j, n in enumerate(new_left) if j not in used_new]

        def good(o, n):
            named, here = o.name == n.name, o.path == n.path
            if o.body.same == n.body.same and (o.body.size >= 8 or named):
                return 4 + named + here / 2
            if not (named or here) or min(o.body.size, n.body.size) < 8:
                return 0
            c = source.close(o.body, n.body)
            return 2 + c if named and c >= SAME_NAME else 1 + c if here and c >= RENAMED else 0

        if old_left and new_left:
            take(good)
        return kept, new_left, old_left

    # -- what it proves -----------------------------------------------------------------------------------------

    def find_copies(self, at, born):
        """Added with the body, up to renaming, of a function that was there before the commit and still is."""
        for f in born:
            if f.body.size < self.least:
                continue
            some = min((self.by_gram[g] for g in f.body.grams), key=len)
            same = [i for i in some if i != f.id and self.now(i).body.same == f.body.same]
            there = sorted(i for i in same if self.lives[i].born < at)
            if there or same:
                self.copies.append({"at": at, "new": f.id, "existing": there, "together": sorted(i for i in same if i not in there)})

    def reachable(self, name, path):
        """Functions called `name` that the file `path` can mean: its own, or those of a file it names."""
        words = self.words.get(path, ())
        out = []
        for i in self.names.get(name, ()):
            there = self.now(i).path
            stem = [w for w in re.split(r"\W+", there.rsplit("/", 1)[-1].rsplit(".", 1)[0]) if w and w not in ("index", "mod", "__init__")]
            package = there.rsplit("/", 2)[-2] if "/" in there else ""
            lang = source.language(path)
            near = lang == "swift" or lang not in ("javascript", "typescript", "tsx", "python") and there.rsplit("/", 1)[0] == path.rsplit("/", 1)[0]
            if there == path or near or (all(w in words for w in stem) if stem else package in words):
                out.append(i)
        return out

    def find_repairs(self, at, changes, dead, new_words):
        """A function gone, or shrunk to little, whose users or whose own body now call another one."""
        found = []
        gone = {f.name for f in dead}
        turned = defaultdict(list)  # name lost -> [(user, names gained)]
        for old, new in changes:
            lost, gained = old.body.refs.keys() - new.body.refs.keys(), new.body.refs.keys() - old.body.refs.keys()
            for name in lost & gone:
                turned[name].append((new, gained))
        for x in dead:
            if x.body.size < self.least:
                continue
            best = None
            file_words = self.words.get(x.path)
            if file_words is not None and file_words[x.name] and not any(f.name == x.name for f in self.files.get(x.path, ())):
                for i in self.reachable(x.name, x.path):
                    c = source.close(x.body, self.now(i).body)
                    if c >= REPAIRED_NAME and (best is None or c > best[0]):
                        best = (c, i, "same name, from another file", x.path)
            for user, gained in turned[x.name]:
                for name in sorted(gained):
                    for i in self.reachable(name, user.path):
                        c = source.close(x.body, self.now(i).body)
                        if i != user.id and c >= REPAIRED and (best is None or c > best[0]):
                            best = (c, i, "its users call the other", user.path)
            for name in sorted(new_words[x.path] & self.names.keys()):
                for i in self.reachable(name, x.path):
                    c = source.close(x.body, self.now(i).body)
                    if c >= ALIKE and self.now(i).path != x.path and (best is None or c > best[0]):
                        best = (c, i, "its file now names the other", x.path)
            if best:
                found.append((x, *best))
        found = [(x, x.body.grams, *best) for x, *best in found]
        for old, new in changes:
            lost = old.body.grams - new.body.grams
            if len(lost) < LEAST_PART or new.body.size > old.body.size - self.least / 2:
                continue
            best = None
            for name in sorted(new.body.refs.keys() - old.body.refs.keys()):
                for i in self.reachable(name, new.path):
                    s = self.now(i)
                    c = len(lost & s.body.grams) / len(lost)
                    if i != new.id and s.body.size >= self.least / 2 and c >= PART and not nested(s, new) and (best is None or c > best[0]):
                        best = (c, i, "a part of it is now a call of the other" if len(lost) < 0.6 * len(old.body.grams) else "it now calls the other", new.path)
            if best:
                found.append((old, lost, *best))
        by_target = defaultdict(list)
        for x, lost, c, target, how, where in found:
            by_target[target].append((self.since(x.id, lost, at), x.id, lost, c, how, where))
        for target, group in sorted(by_target.items()):
            t = self.lives[target]
            row = {"at": at, "kept": target}
            if t.born < at:
                # What was there replaces the others: the later of the two was the rewriting.
                for since, i, _, c, how, where in group:
                    old, new = sorted([(since, i), (t.born, target)])
                    self.repairs.append({**row, "since": new[0], "new": new[1], "existing": old[1], "close": c, "how": how, "where": where, "together": old[0] == new[0]})
            else:
                # Made for them in this commit: they were copies of the oldest.
                group.sort(key=lambda g: g[:2])
                first = group[0]
                for since, i, lost, _, how, where in group[1:]:
                    c = len(lost & first[2]) / min(len(lost), len(first[2]))
                    if i != first[1] and c >= PART:
                        self.repairs.append({**row, "since": since, "new": i, "existing": first[1], "close": c, "how": "merged into a new one: " + how,
                                             "where": where, "together": first[0] == since})
        return {x.id: target for x, _, _, target, _, _ in found}

    def since(self, number, lost, at):
        """The commit that wrote in a function what it later lost."""
        return next(i for i, f in self.lives[number].versions if i < at and len(lost & f.body.grams) >= 0.8 * len(lost))

    def version_before(self, number, at):
        return next(f for i, f in reversed(self.lives[number].versions) if i < at)

    def outside(self, f):
        """Times the name is written outside the functions that bear it, in code and in tests."""
        own = [0, 0]
        for i in self.names[f.name]:
            own[self.lives[i].test] += self.now(i).body.own
        return max(0, self.total[f.name] - own[0]), max(0, self.total_test[f.name] - own[1])

    def find_removed(self, at, dead, replaced, used):
        for f in dead:
            row = {"at": at, "id": f.id, "used_in_code": used[f.id][0], "used_in_tests": used[f.id][1], "replaced_by": replaced.get(f.id), "namesakes": len(self.names[f.name]), "back": None}
            self.removed.append(row)
            self.gone[f.name].append((f, row))
            self.gone[f.body.same].append((f, row))

    def returns(self, at, born):
        """Functions removed earlier that this commit adds again."""
        back = {}
        for f in born:
            for old, row in self.gone.get(f.name, []) + (self.gone.get(f.body.same, []) if f.body.size >= self.least else []):
                if row["back"] is None and row["at"] < at and (old.body.same == f.body.same or source.close(old.body, f.body) >= SAME_NAME):
                    row["back"] = {"at": at, "id": f.id}
                    back[old.id] = f.id
        return back

    def list_unused(self, at):
        for life in self.lives:
            if life.died is not None or life.test:
                continue
            f = self.now(life.id)
            if f.name in ("constructor", "init", "main", "__init__"):
                continue
            code, tests = self.outside(f)
            if code <= 0:
                row = {"listed": at, "id": life.id, "in_tests": tests, "outcome": "still there", "then": None}
                self.unused.append(row)
                self.open_unused.append(row)

    def follow_unused(self, at, returned, moved):
        still = []
        for row in self.open_unused:
            life = self.lives[row["id"]]
            name = self.now(life.id).name
            if name not in moved:
                still.append(row)
                continue
            if row["outcome"] == "removed":
                if row["id"] in returned:
                    row.update(outcome="removed, then back", then=at)
                    continue
            elif life.died is not None:
                row.update(outcome="removed", then=at)
            else:
                if self.outside(self.now(life.id))[0] > 0:
                    row.update(outcome="used later", then=at)
                    continue
            still.append(row)
        self.open_unused = still

    # -- pairs --------------------------------------------------------------------------------------------------

    def pair(self, at, f):
        """Remember every function alike, the first time it is."""
        if f.body.size < self.least:
            return
        shared = Counter()
        for g in f.body.grams:
            here = self.by_gram[g]
            if len(here) <= 60:
                shared.update(here)
        size = len(f.body.grams)
        for i, n in shared.most_common(200):
            if i == f.id or n < 0.2 * size:
                continue
            key = (min(i, f.id), max(i, f.id))
            if key not in self.pairs and not nested(f, self.now(i)):
                c = source.close(f.body, self.now(i).body)
                if c >= ALIKE:
                    self.pairs[key] = at

    def find_siblings(self, at, subject, changes):
        """Small edits, and the other functions that held the very lines they replaced."""
        changed = {new.id for _, new in changes}
        for row in self.open_siblings:
            if row["outcome"] != "still without it":
                continue
            life = self.lives[row["sibling"]]
            if life.died is not None:
                row.update(outcome="sibling removed", then=at)
            elif life.id in changed and holds(life.versions[-1][1].body.lines, row["added"]) and not holds(life.versions[-1][1].body.lines, row["pattern"]):
                row.update(outcome="corrected later", then=at)
        self.open_siblings = [r for r in self.open_siblings if r["outcome"] == "still without it"]
        for old, new in changes:
            a, b = old.body.lines, new.body.lines
            hunks = [h for h in difflib.SequenceMatcher(None, a, b, autojunk=False).get_opcodes() if h[0] != "equal"]
            moved = sum(len(x.split(" ")) for _, i, j, k, m in hunks for x in (*a[i:j], *b[k:m]))
            if not hunks or len(hunks) > 3 or moved > SMALL:
                continue
            for _, i, j, k, m in hunks:
                pattern, added = a[max(0, i - 1):j + 1], b[k:m]
                fixed = b[max(0, k - 1):m + 1]
                if sum(len(x.split(" ")) for x in pattern) < 8 or not added:
                    continue
                rare = min(pattern, key=lambda x: len(self.by_line[x]))
                held = [s for s in self.by_line[rare] | {n.id for o, n in changes if rare in o.body.lines} if self.lives[s].born < at]
                held = {s: g for s in sorted(held) if holds((g := self.version_before(s, at)).body.lines, pattern)}
                inner = lambda f: any(g is not f and g.path == f.path and f.first <= g.first <= g.last <= f.last for g in held.values())
                # The edit belongs to the innermost function; so do the lines of a sibling.
                if inner(old):
                    continue
                for s, g in held.items():
                    then, now = g.body, self.now(s).body
                    if s == new.id or nested(old, g) or inner(g) or holds(then.lines, fixed):
                        continue
                    done = s in changed and holds(now.lines, added) and not holds(now.lines, pattern)
                    row = {"at": at, "id": new.id, "sibling": s, "pattern": pattern, "removed": a[i:j], "added": added,
                           "close": source.close(old.body, then), "held_by": len(held), "says_fix": bool(FIX.search(subject)),
                           "outcome": "corrected together" if done else "still without it", "then": at if done else None}
                    self.siblings.append(row)
                    if not done:
                        self.open_siblings.append(row)


def nested(f, g):
    """Whether one of two functions is written inside the other."""
    return f.path == g.path and (f.first <= g.first <= g.last <= f.last or g.first <= f.first <= f.last <= g.last)


def holds(lines, run):
    """Whether `run` is found in `lines`, line after line."""
    n = len(run)
    return any(lines[i:i + n] == run for i in range(len(lines) - n + 1))
