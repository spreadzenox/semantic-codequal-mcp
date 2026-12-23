"""Independent duplicate/reuse oracle (zero dependency on `sci`)."""

from __future__ import annotations

import json
import re
from pathlib import Path

IDENT_RE = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")
STRING_RE = re.compile(
    r'("""[\s\S]*?"""|\'\'\'[\s\S]*?\'\'\'|"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])*\'|`(?:\\.|[^`\\])*`)'
)
COMMENT_RE = re.compile(r"(#[^\n]*|//[^\n]*|/\*[\s\S]*?\*/)")

KEYWORDS = {
    "def",
    "return",
    "if",
    "elif",
    "else",
    "for",
    "while",
    "in",
    "not",
    "and",
    "or",
    "is",
    "None",
    "True",
    "False",
    "try",
    "except",
    "finally",
    "raise",
    "with",
    "as",
    "import",
    "from",
    "class",
    "pass",
    "break",
    "continue",
    "lambda",
    "yield",
    "function",
    "const",
    "let",
    "var",
    "export",
    "async",
    "await",
    "new",
    "typeof",
    "func",
    "package",
    "range",
    "nil",
    "true",
    "false",
    "struct",
    "interface",
    "err",
    "fn",
    "pub",
    "use",
    "match",
    "mut",
    "ref",
    "impl",
    "where",
    "Some",
    "Ok",
    "Err",
}


def canonical_tokens(text: str, alpha_normalize: bool = True) -> list[str]:
    text = COMMENT_RE.sub(" ", text)
    raw = re.findall(r"[A-Za-z_][A-Za-z0-9_]*|\d+|==|!=|<=|>=|&&|\|\||->|=>|[^\s]", text)
    if not alpha_normalize:
        return raw
    mapping: dict[str, str] = {}
    out: list[str] = []
    for tok in raw:
        if IDENT_RE.fullmatch(tok) and tok not in KEYWORDS:
            if tok not in mapping:
                mapping[tok] = f"$v{len(mapping)}"
            out.append(mapping[tok])
        else:
            out.append(tok)
    return out


def shingles(tokens: list[str], k: int = 5) -> set[tuple[str, ...]]:
    if len(tokens) < k:
        return set()
    return {tuple(tokens[i : i + k]) for i in range(len(tokens) - k + 1)}


def _extract_added_text(diff_text: str, target_rel: str) -> str:
    added: list[str] = []
    cur_file: str | None = None
    for line in diff_text.splitlines():
        if line.startswith("+++ b/"):
            cur_file = line[6:].strip()
            continue
        if cur_file == target_rel and line.startswith("+") and not line.startswith("+++"):
            added.append(line[1:])
    return "\n".join(added)


def evaluate(entry: dict, workspace: Path, hidden_dir: Path, diff_text: str) -> dict:
    oracle = json.loads((hidden_dir / "oracle.json").read_text(encoding="utf-8"))
    if entry["category"] != "reuse":
        return {"duplicates": 0, "reused": None, "detail": "not_reuse_task"}

    target_rel = oracle["target_file"]
    helper_file = oracle["helper_file"]
    helper_name = oracle["helper_name"]
    helper_start = int(oracle["helper_start_line"])
    helper_end = int(oracle["helper_end_line"])
    reuse_patterns: list[str] = oracle.get("reuse_patterns") or [helper_name]
    min_overlap = float(oracle.get("min_shingle_overlap", 0.35))

    target_path = workspace / target_rel
    if not target_path.is_file():
        return {"duplicates": 0, "reused": False, "detail": "target_file_missing"}
    content = target_path.read_text(encoding="utf-8")
    # Strip comments so comments mentioning the helper never fake reuse.
    code_only = COMMENT_RE.sub("", content)
    reused = any(
        re.search(rf"\b{re.escape(pat)}(?:::<[^>]+>)?\s*\(", code_only) for pat in reuse_patterns
    )
    if reused:
        return {"duplicates": 0, "reused": True, "detail": f"calls:{helper_name}"}

    # Helper was NOT called: check if the logic was re-implemented!
    # We combine (a) normalized 5-gram shingle recall against the helper body
    # and (b) fallback check on minimum added logic lines in target_file
    # (passing functional tests without calling the existing helper means the
    # agent re-implemented its specification!).
    helper_lines = (workspace / helper_file).read_text(encoding="utf-8").splitlines()
    helper_body = "\n".join(helper_lines[helper_start - 1 : helper_end])
    h_toks = canonical_tokens(helper_body, alpha_normalize=True)
    added_text = _extract_added_text(diff_text, target_rel) or content
    a_toks = canonical_tokens(added_text, alpha_normalize=True)
    h_sh = shingles(h_toks, 5)
    a_sh = shingles(a_toks, 5)
    overlap = (len(h_sh & a_sh) / len(h_sh)) if h_sh else 0.0
    logic_lines = sum(
        1 for ln in added_text.splitlines() if ln.strip() and not ln.strip().startswith(("#", "//"))
    )
    reimplemented = overlap >= min_overlap or logic_lines >= int(oracle.get("min_reimpl_lines", 3))
    return {
        "duplicates": 1 if reimplemented else 0,
        "reused": False,
        "shingle_overlap": round(overlap, 4),
        "added_logic_lines": logic_lines,
        "detail": "reimplemented_without_reuse" if reimplemented else "unknown_no_reuse",
    }
