#!/usr/bin/env python3
"""What a reviewer needs to decide on a correction without opening the repository.

    python3 -I context.py <fixes.json> <repository> > <shown.json>

Gives the same file, where each correction also has `shown`: its diff with the functions it
changes from start to end, or 8 lines around, then
for each file it changes the imports that these lines use and who imports it, then the start of each
function they call and the calls of those that change, then the copies that the diff does not show. Runs next to the repository, on any machine; calls no model.
"""
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

AROUND = 8
# Lines more that whole functions may cost, in one file.
WHOLE = 130
IMPORT = re.compile(r"\s*(import\b|from\s+\S+\s+import\b|export\s.*\bfrom\b|(const|let|var)\s.*\brequire\(|require(_once|_relative)?\b|use\s|using\s|#\s*include\b|package\s|namespace\s|@testable import|mod\s+\w+;|pub mod\s)")
CODE = {".py", ".js", ".jsx", ".mjs", ".cjs", ".ts", ".tsx", ".mts", ".vue", ".svelte", ".go", ".rs", ".java", ".kt", ".kts", ".swift", ".cs", ".rb", ".php", ".c", ".h", ".cc", ".cpp", ".hpp"}
PLAIN = {".py", ".rb", ".rs", ".go", ".kt", ".swift"}
SKIP = {"node_modules", ".git", "vendor", "dist", "build", "target"}


def patched(diff, repo):
    """{path: (before, after)} for a unified diff; before is None for a new file."""
    out = {}
    for part in re.split(r"(?m)^(?=--- )", diff):
        head = re.match(r"--- (\S+)[^\n]*\n\+\+\+ b/([^\n\t]+)[^\n]*\n", part)
        if not head:
            continue
        path = head[2]
        old = None if head[1] == "/dev/null" else (repo / path).read_text(errors="replace")
        lines = (old or "").splitlines(True)
        new, at = [], 0
        for hunk in re.split(r"(?m)^(?=@@ )", part[head.end() :]):
            place = re.match(r"@@ -(\d+)(?:,(\d+))? [^\n]*\n", hunk)
            if not place:
                continue
            start = int(place[1]) - (0 if place[2] == "0" else 1)
            new += lines[at:start]
            at = start
            for line in hunk[place.end() :].splitlines(True):
                if line[0] == "+":
                    new.append(line[1:])
                elif line[0] == "-":
                    at += 1
                elif line[0] == " ":
                    new.append(lines[at])
                    at += 1
        out[path] = (old, "".join(new + lines[at:]))
    return out


def touched(diff):
    """{path: the numbers of its lines that go}, as they were."""
    out, path, at = {}, None, 0
    for line in diff.splitlines():
        if line.startswith("+++ b/"):
            path = line[6:].split("\t")[0]
        elif place := re.match(r"@@ -(\d+)", line):
            at = int(place[1])
        elif line.startswith("-") and not line.startswith("--- "):
            out.setdefault(path, set()).add(at)
            at += 1
        elif line.startswith(" "):
            at += 1
    return out


# Where a function starts, for the languages git has no words for.
SCRIPT = r"^[ \t]*((export |default |declare )*(async )?function.*|(export )?(const|let) [A-Za-z0-9_$]+.*(=>|function).*|((public|private|protected|static|override|async|get|set) )*[A-Za-z0-9_$#]+(<[^>]*>)?[(].*[{])$"
SWIFT = r"^[ \t]*((@[A-Za-z]+ |public |private |fileprivate |internal |static |override |mutating |final |open |class )*(func|init|var|subscript).*[{])$"
KINDS = {"python": "py", "golang": "go", "rust": "rs", "java": "java", "kotlin": "kt kts", "csharp": "cs", "ruby": "rb", "php": "php", "cpp": "c h cc cpp hpp", "script": "js jsx mjs cjs ts tsx mts vue svelte", "swift": "swift"}


def wide(path, old, new):
    """The diff with each function it touches from start to end, or with the lines around where that is too long."""
    head = f"--- {'a/' + path if old is not None else '/dev/null'}\n+++ b/{path}\n"
    with tempfile.TemporaryDirectory() as at:
        end = Path(path).suffix
        a, b, kinds = Path(at, "a" + end), Path(at, "b" + end), Path(at, "kinds")
        a.write_text(old or "")
        b.write_text(new)
        kinds.write_text("".join(f"*.{e} diff={k}\n" for k, all in KINDS.items() for e in all.split()))
        git = ["git", "-c", f"core.attributesFile={kinds}", "-c", f"diff.script.xfuncname={SCRIPT}", "-c", f"diff.swift.xfuncname={SWIFT}", "diff", "--no-index", f"-U{AROUND}"]
        whole, near = (subprocess.run([*git, *more, a.name, b.name], cwd=at, capture_output=True, text=True).stdout for more in (["-W"], []))
    said = whole if whole.count("\n") <= near.count("\n") + WHOLE else near
    return head + said[said.find("@@") :]


def statements(text):
    """The imports, those over several lines in one."""
    lines, out = iter(text.splitlines()), []
    for line in lines:
        if not IMPORT.match(line):
            continue
        while any(line.count(a) > line.count(b) for a, b in ("{}", "()")) and len(line) < 2000:
            more = next(lines, None)
            if more is None:
                break
            line = line.rstrip() + " " + more.strip()
        out.append(line)
    return out


def few(lines, most):
    lines = [l.strip()[:600] for l in lines]
    return lines[:most] + ([f"… {len(lines) - most} more"] if len(lines) > most else [])


CALLED = re.compile(r"(?<![\w$])([A-Za-z_$][\w$]*)(?:<[\w, ]*>)?!?\(")
WORDS = {"if", "for", "while", "switch", "match", "return", "catch", "function", "fn", "def", "func", "fun", "sizeof", "print", "len", "str", "int", "super", "and", "or", "not", "in", "when", "using", "lock", "typeof", "await", "elif", "foreach", "array", "isset", "list", "assert", "with", "except", "guard", "init", "constructor"}


def defined(name, lines, braces=True):
    """The line where this function starts, if one does."""
    word = re.escape(name)
    told = re.compile(rf"\b(def|function\*?|fn|func|fun|class|struct|record|macro_rules!|#\s*define)\s+(\([^)]*\)\s*)?(self\.)?{word}(?![\w$])|\b(const|let|var|val)\s+{word}\s*(:[^=]*)?=\s*(async\s*)?(function|\(|\w+\s*=>)")
    typed = re.compile(rf"^\s*((public|private|protected|internal|static|async|override|virtual|final|inline|const|unsigned|extern)\s+)*[\w:<>\[\],.*&? ]*[\s*&]?(\w+::)?(?<![.\w$]){word}\s*\([^;]*$")
    for n, line in enumerate(lines):
        if name in line and (told.search(line) or braces and typed.match(line) and not re.match(r"\s*(return|else|await|throw|new|if|while|for|case)\b", line) and "=" not in line.split(name)[0] and any("{" in l for l in lines[n : n + 4])):
            return n
    return None


def called(diff, changed, files):
    """What the changed lines call: how it starts, or that the repository does not have it."""
    said = [l[1:] for l in diff.splitlines() if l[:1] in "+-" and not l.startswith(("+++", "---"))]
    names = list(dict.fromkeys(n for l in said for n in CALLED.findall(l) if n not in WORDS))
    new = {n for n in names if defined(n, [l[1:] for l in diff.splitlines() if l.startswith("+") and not l.startswith("+++")]) is not None}
    family = {Path(p).suffix for p in changed}
    near = sorted((f for f in files if Path(f[0]).suffix in family), key=lambda f: (f[0] not in changed, f[0]))
    out, foreign = [], []
    for name in names:
        if name in new:
            continue
        # `rows.items()`: another file may have a function of that name and not be called.
        method = not any(re.search(rf"(?<![.\w$>:]){re.escape(name)}\s*\(", l) for l in said)
        at = next(((p, text.splitlines(), n) for p, _, text in near if name in text and (p in changed or not method) and (n := defined(name, text.splitlines(), Path(p).suffix not in PLAIN)) is not None), None)
        if at is None:
            foreign.append(name)
        elif len(out) < 12:
            path, lines, n = at
            out.append(f"[{path}:{n + 1}]\n" + "\n".join(l[:200] for l in lines[n : n + 5]))
    return (["they call, first lines only:\n" + "\n".join(out)] if out else []) + (["called, and not shown here because they are methods or of a library: " + ", ".join(foreign)] if foreign else [])


def callers(fix, changed, files):
    """Who calls the functions that the correction changes: three lines each."""
    out = []
    for name in dict.fromkeys(p.partition(" ")[2].split(".")[-1] for p in fix["places"]):
        if len(name) < 3:
            continue
        call = re.compile(rf"(?<![\w$]){re.escape(name)}\s*\(")
        near = sorted((f for f in files if name in f[2]), key=lambda f: (f[0] not in changed, f[0]))
        said = [f"  {path}:{n}: {line.strip()[:160]}" for path, _, text in near for n, line in enumerate(text.splitlines(), 1) if name in line and call.search(line) and defined(name, [line, "{"], Path(path).suffix not in PLAIN) is None]
        out.append(f"{name}: " + (f"{len(said)} lines name it so\n" + "\n".join(said[:3]) if said else "no call found"))
    return ["calls of the changed functions, by name:\n" + "\n".join(out)] if out else []


def sources(repo):
    for at in sorted(repo.rglob("*")):
        inside = at.relative_to(repo).parts
        if at.suffix in CODE and not SKIP & set(inside) and at.is_file() and not at.is_symlink() and at.stat().st_size < 1_000_000:
            text = at.read_text(errors="replace")
            yield "/".join(inside), [l for l in text.splitlines() if IMPORT.match(l)], text


def main():
    answer, repo = json.loads(Path(sys.argv[1]).read_text()), Path(sys.argv[2])
    files = list(sources(repo))
    for fix in answer["fixes"] + answer["questions"] + answer["held"]:
        changed = patched(fix["diff"], repo)
        said = [wide(path, *texts) for path, texts in changed.items()]
        for path, (old, _) in changed.items():
            if old is None:
                continue
            stem = Path(path).stem if Path(path).stem not in ("index", "__init__", "mod") else Path(path).parent.name
            word = re.compile(rf"(?<![\w-]){re.escape(stem)}(?![\w-])")
            used = set(re.findall(r"[\w$]+", "\n".join(l[1:] for l in fix["diff"].splitlines() if l[:1] in "+-")))
            every = statements(old)
            own = [l for l in every if used & set(re.findall(r"[\w$]+", l)) - {"import", "from", "use", "using", "as", "const", "require", "include", "crate", "self", "super", "std", "type"}]
            users = [p for p, imports, _ in files if p != path and any(word.search(l) for l in imports)]
            said.append(f"[{path}: {len(old.splitlines())} lines, {len(every)} imports]\nthose with a word of the changed lines, as they were:\n  " + "\n  ".join(few(own, 25) or ["none"]) + "\nimported by: " + (", ".join(few(users, 12)) or "no file found"))
        said += called(fix["diff"], changed, files) + callers(fix, changed, files)
        gone = touched(fix["diff"])
        for place in fix["places"]:
            at, _, name = place.partition(" ")
            path, _, line = at.rpartition(":")
            line = int(line)
            if gone.get(path, set()) & set(range(line, line + 30)):
                continue
            lines = (repo / path).read_text(errors="replace").splitlines()[line - 1 :][:30]
            said.append(f"[{place}, a copy that is there and that the diff does not change]\n" + "\n".join(lines))
        fix["shown"] = "\n".join(said)
    json.dump(answer, sys.stdout)


main()
