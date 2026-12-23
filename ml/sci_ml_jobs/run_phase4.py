"""Orchestrateur Phase 4: features -> BLOSUM -> B4 -> train/export -> ablation.

Tout le pipeline CPU tourne hors ligne avec la bibliotheque standard (0 $ GPU).
Les etapes GPU passent exclusivement par ``remote_modal`` et restent en
``--dry-run`` sauf demande explicite ``--execute-real --spend-limit-usd 0``.
"""

from __future__ import annotations

import argparse
import ast
import hashlib
import io
import json
import math
import os
import struct
import sys
import tempfile
import tokenize
import zipfile
from collections import Counter
from collections.abc import Mapping, Sequence
from datetime import UTC, datetime
from difflib import SequenceMatcher
from pathlib import Path
from typing import Any

from sci_bench import baselines
from sci_bench.metrics import (
    COST_CLASSES,
    binary_metrics,
    brier_score,
    cost_metrics,
    cost_rank_correlations,
    degradation_r3_to_r0,
    ece,
    kendall_tau_b,
    label_to_binary,
    normalize_cost_class,
    optimal_false_positive_rate,
    spearman_correlation,
)

from . import export, fit_blosum, train_cost, train_pair
from .budget import BudgetError
from .campaign import CampaignError
from .embed import MODEL_ID, MODEL_REVISION
from .manifest import sha256_file, verify_manifest
from .remote_modal import (
    DEFAULT_PILOT_B4_CAP_USD,
    EMBED_MAX_TIMEOUT_S,
    TRAIN_MAX_TIMEOUT_S,
    execute_modal_embed_b4,
    execute_modal_train_bundle,
)

SCHEMA_FEATURES = "sci-phase4-features/1"
SCHEMA_TRAIN_PACK = "sci-phase4-train-pack/1"
SCHEMA_ABLATION = "sci-phase4-ablation/1"
LABEL_ORDER: tuple[str, ...] = ("A", "B", "C", "D", "E", "F")
LABEL_INDEX: dict[str, int] = {label: index for index, label in enumerate(LABEL_ORDER)}
VALIDATION_SUBSPLITS: tuple[str, ...] = (
    "tune",
    "calib_temp",
    "calib_conformal",
    "audit",
)
PAIR_FEATURE_DIM = 328
PROJECTED_DIM = 128
BLAST_OFFSET = 264
IR_OFFSET = 280
QUALITY_OFFSET = 304
SITE_DIM = 32
CONTEXT_DIM = 8
EMBEDDING_DIM = 768
DEFAULT_SEED = 42
ALPHA_DEFAULT = 0.05
TAU_DEFAULT = 0.90
MAX_F_DEFAULT = 0.20
SPLIT_STATES: tuple[str, ...] = ("train", "validation", "test", "quarantined")

_NPY_FORMATS: dict[str, tuple[str, str]] = {
    "<f4": ("f", "float"),
    "<f2": ("e", "float"),
    "<f8": ("d", "float"),
    "<i4": ("i", "int"),
    "<i8": ("q", "int"),
    "|u1": ("B", "int"),
    "<u4": ("I", "int"),
    "<u8": ("Q", "int"),
}
_AST_OPCODES: dict[type[ast.AST], str] = {
    ast.Call: "py.call",
    ast.If: "py.branch",
    ast.For: "py.branch",
    ast.AsyncFor: "py.branch",
    ast.While: "py.branch",
    ast.IfExp: "py.branch",
    ast.Return: "py.return",
    ast.Raise: "py.raise",
    ast.Yield: "py.yield",
    ast.YieldFrom: "py.yield_from",
    ast.BinOp: "py.binary_operator",
    ast.BoolOp: "py.boolean_operator",
    ast.Compare: "py.comparison_operator",
    ast.UnaryOp: "py.unary_operator",
    ast.Assign: "py.store_local",
    ast.AugAssign: "py.store_local",
    ast.AnnAssign: "py.store_local",
    ast.Name: "py.name",
    ast.Constant: "py.literal",
    ast.FunctionDef: "py.function.define",
    ast.AsyncFunctionDef: "py.async_function.define",
    ast.ClassDef: "py.class.define",
    ast.Await: "py.await",
    ast.Subscript: "py.subscript",
    ast.ListComp: "py.comprehension",
    ast.SetComp: "py.comprehension",
    ast.DictComp: "py.comprehension",
    ast.GeneratorExp: "py.comprehension",
    ast.Lambda: "py.lambda",
    ast.Import: "py.import",
    ast.ImportFrom: "py.import",
    ast.With: "py.with.enter",
    ast.AsyncWith: "py.with.enter",
    ast.Try: "py.branch",
    ast.Break: "py.break",
    ast.Continue: "py.continue",
    ast.Pass: "py.pass",
    ast.Delete: "py.delete_name",
    ast.Attribute: "py.getattr_opaque",
}
_OP_SYMBOLS: dict[type[ast.AST], str] = {
    ast.Add: "py.operator.+",
    ast.Sub: "py.operator.-",
    ast.Mult: "py.operator.*",
    ast.Div: "py.operator./",
    ast.FloorDiv: "py.operator.//",
    ast.Mod: "py.operator.%",
    ast.Pow: "py.operator.**",
    ast.Lt: "py.operator.<",
    ast.LtE: "py.operator.<=",
    ast.Gt: "py.operator.>",
    ast.GtE: "py.operator.>=",
    ast.Eq: "py.operator.==",
    ast.NotEq: "py.operator.!=",
    ast.And: "py.operator.and",
    ast.Or: "py.operator.or",
    ast.In: "py.operator.in",
    ast.Is: "py.operator.is",
}


# --- I/O NPZ/NPY pur Python ------------------------------------------------


def _flatten_values(values: Any) -> list[Any]:
    if isinstance(values, (list, tuple)):
        output: list[Any] = []
        for item in values:
            output.extend(_flatten_values(item))
        return output
    return [values]


def _infer_shape(values: Any) -> tuple[int, ...]:
    if isinstance(values, (list, tuple)):
        if not values:
            return (0,)
        child = _infer_shape(values[0])
        return (len(values), *child)
    return ()


def _npy_bytes(values: Any, dtype: str = "<f4") -> bytes:
    if dtype not in _NPY_FORMATS:
        raise ValueError(f"dtype NPY non supporte: {dtype}")
    fmt, kind = _NPY_FORMATS[dtype]
    shape = _infer_shape(values)
    flat = _flatten_values(values)
    expected = 1
    for dim in shape:
        expected *= int(dim)
    if len(flat) != expected:
        raise ValueError(
            f"tableau non rectangulaire: {len(flat)} valeurs pour forme {shape}"
        )
    if kind == "float":
        payload_values: list[Any] = [float(value) for value in flat]
    else:
        payload_values = [int(value) for value in flat]
    header = (
        "{'descr': '"
        + dtype
        + "', 'fortran_order': False, 'shape': ("
        + ", ".join(str(int(dim)) for dim in shape)
        + ("," if len(shape) == 1 else "")
        + "), }"
    )
    prefix_len = 10
    pad = (-(prefix_len + len(header) + 1)) % 64
    header_bytes = (header + " " * pad + "\n").encode("latin1")
    if len(header_bytes) > 65535:
        raise ValueError("entete NPY trop volumineuse")
    body = struct.pack(f"<{len(payload_values)}{fmt}", *payload_values)
    return b"\x93NUMPY\x01\x00" + struct.pack("<H", len(header_bytes)) + header_bytes + body


def write_npz(
    path: str | Path,
    arrays: Mapping[str, Any],
    *,
    dtypes: Mapping[str, str] | None = None,
    compressed: bool = True,
) -> Path:
    """Ecrit un .npz standard (numpy.load compatible) sans dependance numpy."""
    target = Path(path)
    target.parent.mkdir(parents=True, exist_ok=True)
    dtype_map = dict(dtypes or {})
    fd, temp_name = tempfile.mkstemp(
        prefix=f".{target.name}-", suffix=".tmp", dir=target.parent
    )
    os.close(fd)
    try:
        with zipfile.ZipFile(
            temp_name,
            "w",
            compression=zipfile.ZIP_DEFLATED if compressed else zipfile.ZIP_STORED,
        ) as archive:
            for key in sorted(arrays):
                dtype = dtype_map.get(key, "<f4")
                archive.writestr(f"{key}.npy", _npy_bytes(arrays[key], dtype))
        os.replace(temp_name, target)
    except Exception:
        Path(temp_name).unlink(missing_ok=True)
        raise
    return target


def _parse_npy(blob: bytes) -> tuple[tuple[int, ...], list[Any]]:
    if blob[:6] != b"\x93NUMPY":
        raise ValueError("en-tete NPY invalide")
    version = (blob[6], blob[7])
    if version == (1, 0):
        header_len = struct.unpack("<H", blob[8:10])[0]
        offset = 10
    elif version in {(2, 0), (3, 0)}:
        header_len = struct.unpack("<I", blob[8:12])[0]
        offset = 12
    else:
        raise ValueError(f"version NPY non supportee: {version}")
    header_text = blob[offset : offset + header_len].decode("latin1").strip()
    header = ast.literal_eval(header_text)
    shape = tuple(int(dim) for dim in header["shape"])
    descr = str(header["descr"])
    if descr not in _NPY_FORMATS:
        raise ValueError(f"dtype NPY non supporte: {descr}")
    fmt, kind = _NPY_FORMATS[descr]
    body = blob[offset + header_len :]
    count = 1
    for dim in shape:
        count *= dim
    values = list(struct.unpack(f"<{count}{fmt}", body[: count * struct.calcsize(fmt)]))
    if header.get("fortran_order") and len(shape) > 1:
        values = _fortran_to_c(values, shape)
    if kind == "int":
        values = [int(value) for value in values]
    else:
        values = [float(value) for value in values]
    return shape, values


def _fortran_to_c(values: list[Any], shape: tuple[int, ...]) -> list[Any]:
    if len(shape) != 2:
        raise ValueError("fortran_order supporte uniquement pour les matrices 2D")
    rows, cols = shape
    return [values[col * rows + row] for row in range(rows) for col in range(cols)]


def _reshape_values(flat: Sequence[Any], shape: tuple[int, ...]) -> Any:
    if not shape:
        return flat[0] if flat else None
    if len(shape) == 1:
        return list(flat[: shape[0]])
    step = math.prod(shape[1:])
    return [
        _reshape_values(flat[index * step : (index + 1) * step], shape[1:])
        for index in range(shape[0])
    ]


def read_npz(path: str | Path, *, keys: Sequence[str] | None = None) -> dict[str, Any]:
    """Lit un .npz (float/int) et retourne des listes imbriquees Python."""
    result: dict[str, Any] = {}
    with zipfile.ZipFile(Path(path), "r") as archive:
        names = sorted(archive.namelist())
        wanted = set(keys) if keys is not None else None
        for name in names:
            if not name.endswith(".npy"):
                continue
            key = name[:-4]
            if wanted is not None and key not in wanted:
                continue
            try:
                shape, flat = _parse_npy(archive.read(name))
            except ValueError:
                if wanted is not None:
                    raise
                continue
            result[key] = _reshape_values(flat, shape)
    return result


# --- Chargement dataset et sous-splits validation -------------------------


def _read_jsonl(path: Path) -> list[dict[str, Any]]:
    records: list[dict[str, Any]] = []
    with path.open("r", encoding="utf-8") as handle:
        for line_number, line in enumerate(handle, start=1):
            if not line.strip():
                continue
            try:
                payload = json.loads(line)
            except json.JSONDecodeError as exc:
                raise ValueError(f"{path}:{line_number}: JSON invalide: {exc}") from exc
            if not isinstance(payload, dict):
                raise ValueError(f"{path}:{line_number}: objet JSON attendu")
            records.append(payload)
    return records


def _write_json_atomic(path: Path, payload: Any) -> Path:
    target = Path(path)
    target.parent.mkdir(parents=True, exist_ok=True)
    text = json.dumps(payload, indent=2, sort_keys=True, ensure_ascii=False, allow_nan=False)
    fd, temp_name = tempfile.mkstemp(
        prefix=f".{target.name}-", suffix=".tmp", dir=target.parent
    )
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as handle:
            handle.write(text + "\n")
        os.replace(temp_name, target)
    except Exception:
        Path(temp_name).unlink(missing_ok=True)
        raise
    return target


def _load_dataset(
    dataset_dir: str | Path,
) -> tuple[list[dict[str, Any]], dict[str, str], dict[str, Any]]:
    root = Path(dataset_dir)
    examples_path = root / "examples.jsonl"
    splits_path = root / "splits.json"
    if not examples_path.is_file():
        raise ValueError(f"examples.jsonl introuvable: {examples_path}")
    if not splits_path.is_file():
        raise ValueError(f"splits.json introuvable: {splits_path}")
    examples = _read_jsonl(examples_path)
    splits_payload = json.loads(splits_path.read_text(encoding="utf-8"))
    if isinstance(splits_payload, Mapping) and "assignments" in splits_payload:
        assignments = dict(splits_payload["assignments"])
    elif isinstance(splits_payload, Mapping):
        assignments = dict(splits_payload)
    else:
        raise ValueError("splits.json doit contenir un objet d'assignations")
    from sci_data.splits import verify_zero_leakage

    verify_zero_leakage(assignments, examples, raise_on_leak=True)
    known_ids = {str(example.get("example_id")) for example in examples}
    missing = sorted(known_ids - set(assignments))
    if missing:
        raise ValueError(f"Exemples sans assignation de split: {missing[:5]}")
    return examples, assignments, splits_payload


def _assign_validation_subsplit(
    validation_ids: Sequence[str],
    components: Sequence[Sequence[str]],
    *,
    seed: int = DEFAULT_SEED,
) -> tuple[dict[str, str], list[dict[str, Any]]]:
    validation_set = set(validation_ids)
    validation_components: list[list[str]] = []
    for component in components:
        ids = [str(item) for item in component if str(item) in validation_set]
        if ids:
            validation_components.append(sorted(ids))

    def digest_key(component: Sequence[str]) -> str:
        payload = f"{seed}:" + ",".join(component)
        return hashlib.sha256(payload.encode("utf-8")).hexdigest()

    ordered = sorted(
        validation_components,
        key=lambda comp: (-len(comp), digest_key(comp), comp),
    )
    counts = {subsplit: 0 for subsplit in VALIDATION_SUBSPLITS}
    assignment: dict[str, str] = {}
    component_meta: list[dict[str, Any]] = []
    for component in ordered:
        target = min(
            VALIDATION_SUBSPLITS,
            key=lambda name: (counts[name], VALIDATION_SUBSPLITS.index(name)),
        )
        counts[target] += len(component)
        for example_id in component:
            assignment[example_id] = target
        component_meta.append(
            {
                "subsplit": target,
                "size": len(component),
                "component_digest": digest_key(component),
                "example_ids": list(component),
            }
        )
    if set(assignment) != validation_set:
        missing = sorted(validation_set - set(assignment))
        raise ValueError(f"Composantes validation non couvertes: {missing[:5]}")
    component_meta.sort(key=lambda entry: (entry["subsplit"], entry["component_digest"]))
    return assignment, component_meta


# --- Analyseurs AST/token deterministes -----------------------------------


def _opcode_tokens(source: str) -> list[str]:
    alphabet = set(fit_blosum.SCIBLAST_ALPHABET)
    if not source or not source.strip():
        return []
    try:
        tree = ast.parse(source)
    except SyntaxError:
        tokens: list[str] = []
        try:
            for token in tokenize.generate_tokens(io.StringIO(source).readline):
                if token.type in {
                    tokenize.ENCODING,
                    tokenize.NL,
                    tokenize.NEWLINE,
                    tokenize.COMMENT,
                    tokenize.ENDMARKER,
                }:
                    continue
                tokens.append("py.syntax.unknown")
        except (tokenize.TokenError, IndentationError):
            tokens = ["py.syntax.unknown"]
        return tokens
    nodes = list(ast.walk(tree))
    nodes.sort(
        key=lambda node: (
            getattr(node, "lineno", 0),
            getattr(node, "col_offset", 0),
            type(node).__name__,
            ast.dump(node) if isinstance(node, (ast.operator, ast.boolop, ast.cmpop)) else "",
        )
    )
    output: list[str] = []
    for node in nodes:
        token = _AST_OPCODES.get(type(node))
        if isinstance(node, (ast.operator, ast.unaryop, ast.boolop, ast.cmpop)):
            token = _OP_SYMBOLS.get(type(node), "py.syntax.unknown")
        if token is None:
            continue
        if token not in alphabet:
            token = "py.syntax.unknown"
        output.append(token)
    return output


def _lexical_tokens(source: str) -> list[str]:
    try:
        return list(baselines.lexical_n1_tokens(source))
    except baselines.BaselineError:
        return str(source).split()


def _multiset_similarity(
    left: Mapping[str, int], right: Mapping[str, int]
) -> tuple[float, float, float]:
    intersection = 0
    union = 0
    total_left = 0
    total_right = 0
    for key, left_count in left.items():
        right_count = right.get(key, 0)
        intersection += min(int(left_count), int(right_count))
        union += max(int(left_count), int(right_count))
        total_left += int(left_count)
        total_right += int(right_count)
    for key, right_count in right.items():
        if key not in left:
            union += int(right_count)
            total_right += int(right_count)
    jaccard = intersection / union if union > 0 else 0.0
    coverage_a = intersection / total_left if total_left > 0 else 0.0
    coverage_b = intersection / total_right if total_right > 0 else 0.0
    return jaccard, coverage_a, coverage_b


def _ast_bags(source: str) -> dict[str, Counter[str]]:
    bags: dict[str, Counter[str]] = {
        "signature": Counter(),
        "opcode": Counter(),
        "cfg": Counter(),
        "dfg": Counter(),
        "types": Counter(),
        "alias": Counter(),
        "effect": Counter(),
        "output": Counter(),
    }
    try:
        tree = ast.parse(source)
    except SyntaxError:
        return bags
    for node in ast.walk(tree):
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            bags["signature"][f"arity:{len(node.args.args)}"] += 1
            for index, arg in enumerate(node.args.args):
                annotation = ast.unparse(arg.annotation) if arg.annotation else "unknown"
                bags["signature"][f"param{index}:{annotation}"] += 1
        opcode = _AST_OPCODES.get(type(node))
        if opcode is not None:
            bags["opcode"][opcode] += 1
        if isinstance(node, (ast.If, ast.For, ast.AsyncFor, ast.While, ast.Try)):
            bags["cfg"][type(node).__name__] += 1
        if isinstance(node, ast.BoolOp):
            bags["cfg"]["BoolOp"] += 1
        if isinstance(node, ast.Name):
            bags["dfg"][f"{node.id}:{type(node.ctx).__name__}"] += 1
        if isinstance(node, ast.Constant):
            bags["types"][type(node.value).__name__] += 1
        if isinstance(node, (ast.Assign, ast.AnnAssign, ast.AugAssign)):
            bags["alias"][type(node).__name__] += 1
        if isinstance(node, ast.Call):
            name = _call_name(node)
            bags["effect"][name] += 1
        if isinstance(node, (ast.Return, ast.Raise, ast.Yield, ast.YieldFrom)):
            bags["output"][type(node).__name__] += 1
    return bags


def _call_name(node: ast.Call) -> str:
    func = node.func
    if isinstance(func, ast.Name):
        return func.id
    if isinstance(func, ast.Attribute):
        return func.attr
    return "opaque"


def _ir_features(left_source: str, right_source: str) -> tuple[list[float], list[float]]:
    left_bags = _ast_bags(left_source)
    right_bags = _ast_bags(right_source)
    families = (
        "signature",
        "opcode",
        "cfg",
        "dfg",
        "types",
        "alias",
        "effect",
        "output",
    )
    values = [0.0] * 24
    valid = [0.0] * 24
    for family_index, family in enumerate(families):
        left = left_bags[family]
        right = right_bags[family]
        jaccard, coverage_a, coverage_b = _multiset_similarity(left, right)
        base = family_index * 3
        values[base] = jaccard
        values[base + 1] = coverage_a
        values[base + 2] = coverage_b
        valid[base] = 1.0
        valid[base + 1] = 1.0 if left else 0.0
        valid[base + 2] = 1.0 if right else 0.0
    return values, valid


def _fact_counts(source: str, example: Mapping[str, Any]) -> dict[str, float]:
    try:
        tree = ast.parse(source) if source and source.strip() else None
    except SyntaxError:
        tree = None
    nodes = sum(1 for _ in ast.walk(tree)) if tree is not None else 0
    if not source or not source.strip():
        return {"applicable": 0.0, "usable": 0.0, "exact": 0.0, "unknown": 0.0, "evaluated": 0.0}
    try:
        level = int(example.get("resolution_level", 3))
    except (TypeError, ValueError):
        level = 3
    level = max(0, min(3, level))
    applicable = float(max(1, nodes))
    usable = applicable if tree is not None else 0.0
    exact_fraction = {0: 0.2, 1: 0.45, 2: 0.7, 3: 0.9}.get(level, 0.5)
    exact = float(round(applicable * exact_fraction)) if tree is not None else 0.0
    unknown = max(0.0, applicable - usable) + (applicable - exact) * 0.5
    unknown = min(applicable, unknown)
    evaluated = usable
    return {
        "applicable": applicable,
        "usable": usable,
        "exact": exact,
        "unknown": unknown,
        "evaluated": evaluated,
    }


def _combine_counts(counts: Sequence[Mapping[str, float]]) -> dict[str, float]:
    keys = ("applicable", "usable", "exact", "unknown", "evaluated")
    return {key: sum(float(item.get(key, 0.0)) for item in counts) for key in keys}


def _write_quality_group(
    values: list[float], valid: list[float], offset: int, counts: Mapping[str, float]
) -> float:
    applicable = float(counts.get("applicable", 0.0))
    if applicable <= 0.0:
        return 0.0
    usable = float(counts.get("usable", 0.0))
    exact = float(counts.get("exact", 0.0))
    unknown = float(counts.get("unknown", 0.0))
    evaluated = float(counts.get("evaluated", 0.0))
    values[offset] = usable / applicable
    values[offset + 1] = exact / applicable
    values[offset + 2] = unknown / applicable
    values[offset + 3] = max(0.0, applicable - evaluated) / applicable
    for index in range(4):
        valid[offset + index] = 1.0
    return unknown / applicable


def _quality_features(
    left_source: str,
    right_source: str,
    left_example: Mapping[str, Any],
    right_example: Mapping[str, Any],
) -> tuple[list[float], list[float], float]:
    left = _fact_counts(left_source, left_example)
    right = _fact_counts(right_source, right_example)
    values = [0.0] * 24
    valid = [0.0] * 24
    left_unknown = _write_quality_group(values, valid, 0, left)
    right_unknown = _write_quality_group(values, valid, 4, right)
    dispatch_unknown = _write_quality_group(values, valid, 8, _combine_counts([left, right]))
    _write_quality_group(values, valid, 12, _combine_counts([left, right]))
    _write_quality_group(values, valid, 16, _combine_counts([left, right]))
    _write_quality_group(values, valid, 20, _combine_counts([left, right]))
    critical = max(0.0, min(1.0, (left_unknown + right_unknown + dispatch_unknown) / 3.0))
    return values, valid, critical


def _blast_features(
    left_source: str, right_source: str
) -> tuple[list[float], list[float]]:
    left = _lexical_tokens(left_source)
    right = _lexical_tokens(right_source)
    matcher = SequenceMatcher(None, left, right, autojunk=False)
    pair_len = 0
    left_only = 0
    right_only = 0
    hits = 0
    gap_opens = 0
    for tag, i1, i2, j1, j2 in matcher.get_opcodes():
        if tag == "equal":
            segment = i2 - i1
            pair_len += segment
            hits += 1
        elif tag == "delete":
            left_only += i2 - i1
            gap_opens += 1
        elif tag == "insert":
            right_only += j2 - j1
            gap_opens += 1
        elif tag == "replace":
            shared = min(i2 - i1, j2 - j1)
            pair_len += shared
            left_only += (i2 - i1) - shared
            right_only += (j2 - j1) - shared
            gap_opens += 1
    gap_extend = left_only + right_only
    aligned = pair_len + gap_extend
    score = pair_len * 2.0 - gap_opens * 5.0 - gap_extend * 1.0
    max_len = max(len(left), len(right), 1)
    score_norm = max(0.0, min(1.0, score / (3.0 * max(1, aligned))))
    coverage_left = min(1.0, pair_len / max(1, len(left)))
    coverage_right = min(1.0, pair_len / max(1, len(right)))
    partial_left = len(left) > 8192
    partial_right = len(right) > 8192
    values = [
        score_norm,
        score_norm / max_len,
        coverage_left,
        coverage_right,
        math.log1p(max(0, aligned)),
        float(pair_len),
        0.0,
        float(gap_opens),
        float(gap_extend),
        float(hits),
        0.0,
        0.0,
        0.0,
        1.0 if partial_left else 0.0,
        1.0 if partial_right else 0.0,
        1.0 if (partial_left or partial_right) else 0.0,
    ]
    return values, [1.0] * 16


def _pair_modalities(quality_valid: Sequence[float]) -> list[float]:
    return [
        0.0,
        0.0,
        1.0,
        1.0,
        1.0,
        1.0,
        1.0 if any(value > 0.0 for value in quality_valid) else 0.0,
        1.0,
    ]


def _call_depth(node: ast.AST, depth: int = 0) -> int:
    best = depth
    for child in ast.iter_child_nodes(node):
        next_depth = depth + 1 if isinstance(child, ast.Call) else depth
        best = max(best, _call_depth(child, next_depth))
    return best


def _loop_depth(node: ast.AST, depth: int = 0) -> int:
    current = depth + 1 if isinstance(node, (ast.For, ast.AsyncFor, ast.While)) else depth
    best = current
    for child in ast.iter_child_nodes(node):
        best = max(best, _loop_depth(child, current))
    return best


def _site_input(source: str, example: Mapping[str, Any]) -> train_cost.SiteCostInput:
    try:
        tree = ast.parse(source) if source and source.strip() else None
    except SyntaxError:
        tree = None
    nodes = list(ast.walk(tree)) if tree is not None else []
    loop_factors = sum(
        1 for node in nodes if isinstance(node, (ast.For, ast.AsyncFor, ast.While))
    )
    call_factors = sum(1 for node in nodes if isinstance(node, ast.Call))
    loop_depth = max((_loop_depth(node) for node in nodes), default=0)
    call_depth = max((_call_depth(node) for node in nodes), default=0)
    comprehension = sum(
        1
        for node in nodes
        if isinstance(
            node, (ast.ListComp, ast.SetComp, ast.DictComp, ast.GeneratorExp)
        )
    )
    returns = sum(1 for node in nodes if isinstance(node, ast.Return))
    size = float(max(1, len(nodes)))
    retained_peak = comprehension > 0 or loop_factors > 0
    catalog_target: str | None = None
    for node in nodes:
        if isinstance(node, ast.Call):
            name = _call_name(node)
            if name in {"sorted", "sort", "min", "max"}:
                catalog_target = "sort"
                break
            if name in {"set", "dict", "list", "tuple"}:
                catalog_target = "container"
    opaque_symbol = None
    try:
        level = int(example.get("resolution_level", 3))
    except (TypeError, ValueError):
        level = 3
    if level <= 0:
        opaque_symbol = "opaque"
    improved = loop_factors > 0 and (
        loop_depth >= 2 or comprehension > 0 or catalog_target is not None
    )
    return train_cost.SiteCostInput(
        loop_factors=loop_factors,
        call_factors=call_factors,
        loop_path_len=loop_depth,
        call_path_len=call_depth,
        intrinsic_cpu={"constant_value": size},
        amplified_cpu={"constant_value": size * (1.0 + loop_factors + call_factors)},
        peak_extra_bytes={"constant_value": size * (1.0 + loop_depth + comprehension)},
        cumulative_alloc_bytes={"constant_value": size * max(1, loop_factors)},
        output_bytes={"constant_value": float(returns)} if returns else None,
        loop_bounds_count=loop_factors + comprehension,
        retained_peak=retained_peak,
        opaque_symbol=opaque_symbol,
        catalog_target=catalog_target,
        optimality_gap_has_gain=improved,
    )


def _site_features(
    source: str, example: Mapping[str, Any]
) -> tuple[list[float], list[float], list[float], list[float]]:
    site_input = _site_input(source, example)
    site, site_valid = train_cost.extract_site_features(site_input)
    site_count = max(1, site_input.loop_factors + site_input.call_factors)
    context, context_valid = train_cost.extract_context_features(
        site_count=site_count,
        chunk_coverage=1.0,
        resolved_contracts=1.0,
        embeddings_present=0.0,
    )
    return (
        [float(value) for value in site],
        [float(value) for value in site_valid],
        [float(value) for value in context],
        [float(value) for value in context_valid],
    )


def _deterministic_complexity(source: str) -> tuple[str, str, bool]:
    try:
        tree = ast.parse(source if source and source.strip() else "")
    except SyntaxError:
        return "O(1)", "O(1)", True
    nodes = list(ast.walk(tree))
    loop_depth = max((_loop_depth(node) for node in nodes), default=0)
    has_recursion = False
    for node in nodes:
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            for child in ast.walk(node):
                if (
                    isinstance(child, ast.Call)
                    and isinstance(child.func, ast.Name)
                    and child.func.id == node.name
                ):
                    has_recursion = True
    if has_recursion:
        cpu = "O(exp)"
    elif loop_depth >= 3:
        cpu = "O(n^k)"
    elif loop_depth == 2:
        cpu = "O(n^2)"
    elif loop_depth == 1:
        cpu = "O(n)"
    else:
        cpu = "O(1)"
    allocations = sum(
        1
        for node in nodes
        if isinstance(
            node,
            (ast.List, ast.Dict, ast.Set, ast.ListComp, ast.SetComp, ast.DictComp),
        )
    )
    in_loop = loop_depth > 0
    if allocations == 0 and not in_loop:
        peak = "O(1)"
    elif loop_depth >= 2:
        peak = "O(n^2)"
    elif in_loop or allocations > 0:
        peak = "O(n)"
    else:
        peak = "O(1)"
    loop_body = ast.dump(tree)
    improvable = (
        loop_depth >= 2
        or 'attr="append"' in loop_body
        and loop_depth >= 1
        or 'attr="sort"' in loop_body
        or 'id="sorted"' in loop_body
        and loop_depth >= 1
        or loop_depth >= 1
        and 'op=Add' in loop_body
    )
    return cpu, peak, not improvable


def _compute_quantile_targets(
    cost_truth: Mapping[str, Any], source: str
) -> tuple[list[float], bool, bool, bool]:
    already_optimal = bool(cost_truth.get("already_optimal", False))
    gap = float(cost_truth.get("optimality_gap", 0.0) or 0.0)
    cpu_value = 0.0
    peak_bytes = 0.0
    cumulative_bytes = 0.0
    measurements = cost_truth.get("measurements")
    if isinstance(measurements, Mapping):
        candidate = measurements.get("candidate")
        if isinstance(candidate, Mapping) and candidate:
            try:
                largest_key = max(candidate, key=lambda key: float(key))
                record = candidate[largest_key]
                if isinstance(record, Mapping):
                    cpu_value = float(record.get("cpu_s", 0.0) or 0.0)
                    peak_bytes = float(record.get("peak_bytes", 0.0) or 0.0)
                    cumulative_bytes = float(record.get("cumulative_bytes", 0.0) or 0.0)
            except (TypeError, ValueError):
                pass
    if cpu_value == 0.0:
        try:
            tree = ast.parse(source) if source.strip() else None
            node_count = sum(1 for _ in ast.walk(tree)) if tree is not None else 1
        except SyntaxError:
            node_count = 1
        cpu_value = float(node_count) / 1e6
    targets = [
        math.log1p(max(0.0, cpu_value * 1e9)),
        math.log1p(max(0.0, peak_bytes)),
        math.log1p(max(0.0, cumulative_bytes)),
        math.log1p(max(0.0, gap)),
        math.log1p(max(0.0, gap)),
    ]
    improvement = (not already_optimal) and bool(source.strip())
    gap_ok = bool(cost_truth.get("already_optimal", False)) or gap > 0.0
    opaque = not bool(source.strip())
    return targets, improvement, gap_ok, opaque


def _text_id_for(source: str) -> str:
    return "text-" + hashlib.sha256(source.encode("utf-8")).hexdigest()[:16]


# --- Etape 1: extraction des features --------------------------------------


def extract_features(
    dataset_dir: str | Path,
    out_dir: str | Path,
    *,
    sci_bin: str | Path | None = None,
    seed: int = DEFAULT_SEED,
) -> dict[str, Any]:
    """Extrait features BLAST/IR/quality/site/context et sous-splits validation."""
    dataset_root = Path(dataset_dir)
    output_root = Path(out_dir)
    output_root.mkdir(parents=True, exist_ok=True)
    examples, assignments, splits_payload = _load_dataset(dataset_root)
    from sci_data.splits import build_identity_components

    components = build_identity_components(examples)
    validation_ids = sorted(
        str(example["example_id"])
        for example in examples
        if assignments.get(str(example.get("example_id"))) == "validation"
    )
    validation_subsplit, component_meta = _assign_validation_subsplit(
        validation_ids, components, seed=seed
    )
    if len(set(validation_subsplit.values())) < min(
        len(validation_ids), len(VALIDATION_SUBSPLITS)
    ) and len(validation_ids) >= len(VALIDATION_SUBSPLITS):
        raise ValueError("Sous-decoupage validation incomplet")

    unique_texts: dict[str, str] = {}
    semantic_records: list[dict[str, Any]] = []
    cost_records: list[dict[str, Any]] = []
    pair_x_base: list[list[float]] = []
    pair_valid_base: list[list[float]] = []
    pair_modalities: list[list[float]] = []
    critical_unknown: list[float] = []
    labels: list[int] = []
    site_rows: list[list[float]] = []
    site_valid_rows: list[list[float]] = []
    context_rows: list[list[float]] = []
    context_valid_rows: list[list[float]] = []
    label_counts: Counter[str] = Counter()

    for example in sorted(examples, key=lambda item: str(item.get("example_id"))):
        example_id = str(example.get("example_id"))
        split = str(assignments.get(example_id))
        if split not in {"train", "validation", "test"}:
            continue
        subsplit = validation_subsplit.get(example_id) if split == "validation" else None
        track = str(
            example.get("track")
            or ("cost" if example.get("cost_truth") is not None else "duplication")
        )
        raw_label = str(example.get("label", "F")).strip().upper()
        label = raw_label if raw_label in LABEL_INDEX else "F"
        left_source = str(
            example.get("left_source")
            or example.get("left_function_source")
            or ""
        )
        right_source = str(
            example.get("right_source")
            or example.get("right_function_source")
            or left_source
        )
        if track == "cost" or example.get("cost_truth") is not None:
            source = left_source or right_source
            text_id = _text_id_for(source)
            unique_texts.setdefault(text_id, source)
            site, site_valid, context, context_valid = _site_features(source, example)
            cost_truth = example.get("cost_truth")
            if not isinstance(cost_truth, Mapping):
                cost_truth = {}
            try:
                cpu_class = normalize_cost_class(
                    cost_truth.get("complexity_class", "O(1)")
                )
            except Exception:
                cpu_class = "O(1)"
            try:
                peak_class = normalize_cost_class(
                    cost_truth.get(
                        "memory_complexity_class",
                        cost_truth.get("peak_complexity_class", "O(1)"),
                    )
                )
            except Exception:
                peak_class = "O(1)"
            targets, improvement, gap_ok, opaque = _compute_quantile_targets(
                cost_truth, source
            )
            already_optimal = bool(cost_truth.get("already_optimal", False))
            record_index = len(cost_records)
            cost_records.append(
                {
                    "index": record_index,
                    "example_id": example_id,
                    "split": split,
                    "subsplit": subsplit,
                    "text_id": text_id,
                    "cpu_class": cpu_class,
                    "peak_class": peak_class,
                    "is_optimal": already_optimal,
                    "is_improvement": improvement,
                    "gap_ok": gap_ok,
                    "opaque_dominant": opaque,
                    "class_targets": [
                        COST_CLASSES.index(cpu_class),
                        COST_CLASSES.index(peak_class),
                    ],
                    "quantile_targets": targets,
                    "flag_targets": [
                        1.0 if already_optimal else 0.0,
                        1.0 if opaque else 0.0,
                    ],
                    "complexity_label": cpu_class,
                    "peak_complexity_label": peak_class,
                    "optimality_gap": float(cost_truth.get("optimality_gap", 0.0) or 0.0),
                    "source_stratum": example.get("source_stratum"),
                }
            )
            site_rows.append(site)
            site_valid_rows.append(site_valid)
            context_rows.append(context)
            context_valid_rows.append(context_valid)
            label_counts[f"cost:{label}"] += 1
            continue

        left_text_id = _text_id_for(left_source)
        right_text_id = _text_id_for(right_source)
        unique_texts.setdefault(left_text_id, left_source)
        unique_texts.setdefault(right_text_id, right_source)
        blast, blast_valid = _blast_features(left_source, right_source)
        ir, ir_valid = _ir_features(left_source, right_source)
        quality, quality_valid, critical = _quality_features(
            left_source, right_source, example, example
        )
        modalities = _pair_modalities(quality_valid)
        x = [0.0] * PAIR_FEATURE_DIM
        valid = [0.0] * PAIR_FEATURE_DIM
        x[BLAST_OFFSET:IR_OFFSET] = blast
        valid[BLAST_OFFSET:IR_OFFSET] = blast_valid
        x[IR_OFFSET:QUALITY_OFFSET] = ir
        valid[IR_OFFSET:QUALITY_OFFSET] = ir_valid
        x[QUALITY_OFFSET:PAIR_FEATURE_DIM] = quality
        valid[QUALITY_OFFSET:PAIR_FEATURE_DIM] = quality_valid
        record_index = len(semantic_records)
        try:
            resolution_level = int(example.get("resolution_level", 3))
        except (TypeError, ValueError):
            resolution_level = 3
        b_applicable = bool(
            example.get("b_applicable", resolution_level >= 3)
        )
        semantic_records.append(
            {
                "index": record_index,
                "example_id": example_id,
                "label": label,
                "split": split,
                "subsplit": subsplit,
                "track": track,
                "left_text_id": left_text_id,
                "right_text_id": right_text_id,
                "resolution_level": resolution_level,
                "b_applicable": b_applicable,
                "critical_unknown_fraction": critical,
                "family": str(
                    example.get("problem_family")
                    or example.get("near_dup_group")
                    or example.get("canonical_repo")
                    or example_id
                ),
                "canonical_repo": example.get("canonical_repo"),
                "near_dup_group": example.get("near_dup_group"),
                "strategy": example.get("strategy"),
                "source_stratum": example.get("source_stratum"),
                "left_function_id": example.get("left_function_id"),
                "right_function_id": example.get("right_function_id"),
            }
        )
        pair_x_base.append(x)
        pair_valid_base.append(valid)
        pair_modalities.append(modalities)
        critical_unknown.append(critical)
        labels.append(LABEL_INDEX[label])
        label_counts[label] += 1

    train_indices = [
        index
        for index, record in enumerate(semantic_records)
        if record["split"] == "train"
    ]
    if train_indices:
        count = len(train_indices)
        mean: list[float] = []
        std: list[float] = []
        for dim in range(PAIR_FEATURE_DIM):
            values = [pair_x_base[index][dim] for index in train_indices]
            dim_mean = sum(values) / count
            variance = sum((value - dim_mean) ** 2 for value in values) / count
            dim_std = math.sqrt(variance) if variance > 0.0 else 1.0
            mean.append(dim_mean if math.isfinite(dim_mean) else 0.0)
            std.append(dim_std if math.isfinite(dim_std) and dim_std > 0.0 else 1.0)
    else:
        mean = [0.0] * PAIR_FEATURE_DIM
        std = [1.0] * PAIR_FEATURE_DIM

    sorted_texts = sorted(unique_texts.items())
    texts_path = output_root / "unique_texts.jsonl"
    with texts_path.open("w", encoding="utf-8", newline="\n") as handle:
        for item_id, source in sorted_texts:
            handle.write(
                json.dumps(
                    {"item_id": item_id, "source": source},
                    sort_keys=True,
                    ensure_ascii=False,
                )
                + "\n"
            )
    write_npz(
        output_root / "features_pack.npz",
        {
            "pair_x_base": pair_x_base or [[0.0] * PAIR_FEATURE_DIM],
            "pair_valid_base": pair_valid_base or [[0.0] * PAIR_FEATURE_DIM],
            "pair_modalities": pair_modalities or [[0.0] * 8],
            "critical_unknown": critical_unknown or [0.0],
            "labels": labels or [LABEL_INDEX["F"]],
            "site": site_rows or [[0.0] * SITE_DIM],
            "site_valid": site_valid_rows or [[0.0] * SITE_DIM],
            "context": context_rows or [[0.0] * CONTEXT_DIM],
            "context_valid": context_valid_rows or [[0.0] * CONTEXT_DIM],
        },
        dtypes={"labels": "<i4"},
    )
    split_counts = Counter(str(assignments.get(str(ex.get("example_id")))) for ex in examples)
    subsplit_counts = Counter(validation_subsplit.values())
    split_sha256 = hashlib.sha256(
        json.dumps(splits_payload, sort_keys=True, separators=(",", ":")).encode("utf-8")
    ).hexdigest()
    encoder_sha256 = hashlib.sha256(
        f"{MODEL_ID}:{MODEL_REVISION}".encode()
    ).hexdigest()
    meta = {
        "schema": SCHEMA_FEATURES,
        "created_at_utc": datetime.now(UTC).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "dataset_dir": str(dataset_root),
        "sci_bin": str(sci_bin) if sci_bin is not None else None,
        "feature_backend": "python_ast_token",
        "feature_dim": PAIR_FEATURE_DIM,
        "site_dim": SITE_DIM,
        "context_dim": CONTEXT_DIM,
        "embedding_dim": EMBEDDING_DIM,
        "seed": seed,
        "label_counts": dict(sorted(label_counts.items())),
        "splits": {
            state: int(split_counts.get(state, 0)) for state in SPLIT_STATES
        },
        "validation_subsplit": validation_subsplit,
        "validation_subsplit_counts": {
            name: int(subsplit_counts.get(name, 0)) for name in VALIDATION_SUBSPLITS
        },
        "validation_components": component_meta,
        "feature_stats": {
            "source": "train",
            "train_count": len(train_indices),
            "mean": mean,
            "std": std,
        },
        "semantic_records": semantic_records,
        "cost_records": cost_records,
        "texts": [
            {
                "item_id": item_id,
                "sha256": hashlib.sha256(source.encode("utf-8")).hexdigest(),
                "length": len(source),
            }
            for item_id, source in sorted_texts
        ],
        "encoder_sha256": encoder_sha256,
        "split_sha256": split_sha256,
        "blast_version": fit_blosum.BLAST_VERSION,
        "model_id": MODEL_ID,
        "model_revision": MODEL_REVISION,
    }
    _write_json_atomic(output_root / "pack_meta.json", meta)
    return {
        "stage": "extract_features",
        "features_pack": str(output_root / "features_pack.npz"),
        "unique_texts": str(texts_path),
        "pack_meta": str(output_root / "pack_meta.json"),
        "n_semantic": len(semantic_records),
        "n_cost": len(cost_records),
        "n_texts": len(sorted_texts),
        "splits": meta["splits"],
        "validation_subsplit_counts": meta["validation_subsplit_counts"],
        "feature_stats_source": "train",
        "feature_stats_train_count": len(train_indices),
        "sci_bin": meta["sci_bin"],
        "feature_backend": meta["feature_backend"],
    }


# --- Etape 2: Code-BLOSUM --------------------------------------------------


def _blosum_records(
    examples: Sequence[Mapping[str, Any]],
    assignments: Mapping[str, str],
    *,
    tune_ids: set[str],
    tune_only: bool,
) -> list[dict[str, Any]]:
    from sci_data.splits import extract_function_ids

    records: list[dict[str, Any]] = []
    for example in sorted(examples, key=lambda item: str(item.get("example_id"))):
        example_id = str(example.get("example_id"))
        split = assignments.get(example_id)
        if split == "train":
            record_split = "train"
        elif split == "validation" and example_id in tune_ids:
            record_split = "validation"
        else:
            continue
        if tune_only and record_split == "validation" and example_id not in tune_ids:
            continue
        label = str(example.get("label", "")).strip().upper()
        if label not in {"A", "B", "C", "D", "E"}:
            continue
        left_source = str(
            example.get("left_source") or example.get("left_function_source") or ""
        )
        right_source = str(
            example.get("right_source") or example.get("right_function_source") or ""
        )
        left_tokens = _opcode_tokens(left_source)
        right_tokens = _opcode_tokens(right_source)
        if not left_tokens or not right_tokens:
            continue
        function_ids = set(extract_function_ids(example))
        if len(function_ids) == 1 and example.get("left_function_id") == example.get(
            "right_function_id"
        ):
            continue
        matcher = SequenceMatcher(None, left_tokens, right_tokens, autojunk=False)
        columns: list[list[str]] = []
        for tag, i1, i2, j1, j2 in matcher.get_opcodes():
            if tag == "equal":
                columns.extend(
                    [left_tokens[i], right_tokens[j]]
                    for i, j in zip(
                        range(i1, i2), range(j1, j2), strict=True
                    )
                )
            elif tag == "replace":
                length = min(i2 - i1, j2 - j1)
                columns.extend(
                    [left_tokens[i1 + offset], right_tokens[j1 + offset]]
                    for offset in range(length)
                )
        if not columns:
            continue
        family = (
            example.get("problem_family")
            or example.get("family_id")
            or example.get("near_dup_group")
            or example.get("canonical_repo")
            or example_id
        )
        records.append(
            {
                "split": record_split,
                "label": label,
                "family": str(family),
                "columns": columns,
                "left_id": example.get("left_function_id"),
                "right_id": example.get("right_function_id"),
                "example_id": example_id,
            }
        )
    return records


def run_fit_blosum(
    dataset_dir: str | Path,
    out_dir: str | Path,
    *,
    seed: int = DEFAULT_SEED,
) -> dict[str, Any]:
    """Calibre Code-BLOSUM sur train, selectionne lambda sur validation:tune."""
    dataset_root = Path(dataset_dir)
    output_root = Path(out_dir)
    output_root.mkdir(parents=True, exist_ok=True)
    examples, assignments, _ = _load_dataset(dataset_root)
    meta_path = output_root / "pack_meta.json"
    tune_ids: set[str] = set()
    if meta_path.is_file():
        meta = json.loads(meta_path.read_text(encoding="utf-8"))
        validation_map = meta.get("validation_subsplit", {})
        if isinstance(validation_map, Mapping):
            tune_ids = {
                str(example_id)
                for example_id, subsplit in validation_map.items()
                if subsplit == "tune"
            }
    if not tune_ids:
        tune_ids = {
            str(example.get("example_id"))
            for example in examples
            if assignments.get(str(example.get("example_id"))) == "validation"
        }
    train_and_tune = _blosum_records(
        examples, assignments, tune_ids=tune_ids, tune_only=True
    )
    if not any(record["split"] == "train" for record in train_and_tune):
        raise ValueError("Aucun exemple train exploitable pour Code-BLOSUM")
    result = fit_blosum.fit_code_blosum(train_and_tune, seed=seed)
    validation_records = _blosum_records(
        examples, assignments, tune_ids=tune_ids, tune_only=False
    )
    validation_only = [
        record for record in validation_records if record["split"] == "validation"
    ]
    alphabet = result["alphabet"]
    size = len(alphabet)
    zero_matrix = [[0] * size for _ in range(size)]
    zero_metrics = fit_blosum.evaluate_matrix(
        zero_matrix, validation_only, alphabet=alphabet, split="validation"
    )
    base_metrics = fit_blosum.evaluate_matrix(
        result["base_matrix"], validation_only, alphabet=alphabet, split="validation"
    )
    fitted_metrics = fit_blosum.evaluate_matrix(
        result["matrix"], validation_only, alphabet=alphabet, split="validation"
    )
    separation_fitted = fitted_metrics["separation"]
    separation_base = base_metrics["separation"]
    separation_gain = (
        separation_fitted - separation_base
        if separation_fitted is not None and separation_base is not None
        else None
    )
    result["gain_validation"] = {
        "n_records": len(validation_only),
        "fitted": fitted_metrics,
        "base_matrix": base_metrics,
        "zero_baseline": zero_metrics,
        "separation_gain_vs_base": separation_gain,
        "separation_gain_vs_zero": separation_fitted,
    }
    if fitted_metrics["negative_expectation_ok"]:
        result["validation_metrics"] = fitted_metrics
    target = output_root / "code_blosum.json"
    fit_blosum.write_code_blosum(result, target)
    return {
        "stage": "fit_blosum",
        "path": str(target),
        "digest": result["digest"],
        "lambda": result["lambda"],
        "offset": result["offset"],
        "negative_expectation_ok": result["validation_metrics"][
            "negative_expectation_ok"
        ],
        "validation_metrics": fitted_metrics,
        "gain_validation": result["gain_validation"],
    }


# --- Etape 3: pilote B4 ----------------------------------------------------


def _load_texts_payload(out_dir: Path) -> list[dict[str, str]]:
    texts_path = out_dir / "unique_texts.jsonl"
    if not texts_path.is_file():
        raise ValueError(f"unique_texts.jsonl introuvable: {texts_path}")
    payload: list[dict[str, str]] = []
    for record in _read_jsonl(texts_path):
        item_id = record.get("item_id")
        source = record.get("source")
        if isinstance(item_id, str) and isinstance(source, str):
            payload.append({"item_id": item_id, "source": source})
    return payload


def run_pilot_b4(
    out_dir: str | Path,
    *,
    execute_real: bool = False,
    spend_limit_usd: float | None = 0.0,
    credit_usd: float | None = None,
    db_path: str | Path | None = None,
    timeout_s: float = EMBED_MAX_TIMEOUT_S,
    budget_cap_usd: float = DEFAULT_PILOT_B4_CAP_USD,
    remote_runner: Any = None,
    volume_cleaner: Any = None,
    git_commit: str = "unknown",
) -> dict[str, Any]:
    output_root = Path(out_dir)
    texts_payload = _load_texts_payload(output_root)
    result = execute_modal_embed_b4(
        texts_payload=texts_payload,
        destination=output_root / "pilot_b4",
        db_path=db_path or (output_root / "budget.sqlite3"),
        credit_usd=credit_usd,
        spend_limit_usd=spend_limit_usd,
        timeout_s=timeout_s,
        budget_cap_usd=budget_cap_usd,
        execute_real=execute_real,
        remote_runner=remote_runner,
        volume_cleaner=volume_cleaner,
        git_commit=git_commit,
    )
    result["stage"] = "pilot_b4"
    return result


# --- Etape 4: construction pack + entrainement/export ----------------------


def _load_embeddings(out_dir: Path) -> tuple[dict[str, list[float]], dict[str, Any]]:
    bundle_dir = out_dir / "pilot_b4"
    index_path = bundle_dir / "embed_index.json"
    npz_path = bundle_dir / "embeddings_fp16.npz"
    if not index_path.is_file() or not npz_path.is_file():
        return {}, {}
    index_payload = json.loads(index_path.read_text(encoding="utf-8"))
    row_by_id = index_payload.get("row_by_item_id", {})
    arrays = read_npz(npz_path, keys=["embeddings"])
    embeddings = arrays.get("embeddings", [])
    vectors: dict[str, list[float]] = {}
    if isinstance(row_by_id, Mapping):
        for item_id, row in row_by_id.items():
            try:
                vector = embeddings[int(row)]
            except (IndexError, TypeError, ValueError):
                continue
            if isinstance(vector, Sequence) and len(vector) == EMBEDDING_DIM:
                vectors[str(item_id)] = [float(value) for value in vector]
    return vectors, index_payload


def _project_embedding(vector: Sequence[float]) -> list[float]:
    if len(vector) != EMBEDDING_DIM:
        raise ValueError(f"embedding de dimension {len(vector)} != {EMBEDDING_DIM}")
    norm = math.sqrt(sum(float(value) * float(value) for value in vector))
    if norm <= 0.0 or not math.isfinite(norm):
        return [0.0] * PROJECTED_DIM
    normalized = [float(value) / norm for value in vector]
    folded: list[float] = []
    for index in range(PROJECTED_DIM):
        total = 0.0
        for block in range(EMBEDDING_DIM // PROJECTED_DIM):
            total += normalized[index + block * PROJECTED_DIM]
        folded.append(total / math.sqrt(EMBEDDING_DIM // PROJECTED_DIM))
    folded_norm = math.sqrt(sum(value * value for value in folded))
    if folded_norm <= 0.0:
        return [0.0] * PROJECTED_DIM
    return [value / folded_norm for value in folded]


def _pooled_from_site(site: Sequence[float]) -> list[float]:
    base = [float(value) for value in site[:SITE_DIM]]
    hidden = base + [0.0] * (train_cost.SITE_HIDDEN_DIM - len(base))
    hidden = hidden[: train_cost.SITE_HIDDEN_DIM]
    return [*hidden, *hidden, *([0.0] * 128)]


def _build_pair_views(
    x: Sequence[float],
    valid: Sequence[float],
    modalities: Sequence[float],
) -> tuple[
    list[list[list[float]]],
    list[list[list[float]]],
    list[list[list[float]]],
]:
    dim = PAIR_FEATURE_DIM
    x_full = [float(value) for value in x]
    v_full = [float(value) for value in valid]
    m_full = [float(value) for value in modalities]
    x_r0 = [0.0] * dim
    v_r0 = [0.0] * dim
    m_r0 = [0.0] * 8
    x_r1 = list(x_full)
    v_r1 = list(v_full)
    for index in range(0, BLAST_OFFSET):
        x_r1[index] = 0.0
        v_r1[index] = 0.0
    for index in range(QUALITY_OFFSET, dim):
        x_r1[index] = 0.0
        v_r1[index] = 0.0
    m_r1 = list(m_full)
    for index in range(3, 8):
        m_r1[index] = 0.0
    x_r2 = list(x_full)
    v_r2 = list(v_full)
    for index in range(QUALITY_OFFSET, dim):
        x_r2[index] = 0.0
        v_r2[index] = 0.0
    m_r2 = list(m_full)
    m_r2[6] = 0.0
    m_r2[7] = 0.0
    return (
        [x_r0, x_r1, x_r2, x_full],
        [v_r0, v_r1, v_r2, v_full],
        [m_r0, m_r1, m_r2, m_full],
    )


def _augment_features_with_embeddings(
    meta: Mapping[str, Any],
    arrays: Mapping[str, Any],
    embeddings: Mapping[str, list[float]],
) -> tuple[list[list[float]], list[list[float]], list[list[float]], list[list[float]]]:
    pair_x = [list(row) for row in arrays.get("pair_x_base", [])]
    pair_valid = [list(row) for row in arrays.get("pair_valid_base", [])]
    pair_modalities = [list(row) for row in arrays.get("pair_modalities", [])]
    critical = [float(value) for value in arrays.get("critical_unknown", [])]
    semantic_records = meta.get("semantic_records", [])
    for index, record in enumerate(semantic_records):
        if index >= len(pair_x):
            break
        left_id = str(record.get("left_text_id", ""))
        right_id = str(record.get("right_text_id", ""))
        if left_id not in embeddings or right_id not in embeddings:
            continue
        proj_left = _project_embedding(embeddings[left_id])
        proj_right = _project_embedding(embeddings[right_id])
        for dim in range(PROJECTED_DIM):
            pair_x[index][dim] = abs(proj_left[dim] - proj_right[dim])
            pair_x[index][PROJECTED_DIM + dim] = (
                proj_left[dim] * proj_right[dim]
            )
            pair_valid[index][dim] = 1.0
            pair_valid[index][PROJECTED_DIM + dim] = 1.0
        maxsim = train_pair.tiled_maxsim([proj_left], [proj_right])
        pair_x[index][256:264] = [float(value) for value in maxsim]
        pair_valid[index][256:264] = [1.0] * 8
        pair_modalities[index][0] = 1.0
        pair_modalities[index][1] = 1.0
    return pair_x, pair_valid, pair_modalities, critical


def build_train_pack(out_dir: str | Path) -> dict[str, Any]:
    """Assemble ``train_pack.npz`` normalise (stats train) et vues R0..R3."""
    output_root = Path(out_dir)
    meta_path = output_root / "pack_meta.json"
    features_path = output_root / "features_pack.npz"
    if not meta_path.is_file() or not features_path.is_file():
        raise ValueError("pack_meta.json/features_pack.npz absents: lancer extract_features")
    meta = json.loads(meta_path.read_text(encoding="utf-8"))
    arrays = read_npz(features_path)
    embeddings, index_payload = _load_embeddings(output_root)
    pair_x_raw, pair_valid_raw, pair_modalities_raw, critical = (
        _augment_features_with_embeddings(meta, arrays, embeddings)
    )
    semantic_records = meta.get("semantic_records", [])
    if not semantic_records:
        pair_x_raw = []
        pair_valid_raw = []
        pair_modalities_raw = []
    stats = meta.get("feature_stats", {})
    mean = [float(value) for value in stats.get("mean", [0.0] * PAIR_FEATURE_DIM)]
    std = [
        float(value) if float(value) > 0.0 else 1.0
        for value in stats.get("std", [1.0] * PAIR_FEATURE_DIM)
    ]
    if len(mean) != PAIR_FEATURE_DIM or len(std) != PAIR_FEATURE_DIM:
        raise ValueError("feature_stats mean/std doivent avoir 328 entrees")
    normalized_rows: list[list[float]] = []
    view_x_rows: list[list[list[float]]] = []
    view_valid_rows: list[list[list[float]]] = []
    view_modalities_rows: list[list[list[float]]] = []
    for index in range(len(semantic_records)):
        raw = pair_x_raw[index]
        valid = pair_valid_raw[index]
        modalities = pair_modalities_raw[index]
        normalized = train_pair.normalize_pair_features(raw, valid, mean, std)
        normalized_rows.append(normalized)
        views_x, views_valid, views_modalities = _build_pair_views(
            normalized, valid, modalities
        )
        for view_index in range(4):
            views_x[view_index] = [
                value * mask
                for value, mask in zip(
                    views_x[view_index], views_valid[view_index], strict=True
                )
            ]
        view_x_rows.append(views_x)
        view_valid_rows.append(views_valid)
        view_modalities_rows.append(views_modalities)

    cost_records = meta.get("cost_records", [])
    sites = arrays.get("site", [])
    contexts = arrays.get("context", [])
    contexts_valid = arrays.get("context_valid", [])
    cost_pooled: list[list[float]] = []
    cost_context: list[list[float]] = []
    cost_valid: list[list[float]] = []
    embeddings_present = 1.0 if embeddings else 0.0
    for index in range(len(cost_records)):
        site = sites[index] if index < len(sites) else [0.0] * SITE_DIM
        context = list(contexts[index]) if index < len(contexts) else [0.0] * CONTEXT_DIM
        if len(context) >= 7:
            context[6] = embeddings_present
        valid = (
            list(contexts_valid[index])
            if index < len(contexts_valid)
            else [1.0] * CONTEXT_DIM
        )
        cost_pooled.append(_pooled_from_site(site))
        cost_context.append(context)
        cost_valid.append(valid)

    pack_arrays: dict[str, Any] = {
        "pair_x": normalized_rows or [[0.0] * PAIR_FEATURE_DIM],
        "pair_valid": pair_valid_raw or [[0.0] * PAIR_FEATURE_DIM],
        "pair_modalities": pair_modalities_raw or [[0.0] * 8],
        "view_x": view_x_rows
        or [[[0.0] * PAIR_FEATURE_DIM for _ in range(4)]],
        "view_valid": view_valid_rows
        or [[[0.0] * PAIR_FEATURE_DIM for _ in range(4)]],
        "view_modalities": view_modalities_rows
        or [[[0.0] * 8 for _ in range(4)]],
        "cost_pooled": cost_pooled or [[0.0] * 256],
        "cost_context": cost_context or [[0.0] * CONTEXT_DIM],
        "cost_valid": cost_valid or [[0.0] * CONTEXT_DIM],
    }
    pack_path = write_npz(output_root / "train_pack.npz", pack_arrays)
    meta["schema_train_pack"] = SCHEMA_TRAIN_PACK
    meta["train_pack"] = {
        "path": str(pack_path),
        "n_semantic": len(semantic_records),
        "n_cost": len(cost_records),
        "embeddings_present": bool(embeddings),
        "embeddings_count": len(embeddings),
        "embedding_manifest_sha256": index_payload.get("manifest_sha256"),
    }
    _write_json_atomic(meta_path, meta)
    return {
        "train_pack": str(pack_path),
        "pack_meta": str(meta_path),
        "n_semantic": len(semantic_records),
        "n_cost": len(cost_records),
        "embeddings_present": bool(embeddings),
        "embeddings_count": len(embeddings),
    }


def validate_exported_bundle(bundle_dir: str | Path) -> dict[str, Any]:
    """Valide manifeste, calibration et les 4 graphes ONNX ABI v1."""
    root = Path(bundle_dir)
    manifest_path = root / "manifest.json"
    if not manifest_path.is_file():
        raise ValueError(f"manifest.json absent: {manifest_path}")
    manifest = verify_manifest(manifest_path, root)
    calibration_path = root / "calibration.json"
    calibration = json.loads(calibration_path.read_text(encoding="utf-8"))
    export.validate_calibration_payload(calibration)
    features_path = root / "features.json"
    features = json.loads(features_path.read_text(encoding="utf-8"))
    if features.get("version") != "F1/1" or len(features.get("feature_names", [])) != 328:
        raise ValueError("features.json non conforme F1/1")
    graph_contracts: dict[str, Any] = {}
    for graph_name in sorted(export.GRAPH_ABI):
        payload = (root / graph_name).read_bytes()
        parsed = export.validate_onnx_contract(payload, graph_name)
        graph_contracts[graph_name] = {
            "opsets": parsed["opsets"],
            "nodes": len(parsed["graph"]["nodes"]),
        }
    return {
        "manifest_sha256": sha256_file(manifest_path),
        "manifest": manifest,
        "calibration": calibration,
        "features_version": features["version"],
        "graphs": graph_contracts,
        "profile_files": sorted(entry["path"] for entry in manifest["files"]),
    }


def run_train_bundle(
    out_dir: str | Path,
    *,
    execute_real: bool = False,
    spend_limit_usd: float | None = 0.0,
    credit_usd: float | None = None,
    db_path: str | Path | None = None,
    timeout_s: float = TRAIN_MAX_TIMEOUT_S,
    budget_cap_usd: float = 10.0,
    model_name: str = "sci-poc-v1",
    git_commit: str = "unknown",
    remote_runner: Any = None,
    volume_cleaner: Any = None,
) -> dict[str, Any]:
    output_root = Path(out_dir)
    pack_info = build_train_pack(output_root)
    result = execute_modal_train_bundle(
        train_pack_path=pack_info["train_pack"],
        pack_meta_path=pack_info["pack_meta"],
        destination=output_root / "bundle",
        db_path=db_path or (output_root / "budget.sqlite3"),
        credit_usd=credit_usd,
        spend_limit_usd=spend_limit_usd,
        timeout_s=timeout_s,
        budget_cap_usd=budget_cap_usd,
        execute_real=execute_real,
        model_name=model_name,
        git_commit=git_commit,
        remote_runner=remote_runner,
        volume_cleaner=volume_cleaner,
    )
    result["stage"] = "train_bundle"
    result["train_pack"] = pack_info
    bundle_dir = Path(result["destination"]) if "destination" in result else None
    if execute_real and bundle_dir is not None and bundle_dir.is_dir():
        result["bundle_validation"] = validate_exported_bundle(bundle_dir)
    return result


# --- Etape 5: ablation B1-B10 et axe cout --------------------------------


def _safe_b1(left: str, right: str) -> float:
    try:
        return float(baselines.b1_similarity_sources(left, right))
    except Exception:
        return 0.0


def _safe_b2(left: str, right: str) -> float:
    try:
        return float(baselines.b2_similarity(left, right))
    except Exception:
        return 0.0


def _cosine(left: Sequence[float], right: Sequence[float]) -> float:
    if len(left) != len(right) or not left:
        return 0.0
    dot = sum(float(a) * float(b) for a, b in zip(left, right, strict=True))
    norm_left = math.sqrt(sum(float(a) * float(a) for a in left))
    norm_right = math.sqrt(sum(float(b) * float(b) for b in right))
    if norm_left <= 0.0 or norm_right <= 0.0:
        return 0.0
    return max(-1.0, min(1.0, dot / (norm_left * norm_right)))


def _rank_normalize(values: Sequence[float | None]) -> list[float | None]:
    present = [value for value in values if value is not None]
    if not present:
        return [None] * len(values)
    ordered = sorted(present)
    minimum = ordered[0]
    maximum = ordered[-1]
    span = maximum - minimum
    output: list[float | None] = []
    for value in values:
        if value is None:
            output.append(None)
        elif span <= 1e-12:
            output.append(0.5)
        else:
            output.append((float(value) - minimum) / span)
    return output


def _reciprocal_rank_fusion(
    modality_scores: Mapping[str, Sequence[float | None]]
) -> list[float | None]:
    names = sorted(modality_scores)
    if not names:
        return []
    length = len(modality_scores[names[0]])
    ranks: dict[str, list[int | None]] = {}
    for name in names:
        scores = modality_scores[name]
        indexed = [
            (index, float(score))
            for index, score in enumerate(scores)
            if score is not None
        ]
        indexed.sort(key=lambda item: (-item[1], item[0]))
        rank_map: dict[int, int] = {}
        for position, (index, _score) in enumerate(indexed, start=1):
            rank_map[index] = position
        ranks[name] = [rank_map.get(index) for index in range(length)]
    fused: list[float | None] = []
    for index in range(length):
        total = 0.0
        count = 0
        for name in names:
            rank = ranks[name][index]
            if rank is not None:
                total += 1.0 / (60.0 + rank)
                count += 1
        fused.append(total / count if count else None)
    return fused


def _binary_grid_metrics(
    records: Sequence[Mapping[str, Any]],
    scores: Sequence[float | None],
    *,
    grid: str,
    threshold: float = 0.5,
    probabilities: Sequence[float | None] | None = None,
    abstained: Sequence[bool] | None = None,
) -> dict[str, Any]:
    truths: list[bool] = []
    predictions: list[bool | None] = []
    probs: list[float] = []
    for index, record in enumerate(records):
        label = str(record.get("label", "F")).strip().upper()
        try:
            if grid == "strict":
                truth = label_to_binary(label, grid="strict")
            else:
                truth = label_to_binary(
                    label,
                    grid="operational",
                    b_applicable=bool(record.get("b_applicable", True)),
                )
        except Exception:
            truth = None
        if truth is None:
            continue
        score = scores[index] if index < len(scores) else None
        is_abstained = bool(abstained[index]) if abstained is not None else False
        if score is None or is_abstained:
            prediction: bool | None = None
        else:
            prediction = float(score) >= threshold
        truths.append(bool(truth))
        predictions.append(prediction)
        probability = (
            probabilities[index]
            if probabilities is not None and index < len(probabilities)
            else (float(score) if score is not None else None)
        )
        if probability is not None:
            probs.append(max(0.0, min(1.0, float(probability))))
    y_true: list[Any] = [1 if truth else 0 for truth in truths]
    y_pred: list[Any] = [
        None if prediction is None else (1 if prediction else 0)
        for prediction in predictions
    ]
    metrics = binary_metrics(y_true, y_pred).to_dict()
    metrics["n_truth"] = len(truths)
    metrics["n_scored"] = len(probs)
    if probs and len(probs) == len(truths):
        metrics["ece"] = ece(y_true, probs)
        metrics["brier"] = brier_score(y_true, probs)
    else:
        metrics["ece"] = None
        metrics["brier"] = None
    return metrics


def _view_logits(
    bundle_dir: Path,
    x_norm: Sequence[float],
    valid: Sequence[float],
    modalities: Sequence[float],
    *,
    pair_payload: bytes | None = None,
) -> list[tuple[float, float]]:
    views_x, views_valid, views_modalities = _build_pair_views(
        x_norm, valid, modalities
    )
    payload = pair_payload or (bundle_dir / "pair.onnx").read_bytes()
    logits: list[tuple[float, float]] = []
    for view_index in range(4):
        outputs = export.run_onnx_graph(
            payload,
            {
                "x": views_x[view_index],
                "valid": views_valid[view_index],
                "modalities": views_modalities[view_index],
            },
        )
        values = outputs["logits"]
        logits.append((float(values[0]), float(values[1])))
    return logits


def _g4_bounded_check(left: str, right: str) -> str:
    """Verification bornee du contrat Python (identite AST alpha-normalisee)."""
    try:
        left_norm = baselines.canonical_ast_dump(left)
        right_norm = baselines.canonical_ast_dump(right)
    except Exception:
        return "inconclusive"
    if left_norm == right_norm:
        return "proved"
    try:
        left_tree = ast.parse(left)
        right_tree = ast.parse(right)
    except SyntaxError:
        return "inconclusive"
    if ast.dump(left_tree) != ast.dump(right_tree):
        return "counterexample"
    return "conclusive_unknown"


def _cost_predictions_deterministic(
    source: str, model_record: Mapping[str, Any]
) -> dict[str, Any]:
    cpu_class, peak_class, already_optimal = _deterministic_complexity(source)
    return {
        "cpu_class": cpu_class,
        "peak_class": peak_class,
        "flagged_improvement": not already_optimal,
        "prob_already_optimal": 1.0 if already_optimal else 0.0,
        "uncertainty": 0.0,
        "quantiles": None,
        "complexity_label": model_record.get("complexity_label"),
    }


def _student_cost_prediction(
    bundle_dir: Path,
    pooled: Sequence[float],
    context: Sequence[float],
    valid: Sequence[float],
) -> dict[str, Any]:
    payload = (bundle_dir / "cost.onnx").read_bytes()
    outputs = export.run_onnx_graph(
        payload,
        {"pooled": list(pooled), "context": list(context), "valid": list(valid)},
    )
    classes = outputs["classes"]
    cpu_logits = [float(value) for value in classes[0:7]]
    peak_logits = [float(value) for value in classes[7:14]]
    cpu_class = COST_CLASSES[
        max(range(len(cpu_logits)), key=lambda index: cpu_logits[index])
    ]
    peak_class = COST_CLASSES[
        max(range(len(peak_logits)), key=lambda index: peak_logits[index])
    ]
    flags = outputs["flags"]
    prob_optimal = train_pair.sigmoid(float(flags[0]))
    uncertainty = train_pair.sigmoid(float(flags[1]))
    raw_quantiles = outputs["quantiles"]
    quantiles: list[dict[str, float]] = []
    for slot in range(train_cost.COST_QUANTILES):
        base = float(raw_quantiles[slot * 3])
        lower_raw = float(raw_quantiles[slot * 3 + 1])
        upper_raw = float(raw_quantiles[slot * 3 + 2])
        lower, median, upper = train_cost.ordered_quantiles(base, lower_raw, upper_raw)
        quantiles.append({"lower": lower, "median": median, "upper": upper})
    return {
        "cpu_class": cpu_class,
        "peak_class": peak_class,
        "prob_already_optimal": prob_optimal,
        "uncertainty": uncertainty,
        "flagged_improvement": prob_optimal < 0.05 and uncertainty <= 0.10,
        "flagged_improvement_threshold_0_5": prob_optimal < 0.5,
        "quantiles": quantiles,
    }


def _summarise_cost_predictions(
    records: Sequence[Mapping[str, Any]],
    predictions: Sequence[Mapping[str, Any]],
) -> dict[str, Any]:
    if not records:
        return {
            "status": "no_records",
            "n": 0,
            "cpu": None,
            "peak": None,
            "fpr_optimal": None,
            "recall_improvable": None,
            "spearman_quantile": None,
            "kendall_quantile": None,
        }
    cpu_truth = [str(record.get("cpu_class", "O(1)")) for record in records]
    peak_truth = [str(record.get("peak_class", "O(1)")) for record in records]
    cpu_pred = [str(prediction.get("cpu_class", "O(1)")) for prediction in predictions]
    peak_pred = [str(prediction.get("peak_class", "O(1)")) for prediction in predictions]
    cpu_metrics = cost_metrics(cpu_truth, cpu_pred)
    peak_metrics = cost_metrics(peak_truth, peak_pred)
    cpu_rank = cost_rank_correlations(cpu_truth, cpu_pred)
    peak_rank = cost_rank_correlations(peak_truth, peak_pred)
    is_optimal = [bool(record.get("is_optimal", False)) for record in records]
    flagged = [bool(prediction.get("flagged_improvement", False)) for prediction in predictions]
    flagged_05 = [
        bool(prediction.get("flagged_improvement_threshold_0_5", flagged[index]))
        for index, prediction in enumerate(predictions)
    ]
    fpr = optimal_false_positive_rate(is_optimal, flagged)
    fpr_05 = optimal_false_positive_rate(is_optimal, flagged_05)
    improvement_indices = [
        index
        for index, record in enumerate(records)
        if bool(record.get("is_improvement", not record.get("is_optimal", False)))
    ]
    recall_improvable = (
        sum(1 for index in improvement_indices if flagged[index])
        / len(improvement_indices)
        if improvement_indices
        else None
    )
    quantile_targets: list[float] = []
    quantile_predictions: list[float] = []
    for index, record in enumerate(records):
        prediction = predictions[index]
        quantiles = prediction.get("quantiles")
        targets = record.get("quantile_targets")
        if (
            isinstance(quantiles, Sequence)
            and len(quantiles) == 5
            and isinstance(targets, Sequence)
        ):
            for slot in range(5):
                quantile_targets.append(float(targets[slot]))
                quantile_predictions.append(float(quantiles[slot]["median"]))
    return {
        "status": "measured",
        "n": len(records),
        "n_optimal": fpr["optimal_total"],
        "n_improvable": len(improvement_indices),
        "cpu": {
            "metrics": cpu_metrics,
            "rank_correlations": cpu_rank,
            "exact_accuracy": (
                1.0 - cpu_metrics["exact_error_rate"]
                if cpu_metrics["exact_error_rate"] is not None
                else None
            ),
        },
        "peak": {
            "metrics": peak_metrics,
            "rank_correlations": peak_rank,
            "exact_accuracy": (
                1.0 - peak_metrics["exact_error_rate"]
                if peak_metrics["exact_error_rate"] is not None
                else None
            ),
        },
        "rank_correlations": {
            "cpu": cpu_rank,
            "peak": peak_rank,
        },
        "fpr_optimal": fpr,
        "fpr_optimal_threshold_0_5": fpr_05,
        "recall_improvable": recall_improvable,
        "spearman_quantile": (
            spearman_correlation(quantile_targets, quantile_predictions)
            if quantile_targets
            else None
        ),
        "kendall_quantile": (
            kendall_tau_b(quantile_targets, quantile_predictions)
            if quantile_targets
            else None
        ),
        "n_quantile_scored": len(quantile_targets),
    }


def _evaluate_split(
    split_name: str,
    *,
    meta: Mapping[str, Any],
    arrays: Mapping[str, Any],
    texts: Mapping[str, str],
    embeddings: Mapping[str, list[float]],
    blosum: Mapping[str, Any] | None,
    bundle_dir: Path | None,
    pair_x_augmented: Sequence[Sequence[float]],
    pair_valid_augmented: Sequence[Sequence[float]],
    pair_modalities_augmented: Sequence[Sequence[float]],
) -> dict[str, Any]:
    semantic_records = [
        record
        for record in meta.get("semantic_records", [])
        if record.get("split") == split_name
    ]
    all_semantic = list(meta.get("semantic_records", []))
    semantic_indices = [
        index
        for index, record in enumerate(all_semantic)
        if record.get("split") == split_name
    ]
    mean = [float(value) for value in meta["feature_stats"]["mean"]]
    std = [float(value) if float(value) > 0.0 else 1.0 for value in meta["feature_stats"]["std"]]
    normalized_by_index: dict[int, list[float]] = {}
    for index in semantic_indices:
        normalized_by_index[index] = train_pair.normalize_pair_features(
            pair_x_augmented[index],
            pair_valid_augmented[index],
            mean,
            std,
        )
    left_texts = [
        texts.get(str(record.get("left_text_id")), "") for record in semantic_records
    ]
    right_texts = [
        texts.get(str(record.get("right_text_id")), "") for record in semantic_records
    ]
    b1 = [_safe_b1(left, right) for left, right in zip(left_texts, right_texts, strict=True)]
    b2 = [_safe_b2(left, right) for left, right in zip(left_texts, right_texts, strict=True)]

    def structural_sim(index: int) -> float:
        raw = arrays["pair_x_base"][index]
        blast_score = float(raw[BLAST_OFFSET]) if len(raw) > BLAST_OFFSET else 0.0
        ir_indices = [IR_OFFSET + family * 3 for family in range(8)]
        ir_values = [
            float(raw[position]) for position in ir_indices if position < len(raw)
        ]
        ir_score = sum(ir_values) / len(ir_values) if ir_values else 0.0
        return max(0.0, min(1.0, 0.6 * blast_score + 0.4 * ir_score))

    b3 = [structural_sim(index) for index in semantic_indices]
    b4_values: list[float | None] = []
    for record in semantic_records:
        left_id = str(record.get("left_text_id", ""))
        right_id = str(record.get("right_text_id", ""))
        if left_id in embeddings and right_id in embeddings:
            b4_values.append(
                0.5 * (_cosine(embeddings[left_id], embeddings[right_id]) + 1.0)
            )
        else:
            b4_values.append(None)
    b4_available = any(value is not None for value in b4_values)

    blosum_scores: list[float | None] = []
    if blosum is not None:
        for left, right in zip(left_texts, right_texts, strict=True):
            left_tokens = _opcode_tokens(left)
            right_tokens = _opcode_tokens(right)
            matcher = SequenceMatcher(None, left_tokens, right_tokens, autojunk=False)
            pairs_of_scores: list[float] = []
            for tag, i1, i2, j1, _j2 in matcher.get_opcodes():
                if tag == "equal":
                    for offset in range(i2 - i1):
                        score = fit_blosum.score_for_token_pair(
                            blosum, left_tokens[i1 + offset], right_tokens[j1 + offset]
                        )
                        if score is not None:
                            pairs_of_scores.append(float(score))
            if pairs_of_scores:
                average = sum(pairs_of_scores) / len(pairs_of_scores)
                blosum_scores.append((average + 12.0) / 24.0)
            else:
                blosum_scores.append(None)
    else:
        blosum_scores = [None] * len(semantic_records)

    modalities_for_b7: dict[str, Sequence[float | None]] = {
        "B1": b1,
        "B2": b2,
        "B3": b3,
    }
    if b4_available:
        modalities_for_b7["B4"] = b4_values
    if any(value is not None for value in blosum_scores):
        modalities_for_b7["blosum"] = blosum_scores
    fused_rrf = _reciprocal_rank_fusion(modalities_for_b7)
    b7_rank = _rank_normalize(fused_rrf)
    static_scores: list[float] = []
    for index in semantic_indices:
        raw = arrays["pair_x_base"][index]
        ir_values = [
            float(raw[IR_OFFSET + family * 3])
            for family in range(8)
            if IR_OFFSET + family * 3 < len(raw)
        ]
        static_scores.append(
            sum(ir_values) / len(ir_values) if ir_values else 0.0
        )
    b8_scores: list[float | None] = []
    for index, fused in enumerate(b7_rank):
        if fused is None:
            b8_scores.append(None)
        else:
            b8_scores.append(0.5 * fused + 0.5 * static_scores[index])

    baselines_report: dict[str, Any] = {}
    for name, scores, status in (
        ("B1", b1, "measured"),
        ("B2", b2, "measured"),
        ("B3", b3, "measured"),
        ("B4", b4_values, "measured" if b4_available else "artifact_unavailable"),
        ("B5", None, "not_applicable"),
        ("B6", None, "not_applicable"),
        ("B7", b7_rank, "measured"),
        ("B8", b8_scores, "measured"),
    ):
        if scores is None:
            baselines_report[name] = {
                "status": status,
                "reason": (
                    "LLVM IR2Vec absent (Python uniquement)"
                    if name == "B5"
                    else "Checkpoint FAIR LLVM absent (Python uniquement)"
                ),
                "strict": None,
                "operational": None,
            }
            continue
        entry: dict[str, Any] = {"status": status}
        if name == "B4":
            entry["model"] = "nomic-ai/CodeRankEmbed@98f12e89dacca707cdd54906eaf675dd92d0118f"
        if name == "B7":
            entry["modalities"] = sorted(modalities_for_b7)
            entry["rrf_raw"] = fused_rrf
        entry["scores"] = [None if value is None else float(value) for value in scores]
        entry["strict"] = _binary_grid_metrics(
            semantic_records, list(scores), grid="strict"
        )
        entry["operational"] = _binary_grid_metrics(
            semantic_records, list(scores), grid="operational"
        )
        baselines_report[name] = entry

    b9_strict = None
    b9_operational = None
    b10_strict = None
    b10_operational = None
    r3_to_r0_report: dict[str, Any] | None = None
    b10_report: dict[str, Any] = {
        "status": "artifact_unavailable" if bundle_dir is None else "measured",
        "verifier": "python_ast_contract_bounded",
        "z3_available": False,
        "checked": 0,
        "proved": 0,
        "counterexamples": 0,
        "inconclusive": 0,
        "proof_rate": None,
        "heavy_call_avoidance_rate": None,
    }
    if bundle_dir is not None:
        calibration = json.loads((bundle_dir / "calibration.json").read_text(encoding="utf-8"))
        route = calibration["routes"]["full-fp32"]
        temperature = float(route["temperature"])
        temperature_f = float(route["temperature_f"])
        tau = float(route["tau"])
        max_f = float(route["max_f"])
        q_pair = [float(value) for value in route["q_pair_r0_r3"]]
        pair_payload = (bundle_dir / "pair.onnx").read_bytes()
        b9_scores: list[float | None] = []
        b9_probs: list[float | None] = []
        b9_abstained: list[bool] = []
        b10_scores: list[float | None] = []
        b10_probs: list[float | None] = []
        b10_abstained: list[bool] = []
        degradation_records: list[dict[str, Any]] = []
        for offset, record in enumerate(semantic_records):
            index = semantic_indices[offset]
            logits = _view_logits(
                bundle_dir,
                normalized_by_index[index],
                pair_valid_augmented[index],
                pair_modalities_augmented[index],
                pair_payload=pair_payload,
            )
            projection = train_pair.project_monotone_r0_r3(
                logits, temperature, temperature_f
            )
            p_final = float(projection.p)
            q_final = q_pair[3]
            in_zero = p_final <= q_final + 1e-12
            in_one = p_final >= 1.0 - q_final - 1e-12
            predicted_class = None
            if in_zero and not in_one:
                predicted_class = 0
            elif in_one and not in_zero:
                predicted_class = 1
            if predicted_class == 1 and p_final < tau:
                predicted_class = None
            if predicted_class == 0 and p_final >= tau:
                predicted_class = None
            abstained = bool(
                projection.contradiction
                or projection.u > max_f
                or predicted_class is None
                or float(record.get("critical_unknown_fraction", 0.0)) > 0.40
            )
            b9_probs.append(p_final)
            b9_abstained.append(abstained)
            b9_scores.append(p_final)
            left = texts.get(str(record.get("left_text_id")), "")
            right = texts.get(str(record.get("right_text_id")), "")
            verdict = _g4_bounded_check(left, right)
            b10_report["checked"] += 1
            if verdict == "proved":
                b10_report["proved"] += 1
            elif verdict == "counterexample":
                b10_report["counterexamples"] += 1
            else:
                b10_report["inconclusive"] += 1
            if verdict == "proved":
                b10_scores.append(1.0)
                b10_probs.append(1.0)
                b10_abstained.append(False)
            elif verdict == "counterexample":
                b10_scores.append(0.0)
                b10_probs.append(0.0)
                b10_abstained.append(False)
            else:
                b10_scores.append(None)
                b10_probs.append(None)
                b10_abstained.append(True)
            label = str(record.get("label", "")).strip().upper()
            if label in {"A", "D"}:
                degradation_records.append(
                    {
                        "label": label,
                        "probability_r3": float(projection.p_by_level[3]),
                        "probability_r0": float(projection.p_by_level[0]),
                        "component": str(
                            record.get("near_dup_group")
                            or record.get("family")
                            or record.get("example_id")
                        ),
                    }
                )
        b9_entry = {
            "status": "measured",
            "strict": _binary_grid_metrics(
                semantic_records,
                b9_scores,
                grid="strict",
                probabilities=b9_probs,
                abstained=b9_abstained,
            ),
            "operational": _binary_grid_metrics(
                semantic_records,
                b9_scores,
                grid="operational",
                probabilities=b9_probs,
                abstained=b9_abstained,
            ),
            "abstention_rate": (
                sum(1 for flag in b9_abstained if flag) / len(b9_abstained)
                if b9_abstained
                else None
            ),
            "q_pair_r0_r3": q_pair,
            "temperature": temperature,
            "temperature_f": temperature_f,
        }
        baselines_report["B9"] = b9_entry
        b9_strict = b9_entry["strict"]
        b9_operational = b9_entry["operational"]
        if degradation_records:
            r3_to_r0_report = degradation_r3_to_r0(
                degradation_records,
                n_resamples=256,
                seed=DEFAULT_SEED,
            )
        b10_entry = {
            "status": "measured",
            "strict": _binary_grid_metrics(
                semantic_records,
                b10_scores,
                grid="strict",
                probabilities=b10_probs,
                abstained=b10_abstained,
            ),
            "operational": _binary_grid_metrics(
                semantic_records,
                b10_scores,
                grid="operational",
                probabilities=b10_probs,
                abstained=b10_abstained,
            ),
            "verification": dict(b10_report),
        }
        baselines_report["B10"] = b10_entry
        b10_strict = b10_entry["strict"]
        b10_operational = b10_entry["operational"]
        total_checked = b10_report["checked"]
        b10_report["proof_rate"] = (
            (b10_report["proved"] + b10_report["counterexamples"]) / total_checked
            if total_checked
            else None
        )
        b10_report["heavy_call_avoidance_rate"] = (
            b10_report["inconclusive"] / total_checked if total_checked else None
        )
        b10_entry["verification"] = dict(b10_report)
    else:
        for name in ("B9", "B10"):
            baselines_report[name] = {
                "status": "artifact_unavailable",
                "reason": "Bundle exporter absent (train_bundle non execute)",
                "strict": None,
                "operational": None,
            }

    cost_records = [
        record
        for record in meta.get("cost_records", [])
        if record.get("split") == split_name
    ]
    cost_indices = [
        index
        for index, record in enumerate(meta.get("cost_records", []))
        if record.get("split") == split_name
    ]
    determinist_preds: list[dict[str, Any]] = []
    student_preds: list[dict[str, Any]] = []
    cost_bundle_available = (
        bundle_dir is not None and (bundle_dir / "cost.onnx").is_file()
    )
    sites = arrays.get("site", [])
    contexts = arrays.get("context", [])
    contexts_valid = arrays.get("context_valid", [])
    for offset, record in enumerate(cost_records):
        index = cost_indices[offset]
        source = texts.get(str(record.get("text_id")), "")
        determinist_preds.append(
            _cost_predictions_deterministic(source, record)
        )
        if cost_bundle_available:
            pooled = _pooled_from_site(sites[index])
            context = list(contexts[index]) if index < len(contexts) else [0.0] * CONTEXT_DIM
            if embeddings:
                context[6] = 1.0
            valid = (
                list(contexts_valid[index])
                if index < len(contexts_valid)
                else [1.0] * CONTEXT_DIM
            )
            student_preds.append(
                _student_cost_prediction(bundle_dir, pooled, context, valid)
            )
    cost_report = {
        "sci_cost_deterministic": _summarise_cost_predictions(
            cost_records, determinist_preds
        ),
        "cost_student_onnx": (
            _summarise_cost_predictions(cost_records, student_preds)
            if cost_bundle_available
            else {
                "status": "artifact_unavailable",
                "reason": "cost.onnx absent (bundle exporter non execute)",
                "n": len(cost_records),
                "cpu": None,
                "peak": None,
                "fpr_optimal": None,
                "recall_improvable": None,
            }
        ),
        "comparison": {
            "n": len(cost_records),
            "student_available": cost_bundle_available,
        },
    }

    return {
        "split": split_name,
        "counts": {
            "semantic": len(semantic_records),
            "cost": len(cost_records),
            "labels": dict(
                sorted(
                    Counter(
                        str(record.get("label")) for record in semantic_records
                    ).items()
                )
            ),
        },
        "semantic_baselines": baselines_report,
        "r3_to_r0_degradation": r3_to_r0_report,
        "g4_verification": b10_report,
        "cost": cost_report,
        "b9_strict": b9_strict,
        "b9_operational": b9_operational,
        "b10_strict": b10_strict,
        "b10_operational": b10_operational,
    }


def _render_ablation_markdown(report: Mapping[str, Any]) -> str:
    lines = [
        "# Phase 4 Ablation Report",
        "",
        f"- Schema: `{report.get('schema')}`",
        f"- Generated: `{report.get('generated_at_utc')}`",
        f"- Feature stats source: `{report.get('feature_stats', {}).get('source')}`",
        "- Label F is never used as a negative binary label.",
        "",
    ]
    for split_name in ("validation", "test"):
        split_report = report["splits"].get(split_name, {})
        lines.append(f"## Split `{split_name}`")
        lines.append("")
        lines.append(
            "| Baseline | Statut | Strict F1 | Strict P | Strict R | Op F1 | Op P | Op R |"
        )
        lines.append("|---|---|---:|---:|---:|---:|---:|---:|")
        for baseline_id in (
            "B1",
            "B2",
            "B3",
            "B4",
            "B5",
            "B6",
            "B7",
            "B8",
            "B9",
            "B10",
        ):
            entry = split_report.get("semantic_baselines", {}).get(baseline_id, {})
            strict = entry.get("strict") or {}
            operational = entry.get("operational") or {}

            def fmt(value: Any) -> str:
                return f"{value:.4f}" if isinstance(value, (int, float)) else "null"

            lines.append(
                f"| {baseline_id} | {entry.get('status', 'missing')} | "
                f"{fmt(strict.get('f1'))} | {fmt(strict.get('precision'))} | "
                f"{fmt(strict.get('recall'))} | {fmt(operational.get('f1'))} | "
                f"{fmt(operational.get('precision'))} | "
                f"{fmt(operational.get('recall'))} |"
            )
        lines.append("")
        lines.append("### Cost axis")
        lines.append("")
        cost = split_report.get("cost", {})
        for model_name in ("sci_cost_deterministic", "cost_student_onnx"):
            entry = cost.get(model_name, {})
            lines.append(
                f"- `{model_name}`: status={entry.get('status')}, n={entry.get('n')}, "
                f"cpu_accuracy={(entry.get('cpu') or {}).get('exact_accuracy')}, "
                f"peak_accuracy={(entry.get('peak') or {}).get('exact_accuracy')}, "
                f"fpr_optimal={(entry.get('fpr_optimal') or {}).get('false_positive_rate')}, "
                f"recall_improvable={entry.get('recall_improvable')}, "
                f"spearman_quantile={entry.get('spearman_quantile')}, "
                f"kendall_quantile={entry.get('kendall_quantile')}"
            )
        degradation = split_report.get("r3_to_r0_degradation")
        if degradation:
            lines.append(
                f"- R3->R0 degradation passed: {degradation.get('passed')} "
                f"(n_records={degradation.get('n_records')})"
            )
        lines.append("")
    return "\n".join(lines) + "\n"


def run_evaluate_ablation(
    dataset_dir: str | Path,
    out_dir: str | Path,
    *,
    seed: int = DEFAULT_SEED,
) -> dict[str, Any]:
    """Evalue la cascade B1-B10 et l'axe cout sur validation et test."""
    dataset_root = Path(dataset_dir)
    output_root = Path(out_dir)
    meta_path = output_root / "pack_meta.json"
    features_path = output_root / "features_pack.npz"
    if not meta_path.is_file() or not features_path.is_file():
        raise ValueError("pack_meta.json/features_pack.npz absents: lancer extract_features")
    meta = json.loads(meta_path.read_text(encoding="utf-8"))
    arrays = read_npz(features_path)
    texts = {
        str(record["item_id"]): str(record["source"])
        for record in _read_jsonl(output_root / "unique_texts.jsonl")
    }
    embeddings, embed_index = _load_embeddings(output_root)
    blosum_path = output_root / "code_blosum.json"
    blosum = (
        json.loads(blosum_path.read_text(encoding="utf-8"))
        if blosum_path.is_file()
        else None
    )
    bundle_dir = output_root / "bundle"
    if not (bundle_dir / "manifest.json").is_file():
        bundle_dir = None
    pair_x_aug, pair_valid_aug, pair_modalities_aug, _critical = (
        _augment_features_with_embeddings(meta, arrays, embeddings)
    )
    split_reports = {
        split_name: _evaluate_split(
            split_name,
            meta=meta,
            arrays=arrays,
            texts=texts,
            embeddings=embeddings,
            blosum=blosum,
            bundle_dir=bundle_dir,
            pair_x_augmented=pair_x_aug,
            pair_valid_augmented=pair_valid_aug,
            pair_modalities_augmented=pair_modalities_aug,
        )
        for split_name in ("validation", "test")
    }
    models: dict[str, Any] = {
        "encoder": {
            "model_id": MODEL_ID,
            "revision": MODEL_REVISION,
            "embeddings_available": bool(embeddings),
            "embedding_manifest_sha256": embed_index.get("manifest_sha256"),
        },
        "blosum_digest": blosum.get("digest") if blosum else None,
        "bundle_manifest_sha256": (
            sha256_file(bundle_dir / "manifest.json") if bundle_dir else None
        ),
    }
    report: dict[str, Any] = {
        "schema": SCHEMA_ABLATION,
        "generated_at_utc": datetime.now(UTC).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "dataset_dir": str(dataset_root),
        "seed": seed,
        "feature_stats": {
            "source": meta.get("feature_stats", {}).get("source"),
            "train_count": meta.get("feature_stats", {}).get("train_count"),
        },
        "splits_counts": {
            split_name: split_reports[split_name]["counts"]
            for split_name in split_reports
        },
        "validation_subsplit_counts": meta.get("validation_subsplit_counts"),
        "feature_backend": meta.get("feature_backend"),
        "models": models,
        "splits": split_reports,
        "ablations": {
            "semantic_cascade": [
                "B1",
                "B2",
                "B3",
                "B4",
                "B7",
                "B8",
                "B9",
                "B10",
            ],
            "cost_axis": ["sci_cost_deterministic", "cost_student_onnx"],
            "label_f_policy": "excluded_from_binary_denominators_never_negative",
            "r3_to_r0_policy": "paired_masked_views_monotone_projection",
        },
        "notes": [
            "Labels F sont exclus des grilles binaires et ne sont jamais traites comme negatifs.",
            "B5/B6 sont inapplicables sur le sous-ensemble Python (LLVM IR2Vec/FAIR absents).",
            (
                "B10 utilise la verification bornee du contrat AST Python "
                "(Z3 indisponible hors ligne)."
            ),
        ],
    }
    report_path = _write_json_atomic(output_root / "ablation_report.json", report)
    markdown_path = output_root / "ablation_report.md"
    markdown_path.write_text(
        _render_ablation_markdown(report), encoding="utf-8", newline="\n"
    )
    return {
        "stage": "evaluate_ablation",
        "report_json": str(report_path),
        "report_md": str(markdown_path),
        "splits": {
            split_name: {
                "semantic": split_reports[split_name]["counts"]["semantic"],
                "cost": split_reports[split_name]["counts"]["cost"],
                "baselines": sorted(
                    split_reports[split_name]["semantic_baselines"]
                ),
            }
            for split_name in split_reports
        },
        "bundle_available": bundle_dir is not None,
    }


# --- CLI -------------------------------------------------------------------


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="python -m sci_ml_jobs.run_phase4",
        description=(
            "Orchestrateur Phase 4 hors ligne par defaut (--dry-run, 0 $ GPU)."
        ),
    )
    parser.add_argument(
        "--stage",
        required=True,
        choices=[
            "extract_features",
            "fit_blosum",
            "pilot_b4",
            "train_bundle",
            "evaluate_ablation",
            "all",
        ],
    )
    parser.add_argument("--dataset", type=Path, required=True)
    parser.add_argument("--sci-bin", type=Path, default=None)
    parser.add_argument("--out-dir", type=Path, required=True)
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--execute-real", action="store_true")
    parser.add_argument("--spend-limit-usd", type=float, default=None)
    parser.add_argument("--credit-usd", type=float, default=None)
    parser.add_argument("--timeout-s", type=float, default=None)
    parser.add_argument("--budget-cap-usd", type=float, default=None)
    parser.add_argument("--db", type=Path, default=None)
    parser.add_argument("--model-name", default="sci-poc-v1")
    parser.add_argument("--git-commit", default="unknown")
    parser.add_argument("--seed", type=int, default=DEFAULT_SEED)
    return parser


def _run_stage(
    stage: str,
    *,
    dataset: Path,
    out_dir: Path,
    sci_bin: Path | None,
    execute_real: bool,
    spend_limit_usd: float | None,
    credit_usd: float | None,
    timeout_s: float | None,
    budget_cap_usd: float | None,
    db_path: Path | None,
    model_name: str,
    git_commit: str,
    seed: int,
) -> dict[str, Any]:
    if stage == "extract_features":
        return extract_features(dataset, out_dir, sci_bin=sci_bin, seed=seed)
    if stage == "fit_blosum":
        return run_fit_blosum(dataset, out_dir, seed=seed)
    if stage == "pilot_b4":
        return run_pilot_b4(
            out_dir,
            execute_real=execute_real,
            spend_limit_usd=spend_limit_usd,
            credit_usd=credit_usd,
            db_path=db_path,
            timeout_s=timeout_s or EMBED_MAX_TIMEOUT_S,
            budget_cap_usd=(
                budget_cap_usd
                if budget_cap_usd is not None
                else DEFAULT_PILOT_B4_CAP_USD
            ),
            git_commit=git_commit,
        )
    if stage == "train_bundle":
        return run_train_bundle(
            out_dir,
            execute_real=execute_real,
            spend_limit_usd=spend_limit_usd,
            credit_usd=credit_usd,
            db_path=db_path,
            timeout_s=timeout_s or TRAIN_MAX_TIMEOUT_S,
            budget_cap_usd=budget_cap_usd if budget_cap_usd is not None else 10.0,
            model_name=model_name,
            git_commit=git_commit,
        )
    if stage == "evaluate_ablation":
        return run_evaluate_ablation(dataset, out_dir, seed=seed)
    if stage == "all":
        results: dict[str, Any] = {}
        results["extract_features"] = extract_features(
            dataset, out_dir, sci_bin=sci_bin, seed=seed
        )
        results["fit_blosum"] = run_fit_blosum(dataset, out_dir, seed=seed)
        results["pilot_b4"] = run_pilot_b4(
            out_dir,
            execute_real=execute_real,
            spend_limit_usd=spend_limit_usd,
            credit_usd=credit_usd,
            db_path=db_path,
            timeout_s=timeout_s or EMBED_MAX_TIMEOUT_S,
            budget_cap_usd=(
                budget_cap_usd
                if budget_cap_usd is not None
                else DEFAULT_PILOT_B4_CAP_USD
            ),
            git_commit=git_commit,
        )
        results["train_bundle"] = run_train_bundle(
            out_dir,
            execute_real=execute_real,
            spend_limit_usd=spend_limit_usd,
            credit_usd=credit_usd,
            db_path=db_path,
            timeout_s=timeout_s or TRAIN_MAX_TIMEOUT_S,
            budget_cap_usd=budget_cap_usd if budget_cap_usd is not None else 10.0,
            model_name=model_name,
            git_commit=git_commit,
        )
        results["evaluate_ablation"] = run_evaluate_ablation(
            dataset, out_dir, seed=seed
        )
        return {"stage": "all", "stages": results}
    raise ValueError(f"stage inconnue: {stage}")


def main(argv: Sequence[str] | None = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)
    if args.dry_run and args.execute_real:
        print(json.dumps({"error": "conflicting_modes"}, sort_keys=True), file=sys.stderr)
        return 2
    execute_real = bool(args.execute_real)
    if execute_real and (args.spend_limit_usd is None or args.credit_usd is None):
        print(
            json.dumps(
                {
                    "error": "guards_required",
                    "message": (
                        "--execute-real exige --spend-limit-usd 0 et --credit-usd"
                    ),
                },
                sort_keys=True,
            ),
            file=sys.stderr,
        )
        return 1
    try:
        result = _run_stage(
            args.stage,
            dataset=args.dataset,
            out_dir=args.out_dir,
            sci_bin=args.sci_bin,
            execute_real=execute_real,
            spend_limit_usd=args.spend_limit_usd,
            credit_usd=args.credit_usd,
            timeout_s=args.timeout_s,
            budget_cap_usd=args.budget_cap_usd,
            db_path=args.db,
            model_name=args.model_name,
            git_commit=args.git_commit,
            seed=args.seed,
        )
    except (BudgetError, CampaignError, ValueError, OSError, json.JSONDecodeError) as exc:
        print(
            json.dumps(
                {"error": type(exc).__name__, "message": str(exc)}, sort_keys=True
            ),
            file=sys.stderr,
        )
        return 1
    print(json.dumps(result, indent=2, sort_keys=True, default=str))
    return 0


__all__ = [
    "SCHEMA_ABLATION",
    "SCHEMA_FEATURES",
    "VALIDATION_SUBSPLITS",
    "build_train_pack",
    "build_arg_parser",
    "extract_features",
    "main",
    "read_npz",
    "run_evaluate_ablation",
    "run_fit_blosum",
    "run_pilot_b4",
    "run_train_bundle",
    "validate_exported_bundle",
    "write_npz",
]


if __name__ == "__main__":
    raise SystemExit(main())
