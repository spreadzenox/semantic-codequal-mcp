"""count.py <folder>: where the list and the audit put the functions that their authors made one of. RULE.md, "The count"."""
import collections
import glob
import hashlib
import json
import lzma
import math
import re
import sys

import numpy as np

TOPS = (10, 20, 50, 300, 10**9)
sha = lambda s: hashlib.sha256(s.encode()).hexdigest()


def holds(places, wanted, fifth):
    """How many of the functions of a family have a place of their own in an entry."""
    got = set()
    for i, w in enumerate(wanted):
        size = w["last"] - w["first"] + 1
        for path, first, last in places:
            both = min(last, w["last"]) - max(first, w["first"]) + 1
            if path == w["path"] and 2 * both >= size and (not fifth or 5 * both >= last - first + 1):
                got.add(i)
    return len(got)


def entries(row, what):
    if what == "list":
        return None if row.get("failed") else [[(p[0], p[2], p[3]) for p in e["places"] + e["also"]] for e in row.get("list", ())]
    found = row.get(what)
    if found is None:
        return None
    place = lambda s: re.match(r"(.+):(\d+)-(\d+) ", s + " ")
    return [[(m[1], int(m[2]), int(m[3])) for m in map(place, p["at"] or ()) if m] for p in found]


def shuffled(n, m, k):
    """The share of shuffled lists of n that have one of m in their first k."""
    if m == 0:
        return 0.
    if k >= n or n - m < k:
        return 1.
    return 1 - math.exp(sum(math.log(n - m - i) - math.log(n - i) for i in range(k)))


def rows(folder):
    for f in sorted(glob.glob(folder + "/*.xz")):
        for l in lzma.open(f, "rt"):
            yield json.loads(l)


def families(folder):
    for r in rows(folder):
        lists = {w: entries(r, w) for w in ("list", "audit", "audit--all")}
        for n, f in enumerate(r["families"]):
            places = f["places"]
            inside = any(a is not b and a["path"] == b["path"] and a["first"] <= b["last"] and b["first"] <= a["last"] for a in places for b in places)
            out = dict(repo=r["repo"], commit=r["commit"], n=n, agent=r["agent"], inside=inside, old=f["old"], like=f["like"], made=f["target"]["made"], failed=r.get("failed"), took=r.get("took"),
                       tokens=min(p["tokens"] for p in places), count=len(places), lang=places[0]["path"].rsplit(".", 1)[-1].lower(),
                       file=len({p["path"] for p in places}) == 1, name=len({p["name"].rsplit(".", 1)[-1] for p in places}) == 1, places=places)
            for what, found in lists.items():
                if found is None:
                    continue
                close = [i for i, e in enumerate(found) if holds(e, places, True) >= 2]
                wide = [i for i, e in enumerate(found) if holds(e, places, False) >= 2]
                out[what] = dict(n=len(found), at=close[0] + 1 if close else None, all=[i + 1 for i in close], wide=wide[0] + 1 if wide else None)
                if what == "list":
                    out[what]["entry"] = {k: r["list"][close[0]].get(k) for k in ("kind", "rank", "chance", "statements", "count")} if close else None
                    order = sorted(range(len(found)), key=lambda i: -(r["list"][i].get("chance") or 0))
                    out[what]["by_chance"] = next((k + 1 for k, i in enumerate(order) if i in set(close)), None)
            yield out


def mean(fs, value):
    """Each commit the same in its repository, each repository the same."""
    by = collections.defaultdict(lambda: collections.defaultdict(list))
    for f in fs:
        by[f["repo"]][f["commit"]].append(value(f))
    return np.array([np.mean([np.mean(v) for v in c.values()]) for c in by.values()])


def told(name, fs, what="list", draws=2000):
    fs = [f for f in fs if what in f]
    if not fs:
        return
    rng, cells = np.random.default_rng(5), []
    for k in TOPS:
        each = mean(fs, lambda f: bool(f[what]["at"] and f[what]["at"] <= k))
        low, high = np.percentile(each[rng.integers(0, len(each), (draws, len(each)))].mean(1), [2.5, 97.5])
        cells.append(f"{100 * each.mean():5.1f} ({100 * low:.0f}-{100 * high:.0f})")
    print(f"{name:34} {len(fs):5} {len({f['repo'] for f in fs}):4}  " + "  ".join(cells))


if __name__ == "__main__":
    fs = list(families(sys.argv[1]))
    told("one in another too", fs)
    fs = [f for f in fs if not f["inside"]]
    print(len(fs), "families", len({(f["repo"], f["commit"]) for f in fs}), "commits", len({f["repo"] for f in fs}), "repositories; failed", collections.Counter(str(f["failed"])[:40] for f in fs))
    print(f"{'':34} {'fam':>5} {'repo':>4}  first 10, 20, 50, 300, whole")
    for what in ("list", "audit", "audit--all"):
        told(what, fs, what)
    good = [f for f in fs if "list" in f]
    for name, value in (("list, whole files too", lambda f, k: bool(f["list"]["wide"] and f["list"]["wide"] <= k)), ("by the chance alone", lambda f, k: bool(f["list"]["by_chance"] and f["list"]["by_chance"] <= k)),
                        ("shuffled", lambda f, k: shuffled(f["list"]["n"], len(f["list"]["all"]), min(k, f["list"]["n"])))):
        print(f"{name:46}" + "  ".join(f"{100 * mean(good, lambda f: value(f, k)).mean():5.1f}        " for k in TOPS))
    cut = lambda key, edges: [(f"{key} {a}-{b}", lambda f, a=a, b=b: a <= f[key] < b) for a, b in zip(edges, edges[1:])]
    groups = [(f"length {a}-{b}", lambda f, a=a, b=b: a <= f["list"]["n"] < b) for a, b in ((0, 51), (51, 301), (301, 1001), (1001, 10**6))]
    groups += cut("like", (.4, .6, .8, 1.01)) + cut("tokens", (25, 50, 100, 200, 10**6)) + cut("count", (2, 3, 4, 100))
    groups += [(f"{key} {v}", lambda f, key=key, v=v: f[key] is v) for key in ("old", "agent", "made", "file", "name") for v in (True, False)]
    groups += [(l, lambda f, l=l: f["lang"] == l) for l, n in collections.Counter(f["lang"] for f in good).most_common(12)]
    for name, keep in groups:
        told(name, [f for f in good if keep(f)])
    seen, absent = set(), []
    for f in sorted(good, key=lambda f: sha(f["repo"] + f["commit"] + str(f["n"]))):
        if f["list"]["at"] is None and f["repo"] not in seen:
            seen.add(f["repo"]), absent.append(f)
    with open(sys.argv[2], "w") if len(sys.argv) > 2 else open("/dev/null", "w") as o:
        o.writelines(json.dumps(f) + "\n" for f in fs)
    print("absent:", len([f for f in good if f["list"]["at"] is None]))
    for f in absent[:20]:
        print(" ", f["repo"], f["commit"][:10], f["n"], f["lang"], f["tokens"], f["like"], "wide" if f["list"]["wide"] else "")
