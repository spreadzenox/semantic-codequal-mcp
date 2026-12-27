#!/usr/bin/env python3
"""The exported declarations of the Go standard library, without bodies.

    go.py <out dir> [archive.tar.gz]

Reads the official source archive of Go (BSD-3-Clause, The Go Authors) and
writes one reduced file per source file, for linux/amd64 and what Windows adds: signatures, exported
fields and the first line of each documentation comment. The types of variables
and constants come from the `api/go1.*.txt` lists of the same archive.
"""
import hashlib
import io
import re
import sys
import tarfile
import urllib.request
from pathlib import Path

VERSION = "go1.27.5"
URL = f"https://go.dev/dl/{VERSION}.src.tar.gz"
SHA256 = "72b8bac669666b1a72706f0703babf8936f316183afd4cdc479adb2a59b34779"

OSES = set(
    "aix android darwin dragonfly freebsd hurd illumos ios js linux nacl netbsd openbsd plan9 "
    "solaris wasip1 windows zos".split()
)
ARCHES = set(
    "386 amd64 arm arm64 loong64 mips mips64 mips64le mipsle ppc64 ppc64le riscv64 s390x wasm "
    "sparc64 riscv ppc sparc armbe arm64be amd64p32 mips64p32 mips64p32le s390".split()
)
TRUE = {"amd64", "gc", "cgo", "goexperiment.jsonv2"}

# The language itself: `src/builtin/builtin.go` with real type parameters.
BUILTIN = """// Package builtin documents the predeclared names of Go.
package builtin

type any = interface{}
type bool bool
type byte uint8
type comparable interface{}
type complex64 complex64
type complex128 complex128
type error interface {
	Error() string
}
type float32 float32
type float64 float64
type int int
type int8 int8
type int16 int16
type int32 int32
type int64 int64
type rune int32
type string string
type uint uint
type uint8 uint8
type uint16 uint16
type uint32 uint32
type uint64 uint64
type uintptr uintptr

const true bool = 0 == 0
const false bool = 0 != 0
const iota int = 0

// append adds elements to the end of a slice.
func append[S ~[]E, E any](slice S, elems ...E) S

// cap returns the capacity of v.
func cap(v any) int

// clear empties a map or zeroes a slice.
func clear(t any)

// close closes a channel.
func close(c any)

// complex builds a complex value from two floats.
func complex(r, i float64) complex128

// copy copies elements from a source slice into a destination slice.
func copy(dst, src any) int

// delete removes the element with the key from the map.
func delete(m any, key any)

// imag returns the imaginary part of c.
func imag(c complex128) float64

// len returns the length of v.
func len(v any) int

// make allocates and initializes a slice, map or channel.
func make[T any](t T, size ...int) T

// max returns the largest value.
func max[T any](x T, y ...T) T

// min returns the smallest value.
func min[T any](x T, y ...T) T

// new allocates a zero value of the type and returns a pointer to it.
func new[T any](t T) *T

// panic stops normal execution of the current goroutine.
func panic(v any)

// print writes its arguments to standard error.
func print(args ...any)

// println writes its arguments to standard error, then a newline.
func println(args ...any)

// real returns the real part of c.
func real(c complex128) float64

// recover regains control of a panicking goroutine.
func recover() any
"""


def built(name, text, system):
    """Is this file part of the build for this system, on amd64?"""
    parts = Path(name).stem.split("_")[1:]
    if parts and parts[-1] in ARCHES:
        if parts.pop() != "amd64":
            return False
    if parts and parts[-1] in OSES and parts[-1] != system:
        return False
    line = re.search(r"^//go:build (.*)$", text.split("\npackage ")[0], re.M)
    if not line:
        return True
    words = re.findall(r"[\w.]+|&&|\|\||[!()]", line[1])
    code = {"&&": "and", "||": "or", "!": "not", "(": "(", ")": ")"}
    is_true = lambda w: w in TRUE or w == system or w == "unix" and system == "linux" or bool(re.fullmatch(r"go1\.\d+", w))
    # Only the five signs above and True/False reach `eval`.
    return bool(eval(" ".join(code.get(w) or str(is_true(w)) for w in words), {"__builtins__": {}}))


def masked(text):
    """Same length, with strings and comments blanked."""
    token = re.compile(r'//[^\n]*|/\*.*?\*/|"(?:\\.|[^"\\\n])*"|`[^`]*`|\'(?:\\.|[^\'\\\n])+\'', re.S)
    return token.sub(lambda m: re.sub(r"[^\n]", " ", m[0]) if m[0][0] == "/" else "\x01" * len(m[0]), text)


def end_of(mask, at):
    """End of the declaration that starts at `at`: a line end outside brackets."""
    depth = 0
    last = ""
    for i in range(at, len(mask)):
        c = mask[i]
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
        elif c == "\n" and depth == 0 and last not in tuple("+-*/|&,=.<>"):
            return i
        if not c.isspace():
            last = c
    return len(mask)


def doc_of(text, at):
    """First sentence of the comment that ends right above `at`."""
    lines = []
    for line in reversed(text[:at].rstrip("\n").split("\n")):
        if not re.match(r"\s*//", line) or not text[:at].endswith("\n"):
            break
        lines.append(line.strip())
    lines.reverse()
    lines = [l for l in lines if not re.match(r"//(go:|line )", l)]
    first = lines[0] if lines else ""
    # A sentence cut by the line break goes on with the next line.
    if len(lines) > 1 and first and not first.endswith((".", ":")) and lines[1] != "//":
        first += " " + lines[1].lstrip("/ ")
    return first + "\n" if first else ""


def upper(name):
    return name[:1].isupper()


def specs(text, mask, start, end):
    """The declarations of `type (…)`, or the one of `type T …`: (doc, code, mask)."""
    head = re.compile(r"\w+ *").match(mask, start).end()
    if mask[head] != "(":
        yield doc_of(text, start), text[head:end], mask[head:end]
        return
    at = head + 1
    while at < end - 1:
        if mask[at].isspace():
            at += 1
            continue
        stop = min(end_of(mask, at), end - 1)
        yield doc_of(text, text.rfind("\n", 0, at) + 1), text[at:stop], mask[at:stop]
        at = stop + 1


def fields(code, mask):
    """A struct without its private fields; what it embeds stays."""
    at = mask.index("{") + 1
    end = mask.rindex("}")
    out = []
    while at < end:
        if mask[at].isspace():
            at += 1
            continue
        stop = min(end_of(mask, at), end)
        line = code[at:stop]
        clean = mask[at:stop].replace("\x01", " ").strip()
        names = re.match(r"(\w+(?:, *\w+)*) +\S", clean)
        if names:
            kept = [n for n in re.split(r", *", names[1]) if upper(n)]
            if kept:
                rest = clean[len(names[1]):].strip()
                rest = fields(rest, rest) if rest.startswith("struct {") else rest
                out.append(f"\t{', '.join(kept)} {rest}\n")
        elif clean:
            out.append(f"\t{clean}\n")
        at = stop + 1
    return code[: mask.index("{") + 1] + "\n" + "".join(out) + "}"


def declarations(text):
    """(kind, name, owner, code, doc) of the functions and types of a file."""
    mask = masked(text)
    for m in re.finditer(r"^(func|type)\b", mask, re.M):
        end = end_of(mask, m.start())
        if m[1] == "func":
            code, clean = text[m.start():end], mask[m.start():end]
            head = re.match(r"func (?:\((?:\w+ )?\*?(\w+)(?:\[[^\]]*\])?\) )?(\w+)", clean)
            body = re.search(r" \{", clean)
            depth = 0
            for i, c in enumerate(clean):
                if c in "([{":
                    if depth == 0 and c == "{" and clean[i - 1] == " ":
                        body = i
                        break
                    depth += 1
                elif c in ")]}":
                    depth -= 1
            else:
                body = len(clean)
            sign = re.sub(r"\s*\n\s*", " ", clean[:body].strip()).replace(", )", ")").replace("( ", "(")
            yield "func", head[2], head[1], sign, doc_of(text, m.start())
            continue
        for doc, code, clean in specs(text, mask, m.start(), end):
            name = re.match(r"\w+", clean)[0]
            opening = re.match(r"[^{]*\bstruct \{", clean)
            if opening:
                code = fields(code, clean)
            else:
                code = re.sub(r"[ \t]+\n", "\n", re.sub(r"(\n\s*)+\n", "\n", clean.replace("\x01", " ")))
            yield "type", name, None, "type " + code.strip(), doc


def imports(text):
    """Name used in the file -> import line."""
    out = {}
    for block in re.findall(r"^import (\([^)]*\)|[^\n]*)", text, re.M):
        for alias, path in re.findall(r'([\w.]+ )?"([^"]+)"', block):
            parts = path.split("/")
            last = parts[-2] if re.fullmatch(r"v\d+", parts[-1]) and len(parts) > 1 else parts[-1]
            out[alias.strip() or last] = f'{alias}"{path}"'
    return out


def values(api, packages, system):
    """Package -> the file of its variables and constants, from the API lists."""
    out, numbers = {}, {}
    paths = {}
    for p in packages:
        paths.setdefault(p.split("/")[-1], []).append(p)
    line = re.compile(rf"pkg ([\w/.]+)(?: \({system}-amd64(?:-cgo)?\))?, (?:var|const) (\w+) (= )?(.+)")
    ideal = {"ideal-int": "int", "ideal-char": "rune", "ideal-float": "float64", "ideal-string": "string",
             "ideal-bool": "bool", "ideal-complex": "complex128"}
    for text in api:
        for m in line.finditer(text):
            pkg, name, value, ty = m.groups()
            ty = re.sub(r" #\d+$", "", ty)
            if ty == "//deprecated":
                continue
            if value:
                if re.fullmatch(r"-?\d+", ty):
                    numbers[pkg, name] = ty
                continue
            number = numbers.get((pkg, name))
            written = "" if number and ty.startswith("ideal-") else " " + ideal.get(ty, ty)
            code = f"const {name}{written} = {number}" if number else f"var {name}{written}"
            out.setdefault(pkg, {})[name] = code
    files = {}
    for pkg, lines in out.items():
        if pkg not in packages:
            continue
        body = "\n".join(lines[n] for n in sorted(lines))
        used = sorted(set(re.findall(r"\b([a-z]\w*)\.[A-Z]", body)))
        need = []
        for name in used:
            many = paths.get(name, [])
            if many:
                # `rand`, `template`: the shortest path is the common one.
                need.append(f'import "{min(many, key=lambda p: (len(p), p))}"')
        clause = packages[pkg]
        files[pkg] = f"package {clause}\n\n" + "\n".join(need) + f"\n\n{body}\n"
    return files


def reduce(sources, values):
    """Reduced text of each file of one package; `sources`: name -> text."""
    found = {name: list(declarations(text)) for name, text in sources.items()}
    everything = [d for list_ in found.values() for d in list_]
    types = {d[1]: d for d in everything if d[0] == "type"}
    kept = {n for n in types if upper(n)}
    while True:
        text = values + "\n".join(
            d[3]
            for d in everything
            if (d[0] == "type" and d[1] in kept) or (d[0] == "func" and upper(d[1]) and (d[2] is None or d[2] in kept))
        )
        more = {n for n in types if n not in kept} & set(re.findall(r"\b[a-z_]\w*\b", text))
        if not more:
            break
        kept |= more
    out = {}
    for name, list_ in found.items():
        parts = []
        for kind, ident, owner, code, doc in list_:
            if kind == "type" and ident in kept or kind == "func" and upper(ident) and (owner is None or owner in kept):
                parts.append(doc + code + "\n")
        if parts:
            text = sources[name]
            clause = re.search(r"^package (\w+)", text, re.M)[1]
            body = "\n".join(parts)
            clean = masked(body)
            need = [line for used, line in imports(text).items() if re.search(rf"(?<![\w.]){re.escape(used)}\.", clean)]
            head = "".join(f"import {line}\n" for line in need)
            out[name] = f"package {clause}\n\n{head}\n{body}"
    return out


def library(packages, api, system):
    """Package -> reduced files, as built for one system."""
    packages = {
        p: {f: t for f, t in files.items() if built(f, t, system)} for p, files in packages.items()
    }
    packages = {p: files for p, files in packages.items() if files}
    clauses = {p: re.search(r"^package (\w+)", next(iter(t.values())), re.M)[1] for p, t in packages.items()}
    listed = values(api, clauses, system)
    reduced = {}
    wanted = [p for p in packages if "internal" not in p.split("/")]
    while wanted:
        pkg = wanted.pop()
        if pkg in reduced or pkg not in packages:
            continue
        reduced[pkg] = reduce(packages[pkg], listed.get(pkg, ""))
        if pkg in listed:
            reduced[pkg]["zz_values.go"] = listed[pkg]
        # An internal package counts when a public signature names it.
        for text in reduced[pkg].values():
            wanted += re.findall(r'^import .*"(.*internal.*)"$', text, re.M)
    return reduced


def main():
    out = Path(sys.argv[1])
    if len(sys.argv) > 2:
        data = Path(sys.argv[2]).read_bytes()
    else:
        request = urllib.request.Request(URL, headers={"User-Agent": "Mozilla/5.0"})
        data = urllib.request.urlopen(request, timeout=300).read()
        assert hashlib.sha256(data).hexdigest() == SHA256, "not the pinned archive"
    packages, api = {}, []
    with tarfile.open(fileobj=io.BytesIO(data)) as tar:
        for member in tar:
            name = member.name
            if re.fullmatch(r"go/api/go1[.\d]*\.txt", name):
                api.append((name, tar.extractfile(member).read().decode()))
            if not re.match(r"go/src/.*\.go$", name) or name.endswith("_test.go"):
                continue
            folder, file = name[len("go/src/"):].rsplit("/", 1) if name.count("/") > 2 else ("", name)
            if not folder or re.match(r"(cmd|vendor|builtin)(/|$)", folder) or "testdata" in folder or "/_" in folder:
                continue
            text = tar.extractfile(member).read().decode()
            if not re.search(r"^package (main|documentation)$", text, re.M):
                packages.setdefault(folder, {})[file] = text
    number = lambda n: [int(x) for x in re.findall(r"\d+", n)]
    api = [text for name, text in sorted(api, key=lambda a: number(a[0]))]
    reduced = library(packages, api, "linux")
    # What only Windows has goes to files that only Windows builds.
    for pkg, files in library(packages, api, "windows").items():
        for file, text in files.items():
            if text != reduced.get(pkg, {}).get(file):
                name = file[:-3] + ("" if file.endswith("_windows.go") else "_windows") + ".go"
                reduced.setdefault(pkg, {})[name] = text
    reduced["builtin"] = {"builtin.go": BUILTIN}
    count = 0
    for pkg, files in reduced.items():
        for file, text in files.items():
            path = out / pkg / file
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
            count += len(re.findall(r"^func ", text, re.M))
    out.joinpath("SOURCES.tsv").write_text(f"Go\t{VERSION.removeprefix('go')}\tBSD-3-Clause\t{URL}\n")
    print(f"{len(reduced)} packages, {count} functions and methods")


if __name__ == "__main__":
    main()
