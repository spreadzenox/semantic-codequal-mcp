"""Representations structurees riches par module, fonction et fragment.

Chaque representation est un document JSON canonique deterministe, stocke une
seule fois comme blob adresse par SHA-256 (puis packe en Zstd par le writer de
shards). Aucun padding artificiel n'est ajoute : toutes les tailles proviennent
de structures AST reelles (AST, CFG, DFG, PDG, graphes de boucles,
allocations et cout statique, annotations de signature, liveness).
"""

from __future__ import annotations

import ast
import textwrap
from collections.abc import Mapping, Sequence
from typing import Any

from .fragment_extractor import (
    LineByteIndex,
    canonical_opcodes,
    instruction_count,
    is_oo_boilerplate,
)
from .schema import canonical_json, sha256_bytes, sha256_text

REPR_SCHEMA_VERSION = "sci_repr/v2"


def _span_of(index: LineByteIndex, node: ast.AST | None) -> list[int] | None:
    if node is None:
        return None
    start, end = index.span(node)
    return [int(start), int(end)]


def _line_span(node: ast.AST | None) -> list[int] | None:
    if node is None:
        return None
    return [
        int(getattr(node, "lineno", 0) or 0),
        int(getattr(node, "end_lineno", getattr(node, "lineno", 0)) or 0),
    ]


def _defs_uses(node: ast.AST) -> tuple[list[str], list[str]]:
    defs: set[str] = set()
    uses: set[str] = set()
    for child in ast.walk(node):
        if isinstance(child, ast.Name):
            if isinstance(child.ctx, (ast.Store, ast.Del)):
                defs.add(child.id)
            elif isinstance(child.ctx, ast.Load):
                uses.add(child.id)
        elif isinstance(child, (ast.Import, ast.ImportFrom)):
            for alias in child.names:
                defs.add((alias.asname or alias.name).split(".")[0])
        elif isinstance(child, ast.arg):
            defs.add(child.arg)
    return sorted(defs), sorted(uses - defs)


def _stmt_summary(index: LineByteIndex, stmt: ast.stmt) -> dict[str, Any]:
    defs, uses = _defs_uses(stmt)
    return {
        "kind": type(stmt).__name__,
        "span": _span_of(index, stmt),
        "lines": _line_span(stmt),
        "defs": defs[:32],
        "uses": uses[:32],
        "opcodes": list(canonical_opcodes(stmt))[:48],
    }


def _calls_in(node: ast.AST) -> list[str]:
    calls: set[str] = set()
    for child in ast.walk(node):
        if not isinstance(child, ast.Call):
            continue
        func = child.func
        if isinstance(func, ast.Name):
            calls.add(func.id)
        elif isinstance(func, ast.Attribute):
            base = func.value
            if isinstance(base, ast.Name):
                calls.add(f"{base.id}.{func.attr}")
            else:
                calls.add(func.attr)
    return sorted(calls)


def _build_cfg(
    function: ast.FunctionDef | ast.AsyncFunctionDef, index: LineByteIndex
) -> dict[str, Any]:
    blocks: list[dict[str, Any]] = []
    edges: list[list[Any]] = []

    def new_block(
        kind: str, node: ast.AST | None = None, statements: Sequence[ast.stmt] = ()
    ) -> int:
        block_id = len(blocks)
        block = {
            "id": block_id,
            "kind": kind,
            "span": _span_of(index, node),
            "lines": _line_span(node),
            "statements": [_stmt_summary(index, stmt) for stmt in statements][:64],
            "succ": [],
        }
        blocks.append(block)
        return block_id

    def add_edge(src: int, dst: int, label: str) -> None:
        if src == dst or src < 0 or dst < 0:
            return
        edges.append([src, dst, label])
        if dst not in blocks[src]["succ"]:
            blocks[src]["succ"].append(dst)

    def walk_stmts(
        statements: Sequence[ast.stmt],
        current: int,
        *,
        break_target: int | None = None,
        continue_target: int | None = None,
    ) -> int:
        for stmt in statements:
            if isinstance(stmt, ast.If):
                cond = new_block("branch", stmt, [stmt])
                add_edge(current, cond, "next")
                body_entry = new_block("block", stmt)
                add_edge(cond, body_entry, "true")
                body_exit = walk_stmts(stmt.body, body_entry)
                else_entry = new_block("block", stmt)
                add_edge(cond, else_entry, "false")
                else_exit = walk_stmts(stmt.orelse, else_entry) if stmt.orelse else else_entry
                join = new_block("join", stmt)
                add_edge(body_exit, join, "next")
                add_edge(else_exit, join, "next")
                current = join
            elif isinstance(stmt, (ast.For, ast.AsyncFor, ast.While)):
                header = new_block("loop_header", stmt, [stmt])
                add_edge(current, header, "next")
                body_entry = new_block("loop_body", stmt)
                add_edge(header, body_entry, "loop_enter")
                body_exit = walk_stmts(
                    stmt.body,
                    body_entry,
                    break_target=header,
                    continue_target=header,
                )
                add_edge(body_exit, header, "loop_back")
                exit_block = new_block("loop_exit", stmt)
                add_edge(header, exit_block, "loop_exit")
                if stmt.orelse:
                    else_exit = walk_stmts(stmt.orelse, exit_block)
                    exit_block = else_exit
                current = exit_block
            elif isinstance(stmt, (ast.Break, ast.Continue)):
                target = break_target if isinstance(stmt, ast.Break) else continue_target
                add_edge(current, target if target is not None else 0, type(stmt).__name__.lower())
                current = new_block("unreachable", stmt)
            elif isinstance(stmt, ast.Return):
                ret = new_block("return", stmt, [stmt])
                add_edge(current, ret, "next")
                current = new_block("block", stmt)
            elif isinstance(stmt, (ast.Try, ast.With, ast.AsyncWith, ast.Match)):
                kind = type(stmt).__name__.lower()
                entry = new_block(kind, stmt, [stmt])
                add_edge(current, entry, "next")
                body_stmts = getattr(stmt, "body", [])
                exit_node = walk_stmts(body_stmts, entry)
                for handler in getattr(stmt, "handlers", []) or []:
                    handler_entry = new_block("handler", handler)
                    add_edge(entry, handler_entry, "exception")
                    walk_stmts(handler.body, handler_entry)
                current = exit_node
            else:
                simple = new_block("block", stmt, [stmt])
                add_edge(current, simple, "next")
                current = simple
        return current

    entry = new_block("entry", function)
    exit_block = walk_stmts(function.body, entry)
    synthetic_exit = new_block("exit", function)
    add_edge(exit_block, synthetic_exit, "next")
    return {
        "entry": entry,
        "exit": synthetic_exit,
        "blocks": blocks,
        "edges": edges,
        "block_count": len(blocks),
        "edge_count": len(edges),
    }


def _build_dfg(
    function: ast.FunctionDef | ast.AsyncFunctionDef, index: LineByteIndex
) -> dict[str, Any]:
    latest_def: dict[str, dict[str, Any]] = {}
    edges: list[dict[str, Any]] = []
    ordered_nodes: list[tuple[int, int, ast.AST]] = []
    for child in ast.walk(function):
        if isinstance(child, (ast.Name, ast.arg)):
            lineno = int(getattr(child, "lineno", 0) or 0)
            col = int(getattr(child, "col_offset", 0) or 0)
            ordered_nodes.append((lineno, col, child))
    ordered_nodes.sort(key=lambda item: (item[0], item[1], type(item[2]).__name__))
    defs_count = 0
    uses_count = 0
    for _lineno, _col, node in ordered_nodes:
        if isinstance(node, ast.arg):
            name = node.arg
            pos = {
                "byte": _span_of(index, node)[0] if _span_of(index, node) else 0,
                "line": int(getattr(node, "lineno", 0) or 0),
                "node": "arg",
            }
            latest_def[name] = pos
            defs_count += 1
        elif isinstance(node, ast.Name):
            if isinstance(node.ctx, (ast.Store, ast.Del)):
                pos = {
                    "byte": (_span_of(index, node) or [0, 0])[0],
                    "line": int(getattr(node, "lineno", 0) or 0),
                    "node": type(node.ctx).__name__,
                }
                latest_def[node.id] = pos
                defs_count += 1
            elif isinstance(node.ctx, ast.Load):
                uses_count += 1
                definer = latest_def.get(node.id)
                if definer is not None:
                    use_span = _span_of(index, node) or [0, 0]
                    edges.append(
                        {
                            "var": node.id,
                            "def_byte": definer["byte"],
                            "def_line": definer["line"],
                            "def_node": definer["node"],
                            "use_byte": use_span[0],
                            "use_line": int(getattr(node, "lineno", 0) or 0),
                        }
                    )
    return {
        "edges": edges[:2048],
        "edge_count": len(edges),
        "defs": defs_count,
        "uses": uses_count,
        "variables": sorted(latest_def),
    }


def _build_pdg(
    function: ast.FunctionDef | ast.AsyncFunctionDef,
    index: LineByteIndex,
    dfg: Mapping[str, Any],
) -> dict[str, Any]:
    edges: list[dict[str, Any]] = []
    for edge in dfg.get("edges") or []:
        if isinstance(edge, Mapping):
            edges.append(
                {
                    "kind": "data",
                    "src": edge.get("def_byte"),
                    "dst": edge.get("use_byte"),
                    "var": edge.get("var"),
                }
            )
    control_edges = 0

    def walk_control(node: ast.AST, controller: ast.AST) -> None:
        nonlocal control_edges
        for child in ast.iter_child_nodes(node):
            if isinstance(child, ast.stmt):
                span_src = _span_of(index, controller) or [0, 0]
                span_dst = _span_of(index, child) or [0, 0]
                if control_edges < 1024:
                    edges.append(
                        {
                            "kind": "control",
                            "controller": type(controller).__name__,
                            "src": span_src[0],
                            "dst": span_dst[0],
                        }
                    )
                control_edges += 1
            if isinstance(
                child,
                (
                    ast.If,
                    ast.For,
                    ast.AsyncFor,
                    ast.While,
                    ast.Try,
                    ast.With,
                    ast.AsyncWith,
                    ast.Match,
                ),
            ):
                walk_control(child, child)
            elif isinstance(child, ast.AST):
                walk_control(child, controller)

    for node in ast.walk(function):
        if isinstance(node, (ast.If, ast.For, ast.AsyncFor, ast.While)):
            walk_control(node, node)
    return {
        "nodes": len(edges) + 1,
        "edges": edges[:4096],
        "edge_count": len(edges),
        "data_edges": len(dfg.get("edges") or []),
        "control_edges": control_edges,
    }


def _build_loops(
    function: ast.FunctionDef | ast.AsyncFunctionDef, index: LineByteIndex
) -> tuple[list[dict[str, Any]], int]:
    loops: list[dict[str, Any]] = []

    def visit(node: ast.AST, depth: int) -> None:
        for child in ast.iter_child_nodes(node):
            if isinstance(child, (ast.For, ast.AsyncFor, ast.While)):
                span = _span_of(index, child) or [0, 0]
                body_statements = list(child.body)
                loops.append(
                    {
                        "kind": type(child).__name__,
                        "depth": depth + 1,
                        "span": span,
                        "lines": _line_span(child),
                        "body_statements": len(body_statements),
                        "opcodes": list(canonical_opcodes(child))[:64],
                        "has_break": any(isinstance(n, ast.Break) for n in ast.walk(child)),
                        "has_continue": any(isinstance(n, ast.Continue) for n in ast.walk(child)),
                    }
                )
                visit(child, depth + 1)
            else:
                visit(child, depth)

    visit(function, 0)
    max_depth = max((int(loop["depth"]) for loop in loops), default=0)
    return loops, max_depth


_ALLOC_CALLS = frozenset(
    {
        "list",
        "dict",
        "set",
        "frozenset",
        "tuple",
        "bytearray",
        "bytes",
        "str",
        "range",
        "zip",
        "enumerate",
        "map",
        "filter",
        "sorted",
        "reversed",
    }
)


def _build_allocations_and_cost(
    function: ast.FunctionDef | ast.AsyncFunctionDef,
    index: LineByteIndex,
    loops: Sequence[Mapping[str, Any]],
) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    loop_by_node_line = {
        (int(loop["span"][0]), int(loop["span"][1])): int(loop["depth"]) for loop in loops
    }
    allocations: list[dict[str, Any]] = []
    cost_nodes: list[dict[str, Any]] = []
    call_count = 0
    for node in ast.walk(function):
        span = _span_of(index, node) or [0, 0]
        depth = 0
        for (start, end), loop_depth in loop_by_node_line.items():
            if start <= span[0] < end:
                depth = max(depth, loop_depth)
        if isinstance(node, ast.Call):
            call_count += 1
            func = node.func
            name = (
                func.id
                if isinstance(func, ast.Name)
                else func.attr
                if isinstance(func, ast.Attribute)
                else "call"
            )
            if name in _ALLOC_CALLS:
                allocations.append(
                    {
                        "kind": "container_or_sequence",
                        "call": name,
                        "span": span,
                        "loop_depth": depth,
                        "arg_count": len(node.args) + len(node.keywords),
                    }
                )
            if depth > 0 or name in _ALLOC_CALLS:
                cost_nodes.append(
                    {
                        "kind": "call",
                        "name": name,
                        "span": span,
                        "loop_depth": depth,
                        "amplification": 2 ** min(depth, 12),
                    }
                )
        elif isinstance(node, (ast.ListComp, ast.SetComp, ast.DictComp, ast.GeneratorExp)):
            allocations.append(
                {
                    "kind": type(node).__name__,
                    "span": span,
                    "loop_depth": max(1, depth + 1),
                    "generators": len(node.generators),
                }
            )
        elif isinstance(node, ast.BinOp) and isinstance(node.op, (ast.Add, ast.Mult)):
            allocations.append(
                {
                    "kind": "binop_materialization",
                    "op": type(node.op).__name__,
                    "span": span,
                    "loop_depth": depth,
                }
            )
        elif isinstance(node, ast.Subscript) and isinstance(node.slice, ast.Slice):
            allocations.append(
                {
                    "kind": "slice_copy",
                    "span": span,
                    "loop_depth": depth,
                }
            )
    for loop in loops:
        cost_nodes.append(
            {
                "kind": "loop",
                "syntax": loop["kind"],
                "span": loop["span"],
                "loop_depth": loop["depth"],
                "amplification": 2 ** min(int(loop["depth"]), 12),
            }
        )
    cost_graph = {
        "nodes": cost_nodes[:512],
        "node_count": len(cost_nodes),
        "call_count": call_count,
        "allocation_count": len(allocations),
        "max_loop_depth": max((int(loop["depth"]) for loop in loops), default=0),
        "symbolic_work_terms": [
            {
                "loop_depth": int(loop["depth"]),
                "magnitude": 2 ** min(int(loop["depth"]), 12),
                "span": loop["span"],
            }
            for loop in loops
        ][:64],
    }
    return allocations[:512], cost_graph


def _signature_annotations(function: ast.FunctionDef | ast.AsyncFunctionDef) -> dict[str, Any]:
    args = (
        list(function.args.posonlyargs) + list(function.args.args) + list(function.args.kwonlyargs)
    )
    return {
        "name": function.name,
        "async": isinstance(function, ast.AsyncFunctionDef),
        "args": [
            {
                "name": arg.arg,
                "annotation": ast.unparse(arg.annotation) if arg.annotation is not None else None,
            }
            for arg in args
        ],
        "defaults": [ast.unparse(item) for item in function.args.defaults],
        "kw_defaults": [
            ast.unparse(item) if item is not None else None for item in function.args.kw_defaults
        ],
        "returns": ast.unparse(function.returns) if function.returns is not None else None,
        "decorators": [ast.unparse(item) for item in function.decorator_list],
        "docstring": ast.get_docstring(function) or "",
    }


def analyze_function(
    source: str,
    *,
    name: str,
    qualname: str = "",
    file_path: str = "",
    metadata: Mapping[str, Any] | None = None,
) -> str:
    """Construit le JSON canonique d'analyse riche d'une fonction."""
    meta = dict(metadata or {})
    source_bytes = source.encode("utf-8")
    source_sha = sha256_bytes(source_bytes)
    base: dict[str, Any] = {
        "schema": f"{REPR_SCHEMA_VERSION}/function",
        "kind": "function",
        "name": name,
        "qualname": qualname or name,
        "file_path": file_path,
        "source_sha": source_sha,
        "source_bytes": len(source_bytes),
        "instruction_count": 0,
        "views_levels": ["R3", "R2", "R1", "R0"],
    }
    try:
        tree = ast.parse(source)
    except SyntaxError:
        base["parse_error"] = True
        base["ast"] = ""
        return canonical_json(base)
    base["instruction_count"] = instruction_count(tree)
    function = next(
        (
            node
            for node in ast.walk(tree)
            if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
        ),
        None,
    )
    if function is None:
        base["ast"] = ast.dump(tree, include_attributes=False)
        base["parse_error"] = "no_function"
        return canonical_json(base)
    index = LineByteIndex(source_bytes)
    opcodes = list(canonical_opcodes(tree))
    statement_count = sum(1 for child in ast.walk(function) if isinstance(child, ast.stmt))
    large_function = len(source_bytes) > 12_000 or statement_count > 400
    loops, max_loop_depth = _build_loops(function, index)
    if large_function:
        cfg = {
            "entry": 0,
            "exit": 0,
            "blocks": [],
            "edges": [],
            "block_count": 0,
            "edge_count": 0,
            "deferred": "large_function",
        }
        dfg = {"edges": [], "edge_count": 0, "defs": 0, "uses": 0, "variables": []}
        pdg = {
            "nodes": 1,
            "edges": [],
            "edge_count": 0,
            "data_edges": 0,
            "control_edges": 0,
            "deferred": "large_function",
        }
        allocations, cost_graph = (
            [],
            {
                "nodes": [],
                "node_count": 0,
                "call_count": 0,
                "allocation_count": 0,
                "max_loop_depth": max_loop_depth,
                "symbolic_work_terms": [],
                "deferred": "large_function",
            },
        )
    else:
        cfg = _build_cfg(function, index)
        dfg = _build_dfg(function, index)
        pdg = _build_pdg(function, index, dfg)
        allocations, cost_graph = _build_allocations_and_cost(function, index, loops)
    sig = _signature_annotations(function)
    annotations = {
        "signature": sig,
        "function_name": function.name,
        "qualname": qualname or function.name,
        "is_async": isinstance(function, ast.AsyncFunctionDef),
        "is_oo_boilerplate": is_oo_boilerplate(function),
        "parameter_count": len(sig["args"]),
        "returns_annotation": sig["returns"],
        "has_annotations": bool(
            sig["returns"] or any(arg["annotation"] is not None for arg in sig["args"])
        ),
        "docstring": sig["docstring"],
        "calls": _calls_in(function),
        "external_symbols": list(meta.get("external_symbols") or []),
    }
    metrics = {
        "line_count": int(getattr(function, "end_lineno", 0) or 0)
        - int(getattr(function, "lineno", 0) or 0)
        + 1,
        "statement_count": statement_count,
        "loop_depth": max_loop_depth,
        "complexity": meta.get("complexity"),
        "opcode_count": len(opcodes),
    }
    hashes = {
        "n1_hash": meta.get("n1_hash"),
        "n2_hash": meta.get("n2_hash"),
        "wl_root_hash": meta.get("wl_root_hash"),
        "wl_fingerprint": meta.get("wl_fingerprint"),
        "syncmers": list(meta.get("syncmers") or [])[:64],
        "minstrobes": list(meta.get("minstrobes") or [])[:64],
        "randstrobes": list(meta.get("randstrobes") or [])[:64],
    }
    ir = {
        **base,
        "ast": ast.dump(tree, include_attributes=False),
        "opcodes": opcodes,
        "hashes": hashes,
        "metrics": metrics,
        "annotations": annotations,
        "cfg": cfg,
        "dfg": dfg,
        "pdg": pdg,
        "loops": loops,
        "allocations": allocations,
        "cost_graph": cost_graph,
    }
    return canonical_json(ir)


def _dedent_continuation(source: str) -> str:
    lines = source.splitlines()
    if not lines:
        return source
    first = lines[0]
    rest = lines[1:]
    indents = [len(line) - len(line.lstrip(" ")) for line in rest if line.strip()]
    base = min(indents) if indents else 0
    fixed = [first]
    for line in rest:
        fixed.append(line[base:] if line.strip() else line)
    return "\n".join(fixed)


def _parse_fragment_block(source: str) -> ast.Module | None:
    normalized = _dedent_continuation(source)
    candidates = [
        normalized,
        textwrap.dedent(normalized),
        "def _fragment_host():\n" + textwrap.indent(textwrap.dedent(normalized), "    "),
        "def _fragment_host():\n" + textwrap.indent(normalized, "    "),
    ]
    for candidate in candidates:
        try:
            return ast.parse(candidate)
        except SyntaxError:
            continue
    return None


def analyze_fragment(fragment: Mapping[str, Any], *, file_path: str = "") -> str:
    """Construit le JSON canonique d'analyse d'un fragment intra-fonction."""
    source = str(fragment.get("source") or "")
    source_bytes = source.encode("utf-8")
    source_sha = sha256_bytes(source_bytes)
    tree = _parse_fragment_block(source)
    ast_dump = ast.dump(tree, include_attributes=False) if tree is not None else ""
    index = LineByteIndex(source_bytes)
    cfg: dict[str, Any] = {"block_count": 0, "edge_count": 0, "blocks": [], "edges": []}
    dfg: dict[str, Any] = {"edge_count": 0, "edges": []}
    loops: list[dict[str, Any]] = []
    allocations: list[dict[str, Any]] = []
    cost_graph: dict[str, Any] = {"node_count": 0, "nodes": [], "allocation_count": 0}
    if tree is not None and len(source_bytes) <= 6000:
        host = next(
            (
                node
                for node in ast.walk(tree)
                if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
            ),
            None,
        )
        if host is not None:
            host_cfg = _build_cfg(host, index)
            cfg = {
                "block_count": host_cfg["block_count"],
                "edge_count": host_cfg["edge_count"],
                "blocks": host_cfg["blocks"][:64],
                "edges": host_cfg["edges"][:256],
            }
            host_dfg = _build_dfg(host, index)
            dfg = {"edge_count": host_dfg["edge_count"], "edges": host_dfg["edges"][:512]}
            loops, _depth = _build_loops(host, index)
            allocations, cost_graph = _build_allocations_and_cost(host, index, loops)
    payload = {
        "schema": f"{REPR_SCHEMA_VERSION}/fragment",
        "kind": "fragment",
        "file_path": file_path or str(fragment.get("file_path") or ""),
        "source_sha": source_sha,
        "source_bytes": len(source_bytes),
        "fragment_id": fragment.get("fragment_id"),
        "parent_function_id": fragment.get("parent_function_id"),
        "parent_name": fragment.get("parent_name"),
        "span": [fragment.get("start_byte"), fragment.get("end_byte")],
        "line_span": [fragment.get("start_line"), fragment.get("end_line")],
        "fragment_kind": fragment.get("kind"),
        "statement_count": fragment.get("statement_count"),
        "instruction_count": fragment.get("instruction_count"),
        "live_in": list(fragment.get("live_in") or []),
        "live_out": list(fragment.get("live_out") or []),
        "modified": list(fragment.get("modified") or []),
        "factorizable": bool(fragment.get("factorizable")),
        "factor_reasons": list(fragment.get("factor_reasons") or []),
        "opcodes": list(fragment.get("opcodes") or []),
        "hashes": {
            "n1_hash": fragment.get("n1_hash"),
            "n2_hash": fragment.get("n2_hash"),
            "wl_root_hash": fragment.get("wl_root_hash"),
            "wl_fingerprint": fragment.get("wl_fingerprint"),
            "syncmers": list(fragment.get("syncmers") or [])[:64],
            "minstrobes": list(fragment.get("minstrobes") or [])[:64],
            "randstrobes": list(fragment.get("randstrobes") or [])[:64],
        },
        "external_symbols": list(fragment.get("external_symbols") or []),
        "ast": ast_dump,
        "cfg": cfg,
        "dfg": dfg,
        "loops": loops[:64],
        "allocations": allocations[:128],
        "cost_graph": cost_graph,
        "views_levels": ["R3", "R2", "R1", "R0"],
    }
    return canonical_json(payload)


def analyze_module(
    *,
    file_path: str,
    source: str,
    functions: Sequence[Mapping[str, Any]],
    fragments: Sequence[Mapping[str, Any]],
) -> str:
    """Construit le JSON canonique d'analyse d'un module Python."""
    source_bytes = source.encode("utf-8")
    try:
        tree = ast.parse(source)
    except SyntaxError:
        tree = ast.Module(body=[], type_ignores=[])
    imports: list[str] = []
    constants: list[str] = []
    classes: list[str] = []
    call_graph: dict[str, list[str]] = {}
    for node in tree.body:
        if isinstance(node, ast.Import):
            imports.extend(alias.name for alias in node.names)
        elif isinstance(node, ast.ImportFrom):
            imports.append(
                f"{'.' * int(node.level)}{node.module or ''}:"
                + ",".join(alias.name for alias in node.names)
            )
        elif isinstance(node, ast.ClassDef):
            classes.append(node.name)
        elif isinstance(node, (ast.Assign, ast.AnnAssign)):
            targets = node.targets if isinstance(node, ast.Assign) else [node.target]
            for target in targets:
                if isinstance(target, ast.Name):
                    constants.append(target.id)
        elif isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            call_graph[node.name] = _calls_in(node)
    functions_meta = [
        {
            "name": fn.get("name"),
            "qualname": fn.get("qualname"),
            "function_id": fn.get("function_id"),
            "start_byte": fn.get("start_byte"),
            "end_byte": fn.get("end_byte"),
            "line_count": fn.get("line_count"),
            "loop_depth": fn.get("loop_depth"),
            "complexity": fn.get("complexity"),
            "n1_hash": fn.get("n1_hash"),
            "n2_hash": fn.get("n2_hash"),
            "wl_fingerprint": fn.get("wl_fingerprint"),
        }
        for fn in functions
    ]
    fragments_meta = [
        {
            "fragment_id": frag.get("fragment_id"),
            "parent_name": frag.get("parent_name"),
            "start_byte": frag.get("start_byte"),
            "end_byte": frag.get("end_byte"),
            "statement_count": frag.get("statement_count"),
            "instruction_count": frag.get("instruction_count"),
            "factorizable": frag.get("factorizable"),
            "kind": frag.get("kind"),
        }
        for frag in fragments
    ]
    payload = {
        "schema": f"{REPR_SCHEMA_VERSION}/module",
        "kind": "module",
        "file_path": file_path,
        "source_sha": sha256_bytes(source_bytes),
        "source_bytes": len(source_bytes),
        "line_count": len(source.splitlines()),
        "ast": ast.dump(tree, include_attributes=False),
        "opcodes": list(canonical_opcodes(tree)),
        "imports": sorted(set(imports)),
        "classes": classes,
        "module_constants": sorted(set(constants)),
        "call_graph": call_graph,
        "functions": functions_meta,
        "function_count": len(functions_meta),
        "fragments": fragments_meta,
        "fragment_count": len(fragments_meta),
        "views_levels": ["R3", "R2", "R1", "R0"],
    }
    return canonical_json(payload)


def analysis_blobs(
    *,
    file_path: str,
    source: str,
    functions: Sequence[Mapping[str, Any]],
    fragments: Sequence[Mapping[str, Any]],
) -> tuple[dict[str, str], dict[str, Any]]:
    """Retourne les blobs uniques (sha -> texte) et statistiques par module."""
    blobs: dict[str, str] = {}
    stats = {
        "modules": 0,
        "functions": 0,
        "fragments": 0,
        "analysis_blobs": 0,
        "analysis_logical_bytes": 0,
    }

    def add(content: str) -> str:
        data = content.encode("utf-8")
        sha = sha256_bytes(data)
        if sha not in blobs:
            blobs[sha] = content
        return sha

    add(source)
    stats["modules"] += 1
    module_blob = analyze_module(
        file_path=file_path,
        source=source,
        functions=functions,
        fragments=fragments,
    )
    add(module_blob)
    seen_function_sources: set[str] = set()
    for fn in functions:
        fn_source = str(fn.get("source") or "")
        if not fn_source.strip():
            continue
        fn_sha = sha256_text(fn_source)
        if fn_sha in seen_function_sources:
            continue
        seen_function_sources.add(fn_sha)
        add(fn_source)
        ir = analyze_function(
            fn_source,
            name=str(fn.get("name") or "f"),
            qualname=str(fn.get("qualname") or ""),
            file_path=file_path,
            metadata=fn,
        )
        add(ir)
        stats["functions"] += 1
    seen_fragment_sources: set[str] = set()
    for frag in fragments:
        frag_source = str(frag.get("source") or "")
        if not frag_source.strip():
            continue
        frag_sha = sha256_text(frag_source)
        if frag_sha in seen_fragment_sources:
            continue
        seen_fragment_sources.add(frag_sha)
        add(frag_source)
        add(analyze_fragment(frag, file_path=file_path))
        stats["fragments"] += 1
    stats["analysis_blobs"] = len(blobs)
    stats["analysis_logical_bytes"] = sum(len(text.encode("utf-8")) for text in blobs.values())
    return blobs, stats


__all__ = [
    "REPR_SCHEMA_VERSION",
    "analysis_blobs",
    "analyze_fragment",
    "analyze_function",
    "analyze_module",
]
