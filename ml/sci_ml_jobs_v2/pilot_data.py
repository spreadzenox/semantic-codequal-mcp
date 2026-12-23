"""Bounded local adapters for Rust F2/2 and instruction PDGs."""

import ast
import hashlib
import json
import subprocess
import tempfile
from pathlib import Path

from sci_ml_jobs.manifest import sha256_file

from . import abi_v2 as abi

ROOT = Path(__file__).resolve().parents[2]
SCI = ROOT / "target/release/sci"
EXTRACT = ROOT / "target/debug/examples/extract_features"


def chunks():
    base = ROOT / "data/poc_v1"
    splits = json.loads((base / "splits.json").read_bytes())["assignments"]
    codes = {}
    with (base / "examples.jsonl").open() as fh:
        for line in fh:
            row = json.loads(line)
            if (
                row["is_real_code"]
                and splits[row["example_id"]] == "train"
                and row["spdx"] in ("MIT", "BSD-3-Clause", "Apache-2.0")
            ):
                code = row["left_source"]
                if 100 <= len(code) <= 5000 and code.startswith("def "):
                    codes[code] = None
                if len(codes) == 128:
                    return list(codes)
    raise ValueError("insufficient OSS chunks")


def function(source):
    tree = ast.parse(source)
    (fn,) = [x for x in tree.body if isinstance(x, ast.FunctionDef)]
    return ast.get_source_segment(source, fn)


def inspect(code):
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "snippet.py"
        path.write_text(code)
        subprocess.run(["git", "init", "-q"], cwd=tmp, check=True)
        subprocess.run(["git", "add", path.name], cwd=tmp, check=True)
        query = dict(
            repo=".", target=dict(path=path.name, start_byte=0, end_byte=len(code.encode()))
        )
        ir = json.loads(
            subprocess.check_output(
                [SCI, "--repo-root", tmp, "inspect-semantic-ir", "--input", "-", "--json"],
                input=abi.dumps(query),
                timeout=30,
            )
        )["data"]
    return (
        [(v["id"], v["kind"]) for v in ir["nodes"]],
        [(e["from"], e["to"], e["kind"]) for e in ir["edges"]],
    )


def extract(left, right):
    request = dict(source=left + "\n\n" + right + "\n", functions=[1, 1 if left == right else 2])
    row = json.loads(subprocess.check_output([EXTRACT], input=abi.dumps(request), timeout=60))
    abi.require(row["abi"] == 2 and row["version"] == "F2/2", "Rust ABI")
    return row


def prepare():
    from sci_data_v2_seeds.engine import iter_dup_records, iter_perf_records

    data = {"dup": [], "perf": [], "oss": chunks()}
    for item in iter_dup_records(count_per_domain=5):
        if item["polarity"] == "positive" and (
            data["dup"] and data["dup"][-1]["domain"] == item["domain"]
        ):
            continue
        a, b = map(function, (item["left_source"], item["right_source"]))
        row = extract(a, b)
        if row["reversed"]:
            a, b = b, a
        data["dup"].append(
            dict(
                domain=item["domain"],
                label=int(item["polarity"] == "positive"),
                code=[a, b],
                graph=[inspect(a), inspect(b)],
                features=row,
            )
        )
    for item in iter_perf_records(count_per_domain=1):
        a, b = map(function, (item["left_source"], item["right_source"]))
        for code, label in [(a, 1), (b, 0)]:
            data["perf"].append(
                dict(
                    domain=item["domain"],
                    cpu=cpu_class(item, label),
                    label=label,
                    code=[code],
                    graph=[inspect(code)],
                    features=extract(code, code),
                )
            )
    train = {k: [] for k in abi.NAMES}
    for task in ("dup", "perf"):
        rows = data[task]
        abi.require(len({r["domain"] for r in rows}) == 30, "domains")
        for r in rows[:-12]:
            for k in ("pair", "span") if task == "dup" else ("context", "site"):
                value = r["features"][k]
                train[k].extend(value if k == "site" else [value])
    data["schema"] = abi.build_features(
        hashlib.sha256(abi.dumps(train)).hexdigest(), sha256_file(EXTRACT), train
    )
    return data


def cpu_class(item, label):
    return ["O(1)", "O(log n)", "O(n)", "O(n log n)", "O(n^2)", "O(n^3)", "O(2^n)"].index(
        item["suboptimal_class" if label else "optimal_class"]
    )


def source_blob(root, db, digest):
    """Read one verified source from the writer's logical Zstd frame stream."""
    import io

    import zstandard

    abi.sha(digest)
    (relative,) = db.execute("select pack from blobs where sha=?", (digest,)).fetchone()
    pack = (root / relative).resolve()
    abi.require(pack.is_relative_to(root.resolve()), "pack")
    with (
        pack.open("rb") as fh,
        io.BufferedReader(zstandard.ZstdDecompressor().stream_reader(fh)) as stream,
    ):
        while header := stream.readline(100):
            key, size = header.decode().split()
            size = int(size)
            abi.require(0 < size <= 128 * 2**20, "blob size")
            body = stream.read(size)
            abi.require(len(body) == size, "truncated blob")
            if key == digest:
                abi.require(hashlib.sha256(body).hexdigest() == digest, "blob integrity")
                return body
    raise ValueError("missing blob")


def shard_features(root, dataset, stage, split, *, frozen=None):
    """Lazy F2/2 extraction for single-function rows, with exact UTF-8 regions."""
    import sqlite3
    from contextlib import closing

    from .modal_v2 import stream

    root = Path(root)
    uri = (root / "index.sqlite").resolve().as_uri() + "?mode=ro"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        for batch in stream(root, dataset, stage, split, ["payload"], frozen=frozen):
            for value in batch.column("payload").to_pylist():
                item = abi.loads(value)
                abi.require(item["split"] == split, "payload split")
                sides = [item["left"], item["right"]] if dataset == "dup_v2" else [item]
                codes = []
                spans = []
                for side in sides:
                    raw = source_blob(root, db, side["blob"])
                    fn = side.get("function", side["region"])
                    start, end = fn["start_byte"], fn["end_byte"]
                    region = side["region"]
                    lo, hi = region["start_byte"], region["end_byte"]
                    abi.require(0 <= start <= lo < hi <= end <= len(raw), "span")
                    code = raw[start:end].decode()
                    offset = sum(len(s.encode()) + 2 for s in codes)
                    spans.append([lo - start + offset, hi - start + offset])
                    codes.append(code)
                if len(codes) == 1:
                    spans *= 2
                request = dict(
                    source="\n\n".join(codes) + "\n", functions=[1, len(codes)], spans=spans
                )
                features = abi.loads(
                    subprocess.check_output([EXTRACT], input=abi.dumps(request), timeout=60)
                )
                abi.require(features["version"] == "F2/2" and features["abi"] == 2, "ABI")
                yield item, codes, features
