"""Structural duplicate-block oracle (independent of sci and ML models).

Python files are parsed with :mod:`ast` and normalized by stripping comments,
docstrings, identifier spelling and literal values.  JS/TS, Go and Rust files
are tokenized structurally (comments/strings/identifiers normalized, language
keywords and operators retained) and brace-delimited blocks plus token windows
are compared.  Tests, migrations and cache directories are excluded.

Only blocks that are newly added by the patch and match an existing base block
(or another added block) are counted.
"""

from __future__ import annotations

import ast
import difflib
import re
from pathlib import Path

DEFAULT_CONFIG = {
    "min_logic_lines": 8,
    "min_tokens": 24,
    "exclude_components": [
        "tests", "test", "migrations", "__pycache__", "node_modules",
        ".git", ".pytest_cache",
    ],
    "languages": ["py", "js", "mjs", "ts", "tsx", "go", "rs", "sql"],
}

JS_KEYWORDS = {
    "as", "async", "await", "break", "case", "catch", "class", "const",
    "continue", "debugger", "default", "delete", "do", "else", "enum",
    "export", "extends", "false", "finally", "for", "from", "function", "get",
    "if", "implements", "import", "in", "instanceof", "interface", "let",
    "new", "null", "of", "private", "protected", "public", "readonly",
    "return", "set", "static", "super", "switch", "this", "throw", "true",
    "try", "type", "typeof", "undefined", "var", "void", "while", "with",
    "yield",
}

GO_KEYWORDS = {
    "break", "case", "chan", "const", "continue", "default", "defer", "else",
    "fallthrough", "false", "for", "func", "go", "goto", "if", "import",
    "interface", "map", "nil", "package", "range", "return", "select",
    "struct", "switch", "true", "type", "var",
}

RUST_KEYWORDS = {
    "as", "async", "await", "break", "const", "continue", "crate", "dyn",
    "else", "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let",
    "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self",
    "Self", "static", "struct", "super", "trait", "true", "type", "union",
    "unsafe", "use", "where", "while",
}

SQL_KEYWORDS = {
    "select", "from", "where", "join", "left", "right", "inner", "outer", "on",
    "group", "by", "order", "having", "limit", "offset", "insert", "into",
    "values", "create", "table", "index", "if", "not", "exists", "primary",
    "key", "references", "foreign", "unique", "update", "set", "delete",
    "drop", "alter", "and", "or", "as", "asc", "desc", "distinct", "count",
    "sum", "coalesce", "like", "escape", "integer", "text", "real", "default",
    "constraint", "using", "case", "when", "then", "else", "end", "null",
    "is", "true", "false", "replace", "view", "autoincrement",
}


def _excluded(rel_parts: tuple[str, ...], config: dict) -> bool:
    excluded = set(config.get("exclude_components", DEFAULT_CONFIG["exclude_components"]))
    for part in rel_parts[:-1]:
        if part in excluded:
            return True
    name = rel_parts[-1]
    if name.startswith("test_") or name.endswith("_test.py"):
        return True
    if name.endswith((".test.js", ".spec.js", ".test.ts", ".spec.ts", "_test.go")):
        return True
    return False


def _language(path: Path) -> str | None:
    suffix = path.suffix.lower().lstrip(".")
    if suffix == "py":
        return "python"
    if suffix in ("js", "mjs", "ts", "tsx"):
        return "js"
    if suffix == "go":
        return "go"
    if suffix == "rs":
        return "rust"
    if suffix == "sql":
        return "sql"
    return None


def _logic_lines(source: str, start_line: int, end_line: int) -> int:
    lines = source.splitlines()
    count = 0
    for number in range(max(1, start_line), min(len(lines), end_line) + 1):
        text = lines[number - 1].strip()
        if not text or text.startswith("#") or text.startswith("//"):
            continue
        count += 1
    return count


# ---------------------------------------------------------------------------
# Python AST structural blocks
# ---------------------------------------------------------------------------

def _strip_docstring(body: list) -> list:
    if body and isinstance(body[0], ast.Expr) and isinstance(body[0].value, ast.Constant):
        if isinstance(body[0].value.value, str):
            return body[1:]
    return body


def _norm_python(node):
    if node is None:
        return None
    if isinstance(node, list):
        return tuple(_norm_python(item) for item in node)
    if isinstance(node, ast.AST):
        cls = type(node).__name__
        if cls in ("Load", "Store", "Del", "AugLoad", "AugStore", "Param"):
            return cls
        if cls == "Constant":
            return ("Const",)
        if cls == "Name":
            return ("Name", "$id")
        if cls == "arg":
            return ("arg", "$arg", _norm_python(node.annotation))
        if cls in ("FunctionDef", "AsyncFunctionDef"):
            body = _strip_docstring(list(node.body))
            return (
                cls,
                "$fn",
                _norm_python(node.args),
                _norm_python(body),
                _norm_python(node.decorator_list),
                _norm_python(node.returns),
            )
        if cls == "ClassDef":
            body = _strip_docstring(list(node.body))
            return ("ClassDef", "$cls", _norm_python(node.bases), _norm_python(body))
        if cls == "Lambda":
            return ("Lambda", _norm_python(node.args), _norm_python(node.body))
        if cls == "Attribute":
            return ("Attribute", _norm_python(node.value), node.attr)
        if cls == "keyword":
            return ("keyword", node.arg, _norm_python(node.value))
        if cls == "alias":
            return ("alias", "$alias")
        if cls == "ExceptHandler":
            return ("ExceptHandler", _norm_python(node.type), "$exc", _norm_python(node.body))
        if cls == "Global":
            return ("Global", tuple("$id" for _ in node.names))
        if cls == "Nonlocal":
            return ("Nonlocal", tuple("$id" for _ in node.names))
        if cls == "MatchAs":
            return ("MatchAs", "$id", _norm_python(node.pattern))
        fields = []
        for field, value in ast.iter_fields(node):
            if field in ("type_comment", "type_params"):
                continue
            if field == "name" and cls in ("TryStar",):
                fields.append((field, _norm_python(value)))
            else:
                fields.append((field, _norm_python(value)))
        return (cls, tuple(fields))
    return repr(node)


def _python_blocks(source: str, config: dict) -> list[dict]:
    min_lines = int(config.get("min_logic_lines", 8))
    try:
        tree = ast.parse(source)
    except SyntaxError:
        return []
    blocks: list[dict] = []
    seen = set()

    def visit_container(statements: list, owner_kind: str):
        if not isinstance(statements, list):
            return
        stmts = [s for s in statements if isinstance(s, ast.stmt)]
        if not stmts:
            return
        if owner_kind == "body":
            stmts = _strip_docstring(stmts)
        count = len(stmts)
        for i in range(count):
            for j in range(i, count):
                span_stmts = stmts[i:j + 1]
                start = min(getattr(s, "lineno", 1) for s in span_stmts)
                end = max(getattr(s, "end_lineno", getattr(s, "lineno", 1)) or getattr(s, "lineno", 1)
                          for s in span_stmts)
                logic = _logic_lines(source, start, end)
                if logic < min_lines:
                    continue
                normalized = _norm_python(span_stmts)
                key = (repr(normalized), start, end)
                if key in seen:
                    continue
                seen.add(key)
                blocks.append({
                    "file": None,
                    "start": start,
                    "end": end,
                    "logic_lines": logic,
                    "fingerprint": repr(normalized),
                    "kind": "python-ast",
                })

    for node in ast.walk(tree):
        for field in ("body", "orelse", "finalbody"):
            value = getattr(node, field, None)
            if isinstance(value, list) and all(isinstance(item, ast.stmt) for item in value):
                visit_container(value, field)
    return blocks


# ---------------------------------------------------------------------------
# Generic token-stripped structural blocks (JS/TS/Go/Rust/SQL)
# ---------------------------------------------------------------------------

_MULTI_OPS = (
    "<<=", ">>=", ">>>", "===", "!==", "**=", "...", "::", "->", "=>",
    ":=", "==", "!=", "<=", ">=", "&&", "||", "++", "--", "+=", "-=",
    "*=", "/=", "%=", "&=", "|=", "^=", "<<", ">>", "??", "?.", "**",
)


def _keywords_for(lang: str) -> set[str]:
    if lang == "js":
        return JS_KEYWORDS
    if lang == "go":
        return GO_KEYWORDS
    if lang == "rust":
        return RUST_KEYWORDS
    if lang == "sql":
        return SQL_KEYWORDS
    return set()


def _tokenize(source: str, lang: str) -> list[tuple[str, int]]:
    """Return (normalized_token, 1-based line) pairs."""
    keywords = _keywords_for(lang)
    tokens: list[tuple[str, int]] = []
    i = 0
    line = 1
    n = len(source)
    while i < n:
        ch = source[i]
        if ch == "\n":
            line += 1
            i += 1
            continue
        if ch.isspace():
            i += 1
            continue
        if ch == "/" and i + 1 < n and source[i + 1] == "/":
            i += 2
            while i < n and source[i] != "\n":
                i += 1
            continue
        if ch == "/" and i + 1 < n and source[i + 1] == "*":
            i += 2
            while i + 1 < n and not (source[i] == "*" and source[i + 1] == "/"):
                if source[i] == "\n":
                    line += 1
                i += 1
            i = min(n, i + 2)
            continue
        if lang == "sql" and ch == "-" and i + 1 < n and source[i + 1] == "-":
            while i < n and source[i] != "\n":
                i += 1
            continue
        if ch in ('"', "'", "`"):
            quote = ch
            start_line = line
            i += 1
            while i < n:
                c = source[i]
                if c == "\\" and i + 1 < n:
                    if source[i + 1] == "\n":
                        line += 1
                    i += 2
                    continue
                if c == quote:
                    i += 1
                    break
                if c == "\n":
                    line += 1
                i += 1
            tokens.append(("L", start_line))
            continue
        if ch.isdigit():
            start_line = line
            while i < n and (source[i].isalnum() or source[i] in "._"):
                i += 1
            tokens.append(("N", start_line))
            continue
        if ch.isalpha() or ch in "_$":
            start_line = line
            j = i + 1
            while j < n and (source[j].isalnum() or source[j] in "_$"):
                j += 1
            word = source[i:j]
            i = j
            if lang == "sql":
                lowered = word.lower()
                if lowered in keywords:
                    tokens.append((lowered, start_line))
                else:
                    tokens.append(("I", start_line))
            elif word in keywords:
                tokens.append((word, start_line))
            else:
                tokens.append(("I", start_line))
            continue
        matched = None
        for op in _MULTI_OPS:
            if source.startswith(op, i):
                matched = op
                break
        if matched is not None:
            tokens.append((matched, line))
            i += len(matched)
            continue
        tokens.append((ch, line))
        i += 1
    return tokens


def _generic_blocks(source: str, lang: str, config: dict) -> list[dict]:
    min_lines = int(config.get("min_logic_lines", 8))
    min_tokens = int(config.get("min_tokens", 24))
    tokens = _tokenize(source, lang)
    blocks: list[dict] = []
    seen = set()

    if lang == "sql":
        # Normalized line windows for SQL files (rarely used for reuse tasks).
        line_tokens: dict[int, list[str]] = {}
        for tok, line in tokens:
            line_tokens.setdefault(line, []).append(tok)
        ordered = sorted(line_tokens)
        for start_idx in range(len(ordered)):
            for end_idx in range(start_idx, len(ordered)):
                seq_lines = ordered[start_idx:end_idx + 1]
                logic = len(seq_lines)
                if logic < min_lines:
                    continue
                flat = tuple(tok for number in seq_lines for tok in line_tokens[number])
                if len(flat) < min_tokens:
                    continue
                fp = repr(flat)
                key = (fp, seq_lines[0], seq_lines[-1])
                if key in seen:
                    continue
                seen.add(key)
                blocks.append({
                    "file": None, "start": seq_lines[0], "end": seq_lines[-1],
                    "logic_lines": logic, "fingerprint": fp, "kind": "sql-tokens",
                })
        return blocks

    # Brace-delimited structural blocks: helper bodies and inlined blocks.
    stack: list[int] = []
    for index, (tok, _line) in enumerate(tokens):
        if tok == "{":
            stack.append(index)
        elif tok == "}" and stack:
            open_index = stack.pop()
            region = tokens[open_index + 1:index]
            if not region:
                continue
            distinct_lines = sorted({line for _tok, line in region})
            logic = len(distinct_lines)
            flat = tuple(tok for tok, _line in region)
            if logic < min_lines or len(flat) < min_tokens:
                continue
            fp = repr(flat)
            start_line, end_line = distinct_lines[0], distinct_lines[-1]
            key = (fp, start_line, end_line)
            if key in seen:
                continue
            seen.add(key)
            blocks.append({
                "file": None, "start": start_line, "end": end_line,
                "logic_lines": logic, "fingerprint": fp, "kind": f"{lang}-brace-tokens",
                "lines": set(distinct_lines),
            })

    # Token n-gram fallback for formatting-insensitive duplicate helpers.
    window = max(16, min_tokens)
    if len(tokens) >= window:
        for start_index in range(0, len(tokens) - window + 1):
            chunk = tokens[start_index:start_index + window]
            distinct_lines = sorted({line for _tok, line in chunk})
            if len(distinct_lines) < min_lines:
                continue
            flat = tuple(tok for tok, _line in chunk)
            fp = repr(flat)
            start_line, end_line = distinct_lines[0], distinct_lines[-1]
            key = (fp, start_line, end_line)
            if key in seen:
                continue
            seen.add(key)
            blocks.append({
                "file": None, "start": start_line, "end": end_line,
                "logic_lines": len(distinct_lines), "fingerprint": fp,
                "kind": f"{lang}-token-window", "lines": set(distinct_lines),
            })
    return blocks


def extract_blocks_from_source(source: str, lang: str, config: dict) -> list[dict]:
    if lang == "python":
        return _python_blocks(source, config)
    return _generic_blocks(source, lang, config)


def extract_repo_blocks(root: Path, config: dict) -> list[dict]:
    root = Path(root)
    languages = set(config.get("languages", DEFAULT_CONFIG["languages"]))
    blocks: list[dict] = []
    for path in sorted(root.rglob("*")):
        if not path.is_file():
            continue
        rel_parts = path.relative_to(root).parts
        if _excluded(rel_parts, config):
            continue
        lang = _language(path)
        if lang is None:
            continue
        suffix = path.suffix.lower().lstrip(".")
        if suffix not in languages:
            continue
        try:
            source = path.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        for block in extract_blocks_from_source(source, lang, config):
            block["file"] = path.relative_to(root).as_posix()
            blocks.append(block)
    return blocks


def _added_lines_by_file(base_dir: Path, patched_dir: Path, config: dict) -> dict[str, set[int]]:
    added: dict[str, set[int]] = {}
    patched_files = {
        p.relative_to(patched_dir).as_posix(): p
        for p in Path(patched_dir).rglob("*")
        if p.is_file() and not _excluded(p.relative_to(patched_dir).parts, config)
    }
    for rel, patched_path in patched_files.items():
        base_path = Path(base_dir) / rel
        try:
            new_text = patched_path.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        if not base_path.is_file():
            added[rel] = set(range(1, len(new_text.splitlines()) + 2))
            continue
        try:
            old_text = base_path.read_text(encoding="utf-8", errors="replace")
        except OSError:
            old_text = ""
        if old_text == new_text:
            continue
        old_lines = old_text.splitlines()
        new_lines = new_text.splitlines()
        matcher = difflib.SequenceMatcher(a=old_lines, b=new_lines, autojunk=False)
        lines: set[int] = set()
        for tag, _i1, _i2, j1, j2 in matcher.get_opcodes():
            if tag in ("replace", "insert"):
                lines.update(range(j1 + 1, j2 + 1))
        if lines:
            added[rel] = lines
    return added


def detect_new_duplicates(base_dir: Path, patched_dir: Path, config: dict | None = None) -> dict:
    config = {**DEFAULT_CONFIG, **(config or {})}
    base_blocks = extract_repo_blocks(base_dir, config)
    patched_blocks = extract_repo_blocks(patched_dir, config)
    added_lines = _added_lines_by_file(base_dir, patched_dir, config)
    base_by_fp: dict[str, list[dict]] = {}
    for block in base_blocks:
        base_by_fp.setdefault(block["fingerprint"], []).append(block)

    duplicates: list[dict] = []
    new_added_blocks: list[dict] = []
    for block in patched_blocks:
        lines = block.get("lines") or set(range(block["start"], block["end"] + 1))
        added = added_lines.get(block["file"], set())
        if not (lines & added):
            continue
        new_added_blocks.append(block)
        matches = base_by_fp.get(block["fingerprint"])
        if matches:
            duplicates.append({
                "file": block["file"],
                "start": block["start"],
                "end": block["end"],
                "logic_lines": block["logic_lines"],
                "kind": block["kind"],
                "matched_base": [
                    {"file": m["file"], "start": m["start"], "end": m["end"]}
                    for m in matches[:3]
                ],
            })

    # Duplicate among two newly added locations (not present in base).
    seen_new: dict[str, list[dict]] = {}
    for block in new_added_blocks:
        if block["fingerprint"] in base_by_fp:
            continue
        seen_new.setdefault(block["fingerprint"], []).append(block)
    for fp, group in seen_new.items():
        locations = {(b["file"], b["start"], b["end"]) for b in group}
        if len(locations) >= 2:
            first = group[0]
            duplicates.append({
                "file": first["file"], "start": first["start"], "end": first["end"],
                "logic_lines": first["logic_lines"], "kind": first["kind"],
                "matched_base": [
                    {"file": b["file"], "start": b["start"], "end": b["end"]}
                    for b in group[1:3]
                ],
            })

    return {
        "duplicates": len(duplicates),
        "blocks": duplicates[:30],
        "base_block_count": len(base_blocks),
        "patched_block_count": len(patched_blocks),
        "config": {
            "min_logic_lines": config["min_logic_lines"],
            "min_tokens": config["min_tokens"],
        },
    }


def evaluate(entry: dict, base_dir: Path, patched_dir: Path,
             hidden_dir: Path | None = None) -> dict:
    config = {}
    if hidden_dir is not None:
        import json

        oracle_file = Path(hidden_dir) / "oracle.json"
        if oracle_file.is_file():
            oracle = json.loads(oracle_file.read_text(encoding="utf-8"))
            config = oracle.get("config", {})
    result = detect_new_duplicates(Path(base_dir), Path(patched_dir), config)
    return result
