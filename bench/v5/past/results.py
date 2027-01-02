"""Puts what the history proves beside what sci said at the time; writes the figures and the files for the jury."""
import csv
import hashlib
import json
import math
import re
import subprocess
from collections import Counter, defaultdict

from . import source
from .repo import is_test

BUDGET = 10  # commits for one message, when speech is rationed


def order(seed, *what):
    return hashlib.sha256("|".join(map(str, (seed, *what))).encode()).digest()


def dump(path, rows):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w") as f:
        for row in rows:
            f.write(json.dumps(row, ensure_ascii=False) + "\n")


def drawn(past, where, seed, count, languages):
    """The commits of a quick replay: those that write again what exists, and as many drawn at random among all as asked."""
    pool = [i for i, paths in enumerate(where) if any(not is_test(p) for p in paths)]
    sample = set(sorted(pool, key=lambda i: order(seed, "commit", past.commits[i][0]))[:count])
    proofs = [(c["at"], c["new"]) for c in past.copies if c["existing"]] + [(r["since"], r["new"]) for r in past.repairs if not r["together"]]
    proved = {at for at, i in proofs if past.lives[i].language in languages and not is_test(past.lives[i].at(at).path)}
    return sample, proved, len(pool)


def reads(sci, folder):
    """The languages this version of sci has a reader for."""
    out = set()
    for ending, name in source.LANGUAGE.items():
        run = subprocess.run([sci, "find", "--code", "-", "--path", "x" + ending, "--json", "--repo", str(folder)], input=b"x", capture_output=True)
        if b"no supported language" not in run.stderr + run.stdout:
            out.add(name)
    return out


def written(text, before, name):
    """The line that gives its value to `name`, among those the commit adds if one does."""
    gives = re.compile(rf"(?<![\w$.]){re.escape(name.split('.')[-1])}\s*[=:(]")
    known = set(before)
    found = [i for i, line in enumerate(text, 1) if gives.search(line)]
    return next((i for i in found if text[i - 1] not in known), found[0] if found else None)


def closed(text, start, most=80):
    """The line where the brackets opened from `start` on are closed."""
    deep = 0
    for i in range(start, min(len(text), start + most) + 1):
        deep += sum(c in "([{" for c in text[i - 1]) - sum(c in ")]}" for c in text[i - 1])
        if deep <= 0:
            return i
    return min(len(text), start + most)


class Results:
    def __init__(self, past, rows, name, seed, languages, sample=None):
        self.past, self.rows, self.name, self.seed, self.languages = past, rows, name, seed, languages
        self.lives, self.commits = past.lives, past.commits
        self.sample = sample  # commits drawn at random, when sci was not asked about all: what it says too often is counted there
        self.by_place = defaultdict(list)
        for life in self.lives:
            for i, f in life.versions:
                self.by_place[f.path, f.name].append((i, life.id, f))
        self.whole = self.copied_whole()
        self.asked = [not r.get("unasked") for r in rows]
        self.listed = {r["at"]: r.get("asked", ()) for r in rows}  # named when the request came, before anything was written
        self.said = {r["at"]: self.announcements(r) for r in rows}

    # -- where things are ---------------------------------------------------------------------------------------

    def place(self, number, at, code=False):
        f = self.lives[number].at(at)
        out = {"id": number, "path": f.path, "name": f.full, "lines": [f.first, f.last]}
        if code:
            out["code"] = f.body.text
        return out

    def commit(self, at):
        return None if at is None else {"at": at, "commit": self.commits[at][0], "date": self.commits[at][1][:10]}

    def find(self, path, name, line, at):
        """The function of that name at that line, after commit `at` or just before it."""
        last = name.replace("#", ".").split(".")[-1]
        best = None
        for i, number, f in self.by_place.get((path, last), ()):
            life = self.lives[number]
            for when in (at, at - 1):
                if life.alive(when) and life.at(when) is f:
                    score = (not f.first <= line <= f.last, abs(f.first - line), when != at)
                    if best is None or score < best[0]:
                        best = (score, number, f)
        return best and best[1:]

    def copied_whole(self):
        """Files added as the copy of another of the same name, by commit: a mirror is one decision, not as many functions written again."""
        added, copied, first = Counter(), Counter(), {}
        for x in self.lives:
            f = x.versions[0][1]
            added[x.born, f.path] += f.body.size >= self.past.least
            for i, g in x.versions:
                first[g.path] = min(i, first.get(g.path, i))
        for c in self.past.copies:
            path = self.lives[c["new"]].at(c["at"]).path
            for other in {self.lives[i].at(c["at"]).path for i in c["existing"]} - {path}:
                if other.rsplit("/", 1)[-1] == path.rsplit("/", 1)[-1]:
                    copied[c["at"], path, other] += 1
        return {(at, path) for (at, path, _), n in copied.items() if first[path] == at and n >= 0.8 * added[at, path]}

    # -- what sci said ------------------------------------------------------------------------------------------

    def announcements(self, row):
        """`[{way, new, old, others, chance, …}]`, one for each function written that sci spoke of, on each way it did."""
        at, out = row["at"], []
        for hook in row["hook"]:
            for way in ("refused", "noted"):
                for one in hook.get(way, ()):
                    shown = [{"path": p, "name": n, "line": line, "code": rest[0] if rest else None} for p, line, n, _, *rest in one["shown"]]
                    if not shown:
                        continue
                    chances = [int(w.split(" %")[0]) / 100 for _, _, _, w, *_ in one["shown"] if " % likely" in w]
                    new = self.find(hook["path"], one["name"], 0, at)
                    out.append({"way": way, "path": hook["path"], "name": one["name"], "line": new[1].first if new else None, "new": new and new[0],
                                "shown": shown, "chance": max(chances, default=0.5), "test": is_test(hook["path"]), "whole": (at, hook["path"]) in self.whole})
        check = row["check"] or {}
        for kind in ("alerts", "tests"):
            for a in check.get(kind, ()):
                known = a["repeats"]
                shown = [{"path": known["path"], "name": known["name"], "line": known["lines"][0], "lines": known["lines"]}]
                new = self.find(a["path"], a["name"], a["lines"][0], at)
                out.append({"way": "check", "path": a["path"], "name": a["name"], "line": a["lines"][0], "lines": a["lines"], "new": new and new[0], "shown": shown,
                            "also": a.get("also", []), "chance": known.get("chance", 0.0), "test": kind == "tests", "whole": (at, a["path"]) in self.whole})
        for a in check.get("small", ()):  # one line each, no alert
            new = self.find(a["path"], a["name"], a["line"], at)
            out.append({"way": "noted", "path": a["path"], "name": a["name"], "line": a["line"], "new": new and new[0], "shown": [a["repeats"]], "chance": 0.5, "test": False, "whole": (at, a["path"]) in self.whole})
        for a in out:
            a["old"] = [f[0] for s in a["shown"] if (f := self.find(s["path"], s["name"], s["line"], at))]
            a["family"] = [f[0] for s in a.get("also", ()) if (f := self.find(s["path"], s["name"], s["line"], at))]
        return out

    def heard(self, at, new, existing):
        """How sci spoke of the function `new` at the commit that added it: `{way: "right" or "other"}`."""
        same = {self.lives[i].at(at).body.same for i in existing if self.lives[i].alive(at)}
        out = {}
        for a in self.said.get(at, ()):
            group = {a["new"], *a["family"]}
            if new not in group and not (a["way"] == "check" and new in a["old"]):
                continue
            others = {*a["old"], *a["family"], a["new"]} - {new, None}
            right = any(i in existing or self.lives[i].alive(at) and self.lives[i].at(at).body.same in same for i in others)
            out[a["way"]] = "right" if right or out.get(a["way"]) == "right" else "other"
        for path, line, name in self.listed.get(at, ()):
            f = self.find(path, name, line, at - 1)
            if f and (f[0] in existing or self.lives[f[0]].alive(at) and self.lives[f[0]].at(at).body.same in same):
                out["listed"] = "right"
        return out

    def named(self, at, new, old):
        """The ways in which sci named the function `old` when `new` was added."""
        return sorted(w for w, what in self.heard(at, new, [old]).items() if what == "right")

    # -- the truth ----------------------------------------------------------------------------------------------

    def truth(self):
        """One row for each function added although it existed: `(copies, repairs)`."""
        copies, repairs = [], {}
        for c in self.past.copies:
            if c["existing"]:
                copies.append(self.case(c["at"], c["new"], c["existing"], proof="copy"))
        for r in self.past.repairs:
            if r["together"]:
                continue
            row = self.case(r["since"], r["new"], [r["existing"]], proof="repaired")
            row["repair"] = {**self.commit(r["at"]), "how": r["how"], "where": r["where"], "close": round(r["close"], 2), "kept": self.place(r["kept"], r["at"])}
            old = repairs.get(r["new"])
            if old is None or r["close"] > old["repair"]["close"]:
                repairs[r["new"]] = row
        return copies, [repairs[k] for k in sorted(repairs)]

    def case(self, at, new, existing, proof):
        f = self.lives[new].at(at)
        test = is_test(f.path)
        # Code cannot call what only the tests have.
        usable = [i for i in existing if test or not is_test(self.lives[i].at(at).path)]
        near = min(usable or existing, key=lambda i: (-source.close(f.body, self.lives[i].at(at).body), i))
        return {**self.commit(at), "proof": proof, "language": self.lives[new].language, "read": self.lives[new].language in self.languages, "test": test, "with_its_file": (at, f.path) in self.whole, "only_in_tests": not usable,
                "tokens": f.body.size, "new": self.place(new, at), "existing": self.place(near, at), "others": len(existing) - 1,
                "close": round(source.close(f.body, self.lives[near].at(at).body), 2), "said": self.heard(at, new, existing)}

    # -- for the jury -------------------------------------------------------------------------------------------

    def text(self, at, path):
        blob = None
        for *_, changed in self.commits[:at + 1]:
            blob = dict(changed).get(path, blob)
        return self.past.repo.blob(blob).decode("utf-8", "replace").splitlines() if blob else []

    def side(self, at, number, shown):
        """One side of a pair, in the form `bench/v4/jury.py` reads."""
        if number is not None:
            f = self.lives[number].at(at) if self.lives[number].alive(at) else self.lives[number].at(at - 1)
            return {"path": f.path, "name": f.full, "start_line": f.first, "end_line": f.last, "code": f.body.text}
        # sci names functions this reader does not, such as those given to a call: found by their text.
        if shown.get("code"):
            return {"path": shown["path"], "name": shown["name"], "start_line": shown["line"], "end_line": shown["line"] + shown["code"].count("\n"), "code": shown["code"]}
        lines, text = shown.get("lines"), self.text(at, shown["path"])
        name = shown["name"].split(".")[-1]
        if not lines and shown.get("line") and not (len(text) >= shown["line"] and name in text[shown["line"] - 1]):
            text = self.text(at - 1, shown["path"])  # shown as it was before its own file was written
        if not lines:
            start = shown.get("line") or written(text, self.text(at - 1, shown["path"]), shown["name"])
            lines = start and [start, closed(text, start)]
        return lines and {"path": shown["path"], "name": shown["name"], "start_line": lines[0], "end_line": lines[1], "code": "\n".join(text[lines[0] - 1:lines[1]])}

    def pair(self, at, a, b):
        return {"repo": self.name, "commit": self.commits[at][0], "lang": source.language(a["path"]), "a": a, "b": b}

    def draw(self, ways, count, label):
        """Announcements drawn with equal chances, one for each function and commit; the chance announced stays in the key."""
        pool = {}
        for at, said in self.said.items():
            for a in said if self.sample is None or at in self.sample else ():
                if a["way"] in ways and not a["test"] and not a["whole"]:
                    pool.setdefault((at, a["path"], a["name"], a["new"]), []).append(a)
        pairs, key = [], []
        for at, path, name, new in sorted(pool, key=lambda k: order(self.seed, label, self.commits[k[0]][0], *k[1:])):
            if len(pairs) == count:
                break
            rows = pool[at, path, name, new]
            best = max(rows, key=lambda a: a["way"] == "check")
            old = best["old"][0] if best["old"] else None
            a, b = self.side(at, best["new"], best), self.side(at, old, best["shown"][0])
            if not a or not b:
                key.append({"left_out": [path, name, self.commits[at][0]]})
                continue
            pairs.append(self.pair(at, a, b))
            key.append({"pair": len(pairs) - 1, "at": at, "new": best["new"], "old": old, "ways": sorted(a["way"] for a in rows), "chance": best["chance"]})
        return pairs, key, len(pool)

    def neighbours(self, count):
        """Other functions added, each with the three nearest that existed by three means that owe nothing to sci."""
        known = {c["new"]["id"] for part in self.truth() for c in part} | {c["new"] for c in self.past.copies}
        pool = [x for x in self.lives if x.born > 0 and not x.test and x.id not in known and x.language in self.languages
                and x.versions[0][1].body.size >= self.past.least]
        pool.sort(key=lambda x: order(self.seed, "sample", self.commits[x.born][0], x.versions[0][1].path, x.versions[0][1].full, x.id))
        counts = {}
        cards, pairs, key = [], [], []
        for life in sorted(pool[:count], key=lambda x: x.born):
            at, f = life.born, life.versions[0][1]
            before = [(x.id, x.at(at - 1)) for x in self.lives if x.alive(at - 1) and not x.test]
            before = [(i, g) for i, g in before if g.body.size >= 8]
            for _, g in [(None, f), *before]:
                if g.body not in counts:
                    counts[g.body] = g.body.words()
            seen = Counter(w for _, g in before for w in counts[g.body])
            weight = {w: math.log((len(before) + 1) / (n + 1)) + 0.1 for w, n in seen.items()}
            top = math.log(len(before) + 1) + 0.1

            def vector(g):
                v = {w: (1 + math.log(n)) * weight.get(w, top) for w, n in counts[g.body].items()}
                size = math.sqrt(sum(x * x for x in v.values())) or 1
                return v, size

            mine, size = vector(f)
            name = set(source.words(f.name))

            def by_words(g):
                v, other = vector(g)
                return sum(x * v[w] for w, x in mine.items() if w in v) / size / other

            means = {"names": lambda g: len(name & (n := set(source.words(g.name)))) / (len(name | n) or 1),
                     "words": by_words, "shape": lambda g: source.close(f.body, g.body)}
            near = {}
            for mean, score in means.items():
                ranked = sorted(((-score(g), g.path, g.first, i) for i, g in before))[:3]
                for rank, (s, _, _, i) in enumerate(ranked, 1):
                    if s < 0:
                        near.setdefault(i, {})[mean] = rank
            me = self.side(at, life.id, {})
            cards.append({"repo": self.name, "commit": self.commits[at][0], "lang": life.language, "added": me,
                          "nearest": [{**self.side(at - 1, i, {}), "found_by": near[i]} for i in sorted(near, key=lambda i: (-len(near[i]), min(near[i].values()), i))]})
            ids = sorted(near, key=lambda i: (-len(near[i]), min(near[i].values()), i))
            key.append({"at": at, "new": life.id, "asked": self.asked[at], "named": [self.named(at, life.id, i) for i in ids], "spoken of": sorted(self.heard(at, life.id, []))})
            pairs += [self.pair(at, me, {k: v for k, v in n.items() if k != "found_by"}) for n in cards[-1]["nearest"]]
        return cards, pairs, key, len(pool)

    # -- for the other teams ------------------------------------------------------------------------------------

    def follow_pairs(self):
        """Every two functions alike: how often both changed at once, and one alone."""
        repaired = defaultdict(set)
        for r in self.past.repairs:
            repaired[min(r["new"], r["existing"]), max(r["new"], r["existing"])].add(r["at"])
        for (a, b), since in sorted(self.past.pairs.items()):
            x, y = self.lives[a], self.lives[b]
            until = min(x.died or len(self.commits), y.died or len(self.commits))
            cx, cy = self.changes(x, since, until), self.changes(y, since, until)
            both = cx & cy
            caught = []
            for one, other, mine, theirs in ((x, y, cx - both, cy - both), (y, x, cy - both, cx - both)):
                for i in sorted(mine):
                    j = min((j for j in cx | cy if j > i), default=None)
                    if j in theirs and source.close(one.at(j).body, other.at(j).body) > source.close(one.at(i).body, other.at(i).body):
                        caught.append({"changed": self.commit(i), "id": one.id, "then_the_other": self.commit(j)})
            last = until - 1
            yield {"a": self.place(a, last), "b": self.place(b, last), "test": x.test and y.test, "since": self.commit(since), "until": self.commit(last),
                   "alive_at_the_end": until == len(self.commits), "merged": (a, b) in repaired,
                   "close_first": round(source.close(x.at(since).body, y.at(since).body), 2), "close_last": round(source.close(x.at(last).body, y.at(last).body), 2),
                   "same_code": x.at(last).body.same == y.at(last).body.same, "together": len(both), "weight": round(sum(1 / self.past.touched[i] for i in both), 4),
                   "a_alone": len(cx - both), "b_alone": len(cy - both), "caught_up": caught, "commits_together": [self.commits[i][0] for i in sorted(both)]}

    def changes(self, life, since, until):
        """Commits after `since` and before `until` where what the function says changed."""
        out, before = set(), None
        for i, f in life.versions:
            if before is not None and since < i < until and f.body.same != before:
                out.add(i)
            before = f.body.same
        return out

    def changed_together(self, least=3, most=12):
        """Functions of any likeness that changed in the same small commits, at least `least` times."""
        by_commit, changed = defaultdict(list), {}
        for life in self.lives:
            changed[life.id] = self.changes(life, -1, len(self.commits))
            for i in changed[life.id]:
                by_commit[i].append(life.id)
        pairs = Counter()
        for i, ids in by_commit.items():
            if self.past.touched[i] <= most:
                ids.sort()
                pairs.update((a, b) for n, a in enumerate(ids) for b in ids[n + 1:])
        end = len(self.commits) - 1
        for (a, b), n in sorted(pairs.items(), key=lambda p: (-p[1], p[0])):
            if n < least:
                break
            x, y = self.lives[a], self.lives[b]
            last = min(x.died or end + 1, y.died or end + 1) - 1
            start = max(x.born, y.born)
            of_x, of_y = [{i for i in changed[k] if start < i <= last} for k in (a, b)]
            fx, fy = x.at(last), y.at(last)
            nested = fx.path == fy.path and (fx.first <= fy.first <= fy.last <= fx.last or fy.first <= fx.first <= fx.last <= fy.last)
            if nested or last <= start:
                continue
            yield {"a": self.place(a, last), "b": self.place(b, last), "test": x.test or y.test, "together_in_small_commits": n, "together": len(of_x & of_y),
                   "a_alone": len(of_x - of_y), "b_alone": len(of_y - of_x), "close": round(source.close(fx.body, fy.body), 2),
                   "one_calls_the_other": fx.name in fy.body.refs or fy.name in fx.body.refs, "alive_at_the_end": last == end}

    def corrections(self):
        for s in self.past.siblings:
            at = s["at"]
            if not self.lives[s["id"]].alive(at) or self.lives[s["id"]].at(at) is None:
                continue
            yield {**self.commit(at), "subject_says_fix": s["says_fix"], "changed": self.place(s["id"], at), "sibling": self.place(s["sibling"], at - 1),
                   "test": is_test(self.lives[s["id"]].at(at).path), "close": round(s["close"], 2), "held_by": s["held_by"], "around": list(s["pattern"]), "removed": list(s["removed"]),
                   "added": list(s["added"]), "outcome": s["outcome"], "then": self.commit(s["then"]) if s["then"] != at else None}

    def removals(self):
        for r in self.past.removed:
            f = self.lives[r["id"]].at(r["at"] - 1)
            yield {**self.commit(r["at"]), "function": self.place(r["id"], r["at"] - 1), "test": is_test(f.path), "language": source.language(f.path), "tokens": f.body.size,
                   "added": self.commit(self.lives[r["id"]].born), "used_in_code_before": r["used_in_code"], "used_in_tests_before": r["used_in_tests"],
                   "replaced_by": self.place(r["replaced_by"], r["at"]) if r["replaced_by"] is not None else None,
                   "came_back": r["back"] and {**self.commit(r["back"]["at"]), "as": self.place(r["back"]["id"], r["back"]["at"])}}

    def never_called(self):
        for u in self.past.unused:
            f = self.lives[u["id"]].at(u["listed"])
            yield {"listed": self.commit(u["listed"]), "function": self.place(u["id"], u["listed"]), "language": source.language(f.path), "tokens": f.body.size,
                   "method": len(f.scope) > 0, "named_in_tests": u["in_tests"], "outcome": u["outcome"], "then": self.commit(u["then"])}

    # -- a ration of speech -------------------------------------------------------------------------------------

    def ration(self, copies, repairs):
        """All is noted in silence; every `BUDGET` commits, the best alert not told yet whose two functions are still there is said."""
        true = {c["new"]["id"]: c for c in [*copies, *repairs] if not c["test"] and c["read"] and not c["only_in_tests"] and not c["with_its_file"]}
        lines = lambda c: c["new"]["lines"][1] - c["new"]["lines"][0] + 1
        waiting, told, messages = {}, set(), []
        for at in range(len(self.commits)):
            for a in self.said.get(at, ()):
                if a["way"] == "noted" or a["test"] or a["whole"] or a["new"] is None or not a["old"]:
                    continue
                key = a["new"]
                old = waiting.get(key)
                if old is None or a["chance"] > old[0]:
                    waiting[key] = (a["chance"], a["old"][0], at)
            if (at + 1) % BUDGET:
                continue
            there = [(round(c, 2), self.lives[n].at(at).last - self.lives[n].at(at).first, -n) for n, (c, o, _) in waiting.items()
                     if n not in told and self.lives[n].alive(at) and self.lives[o].alive(at)]
            if there:
                number = -max(there)[2]
                chance, old, since = waiting[number]
                told.add(number)
                messages.append({"at": at, "new": number, "old": old, "since": since, "chance": chance, "proved": number in true})
        total = sum(map(lines, true.values()))
        reached = sum(lines(true[m["new"]]) for m in messages if m["proved"])
        pairs = [self.pair(m["at"], self.side(m["at"], m["new"], {}), self.side(m["at"], m["old"], {})) for m in messages]
        return messages, pairs, {"messages": len(messages), "already proved by the history": sum(m["proved"] for m in messages),
                                 "repeated lines reached": reached, "repeated lines added": total}

    # -- over the life of the repository ------------------------------------------------------------------------

    def curve(self, path):
        snaps = {r["at"]: r["snapshot"] for r in self.rows if r.get("snapshot")}
        with path.open("w", newline="") as out:
            w = csv.writer(out)
            w.writerow(["commits", "commit", "date", "functions", "function_lines", "copies_same_code", "copies_same_code_lines", "sci_duplicates", "sci_duplicate_statements",
                        "sci_duplicates_all", "sci_duplicate_statements_all", "sci_slow", "sci_slow_all"])
            for at in sorted(snaps):
                live = [x.at(at) for x in self.lives if x.alive(at) and not x.test]
                groups = defaultdict(list)
                for f in live:
                    if f.body.size >= self.past.least:
                        groups[f.body.same].append(f.last - f.first + 1)
                extra = [n for g in groups.values() for n in sorted(g)[1:]]
                s = snaps[at]
                get = lambda kind, what: "" if s[kind] is None else s[kind][what]
                w.writerow([at + 1, self.commits[at][0], self.commits[at][1][:10], len(live), sum(f.last - f.first + 1 for f in live), len(extra), sum(extra),
                            get("duplicates", "found"), get("duplicates", "statements"), get("duplicates_all", "found"), get("duplicates_all", "statements"),
                            get("slow", "found"), get("slow_all", "found")])
