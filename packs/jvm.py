#!/usr/bin/env python3
"""Declarations of the libraries that most projects of Java and Kotlin call.

    packs/jvm.py [DEST]    # default: target/declarations/jvm

Their sources are on Maven beside the compiled code. Only what others can call is kept, without
the bodies and without the comments. JUnit is not here: its licence asks more of who copies it.
Nothing that is fetched is run.
"""
import io
import re
import sys
import urllib.request
import zipfile
from pathlib import Path

MAVEN = "https://repo1.maven.org/maven2"
APACHE, MIT, BSD = "Apache-2.0", "MIT", "BSD-3-Clause"
# The start of the packages it holds, the licence, then `group:name:version`.
LIBRARIES = [
    ("com.google.common", APACHE, "com.google.guava:guava:33.5.0-jre"),
    ("com.google.common.truth", APACHE, "com.google.truth:truth:1.4.5"),
    ("org.assertj", APACHE, "org.assertj:assertj-core:3.27.6"),
    ("org.mockito", MIT, "org.mockito:mockito-core:5.20.0"),
    ("org.hamcrest", BSD, "org.hamcrest:hamcrest:3.0"),
    ("org.slf4j", MIT, "org.slf4j:slf4j-api:2.0.17"),
    ("com.fasterxml.jackson", APACHE, "com.fasterxml.jackson.core:jackson-core:2.20.0 com.fasterxml.jackson.core:jackson-databind:2.20.0"),
    ("com.google.gson", APACHE, "com.google.code.gson:gson:2.13.2"),
    (
        "org.springframework",
        APACHE,
        "org.springframework:spring-core:6.2.12 org.springframework:spring-beans:6.2.12 org.springframework:spring-context:6.2.12 "
        "org.springframework:spring-tx:6.2.12 org.springframework:spring-jdbc:6.2.12 org.springframework:spring-web:6.2.12 "
        "org.springframework:spring-webmvc:6.2.12 org.springframework:spring-test:6.2.12 org.springframework.boot:spring-boot:3.5.7 "
        "org.springframework.data:spring-data-commons:3.5.5 org.springframework.data:spring-data-jpa:3.5.5",
    ),
]
# Shaded copies, what is theirs alone, and what is only there to be generated or measured.
LEFT_OUT = re.compile(r"/(internal|impl|shaded|bytebuddy|cglib|asm|objenesis|javapoet|aot|generator|generate)/|package-info|module-info|META-INF")
PIECE = re.compile(r'/\*.*?\*/|//[^\n]*|"""(?:\\.|[^\\])*?"""|"(?:\\.|[^"\\\n])*"|\'(?:\\.|[^\'\\\n])+\'|[{}();,=<>]|@interface\b|[^\s/"\'{}();,=<>@]+|@\s*[\w.]+|\s+|.', re.S)
TYPE = re.compile(r"(?:^|\s)(class|interface|enum|record|@interface)\s+(\w+)")


def pieces(text):
    out = []
    for piece in PIECE.findall(text):
        if piece.isspace() or piece.startswith(("/*", "//")):
            if out and out[-1] != " ":
                out.append(" ")
        else:
            out.append(piece)
    return out


class Reader:
    def __init__(self, text):
        self.all, self.at = pieces(text), 0

    def skip(self, close):
        """To the end of what was opened."""
        depth = 1
        while self.at < len(self.all) and depth:
            piece = self.all[self.at]
            depth += (piece in "({") - (piece in ")}") if len(piece) == 1 else 0
            self.at += 1

    def head(self):
        """What is written up to `;`, `{`, `=` or `}`, without the annotations, and that sign."""
        out, depth = [], 0
        while self.at < len(self.all):
            piece = self.all[self.at]
            self.at += 1
            if piece.startswith("@") and piece != "@interface":
                while self.all[self.at] == " ":
                    self.at += 1
                if self.all[self.at] == "(":
                    self.at += 1
                    self.skip(")")
                continue
            if depth == 0 and piece in (";", "{", "}", "="):
                return "".join(out).strip(), piece
            depth += (piece == "(") - (piece == ")")
            out.append(piece)
        return "".join(out).strip(), ""

    def value(self):
        """After the `=` of a field: up to its `;`, or to the next name."""
        while self.at < len(self.all) and self.all[self.at] != ";":
            self.at += 1
            if self.all[self.at - 1] in ("(", "{"):
                self.skip("")
        self.at += 1

    def constants(self):
        """The names of an `enum`, up to its members or its end; whether it has members."""
        names, fresh = [], True
        while self.at < len(self.all):
            piece = self.all[self.at]
            self.at += 1
            if piece in (";", "}"):
                return names, piece == ";"
            if piece in ("(", "{"):
                self.skip("")
            elif piece == ",":
                fresh = True
            elif fresh and re.fullmatch(r"\w+", piece):
                names.append(piece)
                fresh = False
        return names, False

    def members(self, kind, name):
        """What others see of a class, up to its `}`."""
        out = []
        more = True
        if kind == "enum":
            names, more = self.constants()
            out.append(", ".join(names) + ";")
        while more and self.at < len(self.all):
            head, sign = self.head()
            if sign in ("}", ""):
                break
            found = TYPE.search(head.split("(")[0])
            seen = kind in ("interface", "@interface") and not re.search(r"\bprivate\b", head) or re.search(r"\b(public|protected)\b", head)
            if sign == "{" and found:
                inner = self.members(found[1], found[2])
                # What a class that is not public declares is still inherited.
                if not re.search(r"\bprivate\b", head):
                    out += [head + " {", *("  " + line for line in inner), "}"]
                continue
            if sign == "=":
                self.value()
            elif sign == "{":
                self.skip("}")
            if not seen or not head or head == "static":
                continue
            head = re.sub(r"\s+default\b[^()]*$", "", head) if kind == "@interface" else head
            made = re.match(rf"(?:(?:public|protected)\s+)?(?:<.*>\s*)?{name}\s*\(", head)
            out.append(head + (" {}" if made else ";" if sign != "{" or "default " not in head and " static " not in f" {head}" or kind != "interface" else " { }"))
        return out


def java(text):
    reader, out = Reader(text), []
    while True:
        head, sign = reader.head()
        if not sign:
            break
        found = TYPE.search(head.split("(")[0])
        if sign == "{" and found:
            inner = reader.members(found[1], found[2])
            out += [head + " {", *("  " + line for line in inner), "}"]
        elif sign == ";" and head.startswith(("package", "import")):
            out.append(head + ";")
    words = set(re.findall(r"\w+", "\n".join(line for line in out if not line.startswith("import "))))
    used = [line for line in out if not line.startswith("import ") or line.endswith("*;") or re.findall(r"\w+", line)[-1] in words]
    return "\n".join(used) + "\n"


def main():
    dest = Path(next((a for a in sys.argv[1:] if not a.startswith("-")), "target/declarations/jvm"))
    (dest / "jars").mkdir(parents=True, exist_ok=True)
    rows, count = [], 0
    for start, licence, coordinates in LIBRARIES:
        for one in coordinates.split():
            group, name, version = one.split(":")
            url = f"{MAVEN}/{group.replace('.', '/')}/{name}/{version}/{name}-{version}-sources.jar"
            jar = dest / "jars" / f"{name}-{version}.jar"
            if not jar.exists():
                with urllib.request.urlopen(url, timeout=300) as answer:
                    jar.write_bytes(answer.read())
            archive = zipfile.ZipFile(io.BytesIO(jar.read_bytes()))
            for path in sorted(archive.namelist()):
                if not path.endswith(".java") or LEFT_OUT.search(f"/{path}"):
                    continue
                text = java(archive.read(path).decode())
                if TYPE.search(text):
                    to = dest / "packages" / start / path
                    to.parent.mkdir(parents=True, exist_ok=True)
                    to.write_text(text)
                    count += 1
            rows.append(f"{name}\t{version}\t{licence}\t{url}\n")
    (dest / "SOURCES.tsv").write_text("".join(rows))
    print(f"{count} files")


if __name__ == "__main__":
    main()
