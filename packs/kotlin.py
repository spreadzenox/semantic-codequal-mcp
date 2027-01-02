#!/usr/bin/env python3
"""Declarations of the Kotlin library and of its coroutines, for the Java and Kotlin resolver.

    packs/kotlin.py [DEST]    # default: target/declarations/kotlin

Maven has their sources beside the compiled code, under the Apache licence. What nobody outside
can call is left out, and so is what each platform says again (`expect`), and the arrays of the
rare numbers. Nothing that is fetched is run.
"""
import io
import re
import sys
import urllib.request
import zipfile
from pathlib import Path

MAVEN = "https://repo1.maven.org/maven2/org/jetbrains"
SOURCES = [
    ("kotlin-stdlib", "2.2.21", f"{MAVEN}/kotlin/kotlin-stdlib/2.2.21/kotlin-stdlib-2.2.21-sources.jar"),
    ("kotlin-test", "2.2.21", f"{MAVEN}/kotlin/kotlin-test/2.2.21/kotlin-test-2.2.21-sources.jar"),
    ("kotlinx-coroutines-core", "1.10.2", f"{MAVEN}/kotlinx/kotlinx-coroutines-core-jvm/1.10.2/kotlinx-coroutines-core-jvm-1.10.2-sources.jar"),
]
LEFT_OUT = re.compile(r"/(internal|debug|scheduling|experimental|uuid|contextParameters|atomics|builders|js|wasm|native)/|_UArrays|UArray|HexFormat|HexExtensions|_Hex|TextH|MathH|/Lock[A-Z]|META-INF")
# An array of bytes is common, one of unsigned bytes or of booleans is not.
RARE = re.compile(r"\b(?:Short|Float|Boolean|UInt|ULong|UByte|UShort)Array\b(?=[?.])")


# What is no code: comments and texts, whose braces close nothing.
NOT_CODE = re.compile(r'/\*.*?\*/|//[^\n]*|""".*?"""+|"(?:\\.|[^"\\\n])*"|\'(?:\\.|[^\'\\\n])+\'', re.S)
# How a property is worked out is nothing to who reads it.
GETTER = re.compile(r"^(\s+(?:\w+ )*va[lr] [^={]*: [^={]*?) get\(\) = .*$")
ACTUAL = re.compile(r"^(\s*(?:@\w+(?:\([^)]*\))? )*(?:\w+ )*?)actual (?=(?:\w+ )*(?:fun|val|var|class|interface|object|typealias|constructor)\b)")
HIDDEN = re.compile(r"(?:(?!class|interface|object|fun|val|var)\w+ )*?(?:expect|private|internal)\b")


# `class Regex`, then its constructor on lines of its own.
GOES_ON = re.compile(r"(?:@[\w.]+(?:\([^)]*\))?\s+)*(?:(?:internal|private|public|protected)\s+)*constructor\b")

# A line that is only annotations; `@SinceKotlin("1.1") public actual typealias …` is more.
MARK = re.compile(r"@(?!.*\b(?:fun|va[lr]|class|interface|object|typealias) )")


def declarations(text):
    """The declarations at the top of a file: `(its annotations, what, all of its lines)`."""
    lines, at = text.split("\n"), 0
    code = NOT_CODE.sub(lambda m: re.sub(r"[^\n]", " ", m[0]), text).split("\n")
    opened = [sum((c in "({") - (c in ")}") for c in line) for line in code]
    while at < len(lines):
        about, marks = [], []
        # Its documentation and its annotations come first.
        while at < len(lines) and (not code[at].strip() or MARK.match(code[at])):
            into = marks if code[at].strip() else about
            depth = 0
            while True:
                into.append(lines[at])
                depth += opened[at]
                at += 1
                if depth <= 0 or at == len(lines):
                    break
        if at == len(lines):
            break
        head = re.sub(r"^(?:@[\w.]+(?:\([^)]*\))? )+", "", lines[at])
        depth, body = 0, []
        while at < len(lines):
            body.append(lines[at])
            depth += opened[at]
            at += 1
            following = code[at] if at < len(lines) else ""
            if depth <= 0 and GOES_ON.match("\n".join(code[at : at + 12]).lstrip()):
                continue
            if depth <= 0 and not following.startswith((" ", "\t", "{", "}")) or lines[at - 1] == "}":
                break
        yield "\n".join(marks), head, about + body


def kept(text):
    out = []
    for marks, head, lines in declarations(text):
        gone = HIDDEN.match(head) and not re.match(r"(?:package|import)\b", head)
        if gone or re.search(r"DeprecationLevel\.(HIDDEN|ERROR)", marks) or RARE.search(head.split("(")[0]):
            continue
        out += [GETTER.sub(r"\1", ACTUAL.sub(r"\1", line)) for line in lines]
    return "\n".join(out) + "\n"


def main():
    dest = Path(next((a for a in sys.argv[1:] if not a.startswith("-")), "target/declarations/kotlin"))
    dest.mkdir(parents=True, exist_ok=True)
    count = 0
    for name, version, url in SOURCES:
        jar = dest / f"{name}-{version}.jar"
        if not jar.exists():
            with urllib.request.urlopen(url, timeout=300) as answer:
                jar.write_bytes(answer.read())
        archive = zipfile.ZipFile(io.BytesIO(jar.read_bytes()))
        for path in sorted(archive.namelist()):
            if not path.endswith(".kt") or LEFT_OUT.search(f"/{path}"):
                continue
            text = kept(archive.read(path).decode())
            if re.search(r"\b(fun|val|var|class|interface|object|typealias)\b", text):
                to = dest / name / path
                to.parent.mkdir(parents=True, exist_ok=True)
                to.write_text(text)
                count += 1
    (dest / "SOURCES.tsv").write_text("".join(f"{n}\t{v}\tApache-2.0\t{u}\n" for n, v, u in SOURCES))
    print(f"{count} files")


if __name__ == "__main__":
    main()
