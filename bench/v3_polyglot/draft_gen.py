"""Structural AST/CST cross-language draft translator for the V3-3 retrieval bench.

Each retrieval target is read from its pinned repository (read-only), parsed
into a language-neutral structural IR (Python with the stdlib ``ast`` module;
JavaScript/TypeScript, Go and Rust with a lexer plus recursive brace-block /
Pratt expression parser), and rendered as a *different* language's source.
The renderer mirrors parameter arity, nested control flow, statement order,
operators, calls/member calls/indexing and collection/numeric/string literal
shape, while strictly masking every identifier, callee, method, field and
string literal to generic ``pN``/``vN``/``cal_N``/``mN``/``fN``/``sN`` names.
"""
from __future__ import annotations

import ast
import re
import textwrap
from pathlib import Path

# Language keywords / ubiquitous tokens that are not considered "unique path
# tokens" for masking purposes (kept for build_corpus.path_forbidden_tokens).
KEYWORDS_AND_GENERIC = {
    "and", "any", "async", "await", "bool", "boolean", "break", "by", "byte",
    "case", "catch", "chan", "char", "class", "const", "continue", "copy",
    "def", "default", "defer", "delete", "do", "double", "elif", "else",
    "enum", "errors", "except", "export", "extern", "false", "final", "finally",
    "float", "float32", "float64", "fn", "for", "from", "func", "function",
    "go", "goto", "if", "impl", "import", "in", "int", "int32", "int64",
    "interface", "is", "lambda", "len", "let", "loop", "make", "map", "match",
    "mod", "mut", "new", "nil", "none", "not", "null", "number", "object",
    "of", "option", "or", "package", "pass", "pub", "raise", "range", "ref",
    "return", "run", "select", "self", "short", "static", "string", "struct",
    "super", "switch", "this", "throw", "trait", "true", "try", "type",
    "typeof", "uint", "uint64", "undefined", "unsafe", "use", "using", "var",
    "vec", "void", "where", "while", "with", "yield", "src", "lib", "test",
    "tests", "app", "core", "base", "main", "index", "mod", "rs", "py", "ts",
    "tsx", "js", "jsx", "mjs", "cjs", "go", "json", "html", "css", "md",
    "txt", "yaml", "yml", "toml", "lock", "common", "utils", "util", "data",
    "types", "client", "server", "api", "internal", "packages", "package",
    "crates", "crate", "example", "examples", "tests", "testing", "typed",
    "untyped", "gen", "generated",
}

SHAPES = (
    "ast_structural", "control_flow", "expression_tree", "statement_order",
    "nested_branch", "nested_loop", "try_catch", "switch_match",
)

LANG_ALIASES = {
    "js": "javascript", "ts": "typescript", "py": "python",
}

# ---------------------------------------------------------------------------
# Number normalization and tokenizer for brace languages
# ---------------------------------------------------------------------------

def normalize_number(raw: str) -> str:
    s = raw.strip().replace("_", "")
    # Strip JS/Rust/Go numeric suffixes.
    s2 = re.sub(r"(?i)(?:u?i(?:8|16|32|64|128|size)|u(?:8|16|32|64|128|size)|f(?:32|64)|n)$", "", s)
    if not s2:
        return "0"
    try:
        if s2.lower().startswith("0x"):
            return str(int(s2, 16))
        if s2.lower().startswith("0b"):
            return str(int(s2[2:], 2))
        if s2.lower().startswith("0o"):
            return str(int(s2[2:], 8))
        if s2.lower().startswith("0x"):
            return str(int(s2, 16))
        if re.fullmatch(r"[0-9]+", s2):
            return str(int(s2, 10))
        if re.fullmatch(r"[0-9]*\.[0-9]+(?:[eE][+-]?[0-9]+)?|[0-9]+\.(?:[eE][+-]?[0-9]+)?|[0-9]+[eE][+-]?[0-9]+", s2):
            f = float(s2)
            if f.is_integer() and abs(f) < 1e15:
                return str(int(f))
            return repr(f)
    except Exception:
        pass
    m = re.search(r"[0-9]+(?:\.[0-9]+)?", s)
    return m.group(0) if m else "0"


_IDENT_START = re.compile(r"[A-Za-z_$]|[^\W\d]", re.UNICODE)
_IDENT_CONT = re.compile(r"[A-Za-z0-9_$]|\w", re.UNICODE)

MULTI_OPS = [
    ">>>=", "...", "===", "!==", ">>>", "<<=", ">>=", "**=", "&&=", "||=", "??=",
    "=>", "==", "!=", "<=", ">=", "&&", "||", "??", "?.", "++", "--", "+=",
    "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<", ">>", "**", "//", "::",
    "->", ":=", "<-", "..=", "..",
]


def _is_ident_start(ch: str) -> bool:
    return bool(ch) and (ch.isalpha() or ch in "_$" or ord(ch) > 127)


def _is_ident_cont(ch: str) -> bool:
    return bool(ch) and (ch.isalnum() or ch in "_$" or ord(ch) > 127)


def _regex_allowed(prev) -> bool:
    if prev is None:
        return True
    kind, text = prev
    if kind == "nl":
        return True
    if kind == "id":
        return text in {
            "return", "case", "throw", "typeof", "void", "delete", "await",
            "yield", "in", "of", "instanceof", "new", "else", "do", "match",
            "if", "while", "for", "when",
        }
    if kind == "num" or kind == "str":
        return False
    return text not in (")", "]", "}", "++", "--")


def tokenize(source: str, lang: str) -> list[tuple[str, str]]:
    """Tokenize JS/TS, Go or Rust source; comments are dropped, newlines kept."""
    toks: list[tuple[str, str]] = []
    i = 0
    n = len(source)
    last_sig = None

    def emit(kind: str, text: str):
        nonlocal last_sig
        toks.append((kind, text))
        if kind != "nl":
            last_sig = (kind, text)

    while i < n:
        c = source[i]
        if c in " \t\r\f\v":
            i += 1
            continue
        if c == "\n":
            emit("nl", "\n")
            i += 1
            continue
        # Comments
        if c == "/" and i + 1 < n and source[i + 1] == "/":
            j = source.find("\n", i + 2)
            i = n if j < 0 else j
            continue
        if c == "/" and i + 1 < n and source[i + 1] == "*":
            depth = 1
            j = i + 2
            had_nl = False
            while j < n and depth > 0:
                if source.startswith("/*", j) and lang == "rust":
                    depth += 1
                    j += 2
                elif source.startswith("*/", j):
                    depth -= 1
                    j += 2
                else:
                    if source[j] == "\n":
                        had_nl = True
                    j += 1
            if had_nl:
                emit("nl", "\n")
            i = j
            continue
        # Rust raw strings r"..." / r#"..."# and byte variants
        if lang == "rust" and c in "rb" and i + 1 < n and (source[i + 1] == '"' or source[i + 1] == "#"):
            j = i
            if source[j] in "rb":
                j += 1
            if j < n and source[j] == "r":
                j += 1
            hashes = 0
            while j < n and source[j] == "#":
                hashes += 1
                j += 1
            if j < n and source[j] == '"':
                j += 1
                end_marker = '"' + "#" * hashes
                k = source.find(end_marker, j)
                i = n if k < 0 else k + len(end_marker)
                emit("str", source[max(0, i - 2):i])
                continue
        # Go raw string
        if lang == "go" and c == "`":
            j = i + 1
            while j < n and source[j] != "`":
                j += 1
            j = min(n, j + 1)
            emit("str", source[i:j])
            i = j
            continue
        # Python triple quote not used by brace languages; strings
        if c in ('"', "'"):
            if lang == "rust" and c == "'":
                # Distinguish char literal from lifetime.
                if i + 2 < n and source[i + 1] == "\\":
                    k = source.find("'", i + 2)
                    if 0 <= k <= i + 7:
                        emit("str", source[i:k + 1])
                        i = k + 1
                        continue
                if i + 2 < n and source[i + 2] == "'":
                    emit("str", source[i:i + 3])
                    i += 3
                    continue
                emit("op", "'")
                i += 1
                continue
            quote = c
            triple = source.startswith(quote * 3, i)
            j = i + (3 if triple else 1)
            while j < n:
                ch = source[j]
                if ch == "\\":
                    j += 2
                    continue
                if triple and source.startswith(quote * 3, j):
                    j += 3
                    break
                if not triple and ch == quote:
                    j += 1
                    break
                if ch == "\n" and not triple:
                    break
                j += 1
            j = min(j, n)
            emit("str", source[i:j])
            i = j
            continue
        # JS/TS template literal
        if c == "`" and lang in ("javascript", "typescript"):
            j = i + 1
            depth = 0
            while j < n and source[j] != "`":
                if source[j] == "\\":
                    j += 2
                    continue
                if source.startswith("${", j):
                    depth += 1
                    j += 2
                    continue
                if source[j] == "}" and depth > 0:
                    depth -= 1
                    j += 1
                    continue
                j += 1
            j = min(n, j + 1)
            emit("str", source[i:j])
            i = j
            continue
        # JS/TS regex literal
        if c == "/" and lang in ("javascript", "typescript") and _regex_allowed(last_sig):
            j = i + 1
            in_class = False
            ok = False
            while j < n:
                ch = source[j]
                if ch == "\\":
                    j += 2
                    continue
                if ch == "[":
                    in_class = True
                elif ch == "]":
                    in_class = False
                elif ch == "/" and not in_class:
                    j += 1
                    ok = True
                    break
                elif ch == "\n":
                    break
                j += 1
            if ok:
                while j < n and source[j].isalpha():
                    j += 1
                emit("str", source[i:j])
                i = j
                continue
        # Numbers
        if c.isdigit() or (c == "." and i + 1 < n and source[i + 1].isdigit()):
            j = i
            if source.startswith(("0x", "0X", "0b", "0B", "0o", "0O"), j):
                j += 2
                while j < n and (source[j].isalnum() or source[j] == "_"):
                    j += 1
            else:
                while j < n and (source[j].isdigit() or source[j] == "_"):
                    j += 1
                if j < n and source[j] == "." and not source.startswith("..", j):
                    j += 1
                    while j < n and (source[j].isdigit() or source[j] == "_"):
                        j += 1
                if j < n and source[j] in "eE":
                    k = j + 1
                    if k < n and source[k] in "+-":
                        k += 1
                    if k < n and source[k].isdigit():
                        j = k
                        while j < n and (source[j].isdigit() or source[j] == "_"):
                            j += 1
                if j < n and source[j] == "n":
                    j += 1
                else:
                    m = re.match(r"(?:[ui](?:8|16|32|64|128|size)|f(?:32|64))", source[j:])
                    if m:
                        j += len(m.group(0))
            emit("num", source[i:j])
            i = j
            continue
        # Identifiers / keywords
        if _is_ident_start(c):
            j = i + 1
            while j < n and _is_ident_cont(source[j]):
                j += 1
            emit("id", source[i:j])
            i = j
            continue
        # Multi-character operators
        matched = None
        for op in MULTI_OPS:
            if source.startswith(op, i):
                matched = op
                break
        if matched:
            # Dot followed by dot could be range; multi list already includes ..
            emit("op", matched)
            i += len(matched)
            continue
        emit("op", c)
        i += 1
    return toks


def match_pairs(toks: list[tuple[str, str]]) -> dict[int, int]:
    pairs = {"{": "}", "(": ")", "[": "]"}
    closes = {"}": "{", ")": "(", "]": "["}
    m: dict[int, int] = {}
    stack: list[tuple[str, int]] = []
    for idx, (k, t) in enumerate(toks):
        if k != "op":
            continue
        if t in pairs:
            stack.append((t, idx))
        elif t in closes:
            if stack and stack[-1][0] == closes[t]:
                op, oi = stack.pop()
                m[oi] = idx
                m[idx] = oi
    return m


def clean_tokens(ts: list[tuple[str, str]]) -> list[tuple[str, str]]:
    return [t for t in ts if t[0] != "nl"]


def trim_nl(ts: list[tuple[str, str]]) -> list[tuple[str, str]]:
    i = 0
    j = len(ts)
    while i < j and ts[i][0] == "nl":
        i += 1
    while j > i and ts[j - 1][0] == "nl":
        j -= 1
    return list(ts[i:j])


def split_top_level(ts: list[tuple[str, str]], sep: str = ",") -> list[list[tuple[str, str]]]:
    """Split a token list on top-level occurrences of separator token."""
    parts: list[list[tuple[str, str]]] = []
    cur: list[tuple[str, str]] = []
    depth = 0
    for tok in ts:
        k, t = tok
        if k == "nl":
            cur.append(tok)
            continue
        if k == "op":
            if t in "([{":
                depth += 1
            elif t in ")]}":
                depth = max(0, depth - 1)
        if k == "op" and t == sep and depth == 0:
            parts.append(cur)
            cur = []
        else:
            cur.append(tok)
    if cur or parts:
        parts.append(cur)
    return parts


# ---------------------------------------------------------------------------
# Masking
# ---------------------------------------------------------------------------

class Masker:
    """Assigns strict generic masked names in separate namespaces."""

    def __init__(self, params, forbidden_tokens: set[str]):
        self.forbidden = {t.lower() for t in forbidden_tokens if t}
        self.param_map: dict[str, str] = {}
        self.param_names: list[str] = []
        groups = [list(p) if isinstance(p, (list, tuple)) else [p] for p in params]
        for idx, group in enumerate(groups):
            pname = None
            for name in group:
                if name and name not in self.param_map:
                    if pname is None:
                        pname = self._safe(f"p{idx}", "p")
                    self.param_map[name] = pname
            if pname is None:
                pname = self._safe(f"p{idx}", "p")
            self.param_names.append(pname)
        self.local_map: dict[str, str] = {}
        self.callee_map: dict[str, str] = {}
        self.method_map: dict[str, str] = {}
        self.field_map: dict[str, str] = {}
        self.string_map: dict[str, str] = {}
        self._local_n = 0
        self._callee_n = 0
        self._method_n = 0
        self._field_n = 0
        self._string_n = 0
        self._temp_n = 0
        self.param_count = len(groups)

    def _bad(self, cand: str) -> bool:
        low = cand.lower()
        for tok in self.forbidden:
            if not tok:
                continue
            if len(tok) >= 3:
                if tok in low:
                    return True
            elif tok == low:
                return True
        return False

    def _safe(self, cand: str, prefix: str) -> str:
        if not self._bad(cand):
            return cand
        k = 0
        while True:
            k += 1
            alt = f"{cand}q{k}" if k == 1 else f"{prefix}q{k}"
            if not self._bad(alt):
                return alt

    def declare(self, name: str) -> str:
        if not name:
            return self._safe("v0", "v")
        if name in self.param_map:
            return self.param_map[name]
        if name in self.local_map:
            return self.local_map[name]
        cand = self._safe(f"v{self._local_n}", "v")
        self._local_n += 1
        self.local_map[name] = cand
        return cand

    def local(self, name: str) -> str:
        if name in self.param_map:
            return self.param_map[name]
        return self.declare(name)

    def callee(self, name: str) -> str:
        if name in self.callee_map:
            return self.callee_map[name]
        cand = self._safe(f"cal_{self._callee_n}", "cal")
        self._callee_n += 1
        self.callee_map[name] = cand
        return cand

    def method(self, name: str) -> str:
        if name in self.method_map:
            return self.method_map[name]
        cand = self._safe(f"m{self._method_n}", "m")
        self._method_n += 1
        self.method_map[name] = cand
        return cand

    def field(self, name: str) -> str:
        if name in self.field_map:
            return self.field_map[name]
        cand = self._safe(f"f{self._field_n}", "f")
        self._field_n += 1
        self.field_map[name] = cand
        return cand

    def string(self, raw: str) -> str:
        if raw in self.string_map:
            return self.string_map[raw]
        val = self._safe(f"s{self._string_n}", "s")
        self._string_n += 1
        self.string_map[raw] = val
        return val

    def helper(self, key: str) -> str:
        return self.callee("__helper__:" + key)

    def temp(self) -> str:
        while True:
            cand = self._safe(f"v{self._local_n}", "v")
            self._local_n += 1
            if cand not in self.local_map.values() and cand not in self.param_map.values():
                return cand


# ---------------------------------------------------------------------------
# IR constructors
# ---------------------------------------------------------------------------

def lit_num(v: str) -> dict:
    return {"e": "lit", "t": "num", "v": normalize_number(v)}


def lit_str(v: str) -> dict:
    return {"e": "lit", "t": "str", "v": v}


def lit_bool(v: bool) -> dict:
    return {"e": "lit", "t": "bool", "v": "true" if v else "false"}


def lit_null() -> dict:
    return {"e": "lit", "t": "null"}


def var_expr(name: str) -> dict:
    return {"e": "var", "name": name}


def bin_expr(op: str, left: dict, right: dict) -> dict:
    return {"e": "bin", "op": op, "l": left, "r": right}


def un_expr(op: str, x: dict) -> dict:
    return {"e": "un", "op": op, "x": x}


def call_expr(kind: str, callee_name: str | None = None, obj: dict | None = None,
              args: list[dict] | None = None, callee_expr: dict | None = None) -> dict:
    return {"e": "call", "kind": kind, "name": callee_name, "obj": obj,
            "args": args or [], "callee": callee_expr}


def member_expr(obj: dict, field: str) -> dict:
    return {"e": "member", "obj": obj, "field": field}


def index_expr(obj: dict, idx: dict, slice_parts: list[dict] | None = None) -> dict:
    return {"e": "index", "obj": obj, "idx": idx, "slice_parts": slice_parts}


def list_expr(kind: str, items: list[dict], pairs: list[tuple[dict, dict | None]] | None = None) -> dict:
    return {"e": "list", "kind": kind, "items": items, "pairs": pairs}


def simple_node(**kwargs) -> dict:
    return {"k": "simple", **kwargs}


def noop_node() -> dict:
    return {"k": "noop"}

# ---------------------------------------------------------------------------
# Python stdlib ast -> structural IR
# ---------------------------------------------------------------------------

PY_BINOPS = {
    ast.Add: "+", ast.Sub: "-", ast.Mult: "*", ast.Div: "/",
    ast.FloorDiv: "//", ast.Mod: "%", ast.Pow: "**",
    ast.LShift: "<<", ast.RShift: ">>", ast.BitOr: "|",
    ast.BitXor: "^", ast.BitAnd: "&", ast.MatMult: "@",
}
PY_UNARY = {
    ast.USub: "-", ast.UAdd: "+", ast.Not: "!", ast.Invert: "~",
}
PY_CMP = {
    ast.Eq: "==", ast.NotEq: "!=", ast.Lt: "<", ast.LtE: "<=",
    ast.Gt: ">", ast.GtE: ">=", ast.In: "in", ast.NotIn: "not in",
    ast.Is: "is", ast.IsNot: "is not",
}


class PyConverter:
    def __init__(self, masker: Masker):
        self.masker = masker

    def expr(self, node):
        if node is None:
            return lit_null()
        if isinstance(node, ast.Constant):
            v = node.value
            if isinstance(v, bool):
                return lit_bool(v)
            if v is None:
                return lit_null()
            if isinstance(v, (int, float)) and not isinstance(v, bool):
                return lit_num(repr(v))
            if isinstance(v, (str, bytes)):
                return lit_str(self.masker.string(repr(v)))
            return lit_null()
        if isinstance(node, ast.Name):
            return var_expr(self.masker.local(node.id))
        if isinstance(node, ast.BinOp):
            op = PY_BINOPS.get(type(node.op), "+")
            return bin_expr(op, self.expr(node.left), self.expr(node.right))
        if isinstance(node, ast.UnaryOp):
            op = PY_UNARY.get(type(node.op), "-")
            return un_expr(op, self.expr(node.operand))
        if isinstance(node, ast.BoolOp):
            op = "&&" if isinstance(node.op, ast.And) else "||"
            vals = [self.expr(v) for v in node.values]
            out = vals[0] if vals else lit_bool(False)
            for v in vals[1:]:
                out = bin_expr(op, out, v)
            return out
        if isinstance(node, ast.Compare):
            left = self.expr(node.left)
            for op, comp in zip(node.ops, node.comparators):
                cop = PY_CMP.get(type(op), "==")
                right = self.expr(comp)
                left = bin_expr(cop, left, right)
            return left
        if isinstance(node, ast.Call):
            args = [self.expr(a) for a in node.args]
            for kw in node.keywords:
                args.append(self.expr(kw.value))
            if isinstance(node.func, ast.Name):
                return call_expr("func", callee_name=self.masker.callee(node.func.id), args=args)
            if isinstance(node.func, ast.Attribute):
                obj = self.expr(node.func.value)
                return call_expr("method", obj=obj, callee_name=self.masker.method(node.func.attr), args=args)
            return call_expr("expr", callee_expr=self.expr(node.func), args=args)
        if isinstance(node, ast.Attribute):
            return member_expr(self.expr(node.value), self.masker.field(node.attr))
        if isinstance(node, ast.Subscript):
            sl = node.slice
            if isinstance(sl, ast.Slice):
                parts = [self.expr(sl.lower) if sl.lower is not None else lit_null(),
                         self.expr(sl.upper) if sl.upper is not None else lit_null()]
                if sl.step is not None:
                    parts.append(self.expr(sl.step))
                return index_expr(self.expr(node.value), parts[0], slice_parts=parts)
            return index_expr(self.expr(node.value), self.expr(sl))
        if isinstance(node, (ast.List, ast.Tuple, ast.Set)):
            kind = "list" if isinstance(node, ast.List) else ("tuple" if isinstance(node, ast.Tuple) else "set")
            return list_expr(kind, [self.expr(e) for e in node.elts])
        if isinstance(node, ast.Dict):
            pairs = []
            for k, v in zip(node.keys, node.values):
                pairs.append((self.expr(k) if k is not None else None,
                              self.expr(v) if v is not None else lit_null()))
            items = []
            for k, v in pairs:
                if k is not None:
                    items.extend([k, v])
                else:
                    items.append(v)
            return list_expr("dict", items, pairs=pairs)
        if isinstance(node, ast.IfExp):
            return {"e": "ifexp", "q": "ternary", "cond": self.expr(node.test),
                    "a": self.expr(node.body), "b": self.expr(node.orelse)}
        if isinstance(node, ast.Lambda):
            names = self._param_names(node.args)
            params = [self.masker.local(n) for n in names] if names else []
            return {"e": "lambda", "params": params, "params_n": len(names),
                    "stmts": [{"k": "return", "expr": self.expr(node.body)}]}
        if isinstance(node, ast.Await):
            return un_expr("await", self.expr(node.value))
        if isinstance(node, (ast.Yield, ast.YieldFrom)):
            val = getattr(node, "value", None)
            return un_expr("yield", self.expr(val) if val is not None else lit_null())
        if isinstance(node, ast.NamedExpr):
            return {"e": "assignexp", "op": "=", "l": var_expr(self.masker.declare(node.target.id)),
                    "r": self.expr(node.value)}
        if isinstance(node, ast.Starred):
            return un_expr("*", self.expr(node.value))
        if isinstance(node, ast.JoinedStr):
            return lit_str(self.masker.string(ast.dump(node)[:80]))
        if isinstance(node, ast.FormattedValue):
            return self.expr(node.value)
        if isinstance(node, (ast.ListComp, ast.SetComp, ast.GeneratorExp, ast.DictComp)):
            clauses = []
            for gen in node.generators:
                names = self._target_names(gen.target)
                masked_names = [self.masker.declare(n) for n in names]
                # Bind loop variables (declare returns the mapped name used below)
                self.masker.local_map.update({n: m for n, m in zip(names, masked_names)})
                iter_e = self.expr(gen.iter)
                ifs = [self.expr(cond) for cond in gen.ifs]
                clauses.append({"names": masked_names, "iter": iter_e, "ifs": ifs})
            if isinstance(node, ast.DictComp):
                return {"e": "comp", "kind": "dict", "key": self.expr(node.key),
                        "value": self.expr(node.value), "elt": None, "clauses": clauses}
            kind = "set" if isinstance(node, ast.SetComp) else "list"
            return {"e": "comp", "kind": kind, "elt": self.expr(node.elt),
                    "key": None, "value": None, "clauses": clauses}
        if isinstance(node, ast.Slice):
            parts = [self.expr(node.lower) if node.lower is not None else lit_null(),
                     self.expr(node.upper) if node.upper is not None else lit_null()]
            if node.step is not None:
                parts.append(self.expr(node.step))
            return list_expr("tuple", parts)
        if isinstance(node, ast.Argument):
            return var_expr(self.masker.local(node.arg or "arg"))
        # Fallback: preserve calls/operators inside unknown node children if any.
        if hasattr(node, "value") and isinstance(getattr(node, "value"), ast.AST):
            return self.expr(getattr(node, "value"))
        return lit_null()

    @staticmethod
    def _param_names(args: ast.arguments) -> list[str]:
        names = [a.arg for a in list(args.posonlyargs) + list(args.args)]
        if names and names[0] in ("self", "cls"):
            names = names[1:]
        names += [a.arg for a in args.kwonlyargs]
        if args.vararg:
            names.append(args.vararg.arg)
        if args.kwarg:
            names.append(args.kwarg.arg)
        return names

    @staticmethod
    def _target_names(target) -> list[str]:
        if isinstance(target, ast.Name):
            return [target.id]
        if isinstance(target, (ast.Tuple, ast.List)):
            out = []
            for elt in target.elts:
                out.extend(PyConverter._target_names(elt))
            return out
        if isinstance(target, ast.Starred):
            return PyConverter._target_names(target.value)
        return []

    def stmts(self, nodes) -> list[dict]:
        out = []
        for node in nodes:
            converted = self.stmt(node)
            if converted is None:
                continue
            if isinstance(converted, list):
                out.extend(converted)
            else:
                out.append(converted)
        return out

    def stmt(self, node):
        if isinstance(node, (ast.Import, ast.ImportFrom)):
            return None
        if isinstance(node, (ast.Global, ast.Nonlocal)):
            return None
        if isinstance(node, ast.Pass):
            return noop_node()
        if isinstance(node, ast.Expr):
            if isinstance(node.value, ast.Constant) and isinstance(node.value.value, str):
                return simple_node(op="expr", expr=lit_str(self.masker.string(repr(node.value.value))))
            return simple_node(op="expr", expr=self.expr(node.value))
        if isinstance(node, ast.Assign):
            lhs = []
            for t in node.targets:
                lhs.append(self._assign_target(t))
            rhs = self.expr(node.value)
            return simple_node(op="assign", lhs=lhs, rhs=rhs, aop="=")
        if isinstance(node, ast.AnnAssign):
            if node.value is None:
                return noop_node()
            return simple_node(op="assign", lhs=[self._assign_target(node.target)],
                               rhs=self.expr(node.value), aop="=")
        if isinstance(node, ast.AugAssign):
            op = PY_BINOPS.get(type(node.op), "+") + "="
            return simple_node(op="assign", lhs=[self._assign_target(node.target)],
                               rhs=self.expr(node.value), aop=op)
        if isinstance(node, ast.If):
            return self._if(node)
        if isinstance(node, (ast.For, ast.AsyncFor)):
            names = self._target_names(node.target)
            masked = [self.masker.declare(n) for n in names]
            # ensure the declared names map consistently
            for n, m in zip(names, masked):
                self.masker.local_map[n] = m
            return {"k": "for", "fk": "foreach", "bindings": masked,
                    "iter": self.expr(node.iter), "body": self.stmts(node.body),
                    "orelse": self.stmts(node.orelse)}
        if isinstance(node, ast.While):
            return {"k": "while", "cond": self.expr(node.test), "body": self.stmts(node.body),
                    "orelse": self.stmts(node.orelse)}
        if isinstance(node, ast.Try):
            catches = []
            for h in node.handlers:
                param = None
                if h.name:
                    param = self.masker.declare(h.name)
                catches.append({"param": param, "body": self.stmts(h.body),
                                "type": None})
            return {"k": "try", "body": self.stmts(node.body), "catches": catches,
                    "finally": self.stmts(node.finalbody) if node.finalbody else [],
                    "orelse": self.stmts(node.orelse) if node.orelse else []}
        if isinstance(node, ast.With):
            pre = []
            for item in node.items:
                pre.append(simple_node(op="expr", expr=self.expr(item.context_expr)))
            body = self.stmts(node.body)
            if pre:
                return pre + [{"k": "block", "body": body}]
            return {"k": "block", "body": body}
        if isinstance(node, (ast.AsyncWith,)):
            return self.stmt(ast.With(items=node.items, body=node.body, type_comment=None))
        if isinstance(node, ast.Return):
            return {"k": "return", "expr": self.expr(node.value) if node.value is not None else None}
        if isinstance(node, ast.Break):
            return {"k": "break"}
        if isinstance(node, ast.Continue):
            return {"k": "continue"}
        if isinstance(node, ast.Raise):
            exc = self.expr(node.exc) if node.exc is not None else lit_str(self.masker.string("raise"))
            return {"k": "throw", "expr": exc}
        if isinstance(node, ast.Assert):
            return simple_node(op="expr", expr=self.expr(node.test))
        if isinstance(node, ast.Delete):
            return noop_node()
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            names = self._param_names(node.args)
            params = []
            for n in names:
                params.append(n)
            mapped = [self.masker.local(p) for p in params]
            for orig, m in zip(params, mapped):
                self.masker.local_map[orig] = m
            body = self.stmts(node.body)
            return {"k": "funcdef", "name": self.masker.declare(node.name),
                    "params": mapped, "body": body}
        if isinstance(node, ast.ClassDef):
            body = self.stmts(node.body)
            return {"k": "block", "body": body}
        if isinstance(node, ast.Match):
            arms = []
            for case in node.cases:
                guard = self.expr(case.guard) if case.guard is not None else None
                arms.append({"patterns": [lit_null()], "guard": guard,
                             "body": self.stmts(case.body), "default": case.guard is None and not case.pattern.__class__.__name__.startswith("MatchValue")})
                # Note: pattern details are intentionally masked; arm structure is preserved.
            return {"k": "switch", "sk": "match", "disc": self.expr(node.subject),
                    "arms": arms}
        if isinstance(node, ast.Expr):
            return simple_node(op="expr", expr=self.expr(node.value))
        return noop_node()

    def _if(self, node: ast.If) -> dict:
        branches = []
        cur = node
        while True:
            branches.append({"cond": self.expr(cur.test), "body": self.stmts(cur.body),
                             "init": None})
            if len(cur.orelse) == 1 and isinstance(cur.orelse[0], ast.If):
                cur = cur.orelse[0]
                continue
            else:
                else_body = self.stmts(cur.orelse) if cur.orelse else []
                return {"k": "if", "branches": branches, "else": else_body}

    def _assign_target(self, target) -> dict:
        if isinstance(target, ast.Name):
            return var_expr(self.masker.declare(target.id))
        if isinstance(target, ast.Attribute):
            return member_expr(self.expr(target.value), self.masker.field(target.attr))
        if isinstance(target, ast.Subscript):
            return self.expr(target)
        if isinstance(target, (ast.Tuple, ast.List)):
            return list_expr("tuple", [self._assign_target(e) for e in target.elts])
        if isinstance(target, ast.Starred):
            return un_expr("*", self._assign_target(target.value))
        return lit_null()

# ---------------------------------------------------------------------------
# Pratt expression parser for JS/TS, Go and Rust token streams
# ---------------------------------------------------------------------------

BIN_PREC = {
    "or": 4, "??": 4,
    "and": 5,
    "|": 6,
    "^": 7,
    "&": 8,
    "==": 9, "===": 9, "!=": 9, "!==": 9,
    "<": 10, "<=": 10, ">": 10, ">=": 10, "in": 10, "not in": 10,
    "instanceof": 10, "is": 10, "is not": 10, "as": 11,
    "<<": 11, ">>": 11, ">>>": 11,
    "+": 12, "-": 12,
    "*": 13, "/": 13, "%": 13, "//": 13,
    "**": 14,
    "=": 2, "+=": 2, "-=": 2, "*=": 2, "/=": 2, "%=": 2, "**=": 2,
    "&&=": 2, "||=": 2, "??=": 2, "&=": 2, "|=": 2, "^=": 2,
    "<<=": 2, ">>=": 2, ":=": 2,
    "..": 12, "..=": 12,
}
BIN_CANON = {
    "===": "==", "!==": "!=", "and": "&&", "or": "||",
    "instanceof": "in", "is": "is", "is not": "is not",
    "not in": "not in", "**=": "**", "@": "@",
}
RIGHT_ASSOC = {"**", "=", "+=", "-=", "*=", "/=", "%=", "**=", "&&=", "||=", "??=", "&=", "|=", "^=", "<<=", ">>=", ":="}

UNARY_OPS = {
    "!": "!", "not": "!", "-": "-", "+": "+", "~": "~",
    "typeof": "~", "void": "!", "delete": "!",
    "await": "await", "*": "*", "&": "&", "++": "++", "--": "--",
    "<-": "~", "yield": "yield",
}


class ExprParser:
    def __init__(self, tokens: list[tuple[str, str]], lang: str, masker: Masker):
        self.raw = list(tokens)
        self.ts = []
        self.clean_to_raw: list[int] = []
        for raw_idx, tok in enumerate(self.raw):
            if tok[0] != "nl":
                self.ts.append(tok)
                self.clean_to_raw.append(raw_idx)
        self.lang = lang
        self.masker = masker
        self.m = match_pairs(self.ts)
        self.pos = 0

    def raw_between(self, open_clean: int, close_clean: int) -> list[tuple[str, str]]:
        if open_clean >= len(self.clean_to_raw):
            return []
        if close_clean >= len(self.clean_to_raw):
            return self.raw[self.clean_to_raw[open_clean] + 1:]
        return self.raw[self.clean_to_raw[open_clean] + 1:self.clean_to_raw[close_clean]]

    def raw_span(self, start_clean: int, end_clean: int) -> list[tuple[str, str]]:
        if start_clean >= len(self.clean_to_raw) or start_clean >= end_clean:
            return []
        r_start = self.clean_to_raw[start_clean]
        if end_clean >= len(self.clean_to_raw):
            r_end = len(self.raw)
        else:
            r_end = self.clean_to_raw[end_clean]
        return self.raw[r_start:r_end]

    # -- token helpers -----------------------------------------------------
    def at_end(self) -> bool:
        return self.pos >= len(self.ts)

    def peek(self, k: int = 0):
        idx = self.pos + k
        if idx < len(self.ts):
            return self.ts[idx]
        return ("eof", "")

    def text(self, k: int = 0) -> str:
        return self.peek(k)[1]

    def kind(self, k: int = 0) -> str:
        return self.peek(k)[0]

    def consume(self):
        tok = self.peek()
        self.pos += 1
        return tok

    def matching(self, open_idx: int) -> int:
        if open_idx in self.m:
            return self.m[open_idx]
        # fallback scan
        depth = 0
        for j in range(open_idx, len(self.ts)):
            t = self.ts[j][1]
            if t in "([{":
                depth += 1
            elif t in ")]}":
                depth -= 1
                if depth == 0:
                    return j
        return len(self.ts) - 1

    def looks_like_generic(self, i: int) -> int | None:
        """If ts[i] is '<' opening type args followed by '(', return index after '>'."""
        if i >= len(self.ts) or self.ts[i][1] != "<":
            return None
        depth = 0
        j = i
        while j < len(self.ts):
            t = self.ts[j][1]
            if self.ts[j][0] == "op":
                if t == "<":
                    depth += 1
                elif t == ">":
                    depth -= 1
                    if depth == 0:
                        nxt = j + 1
                        if nxt < len(self.ts) and self.ts[nxt][1] in ("(",):
                            return nxt
                        return None
                elif t == ">>":
                    depth -= 2
                    if depth <= 0:
                        nxt = j + 1
                        if nxt < len(self.ts) and self.ts[nxt][1] == "(":
                            return nxt
                        return None
                elif t in (";", "=>", "&&", "||", "==", "!="):
                    return None
            j += 1
        return None

    # -- entry -------------------------------------------------------------
    def parse(self):
        start = self.pos
        e = self.parse_expr(0)
        if self.pos == start:
            self.pos += 1
        return e

    def parse_expr(self, min_prec: int = 0):
        left = self.parse_unary()
        while not self.at_end():
            # ternary / conditional expression
            if self.text() == "?" and self.lang != "rust" and min_prec <= 2:
                self.pos += 1
                a = self.parse_expr(0)
                if self.text() == ":":
                    self.pos += 1
                b = self.parse_expr(0)
                left = {"e": "ifexp", "q": "ternary", "cond": left, "a": a, "b": b}
                continue
            # 'not in' two-token operator
            op = None
            nconsume = 1
            if self.kind() == "id" and self.text() in ("not",) and self.peek(1)[1] == "in":
                op = "not in"
                nconsume = 2
            elif self.kind() == "op" or self.kind() == "id":
                t = self.text()
                if t == "as" and self.lang in ("typescript", "rust"):
                    self.pos += 1
                    self.skip_type_tokens()
                    continue
                if t in BIN_PREC:
                    op = t
            if op is None:
                break
            prec = BIN_PREC[op]
            if prec < min_prec:
                break
            self.pos += nconsume
            right = self.parse_expr(prec if op in RIGHT_ASSOC else prec + 1)
            canon = BIN_CANON.get(op, op)
            left = bin_expr(canon, left, right)
        return left

    def parse_unary(self):
        tok = self.peek()
        if tok[0] == "id" and tok[1] in ("async", "move", "unsafe"):
            # async/move may prefix closures or calls; skip modifier
            nxt = self.peek(1)
            if tok[1] in ("async", "move", "unsafe"):
                if tok[1] == "move" and nxt[1] == "|":
                    self.pos += 1
                    return self.parse_unary()
                if tok[1] in ("async", "unsafe"):
                    self.pos += 1
                    return self.parse_unary()
        if tok[0] == "id" and tok[1] == "new":
            self.pos += 1
            return self.parse_unary()
        if tok[0] == "id" and tok[1] == "typeof" and self.lang in ("javascript", "typescript"):
            self.pos += 1
            return un_expr("~", self.parse_unary())
        if tok[0] == "id" and tok[1] in ("await", "yield", "delete", "void"):
            self.pos += 1
            inner = self.parse_unary()
            if tok[1] == "await":
                return un_expr("await", inner)
            if tok[1] == "yield":
                return un_expr("yield", inner)
            if tok[1] == "delete":
                return un_expr("!", inner)
            return un_expr("!", inner)
        if tok[0] == "op" and tok[1] in ("!", "~", "-", "+", "*", "&", "++", "--", "<-"):
            # Avoid treating '*'/'&' in TS type contexts incorrectly; still valid.
            op = UNARY_OPS.get(tok[1], tok[1])
            self.pos += 1
            inner = self.parse_unary()
            return un_expr(op, inner)
        if tok[0] == "op" and tok[1] == "...":
            self.pos += 1
            return un_expr("spread", self.parse_unary())
        # Rust closure or JS/TS function/arrow forms
        closure = self.try_parse_closure()
        if closure is not None:
            return closure
        left = self.parse_primary()
        return self.parse_postfix(left)

    def try_parse_closure(self):
        start = self.pos
        ts = self.ts
        lang = self.lang
        # JS/TS arrow: ident => ... / (params) => ...
        if start >= len(ts):
            return None
        if lang in ("javascript", "typescript"):
            i = start
            if i < len(ts) and ts[i][0] == "id" and ts[i][1] not in ("if", "while", "for", "return", "switch"):
                if i + 1 < len(ts) and ts[i + 1][1] == "=>":
                    orig = ts[i][1]
                    masked = self.masker.declare(orig)
                    self.masker.local_map[orig] = masked
                    self.pos = i + 2
                    return self.parse_arrow_body([masked])
            if i < len(ts) and ts[i][1] == "(":
                close = self.matching(i)
                if close < len(ts) and close + 1 < len(ts) and ts[close + 1][1] == "=>":
                    names = extract_param_names(ts[i + 1:close], lang)
                    masked = []
                    for orig in names:
                        m = self.masker.declare(orig)
                        self.masker.local_map[orig] = m
                        masked.append(m)
                    self.pos = close + 2
                    return self.parse_arrow_body(masked)
            # function expression
            if ts[i][1] == "function":
                j = i + 1
                if j < len(ts) and ts[j][1] == "*":
                    j += 1
                name = None
                if j < len(ts) and ts[j][0] == "id":
                    name = self.masker.declare(ts[j][1])
                    j += 1
                if j < len(ts) and ts[j][1] == "(":
                    close = self.matching(j)
                    names = extract_param_names(ts[j + 1:close], lang)
                    masked = []
                    for orig in names:
                        m = self.masker.declare(orig)
                        self.masker.local_map[orig] = m
                        masked.append(m)
                    k = close + 1
                    # skip TS return type annotation if present
                    while k < len(ts) and ts[k][1] != "{":
                        k += 1
                    if k < len(ts) and ts[k][1] == "{":
                        bclose = self.matching(k)
                        body = parse_block_token_list(self.raw_between(k, bclose), lang, self.masker)
                        self.pos = bclose + 1
                        return {"e": "lambda", "name": name, "params": masked,
                                "params_n": len(names), "stmts": body, "expr_body": None}
                    self.pos = k
                    return {"e": "lambda", "name": name, "params": masked,
                            "params_n": len(names), "stmts": [], "expr_body": None}
        # Rust closure: move? |params| body
        if lang == "rust":
            i = start
            if i < len(ts) and ts[i][1] == "|":
                # find closing |
                j = i + 1
                depth = 0
                close = None
                while j < len(ts):
                    if ts[j][1] in "([{":
                        depth += 1
                    elif ts[j][1] in ")]}":
                        depth = max(0, depth - 1)
                    elif ts[j][1] == "|" and depth == 0:
                        close = j
                        break
                    j += 1
                if close is not None:
                    names = extract_param_names(ts[i + 1:close], lang)
                    masked = []
                    for orig in names:
                        m = self.masker.declare(orig)
                        self.masker.local_map[orig] = m
                        masked.append(m)
                    self.pos = close + 1
                    return self.parse_arrow_body(masked)
        # Go func literal: func(params) [ret] { ... }
        if lang == "go":
            i = start
            if i < len(ts) and ts[i][0] == "id" and ts[i][1] == "func" and i + 1 < len(ts) and ts[i + 1][1] == "(":
                close = self.matching(i + 1)
                names = extract_param_names(ts[i + 2:close], lang)
                masked = []
                for orig in names:
                    m = self.masker.declare(orig)
                    self.masker.local_map[orig] = m
                    masked.append(m)
                k = close + 1
                while k < len(ts) and ts[k][1] != "{":
                    k += 1
                if k < len(ts) and ts[k][1] == "{":
                    bclose = self.matching(k)
                    body = parse_block_token_list(self.raw_between(k, bclose), lang, self.masker)
                    self.pos = bclose + 1
                    return {"e": "lambda", "params": masked, "params_n": len(names),
                            "stmts": body, "expr_body": None}
        return None

    def parse_arrow_body(self, masked_params: list[str]):
        if not self.at_end() and self.text() == "{":
            open_i = self.pos
            close = self.matching(open_i)
            body = parse_block_token_list(self.raw_between(open_i, close), self.lang, self.masker)
            self.pos = close + 1
            return {"e": "lambda", "params": masked_params,
                    "params_n": len(masked_params), "stmts": body, "expr_body": None}
        # expression body: consumes the remaining token slice
        rest = self.raw_span(self.pos, len(self.ts))
        body_expr = parse_expr_tokens(rest, self.lang, self.masker)
        self.pos = len(self.ts)
        return {"e": "lambda", "params": masked_params,
                "params_n": len(masked_params),
                "stmts": [{"k": "return", "expr": body_expr}],
                "expr_body": body_expr}

    def parse_primary(self):
        if self.at_end():
            return lit_null()
        tok = self.peek()
        k, t = tok
        if k == "num":
            self.pos += 1
            return lit_num(t)
        if k == "str":
            self.pos += 1
            return lit_str(self.masker.string(t))
        if k == "op":
            if t == "(":
                open_i = self.pos
                close = self.matching(open_i)
                inner = self.raw_between(open_i, close)
                self.pos = close + 1
                parts = split_top_level(inner, ",")
                parts = [trim_nl(p) for p in parts if trim_nl(p)]
                if not parts:
                    return lit_null()
                if len(parts) == 1:
                    return parse_expr_tokens(parts[0], self.lang, self.masker)
                return list_expr("tuple", [parse_expr_tokens(p, self.lang, self.masker) for p in parts])
            if t == "[":
                open_i = self.pos
                close = self.matching(open_i)
                inner = self.raw_between(open_i, close)
                self.pos = close + 1
                parts = split_top_level(inner, ",")
                items = []
                for p in parts:
                    p = trim_nl(p)
                    if not p:
                        continue
                    if p[0][1] == "...":
                        sub = ExprParser(p[1:], self.lang, self.masker).parse()
                        items.append(un_expr("spread", sub))
                    else:
                        items.append(parse_expr_tokens(p, self.lang, self.masker))
                return list_expr("list", items)
            if t == "{":
                open_i = self.pos
                close = self.matching(open_i)
                inner = self.raw_between(open_i, close)
                self.pos = close + 1
                return self.parse_object_entries(inner)
            if t == "<":
                if self.lang in ("javascript", "typescript") and (
                        (self.pos + 1 < len(self.ts) and self.ts[self.pos + 1][0] == "id") or
                        (self.pos + 1 < len(self.ts) and self.ts[self.pos + 1][1] == ">")):
                    return self.parse_jsx()
                # Unhandled generic expression: consume token gracefully.
                self.pos += 1
                return lit_null()
            if t == "|":
                # Unexpected pipe outside Rust closure: consume
                self.pos += 1
                return lit_null()
            # Unexpected operator
            self.pos += 1
            return lit_null()
        if k == "id":
            # literals
            if t in ("true", "True"):
                self.pos += 1
                return lit_bool(True)
            if t in ("false", "False"):
                self.pos += 1
                return lit_bool(False)
            if t in ("null", "nil", "None", "none", "undefined", "NaN"):
                self.pos += 1
                return lit_null()
            if t == "Infinity":
                self.pos += 1
                return lit_num("1e9")
            if t == "if" and self.lang == "rust":
                return self.parse_if_expr()
            if t == "match" and self.lang == "rust":
                return self.parse_match_expr()
            if t == "func" and self.lang == "go":
                # func literal handled in try_parse_closure; fallback skip type
                self.pos += 1
                return lit_null()
            if t in ("function", "def", "fn"):
                self.pos += 1
                return lit_null()
            # normal identifier: call / macro / variable
            idx = self.pos
            # generic call foo<T>(...)
            gen_after = None
            if self.lang in ("typescript", "rust", "javascript") and idx + 1 < len(self.ts) and self.ts[idx + 1][1] == "<":
                gen_after = self.looks_like_generic(idx + 1)
            if idx + 1 < len(self.ts) and self.ts[idx + 1][1] == "!" and idx + 2 < len(self.ts) and self.ts[idx + 2][1] in ("(", "[", "{"):
                cal = self.masker.callee(t)
                self.pos += 2
                open_t, close_t = self.ts[self.pos][1], {"(": ")", "[": "]", "{": "}"}[self.ts[self.pos][1]]
                open_i = self.pos
                close = self.matching(open_i)
                inner = self.raw_between(open_i, close)
                self.pos = close + 1
                parts = [trim_nl(p) for p in split_top_level(inner, ",") if trim_nl(p)]
                args = [parse_expr_tokens(p, self.lang, self.masker) for p in parts]
                return call_expr("macro", callee_name=cal, args=args)
            if gen_after is not None:
                cal = self.masker.callee(t)
                self.pos = gen_after
                if not self.at_end() and self.text() == "(":
                    args = self.parse_call_args()
                    return call_expr("func", callee_name=cal, args=args)
                return var_expr(self.masker.local(t))
            if idx + 1 < len(self.ts) and self.ts[idx + 1][1] == "(":
                cal = self.masker.callee(t)
                self.pos += 1
                args = self.parse_call_args()
                return call_expr("func", callee_name=cal, args=args)
            self.pos += 1
            return var_expr(self.masker.local(t))
        # unexpected token kind
        self.pos += 1
        return lit_null()

    def parse_call_args(self) -> list[dict]:
        if self.at_end() or self.text() != "(":
            return []
        open_i = self.pos
        close = self.matching(open_i)
        inner = self.raw_between(open_i, close)
        self.pos = close + 1
        parts = split_top_level(inner, ",")
        args = []
        for p in parts:
            p = trim_nl(p)
            if not p:
                continue
            if p[0][1] == "...":
                args.append(un_expr("spread", parse_expr_tokens(p[1:], self.lang, self.masker)))
            else:
                args.append(parse_expr_tokens(p, self.lang, self.masker))
        return args

    def parse_object_entries(self, inner) -> dict:
        pairs = []
        items = []
        for p in split_top_level(inner, ","):
            p = trim_nl(p)
            if not p:
                continue
            if p[0][1] == "...":
                pairs.append((None, parse_expr_tokens(p[1:], self.lang, self.masker)))
                items.append(pairs[-1][1])
                continue
            # find top-level colon
            colon = None
            depth = 0
            for j, tok in enumerate(p):
                if tok[1] in "([{":
                    depth += 1
                elif tok[1] in ")]}":
                    depth = max(0, depth - 1)
                elif tok[1] == ":" and depth == 0:
                    colon = j
                    break
            if colon is not None:
                key_toks = p[:colon]
                val_toks = p[colon + 1:]
                if len(key_toks) == 1 and key_toks[0][0] == "id":
                    key = lit_str(self.masker.string("key:" + key_toks[0][1]))
                elif len(key_toks) == 1 and key_toks[0][0] == "str":
                    key = lit_str(self.masker.string(key_toks[0][1]))
                else:
                    key = parse_expr_tokens(key_toks, self.lang, self.masker)
                val = parse_expr_tokens(val_toks, self.lang, self.masker)
                pairs.append((key, val))
                items.extend([key, val])
            else:
                if len(p) == 1 and p[0][0] == "id":
                    key = lit_str(self.masker.string("key:" + p[0][1]))
                    val = var_expr(self.masker.local(p[0][1]))
                    pairs.append((key, val))
                    items.extend([key, val])
                else:
                    val = parse_expr_tokens(p, self.lang, self.masker)
                    pairs.append((None, val))
                    items.append(val)
        return list_expr("dict", items, pairs=pairs)

    def parse_jsx(self):
        """Tolerant JSX parser: turns elements into masked calls that keep props/child exprs."""
        if self.at_end() or self.text() != "<":
            if not self.at_end():
                self.pos += 1
            return lit_null()
        self.pos += 1  # <
        if self.at_end():
            return lit_null()
        # Fragment <> ... </>
        tag = None
        if self.kind() == "id":
            tag = self.consume()[1]
        args: list[dict] = []
        # Attributes until > or />
        guard = 0
        while not self.at_end() and guard < 500:
            guard += 1
            t = self.text()
            if t == "/":
                self.pos += 1
                if not self.at_end() and self.text() == ">":
                    self.pos += 1
                return call_expr("func", callee_name=self.masker.callee(tag or "fragment"), args=args)
            if t == ">":
                self.pos += 1
                break
            if self.kind() == "id":
                self.pos += 1  # attribute name (masked away)
                if not self.at_end() and self.text() == "=":
                    self.pos += 1
                    if self.at_end():
                        break
                    if self.text() == "{":
                        open_i = self.pos
                        close = self.matching(open_i)
                        inner = self.raw_between(open_i, close)
                        self.pos = close + 1
                        args.append(parse_expr_tokens(inner, self.lang, self.masker))
                    elif self.kind() == "str":
                        raw = self.consume()[1]
                        args.append(lit_str(self.masker.string(raw)))
                    else:
                        self.pos += 1
                continue
            if t == "{":
                open_i = self.pos
                close = self.matching(open_i)
                inner = self.raw_between(open_i, close)
                self.pos = close + 1
                args.append(parse_expr_tokens(inner, self.lang, self.masker))
                continue
            if t == "<":
                # unexpected nested tag in attributes: skip it via parse_jsx
                args.append(self.parse_jsx())
                continue
            self.pos += 1
        # Children until matching closing tag
        child_guard = 0
        while not self.at_end() and child_guard < 2000:
            child_guard += 1
            t = self.text()
            if t == "<":
                if self.pos + 1 < len(self.ts) and self.ts[self.pos + 1][1] == "/":
                    # closing tag </name>
                    self.pos += 2
                    if not self.at_end() and self.kind() == "id":
                        self.pos += 1
                    while not self.at_end() and self.text() != ">":
                        self.pos += 1
                    if not self.at_end() and self.text() == ">":
                        self.pos += 1
                    break
                args.append(self.parse_jsx())
                continue
            if t == "{":
                open_i = self.pos
                close = self.matching(open_i)
                inner = self.raw_between(open_i, close)
                self.pos = close + 1
                if inner:
                    args.append(parse_expr_tokens(inner, self.lang, self.masker))
                continue
            self.pos += 1
        return call_expr("func", callee_name=self.masker.callee(tag or "fragment"), args=args)

    def parse_if_expr(self):
        self.pos += 1  # if
        # condition tokens until top-level '{'
        start = self.pos
        depth = 0
        j = start
        while j < len(self.ts):
            t = self.ts[j][1]
            if self.ts[j][0] == "op":
                if t in "([":
                    depth += 1
                elif t in ")]":
                    depth = max(0, depth - 1)
                elif t == "{" and depth == 0:
                    break
            j += 1
        cond = parse_expr_tokens(self.raw_span(start, j), self.lang, self.masker)
        a = self.parse_brace_expr_value(j)
        b = lit_null()
        if self.pos < len(self.ts) and self.text() == "else":
            self.pos += 1
            if self.pos < len(self.ts) and self.text() == "if":
                b = self.parse_if_expr()
            elif self.pos < len(self.ts) and self.text() == "{":
                b = self.parse_brace_expr_value(self.pos)
        return {"e": "ifexp", "q": "if", "cond": cond, "a": a, "b": b}

    def parse_brace_expr_value(self, open_i: int):
        if open_i >= len(self.ts) or self.ts[open_i][1] != "{":
            self.pos = open_i
            return lit_null()
        close = self.matching(open_i)
        inner = self.raw_between(open_i, close)
        self.pos = close + 1
        if not clean_tokens(inner):
            return lit_null()
        # Try a single expression consuming all clean tokens.
        probe = ExprParser(inner, self.lang, self.masker)
        e = probe.parse_expr(0)
        if probe.pos >= len(probe.ts):
            return e
        # Otherwise parse statements (Rust block with let/bindings).
        stmts = parse_block_token_list(inner, self.lang, self.masker)
        return {"e": "block", "stmts": stmts}

    def parse_match_expr(self):
        self.pos += 1  # match
        start = self.pos
        depth = 0
        j = start
        while j < len(self.ts):
            t = self.ts[j][1]
            if self.ts[j][0] == "op":
                if t in "([":
                    depth += 1
                elif t in ")]":
                    depth = max(0, depth - 1)
                elif t == "{" and depth == 0:
                    break
            j += 1
        disc = parse_expr_tokens(self.raw_span(start, j), self.lang, self.masker)
        if j >= len(self.ts):
            self.pos = j
            return lit_null()
        close = self.matching(j)
        inner = self.ts[j + 1:close]
        self.pos = close + 1
        arms = parse_match_arms(inner, self.lang, self.masker)
        return {"e": "matched", "disc": disc, "arms": arms}

    def parse_postfix(self, left):
        while not self.at_end():
            t = self.text()
            if t == "{" and self.lang in ("rust", "go"):
                open_i = self.pos
                close = self.matching(open_i)
                inner = self.raw_between(open_i, close)
                self.pos = close + 1
                return self.parse_object_entries(inner)
            if t == "(":
                args = self.parse_call_args()
                if left.get("e") == "callee":
                    left = call_expr("func", callee_name=left["name"], args=args)
                elif left.get("e") == "member":
                    left = call_expr("method", obj=left["obj"], callee_name=left["field"], args=args)
                else:
                    left = call_expr("expr", callee_expr=left, args=args)
                continue
            if t in (".", "?.", "->", "::"):
                sep = t
                self.pos += 1
                if sep == "." and not self.at_end() and self.text() == "(":
                    # Go type assertion x.(T)
                    close = self.matching(self.pos)
                    self.pos = close + 1
                    continue
                if self.at_end():
                    break
                if self.lang == "rust" and self.text() == "await":
                    self.pos += 1
                    left = un_expr("await", left)
                    continue
                name_tok = self.consume()
                name = name_tok[1]
                if name in ("0", "1", "2", "3", "4", "5", "6", "7", "8", "9"):
                    left = member_expr(left, self.masker.field("__tuple__" + name))
                    continue
                # generic method method<T>(args)
                if self.lang in ("typescript", "rust") and not self.at_end() and self.text() == "<":
                    gen_after = self.looks_like_generic(self.pos)
                    if gen_after is not None:
                        self.pos = gen_after
                if not self.at_end() and self.text() == "(":
                    mname = self.masker.method(name)
                    args = self.parse_call_args()
                    left = call_expr("method", obj=left, callee_name=mname, args=args)
                    continue
                # method call with no parens? treat as field
                fname = self.masker.field(name)
                left = member_expr(left, fname)
                continue
            if t == "[":
                open_i = self.pos
                close = self.matching(open_i)
                inner = self.raw_between(open_i, close)
                self.pos = close + 1
                # slice syntax a:b:c
                parts = []
                cur = []
                depth = 0
                has_colon = False
                for tok in clean_tokens(inner):
                    if tok[1] in "([{":
                        depth += 1
                    elif tok[1] in ")]}":
                        depth = max(0, depth - 1)
                    if tok[1] == ":" and depth == 0:
                        has_colon = True
                        parts.append(cur)
                        cur = []
                    else:
                        cur.append(tok)
                if has_colon:
                    parts.append(cur)
                    exprs = [parse_expr_tokens(p, self.lang, self.masker) if p else lit_null() for p in parts]
                    idx = exprs[0] if exprs else lit_null()
                    left = index_expr(left, idx, slice_parts=exprs)
                else:
                    idx = parse_expr_tokens(inner, self.lang, self.masker)
                    left = index_expr(left, idx)
                continue
            if t in ("++", "--"):
                self.pos += 1
                left = un_expr(t, left)
                continue
            if t == "?" and self.lang == "rust":
                self.pos += 1
                left = un_expr("?", left)
                continue
            if t == "!" and self.lang in ("typescript", "javascript"):
                # TS non-null assertion if postfix-ish
                if self.pos + 1 < len(self.ts) and self.ts[self.pos + 1][1] in (".", "[", ")", "]", ",", ";", ":", "?", "=>"):
                    self.pos += 1
                    continue
            if t == "<" and self.lang in ("typescript", "rust"):
                gen_after = self.looks_like_generic(self.pos)
                if gen_after is not None:
                    self.pos = gen_after
                    continue
            break
        return left

    def skip_type_tokens(self):
        # Skip a type expression after `as`/cast until a binary/statement delimiter.
        depth = 0
        while not self.at_end():
            t = self.text()
            k = self.kind()
            if depth == 0 and (t in (")", "]", "}", ",", ";", ":", "?", "=>") or
                               (k == "op" and t in ("+", "-", "*", "/", "%", "==", "!=", "<=", ">=", "&&", "||", "="))):
                break
            if t in ("(", "[", "{"):
                close = self.matching(self.pos)
                self.pos = close + 1
                continue
            if t == "<":
                depth += 1
            elif t == ">" and depth > 0:
                depth -= 1
            self.pos += 1

def parse_expr_tokens(tokens: list[tuple[str, str]], lang: str, masker: Masker) -> dict:
    if not clean_tokens(tokens):
        return lit_null()
    parser = ExprParser(tokens, lang, masker)
    return parser.parse()


def _strip_outer_parens(ts: list[tuple[str, str]]) -> list[tuple[str, str]]:
    def span_bounds(t):
        i = 0
        j = len(t)
        while i < j and t[i][0] == "nl":
            i += 1
        while j > i and t[j - 1][0] == "nl":
            j -= 1
        return i, j

    i, j = span_bounds(ts)
    while j - i >= 2 and ts[i][1] == "(":
        m = match_pairs(ts)
        if m.get(i) == j - 1:
            ts = ts[i + 1:j - 1]
            i, j = span_bounds(ts)
        else:
            break
    return ts


def extract_param_groups(param_tokens: list[tuple[str, str]], lang: str) -> list[list[str]]:
    """Return list of parameter groups (one group per parameter) of original names."""
    ts = clean_tokens(param_tokens)
    if not ts:
        return []
    groups: list[list[str]] = []
    raw_parts = split_top_level(ts, ",")
    modifiers = {"mut", "ref", "const", "let", "readonly", "public", "private",
                 "protected", "final", "var", "in", "out", "this"}
    for part in raw_parts:
        if not part:
            continue
        # Receiver / self parameter detection
        texts = [t[1] for t in part if t[0] != "nl"]
        if not texts:
            continue
        binding_ids = [t[1] for t in part if t[0] == "id" and t[1] not in modifiers]
        if binding_ids and binding_ids[0] in ("self", "cls", "this"):
            if len(groups) == 0:
                continue
        # Destructuring pattern: { a, b } or [a, b]
        if texts[0] in ("{", "["):
            # collect identifiers within the first bracket group before top-level colon
            depth = 0
            names = []
            stop_colon = False
            for tok in part:
                k, t = tok
                if k == "op" and t in "{[":
                    depth += 1
                    continue
                if k == "op" and t in "}]":
                    depth = max(0, depth - 1)
                    continue
                if k == "op" and t == ":" and depth == 0:
                    stop_colon = True
                if stop_colon:
                    continue
                if k == "id" and depth >= 1 and t not in modifiers:
                    if t not in names:
                        names.append(t)
            if names:
                groups.append(names)
            continue
        # Normal parameter: first identifier that is not a modifier.
        name = None
        for k, t in part:
            if k == "id" and t not in modifiers:
                name = t
                break
            if k == "op" and t in ("...",):
                continue
        if name:
            groups.append([name])
    # Deduplicate accidental empty/duplicate groups while keeping positions.
    return groups


def extract_param_names(param_tokens: list[tuple[str, str]], lang: str) -> list[str]:
    return [g[0] for g in extract_param_groups(param_tokens, lang) if g]


def select_function_param_tokens(toks: list[tuple[str, str]], lang: str,
                                 m: dict[int, int], body_open: int) -> list[tuple[str, str]]:
    """Find the function's parameter list tokens before its body brace."""
    before = toks[:body_open]
    n = len(before)
    # Identify top-level parenthesis groups (not nested in (), [], {}, generic <>).
    top_parens = []
    stack_brackets = []
    angle = 0
    last_sig = None
    for i in range(n):
        k, t = before[i]
        if k == "nl":
            continue
        if k == "op":
            if t in "([{":
                if t == "(" and not stack_brackets and angle == 0:
                    top_parens.append(i)
                stack_brackets.append(t)
            elif t in ")]}":
                if stack_brackets:
                    stack_brackets.pop()
            elif t == "<" and last_sig is not None and last_sig[0] == "id":
                angle += 1
            elif t == ">" and angle > 0:
                angle -= 1
        last_sig = (k, t)
    # Language-specific selection
    if lang == "go":
        # func [(receiver)] Name(params) ...
        func_i = next((i for i, (k, t) in enumerate(before) if k == "id" and t == "func"), None)
        if func_i is not None:
            candidates = [p for p in top_parens if p > func_i and m.get(p, n) < body_open]
            # If the first candidate is the receiver immediately after func, skip it.
            if candidates:
                first = candidates[0]
                # receiver if 'func' immediately followed by '(' (ignoring nl)
                nxt = func_i + 1
                while nxt < n and before[nxt][0] == "nl":
                    nxt += 1
                if nxt == first and len(candidates) >= 2:
                    candidates = candidates[1:]
                if candidates:
                    p = candidates[-1]
                    return before[p + 1:m.get(p, n)]
    if lang == "rust":
        fn_i = None
        for i, (k, t) in enumerate(before):
            if k == "id" and t == "fn":
                fn_i = i
                break
        if fn_i is not None:
            # first top-level paren group after fn name/generics
            candidates = [p for p in top_parens if p > fn_i and m.get(p, n) < body_open]
            if candidates:
                p = candidates[0]
                return before[p + 1:m.get(p, n)]
    # JS/TS arrow: find top-level => before body and choose last top-level paren before it
    if lang in ("javascript", "typescript"):
        arrow_i = None
        for i, (k, t) in enumerate(before):
            if k == "op" and t == "=>":
                arrow_i = i
                break
        if arrow_i is not None:
            candidates = [inf for inf in top_parens if inf < arrow_i and m.get(inf, n) < arrow_i]
            if candidates:
                inf = candidates[-1]
                return before[inf + 1:m.get(inf, n)]
            # single identifier arrow x => ...
            # no parens: params before arrow
            # return a synthetic one-token list
            for j in range(arrow_i - 1, -1, -1):
                if before[j][0] == "id":
                    return [before[j]]
                if before[j][0] != "nl":
                    break
        # function/method: last top-level paren group before body
        candidates = [p for p in top_parens if m.get(p, n) < body_open]
        if candidates:
            p = candidates[-1]
            return before[p + 1:m.get(p, n)]
    # Fallback: last top-level paren group
    candidates = [p for p in top_parens if m.get(p, n) < body_open]
    if candidates:
        p = candidates[-1]
        return before[p + 1:m.get(p, n)]
    return []


class BraceParser:
    def __init__(self, toks: list[tuple[str, str]], lang: str, masker: Masker):
        self.toks = toks
        self.lang = lang
        self.masker = masker
        self.m = match_pairs(toks)

    # -- low-level helpers -------------------------------------------------
    def _skip_nl(self, i: int, end: int) -> int:
        while i < end and self.toks[i][0] == "nl":
            i += 1
        return i

    def _skip_seps(self, i: int, end: int) -> int:
        while i < end and (self.toks[i][0] == "nl" or self.toks[i][1] == ";"):
            i += 1
        return i

    def _find_block_open(self, start: int, end: int) -> int | None:
        j = start
        while j < end:
            tok = self.toks[j]
            if tok[0] == "op":
                if tok[1] in ("(", "["):
                    close = self.m.get(j)
                    if close is not None and close < end:
                        j = close + 1
                        continue
                elif tok[1] == "{":
                    return j
            j += 1
        return None

    def _stmt_end(self, start: int, end: int) -> int:
        j = start
        last_sig = None
        while j < end:
            k, t = self.toks[j]
            if k == "op":
                if t in ("(", "[", "{"):
                    close = self.m.get(j)
                    if close is not None and close < end:
                        j = close + 1
                        last_sig = ("op", "}" if t == "{" else t)
                        continue
                if t == ";":
                    return j + 1
            if k == "nl":
                # determine continuation
                nxt = self._skip_nl(j, end)
                if nxt >= end:
                    return j
                nt = self.toks[nxt][1]
                cont = False
                if last_sig is not None:
                    lk, lt = last_sig
                    if lt in ("=", ",", ".", "?.", "+", "-", "*", "/", "%", "&&", "||", "?", "??", ":", "=>", "(", "[", "{", "->", "|"):
                        cont = True
                    elif lt in ("return", "throw", "await", "yield"):
                        cont = False
                if nt in (".", "?.", "+", "-", "*", "/", "%", "&&", "||", "==", "!=", "<=", ">=", "?", "??", ":", "=>", "=", "|", "&"):
                    cont = True
                if nt in ("else", "catch", "finally"):
                    cont = True
                if not cont:
                    return j
                j = nxt
                continue
            last_sig = (k, t)
            j += 1
        return end

    def _parse_header(self, start: int, block_open: int) -> list[tuple[str, str]]:
        return _strip_outer_parens(self.toks[start:block_open])

    def parse_statements(self, start: int, end: int) -> list[dict]:
        out: list[dict] = []
        i = start
        guard = 0
        while i < end:
            i = self._skip_seps(i, end)
            if i >= end:
                break
            guard += 1
            if guard > 20000:
                break
            # Skip attributes/decorators/annotations at statement start
            if self.toks[i][0] == "op" and self.toks[i][1] == "#" and i + 1 < end and self.toks[i + 1][1] == "[":
                close = self.m.get(i + 1)
                if close is not None and close < end:
                    i = close + 1
                    continue
            if self.toks[i][0] == "op" and self.toks[i][1] == "@":
                i = self._stmt_end(i + 1, end)
                continue
            # Go label: label: for ... / switch ... / select ...
            if (self.toks[i][0] == "id" and i + 1 < end and self.toks[i + 1][1] == ":" and
                    i + 2 < end and self.toks[i + 2][0] == "id" and
                    self.toks[i + 2][1] in ("for", "switch", "select")):
                i += 2
                continue
            nodes, ni = self.parse_stmt(i, end)
            if nodes:
                out.extend(nodes)
            if ni <= i:
                ni = i + 1
            i = ni
        return out

    def parse_stmt(self, i: int, end: int) -> tuple[list[dict], int]:
        tok = self.toks[i]
        k, t = tok
        if k == "op" and t == "{":
            close = self.m.get(i, end)
            body = self.parse_statements(i + 1, min(close, end))
            return [{"k": "block", "body": body}], close + 1
        if k == "id":
            if t == "if":
                return self._parse_if(i, end)
            if t == "for":
                return self._parse_for(i, end)
            if t == "while":
                return self._parse_while(i, end)
            if t == "do":
                return self._parse_do(i, end)
            if t == "loop":
                # Rust loop { ... } -> while true loop
                j = self._skip_nl(i + 1, end)
                if j < end and self.toks[j][1] == "{":
                    close = self.m.get(j, end)
                    body = self.parse_statements(j + 1, min(close, end))
                    return [{"k": "while", "cond": lit_bool(True), "body": body, "loop": True}], close + 1
                return self._parse_simple(i, end)
            if t in ("switch", "select"):
                return self._parse_switch(i, end, t)
            if t == "match":
                return self._parse_match_stmt(i, end)
            if t == "try":
                nxt = self._skip_nl(i + 1, end)
                if nxt < end and self.toks[nxt][1] == "{":
                    return self._parse_try(i, end)
                return self._parse_simple(i, end)
            if t == "return":
                sem = self._stmt_end(i + 1, end)
                expr_toks = self.toks[i + 1:sem]
                # strip trailing ; and nl
                expr_toks = [x for x in expr_toks if x[0] != "nl" and x[1] != ";"]
                if not expr_toks:
                    return [{"k": "return", "expr": None}], sem
                return [{"k": "return", "expr": parse_expr_tokens(expr_toks, self.lang, self.masker)}], sem
            if t in ("break", "continue"):
                sem = self._stmt_end(i + 1, end)
                return [{"k": t}], sem
            if t == "throw":
                sem = self._stmt_end(i + 1, end)
                expr_toks = [x for x in self.toks[i + 1:sem] if x[0] != "nl" and x[1] != ";"]
                return [{"k": "throw", "expr": parse_expr_tokens(expr_toks, self.lang, self.masker) if expr_toks else None}], sem
            if t in ("defer", "go") and self.lang == "go":
                sem = self._stmt_end(i + 1, end)
                nodes = self._parse_simple_tokens_range(i + 1, sem)
                return nodes, sem
            if t == "function" or (t == "async" and i + 1 < end and self.toks[i + 1][1] == "function"):
                return self._parse_funcdecl(i, end)
            if t in ("let", "const", "var") and not (t == "const" and self.lang == "rust" and i + 1 < end and self.toks[i + 1][0] == "id" and self.toks[i + 1][1] != "mut"):
                return self._parse_decl(i, end)
            if t == "func" and self.lang == "go":
                nxt = self._skip_nl(i + 1, end)
                # Named function declaration: func name(
                if nxt + 1 < end and self.toks[nxt][0] == "id" and self.toks[nxt + 1][1] == "(":
                    return self._parse_funcdecl(i, end)
                # Function literal expression/call -> simple expression statement
                return self._parse_simple(i, end)
            if t in ("fn",) and self.lang == "rust":
                nxt = self._skip_nl(i + 1, end)
                if nxt < end and self.toks[nxt][0] == "id":
                    return self._parse_funcdecl(i, end)
                return self._parse_simple(i, end)
            if t in ("pub", "unsafe", "async") and self.lang == "rust":
                # Skip modifiers then handle fn/let
                j = i
                while j < end and self.toks[j][0] == "id" and self.toks[j][1] in ("pub", "unsafe", "async", "extern"):
                    j += 1
                if j < end and self.toks[j][1] in ("fn", "let"):
                    nodes, ni = self.parse_stmt(j, end)
                    return nodes, ni
                return self._parse_simple(i, end)
            if t in ("use", "mod", "type", "interface", "class", "enum", "impl", "trait", "struct") and self.lang in ("rust", "typescript", "javascript"):
                if t in ("impl", "class", "interface") and i + 1 < end:
                    # Skip declaration header and optionally parse body block
                    blk = self._find_block_open(i + 1, end)
                    if blk is not None:
                        close = self.m.get(blk, end)
                        body = self.parse_statements(blk + 1, min(close, end))
                        return [{"k": "block", "body": body}], close + 1
                return self._parse_skip_decl(i, end)
        return self._parse_simple(i, end)

    def _parse_simple_tokens_range(self, start: int, end: int) -> list[dict]:
        ts = trim_nl(self.toks[start:end])
        while ts and (ts[-1][1] == ";" or ts[-1][0] == "nl"):
            ts.pop()
        if not ts:
            return []
        nodes = parse_simple_tokens(ts, self.lang, self.masker)
        return nodes

    def _parse_simple(self, i: int, end: int) -> tuple[list[dict], int]:
        sem = self._stmt_end(i, end)
        nodes = self._parse_simple_tokens_range(i, sem)
        if not nodes:
            nodes = [noop_node()]
        return nodes, sem

    def _parse_skip_decl(self, i: int, end: int) -> tuple[list[dict], int]:
        # Skip a type/use/interface declaration to statement or block end.
        j = i
        while j < end:
            if self.toks[j][1] == ";":
                return [], j + 1
            if self.toks[j][1] == "{":
                close = self.m.get(j, end)
                return [], close + 1
            if self.toks[j][0] == "nl":
                return [], j + 1
            j += 1
        return [], end

    def _parse_if(self, i: int, end: int) -> tuple[list[dict], int]:
        branches = []
        j = self._skip_nl(i + 1, end)
        block_open = self._find_block_open(j, end)
        if block_open is None:
            return self._parse_simple(i, end)
        cond_toks = self._parse_header(j, block_open)
        init_node = None
        parts = split_top_level(cond_toks, ";")
        if len(parts) >= 2 and self.lang == "go":
            init_nodes = parse_simple_tokens(parts[0], self.lang, self.masker)
            init_node = init_nodes[0] if init_nodes else None
            cond_toks = [x for p in parts[1:] for x in p]
        if self.lang == "rust" and cond_toks and cond_toks[0][0] == "id" and cond_toks[0][1] == "let":
            # if let pattern = expr { ... }
            eq = None
            depth = 0
            for idx, tok in enumerate(cond_toks):
                if tok[1] in "([{":
                    depth += 1
                elif tok[1] in ")]}":
                    depth = max(0, depth - 1)
                elif tok[1] == "=" and depth == 0:
                    eq = idx
                    break
            if eq is not None:
                cond_toks = cond_toks[eq + 1:]
            else:
                cond_toks = cond_toks[1:]
        # Go if init in cond: split top-level ;
        if self.lang == "go":
            parts = split_top_level(cond_toks, ";")
            if len(parts) >= 2:
                init_nodes = parse_simple_tokens(parts[0], self.lang, self.masker)
                init_node = init_nodes[0] if init_nodes else None
                cond_toks = [x for p in parts[1:] for x in p]
        cond = parse_expr_tokens(cond_toks, self.lang, self.masker)
        close = self.m.get(block_open, end)
        body = self.parse_statements(block_open + 1, min(close, end))
        branches.append({"cond": cond, "body": body, "init": init_node})
        pos = close + 1
        else_body = []
        while True:
            nxt = self._skip_nl(pos, end)
            if nxt < end and self.toks[nxt][0] == "id" and self.toks[nxt][1] == "else":
                nxt2 = self._skip_nl(nxt + 1, end)
                if nxt2 < end and self.toks[nxt2][0] == "id" and self.toks[nxt2][1] == "if":
                    # else if branch
                    j2 = self._skip_nl(nxt2 + 1, end)
                    bo = self._find_block_open(j2, end)
                    if bo is None:
                        pos = nxt2 + 1
                        break
                    ct = self._parse_header(j2, bo)
                    if self.lang == "go":
                        ps = split_top_level(ct, ";")
                        if len(ps) >= 2:
                            ct = [x for p in ps[1:] for x in p]
                    if self.lang == "rust" and ct and ct[0][1] == "let":
                        depth = 0
                        eq = None
                        for idx, tok in enumerate(ct):
                            if tok[1] in "([{":
                                depth += 1
                            elif tok[1] in ")]}":
                                depth = max(0, depth - 1)
                            elif tok[1] == "=" and depth == 0:
                                eq = idx
                                break
                        ct = ct[eq + 1:] if eq is not None else ct[1:]
                    c2 = parse_expr_tokens(ct, self.lang, self.masker)
                    cl2 = self.m.get(bo, end)
                    b2 = self.parse_statements(bo + 1, min(cl2, end))
                    branches.append({"cond": c2, "body": b2, "init": None})
                    pos = cl2 + 1
                    continue
                if nxt2 < end and self.toks[nxt2][1] == "{":
                    cl3 = self.m.get(nxt2, end)
                    else_body = self.parse_statements(nxt2 + 1, min(cl3, end))
                    pos = cl3 + 1
                    break
                # single-statement else
                nodes, p2 = self.parse_stmt(nxt2, end)
                else_body = nodes
                pos = p2
                break
            break
        return [{"k": "if", "branches": branches, "else": else_body}], pos

    def _parse_for(self, i: int, end: int) -> tuple[list[dict], int]:
        j = self._skip_nl(i + 1, end)
        block_open = self._find_block_open(j, end)
        if block_open is None:
            return self._parse_simple(i, end)
        header = self._parse_header(j, block_open)
        close = self.m.get(block_open, end)
        # parse header into cfor/foreach/cond forms
        node = self._build_for_node(header)
        body = self.parse_statements(block_open + 1, min(close, end))
        node["body"] = body
        return [node], close + 1

    def _build_for_node(self, header: list[tuple[str, str]]) -> dict:
        lang = self.lang
        # Top-level semicolon parts (C-style for)
        semi_parts = split_top_level(header, ";")
        if len(semi_parts) >= 2:
            init_nodes = parse_simple_tokens(semi_parts[0], lang, self.masker) if semi_parts[0] else []
            cond = parse_expr_tokens(semi_parts[1], lang, self.masker) if len(semi_parts) > 1 and semi_parts[1] else lit_bool(True)
            step_nodes = parse_simple_tokens(semi_parts[2], lang, self.masker) if len(semi_parts) > 2 and semi_parts[2] else []
            return {"k": "for", "fk": "cfor", "init": init_nodes, "cond": cond, "step": step_nodes}
        # foreach header: find top-level of/in/range keyword
        tokens = trim_nl(header)
        if not tokens:
            return {"k": "for", "fk": "cond", "cond": lit_bool(True)}
        depths = 0
        split_idx = None
        split_word = None
        for idx, tok in enumerate(tokens):
            if tok[0] == "op":
                if tok[1] in "([{":
                    depths += 1
                elif tok[1] in ")]}":
                    depths = max(0, depths - 1)
            if depths == 0 and tok[0] == "id" and tok[1] in ("of", "in", "range"):
                split_idx = idx
                split_word = tok[1]
                break
        if split_idx is not None:
            bind_toks = tokens[:split_idx]
            iter_toks = tokens[split_idx + 1:]
            # Go range binding has ':=' before range
            if split_word == "range":
                # remove trailing := from bind_toks
                while bind_toks and bind_toks[-1][1] in (":=", "="):
                    bind_toks = bind_toks[:-1]
            names = []
            # collect identifiers in binding pattern
            depth = 0
            for tok in bind_toks:
                if tok[0] == "op" and tok[1] in "([{":
                    depth += 1
                elif tok[0] == "op" and tok[1] in ")]}":
                    depth = max(0, depth - 1)
                if tok[0] == "id" and tok[1] not in ("const", "let", "var", "mut", "ref", "in", "of", "range"):
                    if tok[1] not in names:
                        names.append(tok[1])
            masked = []
            for nm in names:
                mname = self.masker.declare(nm)
                self.masker.local_map[nm] = mname
                masked.append(mname)
            iter_e = parse_expr_tokens(iter_toks, lang, self.masker)
            return {"k": "for", "fk": "foreach", "bindings": masked, "iter": iter_e}
        # Go `for cond {}` (condition-only)
        cond = parse_expr_tokens(tokens, lang, self.masker)
        return {"k": "for", "fk": "cond", "cond": cond}

    def _parse_while(self, i: int, end: int) -> tuple[list[dict], int]:
        j = self._skip_nl(i + 1, end)
        block_open = self._find_block_open(j, end)
        if block_open is None:
            return self._parse_simple(i, end)
        cond = parse_expr_tokens(self._parse_header(j, block_open), self.lang, self.masker)
        close = self.m.get(block_open, end)
        body = self.parse_statements(block_open + 1, min(close, end))
        return [{"k": "while", "cond": cond, "body": body}], close + 1

    def _parse_do(self, i: int, end: int) -> tuple[list[dict], int]:
        j = self._skip_nl(i + 1, end)
        if j >= end or self.toks[j][1] != "{":
            return self._parse_simple(i, end)
        close = self.m.get(j, end)
        body = self.parse_statements(j + 1, min(close, end))
        pos = close + 1
        nxt = self._skip_nl(pos, end)
        cond = lit_bool(True)
        if nxt < end and self.toks[nxt][1] == "while":
            bo = self._find_block_open(nxt + 1, end)
            # cond ends at ; or nl or end
            sem = self._stmt_end(nxt + 1, end)
            cond_toks = self.toks[nxt + 1:sem]
            cond = parse_expr_tokens(_strip_outer_parens(cond_toks), self.lang, self.masker)
            pos = sem
        return [{"k": "while", "cond": cond, "body": body, "do": True}], pos

    def _parse_switch(self, i: int, end: int, keyword: str) -> tuple[list[dict], int]:
        j = self._skip_nl(i + 1, end)
        block_open = self._find_block_open(j, end)
        if block_open is None:
            return self._parse_simple(i, end)
        header = self._parse_header(j, block_open)
        parts = split_top_level(header, ";")
        init_node = None
        if len(parts) >= 2 and self.lang == "go":
            ini = parse_simple_tokens(parts[0], self.lang, self.masker)
            init_node = ini[0] if ini else None
            disc_toks = parts[-1] if parts[-1] else []
        else:
            disc_toks = header
        disc = parse_expr_tokens(disc_toks, self.lang, self.masker) if disc_toks else lit_bool(True)
        close = self.m.get(block_open, end)
        arms = self._parse_switch_arms(block_open + 1, min(close, end))
        return [{"k": "switch", "sk": "switch" if keyword != "select" else "select",
                 "disc": disc, "arms": arms, "init": init_node}], close + 1

    def _parse_switch_arms(self, start: int, end: int) -> list[dict]:
        arms = []
        i = self._skip_seps(start, end)
        while i < end:
            i = self._skip_seps(i, end)
            if i >= end:
                break
            tok = self.toks[i]
            if tok[0] == "id" and tok[1] in ("case", "default"):
                kind = tok[1]
                i += 1
                # find label colon at top-level
                depth = 0
                colon = None
                j = i
                while j < end:
                    t = self.toks[j][1]
                    if self.toks[j][0] == "op":
                        if t in ("(", "[", "{"):
                            close = self.m.get(j)
                            if close is not None and close < end:
                                j = close + 1
                                continue
                        if t == ":" and depth == 0:
                            colon = j
                            break
                        if t == ";":
                            break
                    j += 1
                if colon is None:
                    break
                label_toks = self.toks[i:colon]
                i = colon + 1
                # body extends until next top-level case/default or end
                j = i
                while j < end:
                    if self.toks[j][0] == "id" and self.toks[j][1] in ("case", "default"):
                        # ensure at top level of block; we only scan top-level because
                        # we skip matched groups below
                        break
                    if self.toks[j][0] == "op" and self.toks[j][1] in ("(", "[", "{"):
                        close = self.m.get(j)
                        if close is not None and close < end:
                            j = close + 1
                            continue
                    j += 1
                body = self.parse_statements(i, j)
                pats = []
                if kind == "case":
                    for p in split_top_level(clean_tokens(label_toks), ","):
                        if p:
                            pats.append(parse_expr_tokens(p, self.lang, self.masker))
                arms.append({"patterns": pats, "guard": None, "body": body,
                             "default": kind == "default"})
                i = j
            else:
                # unexpected token before case: parse as statement to advance
                i += 1
        return arms

    def _parse_match_stmt(self, i: int, end: int) -> tuple[list[dict], int]:
        j = self._skip_nl(i + 1, end)
        block_open = self._find_block_open(j, end)
        if block_open is None:
            return self._parse_simple(i, end)
        disc_toks = self._parse_header(j, block_open)
        disc = parse_expr_tokens(disc_toks, self.lang, self.masker)
        close = self.m.get(block_open, end)
        inner = self.toks[block_open + 1:min(close, end)]
        arms = parse_match_arms(inner, self.lang, self.masker)
        pos = close + 1
        # consume trailing semicolon if present
        nxt = self._skip_nl(pos, end)
        if nxt < end and self.toks[nxt][1] == ";":
            pos = nxt + 1
        return [{"k": "switch", "sk": "match", "disc": disc, "arms": arms, "init": None}], pos

    def _parse_try(self, i: int, end: int) -> tuple[list[dict], int]:
        j = self._skip_nl(i + 1, end)
        if j >= end or self.toks[j][1] != "{":
            return self._parse_simple(i, end)
        close = self.m.get(j, end)
        body = self.parse_statements(j + 1, min(close, end))
        pos = close + 1
        catches = []
        finally_body = []
        while True:
            nxt = self._skip_nl(pos, end)
            if nxt < end and self.toks[nxt][0] == "id" and self.toks[nxt][1] == "catch":
                j2 = self._skip_nl(nxt + 1, end)
                param = None
                if j2 < end and self.toks[j2][1] == "(":
                    pclose = self.m.get(j2, end)
                    ptoks = clean_tokens(self.toks[j2 + 1:pclose])
                    for tk in ptoks:
                        if tk[0] == "id":
                            param = self.masker.declare(tk[1])
                            break
                    j2 = self._skip_nl(pclose + 1, end)
                if j2 < end and self.toks[j2][1] == "{":
                    cclose = self.m.get(j2, end)
                    cbody = self.parse_statements(j2 + 1, min(cclose, end))
                    catches.append({"param": param, "body": cbody, "type": None})
                    pos = cclose + 1
                    continue
                pos = j2
                break
            if nxt < end and self.toks[nxt][0] == "id" and self.toks[nxt][1] == "finally":
                j2 = self._skip_nl(nxt + 1, end)
                if j2 < end and self.toks[j2][1] == "{":
                    fclose = self.m.get(j2, end)
                    finally_body = self.parse_statements(j2 + 1, min(fclose, end))
                    pos = fclose + 1
                break
            break
        return [{"k": "try", "body": body, "catches": catches,
                 "finally": finally_body, "orelse": []}], pos

    def _parse_funcdecl(self, i: int, end: int) -> tuple[list[dict], int]:
        j = i
        # skip leading async
        if self.toks[j][1] == "async":
            j = self._skip_nl(j + 1, end)
        kw = self.toks[j][1]
        j = self._skip_nl(j + 1, end)
        if kw in ("function",):
            if j < end and self.toks[j][1] == "*":
                j = self._skip_nl(j + 1, end)
            name = None
            if j < end and self.toks[j][0] == "id":
                name = self.masker.declare(self.toks[j][1])
                j = self._skip_nl(j + 1, end)
        elif kw in ("func", "fn"):
            name = None
            if j < end and self.toks[j][0] == "id":
                name = self.masker.declare(self.toks[j][1])
                j = self._skip_nl(j + 1, end)
            # skip Rust generics <...>
            if j < end and self.toks[j][1] == "<":
                depth = 0
                while j < end:
                    if self.toks[j][1] == "<":
                        depth += 1
                    elif self.toks[j][1] == ">":
                        depth -= 1
                        if depth == 0:
                            j += 1
                            break
                    j += 1
                j = self._skip_nl(j, end)
        else:
            return self._parse_simple(i, end)
        params_toks = []
        if j < end and self.toks[j][1] == "(":
            pclose = self.m.get(j, end)
            params_toks = self.toks[j + 1:pclose]
            j = self._skip_nl(pclose + 1, end)
        # skip return type tokens until body {
        blk = self._find_block_open(j, end)
        if blk is None:
            return self._parse_simple(i, end)
        groups = extract_param_groups(params_toks, self.lang)
        masked_params = []
        for g in groups:
            masked = None
            for orig in g:
                m = self.masker.declare(orig)
                self.masker.local_map[orig] = m
                if masked is None:
                    masked = m
            if masked:
                masked_params.append(masked)
        close = self.m.get(blk, end)
        body = self.parse_statements(blk + 1, min(close, end))
        node = {"k": "funcdef", "name": name or self.masker.declare("anon"),
                "params": masked_params, "params_n": len(groups), "body": body}
        return [node], close + 1

    def _parse_decl(self, i: int, end: int) -> tuple[list[dict], int]:
        kw = self.toks[i][1]
        sem = self._stmt_end(i + 1, end)
        body_toks = trim_nl(self.toks[i + 1:sem])
        while body_toks and (body_toks[-1][1] == ";" or body_toks[-1][0] == "nl"):
            body_toks.pop()
        if not body_toks:
            return [noop_node()], sem
        # Handle Rust let mut ...
        if kw == "let" and body_toks and body_toks[0][0] == "id" and body_toks[0][1] == "mut":
            body_toks = body_toks[1:]
        # Go var ( ... ) group: parse inner statements line by line as declarations
        if kw == "var" and body_toks and body_toks[0][1] == "(":
            # consume balanced (...) loosely
            close = len(body_toks) - 1
            inner = body_toks[1:close]
            out = []
            for part in split_top_level(inner, ";"):
                if part:
                    out.extend(parse_decl_tokens(part, self.lang, self.masker, kw))
            return out or [noop_node()], sem
        nodes = parse_decl_tokens(body_toks, self.lang, self.masker, kw)
        return (nodes or [noop_node()]), sem


def parse_block_token_list(tokens: list[tuple[str, str]], lang: str, masker: Masker) -> list[dict]:
    parser = BraceParser(tokens, lang, masker)
    return parser.parse_statements(0, len(tokens))


def parse_decl_tokens(ts: list[tuple[str, str]], lang: str, masker: Masker, kw: str) -> list[dict]:
    """Parse a declaration's token list (without leading let/const/var)."""
    ts = trim_nl(ts)
    if not ts:
        return []
    # Split declarators at top-level commas.  Go/Rust type syntaxes can contain
    # commas in generics but declarations with multiple declarators are rare;
    # split only when a comma is followed by a plausible binding.
    parts = split_top_level(ts, ",")
    # For Go var grouped `x, y int = 1, 2` or JS `let a=1,b=2` keep as multiple.
    bindings = []
    for part in parts:
        if not part:
            continue
        # find top-level '=' (not '==', '=>')
        eq = None
        depth = 0
        for idx, tok in enumerate(part):
            if tok[0] == "op":
                if tok[1] in "([{":
                    depth += 1
                elif tok[1] in ")]}":
                    depth = max(0, depth - 1)
                elif tok[1] == "=" and depth == 0:
                    eq = idx
                    break
                elif tok[1] == ":=" and depth == 0:
                    eq = idx
                    break
        if eq is not None:
            lhs_toks = part[:eq]
            rhs_toks = part[eq + 1:]
        else:
            lhs_toks = part
            rhs_toks = []
        # remove top-level type annotation from lhs: cut at first top-level ':'
        cut = None
        depth = 0
        for idx, tok in enumerate(lhs_toks):
            if tok[0] == "op":
                if tok[1] in "([{":
                    depth += 1
                elif tok[1] in ")]}":
                    depth = max(0, depth - 1)
                elif tok[1] == ":" and depth == 0:
                    cut = idx
                    break
        if cut is not None:
            lhs_toks = lhs_toks[:cut]
        # collect binding names in lhs pattern
        names = []
        depth = 0
        for tok in lhs_toks:
            if tok[0] == "op" and tok[1] in "([{":
                depth += 1
            elif tok[0] == "op" and tok[1] in ")]}":
                depth = max(0, depth - 1)
            if tok[0] == "id" and tok[1] not in ("mut", "ref", "const", "let", "var"):
                if tok[1] not in names:
                    names.append(tok[1])
        masked_names = [masker.declare(nm) for nm in names]
        # if no names (e.g., type-only), skip
        if not masked_names:
            continue
        # if rhs has top-level comma matching multiple names, split into exprs
        rhs_parts = [trim_nl(p) for p in split_top_level(rhs_toks, ",") if trim_nl(p)] if rhs_toks else []
        if len(rhs_parts) > 1:
            init_expr = list_expr("tuple", [parse_expr_tokens(p, lang, masker) for p in rhs_parts])
        elif rhs_parts:
            init_expr = parse_expr_tokens(rhs_parts[0], lang, masker)
        else:
            init_expr = None
        bindings.append({"names": masked_names, "init": init_expr})
    return [simple_node(op="decl", bindings=bindings)] if bindings else []


def parse_match_arms(inner: list[tuple[str, str]], lang: str, masker: Masker) -> list[dict]:
    """Parse Rust match arms from tokens inside the match braces."""
    ts = inner
    m = match_pairs(ts)
    arms = []
    i = 0
    n = len(ts)
    while i < n:
        while i < n and (ts[i][0] == "nl" or ts[i][1] == ","):
            i += 1
        if i >= n:
            break
        # find top-level =>
        j = i
        arrow = None
        while j < n:
            if ts[j][0] == "op" and ts[j][1] in ("(", "[", "{"):
                close = m.get(j)
                if close is not None and close > j:
                    j = close + 1
                    continue
            if ts[j][0] == "op" and ts[j][1] == "=>":
                arrow = j
                break
            j += 1
        if arrow is None:
            break
        pat_toks = clean_tokens(ts[i:arrow])
        # guard split at top-level `if`
        guard = None
        depth = 0
        if_i = None
        for idx, tok in enumerate(pat_toks):
            if tok[0] == "op":
                if tok[1] in "([{":
                    depth += 1
                elif tok[1] in ")]}":
                    depth = max(0, depth - 1)
            if depth == 0 and tok[0] == "id" and tok[1] == "if":
                if_i = idx
                break
        if if_i is not None:
            guard = parse_expr_tokens(pat_toks[if_i + 1:], lang, masker)
            pat_toks = pat_toks[:if_i]
        patterns = []
        default = False
        if len(pat_toks) == 1 and pat_toks[0][1] == "_":
            default = True
        else:
            for part in split_top_level(pat_toks, "|"):
                if not part:
                    continue
                if len(part) == 1 and part[0][1] == "_":
                    default = True
                patterns.append(parse_pattern_expr(part, lang, masker))
        j = arrow + 1
        while j < n and ts[j][0] == "nl":
            j += 1
        if j < n and ts[j][1] == "{":
            close = m.get(j, n - 1)
            body = parse_block_token_list(ts[j + 1:close], lang, masker)
            j = close + 1
            while j < n and ts[j][0] == "nl":
                j += 1
            if j < n and ts[j][1] == ",":
                j += 1
        else:
            # expression arm until top-level comma or end
            k = j
            while k < n:
                if ts[k][0] == "op":
                    if ts[k][1] in ("(", "[", "{"):
                        close = m.get(k)
                        if close is not None and close > k:
                            k = close + 1
                            continue
                    if ts[k][1] == ",":
                        break
                k += 1
            expr = parse_expr_tokens(ts[j:k], lang, masker)
            body = [simple_node(op="expr", expr=expr)]
            j = k + 1 if k < n and ts[k][1] == "," else k
        arms.append({"patterns": patterns, "guard": guard, "body": body,
                     "default": default})
        if j <= i:
            j = i + 1
        i = j
    return arms


def parse_pattern_expr(tokens: list[tuple[str, str]], lang: str, masker: Masker) -> dict:
    """Parse a match pattern into a safe expression-ish IR (masked identifiers)."""
    ts = clean_tokens(tokens)
    if not ts:
        return lit_null()
    # Literal strings/numbers/bools
    if len(ts) == 1:
        k, t = ts[0]
        if k == "str":
            return lit_str(masker.string(t))
        if k == "num":
            return lit_num(t)
        if k == "id":
            if t in ("true", "True"):
                return lit_bool(True)
            if t in ("false", "False"):
                return lit_bool(False)
            if t == "_":
                return lit_null()
            if t in ("None", "null", "nil"):
                return lit_null()
            return var_expr(masker.declare(t))
    # Paths like Some / Foo::Bar -> callee/field chain; tuple/struct patterns -> call
    if ts[0][1] in ("-",) and len(ts) >= 2 and ts[1][0] == "num":
        return un_expr("-", lit_num(ts[1][1]))
    # fallback: parse as ordinary expression, keeping masked identifiers
    return parse_expr_tokens(ts, lang, masker)

# ---------------------------------------------------------------------------
# Simple statement parsing and top-level translation
# ---------------------------------------------------------------------------

ASSIGN_OPS = {"=", "+=", "-=", "*=", "/=", "%=", "**=", "&&=", "||=", "??=",
              "&=", "|=", "^=", "<<=", ">>=", ":="}


def _find_top_assign(ts: list[tuple[str, str]]):
    depth = 0
    for idx, tok in enumerate(ts):
        if tok[0] == "op":
            if tok[1] in "([{":
                depth += 1
            elif tok[1] in ")]}":
                depth = max(0, depth - 1)
            elif tok[1] in ASSIGN_OPS and depth == 0:
                return idx, tok[1]
    return None, None


def parse_simple_tokens(ts: list[tuple[str, str]], lang: str, masker: Masker) -> list[dict]:
    ts = trim_nl(ts)
    while ts and (ts[-1][1] == ";" or ts[-1][0] == "nl"):
        ts.pop()
    if not ts:
        return []
    eq_idx, aop = _find_top_assign(ts)
    if eq_idx is None:
        parts = [trim_nl(p) for p in split_top_level(ts, ",") if trim_nl(p)]
        if len(parts) > 1:
            out = []
            for part in parts:
                out.extend(parse_simple_tokens(part, lang, masker))
            return out
    # Handle trailing/prefix ++/-- as update statements
    if len(ts) >= 2 and ts[0][1] in ("++", "--"):
        inner = parse_expr_tokens(ts[1:], lang, masker)
        return [simple_node(op="expr", expr=un_expr(ts[0][1], inner))]
    if len(ts) >= 2 and ts[-1][1] in ("++", "--"):
        inner = parse_expr_tokens(ts[:-1], lang, masker)
        return [simple_node(op="expr", expr=un_expr(ts[-1][1], inner))]
    if eq_idx is not None:
        lhs_toks = ts[:eq_idx]
        rhs_toks = ts[eq_idx + 1:]
        if not lhs_toks:
            return [simple_node(op="expr", expr=parse_expr_tokens(rhs_toks, lang, masker))]
        lhs_parts = [trim_nl(p) for p in split_top_level(lhs_toks, ",") if trim_nl(p)]
        lhs_exprs = []
        for part in lhs_parts:
            if len(part) == 1 and part[0][0] == "id":
                lhs_exprs.append(var_expr(masker.declare(part[0][1])))
            else:
                lhs_exprs.append(parse_expr_tokens(part, lang, masker))
        rhs_parts = [trim_nl(p) for p in split_top_level(rhs_toks, ",") if trim_nl(p)]
        if not rhs_parts:
            rhs_expr = lit_null()
        elif len(rhs_parts) == 1:
            rhs_expr = parse_expr_tokens(rhs_parts[0], lang, masker)
        else:
            rhs_expr = list_expr("tuple", [parse_expr_tokens(p, lang, masker) for p in rhs_parts])
        canon_op = "=" if aop == ":=" else aop
        if canon_op not in ("=", "+=", "-=", "*=", "/=", "%=", "**=", "&=", "|=", "^=", "<<=", ">>=", "&&=", "||=", "??="):
            canon_op = "="
        return [simple_node(op="assign", lhs=lhs_exprs, rhs=rhs_expr, aop=canon_op)]
    expr = parse_expr_tokens(ts, lang, masker)
    return [simple_node(op="expr", expr=expr)]


def madjust_script_source(source: str, lang: str) -> str:
    return source.replace("\r\n", "\n").replace("\r", "\n")


def parse_source_to_translation(source: str, lang: str, forbidden_tokens: set[str]) -> dict:
    """Parse a real target function source into structural IR + Masker."""
    source = madjust_script_source(source, lang)
    if lang == "python":
        text = textwrap.dedent(source)
        try:
            tree = ast.parse(text)
        except SyntaxError:
            tree = ast.parse(textwrap.dedent(text.replace("\t", "    ")))
        fn_node = None
        for node in ast.walk(tree):
            if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
                fn_node = node
                break
        if fn_node is None:
            # Fallback to module-level statements
            masker = Masker([], forbidden_tokens)
            conv = PyConverter(masker)
            return {"lang": lang, "arity": 0, "stmts": conv.stmts(tree.body), "masker": masker}
        param_names = PyConverter._param_names(fn_node.args)
        masker = Masker(param_names, forbidden_tokens)
        conv = PyConverter(masker)
        stmts = conv.stmts(fn_node.body)
        return {"lang": lang, "arity": masker.param_count, "stmts": stmts, "masker": masker}

    toks = tokenize(source, lang)
    non_nl = [idx for idx, t in enumerate(toks) if t[0] != "nl"]
    if not non_nl:
        masker = Masker([], forbidden_tokens)
        return {"lang": lang, "arity": 0, "stmts": [], "masker": masker}
    last_idx = non_nl[-1]
    # Allow trailing semicolons/commas after a closing body brace (e.g. class methods).
    while last_idx >= 0 and toks[last_idx][0] != "nl" and toks[last_idx][1] in (";", ","):
        prev = None
        for idx in range(last_idx - 1, -1, -1):
            if toks[idx][0] != "nl":
                prev = idx
                break
        if prev is None:
            break
        last_idx = prev
    m = match_pairs(toks)
    body_open = None
    body_close = None
    arrow_i = None
    if toks[last_idx][1] == "}" and last_idx in m:
        body_close = last_idx
        body_open = m[last_idx]
        if body_open > body_close:
            body_open = None
    if body_open is None:
        # Arrow expression body without braces: find last top-level =>
        depth = 0
        for idx, (k, t) in enumerate(toks[:last_idx + 1]):
            if k == "op":
                if t in "([{":
                    depth += 1
                elif t in ")]}":
                    depth = max(0, depth - 1)
                elif t == "=>" and depth == 0:
                    arrow_i = idx
        param_anchor = len(toks)
        param_toks = select_function_param_tokens(toks, lang, m, param_anchor)
        groups = extract_param_groups(param_toks, lang)
        masker = Masker(groups, forbidden_tokens)
        if arrow_i is not None:
            expr_toks = toks[arrow_i + 1:last_idx + 1]
            body = [{"k": "return", "expr": parse_expr_tokens(expr_toks, lang, masker)}]
        else:
            body = parse_block_token_list(toks, lang, masker)
        return {"lang": lang, "arity": masker.param_count, "stmts": body, "masker": masker}
    # Normal brace body
    param_toks = select_function_param_tokens(toks, lang, m, body_open)
    groups = extract_param_groups(param_toks, lang)
    masker = Masker(groups, forbidden_tokens)
    body_toks = toks[body_open + 1:body_close]
    body = parse_block_token_list(body_toks, lang, masker)
    return {"lang": lang, "arity": masker.param_count, "stmts": body, "masker": masker}

# ---------------------------------------------------------------------------
# IR -> target language renderer
# ---------------------------------------------------------------------------

class Renderer:
    def __init__(self, lang: str, masker: Masker):
        self.lang = lang
        self.masker = masker
        self.unit = "    "

    def ind(self, level: int) -> str:
        return self.unit * level

    # -- object/basic helpers ---------------------------------------------
    def _py(self) -> bool:
        return self.lang == "python"

    def _js(self) -> bool:
        return self.lang in ("javascript", "typescript")

    def _go(self) -> bool:
        return self.lang == "go"

    def _rust(self) -> bool:
        return self.lang == "rust"

    def null_lit(self) -> str:
        if self._py():
            return "None"
        if self._js():
            return "null"
        if self._go():
            return "nil"
        return "None"

    def bool_lit(self, v: str) -> str:
        if self._py():
            return "True" if v == "true" else "False"
        return v

    def noop_line(self, level: int) -> str:
        if self._py():
            return self.ind(level) + "pass"
        return self.ind(level) + ";"

    def helper_call(self, key: str, *args: str) -> str:
        return f"{self.masker.helper(key)}({', '.join(args)})"

    # -- source ------------------------------------------------------------
    def render_source(self, trans: dict, qid: str) -> str:
        fn = f"fn_{qid}"
        params = trans["masker"].param_names or [f"p{i}" for i in range(trans.get("arity", 0))]
        if self._py():
            header = f"def {fn}({', '.join(params)}):"
        elif self.lang == "javascript":
            header = f"function {fn}({', '.join(params)}) {{"
        elif self.lang == "typescript":
            ptypes = ", ".join(f"{p}: any" for p in params)
            header = f"function {fn}({ptypes}): any {{"
        elif self._go():
            ptypes = ", ".join(f"{p} any" for p in params)
            header = f"func {fn}({ptypes}) any {{"
        else:
            ptypes = ", ".join(f"{p}: i64" for p in params)
            header = f"fn {fn}({ptypes}) -> i64 {{"
        lines = [header]
        body = self.render_stmts(trans["stmts"], 1)
        if not body:
            body = [self.noop_line(1)]
        lines.extend(body)
        if not self._py():
            lines.append("}")
        out = "\n".join(lines) + "\n"
        if len(out) < 120:
            pad_prefix = "#" if self._py() else "//"
            while len(out) < 120:
                out += pad_prefix + " " + "." * 32 + "\n"
        return out

    # -- statements --------------------------------------------------------
    def render_stmts(self, stmts: list[dict], level: int) -> list[str]:
        lines: list[str] = []
        for st in stmts:
            pre: list[dict] = []
            stmt_lines = self.render_stmt(st, level, pre)
            if pre:
                lines.extend(self.render_stmts(pre, level))
            lines.extend(stmt_lines)
        return lines

    def render_stmt(self, st: dict, level: int, pre: list[dict]) -> list[str]:
        k = st.get("k")
        ind = self.ind(level)
        if k == "noop":
            return [self.noop_line(level)]
        if k == "block":
            inner = self.render_stmts(st.get("body", []), level)
            if self._py():
                return inner or [self.noop_line(level)]
            if not inner:
                return [ind + "{", self.noop_line(level + 1), ind + "}"]
            return [ind + "{"] + inner + [ind + "}"]
        if k == "simple":
            return self.render_simple(st, level, pre)
        if k == "if":
            return self.render_if(st, level, pre)
        if k == "for":
            return self.render_for(st, level, pre)
        if k == "while":
            return self.render_while(st, level, pre)
        if k == "switch":
            return self.render_switch(st, level, pre)
        if k == "try":
            return self.render_try(st, level, pre)
        if k == "return":
            return self.render_return(st, level, pre)
        if k in ("break", "continue"):
            if self._py():
                return [ind + k]
            return [ind + k + ";"]
        if k == "throw":
            return self.render_throw(st, level, pre)
        if k == "funcdef":
            return self.render_funcdef(st, level, pre)
        return [self.noop_line(level)]

    def all_assignable(self, lhs_list: list[dict]) -> bool:
        if not lhs_list:
            return False
        for e in lhs_list:
            if not self.is_assignable(e):
                return False
        return True

    def is_assignable(self, e: dict) -> bool:
        if not isinstance(e, dict):
            return False
        k = e.get("e")
        if k in ("var", "member", "index"):
            return True
        if k == "list" and e.get("kind") in ("list", "tuple"):
            items = e.get("items") or []
            return bool(items) and all(self.is_assignable(x) for x in items)
        if k == "un" and e.get("op") in ("*", "&"):
            return self.is_assignable(e.get("x") or {})
        return False

    def expr_stmt_line(self, s: str, level: int) -> str:
        ind = self.ind(level)
        if self._py():
            return ind + s
        if self._js():
            st = s.lstrip()
            if st.startswith("{") or st.startswith("function") or st.startswith("class"):
                s = "(" + s + ")"
            return ind + s + ";"
        if self._go():
            return ind + f"_ = {s}"
        return ind + s + ";"

    def render_simple(self, st: dict, level: int, pre: list[dict]) -> list[str]:
        ind = self.ind(level)
        op = st.get("op")
        if op == "expr":
            e = st.get("expr") or lit_null()
            if e.get("e") == "un" and e.get("op") in ("++", "--"):
                if not self.is_assignable(e.get("x") or {}):
                    return [self.expr_stmt_line(self.render_expr(e, level, pre), level)]
                inner = self.render_expr(e["x"], level, pre)
                if self._py():
                    sign = "+=" if e["op"] == "++" else "-="
                    return [ind + f"{inner} {sign} 1"]
                if self._js():
                    return [ind + f"{inner}{e['op']};"]
                if self._go():
                    return [ind + f"{inner}{e['op']}"]
                sign = "+=" if e["op"] == "++" else "-="
                return [ind + f"{inner} {sign} 1;"]
            s = self.render_expr(e, level, pre)
            return [self.expr_stmt_line(s, level)]
        if op == "assign":
            lhs = st.get("lhs") or []
            if not self.all_assignable(lhs):
                lhs_s = self._lhs_str(lhs, level, pre)
                rhs_s = self.render_expr(st.get("rhs") or lit_null(), level, pre)
                s = self.helper_call("assign", lhs_s, rhs_s)
                return [self.expr_stmt_line(s, level)]
            return [ind + self.render_assign_inline(st, level, pre, semi=True)]
        if op == "decl":
            return [ind + self.render_decl_inline(st, level, pre, semi=True)]
        return [self.noop_line(level)]

    def _lhs_str(self, lhs_exprs: list[dict], level: int, pre: list[dict]) -> str:
        if self._py():
            return ", ".join(self.render_expr(x, level, pre) for x in lhs_exprs)
        if self._js():
            if len(lhs_exprs) > 1:
                return "[" + ", ".join(self.render_expr(x, level, pre) for x in lhs_exprs) + "]"
            return self.render_expr(lhs_exprs[0], level, pre)
        if self._go():
            return ", ".join(self.render_expr(x, level, pre) for x in lhs_exprs)
        if self._rust():
            if len(lhs_exprs) > 1:
                return "(" + ", ".join(self.render_expr(x, level, pre) for x in lhs_exprs) + ")"
            return self.render_expr(lhs_exprs[0], level, pre)
        return ", ".join(self.render_expr(x, level, pre) for x in lhs_exprs)

    def _norm_assign_op(self, aop: str) -> str:
        if self._py():
            if aop in ("&&=", "||=", "??=", "**="):
                return "="
            return aop
        if self._js():
            return aop
        if self._go():
            if aop in ("&&=", "||=", "??=", "**="):
                return "="
            return aop
        if self._rust():
            if aop in ("&&=", "||=", "??=", "**="):
                return "="
            return aop
        return aop

    def render_assign_inline(self, st: dict, level: int, pre: list[dict], semi: bool = True) -> str:
        lhs = st.get("lhs") or [var_expr("v0")]
        rhs = st.get("rhs") or lit_null()
        aop = self._norm_assign_op(st.get("aop", "="))
        lhs_s = self._lhs_str(lhs, level, pre)
        rhs_s = self.render_expr(rhs, level, pre)
        if self._js() and len(lhs) > 1:
            out = f"({lhs_s} {aop} {rhs_s})"
        else:
            out = f"{lhs_s} {aop} {rhs_s}"
        if self._py() or not semi:
            return out
        return out + ";"

    def render_decl_inline(self, st: dict, level: int, pre: list[dict], semi: bool = True) -> str:
        bindings = st.get("bindings") or []
        if not bindings:
            return "None" if self._py() else (";" if semi else "")
        # Flatten simple multiple declarators into one tuple assignment statement.
        if len(bindings) == 1:
            b = bindings[0]
            names = b.get("names") or ["v0"]
            init = b.get("init")
            if init is None:
                init = lit_null()
            lhs = [var_expr(n) for n in names]
            assign = {"op": "assign", "lhs": lhs, "rhs": init, "aop": "="}
            return self.render_assign_inline(assign, level, pre, semi=semi)
        # Multiple declarators: render as comma-joined assignment expression
        parts = []
        all_lhs = []
        all_rhs = []
        for b in bindings:
            names = b.get("names") or []
            init = b.get("init") or lit_null()
            if len(names) == 1:
                all_lhs.append(var_expr(names[0]))
                all_rhs.append(init)
            else:
                lhs_p = self._lhs_str([var_expr(n) for n in names], level, pre)
                rhs_s = self.render_expr(init, level, pre)
                aop = "="
                if self._js():
                    parts.append(f"({lhs_p} {aop} {rhs_s})")
                else:
                    parts.append(f"{lhs_p} {aop} {rhs_s}")
        if all_lhs:
            lhs_s = self._lhs_str(all_lhs, level, pre)
            rhs_expr = all_rhs[0] if len(all_rhs) == 1 else list_expr("tuple", all_rhs)
            rhs_s = self.render_expr(rhs_expr, level, pre)
            if self._js():
                parts.append(f"({lhs_s} = {rhs_s})")
            else:
                parts.append(f"{lhs_s} = {rhs_s}")
        out = ", ".join(parts) if self._js() else " ".join(p if p.endswith(";") else p + ";" for p in parts)
        if self._py():
            out = "; ".join(parts)
        elif not semi:
            out = "; ".join(p.rstrip(";") for p in parts)
        if self._js() and semi and not out.rstrip().endswith(";"):
            out = out.rstrip() + ";"
        return out

    def render_if(self, st: dict, level: int, pre: list[dict]) -> list[str]:
        ind = self.ind(level)
        branches = st.get("branches") or []
        # branch init statements (Go if init) rendered before the if
        for br in branches:
            if br.get("init"):
                pre.append(br["init"])
        if not branches:
            return [self.noop_line(level)]
        lines: list[str] = []
        rendered_conds = []
        for br in branches:
            cond = self.render_expr(br.get("cond") or lit_bool(True), level, pre)
            rendered_conds.append(cond)
        if self._py():
            for idx, br in enumerate(branches):
                kw = "if" if idx == 0 else "elif"
                lines.append(f"{ind}{kw} {rendered_conds[idx]}:")
                body = self.render_stmts(br.get("body", []), level + 1)
                lines.extend(body or [self.noop_line(level + 1)])
            if st.get("else"):
                lines.append(ind + "else:")
                body = self.render_stmts(st.get("else", []), level + 1)
                lines.extend(body or [self.noop_line(level + 1)])
            return lines
        if self._js():
            lines.append(f"{ind}if ({rendered_conds[0]}) {{")
            body = self.render_stmts(branches[0].get("body", []), level + 1)
            lines.extend(body or [self.noop_line(level + 1)])
            for idx in range(1, len(branches)):
                lines.append(f"{ind}}} else if ({rendered_conds[idx]}) {{")
                body = self.render_stmts(branches[idx].get("body", []), level + 1)
                lines.extend(body or [self.noop_line(level + 1)])
            if st.get("else"):
                lines.append(f"{ind}}} else {{")
                body = self.render_stmts(st.get("else", []), level + 1)
                lines.extend(body or [self.noop_line(level + 1)])
            lines.append(ind + "}")
            return lines
        # Go / Rust
        lines.append(f"{ind}if {rendered_conds[0]} {{")
        body = self.render_stmts(branches[0].get("body", []), level + 1)
        lines.extend(body or [self.noop_line(level + 1)])
        for idx in range(1, len(branches)):
            lines.append(f"{ind}}} else if {rendered_conds[idx]} {{")
            body = self.render_stmts(branches[idx].get("body", []), level + 1)
            lines.extend(body or [self.noop_line(level + 1)])
        if st.get("else"):
            lines.append(f"{ind}}} else {{")
            body = self.render_stmts(st.get("else", []), level + 1)
            lines.extend(body or [self.noop_line(level + 1)])
        lines.append(ind + "}")
        return lines

    def _simple_inline_expr(self, nodes: list[dict], level: int, pre: list[dict], kind: str) -> str:
        """Render a simple stmt list as an inline expression/statement fragment."""
        if not nodes:
            return ""
        out = []
        for node in nodes:
            if node.get("k") == "simple":
                op = node.get("op")
                if op == "expr":
                    e = node.get("expr") or lit_null()
                    if e.get("e") == "un" and e.get("op") in ("++", "--"):
                        if not self.is_assignable(e.get("x") or {}):
                            out.append(self.render_expr(e, level, pre))
                            continue
                        inner = self.render_expr(e["x"], level, pre)
                        if self._py():
                            sign = "+" if e["op"] == "++" else "-"
                            out.append(f"({inner} := {inner} {sign} 1)")
                        elif self._js():
                            out.append(f"{inner}++" if e["op"] == "++" else f"{inner}--")
                        elif self._go():
                            out.append(f"{inner}++" if e["op"] == "++" else f"{inner}--")
                        else:
                            sign = "+=" if e["op"] == "++" else "-="
                            out.append(f"{inner} {sign} 1")
                    else:
                        out.append(self.render_expr(e, level, pre))
                elif op == "assign":
                    lhs = node.get("lhs") or []
                    rhs = node.get("rhs") or lit_null()
                    aop = self._norm_assign_op(node.get("aop", "="))
                    lhs_s = self._lhs_str(lhs, level, pre)
                    rhs_s = self.render_expr(rhs, level, pre)
                    if self._py():
                        if aop == "=" and len(lhs) == 1 and lhs[0].get("e") == "var":
                            out.append(f"({lhs_s} := {rhs_s})")
                        elif lhs[0].get("e") == "var":
                            base = aop[:-1] if aop.endswith("=") else "+"
                            out.append(f"({lhs_s} := {lhs_s} {base} {rhs_s})")
                        else:
                            out.append(rhs_s)
                    else:
                        if kind == "go_for" and aop == "=":
                            out.append(f"{lhs_s} = {rhs_s}")
                        else:
                            out.append(f"{lhs_s} {aop} {rhs_s}")
                elif op == "decl":
                    bindings = node.get("bindings") or []
                    for b in bindings:
                        names = b.get("names") or []
                        init = b.get("init")
                        if init is None:
                            init = lit_null()
                        init_s = self.render_expr(init, level, pre)
                        if not names:
                            continue
                        name = names[0]
                        if len(names) > 1:
                            lhs_s = self._lhs_str([var_expr(n) for n in names], level, pre)
                        else:
                            lhs_s = name
                        if self._py():
                            if len(names) > 1:
                                out.append(f"({lhs_s} := {init_s})")
                            else:
                                out.append(f"({name} := {init_s})")
                        else:
                            out.append(f"{lhs_s} = {init_s}")
            elif node.get("k") in ("noop",):
                continue
        return ", ".join(out) if len(out) > 1 else (out[0] if out else "")

    def render_for(self, st: dict, level: int, pre: list[dict]) -> list[str]:
        ind = self.ind(level)
        fk = st.get("fk")
        body = st.get("body", [])
        lines: list[str] = []
        if fk == "cfor":
            init_nodes = st.get("init") or []
            step_nodes = st.get("step") or []
            cond_s = self.render_expr(st.get("cond") or lit_bool(True), level, pre)
            if self._py():
                tmp = self.masker.temp()
                init_s = self._py_inline_expr(init_nodes, level, pre) or "0"
                step_s = self._py_inline_expr(step_nodes, level, pre) or "0"
                lines.append(f"{ind}for {tmp} in [{init_s}, {cond_s}, {step_s}]:")
                body_lines = self.render_stmts(body, level + 1)
                lines.extend(body_lines or [self.noop_line(level + 1)])
            elif self._js():
                init_s = self._simple_inline_expr(init_nodes, level, pre, "js_for")
                step_s = self._simple_inline_expr(step_nodes, level, pre, "js_for")
                lines.append(f"{ind}for ({init_s}; {cond_s}; {step_s}) {{")
                body_lines = self.render_stmts(body, level + 1)
                lines.extend(body_lines or [self.noop_line(level + 1)])
                lines.append(ind + "}")
            elif self._go():
                init_s = self._simple_inline_expr(init_nodes, level, pre, "go_for")
                step_s = self._simple_inline_expr(step_nodes, level, pre, "go_for")
                lines.append(f"{ind}for {init_s}; {cond_s}; {step_s} {{")
                body_lines = self.render_stmts(body, level + 1)
                lines.extend(body_lines or [self.noop_line(level + 1)])
                lines.append(ind + "}")
            else:
                tmp = self.masker.temp()
                init_s = self._simple_inline_expr(init_nodes, level, pre, "rust_for") or "0"
                step_s = self._simple_inline_expr(step_nodes, level, pre, "rust_for") or "0"
                lines.append(f"{ind}for {tmp} in vec![{init_s}, {cond_s}, {step_s}] {{")
                body_lines = self.render_stmts(body, level + 1)
                lines.extend(body_lines or [self.noop_line(level + 1)])
                lines.append(ind + "}")
        elif fk == "foreach":
            bindings = st.get("bindings") or []
            lv = bindings[0] if bindings else self.masker.temp()
            iter_s = self.render_expr(st.get("iter") or lit_null(), level, pre)
            if self._py():
                lines.append(f"{ind}for {lv} in {iter_s}:")
                body_lines = self.render_stmts(body, level + 1)
                lines.extend(body_lines or [self.noop_line(level + 1)])
            elif self._js():
                lines.append(f"{ind}for (const {lv} of {iter_s}) {{")
                body_lines = self.render_stmts(body, level + 1)
                lines.extend(body_lines or [self.noop_line(level + 1)])
                lines.append(ind + "}")
            elif self._go():
                lines.append(f"{ind}for _, {lv} := range {iter_s} {{")
                body_lines = self.render_stmts(body, level + 1)
                lines.extend(body_lines or [self.noop_line(level + 1)])
                lines.append(ind + "}")
            else:
                lines.append(f"{ind}for {lv} in {iter_s} {{")
                body_lines = self.render_stmts(body, level + 1)
                lines.extend(body_lines or [self.noop_line(level + 1)])
                lines.append(ind + "}")
        else:  # condition-only for
            cond_s = self.render_expr(st.get("cond") or lit_bool(True), level, pre)
            if self._py():
                tmp = self.masker.temp()
                lines.append(f"{ind}for {tmp} in [{cond_s}]:")
                body_lines = self.render_stmts(body, level + 1)
                lines.extend(body_lines or [self.noop_line(level + 1)])
            elif self._js():
                lines.append(f"{ind}for (; {cond_s}; ) {{")
                body_lines = self.render_stmts(body, level + 1)
                lines.extend(body_lines or [self.noop_line(level + 1)])
                lines.append(ind + "}")
            elif self._go():
                lines.append(f"{ind}for {cond_s} {{")
                body_lines = self.render_stmts(body, level + 1)
                lines.extend(body_lines or [self.noop_line(level + 1)])
                lines.append(ind + "}")
            else:
                lines.append(f"{ind}for _ in vec![{cond_s}] {{")
                body_lines = self.render_stmts(body, level + 1)
                lines.extend(body_lines or [self.noop_line(level + 1)])
                lines.append(ind + "}")
        # Python for-else / while-else orelse bodies preserved after loop
        if st.get("orelse"):
            or_lines = self.render_stmts(st.get("orelse", []), level)
            lines.extend(or_lines)
        return lines

    def _py_inline_expr(self, nodes: list[dict], level: int, pre: list[dict]) -> str:
        if not nodes:
            return ""
        parts = []
        for n in nodes:
            if n.get("k") == "simple":
                op = n.get("op")
                if op == "assign":
                    lhs = n.get("lhs") or []
                    rhs = self.render_expr(n.get("rhs") or lit_null(), level, pre)
                    aop = self._norm_assign_op(n.get("aop", "="))
                    if lhs and lhs[0].get("e") == "var":
                        name = lhs[0]["name"]
                        if aop == "=":
                            parts.append(f"({name} := {rhs})")
                        else:
                            base = aop[:-1]
                            parts.append(f"({name} := {name} {base} {rhs})")
                    else:
                        parts.append(rhs)
                elif op == "decl":
                    for b in n.get("bindings") or []:
                        names = b.get("names") or []
                        init = self.render_expr(b.get("init") or lit_null(), level, pre)
                        if names:
                            parts.append(f"({names[0]} := {init})")
                elif op == "expr":
                    e = n.get("expr")
                    if e and e.get("e") == "un" and e.get("op") in ("++", "--"):
                        if not self.is_assignable(e.get("x") or {}):
                            parts.append(self.render_expr(e, level, pre))
                        else:
                            inner = self.render_expr(e["x"], level, pre)
                            sign = "+" if e["op"] == "++" else "-"
                            parts.append(f"({inner} := {inner} {sign} 1)")
                    else:
                        parts.append(self.render_expr(e or lit_null(), level, pre))
        return ", ".join(parts)

    def render_while(self, st: dict, level: int, pre: list[dict]) -> list[str]:
        ind = self.ind(level)
        cond_s = self.render_expr(st.get("cond") or lit_bool(True), level, pre)
        lines = []
        if self._py():
            lines.append(f"{ind}while {cond_s}:")
            body = self.render_stmts(st.get("body", []), level + 1)
            lines.extend(body or [self.noop_line(level + 1)])
        elif self._js():
            lines.append(f"{ind}while ({cond_s}) {{")
            body = self.render_stmts(st.get("body", []), level + 1)
            lines.extend(body or [self.noop_line(level + 1)])
            lines.append(ind + "}")
        elif self._go():
            lines.append(f"{ind}for {cond_s} {{")
            body = self.render_stmts(st.get("body", []), level + 1)
            lines.extend(body or [self.noop_line(level + 1)])
            lines.append(ind + "}")
        else:
            lines.append(f"{ind}while {cond_s} {{")
            body = self.render_stmts(st.get("body", []), level + 1)
            lines.extend(body or [self.noop_line(level + 1)])
            lines.append(ind + "}")
        if st.get("orelse"):
            lines.extend(self.render_stmts(st.get("orelse", []), level))
        return lines

    def _pattern_python(self, e: dict) -> str:
        t = e.get("e")
        if t == "lit" and e.get("t") in ("num", "str", "bool"):
            return self.render_expr(e, 0, [])
        if t == "var":
            return e.get("name")
        if t == "un" and e.get("op") == "-" and e.get("x", {}).get("t") == "num":
            return "-" + e["x"]["v"]
        return self.masker.temp()

    def _pattern_js(self, e: dict) -> str:
        return self.render_expr(e, 0, [])

    def _pattern_go(self, e: dict) -> str:
        return self.render_expr(e, 0, [])

    def _pattern_rust(self, e: dict) -> str:
        if not isinstance(e, dict):
            return "_"
        t = e.get("e")
        if t == "lit":
            if e.get("t") == "null":
                return "_"
            return self.render_expr(e, 0, [])
        if t == "var":
            return e.get("name")
        if t == "un" and e.get("op") == "-" and e.get("x", {}).get("t") == "num":
            return "-" + e["x"]["v"]
        if t == "list" and e.get("kind") in ("list", "tuple"):
            return "[" + ", ".join(self._pattern_rust(i) for i in e.get("items", [])) + "]"
        if t == "call" and e.get("kind") in ("func",) and e.get("name"):
            return f"{e['name']}(" + ", ".join(self._pattern_rust(a) for a in e.get("args", [])) + ")"
        return "_"

    def render_switch(self, st: dict, level: int, pre: list[dict]) -> list[str]:
        ind = self.ind(level)
        disc_s = self.render_expr(st.get("disc") or lit_bool(True), level, pre)
        arms = st.get("arms") or []
        lines: list[str] = []
        if self._py():
            lines.append(f"{ind}match {disc_s}:")
            if not arms:
                lines.append(self.noop_line(level + 1))
                return lines
            for arm in arms:
                patterns = arm.get("patterns") or []
                if arm.get("default") or not patterns:
                    pat = "_"
                else:
                    pat = " | ".join(self._pattern_python(p) for p in patterns)
                guard = arm.get("guard")
                if guard is not None:
                    gs = self.render_expr(guard, level, pre)
                    lines.append(f"{self.ind(level + 1)}case {pat} if {gs}:")
                else:
                    lines.append(f"{self.ind(level + 1)}case {pat}:")
                body = self.render_stmts(arm.get("body", []), level + 2)
                lines.extend(body or [self.noop_line(level + 2)])
            return lines
        if self._js():
            lines.append(f"{ind}switch ({disc_s}) {{")
            for arm in arms:
                patterns = arm.get("patterns") or []
                if arm.get("default") or not patterns:
                    lines.append(f"{self.ind(level + 1)}default:")
                else:
                    for p in patterns:
                        lines.append(f"{self.ind(level + 1)}case {self._pattern_js(p)}:")
                body = self.render_stmts(arm.get("body", []), level + 2)
                lines.extend(body or [self.noop_line(level + 2)])
            lines.append(ind + "}")
            return lines
        if self._go():
            lines.append(f"{ind}switch {disc_s} {{")
            for arm in arms:
                patterns = arm.get("patterns") or []
                if arm.get("default") or not patterns:
                    lines.append(f"{self.ind(level + 1)}default:")
                else:
                    ps = ", ".join(self._pattern_go(p) for p in patterns)
                    lines.append(f"{self.ind(level + 1)}case {ps}:")
                guard = arm.get("guard")
                if guard is not None:
                    gs = self.render_expr(guard, level, pre)
                    lines.append(f"{self.ind(level + 2)}if {gs} {{")
                    body = self.render_stmts(arm.get("body", []), level + 3)
                    lines.extend(body or [self.noop_line(level + 3)])
                    lines.append(self.ind(level + 2) + "}")
                else:
                    body = self.render_stmts(arm.get("body", []), level + 2)
                    lines.extend(body or [self.noop_line(level + 2)])
            lines.append(ind + "}")
            return lines
        # Rust match
        lines.append(f"{ind}match {disc_s} {{")
        for arm in arms:
            patterns = arm.get("patterns") or []
            if arm.get("default") or not patterns:
                pat = "_"
            else:
                pat = " | ".join(self._pattern_rust(p) for p in patterns)
            guard = arm.get("guard")
            if guard is not None:
                gs = self.render_expr(guard, level, pre)
                head = f"{pat} if {gs} => {{"
            else:
                head = f"{pat} => {{"
            lines.append(f"{self.ind(level + 1)}{head}")
            body = self.render_stmts(arm.get("body", []), level + 2)
            lines.extend(body or [self.noop_line(level + 2)])
            lines.append(f"{self.ind(level + 1)}}},")
        lines.append(ind + "}")
        return lines

    def render_try(self, st: dict, level: int, pre: list[dict]) -> list[str]:
        ind = self.ind(level)
        body = st.get("body", [])
        catches = st.get("catches", [])
        finally_body = st.get("finally", [])
        lines: list[str] = []
        if self._py():
            lines.append(ind + "try:")
            b = self.render_stmts(body, level + 1)
            lines.extend(b or [self.noop_line(level + 1)])
            if not catches and not finally_body:
                lines.append(ind + "except Exception:")
                lines.append(self.noop_line(level + 1))
            for c in catches:
                param = c.get("param")
                if param:
                    lines.append(f"{ind}except Exception as {param}:")
                else:
                    lines.append(ind + "except Exception:")
                cb = self.render_stmts(c.get("body", []), level + 1)
                lines.extend(cb or [self.noop_line(level + 1)])
            if finally_body:
                lines.append(ind + "finally:")
                fb = self.render_stmts(finally_body, level + 1)
                lines.extend(fb or [self.noop_line(level + 1)])
            return lines
        if self._js():
            lines.append(ind + "try {")
            b = self.render_stmts(body, level + 1)
            lines.extend(b or [self.noop_line(level + 1)])
            if catches:
                first = catches[0]
                param = first.get("param")
                if param:
                    lines.append(f"{ind}}} catch ({param}) {{")
                else:
                    lines.append(f"{ind}}} catch {{")
                cb = self.render_stmts(first.get("body", []), level + 1)
                lines.extend(cb or [self.noop_line(level + 1)])
                # JS supports a single catch clause; additional language-level
                # handlers (e.g. Python except arms) are represented as nested
                # try/catch statements inside the first catch handler.
                for extra in catches[1:]:
                    inner_ind = self.ind(level + 1)
                    lines.append(inner_ind + "try {")
                    lines.append(self.noop_line(level + 2))
                    ep = extra.get("param")
                    if ep:
                        lines.append(f"{inner_ind}}} catch ({ep}) {{")
                    else:
                        lines.append(f"{inner_ind}}} catch {{")
                    eb = self.render_stmts(extra.get("body", []), level + 2)
                    lines.extend(eb or [self.noop_line(level + 2)])
                    lines.append(inner_ind + "}")
                if finally_body:
                    lines.append(ind + "} finally {")
                    fb = self.render_stmts(finally_body, level + 1)
                    lines.extend(fb or [self.noop_line(level + 1)])
                    lines.append(ind + "}")
                else:
                    lines.append(ind + "}")
            else:
                if finally_body:
                    lines.append(ind + "} finally {")
                    fb = self.render_stmts(finally_body, level + 1)
                    lines.extend(fb or [self.noop_line(level + 1)])
                    lines.append(ind + "}")
                else:
                    lines.append(ind + "}")
            return lines
        if self._go():
            lines.append(ind + "try(func() {")
            b = self.render_stmts(body, level + 1)
            lines.extend(b or [self.noop_line(level + 1)])
            lines.append(ind + "})")
            for c in catches:
                param = c.get("param")
                if param:
                    lines.append(f"{ind}catch(func({param} any) {{")
                else:
                    lines.append(ind + "catch(func() {")
                cb = self.render_stmts(c.get("body", []), level + 1)
                lines.extend(cb or [self.noop_line(level + 1)])
                lines.append(ind + "})")
            if finally_body:
                lines.append(ind + "finally(func() {")
                fb = self.render_stmts(finally_body, level + 1)
                lines.extend(fb or [self.noop_line(level + 1)])
                lines.append(ind + "})")
            return lines
        # Rust fake try/catch/finally calls (parse-only valid identifiers)
        lines.append(ind + "try(|| {")
        b = self.render_stmts(body, level + 1)
        lines.extend(b or [self.noop_line(level + 1)])
        lines.append(ind + "});")
        for c in catches:
            param = c.get("param")
            if param:
                lines.append(f"{ind}catch(|{param}| {{")
            else:
                lines.append(ind + "catch(|| {")
            cb = self.render_stmts(c.get("body", []), level + 1)
            lines.extend(cb or [self.noop_line(level + 1)])
            lines.append(ind + "});")
        if finally_body:
            lines.append(ind + "finally(|| {")
            fb = self.render_stmts(finally_body, level + 1)
            lines.extend(fb or [self.noop_line(level + 1)])
            lines.append(ind + "});")
        return lines

    def render_return(self, st: dict, level: int, pre: list[dict]) -> list[str]:
        ind = self.ind(level)
        e = st.get("expr")
        if e is None:
            return [ind + ("return;" if not self._py() else "return")]
        s = self.render_expr(e, level, pre)
        if self._py():
            return [ind + f"return {s}"]
        return [ind + f"return {s};"]

    def render_throw(self, st: dict, level: int, pre: list[dict]) -> list[str]:
        ind = self.ind(level)
        e = st.get("expr")
        if e is None:
            e = lit_str(self.masker.string("throw"))
        s = self.render_expr(e, level, pre)
        if self._py():
            return [ind + f"raise {s}"]
        if self._js():
            return [ind + f"throw {s};"]
        if self._go():
            return [ind + f"panic({s})"]
        return [ind + f"panic!({s});"]

    def render_funcdef(self, st: dict, level: int, pre: list[dict]) -> list[str]:
        ind = self.ind(level)
        name = st.get("name") or self.masker.declare("anon")
        params = st.get("params") or []
        body = st.get("body") or []
        lines: list[str] = []
        if self._py():
            lines.append(f"{ind}def {name}({', '.join(params)}):")
            b = self.render_stmts(body, level + 1)
            lines.extend(b or [self.noop_line(level + 1)])
            return lines
        if self.lang == "javascript":
            lines.append(f"{ind}function {name}({', '.join(params)}) {{")
            b = self.render_stmts(body, level + 1)
            lines.extend(b or [self.noop_line(level + 1)])
            lines.append(ind + "}")
            return lines
        if self.lang == "typescript":
            ps = ", ".join(f"{p}: any" for p in params)
            lines.append(f"{ind}function {name}({ps}): any {{")
            b = self.render_stmts(body, level + 1)
            lines.extend(b or [self.noop_line(level + 1)])
            lines.append(ind + "}")
            return lines
        if self._go():
            ps = ", ".join(f"{p} any" for p in params)
            lines.append(f"{ind}{name} := func({ps}) any {{")
            b = self.render_stmts(body, level + 1)
            lines.extend(b or [self.noop_line(level + 1)])
            lines.append(ind + "}")
            return lines
        ps = ", ".join(f"{p}: i64" for p in params)
        lines.append(f"{ind}fn {name}({ps}) -> i64 {{")
        b = self.render_stmts(body, level + 1)
        lines.extend(b or [self.noop_line(level + 1)])
        lines.append(ind + "}")
        return lines

    # -- expressions -------------------------------------------------------
    def render_expr(self, e: dict, level: int, pre: list[dict]) -> str:
        if not isinstance(e, dict):
            return self.null_lit()
        kind = e.get("e")
        if kind == "lit":
            t = e.get("t")
            if t == "num":
                return e.get("v", "0")
            if t == "str":
                return '"' + e.get("v", "s0") + '"'
            if t == "bool":
                return self.bool_lit(e.get("v", "false"))
            return self.null_lit()
        if kind == "var":
            return e.get("name", "v0")
        if kind == "bin":
            return self.render_bin(e, level, pre)
        if kind == "un":
            return self.render_un(e, level, pre)
        if kind == "member":
            obj = self.render_expr(e.get("obj") or lit_null(), level, pre)
            return f"({obj}).{e.get('field', 'f0')}"
        if kind == "index":
            obj = self.render_expr(e.get("obj") or lit_null(), level, pre)
            parts = e.get("slice_parts")
            if parts:
                if self._py():
                    return f"({obj})[" + ":".join(self.render_expr(p, level, pre) for p in parts) + "]"
                return self.helper_call("slice", obj, *[self.render_expr(p, level, pre) for p in parts])
            idx = self.render_expr(e.get("idx") or lit_null(), level, pre)
            return f"({obj})[{idx}]"
        if kind == "list":
            return self.render_list(e, level, pre)
        if kind == "call":
            return self.render_call(e, level, pre)
        if kind == "ifexp":
            return self.render_ifexp(e, level, pre)
        if kind == "lambda":
            return self.render_lambda(e, level, pre)
        if kind == "assignexp":
            l = self.render_expr(e.get("l") or var_expr("v0"), level, pre)
            r = self.render_expr(e.get("r") or lit_null(), level, pre)
            return self.render_assign_expr_str(l, e.get("op", "="), r, e.get("l"))
        if kind == "comp":
            return self.render_comp(e, level, pre)
        if kind == "matched":
            temp = self.masker.temp()
            sw = {"k": "switch", "sk": "match", "disc": e.get("disc") or lit_bool(True),
                  "arms": e.get("arms") or [], "init": None}
            pre.append(sw)
            return temp
        if kind == "block":
            # Express a block in an expression position via hoisted statements.
            temp = self.masker.temp()
            stmts = list(e.get("stmts") or [])
            stmts.append(simple_node(op="assign", lhs=[var_expr(temp)], rhs=lit_null(), aop="="))
            pre.extend(stmts)
            return temp
        if kind == "callee":
            return e.get("name", "cal_0")
        return self.null_lit()

    def render_arg(self, e: dict, level: int, pre: list[dict]) -> str:
        if e.get("e") == "un" and e.get("op") == "spread":
            inner = self.render_expr(e.get("x") or lit_null(), level, pre)
            if self._py():
                return f"*{inner}"
            if self._js():
                return f"...{inner}"
            return inner
        return self.render_expr(e, level, pre)

    def render_list(self, e: dict, level: int, pre: list[dict]) -> str:
        kind = e.get("kind", "list")
        items = e.get("items") or []
        pairs = e.get("pairs")
        if kind == "dict":
            if self._py():
                parts = []
                for (k, v) in (pairs or []):
                    vs = self.render_expr(v or lit_null(), level, pre)
                    if k is None:
                        parts.append("**" + vs)
                    else:
                        parts.append(self.render_expr(k, level, pre) + ": " + vs)
                return "{" + ", ".join(parts) + "}"
            if self._js():
                parts = []
                for (k, v) in (pairs or []):
                    vs = self.render_expr(v or lit_null(), level, pre)
                    if k is None:
                        parts.append("..." + vs)
                    else:
                        if k.get("e") == "lit" and k.get("t") == "str":
                            parts.append(self.render_expr(k, level, pre) + ": " + vs)
                        else:
                            parts.append("[" + self.render_expr(k, level, pre) + "]: " + vs)
                return "{" + ", ".join(parts) + "}"
            if self._go():
                parts = []
                for (k, v) in (pairs or []):
                    vs = self.render_expr(v or lit_null(), level, pre)
                    if k is None:
                        parts.append(vs)
                    else:
                        ks = self.render_expr(k, level, pre)
                        parts.append(f"[]any{{{ks}, {vs}}}")
                return "[]any{" + ", ".join(parts) + "}"
            # Rust
            parts = []
            for (k, v) in (pairs or []):
                vs = self.render_expr(v or lit_null(), level, pre)
                if k is None:
                    parts.append(vs)
                else:
                    ks = self.render_expr(k, level, pre)
                    parts.append(f"({ks}, {vs})")
            return "vec![" + ", ".join(parts) + "]"
        rendered = [self.render_arg(it, level, pre) for it in items]
        if kind == "set":
            if self._py():
                if rendered:
                    return "{" + ", ".join(rendered) + "}"
                return "set()"
            if self._js():
                return "new Set([" + ", ".join(rendered) + "])"
            if self._go():
                return "[]any{" + ", ".join(rendered) + "}"
            return "vec![" + ", ".join(rendered) + "]"
        if kind == "tuple":
            if self._py():
                if len(rendered) == 1:
                    return "(" + rendered[0] + ",)"
                return "(" + ", ".join(rendered) + ")"
            if self._js():
                return "[" + ", ".join(rendered) + "]"
            if self._go():
                return "[]any{" + ", ".join(rendered) + "}"
            if len(rendered) == 1:
                return "(" + rendered[0] + ",)"
            return "(" + ", ".join(rendered) + ")"
        # list
        if self._py() or self._js():
            return "[" + ", ".join(rendered) + "]"
        if self._go():
            return "[]any{" + ", ".join(rendered) + "}"
        return "vec![" + ", ".join(rendered) + "]"

    def render_call(self, e: dict, level: int, pre: list[dict]) -> str:
        args = [self.render_arg(a, level, pre) for a in (e.get("args") or [])]
        kind = e.get("kind")
        name = e.get("name") or self.masker.helper("callee")
        if kind == "method":
            obj = self.render_expr(e.get("obj") or lit_null(), level, pre)
            return f"({obj}).{name}({', '.join(args)})"
        if kind == "expr":
            callee = self.render_expr(e.get("callee") or lit_null(), level, pre)
            return f"({callee})({', '.join(args)})"
        if kind == "macro" and self._rust():
            return f"{name}!({', '.join(args)})"
        return f"{name}({', '.join(args)})"

    def render_bin(self, e: dict, level: int, pre: list[dict]) -> str:
        op = e.get("op", "+")
        left = e.get("l") or lit_null()
        right = e.get("r") or lit_null()
        ls = self.render_expr(left, level, pre)
        rs = self.render_expr(right, level, pre)
        # Assignment-like operators in expression position.
        if op in ("=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>=", "&&=", "||=", "??=", "**=", ":="):
            aop = "=" if op == ":=" else op
            return self.render_assign_expr_str(ls, aop, rs, left)
        if op in ("..", "..="):
            if self._py():
                return f"range({ls}, {rs})"
            if self._rust():
                return f"({ls}{op}{rs})"
            return self.helper_call("range", ls, rs)
        if op == "in":
            if self._py():
                return f"({ls} in {rs})"
            return self.helper_call("in", ls, rs)
        if op == "not in":
            if self._py():
                return f"({ls} not in {rs})"
            return f"(!{self.helper_call('in', ls, rs)})"
        if op in ("is", "is not"):
            if self._py():
                return f"({ls} {op} {rs})"
            if op == "is":
                return f"({ls} == {rs})"
            return f"({ls} != {rs})"
        if op == "&&":
            if self._py():
                return f"({ls} and {rs})"
            return f"({ls} && {rs})"
        if op == "||":
            if self._py():
                return f"({ls} or {rs})"
            return f"({ls} || {rs})"
        if op == "??":
            if self._js():
                return f"({ls} ?? {rs})"
            if self._py():
                return f"({ls} or {rs})"
            return f"({ls} || {rs})"
        if op == "//":
            if self._py():
                return f"({ls} // {rs})"
            return self.helper_call("floordiv", ls, rs)
        if op == "**":
            if self._py() or self._js():
                return f"({ls} ** {rs})"
            return self.helper_call("pow", ls, rs)
        if op == "@":
            if self._py():
                return f"({ls} @ {rs})"
            return self.helper_call("matmul", ls, rs)
        if op == ">>>":
            if self._js():
                return f"({ls} >>> {rs})"
            return self.helper_call("urshift", ls, rs)
        if op in ("<", "<=", ">", ">=", "==", "!=", "+", "-", "*", "/", "%", "&", "|", "^", "<<", ">>"):
            return f"({ls} {op} {rs})"
        # Unknown operator: preserve operands via a masked helper call.
        return self.helper_call("binop", ls, rs)

    def render_un(self, e: dict, level: int, pre: list[dict]) -> str:
        op = e.get("op", "-")
        xs = self.render_expr(e.get("x") or lit_null(), level, pre)
        if op == "spread":
            return xs
        if op == "!":
            if self._py():
                return f"(not {xs})"
            return f"(!{xs})"
        if op == "~":
            if self._py() or self._js():
                return f"(~{xs})"
            if self._go():
                return f"(^{xs})"
            return f"(!{xs})"
        if op in ("-", "+"):
            return f"({op}{xs})"
        if op == "await" or op == "yield":
            return self.helper_call(op, xs)
        if op == "*":
            if self._go() or self._rust():
                return f"(*{xs})"
            return xs
        if op == "&":
            if self._go() or self._rust():
                return f"(&{xs})"
            return xs
        if op in ("++", "--"):
            sign = "+" if op == "++" else "-"
            return f"(({xs}) {sign} 1)"
        if op == "?":
            if self._rust():
                return f"({xs}?)"
            return self.helper_call("tryop", xs)
        return xs

    def render_assign_expr_str(self, ls: str, op: str, rs: str, left_expr) -> str:
        if left_expr is not None and not self.is_assignable(left_expr):
            return self.helper_call("assign", ls, rs)
        if self._py():
            if left_expr is not None and left_expr.get("e") == "var":
                if op == "=":
                    return f"({ls} := {rs})"
                base = op[:-1] if op.endswith("=") else op
                return f"({ls} := {ls} {base} {rs})"
            return self.helper_call("assign", ls, rs)
        if self._js():
            if op in ("&&=", "||=", "??="):
                return f"({ls} {op} {rs})"
            return f"({ls} {op} {rs})"
        if self._go():
            return self.helper_call("assign", ls, rs)
        # Rust block expression
        aop = op if op in ("=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>=") else "="
        return f"({{ {ls} {aop} {rs}; {ls} }})"

    def render_ifexp(self, e: dict, level: int, pre: list[dict]) -> str:
        q = e.get("q", "ternary")
        cond = e.get("cond") or lit_bool(True)
        a = e.get("a") or lit_null()
        b = e.get("b") or lit_null()
        if q == "ternary":
            if self._py():
                as_ = self.render_expr(a, level, pre)
                bs = self.render_expr(b, level, pre)
                cs = self.render_expr(cond, level, pre)
                return f"({as_} if {cs} else {bs})"
            if self._js():
                cs = self.render_expr(cond, level, pre)
                as_ = self.render_expr(a, level, pre)
                bs = self.render_expr(b, level, pre)
                return f"({cs} ? {as_} : {bs})"
            if self._go():
                cs = self.render_expr(cond, level, pre)
                as_ = self.render_expr(a, level, pre)
                bs = self.render_expr(b, level, pre)
                return self.helper_call("tern", cs, as_, bs)
            cs = self.render_expr(cond, level, pre)
            as_ = self.render_expr(a, level, pre)
            bs = self.render_expr(b, level, pre)
            return f"(if {cs} {{ {as_} }} else {{ {bs} }})"
        # Structured if-expression.
        if self._rust():
            cs = self.render_expr(cond, level, pre)

            def branch_str(v):
                if v.get("e") == "block":
                    stmts = v.get("stmts") or []
                    blines = self.render_stmts(stmts, level + 1)
                    if not blines:
                        blines = [self.noop_line(level + 1)]
                    return "{\n" + "\n".join(blines) + "\n" + self.ind(level) + "}"
                vs = self.render_expr(v, level, pre)
                return "{ " + vs + " }"

            return f"(if {cs} {branch_str(a)} else {branch_str(b)})"
        temp = self.masker.temp()

        def branch_body(v):
            if v.get("e") == "block":
                stmts = list(v.get("stmts") or [])
                stmts.append(simple_node(op="assign", lhs=[var_expr(temp)], rhs=lit_null(), aop="="))
                return stmts
            return [simple_node(op="assign", lhs=[var_expr(temp)], rhs=v, aop="=")]

        if_node = {"k": "if", "branches": [{"cond": cond, "body": branch_body(a), "init": None}],
                   "else": branch_body(b)}
        pre.append(if_node)
        return temp

    def render_lambda(self, e: dict, level: int, pre: list[dict]) -> str:
        params = e.get("params") or []
        stmts = e.get("stmts") or []
        expr_body = e.get("expr_body")
        if self._py():
            if expr_body is None and len(stmts) == 1 and stmts[0].get("k") == "return":
                expr_body = stmts[0].get("expr")
            if expr_body is not None:
                body_s = self.render_expr(expr_body, level, pre)
                pp = (" " + ", ".join(params)) if params else ""
                return f"(lambda{pp}: {body_s})"
            # Block-bodied lambda: hoist to a nested def statement.
            temp = self.masker.temp()
            pre.append({"k": "funcdef", "name": temp, "params": params, "body": stmts})
            return temp
        if self._js():
            pp = "(" + ", ".join(params) + ")"
            if expr_body is not None:
                inner_pre = []
                body_s = self.render_expr(expr_body, level + 1, inner_pre)
                return f"({pp} => {body_s})"
            blines = self.render_stmts(stmts, level + 1)
            if not blines:
                blines = [self.noop_line(level + 1)]
            return "(" + pp + " => {\n" + "\n".join(blines) + "\n" + self.ind(level) + "})"
        if self._go():
            ps = ", ".join(f"{p} any" for p in params)
            blines = self.render_stmts(stmts, level + 1)
            if not blines:
                blines = [self.noop_line(level + 1)]
            return "func(" + ps + ") any {\n" + "\n".join(blines) + "\n" + self.ind(level) + "}"
        # Rust closure
        if params:
            pp = "|" + ", ".join(params) + "|"
        else:
            pp = "||"
        if expr_body is not None and not stmts:
            body_s = self.render_expr(expr_body, level, [])
            return f"({pp} {body_s})"
        if expr_body is not None and len(stmts) == 1 and stmts[0].get("k") == "return":
            body_s = self.render_expr(stmts[0].get("expr") or lit_null(), level, [])
            return f"({pp} {body_s})"
        blines = self.render_stmts(stmts, level + 1)
        if not blines:
            blines = [self.noop_line(level + 1)]
        return f"({pp} {{\n" + "\n".join(blines) + "\n" + self.ind(level) + "})"

    def render_comp(self, e: dict, level: int, pre: list[dict]) -> str:
        kind = e.get("kind", "list")
        clauses = e.get("clauses") or []
        if kind == "dict":
            elt_key = e.get("key") or lit_null()
            elt_val = e.get("value") or lit_null()
        else:
            elt_key = None
            elt_val = None
        if self._py():
            if kind == "dict":
                base = f"{self.render_expr(elt_key, level, pre)}: {self.render_expr(elt_val, level, pre)}"
            else:
                base = self.render_expr(e.get("elt") or lit_null(), level, pre)
            body = base
            for c in clauses:
                names = c.get("names") or []
                lv = ", ".join(names) if names else self.masker.temp()
                body += f" for {lv} in {self.render_expr(c.get('iter') or lit_null(), level, pre)}"
                for cond in c.get("ifs") or []:
                    body += f" if {self.render_expr(cond, level, pre)}"
            if kind == "dict":
                return "{" + body + "}"
            if kind == "set":
                return "{" + body + "}"
            return "[" + body + "]"
        outarr = self.masker.temp()

        def emit_body(depth: int, inner: list[str], lang_kind: str) -> list[str]:
            return inner

        # Build nested control statements from inside out.
        if kind == "dict":
            payload = self._comp_push_dict(elt_key, elt_val, outarr, level, pre)
        else:
            item_s = self.render_arg(e.get("elt") or lit_null(), level, pre)
            if self._js():
                payload = f"{outarr}.push({item_s});"
            elif self._go():
                payload = f"{outarr} = append({outarr}, {item_s})"
            else:
                payload = f"{outarr}.push({item_s});"
        if self._js():
            wrapper_start = "(() => {\n"
            init = f"const {outarr} = [];"
            init_indent = 1
            end = "return " + outarr + ";\n})()"
        elif self._go():
            wrapper_start = "func() []any {\n"
            init = f"{outarr} := []any{{}}"
            init_indent = 1
            end = "return " + outarr + "\n}()"
        else:
            wrapper_start = "{\n"
            init = f"let mut {outarr} = Vec::new();"
            init_indent = 1
            end = "\n" + outarr + "\n}"
        # Generate nested blocks using indentation from 1.
        def build_lines(idx: int, depth: int) -> list[str]:
            ind = self.ind(depth + 1)
            if idx >= len(clauses):
                return [ind + payload]
            c = clauses[idx]
            names = c.get("names") or []
            lv = names[0] if names else self.masker.temp()
            iter_s = self.render_expr(c.get("iter") or lit_null(), level, pre)
            lines = []
            if self._js():
                lines.append(f"{self.ind(depth + 1)}for (const {lv} of {iter_s}) {{")
            elif self._go():
                lines.append(f"{self.ind(depth + 1)}for _, {lv} := range {iter_s} {{")
            else:
                lines.append(f"{self.ind(depth + 1)}for {lv} in {iter_s} {{")
            inner = build_lines(idx + 1, depth + 1)
            # Wrap nested ifs around inner
            for cond in reversed(c.get("ifs") or []):
                ifs = self.render_expr(cond, level, pre)
                cond_txt = f"({ifs})" if self._js() else ifs
                inner = [f"{self.ind(depth + 2)}if {cond_txt} {{"] + inner + [f"{self.ind(depth + 2)}}}"]
            lines.extend(inner)
            lines.append(self.ind(depth + 1) + "}")
            return lines
        body_lines = build_lines(0, init_indent - 1)
        parts = [wrapper_start, self.ind(init_indent) + init] + body_lines
        if self._go() or self._js():
            parts.append(self.ind(init_indent) + end.split("\n")[0])
            if "\n" in end:
                parts.extend(end.split("\n")[1:])
        else:
            parts.append(self.ind(init_indent) + outarr)
            parts.append("}")
        return "\n".join(parts)

    def _comp_push_dict(self, key_e, val_e, outarr, level, pre) -> str:
        ks = self.render_expr(key_e or lit_null(), level, pre)
        vs = self.render_expr(val_e or lit_null(), level, pre)
        if self._js():
            return f"{outarr}.push([{ks}, {vs}]);"
        if self._go():
            return f"{outarr} = append({outarr}, []any{{{ks}, {vs}}})"
        return f"{outarr}.push(({ks}, {vs}));"


# ---------------------------------------------------------------------------
# Public translation API and structural profile helpers
# ---------------------------------------------------------------------------

def translate_source(source: str, target_lang: str, draft_lang: str,
                     qid: str, forbidden_tokens: set[str]) -> dict:
    """Parse target source and render a structurally faithful masked draft."""
    trans = parse_source_to_translation(source, target_lang, forbidden_tokens)
    renderer = Renderer(draft_lang, trans["masker"])
    draft = renderer.render_source(trans, qid)
    return {
        "draft_source": draft,
        "arity": trans["arity"],
        "ir": trans,
        "masker": trans["masker"],
    }


def profile_ir(stmts: list[dict], expr: dict | None = None) -> dict:
    """Compute a structural control-flow profile over IR (for tests/stats)."""
    counts = {
        "if": 0, "else": 0, "for": 0, "while": 0, "switch": 0, "match": 0,
        "try": 0, "catch": 0, "finally": 0, "return": 0, "break": 0,
        "continue": 0, "throw": 0, "call": 0, "member": 0, "index": 0,
        "bin": 0, "un": 0, "list": 0, "num": 0, "str": 0,
    }
    ops = {}

    def visit_expr(e):
        if not isinstance(e, dict):
            return
        k = e.get("e")
        if k == "bin":
            counts["bin"] += 1
            op = e.get("op", "")
            if op in ("+", "-", "*", "/", "%", "==", "!=", "<", "<=", ">", ">=", "&&", "||", "!"):
                ops[op] = ops.get(op, 0) + 1
            visit_expr(e.get("l"))
            visit_expr(e.get("r"))
        elif k == "un":
            counts["un"] += 1
            if e.get("op") in ("!",):
                ops["!"] = ops.get("!", 0) + 1
            visit_expr(e.get("x"))
        elif k == "call":
            counts["call"] += 1
            visit_expr(e.get("obj"))
            visit_expr(e.get("callee"))
            for a in e.get("args") or []:
                visit_expr(a)
        elif k == "member":
            counts["member"] += 1
            visit_expr(e.get("obj"))
        elif k == "index":
            counts["index"] += 1
            visit_expr(e.get("obj"))
            visit_expr(e.get("idx"))
            for p in e.get("slice_parts") or []:
                visit_expr(p)
        elif k == "list":
            counts["list"] += 1
            for it in e.get("items") or []:
                visit_expr(it)
        elif k == "lit":
            if e.get("t") == "num":
                counts["num"] += 1
            elif e.get("t") == "str":
                counts["str"] += 1
        elif k == "ifexp":
            counts["if"] += 1
            visit_expr(e.get("cond"))
            visit_expr(e.get("a"))
            visit_expr(e.get("b"))
        elif k == "lambda":
            for s in e.get("stmts") or []:
                visit_stmt(s)
        elif k == "comp":
            visit_expr(e.get("elt"))
            visit_expr(e.get("key"))
            visit_expr(e.get("value"))
            for c in e.get("clauses") or []:
                counts["for"] += 1
                visit_expr(c.get("iter"))
                for cond in c.get("ifs") or []:
                    counts["if"] += 1
                    visit_expr(cond)
        elif k == "matched":
            counts["match"] += 1
            visit_expr(e.get("disc"))
            for arm in e.get("arms") or []:
                visit_expr(arm.get("guard"))
                for s in arm.get("body") or []:
                    visit_stmt(s)
        elif k == "block":
            for s in e.get("stmts") or []:
                visit_stmt(s)
        elif k == "assignexp":
            visit_expr(e.get("l"))
            visit_expr(e.get("r"))

    def visit_stmt(st):
        if not isinstance(st, dict):
            return
        k = st.get("k")
        if k == "if":
            for br in st.get("branches") or []:
                counts["if"] += 1
                visit_expr(br.get("cond"))
                if br.get("init"):
                    visit_stmt(br["init"])
                for s in br.get("body") or []:
                    visit_stmt(s)
            if st.get("else"):
                counts["else"] += 1
                for s in st.get("else") or []:
                    visit_stmt(s)
        elif k == "for":
            counts["for"] += 1
            visit_expr(st.get("cond"))
            visit_expr(st.get("iter"))
            for n in st.get("init") or []:
                visit_stmt(n)
            for n in st.get("step") or []:
                visit_stmt(n)
            for s in st.get("body") or []:
                visit_stmt(s)
            for s in st.get("orelse") or []:
                visit_stmt(s)
        elif k == "while":
            counts["while"] += 1
            visit_expr(st.get("cond"))
            for s in st.get("body") or []:
                visit_stmt(s)
            for s in st.get("orelse") or []:
                visit_stmt(s)
        elif k == "switch":
            counts["switch"] += 1
            if st.get("sk") == "match":
                counts["match"] += 1
            visit_expr(st.get("disc"))
            for arm in st.get("arms") or []:
                visit_expr(arm.get("guard"))
                for p in arm.get("patterns") or []:
                    visit_expr(p)
                for s in arm.get("body") or []:
                    visit_stmt(s)
        elif k == "try":
            counts["try"] += 1
            for s in st.get("body") or []:
                visit_stmt(s)
            for c in st.get("catches") or []:
                counts["catch"] += 1
                for s in c.get("body") or []:
                    visit_stmt(s)
            if st.get("finally"):
                counts["finally"] += 1
                for s in st.get("finally") or []:
                    visit_stmt(s)
        elif k == "return":
            counts["return"] += 1
            visit_expr(st.get("expr"))
        elif k in ("break", "continue"):
            counts[k] += 1
        elif k == "throw":
            counts["throw"] += 1
            visit_expr(st.get("expr"))
        elif k == "simple":
            op = st.get("op")
            if op == "expr":
                visit_expr(st.get("expr"))
            elif op == "assign":
                for l in st.get("lhs") or []:
                    visit_expr(l)
                visit_expr(st.get("rhs"))
            elif op == "decl":
                for b in st.get("bindings") or []:
                    visit_expr(b.get("init"))
        elif k == "funcdef":
            for s in st.get("body") or []:
                visit_stmt(s)
        elif k == "block":
            for s in st.get("body") or []:
                visit_stmt(s)

    for s in stmts:
        visit_stmt(s)
    if expr is not None:
        visit_expr(expr)
    return {"counts": counts, "ops": ops}


def target_source_from_repo(repos_dir: str | Path, repo: str, path: str,
                            span_lines: list[int]) -> str:
    """Read the target function's actual source from the pinned repo (read-only)."""
    root = Path(repos_dir) / repo / path
    lines = root.read_text(encoding="utf-8").splitlines()
    start, end = span_lines
    return "\n".join(lines[start - 1:end])


def contract_from_source(source: str, lang: str, symbol: str = "", qid: str = "") -> dict:
    """Compatibility helper: returns the structural contract extracted from source."""
    trans = parse_source_to_translation(source, lang, set())
    prof = profile_ir(trans["stmts"])
    c = dict(prof["counts"])
    c.update({
        "qid": qid, "symbol": symbol, "arity": trans["arity"],
        "shape": "ast_structural", "ops": prof["ops"],
    })
    return c


def render_draft(contract: dict, lang: str, forbidden_tokens: set[str]) -> str:
    """Compatibility shim retained for callers that only need a valid masked draft.

    New corpus builds use translate_source(); this shim renders the stored IR when
    present or emits a minimal masked function stub matching the contract arity.
    """
    if "draft_source" in contract:
        return contract["draft_source"]
    masker = Masker([], forbidden_tokens)
    src = {
        "arity": int(contract.get("arity", 0)),
        "masker": masker,
        "stmts": [{"k": "return", "expr": lit_num(str(contract.get("seed", 0) % 7))}],
    }
    return Renderer(lang, masker).render_source(src, contract.get("qid", "q000"))
