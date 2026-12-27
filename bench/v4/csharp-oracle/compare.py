#!/usr/bin/env python3
"""Compare the calls sci resolves with the compiler's answer.

    compare.py <dump of resolve_bench> <truth.tsv> [--show N] [--only KIND]

A call is right when the declaration is the same: same file and byte in the
repository, same full name and parameter types in a library.
"""
import argparse
import json
import re
from collections import Counter


def types(head: str, name: str) -> list[str]:
    """Parameter types of a declaration written in C#."""
    head = attributes(head)
    at = head.find("(", max(head.find(name), 0))
    if at < 0:
        return []
    depth, part, parts = 0, "", []
    for c in head[at + 1:]:
        if c in "(<[":
            depth += 1
        if c in ")>]":
            depth -= 1
            if depth < 0:
                break
        if c == "," and depth == 0:
            parts.append(part)
            part = ""
        else:
            part += c
    if part.strip():
        parts.append(part)
    out = []
    for p in parts:
        p = re.sub(r"\[[A-Z][^\]]*\]", "", p.split("=")[0]).strip()
        words = p.split(" ")
        out.append(plain(" ".join(words[:-1])))
    return out


def attributes(head: str) -> str:
    """The declaration without its attributes; array brackets stay."""
    out, depth, quoted = [], 0, False
    for i, c in enumerate(head):
        if c == '"' and depth:
            quoted = not quoted
        if quoted:
            continue
        if c == "[" and (depth or re.match(r"\[\s*[A-Za-z_]", head[i:]) and not re.search(r"[\w>?\])]$", "".join(out[-1:]))):
            depth += 1
        if not depth:
            out.append(c)
        if c == "]" and depth:
            depth -= 1
    return "".join(out)


def plain(ty: str) -> str:
    ty = re.sub(r"\b(this|ref|out|in|params|scoped|readonly|global::)\b\s*", "", ty)
    ty = re.sub(r"[\w]+(::|\.)", "", ty)
    # Names of tuple elements.
    ty = re.sub(r"\(([^()]*)\)", lambda m: "(" + ",".join(p.split()[0] for p in m[1].split(",") if p.split()) + ")", ty)
    ty = re.sub(r"\w+", lambda m: WORDS.get(m[0], m[0]), ty)
    return ty.replace("?", "").replace(" ", "")


WORDS = dict(
    string="String", object="Object", int="Int32", uint="UInt32", long="Int64", ulong="UInt64", short="Int16",
    ushort="UInt16", byte="Byte", sbyte="SByte", bool="Boolean", char="Char", float="Single", double="Double",
    decimal="Decimal", nint="IntPtr", nuint="UIntPtr",
)


def bare(name: str) -> str:
    first, dot, rest = name.partition(".")
    if first in WORDS:
        name = f"System.{WORDS[first]}{dot}{rest}"
    return re.sub(r"<[^<>]*(<[^<>]*(<[^<>]*>)*[^<>]*>)*[^<>]*>|`\d+", "", name).removeprefix("global::")


def main() -> None:
    a = argparse.ArgumentParser()
    a.add_argument("dump")
    a.add_argument("truth")
    a.add_argument("--show", type=int, default=0)
    a.add_argument("--only")
    a = a.parse_args()
    truth = {}
    for line in open(a.truth, encoding="utf-8"):
        file, start, end, made, kind, *rest = line.rstrip("\n").split("\t")
        truth[file, int(end), made] = (int(start), kind, rest)
    verdicts, wrong, unresolved = Counter(), {}, Counter()
    matched = set()
    for line in open(a.dump, encoding="utf-8"):
        answer = json.loads(line)
        file, (start, end), reason = answer["path"], answer["bytes"], answer["answer"]
        key = next((k for k in ((file, end, "new"), (file, end, "call")) if k in truth), None)
        if key is None:
            verdicts["not seen by the compiler"] += 1
            continue
        matched.add(key)
        _, kind, rest = truth[key]
        if kind == "?":
            verdicts["compiler does not know"] += 1
            continue
        name, wants, places = bare(rest[0]), [plain(t) for t in rest[1].split("|") if t], rest[2].split()
        others = [[plain(t) for t in o.split("|") if t] for o in rest[4].split(";")] if len(rest) > 4 and rest[4] else []

        def overload(says: list[str]) -> str:
            """An overload that the project's version of the library lacks is no error of resolution."""
            return "right" if says == wants else "overload of another version" if others and says not in others else "wrong overload"
        if reason not in ("Repo", "Library", "OneOf"):
            verdicts[f"unresolved"] += 1
            unresolved[reason, kind] += 1
            wrong.setdefault(f"unresolved {reason}", []).append((file, start, end, name, wants, places, []))
            continue
        # A class stands for a constructor nobody wrote.
        group = [
            (f"{t['file']}:{t['start']}", t["name"], t["head"]) if t["kind"] == "function" else (f"{t.get('file', '')}:0", t["name"], "")
            for t in answer["targets"]
        ]

        def same(place: str, full: str, head: str) -> str:
            if places:
                if place in places:
                    return "right"
                # The compiler places a primary constructor on its class.
                if name.endswith(".ctor") and head.startswith("(") and any(
                    place.rpartition(":")[0] == p.rpartition(":")[0]
                    and 0 < int(place.rpartition(":")[2]) - int(p.rpartition(":")[2]) < 400
                    for p in places
                ):
                    return "right"
                if place.endswith(":0") and not head:
                    # A class without a constructor of its own.
                    ok = name.endswith(".ctor") and bare(full).split(".")[-1] == name.split(".")[-2]
                    return "right" if ok else "wrong target"
                return "wrong overload" if bare(full).split(".")[-1] == name.split(".")[-1] else "wrong target"
            full = bare(full)
            if name.endswith("..ctor"):
                owner = name[:-6]
                if full not in (owner, owner + "." + owner.split(".")[-1]):
                    return "wrong target"
                if not head:
                    return "right"
                return overload(types(head, full.split(".")[-1] + "("))
            if full != name:
                return "other class" if full.split(".")[-1] == name.split(".")[-1] else "wrong target"
            if not head:
                return "right (name only)"
            short = full.split(".")[-1]
            return overload(types(head, short))

        said = [same(*g) for g in group]
        verdict = f"{reason}: {said[0]}" if len(said) == 1 else f"OneOf: {'holds it' if 'right' in said else 'misses it'}"
        verdicts[verdict] += 1
        if "right" not in verdict and "holds" not in verdict:
            wrong.setdefault(verdict, []).append((file, start, end, name, wants, places, group))
    total = sum(verdicts.values())
    for k, v in sorted(verdicts.items(), key=lambda x: -x[1]):
        print(f"{v:7} {100 * v / total:5.1f}%  {k}")
    good = sum(v for k, v in verdicts.items() if k.split(": ")[-1].startswith("right"))
    bad = sum(v for k, v in verdicts.items() if ": wrong" in k or ": other" in k)
    newer = sum(v for k, v in verdicts.items() if "another version" in k)
    known = good + bad + newer + verdicts["unresolved"] + sum(v for k, v in verdicts.items() if k.startswith("OneOf"))
    print(f"precision {100 * good / max(good + bad + newer, 1):.2f}%  ({good} right, {bad} wrong, {newer} overloads the project's version lacks); right for {100 * good / max(known, 1):.1f}% of the {known} calls the compiler knows")
    print("calls the compiler sees and sci does not:", len([k for k in truth if k not in matched and truth[k][1] != 'nameof']), " unresolved:", dict(unresolved.most_common(12)))
    for verdict, items in wrong.items():
        if verdict.startswith("unresolved") and not a.only:
            continue
        if a.only and a.only not in verdict:
            continue
        step = max(len(items) // a.show, 1) if a.show else 0
        for file, start, end, name, wants, places, group in (items[::step][:a.show] if a.show else []):
            print(f"[{verdict}] {file}:{start}-{end}\n    want {name}({', '.join(wants)}) {places}")
            for g in group[:3]:
                print(f"    said {g[1]}  {g[0]}  {g[2][:230]}")


if __name__ == "__main__":
    main()
