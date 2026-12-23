"""Closed F2/2 schema and host-side transformations."""

import json
import math
import re
import struct
from itertools import product
from pathlib import Path
from statistics import fmean

from sci_ml_jobs.manifest import build_manifest, sha256_file

DIMENSIONS = dict(
    embedding=768,
    projected=128,
    pair=328,
    modalities=8,
    span=16,
    site=32,
    hidden=64,
    pooled=256,
    context=8,
    classes=7,
    targets=5,
    flags=2,
)


def cross(*parts):
    return ["_".join(map(str, p)) for p in product(*parts)]


NAMES = dict(
    pair=cross(["absdiff", "product"], range(128))
    + [
        "r_a",
        "r_b",
        "r_min",
        "r_max",
        "r_hmean",
        "p10",
        "p90",
        "reciprocal",
        "score",
        "score_per_max_len",
        "cov_a",
        "cov_b",
        "aligned",
        "identities",
        "substitutions",
        "gap_open",
        "gap_extend",
        "hits",
        "anchors",
        "idf_mean",
        "wl_votes",
        "partial_a",
        "partial_b",
        "truncated",
    ]
    + cross(
        ["signature", "opcodes", "cfg", "def_use", "types", "alias", "effects", "exits"],
        ["jaccard", "cov_a", "cov_b"],
    )
    + cross(
        "ab", ["dispatch", "types", "effects"], ["resolved", "partial", "unknown", "unevaluated"]
    ),
    span=[
        "bytes_a",
        "bytes_b",
        "stmts_a",
        "stmts_b",
        "roots_a",
        "roots_b",
        "entropy_a",
        "entropy_b",
        "external_jaccard",
        "external_conflict",
        "pdg_degree_a",
        "pdg_degree_b",
        "oo_a",
        "oo_b",
        "live_in_match",
        "live_out_match",
    ],
    site=cross(["loop", "call"], range(8))
    + [
        "loop_depth",
        "call_depth",
        "intrinsic_ops",
        "amplified_ops",
        "peak_bytes",
        "volume_bytes",
        "output_bytes",
        "cardinality",
        "rank",
        "element_bytes",
        "copy",
        "escapes",
        "alias",
        "opaque_cpu",
        "opaque_ram",
        "admissible",
    ],
    context=[
        "n",
        "m",
        "k",
        "site_count",
        "chunk_coverage",
        "resolved_contracts",
        "embeddings_present",
        "sites_present",
    ],
)
ORDERS = dict(
    modalities=["embeddings", "maxsim", "blast", "signature", "cfg", "dfg", "types", "effects"],
    class_order=[
        "constant",
        "logarithmic",
        "linear",
        "linearithmic",
        "quadratic",
        "higher_polynomial",
        "exponential",
    ],
    target_order=[
        "log1p_ops",
        "log1p_peak_bytes",
        "log1p_volume_bytes",
        "log_cpu_ratio",
        "log_peak_ratio",
    ],
    flag_order=["optimal", "uncertain"],
)
LOG = dict(pair=(), site=(*range(16), *range(18, 24)), context=range(4), span=range(6))
BINARY = dict(pair=(277, 278, 279), site=range(26, 32), context=(6, 7), span=(9, 12, 13, 14, 15))
FILES = {n + ".onnx" for n in ("project", "pair", "span", "site", "cost")} | {
    "features.json",
    "calibration.json",
}
# Graph hotspot head (hotspot_v2): present in bundles that localize with the P2 network.
OPTIONAL_FILES = {"hotspot.bin"}


def require(ok, field):
    if not ok:
        raise ValueError(f"Invalid ABI v2: {field}")


def number(x):
    return type(x) in (float, int) and abs(x) <= 3.4028234663852886e38


def f32(x):
    require(number(x), "fp32")
    return struct.unpack("<f", struct.pack("<f", x))[0]


def sha(x):
    require(isinstance(x, str) and re.fullmatch("[0-9a-f]{64}", x), "sha256")


def keys(obj, expected):
    require(type(obj) is dict and obj.keys() == set(expected), str(expected))


def loads(data):
    def unique(items):
        require(len(dict(items)) == len(items), "duplicate key")
        return dict(items)

    return json.loads(data, object_pairs_hook=unique, parse_constant=lambda x: require(False, x))


def dumps(obj):
    return json.dumps(obj, sort_keys=True, allow_nan=False, separators=(",", ":")).encode()


def transform(name, row):
    require(len(row) == DIMENSIONS[name], name)
    for i, x in enumerate(row):
        if x is None:
            yield None
            continue
        require(number(x) and (i not in BINARY[name] or x in (0, 1)), name)
        if i in LOG[name]:
            require(x >= 0, name)
            x = math.log1p(x)
        yield x


def build_features(train_sha256, extractor_sha256, train=None):
    obj = dict(
        abi=2,
        version="F2/2",
        train_sha256=train_sha256,
        extractor_sha256=extractor_sha256,
        dimensions=DIMENSIONS.copy(),
        **{k: v.copy() for k, v in ORDERS.items()},
    )
    for k, names in NAMES.items():
        count = [0] * len(names)
        mean = [0.0] * len(names)
        m2 = mean.copy()
        for row in (train or {}).get(k, ()):
            for i, x in enumerate(transform(k, row)):
                if x is not None and i not in BINARY[k]:
                    count[i] += 1
                    d = x - mean[i]
                    mean[i] += d / count[i]
                    m2[i] += d * (x - mean[i])
        obj[k] = dict(
            names=names.copy(),
            mean=list(map(f32, mean)),
            std=[f32(math.sqrt(v / (n or 1))) or 1 for v, n in zip(m2, count, strict=True)],
        )
    validate_features(obj)
    return obj


def validate_features(obj):
    keys(obj, [*NAMES, *ORDERS, "abi", "version", "dimensions", "train_sha256", "extractor_sha256"])
    require(type(obj["abi"]) is int and obj["abi"] == 2 and obj["version"] == "F2/2", "version")
    require(dumps(obj["dimensions"]) == dumps(DIMENSIONS), "dimensions")
    sha(obj["train_sha256"])
    sha(obj["extractor_sha256"])
    for k, v in ORDERS.items():
        require(obj[k] == v, k)
    for k, v in NAMES.items():
        b = obj[k]
        keys(b, ["names", "mean", "std"])
        require(b["names"] == v, k)
        for key in ("mean", "std"):
            a = b[key]
            require(type(a) is list and len(a) == len(v) and all(map(number, a)), key)
        require(all(f32(x) > 0 for x in b["std"]), k)
        require(all(b["mean"][i] == 0 and b["std"][i] == 1 for i in BINARY[k]), k)


def normalize(features, name, row, level=3):
    require(level in range(4), "level")
    b = features[name]
    vals = list(transform(name, row)) if level else [None] * DIMENSIONS[name]
    return (
        [
            0.0 if x is None else f32((x - m) / s)
            for x, m, s in zip(vals, b["mean"], b["std"], strict=True)
        ],
        [int(x is not None) for x in vals],
    )


def maxsim(a, b, weights_a=None, weights_b=None):
    """Projected windows. Weights are unique token masses after sharing overlaps."""

    def unit(v):
        norm = math.hypot(*v)
        require(math.isfinite(norm), "norm")
        return [x / norm for x in v] if norm > 1e-12 else None

    if a is None or b is None:
        return [0.0] * 8, [0] * 8
    a, b = [list(map(unit, rows)) for rows in (a, b)]
    if not a or not b or None in a or None in b:
        return [0.0] * 8, [0] * 8
    ma, mb = [0.0] * len(a), [0.0] * len(b)
    ia, ib = [0] * len(a), [0] * len(b)
    for i, x in enumerate(a):
        for j, y in enumerate(b):
            score = min(1.0, math.sumprod(x, y))
            if score > ma[i]:
                ma[i], ia[i] = score, j
            if score > mb[j]:
                mb[j], ib[j] = score, i
    for w in (weights_a, weights_b):
        if w is not None:
            require(all(number(t) and t > 0 for t in w), "mass")
    x, y = fmean(ma, weights_a), fmean(mb, weights_b)
    scores = sorted(ma + mb)
    n = len(scores)
    reciprocal = 2 * sum(ma[i] > 0 and ib[j] == i for i, j in enumerate(ia)) / n
    return [
        x,
        y,
        min(x, y),
        max(x, y),
        2 * x * y / (x + y) if x + y else 0,
        scores[math.ceil(0.1 * n) - 1],
        scores[math.ceil(0.9 * n) - 1],
        reciprocal,
    ], [1] * 8


def validate_manifest(m, root):
    keys(
        m,
        [
            "abi",
            "ir_version",
            "model_name",
            "artifact_type",
            "git_commit",
            "created_at_utc",
            "files",
        ],
    )
    require(
        type(m["abi"]) is int
        and m["abi"] == 2
        and m["ir_version"] == "2"
        and m["artifact_type"] == "onnx",
        "manifest",
    )
    for k in ("model_name", "git_commit", "created_at_utc"):
        require(isinstance(m[k], str) and m[k].strip(), k)
    require(type(m["files"]) is list and 7 <= len(m["files"]) <= 7 + len(OPTIONAL_FILES), "files")
    left = FILES | OPTIONAL_FILES
    total = 0
    for entry in m["files"]:
        keys(entry, ["path", "size_bytes", "sha256"])
        name = entry["path"]
        require(name in left, "file")
        left.remove(name)
        p = Path(root) / name
        require(not p.is_symlink() and p.is_file(), name)
        size = entry["size_bytes"]
        require(type(size) is int and size > 0 and p.stat().st_size == size, name)
        total += size
        require(total <= 128 * 2**20 and sha256_file(p) == entry["sha256"], name)
    require(left <= OPTIONAL_FILES, "missing file")


def make_manifest(root, model_name, git_commit):
    m = build_manifest(
        root,
        model_name=model_name,
        artifact_type="onnx",
        ir_version="2",
        git_commit=git_commit,
        files=sorted(FILES | {f for f in OPTIONAL_FILES if (Path(root) / f).is_file()}),
    )
    del m["metrics"]
    m["abi"] = 2
    validate_manifest(m, root)
    return m


def verify_bundle(root, digest):
    from .calibration_v2 import validate_calibration
    from .export_onnx_v2 import INPUTS, validate_graph

    root = Path(root)
    p = root / "manifest.json"
    require(
        not p.is_symlink() and p.stat().st_size <= 4 * 2**20 and sha256_file(p) == digest,
        "manifest",
    )
    m = loads(p.read_bytes())
    validate_manifest(m, root)
    validate_features(loads((root / "features.json").read_bytes()))
    c = loads((root / "calibration.json").read_bytes())
    validate_calibration(c)
    for name in INPUTS:
        validate_graph(name, (root / (name + ".onnx")).read_bytes())
    require(c["features_sha256"] == sha256_file(root / "features.json"), "features digest")
    if any(entry["path"] == "hotspot.bin" for entry in m["files"]):
        from .hotspot_v2 import unpack

        unpack((root / "hotspot.bin").read_bytes())
    return m


def pool(hidden, chunks):
    """No padding. Empty blocks remain zero and are flagged separately in context."""

    def reduce_block(rows, width):
        require(all(len(row) == width and all(map(number, row)) for row in rows), "pool")
        return (
            [f32(math.fsum(col) / len(rows)) for col in zip(*rows, strict=True)]
            if rows
            else [0.0] * width
        )

    avg = reduce_block(hidden, 64)
    peak = [f32(max(col)) for col in zip(*hidden, strict=True)] if hidden else [0.0] * 64
    return avg + peak + reduce_block(chunks, 128), [int(bool(chunks)), int(bool(hidden))]
