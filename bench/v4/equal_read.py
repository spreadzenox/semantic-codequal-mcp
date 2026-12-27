"""Pairs said equal whose text is not the same up to a renaming, to be read.

    families proof <repository>... > proof.jsonl
    python3 -I bench/v4/equal_read.py proof.jsonl <folder of language/repository>/

A machine sorts out the pairs that are the same words; whether the others do
the same is for a reader to say.
"""
import difflib
import glob
import json
import re
import sys

WORD = re.compile(r"""\"(?:\\.|[^\"\\])*\"|'(?:\\.|[^'\\])*'|[A-Za-z_$@]\w*|\d[\w.]*|\S""", re.S)


def lines(root, repo, member):
    path, first, last = member
    found = glob.glob(f"{root}/*/{repo}/{path}")
    return open(found[0], errors="replace").read().split("\n")[first - 1:last] if found else []


def words(text):
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    text = re.sub(r"(?m)(^|\s)(//|#(?!\{|include|if|end|else|define)).*$", "", text)
    return [w for w in WORD.findall(text) if w not in ";,(){}"]


def same(a, b):
    a, b = words(a), words(b)
    there, back = {}, {}
    for x, y in zip(a, b):
        if re.match(r"[A-Za-z_$@]", x) and re.match(r"[A-Za-z_$@]", y):
            if there.setdefault(x, y) != y or back.setdefault(y, x) != x:
                return False
        elif x != y:
            return False
    return len(a) == len(b)


if __name__ == "__main__":
    equal = [r for r in map(json.loads, open(sys.argv[1])) if (r["verdict"] or "").startswith("Equal")]
    left = 0
    for r in equal:
        a, b = (lines(sys.argv[2], r["repo"], m) for m in r["members"][:2])
        if same("\n".join(a), "\n".join(b)):
            continue
        left += 1
        print("=====", r["repo"], r["kind"], r["members"][0], r["members"][1], r["verdict"].split("assuming: ")[-1])
        for line in difflib.unified_diff([x.strip() for x in a], [x.strip() for x in b], lineterm="", n=0):
            if not line.startswith(("---", "+++", "@@")):
                print(line[:150])
    print(f"{len(equal)} equal; {left} not the same text up to a renaming")
