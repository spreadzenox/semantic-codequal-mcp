#!/usr/bin/env python3
"""Precision and coverage of `resolve_bench --dump` against what the compiler says.

    compare.py <dir of compiler .tsv> <ours.jsonl> --repo DIR --lib DIR... [--wrong N] [--missed N] [--declared N]
"""
import argparse
import collections
import json
import random
import re
from pathlib import Path

ap = argparse.ArgumentParser()
ap.add_argument("truth")
ap.add_argument("ours")
ap.add_argument("--repo", required=True)
ap.add_argument("--lib", action="append", default=[])
for name in ("wrong", "missed", "declared", "followed"):
    ap.add_argument(f"--{name}", type=int, default=0)
ap.add_argument("--only", default="")
opts = ap.parse_args()

texts = {}


def text(path):
    if path not in texts:
        texts[path] = Path(path).read_bytes()
    return texts[path]


truth = collections.defaultdict(list)
files = set()
for file in Path(opts.truth).glob("*.tsv"):
    for line in open(file):
        path, lo, hi, *rest = line.rstrip("\n").split("\t")
        files.add(path)
        truth[path, int(lo), int(hi)].append(rest)

HEAD = re.compile(r"^(\s*)(?:pub )?(?:unsafe |default |auto )*(impl|trait)\b(.*)$")


def clean(ty):
    """The head of a type written in a declaration, as the driver says it."""
    ty = ty.strip()
    if ty.startswith("&"):
        return "&" + clean(re.sub(r"^&\s*('\w+ )?\s*(mut )?", "", ty))
    if ty.startswith("["):
        return "[;]" if ";" in ty else "[]"
    if ty.startswith("*"):
        return "*"
    if ty.startswith("("):
        return "()"
    if ty.startswith("dyn "):
        return "dyn"
    return re.sub(r"<.*", "", ty, flags=re.S).split("::")[-1].strip()


def skip(s):
    """`s` after the generics it starts with."""
    if not s.startswith("<"):
        return s
    depth = 0
    for i, c in enumerate(s):
        if c == "<":
            depth += 1
        elif c == ">" and s[i - 1] != "-":
            depth -= 1
            if depth == 0:
                return s[i + 1 :]
    return s


def holder(path, lo):
    """(type, trait) around the function that starts at `lo` in a declaration file."""
    data = text(path)
    start = data.rfind(b"\n", 0, lo) + 1
    line = data[start : data.find(b"\n", lo)]
    pad = len(line) - len(line.lstrip())
    at = start
    while at > 0:
        prev = data.rfind(b"\n", 0, at - 1) + 1
        line = data[prev : at - 1].decode(errors="replace")
        at = prev
        if line.strip() and len(line) - len(line.lstrip()) < pad:
            m = HEAD.match(line)
            if not m:
                return "", ""
            if m[2] == "trait":
                return "", re.match(r"\s*(\w+)", m[3])[1]
            s = skip(m[3].strip())
            s = re.sub(r"\s*(where\b.*)?\{.*$", "", s)
            depth = 0
            for i in range(len(s)):
                depth += {"<": 1, "(": 1, "[": 1, ">": -1 if s[i - 1] != "-" else 0, ")": -1, "]": -1}.get(s[i], 0)
                if depth == 0 and s.startswith(" for ", i):
                    return clean(s[i + 5 :]), clean(s[:i]).lstrip("!")
            return clean(s), ""
    return "", ""


def last(name):
    return re.split(r"[.:]+", name.strip())[-1]


def same(name, place, got):
    """Is our answer the definition `name` at `place`?"""
    gname, gplace, _ = got
    _, of, trait, own = name.split("|")
    if place:
        path, _, at = place.partition("#")
        gpath, _, gat = gplace.partition("#")
        if path != gpath:
            return False
        if not gat:
            return last(gname) == own
        lo, hi = map(int, gat.split("-"))
        return lo <= int(at.split("-")[0]) < hi and (own == "?" or last(gname) == own or own == last(gname))
    if last(gname) != own:
        return False
    gpath, _, gat = gplace.partition("#")
    if not gpath:
        return True  # a name no declaration was found for
    for lib in opts.lib:
        file = f"{lib}/{gpath}"
        if gat and Path(file).exists():
            gof, gtrait = holder(file, int(gat.split("-")[0]))
            return (gtrait == trait) and (not of or gof == of or gof in ("T", "F", "I", "Self") or alias(gof, of))
        if Path(file).exists():
            return True
    return False


def alias(a, b):
    return {a, b} <= {"&", "&T"} or a.lstrip("&") == b.lstrip("&") and ("T" in (a, b))


def show(key):
    data = text(f"{opts.repo}/{key[0]}")
    line = data[: key[1]].count(b"\n") + 1
    s = data[key[1] : key[2]].decode(errors="replace").replace("\n", " ")
    s = re.sub(r"\s+", " ", s)
    return f"{key[0]}:{line}  " + (s if len(s) < 110 else s[:40] + " … " + s[-65:])


count = collections.Counter()
by_kind = collections.defaultdict(collections.Counter)
where = collections.defaultdict(collections.Counter)
lists = collections.defaultdict(list)
total = 0
for line in open(opts.ours):
    answer = json.loads(line)
    path, (lo, hi), targets = answer["path"], answer["bytes"], answer["targets"]
    # Name, place (file, first and last byte), kind.
    got = ["", "", "unknown"]
    if len(targets) > 1:
        got = [" | ".join(t["name"] for t in targets), "", "one-of"]
    elif targets:
        t = targets[0]
        place = t.get("file", "")
        if t["kind"] == "function":
            place += f"#{t['start']}-{t['end']}"
        got = [t["name"], place, "seen" if answer["observed"] else "library" if t["library"] else "repo"]
    if path not in files:
        continue
    total += 1
    key = path, lo, hi
    wants = truth.get(key)
    if not wants:
        count["not judged"] += 1
        lists["unjudged"].append((key, None, got))
        continue
    kind = wants[0][2]
    if got[2] in ("unknown", "one-of"):
        verdict = "unknown" if kind != "value" else "value, unknown"
    elif kind == "macro":
        verdict = "right" if last(wants[0][0].split("|")[-1]) == last(got[0]).rstrip("!") else "wrong"
    elif kind == "value":
        verdict = "followed"
    elif any(same(w[3], w[4], got) for w in wants):
        verdict = "right"
    elif any(same(w[0], w[1], got) for w in wants):
        verdict = "declared"
    else:
        verdict = "wrong"
    if got[2] == "seen":
        verdict = "seen " + verdict
    count[verdict] += 1
    by_kind[kind][verdict] += 1
    where[got[2]][verdict] += 1
    lists[verdict.replace("seen ", "seen-")].append((key, wants[0], got))
right, wrong = count["right"] + count["declared"], count["wrong"]
seen = count["seen right"] + count["seen declared"]
known = sum(v for k, v in count.items() if k not in ("not judged", "value, unknown"))
print(f"{total} calls in files the compiler read; {dict(count)}")
print(f"precision {100 * right / max(right + wrong, 1):.2f} %, of which only declared {count['declared']}; "
      f"recall {100 * right / max(known, 1):.1f} % of {known} judged calls; "
      f"seen: {100 * seen / max(seen + count['seen wrong'], 1):.1f} % right")
for title, table in (("kind", by_kind), ("where", where)):
    for k, c in table.items():
        print(f"  {title} {k:9} {dict(c)}")
rng = random.Random(1)
for title, n in (("wrong", opts.wrong), ("seen-wrong", opts.wrong // 3), ("unknown", opts.missed), ("declared", opts.declared), ("followed", opts.followed), ("unjudged", opts.followed)):
    rows = [r for r in lists[title] if opts.only in str(r)]
    for key, want, got in sorted(rng.sample(rows, min(n, len(rows))), key=lambda r: r[0]):
        print(f"{title}: {show(key)}\n     is {want}\n    got {got}")
