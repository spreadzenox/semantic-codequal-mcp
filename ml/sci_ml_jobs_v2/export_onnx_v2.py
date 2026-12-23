"""Static ONNX 17. Reuse the small v1 protobuf primitives, never its v1 graph layout."""

import math
import random
from pathlib import Path
from tempfile import TemporaryDirectory

from sci_ml_jobs import export as pb
from sci_ml_jobs.manifest import sha256_file
from sci_ml_jobs.remote_modal import _publish_atomically

from .abi_v2 import dumps, f32, make_manifest, require, verify_bundle

PAIR = dict(x=328, valid=328, modalities=8)
INPUTS = dict(
    project=dict(embedding=768),
    pair=PAIR,
    span=dict(**PAIR, span=16, span_valid=16),
    site=dict(site=32, valid=32),
    cost=dict(pooled=256, context=8, valid=8),
)
OUTPUTS = dict(
    project=dict(projected=(1, 128)),
    pair=dict(logits=(1, 2)),
    span=dict(span_logits=(1, 3)),
    site=dict(hidden=(1, 64), hotspot_logit=(1, 1)),
    cost=dict(classes=(1, 2, 7), quantiles=(1, 5, 3), flags=(1, 2), action_logit=(1, 1)),
)
LAYERS = dict(
    project=(768, 128),
    pair1=(664, 128),
    pair2=(128, 64),
    pair3=(64, 2),
    span1=(696, 128),
    span2=(128, 64),
    span3=(64, 3),
    site=(64, 64),
    hotspot=(64, 1),
    cost1=(264, 128),
    cost2=(128, 64),
    classes=(64, 14),
    quantiles=(64, 15),
    cost_flags=(264, 2),
    action=(64, 1),
)
GEMM = dict(alpha=1.0, beta=1.0, transA=0, transB=1)
OPS = {"Gemm", "Concat", "Mul", "Add", "Relu", "Reshape"}


def default_weights(seed=42):
    rng = random.Random(seed)
    return {
        k + "_" + suffix: [rng.uniform(-0.05, 0.05) for _ in range(size)]
        for k, (i, o) in LAYERS.items()
        for suffix, size in [("weight", i * o), ("bias", o)]
    }


def encode(name, w, helper=None):
    nodes = []
    init = []

    def node(op, out, *args, **attrs):
        require(op in OPS, op)
        raw = pb._encode_node(op, out, args, [out], sorted(attrs.items()))
        if helper:
            raw = helper.make_node(op, list(args), [out], name=out, **attrs).SerializeToString()
        nodes.append(raw)
        return out

    def dense(key, src, out, relu=False):
        i, o = LAYERS[key]
        weight, bias = key + "_weight", key + "_bias"
        init.extend(
            [
                pb._encode_tensor_f32(weight, (o, i), w[weight]),
                pb._encode_tensor_f32(bias, (o,), w[bias]),
            ]
        )
        result = node("Gemm", out + "_raw" if relu else out, src, weight, bias, **GEMM)
        return node("Relu", out, result) if relu else result

    def trunk(src):
        return dense(name + "2", dense(name + "1", src, "layer1", True), "layer2", True)

    if name == "project":
        dense("project", "embedding", "projected")
    elif name in ("pair", "span"):
        src = node(
            "Concat", "p", node("Mul", "masked", "x", "valid"), "valid", "modalities", axis=1
        )
        if name == "span":
            src = node(
                "Concat", "s", src, node("Mul", "local", "span", "span_valid"), "span_valid", axis=1
            )
        dense(name + "3", trunk(src), next(iter(OUTPUTS[name])))
    elif name == "site":
        src = node("Concat", "features", node("Mul", "masked", "site", "valid"), "valid", axis=1)
        dense("site", src, "hidden", True)
        dense("hotspot", "hidden", "hotspot_logit")
    else:
        src = node(
            "Concat", "cost_input", "pooled", node("Mul", "ctx_valid", "context", "valid"), axis=1
        )
        h = trunk(src)
        for key in ("classes", "quantiles"):
            shape = key + "_shape"
            init.append(pb._encode_tensor_i64(shape, [3], OUTPUTS[name][key]))
            node("Reshape", key, dense(key, h, key + "_flat"), shape, allowzero=0)
        dense("cost_flags", src, "flags")
        dense("action", h, "action_logit")
    return pb.build_onnx_model(
        graph_name=name,
        nodes=nodes,
        initializers=init,
        inputs=[(k, (1, n)) for k, n in INPUTS[name].items()],
        outputs=list(OUTPUTS[name].items()),
        opset=17,
    )


def execute(graph, inputs):
    """Evaluate parsed row-major FP32 nodes with no third-party dependency."""
    v = {k: t["values"] for k, t in graph["initializers"].items()}
    v.update({k: list(map(f32, a)) for k, a in inputs.items()})
    for node in graph["nodes"]:
        a, *args = [v[k] for k in node["inputs"]]
        match node["op_type"]:
            case "Gemm":
                weight, bias = args
                n = len(a)
                out = [
                    f32(b + sum(x * y for x, y in zip(a, weight[i * n : (i + 1) * n], strict=True)))
                    for i, b in enumerate(bias)
                ]
            case "Relu":
                out = [max(x, 0.0) for x in a]
            case "Concat":
                out = sum(args, a)
            case "Mul":
                out = [f32(x * y) for x, y in zip(a, args[0], strict=True)]
            case "Reshape":
                out = a
            case _:
                raise ValueError("unexpected op")
        v[node["outputs"][0]] = out
    return {info["name"]: v[info["name"]] for info in graph["outputs"]}


def reference(name, w, x):
    """Independent formulas, batched NumPy or scalar fallback."""
    try:
        import numpy as np
    except ImportError:
        np = None

    def d(k, a, relu=False):
        weight, bias = w[k + "_weight"], w[k + "_bias"]
        if np:
            m = np.asarray(weight, dtype=np.float32).reshape(len(bias), -1)
            z = np.asarray(a, dtype=np.float32) @ m.T + np.asarray(bias, dtype=np.float32)
            return np.maximum(z, 0) if relu else z
        n = len(a)
        z = [
            b + sum(x * y for x, y in zip(a, weight[j * n : (j + 1) * n], strict=True))
            for j, b in enumerate(bias)
        ]
        return [max(0, t) for t in z] if relu else z

    def cat(*args):
        return np.concatenate(args, axis=-1) if np else sum(args, [])

    def masked(k, v="valid"):
        if np:
            return np.asarray(x[k], dtype=np.float32) * x[v]
        return [a * b for a, b in zip(x[k], x[v], strict=True)]

    if name == "project":
        return dict(projected=d("project", x["embedding"]))
    if name == "site":
        h = d("site", cat(masked("site"), x["valid"]), True)
        return dict(hidden=h, hotspot_logit=d("hotspot", h))
    if name == "cost":
        a = cat(x["pooled"], masked("context"))
        h = d("cost2", d("cost1", a, True), True)
        return dict(
            classes=d("classes", h),
            quantiles=d("quantiles", h),
            flags=d("cost_flags", a),
            action_logit=d("action", h),
        )
    a = cat(masked("x"), x["valid"], x["modalities"])
    if name == "span":
        a = cat(a, masked("span", "span_valid"), x["span_valid"])
    return {next(iter(OUTPUTS[name])): d(name + "3", d(name + "2", d(name + "1", a, True), True))}


def validate_graph(name, raw):
    g = pb.parse_onnx_model(raw)["graph"]
    w = {k: v["values"] for k, v in g["initializers"].items() if v["data_type"] == 1}
    # Canonical re-encoding rejects extra attributes, unknown fields, external data,
    # subgraphs, dynamic shapes, custom domains and changed I/O order.
    try:
        require(raw == encode(name, w), "noncanonical graph")
    except KeyError as exc:
        raise ValueError("missing initializer") from exc
    if name == "cost":
        x = dict(pooled=[0.0] * 256, context=[0.0] * 8, valid=[0.0] * 8)
        base = execute(g, x)
        require(execute(g, dict(x, context=[10.0] * 8)) == base, "context mask")
        for i in range(2):
            row = w["cost_flags_weight"][i * 264 : i * 264 + 256]
            j = max(range(256), key=lambda j: abs(row[j]))
            require(row[j] != 0, "degenerate flags")
            delta = 2.0
            z = x["pooled"].copy()
            z[j] = delta
            change = execute(g, dict(x, pooled=z))["flags"][i] - base["flags"][i]
            require(
                change != 0 and math.isclose(change, row[j] * delta, rel_tol=1e-4, abs_tol=1e-5),
                "flags",
            )
    return g


def vectors(name, n=1):
    rng = random.Random(44)
    for _ in range(n):
        yield {
            k: [
                rng.randrange(2) if k.endswith("valid") or k == "modalities" else rng.uniform(-1, 1)
                for _ in range(width)
            ]
            for k, width in INPUTS[name].items()
        }


def parity(name, g, w, rows):
    for x in rows:
        require(
            list(x) == list(INPUTS[name]) and all(len(x[k]) == n for k, n in INPUTS[name].items()),
            name,
        )
        out = execute(g, x)
        expected = reference(name, w, x)
        require(list(out) == list(expected) == list(OUTPUTS[name]), "order")
        for k, y in out.items():
            require(
                all(
                    abs(a - b) <= 1e-5 + 1e-4 * abs(b) for a, b in zip(y, expected[k], strict=True)
                ),
                k,
            )


def build_graphs(weights, examples=None, n=2):
    try:
        import onnx
    except ImportError:
        onnx = None
    graphs = {}
    for name in INPUTS:
        raw = encode(name, weights, onnx.helper if onnx else None)
        graph = validate_graph(name, raw)
        if onnx:
            model = onnx.load_from_string(raw)
            onnx.checker.check_model(model, full_check=True)
            onnx.shape_inference.infer_shapes(model, strict_mode=True)
        parity(name, graph, weights, vectors(name, n))
        parity(name, graph, weights, (examples or {}).get(name, ()))
        graphs[name + ".onnx"] = raw
    return graphs


def export_bundle(
    destination, weights, features, calibration, model_name, git_commit, examples, hotspot=None
):
    """``hotspot``: bytes of ``hotspot.bin`` (``hotspot_v2.pack``), or None without it."""
    destination = Path(destination)
    destination.parent.mkdir(parents=True, exist_ok=True)
    require(all(examples.get(name) for name in INPUTS), "real examples")
    with TemporaryDirectory(dir=destination.parent) as tmp:
        root = Path(tmp) / "bundle"
        root.mkdir()
        for name, data in build_graphs(weights, examples, n=1000).items():
            (root / name).write_bytes(data)
        (root / "features.json").write_bytes(dumps(features))
        (root / "calibration.json").write_bytes(dumps(calibration))
        if hotspot is not None:
            (root / "hotspot.bin").write_bytes(hotspot)
        (root / "manifest.json").write_bytes(dumps(make_manifest(root, model_name, git_commit)))
        digest = sha256_file(root / "manifest.json")
        verify_bundle(root, digest)
        _publish_atomically(root, destination)
        return digest
