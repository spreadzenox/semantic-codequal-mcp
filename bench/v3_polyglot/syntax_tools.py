"""Lightweight language helpers for the V3-3 polyglot bench.

This module is intentionally self-contained (standard library only).  It
provides:

* function/method span extraction for Python, TS/JS, Go and Rust source files;
* structural (balanced delimiter / keyword) validation for Go and Rust drafts;
* logical-line and branch counters matching the P58/P59 rule used by the
  manifest and the unit tests;
* batch syntax validation helpers (Python ast, Node, Node 22 TS strip-types
  when available) with deterministic fallbacks.

The extractor is a benchmark indexer, not a production parser.  Python uses
the stdlib AST; the other languages use a small lexer plus brace matching.
"""
from __future__ import annotations

import ast
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

EXTS = {
    ".py": "python",
    ".ts": "typescript",
    ".tsx": "typescript",
    ".mts": "typescript",
    ".cts": "typescript",
    ".js": "javascript",
    ".jsx": "javascript",
    ".mjs": "javascript",
    ".cjs": "javascript",
    ".go": "go",
    ".rs": "rust",
}

REQUIRED_EXCLUSIONS = [
    "node_modules",
    "dist",
    "build",
    "vendor",
    "*.min.js",
    "*.bundle.js",
    "migrations",
    "examples",
    "samples",
    "demos",
    "fixtures",
]

_EXCLUDED_DIR_NAMES = {
    "node_modules", "dist", "build", "vendor", "migrations",
    "examples", "example", "samples", "sample", "demos", "demo",
    "fixtures", "fixture", "_examples",
}

_CONTROL_WORDS = {
    "if", "elif", "else", "for", "while", "switch", "match", "case",
    "loop", "try", "except", "catch", "finally", "select", "defer",
}


def language_of_path(path: str) -> str | None:
    return EXTS.get(Path(path).suffix.lower())


def is_excluded_path(rel_path: str, extra: list[str] | None = None) -> bool:
    """Apply the required exclusions plus repository-specific extras."""
    norm = rel_path.replace("\\", "/")
    if norm.startswith("./"):
        norm = norm[2:]
    parts = norm.split("/")
    name = parts[-1]
    lower_parts = [p.lower() for p in parts]
    if any(p in _EXCLUDED_DIR_NAMES for p in lower_parts[:-1]):
        return True
    if any(p in _EXCLUDED_DIR_NAMES for p in lower_parts[:-1]):
        return True
    low_name = name.lower()
    for pat in ("*.min.js", "*.bundle.js"):
        if low_name.endswith(pat[1:]):
            return True
    if ".min.js" in low_name or ".bundle.js" in low_name:
        return True
    for pat in extra or []:
        pat = pat.replace("\\", "/")
        if pat.endswith("/**"):
            prefix = pat[:-3].rstrip("/")
            if norm == prefix or norm.startswith(prefix + "/"):
                return True
        elif pat.endswith("/"):
            if norm.startswith(pat):
                return True
        elif "*" in pat:
            import fnmatch
            if fnmatch.fnmatch(norm, pat) or fnmatch.fnmatch(name, pat):
                return True
        elif norm == pat or norm.startswith(pat.rstrip("/") + "/"):
            return True
    return False


def is_test_path(rel_path: str) -> bool:
    p = rel_path.replace("\\", "/")
    low = p.lower()
    name = low.rsplit("/", 1)[-1]
    if "/tests/" in "/" + low or "/test/" in "/" + low:
        return True
    if name.startswith("test_") or name.endswith("_test.go") or ".test." in name or ".spec." in name:
        return True
    if "/__tests__/" in "/" + low or "/testing/" in "/" + low:
        return True
    return False


def is_generated_path(rel_path: str) -> bool:
    low = rel_path.lower()
    return ".gen." in low or low.endswith(".d.ts") or "generated" in low


# ---------------------------------------------------------------------------
# Lexer utilities for brace languages
# ---------------------------------------------------------------------------

def _skip_js_string(s: str, i: int) -> int:
    """Return index just past a JS/TS string/template/regex-ish literal."""
    n = len(s)
    ch = s[i]
    if ch in ("'", '"'):
        i += 1
        while i < n:
            c = s[i]
            if c == "\\":
                if i + 1 < n and s[i + 1] in ("\n", "\r"):
                    i += 2
                    continue
                i += 2
                continue
            if c == ch:
                return i + 1
            # JS/TS single/double quoted strings cannot span a raw newline;
            # stopping here keeps regex literals containing quotes (e.g.
            # /^["']...["']$/) from swallowing the rest of the file.
            if c in ("\n", "\r"):
                return i
            i += 1
        return n
    if ch == "`":
        i += 1
        depth = 0
        while i < n:
            c = s[i]
            if c == "\\":
                i += 2
                continue
            if c == "`" and depth == 0:
                return i + 1
            if c == "$" and i + 1 < n and s[i + 1] == "{":
                depth += 1
                i += 2
                continue
            if c == "}" and depth > 0:
                depth -= 1
                i += 1
                continue
            i += 1
        return n
    return i + 1


def _skip_quoted(s: str, i: int, quote: str, allow_backtick: bool = False) -> int:
    n = len(s)
    i += 1
    while i < n:
        c = s[i]
        if c == "\\":
            if allow_backtick and quote == '"' and i + 1 < n and s[i + 1] in ("\n", "\r"):
                i += 2
                continue
            i += 2
            continue
        if c == quote:
            return i + 1
        i += 1
    return n


def _skip_rust_char(s: str, i: int) -> int:
    """Skip a Rust char literal, leaving lifetimes ('a) untouched."""
    n = len(s)
    if i + 1 >= n:
        return i + 1
    if s[i + 1] == "\\":
        # '\n', '\'', '\u{...}'
        j = i + 2
        if j < n and s[j] == "u" and j + 1 < n and s[j + 1] == "{":
            j += 2
            while j < n and s[j] != "}":
                j += 1
            j += 1
        else:
            j += 1
        if j < n and s[j] == "'":
            return j + 1
        return i + 1
    if i + 2 < n and s[i + 2] == "'":
        return i + 3
    return i + 1


class BraceLexer:
    """Small lexer that finds delimiter pairs and masks comments/strings."""

    def __init__(self, text: str, lang: str):
        self.text = text
        self.lang = lang
        self.n = len(text)
        self.masked = self._mask()

    def _mask(self) -> str:
        """Replace comments/strings content by spaces, preserving newlines."""
        s = self.text
        n = self.n
        out = list(s)
        lang = self.lang
        i = 0
        while i < n:
            c = s[i]
            nxt = s[i + 1] if i + 1 < n else ""
            if lang == "rust" and c == "/" and nxt == "/":
                while i < n and s[i] != "\n":
                    out[i] = " "
                    i += 1
                continue
            if c == "/" and nxt == "/":
                while i < n and s[i] != "\n":
                    out[i] = " "
                    i += 1
                continue
            if c == "/" and nxt == "*":
                depth = 1
                out[i] = out[i + 1] = " "
                i += 2
                while i < n and depth:
                    if lang == "rust" and s[i] == "/" and i + 1 < n and s[i + 1] == "*":
                        depth += 1
                        out[i] = out[i + 1] = " "
                        i += 2
                    elif s[i] == "*" and i + 1 < n and s[i + 1] == "/":
                        depth -= 1
                        out[i] = out[i + 1] = " "
                        i += 2
                    else:
                        if s[i] != "\n":
                            out[i] = " "
                        i += 1
                continue
            if lang == "js":
                if c in ("'", '"', "`"):
                    j = _skip_js_string(s, i)
                    for k in range(i, j):
                        if s[k] != "\n":
                            out[k] = " "
                    i = j
                    continue
            elif lang == "go":
                if c in ("'", '"'):
                    j = _skip_quoted(s, i, c)
                    for k in range(i, j):
                        if s[k] != "\n":
                            out[k] = " "
                    i = j
                    continue
                if c == "`":
                    j = s.find("`", i + 1)
                    j = n if j < 0 else j + 1
                    for k in range(i, j):
                        if s[k] != "\n":
                            out[k] = " "
                    i = j
                    continue
            elif lang == "rust":
                if c == '"':
                    j = _skip_quoted(s, i, '"')
                    for k in range(i, j):
                        if s[k] != "\n":
                            out[k] = " "
                    i = j
                    continue
                if c == "'":
                    j = _skip_rust_char(s, i)
                    if j > i + 1:
                        for k in range(i, j):
                            if s[k] != "\n":
                                out[k] = " "
                        i = j
                    else:
                        i += 1
                    continue
            i += 1
        return "".join(out)

    def line_of(self, pos: int) -> int:
        return self.text.count("\n", 0, pos) + 1

    def match_brace(self, open_pos: int) -> int | None:
        """Return position of matching close brace, or None."""
        s = self.masked
        assert s[open_pos] == "{"
        depth = 0
        for i in range(open_pos, self.n):
            c = s[i]
            if c == "{":
                depth += 1
            elif c == "}":
                depth -= 1
                if depth == 0:
                    return i
        return None

    def find_open_brace(self, start_pos: int, limit: int = 4000) -> tuple[int | None, bool]:
        """Find first '{' or ';' at depth 0 from start_pos.

        Returns (brace_pos_or_None, hit_semicolon_before_brace).
        """
        s = self.masked
        end = min(self.n, start_pos + limit)
        paren = bracket = angle = 0
        i = start_pos
        while i < end:
            c = s[i]
            if c == "(":
                paren += 1
            elif c == ")":
                paren = max(0, paren - 1)
            elif c == "[":
                bracket += 1
            elif c == "]":
                bracket = max(0, bracket - 1)
            elif c == "{" and paren == 0 and bracket == 0:
                return i, False
            elif c == ";" and paren == 0 and bracket == 0:
                return None, True
            i += 1
        return None, True


# ---------------------------------------------------------------------------
# Function extraction
# ---------------------------------------------------------------------------

def _py_extract(text: str):
    out = []
    try:
        tree = ast.parse(text)
    except SyntaxError:
        return out
    lines = text.splitlines()

    def visit(node, prefix=""):
        for child in getattr(node, "body", []):
            if isinstance(child, (ast.FunctionDef, ast.AsyncFunctionDef)):
                start = child.lineno
                if child.decorator_list:
                    start = min(start, min(d.lineno for d in child.decorator_list))
                end = getattr(child, "end_lineno", child.lineno)
                # Include decorators? keep start at decorator line; body slicing.
                src = "\n".join(lines[start - 1:end])
                out.append({
                    "symbol": prefix + child.name,
                    "simple_symbol": child.name,
                    "start_line": start,
                    "end_line": end,
                    "source": src,
                })
                visit(child, prefix + child.name + ".")
            elif isinstance(child, ast.ClassDef):
                visit(child, prefix + child.name + ".")
            elif isinstance(child, (ast.If, ast.Try)):
                visit(child, prefix)
    visit(tree)
    return out


_TS_DECL_RE = re.compile(
    r"^\s*(?:export\s+)?(?:default\s+)?(?:async\s+)?function\s*\*?\s*([A-Za-z_$][\w$]*)\s*(?:<[^>{}]*>)?\s*\("
)
_TS_ARROW_RE = re.compile(
    r"^\s*(?:export\s+)?(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*(?::[^=;]+)?=\s*(?:async\s+)?(?:\([^)]*\)|[A-Za-z_$][\w$]*)\s*(?::[^=;]+)?=>\s*"
)
_TS_METHOD_RE = re.compile(
    r"^\s*(?:(?:public|private|protected|static|readonly|override|abstract|async|get|set)\s+)*"
    r"([A-Za-z_$][\w$]*)\s*(?:<[^>{}]*>)?\s*\([^)]*\)\s*(?::[^{;]+)?\{\s*$"
)
_TS_CONTROL = {
    "if", "for", "while", "switch", "catch", "with", "else", "try", "do",
    "function", "return", "new", "class", "typeof", "void", "delete",
    "await", "yield", "import", "export", "constructor",
}


def _ts_extract(text: str, lang: str):
    out = []
    lex = BraceLexer(text, "js")
    lines = text.splitlines(keepends=True)
    offsets = []
    pos = 0
    for ln in lines:
        offsets.append(pos)
        pos += len(ln)
    masked_lines = lex.masked.splitlines()

    def span_from_line(idx, open_brace_pos, name):
        close = lex.match_brace(open_brace_pos)
        if close is None:
            return
        start_line = idx + 1
        end_line = lex.line_of(close)
        if end_line < start_line or end_line - start_line > 600:
            return
        src = "".join(lines[start_line - 1:end_line])
        out.append({
            "symbol": name,
            "simple_symbol": name,
            "start_line": start_line,
            "end_line": end_line,
            "source": src,
        })

    for idx, ln in enumerate(masked_lines):
        raw = ln
        if not raw.strip() or raw.lstrip().startswith(("*", "//")):
            continue
        m = _TS_DECL_RE.match(raw)
        if m:
            name = m.group(1)
            line_start = offsets[idx]
            brace, semi = lex.find_open_brace(line_start + m.end() - 1, 4000)
            if brace is not None:
                span_from_line(idx, brace, name)
            continue
        m = _TS_ARROW_RE.match(raw)
        if m:
            name = m.group(1)
            if name in _TS_CONTROL:
                continue
            # arrow starts after => on this line; find brace or semicolon
            arrow_pos = offsets[idx] + raw.find("=>") + 2
            # skip whitespace
            while arrow_pos < lex.n and lex.masked[arrow_pos].isspace():
                arrow_pos += 1
            if arrow_pos < lex.n and lex.masked[arrow_pos] == "{":
                span_from_line(idx, arrow_pos, name)
            else:
                # expression arrow: scan to semicolon at depth 0, or line end
                start_line = idx + 1
                j = arrow_pos
                depth = 0
                end_pos = None
                while j < lex.n:
                    c = lex.masked[j]
                    if c in "([{":
                        depth += 1
                    elif c in ")]}":
                        depth -= 1
                    elif c == ";" and depth <= 0:
                        end_pos = j
                        break
                    elif c == "\n" and depth <= 0:
                        # continue only if next non-space line starts with a continuation token
                        nxt = lex.masked[j + 1:j + 200].lstrip()
                        if nxt[:1] in (".", "?", "+", "-", "*", "/", "|", "&", ">", "<", ":", ")"):
                            j += 1
                            continue
                        end_pos = j - 1
                        break
                    j += 1
                if end_pos is not None and end_pos >= arrow_pos:
                    end_line = lex.line_of(end_pos)
                    if end_line - start_line <= 600:
                        src = "".join(lines[start_line - 1:end_line])
                        out.append({
                            "symbol": name,
                            "simple_symbol": name,
                            "start_line": start_line,
                            "end_line": end_line,
                            "source": src,
                        })
            continue
        m = _TS_METHOD_RE.match(raw)
        if m:
            name = m.group(1)
            if name in _TS_CONTROL:
                continue
            # opening brace is last '{' on this raw line
            brace_rel = raw.rfind("{")
            if brace_rel >= 0:
                brace_pos = offsets[idx] + brace_rel
                if lex.masked[brace_pos] == "{":
                    span_from_line(idx, brace_pos, name)
            continue
    return out


_GO_FUNC_RE = re.compile(
    r"^\s*func\s+(?:\([^)]*\)\s*)?([A-Za-z_]\w*)\s*(?:\[[^\]]*\])?\s*\("
)
_RS_FUNC_RE = re.compile(
    r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:default\s+)?(?:const\s+)?(?:async\s+)?(?:unsafe\s+)?"
    r"(?:extern\s+\"[^\"]*\"\s+)?fn\s+([A-Za-z_]\w*)"
)


def _go_extract(text: str):
    out = []
    lex = BraceLexer(text, "go")
    lines = text.splitlines(keepends=True)
    offsets = []
    pos = 0
    for ln in lines:
        offsets.append(pos)
        pos += len(ln)
    for idx, ln in enumerate(lex.masked.splitlines()):
        m = _GO_FUNC_RE.match(ln)
        if not m:
            continue
        name = m.group(1)
        brace, semi = lex.find_open_brace(offsets[idx] + m.end() - 1, 4000)
        if brace is None:
            continue
        close = lex.match_brace(brace)
        if close is None:
            continue
        start_line = idx + 1
        end_line = lex.line_of(close)
        if end_line - start_line > 600:
            continue
        src = "".join(lines[start_line - 1:end_line])
        out.append({
            "symbol": name,
            "simple_symbol": name,
            "start_line": start_line,
            "end_line": end_line,
            "source": src,
        })
    return out


def _rs_extract(text: str):
    out = []
    lex = BraceLexer(text, "rust")
    lines = text.splitlines(keepends=True)
    offsets = []
    pos = 0
    for ln in lines:
        offsets.append(pos)
        pos += len(ln)
    for idx, ln in enumerate(lex.masked.splitlines()):
        m = _RS_FUNC_RE.match(ln)
        if not m:
            continue
        name = m.group(1)
        brace, semi = lex.find_open_brace(offsets[idx] + m.end() - 1, 6000)
        if brace is None:
            continue
        close = lex.match_brace(brace)
        if close is None:
            continue
        start_line = idx + 1
        end_line = lex.line_of(close)
        if end_line - start_line > 600:
            continue
        src = "".join(lines[start_line - 1:end_line])
        out.append({
            "symbol": name,
            "simple_symbol": name,
            "start_line": start_line,
            "end_line": end_line,
            "source": src,
        })
    return out


def extract_functions_from_text(text: str, lang: str | None,
                                rel_path: str | None = None) -> list[dict]:
    if lang is None:
        return []
    if lang == "python":
        funcs = _py_extract(text)
    elif lang in ("typescript", "javascript"):
        funcs = _ts_extract(text, lang)
    elif lang == "go":
        funcs = _go_extract(text)
    elif lang == "rust":
        funcs = _rs_extract(text)
    else:
        funcs = []
    for f in funcs:
        f["language"] = lang
        if rel_path is not None:
            f["path"] = rel_path
    return funcs


def extract_functions(path: Path, rel_path: str | None = None) -> list[dict]:
    lang = language_of_path(str(path))
    if lang is None:
        return []
    try:
        text = path.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return []
    return extract_functions_from_text(text, lang, rel_path)


# ---------------------------------------------------------------------------
# Nontriviality scoring
# ---------------------------------------------------------------------------

_BIN_OPS_RE = re.compile(r"(\+|-|\*|/|%|<<|>>|&|\||\^)")
_COMPARE_RE = re.compile(r"(===|!==|==|!=|<=|>=|<|>)")
_BOOL_RE = re.compile(r"(&&|\|\||\band\b|\bor\b|\bnot\b)")
_WORD_RE = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")


def pseudo_tokens(source: str, lang: str) -> list[str]:
    """Tokenize a snippet after masking comments/strings."""
    if lang == "python":
        # strip # comments and string literals crudely
        masked = []
        i = 0
        n = len(source)
        while i < n:
            c = source[i]
            if c == "#":
                while i < n and source[i] != "\n":
                    i += 1
                continue
            if c in ("'", '"'):
                j = source.find(c, i + 1)
                if j < 0:
                    j = n
                if source[i:i + 3] in ("'''", '"""'):
                    q = source[i:i + 3]
                    j = source.find(q, i + 3)
                    j = n if j < 0 else j + 3
                else:
                    j += 1
                masked.append(" ")
                i = j
                continue
            masked.append(c)
            i += 1
        text = "".join(masked)
    elif lang == "rust":
        lex = BraceLexer(source, "rust")
        text = lex.masked
    elif lang == "go":
        lex = BraceLexer(source, "go")
        text = lex.masked
    else:
        lex = BraceLexer(source, "js")
        text = lex.masked
    return _WORD_RE.findall(text), text


def nontrivial_score(source: str, lang: str) -> tuple[float, dict]:
    lines = source.splitlines()
    nlines = len(lines)
    if lang == "python":
        try:
            tree = ast.parse(source)
        except SyntaxError:
            return -1e9, {}
        fn = tree.body[0] if tree.body else None
        # find first FunctionDef if decorators etc.
        if not isinstance(fn, (ast.FunctionDef, ast.AsyncFunctionDef)):
            for node in ast.walk(tree):
                if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
                    fn = node
                    break
        if fn is None:
            return -1e9, {}
        body = list(fn.body)
        # drop docstring
        if body and isinstance(body[0], ast.Expr) and isinstance(getattr(body[0], "value", None), ast.Constant) and isinstance(body[0].value.value, str):
            body = body[1:]
        if not body:
            return -1e9, {}
        # trivial getter/stub detection
        if len(body) == 1:
            b = body[0]
            if isinstance(b, ast.Pass):
                return -1e9, {}
            if isinstance(b, ast.Raise):
                return -1e9, {}
            if isinstance(b, ast.Return):
                v = b.value
                if v is None or isinstance(v, (ast.Name, ast.Constant, ast.Attribute, ast.Subscript)):
                    return -1e9, {}
            if isinstance(b, ast.Expr) and isinstance(b.value, ast.Constant):
                return -1e9, {}
        if isinstance(body[0], ast.Expr) and isinstance(getattr(body[0], "value", None), ast.Constant) and body[0].value.value is Ellipsis:
            return -1e9, {}
        counts = {
            "control": 0, "loops": 0, "branches": 0, "try": 0, "bool": 0,
            "compare": 0, "binop": 0, "calls": 0, "collections": 0, "returns": 0,
        }
        for node in ast.walk(fn):
            if isinstance(node, (ast.If,)):
                counts["branches"] += 1
                counts["control"] += 1
            elif isinstance(node, (ast.For, ast.AsyncFor, ast.While)):
                counts["loops"] += 1
                counts["control"] += 1
                counts["branches"] += 1
            elif isinstance(node, ast.Try):
                counts["try"] += 1
                counts["control"] += 1
                counts["branches"] += 1
            elif isinstance(node, ast.Match):
                counts["control"] += 1
                counts["branches"] += 1
            elif isinstance(node, ast.BoolOp):
                counts["bool"] += 1
            elif isinstance(node, ast.Compare):
                counts["compare"] += 1
            elif isinstance(node, ast.BinOp):
                counts["binop"] += 1
            elif isinstance(node, ast.Call):
                counts["calls"] += 1
            elif isinstance(node, (ast.List, ast.Dict, ast.Set, ast.Tuple, ast.ListComp, ast.DictComp, ast.SetComp, ast.GeneratorExp, ast.Subscript)):
                counts["collections"] += 1
            elif isinstance(node, ast.Return):
                counts["returns"] += 1
        score = (4 * counts["control"] + 1.5 * counts["branches"] + 2 * counts["try"]
                 + counts["bool"] + counts["compare"] + 0.8 * counts["binop"]
                 + 0.25 * counts["calls"] + 0.6 * counts["collections"])
        if nlines < 3 or nlines > 160:
            score -= 10
        if nlines > 90:
            score -= 3
        return score, counts

    words, text = pseudo_tokens(source, lang)
    counts = {
        "control": 0, "loops": 0, "branches": 0, "try": 0, "bool": 0,
        "compare": 0, "binop": 0, "calls": 0, "collections": 0, "returns": 0,
    }
    for w in words:
        if w in ("if", "elif", "else"):
            counts["branches"] += 1
            counts["control"] += 1
        elif w in ("for", "while", "loop", "range"):
            if w == "range":
                continue
            counts["loops"] += 1
            counts["control"] += 1
            counts["branches"] += 1
        elif w in ("switch", "match", "select"):
            counts["control"] += 1
            counts["branches"] += 1
        elif w in ("case",):
            counts["branches"] += 1
        elif w in ("try", "catch", "except"):
            counts["try"] += 1
            counts["control"] += 1
            counts["branches"] += 1
        elif w in ("return",):
            counts["returns"] += 1
        elif w in ("and", "or", "not"):
            counts["bool"] += 1
        elif w in ("new", "vec", "make", "map"):
            counts["collections"] += 1
    counts["bool"] += len(re.findall(r"&&|\|\|", text))
    counts["compare"] += len(re.findall(r"===|!==|==|!=|<=|>=|<|>", text))
    counts["binop"] += len(re.findall(r"(?<![=!<>])(?:\+|-|\*|/|%)(?![=>])", text))
    counts["calls"] += len(re.findall(r"[A-Za-z_$][\w$]*\s*(?:\.\s*[A-Za-z_$][\w$]*\s*)?\(", text))
    counts["collections"] += len(re.findall(r"\[|\{", text))
    # trivial body detection
    stripped = text.strip()
    body_only = len(re.findall(r"[{};]", stripped)) <= 2 and (counts["control"] + counts["compare"] + counts["binop"] + counts["bool"]) == 0
    if body_only or nlines <= 1:
        return -1e9, counts
    if re.fullmatch(r"\s*(?:export\s+)?(?:pub\s+)?(?:async\s+)?(?:function|fn|func)?[^{;]*\{\s*(?:return\s+(?:null|undefined|nil|None|true|false|\d+|'[^']*'|\"[^\"]*\")?;?|)\s*\}\s*", stripped):
        return -1e9, counts
    score = (4 * counts["control"] + 1.5 * counts["branches"] + 2 * counts["try"]
             + counts["bool"] + counts["compare"] + 0.8 * counts["binop"]
             + 0.25 * counts["calls"] + 0.1 * counts["collections"])
    if nlines < 3 or nlines > 160:
        score -= 10
    if nlines > 90:
        score -= 3
    return score, counts


# ---------------------------------------------------------------------------
# Structural validators and syntax checks
# ---------------------------------------------------------------------------

def _balanced(text: str, pairs: dict[str, str]) -> tuple[bool, str]:
    stack = []
    for i, c in enumerate(text):
        if c in pairs:
            stack.append((c, i))
        elif c in pairs.values():
            if not stack:
                return False, f"unmatched {c} at {i}"
            op, _ = stack.pop()
            if pairs[op] != c:
                return False, f"mismatched {op} vs {c} at {i}"
    if stack:
        return False, f"unclosed {stack[-1][0]}"
    return True, ""


def structural_validate(source: str, lang: str) -> tuple[bool, str]:
    """Validate brace/paren balance and basic token structure."""
    if lang == "python":
        try:
            ast.parse(source)
            return True, ""
        except SyntaxError as e:
            return False, f"python syntax error: {e}"
    if lang in ("javascript", "typescript"):
        lex = BraceLexer(source, "js")
        ok, msg = _balanced(lex.masked, {"{": "}", "(": ")", "[": "]"})
        if not ok:
            return False, msg
        if not re.search(r"\b(function|=>)\b", lex.masked):
            return False, "no function form"
        return True, ""
    if lang == "go":
        lex = BraceLexer(source, "go")
        ok, msg = _balanced(lex.masked, {"{": "}", "(": ")", "[": "]"})
        if not ok:
            return False, msg
        m = re.match(r"\s*func\s+(?:\([^)]*\)\s*)?([A-Za-z_]\w*)\s*(?:\[[^\]]*\])?\s*\(", lex.masked)
        if not m:
            return False, "does not start with func"
        # Find the matching close paren of the parameter list, then require a
        # body opening brace before any semicolon/newline.
        i = m.end() - 1
        depth = 0
        j = i
        while j < len(lex.masked):
            if lex.masked[j] == "(":
                depth += 1
            elif lex.masked[j] == ")":
                depth -= 1
                if depth == 0:
                    break
            j += 1
        if depth != 0:
            return False, "unbalanced parameter list"
        tail = lex.masked[j + 1:]
        brace = tail.find("{")
        semi = tail.find(";")
        nl = tail.find("\n")
        if brace < 0 or (semi >= 0 and semi < brace) or (nl >= 0 and nl < brace and not tail[:nl].strip() and not tail[nl + 1:].lstrip().startswith("{")):
            return False, "malformed func signature"
        sig_text = tail[:brace]
        if not re.fullmatch(r"\s*(?:(?:\[\]|map\[[^\]]+\])?[A-Za-z_][\w\[\]\*\.]*(?:\s+|$))*", sig_text):
            return False, "malformed func return type"
        for bad in ("function ", "=>", "def "):
            if bad in lex.masked:
                return False, f"foreign token {bad!r}"
        return True, ""
    if lang == "rust":
        lex = BraceLexer(source, "rust")
        ok, msg = _balanced(lex.masked, {"{": "}", "(": ")", "[": "]"})
        if not ok:
            return False, msg
        if not re.match(r"\s*fn\s+[A-Za-z_]\w*", lex.masked):
            return False, "does not start with fn"
        if not re.search(r"fn\s+[A-Za-z_]\w*\s*(?:<[^>]*>)?\s*\([^)]*\)\s*(?:->[^{;]+)?\{", lex.masked, re.S):
            return False, "malformed fn signature"
        for bad in ("function ", "def "):
            if bad in lex.masked:
                return False, f"foreign token {bad!r}"
        return True, ""
    return False, f"unknown language {lang}"


def _node_batch_check(items: list[tuple[str, str, bool]]) -> dict[str, tuple[bool, str]]:
    """items: list of (key, source, is_ts). Returns key -> (ok, msg)."""
    results = {}
    node = shutil.which("node")
    if not node:
        return results
    # Node 22 docker is used for TypeScript when host node has no stripTypeScriptTypes.
    host_ts = False
    if any(is_ts for _, _, is_ts in items):
        probe = subprocess.run([node, "-e", "try{process.stdout.write(String(typeof require('module').stripTypeScriptTypes))}catch(e){}"], capture_output=True, text=True)
        host_ts = probe.stdout.strip() == "function"
    js_items = [(k, s) for k, s, is_ts in items if not is_ts]
    ts_items = [(k, s) for k, s, is_ts in items if is_ts]

    def run_js(batch, docker=False):
        if not batch:
            return {}
        payload = json.dumps([[k, s] for k, s in batch], ensure_ascii=False)
        script = r"""
const fs = require('fs');
const vm = require('vm');
const items = JSON.parse(fs.readFileSync(0, 'utf8'));
const strip = process.argv[1] === 'ts' ? require('module').stripTypeScriptTypes : null;
const out = {};
for (const [key, src] of items) {
  try {
    let code = src;
    if (strip) code = strip(src, { mode: 'strip' });
    // Wrap as script in function scope; export is stripped if present for TS/JS snippets not exported.
    new vm.Script(code, { filename: key });
    out[key] = [true, ''];
  } catch (e) {
    out[key] = [false, String(e && e.message || e)];
  }
}
process.stdout.write(JSON.stringify(out));
"""
        if docker:
            cmd = [
                "docker", "run", "--rm", "-i", "--network", "none", "--read-only",
                "--cap-drop", "ALL", "--security-opt", "no-new-privileges",
                "--pids-limit", "128", "--memory", "2g", "--cpus", "2",
                "--tmpfs", "/tmp", "node:22-bookworm",
                "node", "-e", script, "ts" if "ts" in str(batch is ts_items) or any(False for _ in []) else "js",
            ]
            # The mode argument is fixed by caller via closure below.
        raise RuntimeError("unused")

    def run_batch(batch, mode, use_docker=False):
        if not batch:
            return {}
        payload = json.dumps({"mode": mode, "items": [[k, s] for k, s in batch]}, ensure_ascii=False)
        script = r"""
const fs = require('fs');
const vm = require('vm');
const data = JSON.parse(fs.readFileSync(0, 'utf8'));
const strip = data.mode === 'ts' ? require('module').stripTypeScriptTypes : null;
const out = {};
for (const [key, src] of data.items) {
  try {
    let code = src;
    if (strip) code = strip(src, { mode: 'strip' });
    if (data.mode === 'js' || data.mode === 'ts') {
      // TS/JS drafts are function snippets; wrap in function scope so return is legal.
      new vm.Script('(function(){\n' + code + '\n})', { filename: key });
    } else {
      new vm.Script(code, { filename: key });
    }
    out[key] = [true, ''];
  } catch (e) {
    out[key] = [false, String(e && e.message || e)];
  }
}
process.stdout.write(JSON.stringify(out));
"""
        if use_docker:
            cmd = [
                "docker", "run", "--rm", "-i", "--network", "none", "--read-only",
                "--cap-drop", "ALL", "--security-opt", "no-new-privileges",
                "--pids-limit", "128", "--memory", "2g", "--cpus", "2",
                "--tmpfs", "/tmp", "node:22-bookworm", "node", "-e", script,
            ]
        else:
            cmd = [node, "-e", script]
        try:
            proc = subprocess.run(cmd, input=payload, capture_output=True, text=True, timeout=180)
        except Exception:
            return {}
        if proc.returncode != 0:
            return {}
        try:
            raw = json.loads(proc.stdout)
        except json.JSONDecodeError:
            return {}
        return {k: (bool(v[0]), v[1]) for k, v in raw.items()}

    results.update(run_batch(js_items, "js", False))
    if ts_items:
        if host_ts:
            results.update(run_batch(ts_items, "ts", False))
        elif shutil.which("docker"):
            results.update(run_batch(ts_items, "ts", True))
    return results


def _go_docker_syntax_check(items: list[tuple[str, str]]) -> dict[str, tuple[bool, str]]:
    """Batch-validate Go drafts with the real go/parser inside a hardened container."""
    if not items:
        return {}
    if not shutil.which("docker"):
        return {}
    checker = r'''package main
import ("bufio";"encoding/json";"fmt";"go/parser";"go/token";"os")
type Item struct{Key string `json:"key"`; Source string `json:"source"`}
func main(){
 sc:=bufio.NewScanner(os.Stdin); sc.Buffer(make([]byte,1024),10*1024*1024)
 var items []Item
 for sc.Scan(){ var it Item; if err:=json.Unmarshal(sc.Bytes(),&it); err!=nil{panic(err)}; items=append(items,it) }
 out:=map[string][]interface{}{}
 for _,it:=range items{
  fset:=token.NewFileSet()
  _,err:=parser.ParseFile(fset,it.Key,"package main\n"+it.Source,parser.SkipObjectResolution)
  if err!=nil{ out[it.Key]=[]interface{}{false,fmt.Sprint(err)} } else { out[it.Key]=[]interface{}{true,""} }
 }
 b,_:=json.Marshal(out); os.Stdout.Write(b)
}
'''
    payload = "\n".join(
        json.dumps({"key": qid, "source": src}, ensure_ascii=False)
        for qid, src in items
    )
    shell = (
        "set -e; mkdir -p /work/tmp/gocache /work/tmp/gopath; "
        "cat > /work/checker.go <<'GOEOF'\n" + checker + "\nGOEOF\n"
        "cd /work; HOME=/work/tmp GOCACHE=/work/tmp/gocache GOPATH=/work/tmp/gopath "
        "GOTMPDIR=/work/tmp GOTOOLCHAIN=local go run checker.go"
    )
    flags = [
        "--rm", "-i", "--network", "none", "--read-only", "--cap-drop", "ALL",
        "--security-opt", "no-new-privileges", "--pids-limit", "128",
        "--memory", "2g", "--cpus", "2", "--tmpfs", "/tmp:rw,size=256m",
        "--user", "65534:65534", "--tmpfs", "/work:rw,exec,nosuid,nodev,size=512m",
    ]
    try:
        proc = subprocess.run(
            ["docker", "run", *flags, "golang:1.24-alpine", "sh", "-c", shell],
            input=payload, capture_output=True, text=True, timeout=180)
    except Exception:
        return {}
    if proc.returncode != 0 or not proc.stdout.strip():
        return {}
    try:
        raw = json.loads(proc.stdout)
    except json.JSONDecodeError:
        return {}
    return {k: (bool(v[0]), str(v[1])) for k, v in raw.items()}


def validate_drafts_syntax(rows: list[dict]) -> tuple[dict[str, list[str]], bool]:
    """Validate draft_source for each draft_language.

    Returns (errors_by_query_id, all_ok).  Python is checked with ast.parse;
    JS with Node vm.Script; TS with Node 22 stripTypeScriptTypes (via Docker
    when the host node is old); Go/Rust with the structural validator and
    rustc for Rust when available.
    """
    errors: dict[str, list[str]] = {}
    node_items: list[tuple[str, str, bool]] = []
    rust_items = []
    go_items: list[tuple[str, str]] = []
    for row in rows:
        qid = row["query_id"]
        lang = row["draft_language"]
        src = row["draft_source"]
        if lang == "python":
            try:
                ast.parse(src)
            except SyntaxError as e:
                errors.setdefault(qid, []).append(f"python: {e}")
        elif lang == "javascript":
            node_items.append((qid, src, False))
        elif lang == "typescript":
            node_items.append((qid, src, True))
        elif lang == "go":
            ok, msg = structural_validate(src, "go")
            if not ok:
                errors.setdefault(qid, []).append("go: " + msg)
            else:
                go_items.append((qid, src))
        elif lang == "rust":
            ok, msg = structural_validate(src, "rust")
            if not ok:
                errors.setdefault(qid, []).append("rust: " + msg)
            else:
                rust_items.append((qid, src))
        else:
            errors.setdefault(qid, []).append(f"unknown language {lang}")
    node_res = _node_batch_check(node_items)
    for qid, (ok, msg) in node_res.items():
        if not ok:
            errors.setdefault(qid, []).append(f"node: {msg}")
    # If Node was unavailable for JS/TS, fall back to structural checks.
    checked = set(node_res)
    for qid, src, is_ts in node_items:
        if qid in checked:
            continue
        ok, msg = structural_validate(src, "typescript" if is_ts else "javascript")
        if not ok:
            errors.setdefault(qid, []).append(f"structural: {msg}")
    # Go: real go/parser syntax check inside a hardened golang container.
    go_res = _go_docker_syntax_check(go_items)
    for qid, (ok, msg) in go_res.items():
        if not ok:
            errors.setdefault(qid, []).append("go/parser: " + msg[:240])
    # Rust: real rustc parser check (AST construction, no type inference) in one
    # combined batch through `-Zunpretty=ast-tree`, with a per-file fallback to
    # attribute syntax errors to a specific draft.
    rustc = shutil.which("rustc")
    if rust_items and rustc and len(rust_items) <= 1200:
        combined = "\n".join(src for _, src in rust_items) + "\n"
        env = dict(os.environ)
        env["RUSTC_BOOTSTRAP"] = "1"
        try:
            proc = subprocess.run(
                [rustc, "-Zunpretty=ast-tree", "-"],
                input=combined, capture_output=True, text=True, timeout=120,
                env=env, stdout=subprocess.DEVNULL)
        except Exception:
            proc = None
        if proc is not None and proc.returncode != 0:
            for qid, src in rust_items:
                try:
                    p = subprocess.run(
                        [rustc, "-Zunpretty=ast-tree", "-"],
                        input=src, capture_output=True, text=True, timeout=30,
                        env=env, stdout=subprocess.DEVNULL)
                    if p.returncode != 0:
                        first = (p.stderr.strip().splitlines() or ["rustc syntax error"])[0]
                        errors.setdefault(qid, []).append("rustc: " + first[:200])
                except Exception as e:
                    errors.setdefault(qid, []).append("rustc: " + str(e))
    return errors, not errors


# ---------------------------------------------------------------------------
# P58/P59 logical line and branch counters
# ---------------------------------------------------------------------------

def count_logical_lines_and_branches(code: str, lang: str) -> tuple[int, int]:
    """Count distinct non-trivial logical lines and branch constructs.

    Comments, blank lines, delimiter-only lines, imports and bare declarations
    are excluded.  Branches count each condition/loop/error handler/select arm.
    """
    logical = 0
    branches = 0
    lines = code.splitlines()
    in_block_comment = False
    in_docstring = None
    for raw in lines:
        line = raw.strip()
        if not line:
            continue
        if in_block_comment:
            if "*/" in line:
                in_block_comment = False
            continue
        if lang in ("typescript", "javascript", "go", "rust") and line.startswith("/*"):
            if "*/" not in line:
                in_block_comment = True
            continue
        if lang in ("typescript", "javascript", "go", "rust") and line.startswith("//"):
            continue
        if lang == "python" and line.startswith("#"):
            continue
        if lang == "python":
            # skip bare docstring delimiter lines / single-line docstrings? only skip triple quotes
            if line in ('"""', "'''"):
                continue
        # strip trailing inline comment outside strings (simple)
        code_part = line
        if lang in ("typescript", "javascript", "go", "rust") and "//" in code_part:
            # avoid URLs/string crudely: only cut if // not preceded by :
            idx = code_part.find("//")
            if idx >= 0 and (idx == 0 or code_part[idx - 1] != ":"):
                code_part = code_part[:idx].strip()
        elif lang == "python":
            if "#" in code_part and not any(q in code_part[:code_part.find("#")] for q in ("'", '"')):
                code_part = code_part[:code_part.find("#")].strip()
        if not code_part:
            continue
        # delimiter-only / punctuation-only lines
        if all(ch in "{}[]();,:。" for ch in code_part):
            continue
        # imports and declarations without computation
        low = code_part.lower()
        if re.match(r"^(import|from|package|use|mod|pub\s+mod)\b", low):
            continue
        if re.match(r"^(export\s+)?(type|interface)\b", low):
            continue
        # declaration-only lines: keywords with no operators/calls (def header counts? exclude bare declaration)
        if lang == "python":
            if re.match(r"^(async\s+)?(def|class)\b", code_part):
                continue
            if re.match(r"^(@|from\b|import\b)", code_part):
                continue
        else:
            if re.match(r"^(?:(?:export|default|pub|public|private|protected|async|const|let|var|static)\s+)*(?:function|fn|func|struct|class|interface|type|enum|impl|package|use|mod)\b", code_part):
                # A one-line function with a body on the same line may carry logic; only skip header ending with { or ( or ; or =>
                if code_part.rstrip().endswith(("{", "(", "=>", ";")) or re.match(r"^(?:export\s+)?(?:function|fn|func)\b[^{]*\{\s*$", code_part):
                    continue
        # lines with a statement/expression count as logical
        if re.search(r"[A-Za-z_$][\w$]*", code_part) or re.search(r"[0-9]", code_part):
            logical += 1
        # branch counting
        if lang == "python":
            if re.match(r"^(if|elif|for|while|try|except|with|match|case)\b", code_part):
                branches += 1
            if re.search(r"\bif\b.*\belse\b", code_part):
                branches += 1
            # lambda with logical body counts as branch
            if "lambda" in code_part:
                branches += 1
        else:
            # count control keywords as whole words; avoid words in strings crudely
            words = _WORD_RE.findall(code_part)
            for w in words:
                if w in ("if", "else", "for", "while", "switch", "case", "match", "loop", "catch", "except", "select", "defer"):
                    if w == "else":
                        # else-if / else considered a branch
                        branches += 1
                    elif w in ("if", "for", "while", "switch", "match", "case", "loop", "catch", "except", "select"):
                        branches += 1
            if "=>" in code_part or "=>" in code_part:
                # arrow lambda with logical body
                branches += 1
            if "?" in code_part and "?" not in ("?.", "??"):
                branches += 1
    return logical, branches


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_text(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()
