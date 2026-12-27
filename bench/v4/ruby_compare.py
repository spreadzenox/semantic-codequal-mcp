#!/usr/bin/env python3
"""Static answers against what a test suite really called.

    resolve_bench --dump answers.jsonl REPO
    ruby_compare.py answers.jsonl calls.<pid>... [--wrong N]

The calls come from `ruby_trace.rb`. An answer is right when the function named
is the one that ran, or when its class is an ancestor of the receiver and an heir
redefines it (counted apart: "overridden"). Lines never reached say nothing.

Two things the trace cannot tell. A `let(:x)` runs inside rspec-core, whatever the
group: the answer is right when it points at a `let` or `subject` of that name, and
it is counted apart ("let"). A method a mock replaced ran the mock: left out ("mocked").
"""
import argparse
import collections
import json
import os
import random
import re

LET = re.compile(r"\b(let|let_it_be|subject|def_delegators?)!?\b")
source = {}
GROUPS = ["repo", "library", "class", "named", "by named", "seen", "one-of", "unknown"]


def text(root, place):
    path, _, line = place.rpartition(":")
    if path not in source:
        try:
            source[path] = open(os.path.join(root, path), encoding="utf-8", errors="replace").read().split("\n")
        except OSError:
            source[path] = []
    lines = source[path]
    return lines[int(line) - 1] if 0 < int(line or 0) <= len(lines) else ""


def facts(files):
    out = collections.defaultdict(list)
    for file in files:
        for line in open(file, encoding="utf-8", errors="replace"):
            part = line.rstrip("\n").split("\t")
            if len(part) == 7:
                path, at, called, method, owner, defined, above = part
                out[path, int(at), called].append((method, owner, defined, above.split(" ")))
    return out


def judge(kind, owner, defined, name, seen, root):
    if all("method_double.rb" in place or "/mocha/" in place for _, _, place, _ in seen):
        return "mocked"
    if kind == "repo" and any("memoized_helpers.rb" in place for _, _, place, _ in seen):
        line = text(root, defined)
        if LET.search(line) and (name in line or "subject" in line):
            return "let"
    owner = owner.replace(".", "::")
    best = "wrong"
    for method, real, place, above in seen:
        if kind == "repo" and place == defined:
            return "right"
        if owner in (real, real.lstrip(".")):
            if kind != "repo" or place == "c":
                return "right"
            # `[:a, :b].each { |m| define_method(m) }`: the word or the block, as you like.
            if name in text(root, defined) and re.search(r"define_method|class_eval|<<", text(root, place)):
                return "right"
        elif owner in above or "." + owner in above:
            best = "overridden"
        elif kind == "named" and owner.rsplit("::", 1)[0] in [a.lstrip(".") for a in above]:
            best = "right"
    return best


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("answers")
    parser.add_argument("calls", nargs="+")
    parser.add_argument("--root", default=".", help="the repository")
    parser.add_argument("--strict", action="store_true", help="leave out what rests on names")
    parser.add_argument("--only", help="show the wrong answers of this group")
    parser.add_argument("--wrong", type=int, default=0)
    options = parser.parse_args()
    seen = facts(options.calls)
    count = collections.defaultdict(collections.Counter)
    wrong = []
    for line in open(options.answers, encoding="utf-8"):
        answer = json.loads(line)
        path, at, name, observed = answer["path"], answer["name_line"], answer["name"] or "?", answer["observed"]
        kind, owner, defined, method = "unknown", answer["why"], "", ""
        targets = answer["targets"]
        if len(targets) > 1:
            kind, owner = "one-of", " | ".join(t["name"] for t in targets)
        for t in targets[:1] if len(targets) == 1 else []:
            kind, owner = {"class": "class", "library": "named"}.get(t["kind"], "library" if t["library"] else "repo"), t["name"]
            if t["kind"] == "function":
                owner, defined, method = t["class"] or "", f"{t['file']}:{t['line']}", t["path"].rsplit(".", 1)[-1]
        look = "initialize" if method == "initialize" and name == "new" else name
        found = seen.get((path, at, look)) or seen.get((path, at, name))
        basis = "named" if answer["basis"] == "Named" else None
        group = "seen" if observed else basis and f"by {basis}" or kind
        if kind == "unknown":
            count["unknown"]["reached" if found else "not reached"] += 1
            continue
        if not found:
            count[group]["not reached"] += 1
            continue
        if kind == "one-of":
            verdict = "wrong"
            if any("memoized_helpers.rb" in place for _, _, place, _ in found) and set(owner.split(" | ")) == {name}:
                verdict = "let"
            for one in owner.split(" | "):
                if any(real.lstrip(".").replace("::", ".") == one.rsplit(".", 1)[0] for _, real, _, _ in found):
                    verdict = "right"
        else:
            verdict = judge(kind, owner, defined, method or name, found, options.root)
        count[group][verdict] += 1
        if verdict == "wrong" and options.only in (None, group):
            wrong.append((group, path, at, name, kind, owner, defined, found[0][1:3]))
    total = collections.Counter()
    for group in GROUPS:
        c = count[group]
        judged = c["right"] + c["let"] + c["overridden"] + c["wrong"]
        share = f"{100 * (judged - c['wrong']) / judged:.1f} %" if judged else ""
        print(f"{group:9} right {c['right']:6} let {c['let']:5} overridden {c['overridden']:5} wrong {c['wrong']:5}  {share:8} not reached {c['not reached']} mocked {c['mocked']}"
              + (f" reached {c['reached']}" if group == "unknown" else ""))
        if group not in ("seen", "one-of", "unknown") and not (options.strict and group.startswith("by ")):
            total.update(c)
    judged = total["right"] + total["let"] + total["overridden"] + total["wrong"]
    if judged:
        print(f"exact answers judged: {judged}, right {100 * (judged - total['wrong']) / judged:.2f} %")
    random.Random(1).shuffle(wrong)
    for one in wrong[: options.wrong]:
        print("  ", *one)


if __name__ == "__main__":
    main()
