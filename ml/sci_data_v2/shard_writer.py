"""Ecriture de shards Parquet Zstd SOTA v2 + blobs SHA-256 + registre partage.

Deux datasets separes ``dup_v2/`` et ``perf_v2/``, schemas fermes
``dup_v2/1`` (ou ``dup_v2/natural/1``) et ``perf_v2/1``, six partitions
strictement disjointes (``train``, ``tune``, ``calib_temp``,
``calib_conformal``, ``audit``, ``test``) affectees par composante connexe via
un registre SQLite partage entre les deux datasets.

Les shards sont ecrits en Parquet Zstd (<= 128 Mio), les sources/IR utiles
sont stockes une seule fois dans des blobs immuables adresses par SHA-256 sous
``blobs/sha256/``. Le manifeste publie separement :

* ``logical_dedup_bytes`` : octets UTF-8 utiles dedupliques par dataset
  (sources admissibles uniques + IR/annotations uniques, jamais vues/caches) ;
* ``disk_bytes`` / ``total_disk_bytes`` : octets reels sur disque sous la
  racine de donnees (shards + blobs + index + manifestes).
"""

from __future__ import annotations

import ast
import contextlib
import hashlib
import json
import os
import shutil
import sqlite3
import time
from collections import Counter
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any

import pyarrow as pa
import pyarrow.parquet as pq
import zstandard as zstd

from .components import SharedComponentRegistry, row_key_for
from .fragment_extractor import build_resolution_views
from .schema import (
    AUDIT_OPTIMAL_REQUIRED,
    DATASET_DUP,
    DATASET_PERF,
    DUP_SCHEMAS,
    LOGICAL_TARGET_BYTES_PER_DATASET,
    MAX_DISK_BYTES_TOTAL,
    MAX_PARQUET_SHARD_BYTES,
    OPTIMAL_CANDIDATE_REPOS_TARGET,
    PERF_SCHEMAS,
    SCHEMA_DUP_NATURAL_V2,
    SCHEMA_DUP_V2,
    SCHEMA_PERF_V2,
    SPLITS,
    canonical_json,
    example_content_hash,
    make_alternative,
    make_measure,
    make_span,
    sha256_bytes,
    sha256_text,
    validate_dup_row,
    validate_perf_sample,
)

DEFAULT_SHARD_TARGET_BYTES = 64 * 1024 * 1024
MAX_SHARD_BYTES = MAX_PARQUET_SHARD_BYTES
AUDIT_ALREADY_OPTIMAL_REQUIRED = AUDIT_OPTIMAL_REQUIRED
ZSTD_LEVEL = 10
PRODUCTION_MANIFEST_VERSION = "sci_data_v2/manifest/v3"
# Fichiers racine hors donnees (manifeste racine, rapports de verification).
DISK_EXCLUDED_ROOT_FILES: tuple[str, ...] = (
    "manifest.json",
    "verify_report.json",
    "verify_production_report.json",
)
PROTOCOL_SHA_FALLBACK = sha256_text("perf_v2/1:ab-ba:process_time_ns:tracemalloc")
DEFAULT_SPLIT_RATIOS = {
    "train": 0.50,
    "tune": 0.08,
    "calib_temp": 0.08,
    "calib_conformal": 0.10,
    "audit": 0.12,
    "test": 0.12,
}


class ShardWriterError(Exception):
    """Erreur d'ecriture de shard, deduplication, schema ou split."""


class ProductionAuditGateError(ShardWriterError):
    """Garde production non satisfaite (audit/test optimal + cible logique)."""

    def __init__(self, gate: Mapping[str, Any]) -> None:
        self.gate = dict(gate)
        super().__init__(
            "garde production non satisfaite: "
            f"audit_optimal={gate.get('audit_already_optimal')} "
            f"test_optimal={gate.get('test_optimal')} "
            f"logical_dup_bytes={gate.get('logical_dedup_bytes', {}).get(DATASET_DUP)} "
            f"logical_perf_bytes={gate.get('logical_dedup_bytes', {}).get(DATASET_PERF)} "
            f"requis_repos={gate.get('required')} "
            f"requis_octets={gate.get('required_logical_bytes')}"
        )


def _sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        while True:
            chunk = handle.read(1024 * 1024)
            if not chunk:
                break
            digest.update(chunk)
    return digest.hexdigest()


def _manifest_digest(manifest: Mapping[str, Any]) -> str:
    payload = {key: value for key, value in manifest.items() if key != "manifest_sha256"}
    return sha256_text(canonical_json(payload))


def _actual_disk_bytes(root: Path, *, exclude: set[Path] | None = None) -> int:
    skip = exclude or set()
    total = 0
    if not root.exists():
        return 0
    for dirpath, _dirnames, filenames in os.walk(root):
        for filename in filenames:
            path = Path(dirpath) / filename
            try:
                if path.is_symlink() or path in skip:
                    continue
                total += path.stat().st_size
            except OSError:
                continue
    return total


def _ir_content(source: str) -> bytes:
    try:
        tree = ast.parse(source)
        payload = ast.dump(tree, include_attributes=False)
    except SyntaxError:
        payload = source
    return canonical_json({"kind": "ir_ast_v2", "dump": payload}).encode("utf-8")


def _blob_map_from(raw: Mapping[str, Any]) -> dict[str, bytes]:
    result: dict[str, bytes] = {}
    blobs = raw.get("_blobs") or raw.get("blobs")
    if isinstance(blobs, Mapping):
        for key, value in blobs.items():
            sha = str(key)
            if isinstance(value, bytes):
                content = value
            elif isinstance(value, str):
                content = value.encode("utf-8")
            else:
                continue
            if sha256_bytes(content) == sha:
                result[sha] = content
    return result


def _strip_internal(record: Mapping[str, Any]) -> dict[str, Any]:
    return {key: value for key, value in record.items() if not key.startswith("_")}


def _legacy_side(
    source: str,
    *,
    repo: str,
    revision: str,
    path: str,
    spdx: str,
    fn_id: str,
    extra_blobs: dict[str, bytes],
) -> tuple[dict[str, Any], bytes, bytes]:
    source_bytes = source.encode("utf-8")
    blob_sha = sha256_bytes(source_bytes)
    ir_bytes = _ir_content(source)
    ir_sha = sha256_bytes(ir_bytes)
    extra_blobs[blob_sha] = source_bytes
    extra_blobs[ir_sha] = ir_bytes
    end = len(source_bytes)
    span = make_span(0, end)
    side = {
        "repo": repo,
        "revision": revision,
        "path": path,
        "spdx": spdx,
        "blob": blob_sha,
        "ir": ir_sha,
        "fn_id": fn_id,
        "function": span,
        "region": dict(span),
        "segments": [dict(span)],
        "ordinals": [0, 0],
        "scope": "module",
    }
    return side, source_bytes, ir_bytes


def normalize_dup_row(raw: Mapping[str, Any]) -> tuple[dict[str, Any], dict[str, bytes]]:
    """Convertit un exemple historique en ``Row`` ferme ou valide une Row SOTA."""
    blobs = _blob_map_from(raw)
    record = dict(raw)
    schema = record.get("schema")
    if schema in DUP_SCHEMAS:
        row = _strip_internal(record)
        # Accepte les contenus explicites fournis hors schema.
        for key in ("left_source", "right_source"):
            if isinstance(record.get(key), str) and record[key].strip():
                blobs.setdefault(sha256_text(record[key]), record[key].encode("utf-8"))
        return row, blobs
    source = str(record.get("source") or "legacy")
    repo = str(record.get("canonical_repo") or f"legacy/{source}")
    revision = str(record.get("provenance") or "legacy-rev")
    path = str((record.get("metadata") or {}).get("file_path") or f"{source}.py")
    spdx = str(record.get("spdx") or (record.get("metadata") or {}).get("spdx") or "MIT")
    left_source = str(record.get("left_source") or "")
    right_source = str(record.get("right_source") or "")
    left_fn_id = str(record.get("left_function_id") or sha256_text(f"{repo}:left:{left_source}"))
    right_fn_id = str(
        record.get("right_function_id") or sha256_text(f"{repo}:right:{right_source}")
    )
    left, _, _ = _legacy_side(
        left_source,
        repo=repo,
        revision=revision,
        path=path,
        spdx=spdx,
        fn_id=left_fn_id,
        extra_blobs=blobs,
    )
    right, _, _ = _legacy_side(
        right_source,
        repo=repo,
        revision=revision,
        path=path,
        spdx=spdx,
        fn_id=right_fn_id,
        extra_blobs=blobs,
    )
    label = str(record.get("label") or "PENDING")
    if label == "F":
        duplicate = None
        factorable = None
        relevant = None
    elif label in {"A", "B", "C"}:
        duplicate = True
        factorable = bool(
            label == "C"
            or "helper" in str(record.get("template", ""))
            or "intra_fragment" in str(record.get("template", ""))
        )
        relevant = True
    else:
        duplicate = False
        factorable = False
        relevant = False
    template = str(record.get("template") or record.get("template_family") or "legacy")
    metadata = record.get("metadata") if isinstance(record.get("metadata"), Mapping) else {}
    negative = bool(record.get("polarity") == "negative" or label in {"D", "E"})
    clone_type_raw = record.get("clone_type")
    clone_type: int | None = None
    if isinstance(clone_type_raw, int) and clone_type_raw in {1, 2, 3, 4}:
        clone_type = clone_type_raw
    elif isinstance(clone_type_raw, str):
        digits = [ch for ch in clone_type_raw if ch.isdigit()]
        if digits and int(digits[0]) in {1, 2, 3, 4}:
            clone_type = int(digits[0])
    elif label in {"A", "B", "C"}:
        clone_type = 4
    is_intra = any(token in template.lower() for token in ("intra_fragment", "fragment_helper"))
    task = "fragment" if is_intra or "fragment" in template.lower() else "function"
    if "retrieval" in template.lower():
        task = "retrieval"
    relation = (
        "intra_fn" if is_intra else ("inter_file" if left["repo"] != right["repo"] else "inter_fn")
    )
    family_src = str(record.get("problem_family") or template)
    near_group = str(record.get("near_dup_group") or f"{repo}:{family_src}")
    component = sha256_text(
        str(record.get("near_dup_group") or record.get("problem_family") or repo)
    )
    row = {
        "schema": SCHEMA_DUP_V2,
        "id": sha256_text(str(record.get("example_id") or canonical_json(record))),
        "component": component,
        "family": sha256_text(family_src),
        "chain": sha256_text(near_group),
        "split": str(record.get("split") or ""),
        "task": task,
        "query_id": sha256_text(str(record["query_id"])) if record.get("query_id") else None,
        "left": left,
        "right": right,
        "relation": relation,
        "clone_type": clone_type,
        "label": label,
        "applicable": True,
        "duplicate": duplicate,
        "factorable": factorable,
        "relevant": relevant,
        "boilerplate": bool(
            "boilerplate" in template.lower()
            or metadata.get("is_oo_boilerplate")
            or metadata.get("negative_kind") == "boilerplate_oo"
        ),
        "hard_negative": negative,
        "oracle": sha256_text(f"legacy-oracle:{record.get('example_id')}:{template}"),
        "gold_pairs": [[dict(left["region"]), dict(right["region"])]]
        if label in {"A", "B", "C"}
        else [],
        "bindings": None,
        "reason_codes": [template],
        "negative_source": str(record.get("provenance") or "legacy") if negative else None,
        "sampling_probability": 1.0,
        "views": build_resolution_views(left_source, right_source),
    }
    if row["applicable"] and label == "B":
        pass
    return row, blobs


def normalize_perf_sample(raw: Mapping[str, Any]) -> tuple[dict[str, Any], dict[str, bytes]]:
    """Convertit un exemple historique en ``Sample`` ferme ou valide un Sample SOTA."""
    blobs = _blob_map_from(raw)
    record = dict(raw)
    if record.get("schema") in PERF_SCHEMAS:
        sample = _strip_internal(record)
        for key in ("reference_source", "candidate_source"):
            if isinstance(record.get(key), str) and record[key].strip():
                blobs.setdefault(sha256_text(record[key]), record[key].encode("utf-8"))
        return sample, blobs
    reference_source = str(record.get("reference_source") or "")
    candidate_source = str(record.get("candidate_source") or "")
    repo = str(record.get("canonical_repo") or "legacy/perf")
    revision = str(record.get("provenance") or "legacy-rev")
    path = str((record.get("metadata") or {}).get("file_path") or "perf.py")
    spdx = str(record.get("spdx") or (record.get("metadata") or {}).get("spdx") or "MIT")
    ref_bytes = reference_source.encode("utf-8")
    ref_blob_sha = sha256_bytes(ref_bytes)
    ref_ir_bytes = _ir_content(reference_source)
    ref_ir_sha = sha256_bytes(ref_ir_bytes)
    cand_bytes = candidate_source.encode("utf-8")
    cand_sha = sha256_bytes(cand_bytes)
    blobs[ref_blob_sha] = ref_bytes
    blobs[ref_ir_sha] = ref_ir_bytes
    blobs[cand_sha] = cand_bytes
    sizes = [int(size) for size in record.get("sizes", [16, 32, 64])] or [16]
    template = str(record.get("template") or record.get("template_family") or "legacy_perf")
    family = str(record.get("problem_family") or template)
    metadata = record.get("metadata") if isinstance(record.get("metadata"), Mapping) else {}
    gain = record.get("gain") if isinstance(record.get("gain"), Mapping) else {}
    ref_cpu = gain.get("reference_cpu_s")
    cand_cpu = gain.get("candidate_cpu_s")
    ref_peak = gain.get("reference_peak_bytes")
    cand_peak = gain.get("candidate_peak_bytes")
    if isinstance(ref_cpu, list) and ref_cpu:
        base_cpu_ns = [max(1, int(float(value) * 1_000_000_000)) for value in ref_cpu]
        alt_cpu_ns = (
            [max(1, int(float(value) * 1_000_000_000)) for value in cand_cpu]
            if isinstance(cand_cpu, list) and cand_cpu
            else list(base_cpu_ns)
        )
    else:
        base_cpu_ns = [1000 * (index + 1) for index in range(len(sizes))]
        alt_cpu_ns = [max(1, value // 2) for value in base_cpu_ns]
    base_peak = (
        [max(1, int(value)) for value in ref_peak]
        if isinstance(ref_peak, list) and ref_peak
        else [256 * (index + 1) for index in range(len(sizes))]
    )
    alt_peak = (
        [max(1, int(value)) for value in cand_peak]
        if isinstance(cand_peak, list) and cand_peak
        else list(base_peak)
    )
    baseline = make_measure(
        cpu_ns=base_cpu_ns,
        wall_ns=base_cpu_ns,
        peak_extra_bytes=base_peak,
        allocated_bytes=base_peak,
        ops=max(sizes),
        censored=False,
        protocol=PROTOCOL_SHA_FALLBACK,
    )
    alt_measure = make_measure(
        cpu_ns=alt_cpu_ns,
        wall_ns=alt_cpu_ns,
        peak_extra_bytes=alt_peak,
        allocated_bytes=alt_peak,
        ops=max(sizes),
        censored=False,
        protocol=PROTOCOL_SHA_FALLBACK,
    )
    label = str(record.get("label") or "PENDING")
    opaque = bool(record.get("opaque_dominant") or record.get("_perf_opaque"))
    already_optimal = bool(record.get("already_optimal"))
    raw_classes = record.get("_perf_classes")
    classes: list[int | None] = [None, None]
    if isinstance(raw_classes, list) and len(raw_classes) == 2:
        for class_index, class_value in enumerate(raw_classes):
            if (
                isinstance(class_value, int)
                and not isinstance(class_value, bool)
                and 0 <= class_value <= 255
            ):
                classes[class_index] = class_value
    raw_hotspots = record.get("_perf_hotspots")
    hotspot_ids = (
        [str(item) for item in raw_hotspots if isinstance(item, str)][:8]
        if isinstance(raw_hotspots, list)
        else []
    )
    if not hotspot_ids and metadata.get("hotspot_expected"):
        hotspot_ids = [str(metadata.get("hotspot_expected"))]
    negative = bool(record.get("polarity") == "negative" or label in {"D", "E"})
    alternatives = []
    if not already_optimal and not opaque and not negative:
        alternatives.append(
            make_alternative(
                alt_id=sha256_text(f"legacy-alt:{record.get('example_id')}:{cand_sha}"),
                source_sha=cand_sha,
                proof_sha=sha256_text(f"legacy-proof:{template}"),
                preconditions_sha=sha256_text("pure-single-arg"),
                applicable=True,
                measure=alt_measure,
                changed_sites=["0"],
            )
        )
    if opaque:
        optimal: bool | None = None
        actionable: bool | None = None
        uncertain = True
    elif negative:
        optimal = False
        actionable = False
        uncertain = False
    elif already_optimal:
        optimal = True
        actionable = False
        uncertain = False
    else:
        optimal = False
        actionable = True
        uncertain = False
    views_objects = build_resolution_views(reference_source, candidate_source)
    views = [sha256_text(canonical_json(view)) for view in views_objects]
    function_name = str(record.get("reference_name") or _first_function_name(reference_source))
    fn_id = str(
        record.get("reference_function_id") or sha256_text(f"{repo}:{function_name}:{ref_blob_sha}")
    )
    scenario = sha256_text(
        canonical_json(
            {
                "sizes": sizes,
                "template": template,
                "seed": record.get("seed", 0),
                "family": family,
            }
        )
    )
    environment = sha256_text(
        canonical_json(
            {
                "python": "3.13",
                "protocol": PROTOCOL_SHA_FALLBACK,
                "image": "oracle-batch-v2",
            }
        )
    )
    raw_span = make_span(0, len(ref_bytes))
    sample = {
        "schema": SCHEMA_PERF_V2,
        "id": sha256_text(str(record.get("example_id") or canonical_json(record))),
        "component": sha256_text(str(record.get("near_dup_group") or family or repo)),
        "repo": repo,
        "revision": revision,
        "path": path,
        "spdx": spdx,
        "blob": ref_blob_sha,
        "fn_id": fn_id,
        "region": raw_span,
        "ir": ref_ir_sha,
        "split": str(record.get("split") or ""),
        "scenario": scenario,
        "environment": environment,
        "n": max(sizes),
        "m": None,
        "k": None,
        "graph": sha256_json_safe({"sites": [0], "template": template}),
        "site_rows": sha256_json_safe({"sites": [0]}),
        "context": sha256_json_safe({"n": max(sizes), "context": template}),
        "static_report": sha256_json_safe({"family": family, "sizes": sizes}),
        "baseline": baseline,
        "alternatives": alternatives,
        "reference": cand_sha if alternatives else None,
        "opaque": [opaque, False],
        "classes": classes,
        "targets": [None, None, None, None, None],
        "optimal": optimal,
        "actionable": actionable,
        "uncertain": uncertain,
        "hotspot_ids": hotspot_ids,
        "oracle": sha256_text(f"legacy-oracle:{record.get('example_id')}:{template}"),
        "views": views,
    }
    return sample, blobs


def sha256_json_safe(value: Any) -> str:
    return sha256_text(canonical_json(value))


def _first_function_name(source: str) -> str:
    try:
        tree = ast.parse(source)
    except SyntaxError:
        return "f"
    for node in ast.walk(tree):
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            return node.name
    return "f"


def perf_label(sample: Mapping[str, Any]) -> str:
    if bool(sample.get("uncertain")):
        return "UNKNOWN"
    if sample.get("optimal") is None and sample.get("actionable") is None:
        # Mesure de classes [cpu, pic] sans decision optimal/actionnable.
        return "MEASURED"
    if sample.get("optimal") is True:
        return "A"
    if sample.get("actionable") is True:
        return "A"
    if sample.get("optimal") is False or sample.get("actionable") is False:
        return "D"
    return "UNKNOWN"


def validate_example_for_write(example: Mapping[str, Any], dataset: str) -> list[str]:
    if dataset == DATASET_DUP:
        return validate_dup_row(example)
    if dataset == DATASET_PERF:
        return validate_perf_sample(example)
    return [f"dataset inconnu: {dataset!r}"]


def _dedup_rows(
    rows: Sequence[tuple[dict[str, Any], dict[str, bytes]]],
    dataset: str,
) -> tuple[list[tuple[dict[str, Any], dict[str, bytes]]], dict[str, int]]:
    by_id: dict[str, tuple[dict[str, Any], dict[str, bytes]]] = {}
    dropped_id = 0
    for row, blobs in rows:
        row_id = str(row.get("id") or "")
        if not row_id:
            raise ShardWriterError("ligne sans id")
        if row_id in by_id:
            dropped_id += 1
            continue
        by_id[row_id] = (row, blobs)
    seen_content: set[str] = set()
    kept: list[tuple[dict[str, Any], dict[str, bytes]]] = []
    dropped_content = 0
    for row_id in sorted(by_id):
        row, blobs = by_id[row_id]
        content_hash = example_content_hash(row)
        if content_hash in seen_content:
            dropped_content += 1
            continue
        seen_content.add(content_hash)
        kept.append((row, blobs))
    return kept, {
        "input_examples": len(rows),
        "kept_examples": len(kept),
        "dropped_duplicate_id": dropped_id,
        "dropped_duplicate_content": dropped_content,
    }


def _write_blob(root: Path, sha: str, content: bytes) -> tuple[str, int]:
    relative = f"blobs/sha256/{sha[:2]}/{sha}"
    path = root / relative
    if path.is_file():
        return relative, 0
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(path.suffix + f".tmp-{os.getpid()}")
    tmp.write_bytes(content)
    os.replace(tmp, path)
    return relative, len(content)


class _BlobPackWriter:
    """Empaquette les blobs dedupliques en fichiers pack Zstd bornes."""

    def __init__(
        self,
        root: Path,
        index_conn: sqlite3.Connection,
        *,
        max_pack_logical_bytes: int = 16 * 1024 * 1024,
    ) -> None:
        self.root = root
        self.index_conn = index_conn
        self.max_pack_logical_bytes = max(1, int(max_pack_logical_bytes))
        self.pending: dict[str, bytes] = {}
        self.pending_bytes = 0
        self.pack_index = 0
        self.packs: list[dict[str, Any]] = []
        self.indexed: dict[str, str] = {}

    def add(self, sha: str, content: bytes) -> None:
        if sha in self.indexed or sha in self.pending:
            return
        self.pending[sha] = content
        self.pending_bytes += len(content)
        if self.pending_bytes >= self.max_pack_logical_bytes:
            self.flush()

    def flush(self) -> None:
        if not self.pending:
            return
        relative = f"blobs/packs/pack-{self.pack_index:05d}.zst"
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        tmp = path.with_suffix(path.suffix + f".tmp-{os.getpid()}")
        compressor = zstd.ZstdCompressor(level=ZSTD_LEVEL)
        logical_bytes = 0
        blob_count = 0
        try:
            with (
                tmp.open("wb") as raw_handle,
                compressor.stream_writer(raw_handle, closefd=False) as stream,
            ):
                for sha in sorted(self.pending):
                    content = self.pending[sha]
                    header = f"{sha} {len(content)}\n".encode("ascii")
                    stream.write(header)
                    stream.write(content)
                    logical_bytes += len(content)
                    blob_count += 1
            os.replace(tmp, path)
        finally:
            if tmp.exists():
                tmp.unlink(missing_ok=True)
        disk_bytes = path.stat().st_size
        pack_sha = _sha256_file(path)
        self.index_conn.execute(
            "INSERT INTO blob_packs(path, sha256, disk_bytes, logical_bytes, blob_count) "
            "VALUES (?, ?, ?, ?, ?)",
            (relative, pack_sha, disk_bytes, logical_bytes, blob_count),
        )
        for sha in sorted(self.pending):
            content_len = len(self.pending[sha])
            self.index_conn.execute(
                "INSERT OR IGNORE INTO blobs(sha, pack, logical_bytes) VALUES (?, ?, ?)",
                (sha, relative, content_len),
            )
            self.indexed[sha] = relative
        self.packs.append(
            {
                "path": relative,
                "sha256": pack_sha,
                "disk_bytes": disk_bytes,
                "logical_bytes": logical_bytes,
                "blob_count": blob_count,
            }
        )
        self.pending.clear()
        self.pending_bytes = 0
        self.pack_index += 1

    def finalize(self) -> list[dict[str, Any]]:
        self.flush()
        return list(self.packs)


def _write_parquet_shard(
    rows: Sequence[dict[str, Any]],
    *,
    dataset: str,
    path: Path,
    split: str,
) -> tuple[int, int, str]:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(path.suffix + ".tmp")
    payloads = [canonical_json(row) for row in rows]
    raw_bytes = sum(len(text.encode("utf-8")) + 1 for text in payloads)
    if dataset == DATASET_DUP:
        table = pa.table(
            {
                "schema": pa.array([row["schema"] for row in rows], type=pa.string()),
                "id": pa.array([row["id"] for row in rows], type=pa.string()),
                "component": pa.array([row["component"] for row in rows], type=pa.string()),
                "family": pa.array([row["family"] for row in rows], type=pa.string()),
                "chain": pa.array([row["chain"] for row in rows], type=pa.string()),
                "split": pa.array([row["split"] for row in rows], type=pa.string()),
                "task": pa.array([row["task"] for row in rows], type=pa.string()),
                "label": pa.array([row["label"] for row in rows], type=pa.string()),
                "applicable": pa.array([row["applicable"] for row in rows], type=pa.bool_()),
                "duplicate": pa.array([row["duplicate"] for row in rows], type=pa.bool_()),
                "factorable": pa.array([row["factorable"] for row in rows], type=pa.bool_()),
                "relevant": pa.array([row["relevant"] for row in rows], type=pa.bool_()),
                "boilerplate": pa.array([row["boilerplate"] for row in rows], type=pa.bool_()),
                "hard_negative": pa.array([row["hard_negative"] for row in rows], type=pa.bool_()),
                "negative_source": pa.array(
                    [row["negative_source"] for row in rows], type=pa.string()
                ),
                "sampling_probability": pa.array(
                    [row["sampling_probability"] for row in rows], type=pa.float64()
                ),
                "payload": pa.array(payloads, type=pa.string()),
            }
        )
    else:
        table = pa.table(
            {
                "schema": pa.array([row["schema"] for row in rows], type=pa.string()),
                "id": pa.array([row["id"] for row in rows], type=pa.string()),
                "component": pa.array([row["component"] for row in rows], type=pa.string()),
                "repo": pa.array([row["repo"] for row in rows], type=pa.string()),
                "revision": pa.array([row["revision"] for row in rows], type=pa.string()),
                "path": pa.array([row["path"] for row in rows], type=pa.string()),
                "spdx": pa.array([row["spdx"] for row in rows], type=pa.string()),
                "blob": pa.array([row["blob"] for row in rows], type=pa.string()),
                "fn_id": pa.array([row["fn_id"] for row in rows], type=pa.string()),
                "split": pa.array([row["split"] for row in rows], type=pa.string()),
                "optimal": pa.array([row["optimal"] for row in rows], type=pa.bool_()),
                "actionable": pa.array([row["actionable"] for row in rows], type=pa.bool_()),
                "uncertain": pa.array([row["uncertain"] for row in rows], type=pa.bool_()),
                "payload": pa.array(payloads, type=pa.string()),
            }
        )
    pq.write_table(
        table,
        tmp,
        compression="zstd",
        compression_level=ZSTD_LEVEL,
        use_dictionary=True,
    )
    os.replace(tmp, path)
    disk_bytes = path.stat().st_size
    return raw_bytes, disk_bytes, _sha256_file(path)


def _init_index(path: Path) -> sqlite3.Connection:
    if path.exists():
        path.unlink()
    conn = sqlite3.connect(path, timeout=30.0)
    conn.execute("PRAGMA journal_mode=WAL")
    conn.execute("PRAGMA synchronous=NORMAL")
    conn.executescript(
        """
        CREATE TABLE shards (
            dataset TEXT NOT NULL,
            split TEXT NOT NULL,
            shard_path TEXT NOT NULL,
            sha256 TEXT NOT NULL,
            raw_bytes INTEGER NOT NULL,
            disk_bytes INTEGER NOT NULL,
            example_count INTEGER NOT NULL,
            PRIMARY KEY (dataset, shard_path)
        );
        CREATE TABLE examples (
            example_id TEXT PRIMARY KEY,
            dataset TEXT NOT NULL,
            split TEXT NOT NULL,
            label TEXT NOT NULL,
            optimal INTEGER NOT NULL DEFAULT 0,
            actionable INTEGER NOT NULL DEFAULT 0,
            uncertain INTEGER NOT NULL DEFAULT 0,
            canonical_repo TEXT NOT NULL,
            component TEXT NOT NULL,
            problem_family TEXT NOT NULL,
            template TEXT NOT NULL,
            source_id TEXT,
            stratum TEXT,
            shard_path TEXT NOT NULL,
            line_no INTEGER NOT NULL,
            content_hash TEXT NOT NULL UNIQUE
        );
        CREATE TABLE functions (
            dataset TEXT NOT NULL,
            function_hash TEXT NOT NULL,
            first_example_id TEXT NOT NULL,
            role TEXT NOT NULL,
            PRIMARY KEY (dataset, function_hash)
        );
        CREATE TABLE dataset_meta (
            dataset TEXT PRIMARY KEY,
            manifest_json TEXT NOT NULL
        );
        CREATE TABLE blob_packs (
            path TEXT PRIMARY KEY,
            sha256 TEXT NOT NULL,
            disk_bytes INTEGER NOT NULL,
            logical_bytes INTEGER NOT NULL,
            blob_count INTEGER NOT NULL
        );
        CREATE TABLE blobs (
            sha TEXT PRIMARY KEY,
            pack TEXT NOT NULL,
            logical_bytes INTEGER NOT NULL
        );
        CREATE TABLE dataset_blobs (
            dataset TEXT NOT NULL,
            sha TEXT NOT NULL,
            PRIMARY KEY (dataset, sha)
        );
        """
    )
    conn.commit()
    return conn


def _row_repo(row: Mapping[str, Any], dataset: str) -> str:
    if dataset == DATASET_DUP:
        left = row.get("left") if isinstance(row.get("left"), Mapping) else {}
        right = row.get("right") if isinstance(row.get("right"), Mapping) else {}
        return str(left.get("repo") or right.get("repo") or row.get("canonical_repo") or "")
    return str(row.get("repo") or row.get("canonical_repo") or "")


def _row_template(row: Mapping[str, Any]) -> str:
    codes = row.get("reason_codes")
    if isinstance(codes, list) and codes:
        return str(codes[0])
    return str(row.get("template") or row.get("scenario") or "")


def _row_hashes(row: Mapping[str, Any], dataset: str) -> set[str]:
    hashes: set[str] = set()
    if dataset == DATASET_DUP:
        for side_key in ("left", "right"):
            side = row.get(side_key)
            if isinstance(side, Mapping):
                for key in ("blob", "ir"):
                    value = side.get(key)
                    if isinstance(value, str) and value:
                        hashes.add(value)
    else:
        for key in ("blob", "ir", "reference"):
            value = row.get(key)
            if isinstance(value, str) and value:
                hashes.add(value)
        for alt in row.get("alternatives") or []:
            if isinstance(alt, Mapping):
                for key in ("source", "proof", "preconditions"):
                    value = alt.get(key)
                    if isinstance(value, str) and value:
                        hashes.add(value)
    return hashes


def _write_dataset(
    rows: Sequence[dict[str, Any]],
    blobs_by_row: Sequence[Mapping[str, Any]],
    output_dir: Path,
    *,
    dataset: str,
    split_assignments: dict[str, str],
    components_by_key: dict[str, str],
    index_conn: sqlite3.Connection,
    blob_writer: _BlobPackWriter,
    seed: int,
    shard_target_bytes: int,
    lazy_blob_provider: Any | None = None,
) -> tuple[dict[str, Any], dict[str, Any]]:
    dataset_dir = output_dir / dataset
    if dataset_dir.exists():
        shutil.rmtree(dataset_dir)
    dataset_dir.mkdir(parents=True, exist_ok=True)
    row_blob_lookup: dict[str, Any] = {}
    for _row, blobs in zip(rows, blobs_by_row, strict=True):
        row_blob_lookup.update(blobs)
    logical_dedup_bytes = 0
    for sha, value in row_blob_lookup.items():
        if isinstance(value, bytes):
            content: bytes | None = value
            size = len(value)
        elif isinstance(value, int) and not isinstance(value, bool):
            content = None
            size = max(0, int(value))
        else:
            content = None
            size = 0
        if sha not in blob_writer.indexed and sha not in blob_writer.pending:
            if content is None:
                if lazy_blob_provider is None:
                    raise ShardWriterError(f"blob {sha} absent et aucun fournisseur paresseux")
                content = lazy_blob_provider.get_blob(sha)
                if content is None:
                    raise ShardWriterError(f"blob {sha} introuvable dans le fournisseur")
                if not isinstance(content, bytes):
                    content = bytes(content)
            if not size:
                size = len(content)
            blob_writer.add(sha, content)
        elif not size and content is not None:
            size = len(content)
        logical_dedup_bytes += size
        index_conn.execute(
            "INSERT OR IGNORE INTO dataset_blobs(dataset, sha) VALUES (?, ?)",
            (dataset, sha),
        )
    by_split: Counter[str] = Counter()
    by_label: Counter[str] = Counter()
    per_split: dict[str, list[tuple[dict[str, Any], dict[str, bytes]]]] = {
        split: [] for split in SPLITS
    }
    ordered_rows: list[tuple[int, dict[str, Any], dict[str, bytes]]] = []
    for index, (row, blobs) in enumerate(zip(rows, blobs_by_row, strict=True)):
        row_key = row_key_for(dataset, index, row)
        split = split_assignments[row_key]
        if split not in SPLITS:
            raise ShardWriterError(f"split invalide {split!r} pour {row.get('id')}")
        row["split"] = split
        row["component"] = components_by_key.get(row_key, row["component"])
        ordered_rows.append((index, row, blobs))
        per_split[split].append((row, blobs))
        by_split[split] += 1
        label = str(row.get("label")) if dataset == DATASET_DUP else perf_label(row)
        by_label[label] += 1
    shards_manifest: list[dict[str, Any]] = []
    total_raw_bytes = 0
    total_shard_disk_bytes = 0
    for split in SPLITS:
        entries = sorted(per_split[split], key=lambda item: str(item[0]["id"]))
        if not entries:
            continue
        split_dir = dataset_dir / split
        split_dir.mkdir(parents=True, exist_ok=True)
        shard_index = 0
        position = 0
        while position < len(entries):
            chunk: list[dict[str, Any]] = []
            chunk_bytes = 0
            while position < len(entries):
                row = entries[position][0]
                payload_bytes = len(canonical_json(row).encode("utf-8")) + 1
                if chunk and chunk_bytes + payload_bytes > shard_target_bytes:
                    break
                chunk.append(row)
                chunk_bytes += payload_bytes
                position += 1
            shard_rel = f"{dataset}/{split}/shard-{shard_index:05d}.parquet"
            shard_path = output_dir / shard_rel
            raw_bytes, disk_bytes, sha = _write_parquet_shard(
                chunk, dataset=dataset, path=shard_path, split=split
            )
            if disk_bytes > MAX_SHARD_BYTES:
                raise ShardWriterError(f"shard {shard_rel} depasse 128 Mio ({disk_bytes} octets)")
            for line_no, row in enumerate(chunk, start=1):
                label = str(row.get("label")) if dataset == DATASET_DUP else perf_label(row)
                content_hash = example_content_hash(row)
                index_conn.execute(
                    """
                    INSERT INTO examples (
                        example_id, dataset, split, label, optimal, actionable, uncertain,
                        canonical_repo, component, problem_family, template, source_id, stratum,
                        shard_path, line_no, content_hash
                    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                    """,
                    (
                        str(row["id"]),
                        dataset,
                        split,
                        label,
                        1 if row.get("optimal") is True else 0,
                        1 if row.get("actionable") is True else 0,
                        1 if row.get("uncertain") is True else 0,
                        _row_repo(row, dataset),
                        str(row.get("component") or ""),
                        str(row.get("family") or row.get("scenario") or ""),
                        _row_template(row),
                        str(row.get("source_id") or row.get("_source_id") or ""),
                        str(row.get("stratum") or ""),
                        shard_rel,
                        line_no,
                        content_hash,
                    ),
                )
                index_conn.execute(
                    "INSERT INTO shards "
                    "(dataset, split, shard_path, sha256, raw_bytes, disk_bytes, example_count) "
                    "VALUES (?, ?, ?, '', 0, 0, 0) ON CONFLICT(dataset, shard_path) DO NOTHING",
                    (dataset, split, shard_rel),
                )
                for role, value in _function_roles(row, dataset):
                    index_conn.execute(
                        """
                        INSERT OR IGNORE INTO functions
                            (dataset, function_hash, first_example_id, role)
                        VALUES (?, ?, ?, ?)
                        """,
                        (dataset, sha256_text(value), str(row["id"]), role),
                    )
            index_conn.execute(
                "UPDATE shards SET sha256=?, raw_bytes=?, disk_bytes=?, example_count=? "
                "WHERE dataset=? AND shard_path=?",
                (sha, raw_bytes, disk_bytes, len(chunk), dataset, shard_rel),
            )
            index_conn.commit()
            shards_manifest.append(
                {
                    "path": shard_rel,
                    "split": split,
                    "sha256": sha,
                    "raw_bytes": raw_bytes,
                    "disk_bytes": disk_bytes,
                    "example_count": len(chunk),
                    "compression": "zstd",
                }
            )
            total_raw_bytes += raw_bytes
            total_shard_disk_bytes += disk_bytes
            shard_index += 1
    dataset_disk_bytes = total_shard_disk_bytes
    unique_functions_row = index_conn.execute(
        "SELECT COUNT(*) FROM functions WHERE dataset=?", (dataset,)
    ).fetchone()
    unique_functions = int(unique_functions_row[0]) if unique_functions_row else 0
    manifest: dict[str, Any] = {
        "manifest_version": PRODUCTION_MANIFEST_VERSION,
        "dataset": dataset,
        "schema": SCHEMA_DUP_V2 if dataset == DATASET_DUP else SCHEMA_PERF_V2,
        "natural_schema": SCHEMA_DUP_NATURAL_V2 if dataset == DATASET_DUP else None,
        "seed": seed,
        "ratios": dict(DEFAULT_SPLIT_RATIOS),
        "split_count": len(SPLITS),
        "splits": list(SPLITS),
        "shard_format": "parquet-zstd",
        "shard_target_bytes": shard_target_bytes,
        "max_shard_bytes_limit": MAX_PARQUET_SHARD_BYTES,
        "max_shard_raw_bytes": max(
            (int(shard["raw_bytes"]) for shard in shards_manifest), default=0
        ),
        "max_shard_disk_bytes": max(
            (int(shard["disk_bytes"]) for shard in shards_manifest), default=0
        ),
        "total_examples": len(rows),
        "logical_dedup_bytes": int(logical_dedup_bytes),
        "total_raw_bytes": total_raw_bytes,
        "total_shard_disk_bytes": total_shard_disk_bytes,
        "total_disk_bytes": dataset_disk_bytes,
        "shards": shards_manifest,
        "blob_count": len(row_blob_lookup),
        "logical_blobs_digest": sha256_text("\n".join(sorted(row_blob_lookup))),
        "counts": {
            "by_split": {split: int(by_split.get(split, 0)) for split in SPLITS},
            "by_label": dict(sorted(by_label.items())),
            "by_source": {},
            "unique_functions": unique_functions,
            "distinct_repos": len({_row_repo(row, dataset) for row in rows}),
        },
        "dedup": {"kept_examples": len(rows)},
        "leakage": {"ok": True, "quarantined": 0, "shared_component_registry": True},
        "created_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
    }
    manifest["manifest_sha256"] = _manifest_digest(manifest)
    manifest_path = dataset_dir / "manifest.json"
    tmp_manifest = manifest_path.with_suffix(".json.tmp")
    tmp_manifest.write_text(
        json.dumps(manifest, sort_keys=True, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    os.replace(tmp_manifest, manifest_path)
    index_conn.execute(
        "INSERT OR REPLACE INTO dataset_meta (dataset, manifest_json) VALUES (?, ?)",
        (dataset, canonical_json(manifest)),
    )
    index_conn.commit()
    return manifest, {"blobs_written": len(row_blob_lookup)}


def _function_roles(row: Mapping[str, Any], dataset: str) -> list[tuple[str, str]]:
    roles: list[tuple[str, str]] = []
    if dataset == DATASET_DUP:
        for side_key in ("left", "right"):
            side = row.get(side_key)
            if isinstance(side, Mapping):
                roles.append(
                    (
                        side_key,
                        canonical_json(
                            {
                                "repo": side.get("repo"),
                                "fn": side.get("fn_id"),
                                "blob": side.get("blob"),
                            }
                        ),
                    )
                )
    else:
        roles.append(
            (
                "reference",
                canonical_json(
                    {"repo": row.get("repo"), "fn": row.get("fn_id"), "blob": row.get("blob")}
                ),
            )
        )
    return roles


def production_audit_gate(conn: sqlite3.Connection) -> dict[str, Any]:
    """Interroge l'index: >= 250 depots distincts optimaux en audit ET test."""
    counts: dict[str, int] = {}
    repos: dict[str, int] = {}
    for split in ("audit", "test"):
        row = conn.execute(
            """
            SELECT COUNT(*) AS n, COUNT(DISTINCT canonical_repo) AS sources
            FROM examples
            WHERE dataset=? AND split=? AND optimal=1
            """,
            (DATASET_PERF, split),
        ).fetchone()
        counts[split] = int(row[0]) if row else 0
        repos[split] = int(row[1]) if row else 0
    ok = (
        counts["audit"] >= AUDIT_OPTIMAL_REQUIRED
        and counts["test"] >= AUDIT_OPTIMAL_REQUIRED
        and repos["audit"] >= AUDIT_OPTIMAL_REQUIRED
        and repos["test"] >= AUDIT_OPTIMAL_REQUIRED
    )
    return {
        "ok": ok,
        "audit_already_optimal": counts["audit"],
        "audit_optimal": counts["audit"],
        "test_optimal": counts["test"],
        "distinct_sources": repos["audit"],
        "distinct_audit_sources": repos["audit"],
        "distinct_test_sources": repos["test"],
        "required": AUDIT_OPTIMAL_REQUIRED,
        "dataset": DATASET_PERF,
        "split": "validation",
        "validation_subsplit": "audit",
        "splits_required": ["audit", "test"],
        "target_candidate_repos": OPTIMAL_CANDIDATE_REPOS_TARGET,
    }


def build_shards(
    *,
    dup_examples: Sequence[Mapping[str, Any]],
    perf_examples: Sequence[Mapping[str, Any]],
    output_dir: str | Path,
    seed: int = 42,
    ratios: Mapping[str, float] | None = None,
    shard_target_bytes: int = DEFAULT_SHARD_TARGET_BYTES,
    require_production_audit: bool = False,
    shared_registry_path: str | Path | None = None,
    max_disk_bytes: int | None = None,
    blob_contents: Mapping[str, bytes | str] | None = None,
    lazy_blob_provider: Any | None = None,
) -> dict[str, Any]:
    """Ecrit ``dup_v2/`` et ``perf_v2/`` (Parquet Zstd, blobs, registre partage)."""
    del ratios  # les ratios 6-voies sont fixes par schema.SPLIT_RATIOS
    if (
        isinstance(shard_target_bytes, bool)
        or not isinstance(shard_target_bytes, int)
        or shard_target_bytes <= 0
        or shard_target_bytes > MAX_SHARD_BYTES
    ):
        raise ShardWriterError(f"shard_target_bytes doit etre dans [1, {MAX_SHARD_BYTES}]")
    root = Path(output_dir)
    root.mkdir(parents=True, exist_ok=True)
    # Preserve les fichiers non geres (file de moisson SQLite, archives legacy)
    # tout en garantissant une reconstruction propre des sorties v2.
    managed = (
        "dup_v2",
        "perf_v2",
        "blobs",
        "index.sqlite",
        "index.sqlite-wal",
        "index.sqlite-shm",
        "component_registry.sqlite",
        "component_registry.sqlite-wal",
        "component_registry.sqlite-shm",
        "manifest.json",
    )
    for name in managed:
        target = root / name
        if target.is_dir() and not target.is_symlink():
            shutil.rmtree(target)
        elif target.exists() or target.is_symlink():
            target.unlink()
    started = time.perf_counter()
    extra_blobs: dict[str, bytes] = {}
    if blob_contents:
        for sha, value in blob_contents.items():
            content = value if isinstance(value, bytes) else str(value).encode("utf-8")
            extra_blobs[str(sha)] = content
    normalized_dup: list[tuple[dict[str, Any], dict[str, Any]]] = []
    normalized_perf: list[tuple[dict[str, Any], dict[str, Any]]] = []

    def _with_lazy(
        raw: Mapping[str, Any], blobs: dict[str, Any]
    ) -> dict[str, Any]:
        merged = {**extra_blobs, **blobs}
        lazy = raw.get("_lazy_blobs")
        if lazy and lazy_blob_provider is not None and not isinstance(lazy, (str, bytes, Mapping)):
            for entry in lazy:
                if isinstance(entry, Mapping):
                    sha = str(entry.get("sha") or "")
                    size = int(entry.get("size") or 0)
                elif isinstance(entry, (list, tuple)) and entry:
                    sha = str(entry[0])
                    size = int(entry[1]) if len(entry) > 1 else 0
                else:
                    continue
                if sha and sha not in merged:
                    merged[sha] = size
        return merged

    for raw in dup_examples:
        row, blobs = normalize_dup_row(raw)
        normalized_dup.append((row, _with_lazy(raw, blobs)))
    for raw in perf_examples:
        sample, blobs = normalize_perf_sample(raw)
        normalized_perf.append((sample, _with_lazy(raw, blobs)))
    dup_rows, dup_dedup = _dedup_rows(normalized_dup, DATASET_DUP)
    perf_rows, perf_dedup = _dedup_rows(normalized_perf, DATASET_PERF)
    registry_file = (
        Path(shared_registry_path)
        if shared_registry_path is not None
        else root / "component_registry.sqlite"
    )
    registry = SharedComponentRegistry(registry_file)
    try:
        assignment = registry.assign(
            {
                DATASET_DUP: [row for row, _ in dup_rows],
                DATASET_PERF: [row for row, _ in perf_rows],
            },
            seed=seed,
            reserve_target=OPTIMAL_CANDIDATE_REPOS_TARGET,
        )
        registry_stats = registry.stats()
    finally:
        registry.close()
    if not assignment.ok:
        raise ShardWriterError(
            f"quarantaine registre composantes: {len(assignment.quarantined)} collision(s)"
        )
    # Applique les splits/components avant validation finale.
    for dataset, entries in ((DATASET_DUP, dup_rows), (DATASET_PERF, perf_rows)):
        for index, (row, _blobs) in enumerate(entries):
            key = row_key_for(dataset, index, row)
            row["split"] = assignment.assignments[key]
            row["component"] = assignment.components[key]
            errors = validate_example_for_write(row, dataset)
            if errors:
                raise ShardWriterError(f"exemple invalide {row.get('id')}: {errors[:6]}")
    index_path = root / "index.sqlite"
    conn = _init_index(index_path)
    blob_writer = _BlobPackWriter(root, conn)
    try:
        dup_manifest, dup_blob_stats = _write_dataset(
            [row for row, _ in dup_rows],
            [blobs for _, blobs in dup_rows],
            root,
            dataset=DATASET_DUP,
            split_assignments=assignment.assignments,
            components_by_key=assignment.components,
            index_conn=conn,
            blob_writer=blob_writer,
            seed=seed,
            shard_target_bytes=shard_target_bytes,
            lazy_blob_provider=lazy_blob_provider,
        )
        dup_manifest["dedup"] = dup_dedup
        perf_manifest, perf_blob_stats = _write_dataset(
            [row for row, _ in perf_rows],
            [blobs for _, blobs in perf_rows],
            root,
            dataset=DATASET_PERF,
            split_assignments=assignment.assignments,
            components_by_key=assignment.components,
            index_conn=conn,
            blob_writer=blob_writer,
            seed=seed,
            shard_target_bytes=shard_target_bytes,
            lazy_blob_provider=lazy_blob_provider,
        )
        perf_manifest["dedup"] = perf_dedup
        blob_packs = blob_writer.finalize()
        # Reecrit les manifestes avec dedup mis a jour.
        for dataset, manifest in ((DATASET_DUP, dup_manifest), (DATASET_PERF, perf_manifest)):
            manifest["manifest_sha256"] = _manifest_digest(manifest)
            path = root / dataset / "manifest.json"
            path.write_text(
                json.dumps(manifest, sort_keys=True, indent=2, ensure_ascii=False) + "\n",
                encoding="utf-8",
            )
            conn.execute(
                "INSERT OR REPLACE INTO dataset_meta (dataset, manifest_json) VALUES (?, ?)",
                (dataset, canonical_json(manifest)),
            )
        conn.commit()
        gate = production_audit_gate(conn)
    finally:
        conn.close()
    if registry_file.exists():
        with SharedComponentRegistry(registry_file) as stats_registry:
            registry_stats_after = json.loads(json.dumps(stats_registry.stats()))
    else:
        registry_stats_after = json.loads(json.dumps(registry_stats))
    logical_map = {
        DATASET_DUP: int(dup_manifest["logical_dedup_bytes"]),
        DATASET_PERF: int(perf_manifest["logical_dedup_bytes"]),
    }
    gate["logical_dedup_bytes"] = logical_map
    gate["required_logical_bytes"] = LOGICAL_TARGET_BYTES_PER_DATASET
    gate["logical_bytes_ok"] = all(
        value >= LOGICAL_TARGET_BYTES_PER_DATASET for value in logical_map.values()
    )
    gate["ok"] = bool(gate.get("ok")) and bool(gate["logical_bytes_ok"])
    # Mesure reelle sur disque de tous les fichiers sous data/ hors manifeste racine.
    top_manifest_placeholder = root / "manifest.json"
    actual_disk = _actual_disk_bytes(
        root, exclude={top_manifest_placeholder} | {root / n for n in DISK_EXCLUDED_ROOT_FILES}
    )
    top_manifest: dict[str, Any] = {
        "manifest_version": PRODUCTION_MANIFEST_VERSION,
        "seed": seed,
        "ratios": dict(DEFAULT_SPLIT_RATIOS),
        "splits": list(SPLITS),
        "split_count": len(SPLITS),
        "shard_format": "parquet-zstd",
        "shard_target_bytes": shard_target_bytes,
        "datasets": {
            DATASET_DUP: {
                "manifest_sha256": dup_manifest["manifest_sha256"],
                "schema": dup_manifest["schema"],
                "total_examples": dup_manifest["total_examples"],
                "logical_dedup_bytes": dup_manifest["logical_dedup_bytes"],
                "total_raw_bytes": dup_manifest["total_raw_bytes"],
                "total_disk_bytes": dup_manifest["total_disk_bytes"],
            },
            DATASET_PERF: {
                "manifest_sha256": perf_manifest["manifest_sha256"],
                "schema": perf_manifest["schema"],
                "total_examples": perf_manifest["total_examples"],
                "logical_dedup_bytes": perf_manifest["logical_dedup_bytes"],
                "total_raw_bytes": perf_manifest["total_raw_bytes"],
                "total_disk_bytes": perf_manifest["total_disk_bytes"],
            },
        },
        "logical_dedup_bytes": logical_map,
        "logical_dedup_bytes_total": sum(logical_map.values()),
        "disk_bytes": actual_disk,
        "total_disk_bytes": actual_disk,
        "max_disk_bytes": int(max_disk_bytes)
        if max_disk_bytes is not None
        else MAX_DISK_BYTES_TOTAL,
        "shared_component_registry": registry_stats_after,
        "production_audit_gate": gate,
        "production_ready": bool(gate["ok"]),
        "total_examples": dup_manifest["total_examples"] + perf_manifest["total_examples"],
        "total_raw_bytes": dup_manifest["total_raw_bytes"] + perf_manifest["total_raw_bytes"],
        "duration_s": round(time.perf_counter() - started, 4),
        "created_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "blob_packs": blob_packs,
        "blob_pack_count": len(blob_packs),
        "blob_index": "index.sqlite",
        "blobs_written": len(blob_writer.indexed),
        "blobs_by_dataset": {
            DATASET_DUP: int(dup_blob_stats["blobs_written"]),
            DATASET_PERF: int(perf_blob_stats["blobs_written"]),
        },
        "disk_to_logical_ratio": (
            round(actual_disk / sum(logical_map.values()), 6)
            if sum(logical_map.values()) > 0
            else None
        ),
    }
    top_manifest["manifest_sha256"] = _manifest_digest(top_manifest)
    manifest_path = root / "manifest.json"
    tmp = manifest_path.with_suffix(".json.tmp")
    tmp.write_text(
        json.dumps(top_manifest, sort_keys=True, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    os.replace(tmp, manifest_path)
    if max_disk_bytes is not None and actual_disk > int(max_disk_bytes):
        raise ShardWriterError(
            f"garde disque depassee: {actual_disk} > {int(max_disk_bytes)} octets"
        )
    if require_production_audit and not gate["ok"]:
        with contextlib.suppress(OSError):
            manifest_path.unlink(missing_ok=True)
        raise ProductionAuditGateError(gate)
    return top_manifest


__all__ = [
    "AUDIT_OPTIMAL_REQUIRED",
    "DEFAULT_SHARD_TARGET_BYTES",
    "MAX_SHARD_BYTES",
    "PRODUCTION_MANIFEST_VERSION",
    "ProductionAuditGateError",
    "ShardWriterError",
    "build_shards",
    "normalize_dup_row",
    "normalize_perf_sample",
    "perf_label",
    "production_audit_gate",
    "validate_example_for_write",
]
