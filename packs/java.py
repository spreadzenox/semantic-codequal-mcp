#!/usr/bin/env python3
"""Declarations of the Java and Android libraries, for the Java and Kotlin resolver.

    packs/java.py [DEST]    # default: target/declarations/java

Android writes its whole public interface, that of the JDK included, in one text file that
its build compares with the code: `api/current.txt` of `platform/frameworks/base`, under the
Apache licence. This turns it into Java files without bodies, one per package:

    DEST/jdk/…       java.*, javax.*
    DEST/android/…   the rest

Android 11 is the last version whose file still has the JDK. What Java got since then, and what
Android leaves out of it, is in `packs/java.txt`, in the same form and written for this pack.
Nothing that is fetched is run.
"""
import base64
import re
import sys
import urllib.request
from pathlib import Path

TAG = "android-11.0.0_r48"
URL = f"https://android.googlesource.com/platform/frameworks/base/+/refs/tags/{TAG}/api/current.txt?format=TEXT"
# Hardly called by anybody, or only a corner of the package.
LEFT_OUT = re.compile(r"java\.awt|java\.beans|javax\.microedition|android\.(opengl|renderscript|R$)")
WORDS = "public protected private static final abstract default synchronized native strictfp transient volatile sealed".split()
ANNOTATION = re.compile(r"@(?!interface)[\w.]+")
LETTERS = "abcdefghijklmnopqrstuvwxyz"


def bare(text):
    """`text` without its annotations."""
    out, at = [], 0
    while found := ANNOTATION.search(text, at):
        out.append(text[at : found.start()])
        at = found.end()
        if at < len(text) and text[at] == "(":
            depth = 0
            while True:
                depth += (text[at] == "(") - (text[at] == ")")
                at += 1
                if not depth:
                    break
        while at < len(text) and text[at] == " ":
            at += 1
    return "".join(out) + text[at:]


def pieces(text):
    """`text` cut at the commas that no bracket holds."""
    depth, out = 0, [""]
    for letter in text:
        depth += (letter in "<(") - (letter in ">)")
        if letter == "," and not depth:
            out.append("")
        else:
            out[-1] += letter
    return [part.strip() for part in out if part.strip()]


def member(line, owner):
    """One member as Java writes it, or None when nobody can call it."""
    kind, _, rest = bare(line).partition(" ")
    rest = rest.rstrip(";").split("; //")[0].strip()
    if kind == "enum_constant":
        owner["constants"].append(rest.split("=")[0].split()[-1])
        return None
    if kind in ("field", "property"):
        # Its value only says how large it is.
        return rest.split(" = ")[0].split("; ")[0].rstrip(";") + ";"
    if kind not in ("method", "ctor"):
        raise ValueError(line)
    head, _, tail = rest.partition("(")
    params, _, after = tail.rpartition(")")
    words = head.split(" ")
    if kind == "ctor":
        head = " ".join(w for w in words[:-1]) + " " + words[-1].split(".")[-1]
    listed = pieces(params)
    named = ", ".join(f"{ty} {LETTERS[i % 26]}{i // 26 or ''}" for i, ty in enumerate(listed))
    value = re.search(r"\bdefault (.+)$", after)
    if owner["kind"] == "@interface":
        return f"{head.replace('abstract ', '')}()" + (f" default {value[1]}" if value else "") + ";"
    if owner["kind"] == "enum" and re.fullmatch(r"(.* )?(values\(|valueOf\(String)", f"{head}({params}"):
        return None
    # Java writes no constructor without a body.
    return f"{head}({named})" + (" {}" if kind == "ctor" else ";")


def classes(text):
    """`(package, name of the class, what it says)` of a file of signatures."""
    package, owner = "", None
    for line in text.splitlines():
        line = line.strip()
        if line.startswith("package "):
            package = re.search(r"([\w.]+) \{$", line)[1]
        elif not line or line.startswith("//"):
            continue
        elif line == "}":
            if owner:
                yield package, owner
            owner = None
        elif owner is None:
            head = bare(line).removesuffix("{").strip()
            found = re.match(rf"((?:(?:{'|'.join(WORDS)}) )*)(class|interface|@interface|enum|record) ([\w.]+)(.*)$", head)
            owner = dict(words=found[1], kind=found[2], name=found[3], tail=found[4], constants=[], members=[])
            if owner["kind"] == "enum":
                owner["words"] = owner["words"].replace("abstract ", "").replace("final ", "")
            if owner["kind"] == "interface":
                owner["tail"] = re.sub(r"\bimplements\b", "extends", owner["tail"])
        else:
            written = member(line, owner)
            if written:
                owner["members"].append(written)


def shape(written):
    """What tells two members apart: the name and how it is called."""
    head, _, tail = written.partition("(")
    names = [re.sub(r"\s\w+$", "", p) for p in pieces(tail.rpartition(")")[0])]
    return head.split()[-1], tuple(names), "(" in written


def written(owner, inner, depth):
    pad = "  " * depth
    out = [f"{pad}{owner['words']}{owner['kind']} {owner['name'].split('.')[-1]}{bases(owner['tail'])} {{"]
    if owner["kind"] == "enum":
        out.append(f"{pad}  {', '.join(owner['constants'])};")
    out += [f"{pad}  {line}" for line in owner["members"]]
    for one in inner.get(owner["name"], []):
        out += written(one, inner, depth + 1)
    return out + [pad + "}"]


def bases(tail):
    """`<T> implements A<B> C`, with the commas that Java wants."""
    depth, words = 0, [""]
    for letter in tail:
        depth += (letter == "<") - (letter == ">")
        if letter == " " and not depth:
            words.append("")
        else:
            words[-1] += letter
    out = words[0]
    for before, word in zip(words, words[1:]):
        if word:
            out += ("" if word in ("extends", "implements") or before in ("extends", "implements", words[0]) else ",") + " " + word
    return out


def main():
    dest = Path(next((a for a in sys.argv[1:] if not a.startswith("-")), "target/declarations/java"))
    kept = dest / "current.txt"
    if not kept.exists():
        dest.mkdir(parents=True, exist_ok=True)
        with urllib.request.urlopen(URL, timeout=300) as answer:
            kept.write_bytes(base64.b64decode(answer.read()))
    packages = {}
    ours = Path(__file__).with_name("java.txt")
    for text in (kept.read_text(), ours.read_text()):
        for package, owner in classes(text):
            if LEFT_OUT.match(package) or LEFT_OUT.fullmatch(f"{package}.{owner['name'].split('.')[0]}"):
                continue
            known = packages.setdefault(package, {}).setdefault(owner["name"], owner)
            if known is not owner:
                have = {shape(m) for m in known["members"]}
                known["members"] += [m for m in owner["members"] if shape(m) not in have]
                known["constants"] += [c for c in owner["constants"] if c not in known["constants"]]
    count = 0
    for package, all_classes in sorted(packages.items()):
        inner = {}
        for name, owner in all_classes.items():
            if "." in name:
                inner.setdefault(name.rsplit(".", 1)[0], []).append(owner)
        out = [f"package {package};"]
        for name, owner in all_classes.items():
            if "." not in name:
                out += written(owner, inner, 0)
        count += sum(len(o["members"]) for o in all_classes.values())
        side = "jdk" if package.startswith(("java.", "javax.")) else "android"
        (dest / side).mkdir(exist_ok=True)
        (dest / side / f"{package}.java").write_text("\n".join(out).replace("java.lang.Object", "Object") + "\n")
    (dest / "SOURCES.tsv").write_text(f"Android\t{TAG}\tApache-2.0\t{URL}\n")
    print(f"{len(packages)} packages, {count} members")


if __name__ == "__main__":
    main()
