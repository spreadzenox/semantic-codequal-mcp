"""Classification syntaxique fidele des clones ``Type-1`` a ``Type-4``.

Definitions (BigCloneBench / Roy-Cordy, appliquees aux sources Python) :

* ``Type-1`` : sequences de jetons identiques hors mise en page, commentaires
  et docstrings (le nom de la fonction hote est un renommage trivial) ;
* ``Type-2`` : identiques apres renommage alpha coherent des identifiants et
  normalisation des litteraux ;
* ``Type-3`` : quasi-identiques apres normalisation Type-2, avec insertions,
  suppressions ou reordonnancements de statements (similarite de jetons
  normalises >= ``TYPE3_MIN_SIMILARITY``) ;
* ``Type-4`` : implementations syntaxiquement distinctes (algorithmes
  differents) sous le seuil Type-3.

La classe est purement syntaxique : elle s'applique aux positifs (A/B/C) comme
aux negatifs apparies (D/E), qui portent ainsi la strate de proximite
syntaxique de leur quasi-clone.
"""

from __future__ import annotations

import builtins
import difflib
import io
import keyword
import re
import tokenize
from collections.abc import Sequence

TYPE3_MIN_SIMILARITY = 0.60
_BUILTINS = frozenset(dir(builtins))
_DEF_RE = re.compile(r"^(\s*)(async\s+def|def|class)\s+([A-Za-z_]\w*)")
_FALLBACK_TOKEN = re.compile(
    r"\"\"\"[\s\S]*?\"\"\"|'''[\s\S]*?'''|\"(?:\\.|[^\"\\])*\"|'(?:\\.|[^'\\])*'"
    r"|#[^\n]*|\d+(?:\.\d+)?|[A-Za-z_]\w*|\*\*|//|<<|>>|[<>=!]=|->|\S"
)


def _dedent_fragment(source: str) -> str:
    lines = source.splitlines()
    indents = [len(line) - len(line.lstrip(" \t")) for line in lines if line.strip()]
    if not indents:
        return source
    cut = min(indents)
    return "\n".join(line[cut:] if len(line) >= cut else line.lstrip() for line in lines) + "\n"


def _raw_tokens(source: str) -> list[tuple[str, str]]:
    """Jetons (kind, valeur) hors commentaires, mise en page et docstrings."""
    text = _dedent_fragment(source)
    layout = {
        tokenize.COMMENT,
        tokenize.NL,
        tokenize.NEWLINE,
        tokenize.INDENT,
        tokenize.DEDENT,
        tokenize.ENCODING,
        tokenize.ENDMARKER,
    }
    try:
        raw = list(tokenize.generate_tokens(io.StringIO(text).readline))
    except (tokenize.TokenError, IndentationError, SyntaxError):
        raw = None
    if raw is not None:
        out: list[tuple[str, str]] = []
        for index, tok in enumerate(raw):
            if tok.type in layout:
                continue
            if tok.type == tokenize.STRING:
                before = next(
                    (t.type for t in reversed(raw[:index]) if t.type != tokenize.NL), None
                )
                after = next((t.type for t in raw[index + 1 :] if t.type != tokenize.COMMENT), None)
                if before in (None, tokenize.NEWLINE, tokenize.INDENT, tokenize.DEDENT) and (
                    after in (None, tokenize.NEWLINE, tokenize.ENDMARKER)
                ):
                    continue  # docstring / chaine-statement
            out.append((tokenize.tok_name.get(tok.type, "OP"), tok.string))
        return out
    out = []
    for value in _FALLBACK_TOKEN.findall(source):
        if value.startswith("#") or value.startswith(('"""', "'''")):
            continue
        if value[0].isdigit():
            out.append(("NUMBER", value))
        elif value[0] in "\"'":
            out.append(("STRING", value))
        elif value[0].isalpha() or value[0] == "_":
            out.append(("NAME", value))
        else:
            out.append(("OP", value))
    return out


def type1_tokens(source: str) -> list[str]:
    """Jetons Type-1 : noms de definitions hote neutralises (renommage trivial)."""
    tokens = _raw_tokens(source)
    values: list[str] = []
    for index, (kind, value) in enumerate(tokens):
        if kind == "NAME" and index > 0 and tokens[index - 1][1] in {"def", "class"}:
            values.append("<DEF>")
        else:
            values.append(value)
    return values


def normalized_tokens(source: str) -> list[str]:
    """Jetons Type-2 : renommage alpha coherent + litteraux normalises."""
    tokens = _raw_tokens(source)
    mapping: dict[str, str] = {}
    values: list[str] = []
    for index, (kind, value) in enumerate(tokens):
        if kind == "NAME" and not keyword.iskeyword(value):
            previous = tokens[index - 1][1] if index > 0 else ""
            if previous == "." or value in _BUILTINS and value not in mapping:
                values.append(value)
                continue
            if value not in mapping:
                mapping[value] = f"v{len(mapping)}"
            values.append(mapping[value])
        elif kind == "NUMBER":
            values.append("<NUM>")
        elif kind == "STRING":
            values.append("<STR>")
        else:
            values.append(value)
    return values


def token_similarity(left: Sequence[str], right: Sequence[str]) -> float:
    if not left and not right:
        return 1.0
    return difflib.SequenceMatcher(None, list(left), list(right), autojunk=False).ratio()


def classify_clone_type(left_source: str, right_source: str) -> int:
    """Retourne 1, 2, 3 ou 4 selon la proximite syntaxique fidele."""
    if type1_tokens(left_source) == type1_tokens(right_source):
        return 1
    left_norm = normalized_tokens(left_source)
    right_norm = normalized_tokens(right_source)
    if left_norm == right_norm:
        return 2
    if token_similarity(left_norm, right_norm) >= TYPE3_MIN_SIMILARITY:
        return 3
    return 4


def clone_type_label(clone_type: int | None) -> str | None:
    if clone_type is None:
        return None
    return f"Type-{int(clone_type)}"


__all__ = [
    "TYPE3_MIN_SIMILARITY",
    "classify_clone_type",
    "clone_type_label",
    "normalized_tokens",
    "token_similarity",
    "type1_tokens",
]
