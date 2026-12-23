"""``hotspot.bin``: the P2 fold models as the Rust engine reads them (``sci_ml::hotspot``).

``pack`` writes the file from the ``weights`` of a P2 fit (``prod_adapters.graph_weights``).
``reference`` is the same network in plain Python, for fixtures and parity checks on small
graphs; the engine itself runs the Rust implementation.
"""

from __future__ import annotations

import math
import struct
from array import array

from . import abi_v2 as abi
from . import rust_bridge
from .prod_adapters import OPCODES

FILE = "hotspot.bin"
MAGIC = b"SCIHOT1\n"
MAX_NODES = 128
MAX_FOLDS = 8
RELATIONS = ("loop", "call", "allocation", "alias", "effect")
HIDDEN = 128
LAYERS = 3
CONTEXT = 16
OUTPUTS = 15
HEAD_IN = 2 * HIDDEN + CONTEXT


def tensors():
    """(state_dict key, length) of one fold, in file order."""
    out = [("gnn.project.weight", HIDDEN * len(OPCODES)), ("gnn.project.bias", HIDDEN)]
    out += [
        (f"gnn.layers.{layer}.{relation}.weight", HIDDEN * HIDDEN)
        for layer in range(LAYERS)
        for relation in RELATIONS
    ]
    out += [
        ("node.weight", HIDDEN),
        ("node.bias", 1),
        ("head.0.weight", HIDDEN * HEAD_IN),
        ("head.0.bias", HIDDEN),
        ("head.2.weight", OUTPUTS * HIDDEN),
        ("head.2.bias", OUTPUTS),
    ]
    return out


def pack(folds, temperature=1.0):
    """Bytes of ``hotspot.bin`` for a list of fold ``state_dict`` weights and the
    temperature of the node softmax."""
    abi.require(1 <= len(folds) <= MAX_FOLDS, "fold count")
    abi.require(abi.number(temperature) and 0.01 <= temperature <= 100, "temperature")
    out = bytearray(MAGIC + struct.pack("<If", len(folds), temperature))
    for fold in folds:
        abi.require(set(fold) == {k for k, _ in tensors()}, "P2 weight keys")
        for key, n in tensors():
            values = fold[key]
            abi.require(len(values) == n and all(math.isfinite(v) for v in values), key)
            out += array("f", values).tobytes()
    return bytes(out)


def unpack(raw):
    abi.require(raw[:8] == MAGIC, "hotspot magic")
    n, temperature = struct.unpack("<If", raw[8:16])
    size = sum(k for _, k in tensors())
    abi.require(1 <= n <= MAX_FOLDS and len(raw) == 16 + 4 * n * size, "hotspot size")
    values = array("f")
    values.frombytes(raw[16:])
    folds, offset = [], 0
    for _ in range(n):
        fold = {}
        for key, k in tensors():
            fold[key] = values[offset : offset + k].tolist()
            offset += k
        folds.append(fold)
    return folds, temperature


def graph(nodes, edges):
    """(features, edge groups) of one function: ``nodes`` are opcodes in instruction
    order, ``edges`` are (from, to, dependence). Mirrors ``prod_adapters.graph_tensors``."""
    kinds = list(nodes)[:MAX_NODES]
    groups = {r: [] for r in RELATIONS}
    for a, b, rel in edges:
        if a < len(kinds) and b < len(kinds):
            groups[rust_bridge.relation(kinds[b], rel)].append((a, b))
    x = [[float(s in rust_bridge.opcode_tokens(k)) for s in OPCODES] for k in kinds]
    return x, groups


def _f32(v):
    return struct.unpack("<f", struct.pack("<f", v))[0]


def _matvec(weight, x):
    n = len(x)
    return [
        math.fsum(w * v for w, v in zip(weight[r : r + n], x, strict=True))
        for r in range(0, len(weight), n)
    ]


def _fold(fold, x, groups, context):
    h = [
        [
            a + b
            for a, b in zip(
                _matvec(fold["gnn.project.weight"], row), fold["gnn.project.bias"], strict=True
            )
        ]
        for row in x
    ]
    for layer in range(LAYERS):
        for reverse in (False, True):
            agg = [[0.0] * HIDDEN for _ in h]
            for relation, edges in groups.items():
                weight = fold[f"gnn.layers.{layer}.{relation}.weight"]
                cache = {}
                for a, b in edges:
                    src, dst = (b, a) if reverse else (a, b)
                    if src not in cache:
                        cache[src] = _matvec(weight, h[src])
                    agg[dst] = [s + m for s, m in zip(agg[dst], cache[src], strict=True)]
            h = [
                [max(0.0, a + b) for a, b in zip(row, extra, strict=True)]
                for row, extra in zip(h, agg, strict=True)
            ]
    scores = [
        math.fsum(w * v for w, v in zip(fold["node.weight"], row, strict=True))
        + fold["node.bias"][0]
        for row in h
    ]
    mean = [math.fsum(col) / len(h) for col in zip(*h, strict=True)]
    peak = [max(col) for col in zip(*h, strict=True)]
    hidden = [
        max(0.0, a + b)
        for a, b in zip(
            _matvec(fold["head.0.weight"], mean + peak + list(context)),
            fold["head.0.bias"],
            strict=True,
        )
    ]
    logits = [
        a + b
        for a, b in zip(_matvec(fold["head.2.weight"], hidden), fold["head.2.bias"], strict=True)
    ]
    return scores, logits


def reference(folds, nodes, edges, context):
    """Mean fold outputs: (node scores, 15 logits), or None without instructions."""
    abi.require(len(context) == CONTEXT, "context")
    x, groups = graph(nodes, edges)
    if not x:
        return None
    runs = [_fold(f, x, groups, context) for f in folds]
    scores = [_f32(math.fsum(col) / len(runs)) for col in zip(*(r[0] for r in runs), strict=True)]
    logits = [_f32(math.fsum(col) / len(runs)) for col in zip(*(r[1] for r in runs), strict=True)]
    return scores, logits
