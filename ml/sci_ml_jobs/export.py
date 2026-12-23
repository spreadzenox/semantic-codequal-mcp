"""Export ONNX opset 17 FP32 et packaging ABI v1 pour ``crates/sci-ml``.

L'encodeur protobuf est en Python standard: il permet de produire et valider
les quatre graphes hors ligne sans installer PyTorch, NumPy ni onnxruntime.
Les poids peuvent aussi provenir de tenseurs NumPy/PyTorch via ``.tolist()``.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import struct
import tempfile
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any

from .manifest import build_manifest, write_manifest
from .train_pair import FEATURE_DIMENSIONS, PAIR_FEATURE_DIM, feature_names

ALLOWED_OPERATORS: frozenset[str] = frozenset(
    {"Gemm", "Add", "Mul", "Concat", "Relu", "Reshape"}
)
EXPECTED_OPSET = 17
REQUIRED_BUNDLE_FILES: tuple[str, ...] = (
    "calibration.json",
    "cost.onnx",
    "features.json",
    "pair.onnx",
    "project.onnx",
    "site.onnx",
)

GRAPH_ABI: dict[str, dict[str, Any]] = {
    "project.onnx": {
        "inputs": [("embedding", (1, 768))],
        "outputs": [("projected", (1, 128))],
    },
    "pair.onnx": {
        "inputs": [("x", (1, 328)), ("valid", (1, 328)), ("modalities", (1, 8))],
        "outputs": [("logits", (1, 2))],
    },
    "site.onnx": {
        "inputs": [("site", (1, 32)), ("valid", (1, 32))],
        "outputs": [("hidden", (1, 64))],
    },
    "cost.onnx": {
        "inputs": [("pooled", (1, 256)), ("context", (1, 8)), ("valid", (1, 8))],
        "outputs": [
            ("classes", (1, 2, 7)),
            ("quantiles", (1, 5, 3)),
            ("flags", (1, 2)),
        ],
    },
}

WEIGHT_SHAPES: dict[str, tuple[int, ...]] = {
    "project_weight": (768, 128),
    "project_bias": (128,),
    "pair_fc1_weight": (336, 128),
    "pair_fc1_bias": (128,),
    "pair_fc2_weight": (128, 64),
    "pair_fc2_bias": (64,),
    "pair_fc3_weight": (64, 2),
    "pair_fc3_bias": (2,),
    "site_fc1_weight": (32, 64),
    "site_fc1_bias": (64,),
    "cost_fc1_weight": (256, 32),
    "cost_fc1_bias": (32,),
    "cost_classes_a_weight": (32, 14),
    "cost_classes_a_bias": (14,),
    "cost_classes_b_weight": (8, 14),
    "cost_classes_b_bias": (14,),
    "cost_quantiles_weight": (256, 15),
    "cost_quantiles_bias": (15,),
    "cost_flags_weight": (8, 2),
    "cost_flags_bias": (2,),
}

WEIGHT_ALIASES: dict[str, tuple[str, ...]] = {
    "project_weight": ("project_weight", "project.weight", "projection.weight"),
    "project_bias": ("project_bias", "project.bias", "projection.bias"),
    "pair_fc1_weight": ("pair_fc1_weight", "pair.fc1.weight", "pair.linear1.weight"),
    "pair_fc1_bias": ("pair_fc1_bias", "pair.fc1.bias", "pair.linear1.bias"),
    "pair_fc2_weight": ("pair_fc2_weight", "pair.fc2.weight", "pair.linear2.weight"),
    "pair_fc2_bias": ("pair_fc2_bias", "pair.fc2.bias", "pair.linear2.bias"),
    "pair_fc3_weight": ("pair_fc3_weight", "pair.fc3.weight", "pair.linear3.weight"),
    "pair_fc3_bias": ("pair_fc3_bias", "pair.fc3.bias", "pair.linear3.bias"),
    "site_fc1_weight": ("site_fc1_weight", "site.fc1.weight", "site.weight"),
    "site_fc1_bias": ("site_fc1_bias", "site.fc1.bias", "site.bias"),
    "cost_fc1_weight": ("cost_fc1_weight", "cost.fc1.weight", "cost.w_c1"),
    "cost_fc1_bias": ("cost_fc1_bias", "cost.fc1.bias", "cost.b_c1"),
    "cost_classes_a_weight": (
        "cost_classes_a_weight",
        "cost.classes_a.weight",
        "cost.w_c2",
    ),
    "cost_classes_a_bias": (
        "cost_classes_a_bias",
        "cost.classes_a.bias",
        "cost.b_c2",
    ),
    "cost_classes_b_weight": (
        "cost_classes_b_weight",
        "cost.classes_b.weight",
        "cost.w_ctx",
    ),
    "cost_classes_b_bias": (
        "cost_classes_b_bias",
        "cost.classes_b.bias",
        "cost.b_ctx",
    ),
    "cost_quantiles_weight": (
        "cost_quantiles_weight",
        "cost.quantiles.weight",
        "cost.w_q",
    ),
    "cost_quantiles_bias": (
        "cost_quantiles_bias",
        "cost.quantiles.bias",
        "cost.b_q",
    ),
    "cost_flags_weight": ("cost_flags_weight", "cost.flags.weight", "cost.w_f"),
    "cost_flags_bias": ("cost_flags_bias", "cost.flags.bias", "cost.b_f"),
}


class ExportError(ValueError):
    """Erreur de contrat ABI/ONNX lors de l'export."""


# --- Encodage protobuf ONNX minimaliste -----------------------------------


def _varint(value: int) -> bytes:
    if value < 0:
        value &= (1 << 64) - 1
    out = bytearray()
    while True:
        byte = value & 0x7F
        value >>= 7
        if value == 0:
            out.append(byte)
            return bytes(out)
        out.append(byte | 0x80)


def _key(field: int, wire: int) -> bytes:
    return _varint((field << 3) | wire)


def _field_varint(field: int, value: int) -> bytes:
    return _key(field, 0) + _varint(value)


def _field_bytes(field: int, payload: bytes) -> bytes:
    return _key(field, 2) + _varint(len(payload)) + payload


def _field_string(field: int, text: str) -> bytes:
    return _field_bytes(field, text.encode("utf-8"))


def _encode_node(
    op_type: str,
    name: str,
    inputs: Sequence[str],
    outputs: Sequence[str],
    attrs: Sequence[tuple[str, Any]] = (),
) -> bytes:
    out = bytearray()
    for item in inputs:
        out.extend(_field_string(1, item))
    for item in outputs:
        out.extend(_field_string(2, item))
    out.extend(_field_string(3, name))
    out.extend(_field_string(4, op_type))
    for attr_name, value in attrs:
        attr = bytearray()
        attr.extend(_field_string(1, attr_name))
        if isinstance(value, bool):
            value = int(value)
        if isinstance(value, int):
            attr.extend(_field_varint(3, value))
            attr.extend(_field_varint(20, 2))
        elif isinstance(value, float):
            attr.extend(_key(2, 5))
            attr.extend(struct.pack("<f", value))
            attr.extend(_field_varint(20, 1))
        elif isinstance(value, str):
            attr.extend(_field_string(4, value))
            attr.extend(_field_varint(20, 3))
        else:
            raise ExportError(f"attribut ONNX non supporte: {attr_name}={value!r}")
        out.extend(_field_bytes(5, bytes(attr)))
    return bytes(out)


def _encode_tensor_f32(name: str, dims: Sequence[int], values: Sequence[float]) -> bytes:
    expected = 1
    for dim in dims:
        expected *= int(dim)
    if len(values) != expected:
        raise ExportError(f"tenseur {name}: attendu {expected} valeurs, recu {len(values)}")
    for index, value in enumerate(values):
        if not math.isfinite(float(value)):
            raise ExportError(f"tenseur {name}[{index}] non fini")
    out = bytearray()
    for dim in dims:
        out.extend(_field_varint(1, int(dim)))
    out.extend(_field_varint(2, 1))
    raw = struct.pack(f"<{expected}f", *(float(value) for value in values))
    out.extend(_field_bytes(9, raw))
    out.extend(_field_string(8, name))
    return bytes(out)


def _encode_tensor_i64(name: str, dims: Sequence[int], values: Sequence[int]) -> bytes:
    expected = 1
    for dim in dims:
        expected *= int(dim)
    if len(values) != expected:
        raise ExportError(f"tenseur {name}: attendu {expected} valeurs, recu {len(values)}")
    out = bytearray()
    for dim in dims:
        out.extend(_field_varint(1, int(dim)))
    out.extend(_field_varint(2, 7))
    for value in values:
        out.extend(_field_varint(7, int(value)))
    out.extend(_field_string(8, name))
    return bytes(out)


def _encode_value_info_f32(name: str, shape: Sequence[int]) -> bytes:
    out = bytearray()
    out.extend(_field_string(1, name))
    dims = bytearray()
    for dim in shape:
        dims.extend(_field_bytes(1, _field_varint(1, int(dim))))
    tensor = bytearray()
    tensor.extend(_field_varint(1, 1))
    tensor.extend(_field_bytes(2, bytes(dims)))
    tensor_type = bytearray()
    tensor_type.extend(_field_bytes(1, bytes(tensor)))
    out.extend(_field_bytes(2, bytes(tensor_type)))
    return bytes(out)


def build_onnx_model(
    *,
    graph_name: str,
    nodes: Sequence[bytes],
    initializers: Sequence[bytes],
    inputs: Sequence[tuple[str, Sequence[int]]],
    outputs: Sequence[tuple[str, Sequence[int]]],
    opset: int = EXPECTED_OPSET,
) -> bytes:
    """Assemble un ModelProto ONNX FP32 minimaliste (opset 17 par defaut)."""
    graph = bytearray()
    for node in nodes:
        graph.extend(_field_bytes(1, node))
    graph.extend(_field_string(2, graph_name))
    for initializer in initializers:
        graph.extend(_field_bytes(5, initializer))
    for name, shape in inputs:
        graph.extend(_field_bytes(11, _encode_value_info_f32(name, shape)))
    for name, shape in outputs:
        graph.extend(_field_bytes(12, _encode_value_info_f32(name, shape)))
    model = bytearray()
    model.extend(_field_varint(1, 8))
    model.extend(_field_string(2, "sci-ml-jobs"))
    model.extend(_field_bytes(7, bytes(graph)))
    opset_message = _field_varint(2, opset)
    model.extend(_field_bytes(8, opset_message))
    return bytes(model)


# --- Normalisation des poids ----------------------------------------------


def _materialize(value: Any) -> Any:
    if hasattr(value, "detach"):
        value = value.detach()
    if hasattr(value, "cpu"):
        value = value.cpu()
    if hasattr(value, "tolist"):
        return value.tolist()
    return value


def _shape_of(value: Any) -> tuple[int, ...] | None:
    shape = getattr(value, "shape", None)
    if shape is not None:
        try:
            return tuple(int(dim) for dim in shape)
        except TypeError:
            pass
    if isinstance(value, (list, tuple)):
        if value and isinstance(value[0], (list, tuple)):
            return (len(value), len(value[0]))
        return (len(value),)
    return None


def _flatten(value: Any) -> list[float]:
    materialized = _materialize(value)
    if hasattr(value, "shape") and not isinstance(materialized, (list, tuple)):
        materialized = list(materialized)
    if not isinstance(materialized, (list, tuple)):
        materialized = list(materialized)
    output: list[float] = []

    def visit(item: Any) -> None:
        if isinstance(item, (list, tuple)):
            for child in item:
                visit(child)
        else:
            if isinstance(item, bool) or not isinstance(item, (int, float)):
                raise ExportError(f"poids non numerique: {item!r}")
            number = float(item)
            if not math.isfinite(number):
                raise ExportError("poids non fini")
            output.append(number)

    visit(materialized)
    return output


def _transpose_matrix(flat: Sequence[float], rows: int, cols: int) -> list[float]:
    return [flat[row * cols + col] for col in range(cols) for row in range(rows)]


def normalize_weights(weights: Mapping[str, Any]) -> dict[str, list[float]]:
    """Normalise les aliases et transpose les matrices Linear (out, in) -> (in, out)."""
    if not isinstance(weights, Mapping):
        raise ExportError("weights doit etre un mapping")
    normalized: dict[str, list[float]] = {}
    for canonical, expected_shape in WEIGHT_SHAPES.items():
        source_key = next(
            (alias for alias in WEIGHT_ALIASES[canonical] if alias in weights), None
        )
        if source_key is None:
            raise ExportError(f"poids manquant: {canonical}")
        value = weights[source_key]
        flat = _flatten(value)
        expected_total = math.prod(expected_shape)
        if len(flat) != expected_total:
            raise ExportError(
                f"{source_key}: {len(flat)} valeurs != attendu {expected_total} "
                f"pour {canonical}{expected_shape}"
            )
        if len(expected_shape) == 2:
            rows, cols = expected_shape
            source_shape = _shape_of(value)
            if source_shape is None and isinstance(_materialize(value), (list, tuple)):
                materialized = _materialize(value)
                if materialized and isinstance(materialized[0], (list, tuple)):
                    source_shape = (len(materialized), len(materialized[0]))
            if source_shape is not None and len(source_shape) == 1:
                # Liste plate: convention canonique row-major (in, out).
                source_shape = None
            if source_shape == (cols, rows) and rows != cols:
                flat = _transpose_matrix(flat, cols, rows)
            elif source_shape not in (None, expected_shape, (cols, rows)):
                raise ExportError(
                    f"{source_key}: forme {source_shape} incompatible avec {expected_shape}"
                )
        normalized[canonical] = flat
    return normalized


def default_weights(seed: int = 42) -> dict[str, list[float]]:
    """Poids synthetiques deterministes pour les tests hors ligne (0 $ GPU)."""

    def matrix(rows: int, cols: int, salt: int) -> list[list[float]]:
        state = (seed * 1000003 + salt * 9176 + 17) & 0xFFFFFFFF
        output: list[list[float]] = []
        for _ in range(rows):
            line: list[float] = []
            for _ in range(cols):
                state = (1664525 * state + 1013904223) & 0xFFFFFFFF
                unit = (state / 0xFFFFFFFF) * 2.0 - 1.0
                line.append(round(unit * 0.05, 6))
            output.append(line)
        return output

    def vector(length: int, salt: int) -> list[float]:
        return matrix(1, length, salt)[0]

    weights: dict[str, Any] = {
        "project_weight": matrix(768, 128, 1),
        "project_bias": vector(128, 2),
        "pair_fc1_weight": matrix(336, 128, 3),
        "pair_fc1_bias": vector(128, 4),
        "pair_fc2_weight": matrix(128, 64, 5),
        "pair_fc2_bias": vector(64, 6),
        "pair_fc3_weight": matrix(64, 2, 7),
        "pair_fc3_bias": vector(2, 8),
        "site_fc1_weight": matrix(32, 64, 9),
        "site_fc1_bias": vector(64, 10),
        "cost_fc1_weight": matrix(256, 32, 11),
        "cost_fc1_bias": vector(32, 12),
        "cost_classes_a_weight": matrix(32, 14, 13),
        "cost_classes_a_bias": vector(14, 14),
        "cost_classes_b_weight": matrix(8, 14, 15),
        "cost_classes_b_bias": vector(14, 16),
        "cost_quantiles_weight": matrix(256, 15, 17),
        "cost_quantiles_bias": vector(15, 18),
        "cost_flags_weight": matrix(8, 2, 19),
        "cost_flags_bias": vector(2, 20),
    }
    return normalize_weights(weights)


# --- Construction des graphes ---------------------------------------------


def _graph_project(weights: Mapping[str, Sequence[float]]) -> bytes:
    node = _encode_node("Gemm", "project_gemm", ["embedding", "W_proj", "B_proj"], ["projected"])
    return build_onnx_model(
        graph_name="project",
        nodes=[node],
        initializers=[
            _encode_tensor_f32("W_proj", (768, 128), weights["project_weight"]),
            _encode_tensor_f32("B_proj", (1, 128), weights["project_bias"]),
        ],
        inputs=[("embedding", (1, 768))],
        outputs=[("projected", (1, 128))],
    )


def _graph_pair(weights: Mapping[str, Sequence[float]]) -> bytes:
    nodes = [
        _encode_node("Mul", "mask_x", ["x", "valid"], ["xv"]),
        _encode_node(
            "Concat",
            "concat_modalities",
            ["xv", "modalities"],
            ["feat"],
            [("axis", 1)],
        ),
        _encode_node("Gemm", "pair_fc1", ["feat", "W_pair_fc1", "B_pair_fc1"], ["h1_pre"]),
        _encode_node("Relu", "pair_relu1", ["h1_pre"], ["h1"]),
        _encode_node("Gemm", "pair_fc2", ["h1", "W_pair_fc2", "B_pair_fc2"], ["h2_pre"]),
        _encode_node("Relu", "pair_relu2", ["h2_pre"], ["h2"]),
        _encode_node("Gemm", "pair_fc3", ["h2", "W_pair_fc3", "B_pair_fc3"], ["logits_raw"]),
        _encode_node(
            "Reshape",
            "pair_reshape",
            ["logits_raw", "shape_pair"],
            ["logits"],
        ),
    ]
    initializers = [
        _encode_tensor_f32("W_pair_fc1", (336, 128), weights["pair_fc1_weight"]),
        _encode_tensor_f32("B_pair_fc1", (1, 128), weights["pair_fc1_bias"]),
        _encode_tensor_f32("W_pair_fc2", (128, 64), weights["pair_fc2_weight"]),
        _encode_tensor_f32("B_pair_fc2", (1, 64), weights["pair_fc2_bias"]),
        _encode_tensor_f32("W_pair_fc3", (64, 2), weights["pair_fc3_weight"]),
        _encode_tensor_f32("B_pair_fc3", (1, 2), weights["pair_fc3_bias"]),
        _encode_tensor_i64("shape_pair", (2,), (1, 2)),
    ]
    return build_onnx_model(
        graph_name="pair",
        nodes=nodes,
        initializers=initializers,
        inputs=[("x", (1, 328)), ("valid", (1, 328)), ("modalities", (1, 8))],
        outputs=[("logits", (1, 2))],
    )


def _graph_site(weights: Mapping[str, Sequence[float]]) -> bytes:
    nodes = [
        _encode_node("Mul", "mask_site", ["site", "valid"], ["sv"]),
        _encode_node("Gemm", "site_fc1", ["sv", "W_site", "B_site"], ["h0"]),
        _encode_node("Relu", "site_relu", ["h0"], ["hidden"]),
    ]
    initializers = [
        _encode_tensor_f32("W_site", (32, 64), weights["site_fc1_weight"]),
        _encode_tensor_f32("B_site", (1, 64), weights["site_fc1_bias"]),
    ]
    return build_onnx_model(
        graph_name="site",
        nodes=nodes,
        initializers=initializers,
        inputs=[("site", (1, 32)), ("valid", (1, 32))],
        outputs=[("hidden", (1, 64))],
    )


def _graph_cost(weights: Mapping[str, Sequence[float]]) -> bytes:
    nodes = [
        _encode_node("Gemm", "cost_fc1", ["pooled", "W_c1", "B_c1"], ["h0"]),
        _encode_node("Relu", "cost_relu", ["h0"], ["hidden"]),
        _encode_node("Gemm", "cost_classes_a", ["hidden", "W_c2", "B_c2"], ["classes_a"]),
        _encode_node("Mul", "cost_mask_ctx", ["context", "valid"], ["ctx_valid"]),
        _encode_node("Gemm", "cost_classes_b", ["ctx_valid", "W_ctx", "B_ctx"], ["classes_b"]),
        _encode_node("Add", "cost_classes_add", ["classes_a", "classes_b"], ["classes_raw"]),
        _encode_node(
            "Reshape",
            "cost_classes_reshape",
            ["classes_raw", "shape_classes"],
            ["classes"],
        ),
        _encode_node("Gemm", "cost_quantiles", ["pooled", "W_q", "B_q"], ["quantiles_raw"]),
        _encode_node(
            "Reshape",
            "cost_quantiles_reshape",
            ["quantiles_raw", "shape_quantiles"],
            ["quantiles"],
        ),
        _encode_node("Gemm", "cost_flags", ["ctx_valid", "W_f", "B_f"], ["flags"]),
    ]
    initializers = [
        _encode_tensor_f32("W_c1", (256, 32), weights["cost_fc1_weight"]),
        _encode_tensor_f32("B_c1", (1, 32), weights["cost_fc1_bias"]),
        _encode_tensor_f32("W_c2", (32, 14), weights["cost_classes_a_weight"]),
        _encode_tensor_f32("B_c2", (1, 14), weights["cost_classes_a_bias"]),
        _encode_tensor_f32("W_ctx", (8, 14), weights["cost_classes_b_weight"]),
        _encode_tensor_f32("B_ctx", (1, 14), weights["cost_classes_b_bias"]),
        _encode_tensor_f32("W_q", (256, 15), weights["cost_quantiles_weight"]),
        _encode_tensor_f32("B_q", (1, 15), weights["cost_quantiles_bias"]),
        _encode_tensor_f32("W_f", (8, 2), weights["cost_flags_weight"]),
        _encode_tensor_f32("B_f", (1, 2), weights["cost_flags_bias"]),
        _encode_tensor_i64("shape_classes", (3,), (1, 2, 7)),
        _encode_tensor_i64("shape_quantiles", (3,), (1, 5, 3)),
    ]
    return build_onnx_model(
        graph_name="cost",
        nodes=nodes,
        initializers=initializers,
        inputs=[("pooled", (1, 256)), ("context", (1, 8)), ("valid", (1, 8))],
        outputs=[
            ("classes", (1, 2, 7)),
            ("quantiles", (1, 5, 3)),
            ("flags", (1, 2)),
        ],
    )


def build_graphs(weights: Mapping[str, Any]) -> dict[str, bytes]:
    normalized = normalize_weights(weights)
    return {
        "project.onnx": _graph_project(normalized),
        "pair.onnx": _graph_pair(normalized),
        "site.onnx": _graph_site(normalized),
        "cost.onnx": _graph_cost(normalized),
    }


# --- JSON features/calibration --------------------------------------------


def _sha256_text(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def build_features_json(
    mean: Sequence[float] | None = None,
    std: Sequence[float] | None = None,
) -> dict[str, Any]:
    mean_values = [0.0] * PAIR_FEATURE_DIM if mean is None else [float(v) for v in mean]
    std_values = [1.0] * PAIR_FEATURE_DIM if std is None else [float(v) for v in std]
    if len(mean_values) != PAIR_FEATURE_DIM or len(std_values) != PAIR_FEATURE_DIM:
        raise ExportError(f"mean/std doivent avoir {PAIR_FEATURE_DIM} entrees")
    for index, value in enumerate(mean_values):
        if not math.isfinite(value):
            raise ExportError(f"mean[{index}] non fini")
    for index, value in enumerate(std_values):
        if not math.isfinite(value) or value <= 0.0:
            raise ExportError(f"std[{index}] doit etre fini et > 0")
    return {
        "version": "F1/1",
        "dimensions": dict(FEATURE_DIMENSIONS),
        "feature_names": feature_names(),
        "mean": mean_values,
        "std": std_values,
    }


def _is_sha256_hex(value: Any) -> bool:
    return (
        isinstance(value, str)
        and len(value) == 64
        and all(char in "0123456789abcdefABCDEF" for char in value)
    )


def make_calibration(
    *,
    temperature: float,
    temperature_f: float,
    tau: float,
    max_f: float,
    q_pair_r0_r3: Sequence[float],
    q_cost: Sequence[float],
    audit_passed: bool,
    encoder_sha256: str,
    split_sha256: str,
    alpha: float = 0.05,
    normalizer_version: str = "N1/1",
    blast_version: int = 1,
    cost_catalog: str = "sci-cost-catalog/1.0.0",
    route_name: str = "full-fp32",
) -> dict[str, Any]:
    """Construit un payload calibration.json strictement conforme au contrat."""
    route = {
        "temperature": float(temperature),
        "temperature_f": float(temperature_f),
        "tau": float(tau),
        "max_f": float(max_f),
        "q_pair_r0_r3": [float(v) for v in q_pair_r0_r3],
        "q_cost": [float(v) for v in q_cost],
        "audit_passed": bool(audit_passed),
    }
    payload = {
        "abi": 1,
        "opset": EXPECTED_OPSET,
        "normalizer_version": normalizer_version,
        "blast_version": int(blast_version),
        "cost_catalog": cost_catalog,
        "encoder_sha256": encoder_sha256.lower(),
        "split_sha256": split_sha256.lower(),
        "alpha": float(alpha),
        "routes": {route_name: route},
    }
    validate_calibration_payload(payload)
    return payload


def validate_calibration_payload(payload: Mapping[str, Any]) -> None:
    required = {
        "abi",
        "opset",
        "normalizer_version",
        "blast_version",
        "cost_catalog",
        "encoder_sha256",
        "split_sha256",
        "alpha",
        "routes",
    }
    if set(payload) != required:
        raise ExportError(f"calibration.json: champs attendus {sorted(required)}")
    if payload["abi"] != 1 or isinstance(payload["abi"], bool):
        raise ExportError("abi doit valoir 1")
    if payload["opset"] != EXPECTED_OPSET or isinstance(payload["opset"], bool):
        raise ExportError("opset doit valoir 17")
    for name in ("normalizer_version", "cost_catalog"):
        value = payload[name]
        if not isinstance(value, str) or not value.strip():
            raise ExportError(f"{name} doit etre une chaine non vide")
    blast_version = payload["blast_version"]
    if isinstance(blast_version, bool) or not isinstance(blast_version, int) or blast_version <= 0:
        raise ExportError("blast_version doit etre un entier > 0")
    for name in ("encoder_sha256", "split_sha256"):
        if not _is_sha256_hex(payload[name]):
            raise ExportError(f"{name} doit etre un digest 64 hex")
    alpha = payload["alpha"]
    if (
        isinstance(alpha, bool)
        or not isinstance(alpha, (int, float))
        or not math.isfinite(alpha)
        or not (0.0 < alpha < 1.0)
    ):
        raise ExportError("alpha doit etre dans (0, 1)")
    routes = payload["routes"]
    if not isinstance(routes, Mapping) or not routes:
        raise ExportError("routes doit etre un objet non vide")
    for route_name, route in routes.items():
        if not isinstance(route_name, str) or not route_name:
            raise ExportError("nom de route invalide")
        if not isinstance(route, Mapping):
            raise ExportError(f"route {route_name} invalide")
        expected_route_keys = {
            "temperature",
            "temperature_f",
            "tau",
            "max_f",
            "q_pair_r0_r3",
            "q_cost",
            "audit_passed",
        }
        if set(route) != expected_route_keys:
            raise ExportError(f"route {route_name}: champs invalides")
        for key in ("temperature", "temperature_f"):
            value = route[key]
            if (
                isinstance(value, bool)
                or not isinstance(value, (int, float))
                or not math.isfinite(value)
                or value <= 0.0
            ):
                raise ExportError(f"route {route_name}: {key} doit etre > 0")
        tau = route["tau"]
        if (
            isinstance(tau, bool)
            or not isinstance(tau, (int, float))
            or not math.isfinite(tau)
            or not (0.0 < tau < 1.0)
        ):
            raise ExportError(f"route {route_name}: tau doit etre dans (0, 1)")
        max_f = route["max_f"]
        if (
            isinstance(max_f, bool)
            or not isinstance(max_f, (int, float))
            or not math.isfinite(max_f)
            or not (0.0 <= max_f <= 1.0)
        ):
            raise ExportError(f"route {route_name}: max_f doit etre dans [0, 1]")
        q_pair = route["q_pair_r0_r3"]
        if not isinstance(q_pair, list) or len(q_pair) != 4:
            raise ExportError(f"route {route_name}: q_pair_r0_r3 doit avoir 4 entrees")
        for value in q_pair:
            if (
                isinstance(value, bool)
                or not isinstance(value, (int, float))
                or not math.isfinite(value)
                or not (0.0 <= value <= 1.0)
            ):
                raise ExportError(f"route {route_name}: q_pair_r0_r3 hors [0, 1]")
        q_cost = route["q_cost"]
        if not isinstance(q_cost, list) or len(q_cost) != 5:
            raise ExportError(f"route {route_name}: q_cost doit avoir 5 entrees")
        for value in q_cost:
            if (
                isinstance(value, bool)
                or not isinstance(value, (int, float))
                or not math.isfinite(value)
                or value < 0.0
            ):
                raise ExportError(f"route {route_name}: q_cost doit etre fini >= 0")
        if not isinstance(route["audit_passed"], bool):
            raise ExportError(f"route {route_name}: audit_passed doit etre booleen")


def _write_json_atomic(path: Path, payload: Mapping[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    text = (
        json.dumps(payload, indent=2, sort_keys=True, ensure_ascii=False, allow_nan=False)
        + "\n"
    )
    handle, temp_name = tempfile.mkstemp(prefix=f".{path.name}-", suffix=".tmp", dir=path.parent)
    try:
        with os.fdopen(handle, "w", encoding="utf-8", newline="\n") as stream:
            stream.write(text)
        os.replace(temp_name, path)
    except Exception:
        Path(temp_name).unlink(missing_ok=True)
        raise


def export_bundle(
    output_dir: str | Path,
    weights: Mapping[str, Any],
    calibration: Mapping[str, Any],
    *,
    mean: Sequence[float] | None = None,
    std: Sequence[float] | None = None,
    model_name: str = "sci-poc-v1",
    git_commit: str = "unknown",
    metrics: Mapping[str, Any] | None = None,
    created_at_utc: str | None = None,
) -> dict[str, Any]:
    """Ecrit les 4 ONNX + features/calibration + manifest.json verifie."""
    root = Path(output_dir)
    if root.exists():
        allowed_existing = set(REQUIRED_BUNDLE_FILES) | {"manifest.json"}
        extras = sorted(
            entry.name for entry in root.iterdir() if entry.name not in allowed_existing
        )
        if extras:
            raise ExportError(f"Repertoire de sortie non vide (extras: {extras})")
    root.mkdir(parents=True, exist_ok=True)
    validate_calibration_payload(calibration)
    graphs = build_graphs(weights)
    for name, payload in graphs.items():
        abi = GRAPH_ABI[name]
        validate_onnx_contract(payload, name, abi)
        (root / name).write_bytes(payload)
    features_payload = build_features_json(mean, std)
    _write_json_atomic(root / "features.json", features_payload)
    _write_json_atomic(root / "calibration.json", dict(calibration))
    manifest = build_manifest(
        root,
        model_name=model_name,
        artifact_type="onnx",
        ir_version="1",
        git_commit=git_commit,
        metrics=metrics,
        created_at_utc=created_at_utc,
        files=list(REQUIRED_BUNDLE_FILES),
    )
    write_manifest(manifest, root / "manifest.json")
    return manifest


def synthetic_calibration(seed: int = 42) -> dict[str, Any]:
    """Calibration synthetique valide (audit passe) pour tests et CLI locale."""
    encoder_digest = _sha256_text(f"synthetic-encoder-{seed}")
    split_digest = _sha256_text(f"synthetic-split-{seed}")
    return make_calibration(
        temperature=1.0,
        temperature_f=1.0,
        tau=0.9,
        max_f=0.2,
        q_pair_r0_r3=[1.0, 0.8, 0.3, 0.1],
        q_cost=[0.01, 0.02, 0.03, 0.01, 0.02],
        audit_passed=True,
        encoder_sha256=encoder_digest,
        split_sha256=split_digest,
    )


# --- Lecture/validation/evaluation minimale du protobuf ONNX --------------


class _Pb:
    def __init__(self, data: bytes) -> None:
        self.data = data
        self.position = 0

    def done(self) -> bool:
        return self.position >= len(self.data)

    def varint(self) -> int:
        value = 0
        shift = 0
        for _ in range(10):
            if self.position >= len(self.data):
                raise ExportError("varint tronque")
            byte = self.data[self.position]
            self.position += 1
            value |= (byte & 0x7F) << shift
            if byte & 0x80 == 0:
                return value
            shift += 7
        raise ExportError("varint trop long")

    def key(self) -> tuple[int, int]:
        key = self.varint()
        return key >> 3, key & 0x7

    def bytes(self) -> bytes:
        length = self.varint()
        end = self.position + length
        if end > len(self.data):
            raise ExportError("champ length-delimited tronque")
        chunk = self.data[self.position : end]
        self.position = end
        return chunk

    def string(self) -> str:
        return self.bytes().decode("utf-8")

    def skip(self, wire: int) -> None:
        if wire == 0:
            self.varint()
        elif wire == 1:
            self.position += 8
        elif wire == 2:
            self.bytes()
        elif wire == 5:
            self.position += 4
        else:
            raise ExportError(f"wire type protobuf non supporte: {wire}")
        if self.position > len(self.data):
            raise ExportError("champ tronque")


def _parse_value_info(blob: bytes) -> dict[str, Any]:
    reader = _Pb(blob)
    name = ""
    elem_type = 0
    shape: list[int] = []
    while not reader.done():
        field, wire = reader.key()
        if field == 1 and wire == 2:
            name = reader.string()
        elif field == 2 and wire == 2:
            type_reader = _Pb(reader.bytes())
            while not type_reader.done():
                tfield, twire = type_reader.key()
                if tfield == 1 and twire == 2:
                    tensor_reader = _Pb(type_reader.bytes())
                    while not tensor_reader.done():
                        sfield, swire = tensor_reader.key()
                        if sfield == 1 and swire == 0:
                            elem_type = tensor_reader.varint()
                        elif sfield == 2 and swire == 2:
                            shape_reader = _Pb(tensor_reader.bytes())
                            while not shape_reader.done():
                                df, dw = shape_reader.key()
                                if df == 1 and dw == 2:
                                    dim_reader = _Pb(shape_reader.bytes())
                                    dim_value = 0
                                    while not dim_reader.done():
                                        dfield, dwire = dim_reader.key()
                                        if dfield == 1 and dwire == 0:
                                            dim_value = dim_reader.varint()
                                        else:
                                            dim_reader.skip(dwire)
                                    shape.append(dim_value)
                                else:
                                    shape_reader.skip(dw)
                        else:
                            tensor_reader.skip(swire)
                else:
                    type_reader.skip(twire)
        else:
            reader.skip(wire)
    return {"name": name, "elem_type": elem_type, "shape": tuple(shape)}


def _parse_tensor(blob: bytes) -> dict[str, Any]:
    reader = _Pb(blob)
    dims: list[int] = []
    data_type = 0
    name = ""
    raw_data = b""
    int64_data: list[int] = []
    float_data: list[float] = []
    while not reader.done():
        field, wire = reader.key()
        if field == 1 and wire == 0:
            dims.append(reader.varint())
        elif field == 1 and wire == 2:
            packed = _Pb(reader.bytes())
            while not packed.done():
                dims.append(packed.varint())
        elif field == 2 and wire == 0:
            data_type = reader.varint()
        elif field == 4 and wire == 2:
            packed = _Pb(reader.bytes())
            while not packed.done():
                float_data.append(struct.unpack("<f", struct.pack("<I", packed.varint()))[0])
        elif field == 7 and wire == 0:
            int64_data.append(reader.varint())
        elif field == 7 and wire == 2:
            packed = _Pb(reader.bytes())
            while not packed.done():
                int64_data.append(packed.varint())
        elif field == 8 and wire == 2:
            name = reader.string()
        elif field == 9 and wire == 2:
            raw_data = reader.bytes()
        else:
            reader.skip(wire)
    if data_type == 1:
        count = len(raw_data) // 4
        values = list(struct.unpack(f"<{count}f", raw_data)) if count else list(float_data)
    elif data_type == 7:
        values = [float(value) for value in int64_data]
    else:
        raise ExportError(f"type de tenseur non supporte: {data_type}")
    return {
        "name": name,
        "dims": tuple(dims),
        "data_type": data_type,
        "values": values,
        "int_values": list(int64_data),
    }


def _parse_attr(blob: bytes) -> tuple[str, Any]:
    reader = _Pb(blob)
    name = ""
    value: Any = None
    while not reader.done():
        field, wire = reader.key()
        if field == 1 and wire == 2:
            name = reader.string()
        elif field == 2 and wire == 5:
            value = struct.unpack("<f", reader.data[reader.position : reader.position + 4])[0]
            reader.position += 4
        elif field == 3 and wire == 0:
            value = reader.varint()
        elif field == 4 and wire == 2:
            value = reader.string()
        else:
            reader.skip(wire)
    return name, value


def _parse_node(blob: bytes) -> dict[str, Any]:
    reader = _Pb(blob)
    node: dict[str, Any] = {"inputs": [], "outputs": [], "attrs": {}}
    while not reader.done():
        field, wire = reader.key()
        if field == 1 and wire == 2:
            node["inputs"].append(reader.string())
        elif field == 2 and wire == 2:
            node["outputs"].append(reader.string())
        elif field == 3 and wire == 2:
            node["name"] = reader.string()
        elif field == 4 and wire == 2:
            node["op_type"] = reader.string()
        elif field == 5 and wire == 2:
            attr_name, attr_value = _parse_attr(reader.bytes())
            node["attrs"][attr_name] = attr_value
        else:
            reader.skip(wire)
    return node


def parse_onnx_model(payload: bytes) -> dict[str, Any]:
    """Parse un sous-ensemble ModelProto ONNX suffisant pour le contrat ABI."""
    reader = _Pb(payload)
    model: dict[str, Any] = {
        "ir_version": None,
        "opsets": [],
        "graph": None,
    }
    while not reader.done():
        field, wire = reader.key()
        if field == 1 and wire == 0:
            model["ir_version"] = reader.varint()
        elif field == 7 and wire == 2:
            graph_blob = reader.bytes()
            graph_reader = _Pb(graph_blob)
            graph: dict[str, Any] = {
                "nodes": [],
                "initializers": {},
                "inputs": [],
                "outputs": [],
                "name": "",
            }
            while not graph_reader.done():
                gfield, gwire = graph_reader.key()
                if gfield == 1 and gwire == 2:
                    graph["nodes"].append(_parse_node(graph_reader.bytes()))
                elif gfield == 2 and gwire == 2:
                    graph["name"] = graph_reader.string()
                elif gfield == 5 and gwire == 2:
                    tensor = _parse_tensor(graph_reader.bytes())
                    graph["initializers"][tensor["name"]] = tensor
                elif gfield == 11 and gwire == 2:
                    graph["inputs"].append(_parse_value_info(graph_reader.bytes()))
                elif gfield == 12 and gwire == 2:
                    graph["outputs"].append(_parse_value_info(graph_reader.bytes()))
                elif gfield == 15 and gwire == 2:
                    raise ExportError("initialiseurs sparse interdits")
                else:
                    graph_reader.skip(gwire)
            model["graph"] = graph
        elif field == 8 and wire == 2:
            opset_reader = _Pb(reader.bytes())
            domain = ""
            version = 0
            while not opset_reader.done():
                ofield, owire = opset_reader.key()
                if ofield == 1 and owire == 2:
                    domain = opset_reader.string()
                elif ofield == 2 and owire == 0:
                    version = opset_reader.varint()
                else:
                    opset_reader.skip(owire)
            model["opsets"].append((domain, version))
        elif field == 25 and wire == 2:
            if reader.bytes():
                raise ExportError("fonctions locales interdites")
        else:
            reader.skip(wire)
    if model["graph"] is None:
        raise ExportError("graphe ONNX absent")
    return model


def validate_onnx_contract(
    payload: bytes, graph_name: str, abi: Mapping[str, Any] | None = None
) -> dict[str, Any]:
    """Valide opset 17, operateurs allowlist, IO FP32 et formes fixes."""
    expected_abi = abi if abi is not None else GRAPH_ABI[graph_name]
    parsed = parse_onnx_model(payload)
    if not parsed["opsets"]:
        raise ExportError(f"{graph_name}: opset_import manquant")
    for domain, version in parsed["opsets"]:
        if domain not in ("", "ai.onnx"):
            raise ExportError(f"{graph_name}: domaine opset interdit {domain}")
        if version != EXPECTED_OPSET:
            raise ExportError(f"{graph_name}: opset {version} != 17")
    graph = parsed["graph"]
    if not graph["nodes"]:
        raise ExportError(f"{graph_name}: graphe sans noeuds")
    for node in graph["nodes"]:
        op_type = node.get("op_type", "")
        if op_type not in ALLOWED_OPERATORS:
            raise ExportError(f"{graph_name}: operateur interdit {op_type}")
    initializer_names = set(graph["initializers"])
    runtime_inputs = [item for item in graph["inputs"] if item["name"] not in initializer_names]
    if len(runtime_inputs) != len(expected_abi["inputs"]):
        raise ExportError(f"{graph_name}: nombre d'entrees incorrect")
    for actual, (name, shape) in zip(runtime_inputs, expected_abi["inputs"], strict=True):
        if actual["name"] != name or actual["elem_type"] != 1 or actual["shape"] != tuple(shape):
            raise ExportError(f"{graph_name}: entree {name} incompatible")
    if len(graph["outputs"]) != len(expected_abi["outputs"]):
        raise ExportError(f"{graph_name}: nombre de sorties incorrect")
    for actual, (name, shape) in zip(graph["outputs"], expected_abi["outputs"], strict=True):
        if actual["name"] != name or actual["elem_type"] != 1 or actual["shape"] != tuple(shape):
            raise ExportError(f"{graph_name}: sortie {name} incompatible")
    return parsed


def _linear(
    inputs: Sequence[float],
    weight: Sequence[float],
    bias: Sequence[float],
    rows: int,
    cols: int,
) -> list[float]:
    output = [0.0] * cols
    for row in range(rows):
        value = inputs[row]
        if value == 0.0:
            continue
        base = row * cols
        for col in range(cols):
            output[col] += value * weight[base + col]
    for col in range(cols):
        output[col] += bias[col]
    return output


def run_onnx_graph(
    payload: bytes, inputs: Mapping[str, Sequence[float]]
) -> dict[str, list[float]]:
    """Execute les operateurs allowlist du contrat sur des tenseurs 1 lot."""
    parsed = parse_onnx_model(payload)
    graph = parsed["graph"]
    values: dict[str, tuple[tuple[int, ...], list[float]]] = {}
    for name, tensor in graph["initializers"].items():
        dims = tuple(tensor["dims"])
        if tensor["data_type"] == 7:
            values[name] = (dims, [float(value) for value in tensor["int_values"]])
        else:
            values[name] = (dims, [float(value) for value in tensor["values"]])
    for info in graph["inputs"]:
        if info["name"] in graph["initializers"]:
            continue
        if info["name"] not in inputs:
            raise ExportError(f"entree manquante: {info['name']}")
        raw = inputs[info["name"]]
        values[info["name"]] = (tuple(info["shape"]), [float(value) for value in raw])

    def product(shape: Sequence[int]) -> int:
        total = 1
        for dim in shape:
            total *= int(dim)
        return total

    for node in graph["nodes"]:
        op_type = node["op_type"]
        names = node["inputs"]
        attrs = node.get("attrs", {})
        if op_type == "Gemm":
            a_shape, a = values[names[0]]
            b_shape, b = values[names[1]]
            c_shape, c = values[names[2]]
            rows = product(a_shape)
            in_dim, out_dim = b_shape
            shaped_a = list(a)
            shaped_b = list(b)
            if attrs.get("transA", 0):
                pass
            if attrs.get("transB", 0):
                shaped_b = _transpose_matrix(shaped_b, out_dim, in_dim)
            if rows != in_dim:
                raise ExportError(f"Gemm {node.get('name')}: dimensions incompatibles")
            output = _linear(shaped_a, shaped_b, c, in_dim, out_dim)
            values[node["outputs"][0]] = ((1, out_dim), output)
            _ = c_shape
        elif op_type == "Relu":
            shape, data = values[names[0]]
            values[node["outputs"][0]] = (shape, [max(0.0, value) for value in data])
        elif op_type == "Mul":
            shape_a, a = values[names[0]]
            shape_b, b = values[names[1]]
            if len(a) != len(b):
                raise ExportError(f"Mul {node.get('name')}: broadcasting non supporte")
            shape = shape_a if product(shape_a) >= product(shape_b) else shape_b
            values[node["outputs"][0]] = (
                shape,
                [left * right for left, right in zip(a, b, strict=True)],
            )
        elif op_type == "Add":
            shape_a, a = values[names[0]]
            _, b = values[names[1]]
            if len(a) != len(b):
                raise ExportError(f"Add {node.get('name')}: broadcasting non supporte")
            values[node["outputs"][0]] = (
                shape_a,
                [left + right for left, right in zip(a, b, strict=True)],
            )
        elif op_type == "Concat":
            axis = int(attrs.get("axis", 0))
            if axis != 1:
                raise ExportError("Concat axis != 1 non supporte")
            chunks = [values[name] for name in names]
            shape = chunks[0][0]
            if len(shape) != 2:
                raise ExportError("Concat attend des tenseurs de rang 2")
            rows = shape[0]
            total_cols = 0
            for chunk_shape, _ in chunks:
                if len(chunk_shape) != 2 or chunk_shape[0] != rows:
                    raise ExportError("Concat dimensions incompatibles")
                total_cols += chunk_shape[1]
            output: list[float] = []
            for row in range(rows):
                # Chaque chunk est stocke ligne par ligne (format flat row-major).
                for chunk_shape, data in chunks:
                    cols = chunk_shape[1]
                    output.extend(data[row * cols : (row + 1) * cols])
            values[node["outputs"][0]] = ((rows, total_cols), output)
        elif op_type == "Reshape":
            _, data = values[names[0]]
            _, shape_values = values[names[1]]
            new_shape = tuple(int(round(value)) for value in shape_values)
            if product(new_shape) != len(data):
                raise ExportError(f"Reshape {node.get('name')}: taille incompatible")
            values[node["outputs"][0]] = (new_shape, list(data))
        else:
            raise ExportError(f"operateur interdit: {op_type}")

    output_names = [info["name"] for info in graph["outputs"]]
    return {name: list(values[name][1]) for name in output_names}


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        prog="python -m sci_ml_jobs.export",
        description="Exporte un bundle ONNX ABI v1 hors ligne (poids synthetiques).",
    )
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--model-name", default="sci-poc-v1")
    parser.add_argument("--git-commit", default="unknown")
    parser.add_argument("--seed", type=int, default=42)
    args = parser.parse_args(argv)
    weights = default_weights(args.seed)
    calibration = synthetic_calibration(args.seed)
    manifest = export_bundle(
        args.output_dir,
        weights,
        calibration,
        model_name=args.model_name,
        git_commit=args.git_commit,
        metrics={"offline_synthetic": True},
    )
    print(json.dumps({"manifest": manifest}, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
