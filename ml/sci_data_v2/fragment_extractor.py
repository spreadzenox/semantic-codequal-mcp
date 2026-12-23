"""Extracteur AST/CFG de fonctions et fragments intra-fonction V2.

Produit des enregistrements deterministes avec:
* spans exacts en octets UTF-8 et lignes 1-based;
* metadonnees (profondeur de boucles, appels externes, complexite, boilerplate OO);
* fragments intra-fonction contigus/quasi-contigus 2..60 statements, corps de
  boucles/branches, variables lues/modifiees (live_in/live_out), factorisabilite;
* signatures structurelles: opcodes AST canoniques, closed syncmers, strobemers
  (minstrobes et randstrobes), hachages N1/N2, empreintes de sous-arbres WL et
  symboles externes appeles;
* degradation coherente R3 -> R2 -> R1 -> R0 reutilisant ``sci_data.mutators``.
"""

from __future__ import annotations

import ast
import hashlib
from collections.abc import Iterable, Sequence
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any

from sci_data.mutators import RESOLUTION_LEVELS, MutatorError, degrade_source

SYNCmer_K = 4
SYNCmer_W = 8
STROBE_K = 3
STROBE_L = 4
STROBE_L2 = 4

_CONTEXT_TOKEN = {
    ast.Load: "load",
    ast.Store: "store",
    ast.Del: "del",
}


def _sha256_hex(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def _mix64(value: int) -> int:
    value &= (1 << 64) - 1
    value ^= value >> 33
    value = (value * 0xFF51AFD7ED558CCD) & ((1 << 64) - 1)
    value ^= value >> 33
    value = (value * 0xC4CEB9FE1A85EC53) & ((1 << 64) - 1)
    value ^= value >> 33
    return value & ((1 << 64) - 1)


def _token_hash(token: str) -> int:
    digest = hashlib.blake2b(token.encode("utf-8"), digest_size=8).digest()
    return int.from_bytes(digest, "big")


class LineByteIndex:
    """Index des debuts de lignes en octets UTF-8 (col_offset AST = octets)."""

    def __init__(self, source_bytes: bytes) -> None:
        self.data = source_bytes
        starts = [0]
        for index, byte in enumerate(source_bytes):
            if byte == 0x0A:
                starts.append(index + 1)
        self.starts = starts

    def byte_offset(self, line: int, col_byte: int) -> int:
        if line < 1:
            return 0
        if line - 1 >= len(self.starts):
            return len(self.data)
        return min(len(self.data), self.starts[line - 1] + max(0, col_byte))

    def span(self, node: ast.AST) -> tuple[int, int]:
        start = self.byte_offset(
            int(getattr(node, "lineno", 1)), int(getattr(node, "col_offset", 0))
        )
        end_line = int(getattr(node, "end_lineno", getattr(node, "lineno", 1)) or 1)
        end_col = int(getattr(node, "end_col_offset", 0) or 0)
        end = self.byte_offset(end_line, end_col)
        return start, max(start, end)


def _iter_functions(
    tree: ast.Module,
) -> list[tuple[ast.FunctionDef | ast.AsyncFunctionDef, str]]:
    found: list[tuple[ast.FunctionDef | ast.AsyncFunctionDef, str]] = []

    def visit(node: ast.AST, prefix: str) -> None:
        for child in ast.iter_child_nodes(node):
            if isinstance(child, (ast.FunctionDef, ast.AsyncFunctionDef)):
                qualname = f"{prefix}.{child.name}" if prefix else child.name
                found.append((child, qualname))
                visit(child, qualname)
            elif isinstance(child, ast.ClassDef):
                nested = f"{prefix}.{child.name}" if prefix else child.name
                visit(child, nested)
            elif isinstance(child, (ast.Module, ast.If, ast.Try, ast.With, ast.AsyncWith)):
                visit(child, prefix)

    visit(tree, "")
    return found


def canonical_opcodes(node: ast.AST) -> tuple[str, ...]:
    """Sequence canonique d'opcodes AST/IR, insensible aux noms et valeurs."""
    tokens: list[str] = []

    def emit(token: str) -> None:
        tokens.append(token)

    def walk(current: ast.AST) -> None:
        if isinstance(current, ast.arguments):
            args = list(current.posonlyargs) + list(current.args) + list(current.kwonlyargs)
            emit(f"ARGS:{len(args)}")
            if current.vararg:
                emit("VARARG")
            if current.kwarg:
                emit("KWARG")
            for default in current.defaults:
                walk(default)
            for default in current.kw_defaults:
                if default is not None:
                    walk(default)
            return
        if isinstance(current, ast.arg):
            if current.annotation is not None:
                emit("ANNOT")
                walk(current.annotation)
            emit("PARAM")
            return
        if isinstance(current, ast.Name):
            emit(f"NAME:{_CONTEXT_TOKEN.get(type(current.ctx), 'load')}")
            return
        if isinstance(current, ast.Constant):
            emit(f"CONST:{type(current.value).__name__}")
            return
        if isinstance(current, ast.BinOp):
            emit(f"BINOP:{type(current.op).__name__.upper()}")
            walk(current.left)
            walk(current.right)
            return
        if isinstance(current, ast.UnaryOp):
            emit(f"UNARY:{type(current.op).__name__.upper()}")
            walk(current.operand)
            return
        if isinstance(current, ast.BoolOp):
            emit(f"BOOLOP:{type(current.op).__name__.upper()}:{len(current.values)}")
            for value in current.values:
                walk(value)
            return
        if isinstance(current, ast.Compare):
            ops = ",".join(type(op).__name__.upper() for op in current.ops)
            emit(f"COMPARE:{ops}")
            walk(current.left)
            for comparator in current.comparators:
                walk(comparator)
            return
        if isinstance(current, ast.Call):
            emit("CALL")
            walk(current.func)
            for arg in current.args:
                walk(arg)
            for keyword in current.keywords:
                emit(f"KW:{keyword.arg if keyword.arg is not None else '**'}")
                walk(keyword.value)
            return
        if isinstance(current, ast.Attribute):
            emit(f"ATTR:{_CONTEXT_TOKEN.get(type(current.ctx), 'load')}")
            walk(current.value)
            return
        if isinstance(current, ast.Subscript):
            emit(f"SUBSCRIPT:{_CONTEXT_TOKEN.get(type(current.ctx), 'load')}")
            walk(current.value)
            walk(current.slice)
            return
        if isinstance(current, ast.keyword):
            emit(f"KW:{current.arg if current.arg is not None else '**'}")
            walk(current.value)
            return
        if isinstance(current, ast.comprehension):
            emit(f"COMP:{int(bool(current.is_async))}")
            walk(current.target)
            walk(current.iter)
            for condition in current.ifs:
                emit("COMP_IF")
                walk(condition)
            return
        if isinstance(current, ast.alias):
            emit("ALIAS")
            return
        if isinstance(current, (ast.Import, ast.ImportFrom)):
            emit(f"IMPORT:{len(current.names)}")
            return
        if isinstance(current, ast.FormattedValue):
            emit("FSTRING_VALUE")
            walk(current.value)
            if current.format_spec is not None:
                walk(current.format_spec)
            return
        if isinstance(current, ast.JoinedStr):
            emit(f"FSTRING:{len(current.values)}")
            for value in current.values:
                walk(value)
            return
        if isinstance(current, (ast.ListComp, ast.SetComp, ast.DictComp, ast.GeneratorExp)):
            label = type(current).__name__.upper()
            emit(label)
            for generator in current.generators:
                walk(generator)
            if isinstance(current, ast.DictComp):
                walk(current.key)
                walk(current.value)
            else:
                walk(current.elt)
            return
        if isinstance(current, (ast.FunctionDef, ast.AsyncFunctionDef)):
            emit("ASYNC_FUNC" if isinstance(current, ast.AsyncFunctionDef) else "FUNC")
            if current.args is not None:
                walk(current.args)
            if current.returns is not None:
                emit("RETURNS_ANNOT")
                walk(current.returns)
            for decorator in current.decorator_list:
                emit("DECORATOR")
                walk(decorator)
            for stmt in current.body:
                walk(stmt)
            return
        if isinstance(current, ast.ClassDef):
            emit(f"CLASS:{len(current.bases)}")
            for decorator in current.decorator_list:
                emit("DECORATOR")
                walk(decorator)
            for base in current.bases:
                walk(base)
            for stmt in current.body:
                walk(stmt)
            return
        label = type(current).__name__.upper()
        emit(label)
        for _field, value in ast.iter_fields(current):
            if _field in {"ctx", "type_comment", "kind", "name", "id", "attr"}:
                continue
            if isinstance(value, ast.AST):
                walk(value)
            elif isinstance(value, list):
                for item in value:
                    if isinstance(item, ast.AST):
                        walk(item)
                    elif isinstance(item, (str, int, float)) and _field in {
                        "op",
                        "is_async",
                        "simple",
                        "conversion",
                        "rest",
                        "level",
                    }:
                        emit(f"FIELD:{value}")
        return

    walk(node)
    if not tokens:
        tokens.append("EMPTY")
    return tuple(tokens)


def _kmer_hashes(opcodes: Sequence[str], k: int) -> list[int]:
    if k <= 0:
        raise ValueError("k doit etre > 0")
    if len(opcodes) < k:
        return [_token_hash("|".join(opcodes))] if opcodes else []
    joined = [f"{token}\x1f" for token in opcodes]
    out: list[int] = []
    rolling = ""
    for index in range(len(opcodes) - k + 1):
        rolling = "".join(joined[index : index + k])
        out.append(_token_hash(rolling))
    return out


def closed_syncmers(
    sequence: Sequence[str] | Sequence[int],
    *,
    k: int = SYNCmer_K,
    w: int = SYNCmer_W,
) -> tuple[int, ...]:
    """Closed syncmers sur une sequence d'opcodes (minimizer aux deux bornes).

    Fenetre de ``w`` k-mers consecutifs; un k-mer est selectionne si son hash
    est minimal dans la fenetre et survient a l'offset 0 ou w-1 (bornes closes).
    """
    if w < 2:
        raise ValueError("w doit etre >= 2")
    if k < 1:
        raise ValueError("k doit etre >= 1")
    if sequence and isinstance(sequence[0], str):
        hashes = _kmer_hashes([str(item) for item in sequence], k)
    else:
        nums = [int(item) for item in sequence]
        if len(nums) < k:
            hashes = [_token_hash("|".join(map(str, nums)))] if nums else []
        else:
            hashes = [
                _mix64((_mix64(nums[index]) ^ (index + 1)) + sum(nums[index + 1 : index + k]))
                for index in range(len(nums) - k + 1)
            ]
    if not hashes:
        return ()
    if len(hashes) < w:
        best = min(range(len(hashes)), key=lambda i: (hashes[i], i))
        return (best,) if len(hashes) == 1 else (hashes[best],)
    selected: list[int] = []
    for start in range(len(hashes) - w + 1):
        window = hashes[start : start + w]
        min_pos = min(range(w), key=lambda i: (window[i], i))
        if min_pos in (0, w - 1):
            value = window[min_pos]
            if not selected or selected[-1] != value:
                selected.append(value)
    return tuple(selected)


def strobemers(
    sequence: Sequence[str],
    *,
    k: int = STROBE_K,
    length: int = STROBE_L,
    length2: int = STROBE_L2,
) -> dict[str, tuple[int, ...]]:
    """Calcule minstrobes et randstrobes deterministes sur un flux d'opcodes."""
    if k < 1 or length < 2 or length2 < 1:
        raise ValueError("parametres de strobemers invalides")
    kmer_hashes = _kmer_hashes(list(sequence), k)
    m = len(kmer_hashes)
    if m == 0:
        return {"minstrobes": (), "randstrobes": ()}
    if m == 1:
        return {"minstrobes": (_mix64(kmer_hashes[0]),), "randstrobes": (_mix64(kmer_hashes[0]),)}
    minstrobes: list[int] = []
    randstrobes: list[int] = []
    for i in range(m):
        first = kmer_hashes[i]
        w1_start = i + 1
        w1_end = min(m, i + 1 + length)
        if w1_start >= m:
            minstrobes.append(_mix64(first))
            randstrobes.append(_mix64(first))
            continue
        p1 = min(range(w1_start, w1_end), key=lambda pos: (kmer_hashes[pos], pos))
        second = kmer_hashes[p1]
        # Minstrobe: minimizer de la fenetre qui suit p1.
        w2_start = p1 + 1
        w2_end = min(m, p1 + 1 + length2)
        if w2_start < m:
            p2 = min(range(w2_start, w2_end), key=lambda pos: (kmer_hashes[pos], pos))
            third = kmer_hashes[p2]
        else:
            third = second
        minstrobes.append(_mix64(_mix64(first) ^ ((second << 17) | (second >> 47)) ^ (third << 31)))
        # Randstrobe: second index choisi pseudo-aleatoirement depuis le hash de p1.
        r_start = p1 + 1
        r_end = min(m, p1 + 1 + length2)
        if r_start < m:
            span = r_end - r_start
            offset = (second ^ (second >> 29)) % span
            p2_rand = r_start + int(offset)
            third_rand = kmer_hashes[p2_rand]
        else:
            third_rand = second
        randstrobes.append(
            _mix64(_mix64(first) ^ ((second << 23) | (second >> 41)) ^ (third_rand << 13))
        )
    return {
        "minstrobes": tuple(minstrobes),
        "randstrobes": tuple(randstrobes),
    }


def _node_label(node: ast.AST) -> str:
    label = type(node).__name__
    for attr in ("op", "ops", "ctx"):
        value = getattr(node, attr, None)
        if value is not None:
            if isinstance(value, list):
                label += ":" + ",".join(type(item).__name__ for item in value)
            else:
                label += ":" + type(value).__name__
    if isinstance(node, ast.Constant):
        label += ":" + type(node.value).__name__
    return label


def wl_subtree_fingerprints(node: ast.AST, *, rounds: int = 2) -> dict[str, Any]:
    """Empreintes sous-arbres WL stables (Merkle bottom-up + raffinements WL)."""
    labels: list[str] = []
    children: list[list[int]] = []
    node_ids: dict[int, int] = {}

    def build(current: ast.AST) -> int:
        idx = len(labels)
        node_ids[id(current)] = idx
        labels.append(_node_label(current))
        child_ids: list[int] = []
        for child in ast.iter_child_nodes(current):
            child_ids.append(build(child))
        children.append(child_ids)
        return idx

    build(node)
    # Merkle subtree hashes (bottom-up, ordre des enfants).
    subtree_hashes = [""] * len(labels)
    for idx in range(len(labels) - 1, -1, -1):
        payload = labels[idx] + "(" + ",".join(subtree_hashes[c] for c in children[idx]) + ")"
        subtree_hashes[idx] = _sha256_hex(payload)[:16]
    distinct_subtrees = tuple(sorted(set(subtree_hashes)))
    # WL refinement: signature = label + multiset des labels enfants précédents.
    current_labels = [hashlib.sha256(label.encode()).hexdigest()[:12] for label in labels]
    for _ in range(max(0, rounds)):
        new_labels: list[str] = []
        for idx in range(len(labels)):
            child_multiset = ",".join(sorted(current_labels[c] for c in children[idx]))
            signature = f"{current_labels[idx]}|{child_multiset}"
            new_labels.append(hashlib.sha256(signature.encode()).hexdigest()[:12])
        current_labels = new_labels
    wl_labels = tuple(sorted(set(current_labels)))
    root_hash = subtree_hashes[0] if subtree_hashes else ""
    return {
        "root_hash": root_hash,
        "subtree_hashes": distinct_subtrees[:64],
        "subtree_count": len(distinct_subtrees),
        "wl_rounds": max(0, rounds),
        "wl_labels": wl_labels[:64],
        "wl_fingerprint": _sha256_hex(",".join(wl_labels)),
    }


def _call_symbol(node: ast.Call) -> str:
    func = node.func
    if isinstance(func, ast.Name):
        return func.id
    if isinstance(func, ast.Attribute):
        parts = [func.attr]
        base: ast.AST = func.value
        while isinstance(base, ast.Attribute):
            parts.append(base.attr)
            base = base.value
        if isinstance(base, ast.Name):
            parts.append(base.id)
        return ".".join(reversed(parts))
    return "<dynamic>"


def _bound_names(node: ast.AST) -> set[str]:
    names: set[str] = set()
    if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.Lambda)):
        args = node.args
        for arg in list(args.posonlyargs) + list(args.args) + list(args.kwonlyargs):
            names.add(arg.arg)
        if args.vararg:
            names.add(args.vararg.arg)
        if args.kwarg:
            names.add(args.kwarg.arg)
    for child in ast.walk(node):
        if isinstance(child, ast.Name) and isinstance(child.ctx, (ast.Store, ast.Del)):
            names.add(child.id)
        elif isinstance(child, (ast.Import, ast.ImportFrom)):
            for alias in child.names:
                names.add((alias.asname or alias.name).split(".")[0])
        elif (
            isinstance(child, ast.ExceptHandler)
            and child.name
            or isinstance(child, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef))
        ):
            names.add(child.name)
    return names


def _loaded_names(node: ast.AST) -> set[str]:
    names: set[str] = set()
    for child in ast.walk(node):
        if isinstance(child, ast.Name) and isinstance(child.ctx, ast.Load):
            names.add(child.id)
    return names


def _loop_depth(node: ast.AST) -> int:
    depths: list[int] = []

    def visit(current: ast.AST, depth: int) -> None:
        if isinstance(current, (ast.For, ast.AsyncFor, ast.While)):
            depth += 1
        depths.append(depth)
        for child in ast.iter_child_nodes(current):
            visit(child, depth)

    visit(node, 0)
    return max(depths, default=0)


def cyclomatic_complexity(node: ast.AST) -> int:
    score = 1
    for child in ast.walk(node):
        if isinstance(
            child,
            (
                ast.If,
                ast.For,
                ast.AsyncFor,
                ast.While,
                ast.ExceptHandler,
                ast.IfExp,
                ast.Assert,
                ast.comprehension,
            ),
        ):
            score += 1
            if isinstance(child, ast.comprehension):
                score += max(0, len(child.ifs) - 1)
        elif isinstance(child, ast.BoolOp):
            score += max(0, len(child.values) - 1)
        elif isinstance(child, ast.match_case):
            score += 1
    return score


def is_oo_boilerplate(function: ast.FunctionDef | ast.AsyncFunctionDef) -> bool:
    """Detecte les methodes ``__init__`` essentiellement boilerplate OO."""
    if function.name != "__init__":
        return False
    meaningful = [
        stmt
        for stmt in function.body
        if not (
            isinstance(stmt, ast.Expr)
            and isinstance(stmt.value, ast.Constant)
            and isinstance(stmt.value.value, str)
        )
        and not isinstance(stmt, ast.Pass)
    ]
    if not meaningful:
        return True
    boilerplate_stmts = 0
    for stmt in meaningful:
        if isinstance(stmt, ast.Expr) and isinstance(stmt.value, ast.Call):
            call = stmt.value
            if (
                isinstance(call.func, ast.Attribute)
                and call.func.attr == "__init__"
                and isinstance(call.func.value, ast.Call)
                and isinstance(call.func.value.func, ast.Name)
                and call.func.value.func.id == "super"
            ):
                boilerplate_stmts += 1
                continue
            if isinstance(call.func, ast.Name) and call.func.id == "super":
                boilerplate_stmts += 1
                continue
        if isinstance(stmt, ast.Assign) and all(
            isinstance(target, ast.Attribute)
            and isinstance(target.value, ast.Name)
            and target.value.id == "self"
            for target in stmt.targets
        ):
            boilerplate_stmts += 1
            continue
        if (
            isinstance(stmt, ast.AnnAssign)
            and isinstance(stmt.target, ast.Attribute)
            and isinstance(stmt.target.value, ast.Name)
            and stmt.target.value.id == "self"
        ):
            boilerplate_stmts += 1
            continue
    return boilerplate_stmts == len(meaningful)


def structural_signature(node: ast.AST, *, opcodes: Sequence[str] | None = None) -> dict[str, Any]:
    """Signatures structurelles completes d'un noeud AST."""
    tokens = tuple(opcodes) if opcodes is not None else canonical_opcodes(node)
    joined = "\x1f".join(tokens)
    n1 = _sha256_hex(joined)
    bigrams = [f"{tokens[i]}|{tokens[i + 1]}" for i in range(max(0, len(tokens) - 1))]
    n2 = _sha256_hex("\x1e".join(bigrams))
    strobes = strobemers(list(tokens))
    wl = wl_subtree_fingerprints(node)
    calls = sorted({_call_symbol(child) for child in ast.walk(node) if isinstance(child, ast.Call)})
    return {
        "opcodes": tokens,
        "opcode_count": len(tokens),
        "n1_hash": n1,
        "n2_hash": n2,
        "syncmers": closed_syncmers(tokens),
        "strobemers": strobes,
        "minstrobes": strobes["minstrobes"],
        "randstrobes": strobes["randstrobes"],
        "wl": wl,
        "external_symbols": tuple(calls),
    }


@dataclass(frozen=True)
class FunctionRecord:
    function_id: str
    name: str
    qualname: str
    file_path: str
    source: str
    start_byte: int
    end_byte: int
    start_line: int
    end_line: int
    line_count: int
    byte_length: int
    loop_depth: int
    complexity: int
    external_calls: tuple[str, ...]
    external_symbols: tuple[str, ...]
    is_oo_boilerplate: bool
    is_async: bool
    body_statement_count: int
    parameter_count: int
    has_annotations: bool
    opcodes: tuple[str, ...]
    n1_hash: str
    n2_hash: str
    syncmers: tuple[int, ...]
    minstrobes: tuple[int, ...]
    randstrobes: tuple[int, ...]
    wl_root_hash: str
    wl_fingerprint: str
    wl_subtree_hashes: tuple[str, ...]

    def to_dict(self) -> dict[str, Any]:
        data = asdict(self)
        for key in (
            "opcodes",
            "external_calls",
            "external_symbols",
            "syncmers",
            "minstrobes",
            "randstrobes",
            "wl_subtree_hashes",
        ):
            data[key] = list(data[key])
        return data


@dataclass(frozen=True)
class FragmentRecord:
    fragment_id: str
    parent_function_id: str
    parent_name: str
    parent_qualname: str
    file_path: str
    source: str
    start_byte: int
    end_byte: int
    start_line: int
    end_line: int
    statement_count: int
    instruction_count: int
    kind: str
    live_in: tuple[str, ...]
    live_out: tuple[str, ...]
    modified: tuple[str, ...]
    factorizable: bool
    factor_reasons: tuple[str, ...]
    opcodes: tuple[str, ...]
    n1_hash: str
    n2_hash: str
    syncmers: tuple[int, ...]
    minstrobes: tuple[int, ...]
    randstrobes: tuple[int, ...]
    wl_root_hash: str
    wl_fingerprint: str
    external_symbols: tuple[str, ...]

    def to_dict(self) -> dict[str, Any]:
        data = asdict(self)
        for key in (
            "live_in",
            "live_out",
            "modified",
            "factor_reasons",
            "opcodes",
            "syncmers",
            "minstrobes",
            "randstrobes",
            "external_symbols",
        ):
            data[key] = list(data[key])
        return data


def instruction_count(node: ast.AST) -> int:
    """Compte deterministe d'instructions AST (noeuds porteurs d'opcode)."""
    count = 0
    for child in ast.walk(node):
        if isinstance(
            child,
            (
                ast.stmt,
                ast.expr,
                ast.expr_context,
                ast.operator,
                ast.boolop,
                ast.unaryop,
                ast.cmpop,
            ),
        ):
            count += 1
    return count


def has_oo_boilerplate_markers(source: str) -> dict[str, bool]:
    """Detecte les marqueurs de prologue OO (``__init__``/``super().__init__``)."""
    try:
        tree = ast.parse(source)
    except SyntaxError:
        return {"init": False, "super_init": False}
    is_init = any(
        isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)) and node.name == "__init__"
        for node in ast.walk(tree)
    )
    super_init = False
    for node in ast.walk(tree):
        if (
            isinstance(node, ast.Call)
            and isinstance(node.func, ast.Attribute)
            and node.func.attr == "__init__"
            and isinstance(node.func.value, ast.Call)
            and isinstance(node.func.value.func, ast.Name)
            and node.func.value.func.id == "super"
        ):
            super_init = True
            break
    return {"init": is_init, "super_init": super_init}


def build_resolution_views(
    left_source: str, right_source: str, **kwargs: Any
) -> list[dict[str, Any]]:
    """Alias public des vues monotones R3,R2,R1,R0."""
    from .schema import build_resolution_views as _build

    return _build(left_source, right_source, **kwargs)


def extract_views(left_source: str, right_source: str) -> list[dict[str, Any]]:
    """Construit les 4 vues monotones R3,R2,R1,R0 pour une paire de sources."""
    return build_resolution_views(left_source, right_source)


def _augmented_reads(statement: ast.stmt) -> set[str]:
    names: set[str] = set()
    for child in ast.walk(statement):
        if isinstance(child, ast.AugAssign):
            target = child.target
            if isinstance(target, ast.Name):
                names.add(target.id)
            else:
                names.update(_loaded_names(target))
    return names


def _block_flow(
    statements: Sequence[ast.stmt],
    *,
    rest_nodes: Sequence[ast.AST],
) -> tuple[tuple[str, ...], tuple[str, ...], tuple[str, ...], tuple[str, ...]]:
    """Calcule live_in, live_out, modified et raisons de non-factorisation."""
    written: set[str] = set()
    live_in: set[str] = set()
    for stmt in statements:
        loaded = _loaded_names(stmt) | _augmented_reads(stmt)
        stored = _bound_names(stmt)
        # Toute lecture precedant une ecriture (y compris x += 1) est live-in.
        live_in.update(name for name in loaded if name not in written)
        written.update(stored)
    later_loaded: set[str] = set()
    for rest in rest_nodes:
        later_loaded.update(_loaded_names(rest))
    # Variables ecrites dans le bloc et relues apres le bloc.
    live_out = written & later_loaded
    reasons: list[str] = []
    for stmt in statements:
        for child in ast.walk(stmt):
            if isinstance(child, (ast.Return, ast.Yield, ast.YieldFrom)):
                reasons.append("return_or_yield")
            elif isinstance(child, (ast.Break, ast.Continue)):
                reasons.append("break_or_continue")
            elif isinstance(child, (ast.Global, ast.Nonlocal)):
                reasons.append("global_or_nonlocal")
            elif isinstance(child, (ast.Await, ast.AsyncFor, ast.AsyncWith)):
                reasons.append("async_control_flow")
    unique_reasons = tuple(sorted(set(reasons)))
    return (
        tuple(sorted(live_in)),
        tuple(sorted(live_out)),
        tuple(sorted(written)),
        unique_reasons,
    )


def _statement_span(index: LineByteIndex, stmts: Sequence[ast.stmt]) -> tuple[int, int]:
    start = index.span(stmts[0])[0]
    end = index.span(stmts[-1])[1]
    return start, max(start, end)


def _span_is_quasi_contiguous(source_bytes: bytes, start: int, end: int) -> bool:
    if end <= start:
        return False
    segment = source_bytes[start:end]
    for line in segment.split(b"\n")[1:-1]:
        stripped = line.strip()
        if not stripped:
            return True
        if stripped.startswith(b"#"):
            return True
    return False


def _collect_body_blocks(
    function: ast.FunctionDef | ast.AsyncFunctionDef,
) -> list[tuple[list[ast.stmt], str]]:
    """Collecte corps de boucles/branches et suites de statements contigues."""
    blocks: list[tuple[list[ast.stmt], str]] = []

    def visit(node: ast.AST) -> None:
        body = getattr(node, "body", None)
        if isinstance(body, list) and body and all(isinstance(s, ast.stmt) for s in body):
            # Corps de boucle / branche / handler / with / match case.
            if isinstance(node, (ast.For, ast.AsyncFor, ast.While)):
                blocks.append((list(body), "loop_body"))
            elif isinstance(
                node,
                (
                    ast.If,
                    ast.ExceptHandler,
                    ast.withitem,
                    ast.With,
                    ast.AsyncWith,
                    ast.Try,
                    ast.match_case,
                ),
            ):
                blocks.append((list(body), "branch_body"))
        for child in ast.iter_child_nodes(node):
            visit(child)

    visit(function)
    return blocks


def _iter_statement_lists(
    function: ast.FunctionDef | ast.AsyncFunctionDef,
) -> Iterable[list[ast.stmt]]:
    yield list(function.body)

    def visit(node: ast.AST) -> None:
        for field_name, value in ast.iter_fields(node):
            if field_name in {"body", "orelse", "finalbody"} and isinstance(value, list):
                if value and all(isinstance(item, ast.stmt) for item in value):
                    yield list(value)
                for item in value:
                    if isinstance(item, ast.AST):
                        yield from visit(item)
            elif isinstance(value, ast.AST):
                yield from visit(value)
            elif isinstance(value, list):
                for item in value:
                    if isinstance(item, ast.AST):
                        yield from visit(item)

    def visit_gen(node: ast.AST) -> Iterable[list[ast.stmt]]:
        for _field_name, value in ast.iter_fields(node):
            if (
                isinstance(value, list)
                and value
                and all(isinstance(item, ast.stmt) for item in value)
            ):
                yield list(value)
            if isinstance(value, ast.AST):
                yield from visit_gen(value)
            elif isinstance(value, list):
                for item in value:
                    if isinstance(item, ast.AST):
                        yield from visit_gen(item)

    yield from visit_gen(function)


def _iter_ast_nodes_excluding_function_body(
    function: ast.FunctionDef | ast.AsyncFunctionDef,
) -> list[ast.stmt]:
    """Retourne tous les statements de la fonction a plat pour liveness."""
    nodes: list[ast.stmt] = []
    for child in ast.walk(function):
        if isinstance(child, ast.stmt):
            nodes.append(child)
    nodes.sort(key=lambda n: (int(getattr(n, "lineno", 0)), int(getattr(n, "col_offset", 0))))
    return nodes


def extract_functions(
    source: str,
    *,
    file_path: str = "",
    repo: str = "",
    commit: str = "",
    include_fragments: bool = True,
    max_fragments_per_function: int = 512,
    fast_signatures: bool = False,
) -> list[FunctionRecord]:
    """Extrait les fonctions completes avec metadonnees et signatures."""
    try:
        tree = ast.parse(source, filename=file_path or "<source>")
    except SyntaxError:
        return []
    source_bytes = source.encode("utf-8")
    index = LineByteIndex(source_bytes)
    records: list[FunctionRecord] = []
    for function, qualname in _iter_functions(tree):
        start_byte, end_byte = index.span(function)
        fn_source = source_bytes[start_byte:end_byte].decode("utf-8", errors="replace")
        start_line = int(function.lineno)
        end_line = int(function.end_lineno or start_line)
        signature = (
            _fast_fragment_signature(function)
            if fast_signatures
            else structural_signature(function)
        )
        calls = sorted(
            {_call_symbol(child) for child in ast.walk(function) if isinstance(child, ast.Call)}
        )
        function_id = _sha256_hex(
            f"{repo}\x00{commit}\x00{file_path}\x00{qualname}\x00{start_byte}\x00{fn_source}"
        )[:32]
        has_annotations = bool(function.returns) or any(
            arg.annotation is not None
            for arg in (
                list(function.args.posonlyargs)
                + list(function.args.args)
                + list(function.args.kwonlyargs)
            )
        )
        record = FunctionRecord(
            function_id=function_id,
            name=function.name,
            qualname=qualname,
            file_path=file_path,
            source=fn_source,
            start_byte=start_byte,
            end_byte=end_byte,
            start_line=start_line,
            end_line=end_line,
            line_count=end_line - start_line + 1,
            byte_length=len(fn_source.encode("utf-8")),
            loop_depth=_loop_depth(function),
            complexity=cyclomatic_complexity(function),
            external_calls=tuple(calls),
            external_symbols=signature["external_symbols"],
            is_oo_boilerplate=is_oo_boilerplate(function),
            is_async=isinstance(function, ast.AsyncFunctionDef),
            body_statement_count=sum(isinstance(child, ast.stmt) for child in ast.walk(function)),
            parameter_count=len(function.args.posonlyargs)
            + len(function.args.args)
            + len(function.args.kwonlyargs),
            has_annotations=has_annotations,
            opcodes=signature["opcodes"],
            n1_hash=signature["n1_hash"],
            n2_hash=signature["n2_hash"],
            syncmers=signature["syncmers"],
            minstrobes=signature["minstrobes"],
            randstrobes=signature["randstrobes"],
            wl_root_hash=signature["wl"]["root_hash"],
            wl_fingerprint=signature["wl"]["wl_fingerprint"],
            wl_subtree_hashes=norm_tuple(signature["wl"]["subtree_hashes"]),
        )
        records.append(record)
    return records


def norm_tuple(values: Iterable[Any]) -> tuple[str, ...]:
    return tuple(str(value) for value in values)


def _fast_fragment_signature(node: ast.AST) -> dict[str, Any]:
    """Signature deterministe allegee (harvest massif) sans WL/strobes couteux."""
    opcodes = canonical_opcodes(node)
    joined = "|".join(opcodes)
    digest = _sha256_hex(joined)
    return {
        "opcodes": opcodes,
        "n1_hash": _sha256_hex(f"n1|{joined}"),
        "n2_hash": _sha256_hex(f"n2|{digest}"),
        "syncmers": (),
        "minstrobes": (),
        "randstrobes": (),
        "wl": {
            "root_hash": _sha256_hex(f"wl|{joined}")[:16],
            "wl_fingerprint": _sha256_hex(f"wlfp|{digest}"),
            "subtree_hashes": (),
        },
        "external_symbols": tuple(
            sorted({_call_symbol(child) for child in ast.walk(node) if isinstance(child, ast.Call)})
        ),
    }


def extract_fragments(
    source: str,
    *,
    file_path: str = "",
    repo: str = "",
    commit: str = "",
    max_fragments_per_function: int = 512,
    fast_signatures: bool = False,
) -> list[FragmentRecord]:
    """Extrait les fragments intra-fonction 2..60 statements + corps de blocs."""
    try:
        tree = ast.parse(source, filename=file_path or "<source>")
    except SyntaxError:
        return []
    source_bytes = source.encode("utf-8")
    index = LineByteIndex(source_bytes)
    fragments: list[FragmentRecord] = []
    functions = _iter_functions(tree)
    # IDs de fonctions legers: pas de recalcul de signatures completes.
    function_meta: dict[int, tuple[str, str]] = {}
    for node, qualname in functions:
        start_byte, end_byte = index.span(node)
        fn_source = source_bytes[start_byte:end_byte].decode("utf-8", errors="replace")
        function_id = _sha256_hex(
            f"{repo}\x00{commit}\x00{file_path}\x00{qualname}\x00{start_byte}\x00{fn_source}"
        )[:32]
        function_meta[id(node)] = (function_id, node.name)

    for function, qualname in functions:
        meta = function_meta.get(id(function))
        if meta is None:
            continue
        fn_record_id, fn_record_name = meta
        all_stmts = _iter_ast_nodes_excluding_function_body(function)
        candidates: list[tuple[list[ast.stmt], str]] = []
        seen_spans: set[tuple[int, int, str]] = set()

        def add_block(
            stmts: Sequence[ast.stmt],
            kind: str,
            _seen_spans: set[tuple[int, int, str]] = seen_spans,
            _candidates: list[tuple[list[ast.stmt], str]] = candidates,
        ) -> None:
            if not stmts:
                return
            if not all(isinstance(stmt, ast.stmt) for stmt in stmts):
                return
            start, end = _statement_span(index, stmts)
            key = (start, end, kind)
            if key in _seen_spans:
                return
            _seen_spans.add(key)
            _candidates.append((list(stmts), kind))

        # 1) Corps de boucles / branches.
        for block, kind in _collect_body_blocks(function):
            if 1 <= len(block) <= 60:
                add_block(block, kind)
        # 2) Suites contigues 2..60 statements par liste de statements et
        # blocs de longueur variable en instructions AST (~3..80).
        length_schedule = (2, 3, 4, 5, 6, 8, 12, 16, 24, 32, 48, 60)
        instruction_budgets = (3, 4, 5, 6, 8, 10, 12, 16, 20, 24, 32, 40, 48, 56, 64, 72, 80)
        per_stmt_instructions = {
            id(stmt): max(1, instruction_count(stmt))
            for stmt in ast.walk(function)
            if isinstance(stmt, ast.stmt)
        }
        seen_lists: set[int] = set()
        for body in _iter_statement_lists(function):
            marker = id(body)
            if marker in seen_lists or len(body) < 2:
                continue
            seen_lists.add(marker)
            n = len(body)
            if n <= 16:
                lengths = range(2, min(n, 60) + 1)
            else:
                lengths = [length for length in length_schedule if length <= min(n, 60)]
            offset_step = max(1, n // 8) if fast_signatures and n > 20 else 1
            for length in lengths:
                for offset in range(0, n - length + 1, offset_step):
                    add_block(body[offset : offset + length], "contiguous_statements")
            # Blocs quasi-contigus de longueur variable en instructions.
            if n >= 2:
                for offset in range(0, n, offset_step):
                    total_instr = 0
                    last_budget = 0
                    for end_offset in range(offset, min(n, offset + 60)):
                        stmt = body[end_offset]
                        total_instr += per_stmt_instructions.get(id(stmt), 1)
                        if total_instr > 80:
                            break
                        budget = max(
                            (b for b in instruction_budgets if b <= total_instr),
                            default=0,
                        )
                        if budget > last_budget and total_instr >= 3:
                            last_budget = budget
                            add_block(
                                body[offset : end_offset + 1],
                                "variable_instruction_block",
                            )
                        if total_instr >= 80:
                            break

        # Limite deterministe: privilegie les blocs de controle et les petits spans.
        if len(candidates) > max_fragments_per_function:
            candidates.sort(
                key=lambda item: (
                    0 if item[1] in {"loop_body", "branch_body"} else 1,
                    0 if item[1] != "variable_instruction_block" else 1,
                    len(item[0]),
                    index.span(item[0][0])[0],
                )
            )
            candidates = candidates[:max_fragments_per_function]
        for stmts, kind in candidates:
            start, end = _statement_span(index, stmts)
            if end <= start:
                continue
            if kind in {"contiguous_statements", "variable_instruction_block"} and (
                _span_is_quasi_contiguous(source_bytes, start, end)
            ):
                effective_kind = "quasi_contiguous"
            else:
                effective_kind = kind
            frag_source = source_bytes[start:end].decode("utf-8", errors="replace")
            start_line = min(int(getattr(stmt, "lineno", 1)) for stmt in stmts)
            end_line = max(
                int(getattr(stmt, "end_lineno", getattr(stmt, "lineno", 1)) or 1) for stmt in stmts
            )
            end_byte_stmt = end
            rest_nodes = [
                stmt
                for stmt in all_stmts
                if int(getattr(stmt, "lineno", 0)) > end_line
                or (
                    int(getattr(stmt, "lineno", 0)) == end_line
                    and index.span(stmt)[0] >= end_byte_stmt
                )
            ]
            live_in, live_out, modified, reasons = _block_flow(stmts, rest_nodes=rest_nodes)
            factorizable = not reasons
            # Construit un mini-noeud AST pour les signatures via un Module factice.
            synthetic = ast.Module(body=list(stmts), type_ignores=[])
            ast.fix_missing_locations(synthetic)
            sig_node = synthetic.body[0] if len(synthetic.body) == 1 else synthetic
            signature = (
                _fast_fragment_signature(sig_node)
                if fast_signatures
                else structural_signature(sig_node)
            )
            fragment_id = _sha256_hex(f"{fn_record_id}\x00{start}\x00{end}\x00{effective_kind}")[
                :32
            ]
            fragments.append(
                FragmentRecord(
                    fragment_id=fragment_id,
                    parent_function_id=fn_record_id,
                    parent_name=fn_record_name,
                    parent_qualname=qualname,
                    file_path=file_path,
                    source=frag_source,
                    start_byte=start,
                    end_byte=end,
                    start_line=start_line,
                    end_line=end_line,
                    statement_count=len(stmts),
                    instruction_count=sum(
                        per_stmt_instructions.get(id(stmt), max(1, instruction_count(stmt)))
                        for stmt in stmts
                    ),
                    kind=effective_kind,
                    live_in=live_in,
                    live_out=live_out,
                    modified=modified,
                    factorizable=factorizable,
                    factor_reasons=reasons,
                    opcodes=signature["opcodes"],
                    n1_hash=signature["n1_hash"],
                    n2_hash=signature["n2_hash"],
                    syncmers=signature["syncmers"],
                    minstrobes=signature["minstrobes"],
                    randstrobes=signature["randstrobes"],
                    wl_root_hash=signature["wl"]["root_hash"],
                    wl_fingerprint=signature["wl"]["wl_fingerprint"],
                    external_symbols=signature["external_symbols"],
                )
            )
    return fragments


def extract_source(
    source: str,
    *,
    file_path: str = "",
    repo: str = "",
    commit: str = "",
    include_fragments: bool = True,
    max_fragments_per_function: int = 512,
    fast_fragments: bool = False,
    fast_signatures: bool = False,
) -> dict[str, Any]:
    """API pratique: retourne fonctions et fragments serialisables."""
    fast_mode = bool(fast_fragments or fast_signatures)
    functions = extract_functions(
        source,
        file_path=file_path,
        repo=repo,
        commit=commit,
        include_fragments=False,
        max_fragments_per_function=max_fragments_per_function,
        fast_signatures=fast_mode,
    )
    fragments = (
        extract_fragments(
            source,
            file_path=file_path,
            repo=repo,
            commit=commit,
            max_fragments_per_function=max_fragments_per_function,
            fast_signatures=fast_mode,
        )
        if include_fragments
        else []
    )
    return {
        "functions": [item.to_dict() for item in functions],
        "fragments": [item.to_dict() for item in fragments],
    }


def extract_file(
    path: str | Path,
    *,
    file_path: str | None = None,
    repo: str = "",
    commit: str = "",
    include_fragments: bool = True,
) -> dict[str, Any]:
    """Lit un fichier UTF-8 et extrait fonctions/fragments."""
    source_path = Path(path)
    try:
        source = source_path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError):
        return {"functions": [], "fragments": [], "error": "lecture_impossible"}
    return extract_source(
        source,
        file_path=file_path or str(source_path),
        repo=repo,
        commit=commit,
        include_fragments=include_fragments,
    )


def degradation_chain(
    source: str,
    *,
    levels: Sequence[int] = RESOLUTION_LEVELS,
) -> dict[int, dict[str, Any]]:
    """Retourne la serie R3 -> R2 -> R1 -> R0 avec description des masquages."""
    chain: dict[int, dict[str, Any]] = {}
    descriptions = {
        3: ("aucun",),  # R3 original
        2: ("types_annotations",),
        1: ("types_annotations", "appels_builtins_dynamiques"),
        0: ("types_annotations", "appels_builtins_dynamiques", "imports_noms_dynamiques"),
    }
    for level in levels:
        if level not in RESOLUTION_LEVELS:
            raise MutatorError(f"Niveau de resolution invalide: {level!r}")
        text = degrade_source(source, int(level))
        try:
            parsed = ast.parse(text)
            fn_nodes = [
                node
                for node in ast.walk(parsed)
                if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
            ]
            fn_name = fn_nodes[0].name if fn_nodes else None
        except SyntaxError:
            fn_name = None
        chain[int(level)] = {
            "level": int(level),
            "label": f"R{int(level)}",
            "source": text,
            "function_name": fn_name,
            "masked": list(descriptions[int(level)]),
            "has_annotations": bool(
                fn_nodes
                and (
                    fn_nodes[0].returns is not None
                    or any(
                        arg.annotation is not None
                        for arg in (
                            list(fn_nodes[0].args.posonlyargs)
                            + list(fn_nodes[0].args.args)
                            + list(fn_nodes[0].args.kwonlyargs)
                        )
                    )
                )
            ),
            "uses_dynamic_builtins": "__dyn_builtins" in text or "__import__" in text,
        }
    return chain


def opcode_distance(left: Sequence[str], right: Sequence[str]) -> float:
    """Distance de Jaccard sur les 3-grammes d'opcodes (robuste Type-2)."""

    def grams(tokens: Sequence[str]) -> set[tuple[str, ...]]:
        if len(tokens) < 3:
            return {tuple(tokens)} if tokens else set()
        return {tuple(tokens[i : i + 3]) for i in range(len(tokens) - 2)}

    left_grams = grams(left)
    right_grams = grams(right)
    if not left_grams and not right_grams:
        return 0.0
    union = left_grams | right_grams
    return 1.0 - (len(left_grams & right_grams) / len(union)) if union else 1.0
