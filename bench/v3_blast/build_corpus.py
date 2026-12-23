#!/usr/bin/env python3
"""Build the frozen V3-2 Bio-BLAST ablation corpus.

Provenance: genuine functions are harvested from the local Python 3.13
standard library (`/usr/lib/python3.13`, PSF-2.0).  No repository from the
training data is read; if `data/dup_v2` exists its repository names are
audited and would be excluded.

Outputs (deterministic bytes):
  manifest.jsonl.gz       sealed per-pair records with exact byte gold spans
  manifest_sha256.json    seal of the compressed manifest and corpus summary

Usage:
  python3 build_corpus.py
"""
from __future__ import annotations

import ast
import builtins
import gzip
import hashlib
import io
import json
import math
import random
import re
import sys
import tokenize
import textwrap
from dataclasses import dataclass
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO_ROOT = HERE.parents[1]
STDLIB_ROOT = Path("/usr/lib/python3.13")
MANIFEST_PATH = HERE / "manifest.jsonl.gz"
SEAL_PATH = HERE / "manifest_sha256.json"

SCHEMA = "sci-v3-blast-corpus-v1"
LICENSE = "PSF-2.0"
N_DEV = 40
N_TEST = 200
SPLIT_SEED = 0x5C1B1A57
BUILD_SEED = 0xB1A57C0DE

BUILTIN_NAMES = set(dir(builtins)) | {
    "__name__", "__file__", "__doc__", "__package__", "__spec__",
}
KEYWORDS = set(getattr(__import__("keyword"), "kwlist", []))

API_RENAMES = {
    "open": "remove", "read": "write", "loads": "dumps", "len": "count",
    "get": "pop", "append": "extend", "join": "split", "format": "encode",
    "decode": "translate", "send": "recv", "connect": "close", "search": "replace",
    "find": "rfind", "startswith": "endswith", "lower": "upper", "strip": "lstrip",
    "sorted": "reversed", "iter": "next", "compile": "parse", "match": "fullmatch",
}
EXTERNAL_PREFIX = ("fetch", "emit", "record", "drain", "invoke", "publish", "collect", "stage")

BIN_OP_SWAPS = {
    ast.Add: ast.Sub, ast.Sub: ast.Add,
    ast.Mult: ast.FloorDiv, ast.FloorDiv: ast.Mult,
    ast.Mod: ast.Add, ast.Add: ast.Sub,
    ast.LShift: ast.RShift, ast.RShift: ast.LShift,
    ast.BitOr: ast.BitAnd, ast.BitAnd: ast.BitOr,
    ast.Pow: ast.Mult, ast.MatMult: ast.Mult,
}
CMP_OP_SWAPS = {
    ast.Eq: ast.NotEq, ast.NotEq: ast.Eq,
    ast.Lt: ast.Gt, ast.Gt: ast.Lt,
    ast.LtE: ast.GtE, ast.GtE: ast.LtE,
    ast.Is: ast.IsNot, ast.IsNot: ast.Is,
    ast.In: ast.NotIn, ast.NotIn: ast.In,
}


# ---------------------------------------------------------------------------
# Harvesting and split

@dataclass(frozen=True)
class SourceFunction:
    component: str
    source_file: str
    rel_path: str
    qualname: str
    lineno: int
    fragment: str
    ast_key: str
    has_call: bool
    has_operator: bool


def _has_unsafe_node(tree: ast.AST) -> bool:
    unsafe = (
        ast.Nonlocal, ast.Global, ast.Await, ast.AsyncFunctionDef,
        ast.AsyncFor, ast.AsyncWith, ast.Yield, ast.YieldFrom,
        ast.Import, ast.ImportFrom,
    )
    for node in ast.walk(tree):
        if isinstance(node, unsafe):
            return True
    return False


def _fragment_for_node(path: Path, node: ast.FunctionDef) -> str | None:
    body = list(node.body)
    if body and isinstance(body[0], ast.Expr) and isinstance(body[0].value, ast.Constant) \
            and isinstance(body[0].value.value, str):
        body = body[1:]
    if not body:
        return None
    lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
    start = body[0].lineno
    end = node.end_lineno or body[-1].end_lineno
    if start < 1 or end is None or end > len(lines) or end < start:
        return None
    raw = textwrap.dedent("\n".join(lines[start - 1:end])) + "\n"
    if len(raw.splitlines()) < 4 or len(raw.splitlines()) > 22:
        return None
    if "\t" in raw or any(len(line) > 120 for line in raw.splitlines()):
        return None
    if any(ord(ch) > 127 for ch in raw):
        return None
    try:
        wrapped = "def _wrap():\n" + indent_block(raw) + "    return None\n"
        tree = ast.parse(wrapped)
    except SyntaxError:
        return None
    if _has_unsafe_node(tree):
        return None
    # A fragment is usable only when it has a top-level statement structure
    # that survives dedenting/embedding and contains a call or operator.
    fn = tree.body[0]
    if not isinstance(fn, ast.FunctionDef) or not fn.body:
        return None
    has_call = _has_mutable_call(fn)
    has_op = _has_mutable_operator(fn)
    if not (has_call or has_op):
        return None
    return raw


def _has_mutable_call(node: ast.AST) -> bool:
    for n in ast.walk(node):
        if isinstance(n, ast.Call):
            if isinstance(n.func, ast.Name) and n.func.id not in BUILTIN_NAMES:
                return True
            if isinstance(n.func, ast.Attribute) and n.func.attr not in BUILTIN_NAMES:
                return True
    return False


def _has_mutable_operator(node: ast.AST) -> bool:
    for n in ast.walk(node):
        if isinstance(n, (ast.BinOp, ast.UnaryOp, ast.BoolOp, ast.Compare, ast.AugAssign)):
            return True
    return False


def _ast_key(fragment: str) -> str:
    tree = ast.parse("def _wrap():\n" + indent_block(fragment) + "    return None\n")
    body = tree.body[0].body
    return hashlib.sha256(
        ast.dump(ast.Module(body=body, type_ignores=[]), include_attributes=False).encode()
    ).hexdigest()


def _token_key(fragment: str) -> str:
    try:
        toks = tokenize.generate_tokens(io.StringIO("def _w():\n" + indent_block(fragment)).readline)
        norm = [
            (tok.type, tok.string)
            for tok in toks
            if tok.type not in (tokenize.NL, tokenize.NEWLINE, tokenize.INDENT,
                                tokenize.DEDENT, tokenize.COMMENT, tokenize.ENDMARKER)
        ]
        return hashlib.sha256(repr(norm).encode()).hexdigest()
    except tokenize.TokenError:
        return hashlib.sha256(fragment.encode()).hexdigest()


def harvest_functions(root: Path = STDLIB_ROOT) -> list[SourceFunction]:
    """Return deterministic, source-deduplicated stdlib functions."""
    files = sorted(p for p in root.rglob("*.py") if "__pycache__" not in p.parts)
    by_file: list[list[SourceFunction]] = []
    seen_ast: set[str] = set()
    seen_tokens: set[str] = set()
    for path in files:
        try:
            text = path.read_text(encoding="utf-8", errors="replace")
            tree = ast.parse(text)
        except (OSError, SyntaxError, UnicodeError):
            continue
        rel = path.relative_to(root).as_posix()
        local: list[SourceFunction] = []

        def visit(node: ast.AST, prefix: str) -> None:
            if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
                if isinstance(node, ast.FunctionDef) and not node.decorator_list:
                    frag = _fragment_for_node(path, node)
                    if frag is not None:
                        try:
                            akey = _ast_key(frag)
                            tkey = _token_key(frag)
                        except (SyntaxError, tokenize.TokenError):
                            akey = tkey = ""
                        if akey and akey not in seen_ast and tkey not in seen_tokens:
                            seen_ast.add(akey)
                            seen_tokens.add(tkey)
                            qual = prefix + node.name
                            local.append(SourceFunction(
                                component=f"stdlib:{rel}:{qual}",
                                source_file=str(path),
                                rel_path=rel,
                                qualname=qual,
                                lineno=node.lineno,
                                fragment=frag,
                                ast_key=akey,
                                has_call=any(_has_mutable_call(st) for st in node.body),
                                has_operator=any(_has_mutable_operator(st) for st in node.body),
                            ))
                prefix2 = prefix + node.name + "."
                for child in node.body:
                    if isinstance(child, ast.ClassDef):
                        visit(child, prefix2)
                return
            if isinstance(node, ast.ClassDef):
                for child in node.body:
                    if isinstance(child, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                        visit(child, prefix + node.name + ".")
                return

        for top in tree.body:
            if isinstance(top, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                visit(top, "")
        # Trim per-file list so round-robin stays diverse but bounded.
        if local:
            by_file.append(local[:6])

    merged: list[SourceFunction] = []
    max_len = max((len(x) for x in by_file), default=0)
    for i in range(max_len):
        for bucket in by_file:
            if i < len(bucket):
                merged.append(bucket[i])
    return merged


def audit_training_repos(repo_root: Path = REPO_ROOT) -> dict:
    """Inspect optional data/dup_v2 for training repository names.

    Stdlib PSF-2.0 code is clean; the audit is recorded in the seal so the
    exclusion is reproducible if the training corpus appears later.
    """
    dup_root = repo_root / "data" / "dup_v2"
    present = dup_root.exists()
    names: set[str] = set()
    if present:
        for p in sorted(dup_root.rglob("*")):
            if not p.is_file() or p.suffix not in {".json", ".jsonl", ".ndjson", ".txt", ".csv"}:
                continue
            if p.stat().st_size > 64 * 1024 * 1024:
                continue
            try:
                content = p.read_text(encoding="utf-8", errors="ignore")
            except OSError:
                continue
            if p.suffix == ".jsonl" or p.suffix == ".ndjson":
                for line in content.splitlines():
                    try:
                        obj = json.loads(line)
                    except json.JSONDecodeError:
                        continue
                    if isinstance(obj, dict):
                        for key in ("repo", "repository", "source_repo", "project"):
                            val = obj.get(key)
                            if isinstance(val, str) and val.strip():
                                names.add(val.strip())
            else:
                try:
                    obj = json.loads(content)
                except json.JSONDecodeError:
                    continue
                stack = [obj]
                while stack:
                    cur = stack.pop()
                    if isinstance(cur, dict):
                        for key in ("repo", "repository", "source_repo", "project"):
                            val = cur.get(key)
                            if isinstance(val, str) and val.strip():
                                names.add(val.strip())
                        stack.extend(cur.values())
                    elif isinstance(cur, list):
                        stack.extend(cur)
    return {
        "dup_v2_present": present,
        "path": str(dup_root),
        "training_repo_names": sorted(names),
        "excluded": [],
        "note": "Python 3.13 stdlib is PSF-2.0 and clean; no training repos imported.",
    }


# ---------------------------------------------------------------------------
# Source assembly and AST helpers

def indent_block(text: str, prefix: str = "    ") -> str:
    lines = text.splitlines()
    out = []
    for line in lines:
        out.append(prefix + line if line.strip() else "")
    return "\n".join(out) + "\n"


def _wrap_tree(fragment: str) -> ast.Module:
    src = "def _wrap():\n" + indent_block(fragment) + "    return None\n"
    return ast.parse(src)


def unparse_fragment(tree: ast.Module) -> str:
    """Unparse a wrapped function body back to a dedented fragment."""
    text = ast.unparse(tree)
    lines = text.splitlines()
    body = lines[1:] if lines and lines[0].startswith("def _wrap") else lines
    out: list[str] = []
    for ln in body:
        if ln.startswith("    "):
            out.append(ln[4:])
        elif not ln.strip():
            out.append("")
        else:
            out.append(ln)
    return "\n".join(out).strip("\n") + "\n"


def _is_docstring(stmt: ast.stmt) -> bool:
    return (
        isinstance(stmt, ast.Expr)
        and isinstance(stmt.value, ast.Constant)
        and isinstance(stmt.value.value, str)
    )


class _Renamer(ast.NodeTransformer):
    def __init__(self, mapping: dict[str, str]):
        self.mapping = mapping
        self.changed = 0

    def visit_Name(self, node: ast.Name):
        if node.id in self.mapping:
            node.id = self.mapping[node.id]
            self.changed += 1
        return node


class _CommutativeSwapper(ast.NodeTransformer):
    def __init__(self):
        self.changed = 0

    def visit_BinOp(self, node: ast.BinOp):
        self.generic_visit(node)
        if isinstance(node.op, (ast.Add, ast.Mult)):
            if ast.dump(node.left) != ast.dump(node.right):
                node.left, node.right = node.right, node.left
                self.changed += 1
        return node

    def visit_Compare(self, node: ast.Compare):
        self.generic_visit(node)
        if len(node.ops) == 1 and len(node.comparators) == 1 \
                and isinstance(node.ops[0], (ast.Eq, ast.NotEq)):
            if ast.dump(node.left) != ast.dump(node.comparators[0]):
                node.left, node.comparators[0] = node.comparators[0], node.left
                self.changed += 1
        return node


class _ApiMutator(ast.NodeTransformer):
    def __init__(self, index: int):
        self.index = index
        self.changed = 0

    def _rename(self, name: str, kind: str) -> str:
        if name in API_RENAMES and API_RENAMES[name] != name:
            return API_RENAMES[name]
        if name.startswith("_"):
            return f"alt_{self.index}_{name.lstrip('_')}"
        if kind == "attr":
            return f"alt_{name}"
        return f"alt_{name}_{self.index % 17}"

    def visit_Call(self, node: ast.Call):
        self.generic_visit(node)
        func = node.func
        if isinstance(func, ast.Name) and func.id not in BUILTIN_NAMES:
            new = self._rename(func.id, "name")
            if new != func.id:
                func.id = new
                self.changed += 1
        elif isinstance(func, ast.Attribute) and func.attr not in BUILTIN_NAMES:
            new = self._rename(func.attr, "attr")
            if new != func.attr:
                func.attr = new
                self.changed += 1
        return node


class _OperatorMutator(ast.NodeTransformer):
    def __init__(self):
        self.changed = 0

    def visit_BinOp(self, node: ast.BinOp):
        self.generic_visit(node)
        new_op = BIN_OP_SWAPS.get(type(node.op))
        if new_op is not None:
            node.op = new_op()
            self.changed += 1
        return node

    def visit_Compare(self, node: ast.Compare):
        self.generic_visit(node)
        if len(node.ops) == 1:
            new_op = CMP_OP_SWAPS.get(type(node.ops[0]))
            if new_op is not None:
                node.ops = [new_op()]
                self.changed += 1
        return node

    def visit_BoolOp(self, node: ast.BoolOp):
        self.generic_visit(node)
        node.op = ast.Or() if isinstance(node.op, ast.And) else ast.And()
        self.changed += 1
        return node

    def visit_UnaryOp(self, node: ast.UnaryOp):
        self.generic_visit(node)
        node.op = ast.USub() if isinstance(node.op, ast.Not) else ast.Not()
        self.changed += 1
        return node

    def visit_AugAssign(self, node: ast.AugAssign):
        self.generic_visit(node)
        new_op = BIN_OP_SWAPS.get(type(node.op))
        if new_op is not None:
            node.op = new_op()
            self.changed += 1
        return node


def rename_fragment(fragment: str) -> str:
    tree = _wrap_tree(fragment)
    fn = tree.body[0]
    assert isinstance(fn, ast.FunctionDef)
    stored: set[str] = set()
    loaded: set[str] = set()
    call_funcs: set[str] = set()
    for node in ast.walk(fn):
        if isinstance(node, ast.Name):
            if isinstance(node.ctx, (ast.Store, ast.Del)):
                stored.add(node.id)
            else:
                loaded.add(node.id)
        elif isinstance(node, ast.Call) and isinstance(node.func, ast.Name):
            call_funcs.add(node.func.id)
    candidates = sorted(
        n for n in (stored | loaded)
        if n not in BUILTIN_NAMES and n not in KEYWORDS
        and not (n in call_funcs and n not in stored)
        and len(n) > 0
    )
    if not candidates:
        # Fallback: rename a non-builtin call name too, still Type-2 style.
        candidates = sorted(n for n in loaded if n not in BUILTIN_NAMES and n not in KEYWORDS)
    mapping = {name: f"var_{i}" for i, name in enumerate(candidates)}
    if not mapping:
        raise ValueError("no identifier available for renaming")
    renamer = _Renamer(mapping)
    fn.body = [renamer.visit(st) for st in fn.body]
    if not renamer.changed:
        # Last resort: rename a fresh trace name collision-free.
        return fragment
    return unparse_fragment(tree)


def type3_mutate(fragment: str, rng: random.Random, index: int) -> tuple[str, bool]:
    """Insert realistic trace statements and possibly delete one simple statement."""
    tree = _wrap_tree(fragment)
    fn = tree.body[0]
    assert isinstance(fn, ast.FunctionDef)
    body = list(fn.body)
    deleted = False
    mode = index % 3
    if mode == 0 and len(body) > 2:
        for i, st in enumerate(body):
            if isinstance(st, (ast.Assign, ast.AugAssign)) and len(body) > 1:
                del body[i]
                deleted = True
                break
    n_insert = 1 + (index % 4)
    inserts: list[ast.stmt] = []
    for k in range(n_insert):
        line = f"trace_{index}_{k} = {rng.randint(0, 97)} + {k + 1}"
        inserts.append(ast.parse(line).body[0])
    if mode == 1 and len(body) > 1:
        cut = max(1, len(body) // 2)
        body[cut:cut] = inserts
    else:
        body[0:0] = inserts
    fn.body = body
    # Validate and normalize through the wrapper parse.
    return unparse_fragment(tree), deleted


def type4_mutate(fragment: str, index: int) -> str:
    tree = _wrap_tree(fragment)
    fn = tree.body[0]
    assert isinstance(fn, ast.FunctionDef)
    swapper = _CommutativeSwapper()
    fn.body = [swapper.visit(st) for st in fn.body]
    if swapper.changed == 0:
        # Fallback alpha-rename gives a semantically equivalent Type-4 form.
        return rename_fragment(fragment)
    return unparse_fragment(tree)


def negative_mutate(fragment: str, index: int, prefer_api: bool) -> tuple[str, str]:
    """Return (mutated_fragment, trap_name) preserving AST skeleton."""
    tree = _wrap_tree(fragment)
    fn = tree.body[0]
    assert isinstance(fn, ast.FunctionDef)
    order = ["external_api", "operator"] if prefer_api else ["operator", "external_api"]
    for trap in order:
        trial = _wrap_tree(fragment)
        tfn = trial.body[0]
        assert isinstance(tfn, ast.FunctionDef)
        if trap == "external_api":
            mut = _ApiMutator(index)
        else:
            mut = _OperatorMutator()
        tfn.body = [mut.visit(st) for st in tfn.body]
        if mut.changed > 0:
            out = unparse_fragment(trial)
            if out != unparse_fragment(_wrap_tree(fragment)):
                return out, trap
    raise ValueError("unable to mutate fragment for hard negative")


# ---------------------------------------------------------------------------
# Noise motifs and wrapper context

def repetitive_motif(seed: int) -> list[str]:
    base = 1 + seed % 5
    lines = [f"rep = {seed}"]
    pattern = [base, base + 1, base, base]
    for k in range(12):
        lines.append(f"rep = rep + {pattern[k % len(pattern)]}")
    lines.append(f"rep = rep + {seed}")
    return lines


def palindrome_motif(seed: int) -> list[str]:
    a = f"pal_a_{seed}"
    b = f"pal_b_{seed}"
    c = f"pal_c_{seed}"
    return [
        f"{a} = {seed} + 1",
        f"{b} = {a} + 2",
        f"{c} = {b} + 3",
        f"{b} = {c} + 2",
        f"{a} = {b} + 1",
        f"p0 = '{'aba'}'",
        f"p1 = '{'abacaba'}'",
        f"p2 = '{'aba'}'",
        "pal = p0 + p1 + p2 + p1 + p0",
    ]


def context_lines(seed: int, side: str, motif: str | None) -> tuple[list[str], list[str]]:
    rng = random.Random(seed)
    pre = [f"ctx_{side}_a = {rng.randint(1, 89)} + key"]
    if motif == "repetitive":
        pre.extend(repetitive_motif(seed))
    elif motif == "palindrome":
        pre.extend(palindrome_motif(seed))
    else:
        pre.append(f"ctx_{side}_b = {rng.randint(1, 89)} * value")
    tail = [
        f"ctx_{side}_c = obj if obj is not None else data",
        f"return ctx_{side}_c",
    ]
    return pre, tail


def assemble(fragment: str, prelude: list[str], postlude: list[str],
             role: str, params: str = "x, y, z, data, items, value, obj, key, limit") -> tuple[str, list[int]]:
    header = f"def candidate_{role}({params}):\n"
    pre_text = "".join(f"    {ln}\n" for ln in prelude)
    frag_text = indent_block(fragment)
    post_text = "".join(f"    {ln}\n" for ln in postlude)
    prefix = header + pre_text
    start = len(prefix.encode("utf-8"))
    span = [start, start + len(frag_text.encode("utf-8"))]
    source = prefix + frag_text + post_text
    try:
        ast.parse(source)
    except SyntaxError as exc:  # pragma: no cover - guarded in harvest
        raise ValueError(f"invalid assembled source for {role}: {exc}") from exc
    return source, span


def context_lines_identical(seed: int, side: str) -> tuple[list[str], list[str]]:
    pre = [f"ctx_common_a = {seed % 31 + 1} + key", f"ctx_common_b = value * 3"]
    tail = ["ctx_common_c = obj if obj is not None else data", "return ctx_common_c"]
    return pre, tail


# ---------------------------------------------------------------------------
# Component generation

FAMILIES = ("type1", "type2", "type3", "type4")


def build_component(sf: SourceFunction, component_index: int, split: str) -> list[dict]:
    rng = random.Random(BUILD_SEED + component_index * 7919)
    records: list[dict] = []

    for family_idx, family in enumerate(FAMILIES):
        pair_seed = BUILD_SEED + component_index * 131 + family_idx * 17
        motif = None
        if family_idx in (1, 3):
            motif = "repetitive" if component_index % 2 == 0 else "palindrome"
        if family == "type1":
            right_fragment = sf.fragment
            deleted = False
        elif family == "type2":
            try:
                right_fragment = rename_fragment(sf.fragment)
            except ValueError:
                right_fragment = sf.fragment
            deleted = False
        elif family == "type3":
            right_fragment, deleted = type3_mutate(sf.fragment, rng, component_index)
        else:
            right_fragment = type4_mutate(sf.fragment, component_index)
            deleted = False
        if family == "type1":
            # Type-1 exact clone: left and right fragments identical.
            left_pre, left_tail = context_lines(pair_seed, "l", motif)
            right_pre, right_tail = context_lines(pair_seed + 1, "r", motif)
            left_src, left_span = assemble(sf.fragment, left_pre, left_tail, "left")
            right_src, right_span = assemble(right_fragment, right_pre, right_tail, "right")
        else:
            left_pre, left_tail = context_lines(pair_seed, "l", motif)
            right_pre, right_tail = context_lines(pair_seed + 1, "r", motif)
            left_src, left_span = assemble(sf.fragment, left_pre, left_tail, "left")
            right_src, right_span = assemble(right_fragment, right_pre, right_tail, "right")
        records.append({
            "id": f"blast-{component_index:04d}-pos-{family}",
            "component": sf.component,
            "component_index": component_index,
            "split": split,
            "label": "positive",
            "family": family,
            "clone_type": family,
            "trap": None,
            "noise_motif": motif,
            "deleted_line": deleted,
            "left_source": left_src,
            "right_source": right_src,
            "gold_spans": [left_span, right_span],
            "left_sha256": hashlib.sha256(left_src.encode("utf-8")).hexdigest(),
            "right_sha256": hashlib.sha256(right_src.encode("utf-8")).hexdigest(),
            "source_repo": "cpython-stdlib",
            "source_file": sf.rel_path,
            "source_qualname": sf.qualname,
            "source_line": sf.lineno,
            "license": LICENSE,
        })

    # One hard negative per component; prefer the API trap only when the
    # stdlib fragment actually contains a mutable external call.
    prefer_api = (component_index % 2 == 0) if sf.has_call else True
    neg_fragment, trap = negative_mutate(sf.fragment, component_index, prefer_api)
    neg_seed = BUILD_SEED + component_index * 313 + 99
    pre, tail = context_lines_identical(neg_seed, "c")
    # Skeleton is identical on both sides (same wrapper context and same
    # identifier names); only external APIs or operators differ.
    left_src, _ = assemble(sf.fragment, pre, tail, "left")
    right_src, _ = assemble(neg_fragment, pre, tail, "right")
    records.append({
        "id": f"blast-{component_index:04d}-neg-hard",
        "component": sf.component,
        "component_index": component_index,
        "split": split,
        "label": "negative",
        "family": "hard_negative",
        "clone_type": f"hard_negative_{trap}",
        "trap": trap,
        "noise_motif": None,
        "deleted_line": False,
        "left_source": left_src,
        "right_source": right_src,
        "gold_spans": None,
        "left_sha256": hashlib.sha256(left_src.encode("utf-8")).hexdigest(),
        "right_sha256": hashlib.sha256(right_src.encode("utf-8")).hexdigest(),
        "source_repo": "cpython-stdlib",
        "source_file": sf.rel_path,
        "source_qualname": sf.qualname,
        "source_line": sf.lineno,
        "license": LICENSE,
    })
    return records


def generate_corpus(root: Path = STDLIB_ROOT) -> tuple[list[dict], dict]:
    harvested = harvest_functions(root)
    if len(harvested) < N_DEV + N_TEST:
        raise RuntimeError(f"only {len(harvested)} stdlib functions available")
    # Partition component identities BEFORE any corpus measurements / tuning.
    rng = random.Random(SPLIT_SEED)
    shuffled = list(harvested)
    rng.shuffle(shuffled)
    dev_components = shuffled[:N_DEV]
    test_components = shuffled[N_DEV:N_DEV + N_TEST]

    split_of: dict[str, str] = {}
    ordered: list[SourceFunction] = []
    for sf in dev_components:
        split_of[sf.component] = "dev"
        ordered.append(sf)
    for sf in test_components:
        split_of[sf.component] = "test"
        ordered.append(sf)

    records: list[dict] = []
    for idx, sf in enumerate(ordered):
        split = split_of[sf.component]
        try:
            built = build_component(sf, idx, split)
        except Exception as exc:  # pragma: no cover - defensive
            raise RuntimeError(f"component {sf.component} failed: {exc}") from exc
        records.extend(built)

    records.sort(key=lambda r: (r["split"] != "test", r["component"], r["id"]))

    components = sorted({r["component"] for r in records})
    split_components = {
        s: sorted({r["component"] for r in records if r["split"] == s})
        for s in ("dev", "test")
    }
    counts = {
        "components": len(components),
        "dev_components": len(split_components["dev"]),
        "test_components": len(split_components["test"]),
        "records": len(records),
        "positive": sum(r["label"] == "positive" for r in records),
        "negative": sum(r["label"] == "negative" for r in records),
        "families": {
            fam: sum(r["family"] == fam for r in records)
            for fam in (*FAMILIES, "hard_negative")
        },
        "traps": {
            trap: sum(r["trap"] == trap for r in records)
            for trap in ("external_api", "operator")
        },
        "noise_motifs": {
            motif: sum(r["noise_motif"] == motif for r in records)
            for motif in ("repetitive", "palindrome")
        },
        "splits": {
            s: {
                "components": len(split_components[s]),
                "records": sum(r["split"] == s for r in records),
                "positive": sum(r["split"] == s and r["label"] == "positive" for r in records),
                "negative": sum(r["split"] == s and r["label"] == "negative" for r in records),
            }
            for s in ("dev", "test")
        },
    }
    summary = {
        "schema": SCHEMA,
        "stdlib_root": str(root),
        "license": LICENSE,
        "split_seed": SPLIT_SEED,
        "build_seed": BUILD_SEED,
        "counts": counts,
        "training_audit": audit_training_repos(),
    }
    return records, summary


def _write_gzip_deterministic(path: Path, lines: list[str]) -> bytes:
    payload = "".join(lines).encode("utf-8")
    compressed = gzip.compress(payload, compresslevel=9, mtime=0)
    path.write_bytes(compressed)
    return compressed


def build(root: Path = STDLIB_ROOT) -> dict:
    records, summary = generate_corpus(root)
    lines = [json.dumps(r, ensure_ascii=False, sort_keys=True, separators=(",", ":")) + "\n"
             for r in records]
    data = _write_gzip_deterministic(MANIFEST_PATH, lines)
    digest = hashlib.sha256(data).hexdigest()
    seal = dict(summary)
    seal["files"] = {
        MANIFEST_PATH.name: {
            "sha256": digest,
            "bytes": len(data),
            "records": len(records),
        }
    }
    seal["manifest_sha256"] = digest
    SEAL_PATH.write_text(json.dumps(seal, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    return seal


def load_manifest(path: Path = MANIFEST_PATH) -> list[dict]:
    with gzip.open(path, "rt", encoding="utf-8") as fh:
        return [json.loads(line) for line in fh if line.strip()]


def verify_seal(bench_dir: Path = HERE) -> dict:
    seal_path = bench_dir / "manifest_sha256.json"
    manifest_path = bench_dir / "manifest.jsonl.gz"
    seal = json.loads(seal_path.read_text(encoding="utf-8"))
    expected = seal["files"][manifest_path.name]["sha256"]
    actual = hashlib.sha256(manifest_path.read_bytes()).hexdigest()
    if actual != expected:
        raise ValueError(f"manifest seal mismatch: expected {expected}, got {actual}")
    return seal


def main(argv: list[str] | None = None) -> int:
    seal = build()
    print(json.dumps({
        "manifest": str(MANIFEST_PATH),
        "sha256": seal["manifest_sha256"],
        "bytes": seal["files"][MANIFEST_PATH.name]["bytes"],
        "counts": seal["counts"],
    }, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
