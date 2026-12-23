"""Verificateur independant SOTA v2 des shards Parquet Zstd, blobs et splits.

Verifie :

* manifestes et SHA-256 des shards Parquet et blobs adresses par SHA-256 ;
* schemas fermes ``dup_v2/1`` / ``dup_v2/natural/1`` / ``perf_v2/1`` ;
* six partitions strictement disjointes, sans fuite inter-splits ni
  inter-datasets via le registre partage de composantes ;
* invariants bloquants : ``verify_zero_leakage == true``, ``quarantined == 0``,
  aucun label F negatif (F => trois nulls), B non applicable exclu ;
* comptabilite ``logical_dedup_bytes`` par dataset et ``disk_bytes`` reels ;
* garde de production : >= 250 depots distincts optimaux confirmes dans
  ``audit`` ET dans ``test``, >= 10 Go decimaux logiques dedupliques par
  dataset, disque <= garde.
"""

from __future__ import annotations

import hashlib
import io
import json
import math
import os
import sqlite3
from collections import Counter, defaultdict
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any

import pyarrow.parquet as pq
import zstandard as zstd

from .components import row_identity_tokens
from .schema import (
    AUDIT_OPTIMAL_REQUIRED,
    DATASET_DUP,
    DATASET_PERF,
    DATASETS,
    LOGICAL_TARGET_BYTES_PER_DATASET,
    MAX_DISK_BYTES_TOTAL,
    MAX_PARQUET_SHARD_BYTES,
    SPLITS,
    VALIDATION_SUBSPLITS,
    canonical_json,
    example_content_hash,
    is_negative_example,
    sha256_text,
)
from .shard_writer import (
    DISK_EXCLUDED_ROOT_FILES,
    ProductionAuditGateError,
    perf_label,
    validate_example_for_write,
)
from .strata import (
    DATA_VERSION_V21,
    DATA_VERSION_V22,
    DATA_VERSION_V23,
    V23_ACTIONABLE_MIN,
    V23_CPU_GAIN_THRESHOLD,
    V23_MAX_DISK_BYTES,
    V23_MIN_LOGICAL_BYTES,
    V23_RAM_GAIN_THRESHOLD,
    V23_TARGET35_COVERAGE_MIN,
    StrataCounter,
    check_strata,
)

_LEGACY_IDENTITY_KEYS = (
    "example_id",
    "canonical_repo",
    "problem_family",
    "transform_origin",
    "code_hash",
    "ir_hash",
    "near_dup_group",
    "source_id",
    "template",
)


def _manifest_digest(manifest: Mapping[str, Any]) -> str:
    payload = {key: value for key, value in manifest.items() if key != "manifest_sha256"}
    return sha256_text(canonical_json(payload))


def _sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        while True:
            chunk = handle.read(1024 * 1024)
            if not chunk:
                break
            digest.update(chunk)
    return digest.hexdigest()


def _safe_rel_path(root: Path, relative: str) -> Path:
    candidate = (root / relative).resolve()
    root_resolved = root.resolve()
    try:
        candidate.relative_to(root_resolved)
    except ValueError as exc:
        raise ValueError(f"chemin hors racine: {relative!r}") from exc
    return candidate


def _actual_disk_bytes(root: Path, *, exclude: set[Path] | None = None) -> int:
    skip = exclude or set()
    total = 0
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


def _row_repo(row: Mapping[str, Any], dataset: str) -> str:
    if dataset == DATASET_DUP:
        left = row.get("left") if isinstance(row.get("left"), Mapping) else {}
        right = row.get("right") if isinstance(row.get("right"), Mapping) else {}
        return str(left.get("repo") or right.get("repo") or row.get("canonical_repo") or "")
    return str(row.get("repo") or row.get("canonical_repo") or "")


def _verify_dataset(
    root: Path,
    dataset: str,
    *,
    expected_manifest_sha: str | None,
) -> tuple[dict[str, Any], list[dict[str, Any]], list[dict[str, Any]], set[str]]:
    dataset_dir = root / dataset
    manifest_path = dataset_dir / "manifest.json"
    result: dict[str, Any] = {
        "dataset": dataset,
        "manifest_exists": manifest_path.is_file(),
        "manifest_sha_ok": False,
        "shards_sha_ok": False,
        "blobs_sha_ok": False,
        "stats_match": False,
        "dedup_ok": False,
        "labels_ok": False,
        "views_ok": True,
        "index_ok": False,
        "ok": False,
        "total_examples": 0,
        "logical_dedup_bytes": 0,
        "logical_dedup_bytes_manifest": 0,
        "total_raw_bytes": 0,
        "total_disk_bytes": 0,
        "total_shard_disk_bytes": 0,
        "shards": 0,
        "duplicate_example_ids": 0,
        "duplicate_content_hashes": 0,
        "f_labeled_negative": 0,
        "f_examples": 0,
        "b_non_applicable": 0,
        "b_non_applicable_excluded": True,
        "quarantined": 0,
        "labels": {},
        "labels_by_split": {},
        "splits": {},
        "validation_subsplits": {},
        "audit_already_optimal": 0,
        "audit_already_optimal_distinct_sources": 0,
        "test_optimal": 0,
        "test_optimal_distinct_sources": 0,
        "invalid_examples": 0,
        "invalid_labels": 0,
        "invalid_views": 0,
        "max_shard_disk_bytes": 0,
    }
    if not manifest_path.is_file():
        return result, [], [], set()
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        result["error"] = "manifeste dataset illisible"
        return result, [], [], set()
    if not isinstance(manifest, dict):
        result["error"] = "manifeste dataset non objet"
        return result, [], [], set()
    computed_sha = _manifest_digest(manifest)
    result["manifest_sha_ok"] = computed_sha == manifest.get("manifest_sha256") and (
        expected_manifest_sha is None or computed_sha == expected_manifest_sha
    )
    shard_entries = manifest.get("shards")
    if not isinstance(shard_entries, list):
        result["error"] = "manifeste sans liste shards"
        return result, [], [], set()
    seen_ids: set[str] = set()
    seen_content: set[str] = set()
    duplicate_ids = 0
    duplicate_content = 0
    labels: Counter[str] = Counter()
    labels_by_split: dict[str, Counter[str]] = defaultdict(Counter)
    by_split: Counter[str] = Counter()
    validation_subsplits: Counter[str] = Counter()
    f_labeled_negative = 0
    f_examples = 0
    b_non_applicable = 0
    quarantined = 0
    invalid_examples = 0
    invalid_labels = 0
    invalid_views = 0
    total_examples = 0
    total_raw_bytes = 0
    total_shard_disk_bytes = 0
    shards_sha_ok = True
    max_shard_disk = 0
    audit_optimal = 0
    audit_sources: set[str] = set()
    test_optimal = 0
    test_sources: set[str] = set()
    v23_actionable: dict[str, dict[str, int]] = {
        split: {"total": 0, "measured": 0, "violations": 0} for split in SPLITS
    }
    v23_violation_examples: list[str] = []
    all_rows: list[dict[str, Any]] = []
    all_lean: list[dict[str, Any]] = []
    strata = StrataCounter(dataset)
    dataset_hashes: set[str] = set()
    for shard in shard_entries:
        if not isinstance(shard, Mapping):
            shards_sha_ok = False
            continue
        relative = str(shard.get("path", ""))
        try:
            shard_path = _safe_rel_path(root, relative)
        except ValueError:
            shards_sha_ok = False
            continue
        if not shard_path.is_file():
            shards_sha_ok = False
            continue
        actual_sha = _sha256_file(shard_path)
        if actual_sha != shard.get("sha256"):
            shards_sha_ok = False
        actual_disk = shard_path.stat().st_size
        if actual_disk != int(shard.get("disk_bytes", -1)):
            shards_sha_ok = False
        if actual_disk > MAX_PARQUET_SHARD_BYTES:
            shards_sha_ok = False
        max_shard_disk = max(max_shard_disk, actual_disk)
        split_from_path = relative.split("/")[1] if "/" in relative else ""
        shard_split = str(shard.get("split", ""))
        if shard_split != split_from_path or shard_split not in SPLITS:
            shards_sha_ok = False
        raw_bytes = 0
        line_count = 0
        try:
            table = pq.read_table(shard_path)
            payloads = table.column("payload").to_pylist()
        except Exception:
            shards_sha_ok = False
            payloads = []
        for payload in payloads:
            if not isinstance(payload, str):
                invalid_examples += 1
                continue
            raw_bytes += len(payload.encode("utf-8")) + 1
            line_count += 1
            try:
                record = json.loads(payload)
            except ValueError:
                invalid_examples += 1
                continue
            if not isinstance(record, dict):
                invalid_examples += 1
                continue
            total_examples += 1
            example_id = str(record.get("id") or "")
            if example_id in seen_ids:
                duplicate_ids += 1
            seen_ids.add(example_id)
            content_hash = example_content_hash(record)
            if content_hash in seen_content:
                duplicate_content += 1
            seen_content.add(content_hash)
            errors = validate_example_for_write(record, dataset)
            for err in errors:
                if "views" in err or "removed" in err or "critical_missing" in err:
                    invalid_views += 1
                elif "label" in err or "F" in err or "negative" in err:
                    invalid_labels += 1
                elif "applicable" in err and "B" in err:
                    b_non_applicable += 1
                else:
                    invalid_examples += 1
            if errors:
                invalid_examples += 1
            split = str(record.get("split", ""))
            if split not in SPLITS:
                quarantined += 1
            by_split[split] += 1
            if split in VALIDATION_SUBSPLITS:
                validation_subsplits[split] += 1
            label = str(record.get("label")) if dataset == DATASET_DUP else perf_label(record)
            strata.add(record)
            labels[label] += 1
            labels_by_split[split][label] += 1
            if dataset == DATASET_DUP and label == "F":
                f_examples += 1
            if dataset == DATASET_DUP and is_negative_example(record) and label == "F":
                f_labeled_negative += 1
            if dataset == DATASET_DUP and label == "B" and record.get("applicable") is False:
                b_non_applicable += 1
            repo = _row_repo(record, dataset)
            if dataset == DATASET_PERF and record.get("optimal") is True:
                if split == "audit":
                    audit_optimal += 1
                    audit_sources.add(repo)
                elif split == "test":
                    test_optimal += 1
                    test_sources.add(repo)
            if dataset == DATASET_PERF and record.get("actionable") is True:
                info = v23_actionable.setdefault(
                    split, {"total": 0, "measured": 0, "violations": 0}
                )
                info["total"] += 1
                targets = record.get("targets")
                t3 = targets[3] if isinstance(targets, list) and len(targets) == 5 else None
                t4 = targets[4] if isinstance(targets, list) and len(targets) == 5 else None
                finite = (
                    isinstance(t3, (int, float))
                    and not isinstance(t3, bool)
                    and math.isfinite(float(t3))
                    and isinstance(t4, (int, float))
                    and not isinstance(t4, bool)
                    and math.isfinite(float(t4))
                )
                if finite:
                    info["measured"] += 1
                    g_cpu = float(t3)
                    g_ram = float(t4)
                    if not (
                        (g_cpu >= V23_CPU_GAIN_THRESHOLD or g_ram >= V23_RAM_GAIN_THRESHOLD)
                        and min(g_cpu, g_ram) >= 0.0
                    ):
                        info["violations"] += 1
                        v23_violation_examples.append(
                            f"{example_id}: g_cpu={g_cpu:.6f} g_ram={g_ram:.6f}"
                        )
            dataset_hashes.update(_row_hashes(record, dataset))
            lean = {
                "example_id": example_id,
                "split": split,
                "dataset": dataset,
                "canonical_repo": repo,
                "source_id": str(record.get("source_id") or ""),
                "template": str((record.get("reason_codes") or [""])[0]),
                "identity": row_identity_tokens(record, dataset),
            }
            all_lean.append(lean)
        total_raw_bytes += raw_bytes
        total_shard_disk_bytes += actual_disk
        if raw_bytes != int(shard.get("raw_bytes", -1)):
            shards_sha_ok = False
        if line_count != int(shard.get("example_count", -1)):
            shards_sha_ok = False
    # Blobs dedupliques: tailles logiques lues depuis l'index partage
    # (la verification des packs Zstd est faite globalement dans verify_manifest).
    logical_bytes = 0
    dataset_blob_count = 0
    blobs_sha_ok = False
    index_path_early = root / "index.sqlite"
    if index_path_early.is_file():
        try:
            conn_blobs = sqlite3.connect(
                f"file:{index_path_early}?mode=ro&immutable=1", uri=True
            )
            try:
                rows = conn_blobs.execute(
                    "SELECT b.logical_bytes FROM dataset_blobs d "
                    "JOIN blobs b ON b.sha = d.sha WHERE d.dataset = ?",
                    (dataset,),
                ).fetchall()
                logical_bytes = sum(int(row[0]) for row in rows)
                dataset_blob_count = len(rows)
                blobs_sha_ok = True
            finally:
                conn_blobs.close()
        except sqlite3.Error:
            blobs_sha_ok = False
    manifest_logical = int(manifest.get("logical_dedup_bytes", 0))
    result["shards_sha_ok"] = shards_sha_ok
    result["blobs_sha_ok"] = blobs_sha_ok
    result["logical_blob_count"] = dataset_blob_count
    result["shards"] = len(shard_entries)
    result["total_examples"] = total_examples
    result["total_raw_bytes"] = total_raw_bytes
    result["total_shard_disk_bytes"] = total_shard_disk_bytes
    result["total_disk_bytes"] = 0
    result["logical_dedup_bytes"] = logical_bytes
    result["logical_dedup_bytes_manifest"] = manifest_logical
    result["max_shard_disk_bytes"] = max_shard_disk
    result["duplicate_example_ids"] = duplicate_ids
    result["duplicate_content_hashes"] = duplicate_content
    result["f_labeled_negative"] = f_labeled_negative
    result["f_examples"] = f_examples
    result["b_non_applicable"] = b_non_applicable
    result["b_non_applicable_excluded"] = b_non_applicable == 0
    result["quarantined"] = quarantined
    result["labels"] = dict(sorted(labels.items()))
    result["labels_by_split"] = {
        split: dict(sorted(counter.items())) for split, counter in sorted(labels_by_split.items())
    }
    result["splits"] = {split: int(by_split.get(split, 0)) for split in SPLITS}
    result["validation_subsplits"] = {
        name: int(validation_subsplits.get(name, 0)) for name in VALIDATION_SUBSPLITS
    }
    result["strata"] = strata.matrix()
    result["strata_failures"] = check_strata(dataset, strata)
    if dataset == DATASET_PERF:
        result["v23_actionable"] = v23_actionable
        result["v23_violation_examples"] = v23_violation_examples[:20]
    result["audit_already_optimal"] = audit_optimal
    result["audit_already_optimal_distinct_sources"] = len(audit_sources)
    result["test_optimal"] = test_optimal
    result["test_optimal_distinct_sources"] = len(test_sources)
    result["invalid_examples"] = invalid_examples
    result["invalid_labels"] = invalid_labels
    result["invalid_views"] = invalid_views
    result["dedup_ok"] = duplicate_ids == 0 and duplicate_content == 0
    result["labels_ok"] = (
        f_labeled_negative == 0
        and invalid_labels == 0
        and invalid_examples == 0
        and b_non_applicable == 0
    )
    result["views_ok"] = invalid_views == 0
    expected_counts = manifest.get("counts") or {}
    manifest_by_split = (
        (expected_counts.get("by_split") or {}) if isinstance(expected_counts, Mapping) else {}
    )
    manifest_labels = (
        (expected_counts.get("by_label") or {}) if isinstance(expected_counts, Mapping) else {}
    )
    stats_match = (
        int(manifest.get("total_examples", -1)) == total_examples
        and int(manifest.get("total_raw_bytes", -1)) == total_raw_bytes
        and int(manifest.get("logical_dedup_bytes", -1)) == logical_bytes
        and int(manifest.get("total_shard_disk_bytes", -1)) == total_shard_disk_bytes
        and {split: int(manifest_by_split.get(split, 0)) for split in SPLITS}
        == {split: int(by_split.get(split, 0)) for split in SPLITS}
        and dict(manifest_labels) == dict(sorted(labels.items()))
    )
    result["stats_match"] = stats_match
    # Index SQLite.
    index_path = root / "index.sqlite"
    index_ok = False
    if index_path.is_file():
        try:
            conn = sqlite3.connect(f"file:{index_path}?mode=ro&immutable=1", uri=True)
            try:
                row = conn.execute(
                    "SELECT COUNT(*) FROM examples WHERE dataset=?", (dataset,)
                ).fetchone()
                index_ok = row is not None and int(row[0]) == total_examples
                if index_ok and "unique_functions" in expected_counts:
                    frow = conn.execute(
                        "SELECT COUNT(*) FROM functions WHERE dataset=?", (dataset,)
                    ).fetchone()
                    index_ok = frow is not None and int(frow[0]) == int(
                        expected_counts["unique_functions"]
                    )
            finally:
                conn.close()
        except sqlite3.Error:
            index_ok = False
    result["index_ok"] = index_ok
    result["ok"] = _dataset_report_ok(result)
    return result, all_rows, all_lean, dataset_hashes


def _dataset_report_ok(report: Mapping[str, Any]) -> bool:
    return bool(
        report.get("manifest_sha_ok")
        and report.get("shards_sha_ok")
        and report.get("blobs_sha_ok")
        and report.get("stats_match")
        and report.get("dedup_ok")
        and report.get("labels_ok")
        and report.get("views_ok")
        and report.get("index_ok")
    )


def _verify_blob_packs(root: Path, manifest: Mapping[str, Any]) -> tuple[bool, dict[str, Any]]:
    """Verifie les packs Zstd, chaque blob SHA-256 et l'index partage.

    L'index est parcouru en flux (ordre d'insertion par pack) pour supporter
    des campagnes a plusieurs millions de blobs avec une memoire bornee.
    """
    ok = True
    packs = manifest.get("blob_packs")
    if not isinstance(packs, list):
        return False, {"error": "blob_packs absent", "packs": 0, "blobs": 0}
    index_path = root / "index.sqlite"
    if not index_path.is_file():
        return False, {"error": "index.sqlite absent", "packs": len(packs), "blobs": 0}
    try:
        conn = sqlite3.connect(f"file:{index_path}?mode=ro&immutable=1", uri=True)
    except sqlite3.Error:
        return False, {"error": "index.sqlite illisible", "packs": len(packs), "blobs": 0}
    seen_blobs_total = 0
    verified_packs = 0
    try:
        total_index_row = conn.execute("SELECT COUNT(*) FROM blobs").fetchone()
        total_index_blobs = int(total_index_row[0]) if total_index_row else -1
        blob_cursor = conn.execute(
            "SELECT sha, pack, logical_bytes FROM blobs ORDER BY rowid"
        )
        next_row = blob_cursor.fetchone()
        for entry in packs:
            if not isinstance(entry, Mapping):
                ok = False
                continue
            relative = str(entry.get("path") or "")
            try:
                pack_path = _safe_rel_path(root, relative)
            except ValueError:
                ok = False
                continue
            # Consomme les lignes d'index du pack courant (ordre d'insertion).
            expected: dict[str, int] = {}
            while next_row is not None and str(next_row[1]) == relative:
                sha = str(next_row[0])
                if sha in expected:
                    ok = False
                expected[sha] = int(next_row[2])
                next_row = blob_cursor.fetchone()
            if not pack_path.is_file():
                ok = False
                # Avance les lignes restantes si l'index contenait d'autres packs.
                continue
            if int(pack_path.stat().st_size) != int(entry.get("disk_bytes", -1)):
                ok = False
            if _sha256_file(pack_path) != entry.get("sha256"):
                ok = False
            try:
                decompressor = zstd.ZstdDecompressor()
                with (
                    pack_path.open("rb") as raw_handle,
                    decompressor.stream_reader(raw_handle) as stream,
                ):
                    reader = io.BufferedReader(stream, buffer_size=1024 * 1024)
                    count = 0
                    logical_total = 0
                    while True:
                        header = reader.readline()
                        if not header:
                            break
                        parts = header.decode("ascii", errors="replace").strip().split(" ")
                        if len(parts) != 2 or len(parts[0]) != 64:
                            ok = False
                            break
                        sha, length_raw = parts
                        try:
                            length = int(length_raw)
                        except ValueError:
                            ok = False
                            break
                        if length < 0:
                            ok = False
                            break
                        content = reader.read(length)
                        if len(content) != length:
                            ok = False
                            break
                        if hashlib.sha256(content).hexdigest() != sha:
                            ok = False
                            break
                        indexed_length = expected.pop(sha, None)
                        if indexed_length is None or indexed_length != length:
                            ok = False
                            break
                        logical_total += length
                        count += 1
                    if expected:
                        ok = False
                    if count != int(entry.get("blob_count", -1)):
                        ok = False
                    if logical_total != int(entry.get("logical_bytes", -1)):
                        ok = False
                    seen_blobs_total += count
                    verified_packs += 1
            except (OSError, zstd.ZstdError):
                ok = False
        if next_row is not None:
            ok = False
        if seen_blobs_total != total_index_blobs:
            ok = False
    except sqlite3.Error:
        return False, {"error": "tables blobs illisibles", "packs": len(packs), "blobs": 0}
    finally:
        conn.close()
    return ok, {
        "packs": len(packs),
        "verified_packs": verified_packs,
        "blobs": seen_blobs_total,
        "blob_packs_ok": ok,
    }

def _check_cross_dataset_leakage(root: Path, all_lean: list[dict[str, Any]]) -> dict[str, Any]:
    """Verifie splits disjoints par jeton/composante et registre partage."""
    token_splits: dict[str, set[str]] = defaultdict(set)
    repo_splits: dict[str, set[str]] = defaultdict(set)
    for item in all_lean:
        split = str(item.get("split"))
        for token in item.get("identity") or []:
            token_splits[str(token)].add(split)
        repo = str(item.get("canonical_repo") or "")
        if repo:
            repo_splits[repo].add(split)
    interpolated: dict[str, list[str]] = {}
    for token, splits in token_splits.items():
        if len(splits) > 1:
            interpolated[token] = sorted(splits)
    repo_leaks = {repo: sorted(splits) for repo, splits in repo_splits.items() if len(splits) > 1}
    shared_registry_ok = False
    registry_path = root / "component_registry.sqlite"
    registry_components = 0
    registry_optimal_audit = 0
    registry_optimal_test = 0
    if registry_path.is_file():
        try:
            conn = sqlite3.connect(
                f"file:{registry_path}?mode=ro&immutable=1", uri=True
            )
            try:
                rows = conn.execute(
                    "SELECT component, split, has_optimal FROM components"
                ).fetchall()
                registry_components = len(rows)
                known = {str(row[0]): str(row[1]) for row in rows}
                shared_registry_ok = True
                for item in all_lean:
                    for token in item.get("identity") or []:
                        if str(token).startswith("component:"):
                            component = str(token).split(":", 1)[1]
                            if component in known and known[component] != item.get("split"):
                                shared_registry_ok = False
                for _component, split, has_optimal in rows:
                    if int(has_optimal):
                        if split == "audit":
                            registry_optimal_audit += 1
                        elif split == "test":
                            registry_optimal_test += 1
            finally:
                conn.close()
        except sqlite3.Error:
            shared_registry_ok = False
    return {
        "ok": not interpolated and not repo_leaks and shared_registry_ok,
        "intersections": interpolated,
        "repo_leaks": repo_leaks,
        "shared_registry_ok": shared_registry_ok,
        "registry_components": registry_components,
        "registry_optimal_audit": registry_optimal_audit,
        "registry_optimal_test": registry_optimal_test,
        "quarantined": len(interpolated) + len(repo_leaks) + (0 if shared_registry_ok else 1),
    }


def check_v23_gates(
    actionable_stats: Mapping[str, Mapping[str, Any]],
    *,
    violations: int | Sequence[Any] = 0,
    disk_bytes: int,
    logical_dedup_bytes: Mapping[str, int],
    verify_zero_leakage: bool,
    quarantined: int,
    f_labeled_negative: int,
    blob_packs_ok: bool,
    strata_ok: bool,
) -> dict[str, Any]:
    """Verifie les seuils bloquants v2.3 (cibles appariées + Pareto)."""
    failures: list[str] = []
    by_split: dict[str, dict[str, Any]] = {}
    total_violations = 0
    for split in SPLITS:
        info = actionable_stats.get(split) or {}
        total = int(info.get("total", 0) or 0)
        measured = int(info.get("measured", 0) or 0)
        split_violations = int(info.get("violations", 0) or 0)
        total_violations += split_violations
        coverage = (measured / total) if total else 0.0
        by_split[split] = {
            "total": total,
            "measured": measured,
            "coverage": round(coverage, 6),
            "violations": split_violations,
        }
        if total <= 0 or coverage < float(V23_TARGET35_COVERAGE_MIN):
            failures.append(
                f"perf_v2/{split}: targets[3:5] coverage {measured}/{total}={coverage:.4f} "
                f"< {V23_TARGET35_COVERAGE_MIN}"
            )
        if split_violations > 0:
            failures.append(
                f"perf_v2/{split}: {split_violations} actionable rows violate Pareto thresholds"
            )
    if not isinstance(violations, (str, bytes)):
        if isinstance(violations, Sequence):
            total_violations += len(violations)
        else:
            total_violations += int(violations)
    elif int(violations):
        total_violations += 1
    if total_violations > 0:
        failures.append(
            f"perf_v2: {total_violations} measured actionable rows violate "
            "(g_cpu >= ln(2) or g_ram >= -ln(0.70)) and min(g_cpu, g_ram) >= 0"
        )
    support: dict[str, dict[str, int]] = {}
    for split, minimum in sorted(V23_ACTIONABLE_MIN.items()):
        value = int((actionable_stats.get(split) or {}).get("total", 0) or 0)
        support[split] = {"actionable": value, "min": int(minimum)}
        if value < int(minimum):
            failures.append(f"perf_v2/{split}: actionable={value} < {int(minimum)}")
    disk_limit_ok = int(disk_bytes) <= int(V23_MAX_DISK_BYTES)
    if not disk_limit_ok:
        failures.append(
            f"data: disk_bytes={int(disk_bytes)} > {int(V23_MAX_DISK_BYTES)}"
        )
    logical_required = int(LOGICAL_TARGET_BYTES_PER_DATASET)
    logical_map_ok = True
    for dataset in DATASETS:
        logical = int(logical_dedup_bytes.get(dataset, 0) or 0)
        if dataset not in logical_dedup_bytes or logical < max(
            logical_required, int(V23_MIN_LOGICAL_BYTES)
        ):
            logical_map_ok = False
            failures.append(
                f"{dataset}: logical_dedup_bytes={logical} < "
                f"{max(logical_required, int(V23_MIN_LOGICAL_BYTES))}"
            )
    global_checks = {
        "verify_zero_leakage": bool(verify_zero_leakage),
        "quarantined_zero": int(quarantined) == 0,
        "f_labeled_negative_zero": int(f_labeled_negative) == 0,
        "blob_packs_ok": bool(blob_packs_ok),
        "strata_ok": bool(strata_ok),
    }
    for name, passed in global_checks.items():
        if not passed:
            failures.append(f"data: {name}=false")
    return {
        "ok": not failures,
        "failures": failures,
        "by_split": by_split,
        "support": support,
        "violations": total_violations,
        "disk_bytes": int(disk_bytes),
        "disk_limit_bytes": int(V23_MAX_DISK_BYTES),
        "disk_limit_ok": disk_limit_ok,
        "logical_dedup_bytes": {
            dataset: int(logical_dedup_bytes.get(dataset, 0) or 0) for dataset in DATASETS
        },
        "logical_bytes_ok": logical_map_ok,
        **global_checks,
    }


def verify_manifest(
    output_dir: str | Path,
    *,
    production: bool = False,
    raise_on_production_gate: bool = False,
) -> dict[str, Any]:
    """Verifie un repertoire de donnees v2 (Parquet/blobs/manifestes/index)."""
    root = Path(output_dir)
    manifest_path = root / "manifest.json"
    report: dict[str, Any] = {
        "ok": False,
        "manifest_exists": manifest_path.is_file(),
        "manifest_sha_ok": False,
        "manifest_version": None,
        "production": production,
        "production_ready": False,
        "zero_leakage_ok": False,
        "verify_zero_leakage": False,
        "quarantined": 0,
        "f_labeled_negative": 0,
        "f_examples": 0,
        "b_non_applicable_excluded": True,
        "logical_dedup_bytes": {},
        "disk_bytes": 0,
        "total_disk_bytes": 0,
        "datasets": {},
        "production_audit_gate": {
            "ok": False,
            "audit_already_optimal": 0,
            "test_optimal": 0,
            "distinct_audit_sources": 0,
            "distinct_test_sources": 0,
            "required": AUDIT_OPTIMAL_REQUIRED,
            "required_logical_bytes": LOGICAL_TARGET_BYTES_PER_DATASET,
        },
    }
    if not manifest_path.is_file():
        return report
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        report["error"] = "manifeste racine illisible"
        return report
    if not isinstance(manifest, dict):
        report["error"] = "manifeste racine non objet"
        return report
    report["manifest_version"] = manifest.get("manifest_version")
    computed = _manifest_digest(manifest)
    report["manifest_sha_ok"] = computed == manifest.get("manifest_sha256")
    dataset_entries = manifest.get("datasets")
    if not isinstance(dataset_entries, Mapping):
        dataset_entries = {}
    total_examples = 0
    total_raw = 0
    all_lean: list[dict[str, Any]] = []
    all_zero_leak = True
    total_quarantined = 0
    total_f_neg = 0
    total_f = 0
    all_dataset_ok = True
    logical_map: dict[str, int] = {}
    for dataset in DATASETS:
        entry = dataset_entries.get(dataset) if isinstance(dataset_entries, Mapping) else None
        expected_sha = str(entry.get("manifest_sha256")) if isinstance(entry, Mapping) else None
        dataset_report, _rows, lean, _hashes = _verify_dataset(
            root, dataset, expected_manifest_sha=expected_sha
        )
        report["datasets"][dataset] = dataset_report
        total_examples += int(dataset_report["total_examples"])
        total_raw += int(dataset_report["total_raw_bytes"])
        all_zero_leak = all_zero_leak and bool(dataset_report["ok"])
        total_quarantined += int(dataset_report["quarantined"])
        total_f_neg += int(dataset_report["f_labeled_negative"])
        total_f += int(dataset_report.get("f_examples", 0))
        all_dataset_ok = all_dataset_ok and bool(dataset_report["ok"])
        logical_map[dataset] = int(dataset_report["logical_dedup_bytes"])
        all_lean.extend(lean)
    cross = _check_cross_dataset_leakage(root, all_lean)
    total_quarantined += int(cross["quarantined"])
    blob_packs_ok, blob_pack_info = _verify_blob_packs(root, manifest)
    report["blob_packs_ok"] = blob_packs_ok
    report["blob_packs"] = blob_pack_info
    for dataset_report in report["datasets"].values():
        dataset_report["blobs_sha_ok"] = bool(
            blob_packs_ok and dataset_report.get("blobs_sha_ok", False)
        )
        dataset_report["ok"] = _dataset_report_ok(dataset_report)
    all_dataset_ok = all(
        bool(dataset_report.get("ok")) for dataset_report in report["datasets"].values()
    )
    # Le manifeste racine et les rapports de verification ecrits a la racine
    # ne sont pas des donnees : ils sont exclus du comptage disque.
    actual_disk = _actual_disk_bytes(
        root, exclude={root / name for name in DISK_EXCLUDED_ROOT_FILES}
    )
    disk_limit = int(manifest.get("max_disk_bytes") or MAX_DISK_BYTES_TOTAL)
    report["total_examples"] = total_examples
    report["total_raw_bytes"] = total_raw
    report["disk_bytes"] = actual_disk
    report["total_disk_bytes"] = actual_disk
    logical_total_all = sum(logical_map.values())
    report["disk_to_logical_ratio"] = (
        round(actual_disk / logical_total_all, 6) if logical_total_all > 0 else None
    )
    report["logical_dedup_bytes"] = logical_map
    report["logical_dedup_bytes_manifest"] = (
        dict(manifest.get("logical_dedup_bytes") or {})
        if isinstance(manifest.get("logical_dedup_bytes"), Mapping)
        else {}
    )
    report["logical_dedup_bytes_ok"] = all(
        logical_map.get(dataset, 0) >= LOGICAL_TARGET_BYTES_PER_DATASET for dataset in DATASETS
    )
    report["disk_limit_bytes"] = disk_limit
    report["disk_limit_ok"] = actual_disk <= disk_limit
    report["zero_leakage_ok"] = bool(all_zero_leak and cross["ok"] and report["manifest_sha_ok"])
    report["verify_zero_leakage"] = report["zero_leakage_ok"]
    report["leakage"] = {
        "ok": cross["ok"],
        "intersections": cross["intersections"],
        "repo_leaks": cross["repo_leaks"],
        "shared_registry_ok": cross["shared_registry_ok"],
        "registry_components": cross["registry_components"],
    }
    report["quarantined"] = total_quarantined
    report["f_labeled_negative"] = total_f_neg
    report["f_examples"] = total_f
    report["b_non_applicable_excluded"] = all(
        bool(ds.get("b_non_applicable_excluded", True)) for ds in report["datasets"].values()
    )
    perf_report = report["datasets"].get(DATASET_PERF, {})
    audit_repos = int(perf_report.get("audit_already_optimal_distinct_sources", 0))
    test_repos = int(perf_report.get("test_optimal_distinct_sources", 0))
    audit_count = int(perf_report.get("audit_already_optimal", 0))
    test_count = int(perf_report.get("test_optimal", 0))
    repos_gate_ok = (
        audit_repos >= AUDIT_OPTIMAL_REQUIRED
        and test_repos >= AUDIT_OPTIMAL_REQUIRED
        and audit_count >= AUDIT_OPTIMAL_REQUIRED
        and test_count >= AUDIT_OPTIMAL_REQUIRED
    )
    logical_gate_ok = bool(report["logical_dedup_bytes_ok"])
    gate = {
        "ok": bool(repos_gate_ok and logical_gate_ok and report["disk_limit_ok"]),
        "audit_already_optimal": audit_count,
        "test_optimal": test_count,
        "distinct_sources": audit_repos,
        "distinct_audit_sources": audit_repos,
        "distinct_test_sources": test_repos,
        "required": AUDIT_OPTIMAL_REQUIRED,
        "logical_dedup_bytes": logical_map,
        "logical_bytes_ok": logical_gate_ok,
        "required_logical_bytes": LOGICAL_TARGET_BYTES_PER_DATASET,
        "disk_limit_ok": report["disk_limit_ok"],
        "dataset": DATASET_PERF,
        "split": "validation",
        "validation_subsplit": "audit",
        "splits_required": ["audit", "test"],
    }
    report["production_audit_gate"] = gate
    data_version = manifest.get("data_version")
    strata_failures = [
        failure
        for dataset_report in report["datasets"].values()
        for failure in dataset_report.get("strata_failures", [])
    ]
    strata_required = data_version in {DATA_VERSION_V21, DATA_VERSION_V22, DATA_VERSION_V23}
    report["data_version"] = data_version
    report["strata"] = {
        dataset: dataset_report.get("strata", {})
        for dataset, dataset_report in report["datasets"].items()
    }
    report["strata_failures"] = strata_failures
    report["strata_required"] = strata_required
    report["strata_ok"] = not strata_failures
    strata_gate_ok = report["strata_ok"] or not strata_required
    v23_required = data_version == DATA_VERSION_V23
    if v23_required:
        v23_gates = check_v23_gates(
            perf_report.get("v23_actionable") or {},
            violations=0,
            disk_bytes=actual_disk,
            logical_dedup_bytes=logical_map,
            verify_zero_leakage=bool(report["verify_zero_leakage"]),
            quarantined=total_quarantined,
            f_labeled_negative=total_f_neg,
            blob_packs_ok=bool(blob_packs_ok),
            strata_ok=bool(report["strata_ok"]),
        )
        v23_gates["required"] = True
        v23_gates["violation_examples"] = list(
            perf_report.get("v23_violation_examples") or []
        )
    else:
        v23_gates = {"required": False, "ok": True, "failures": []}
    report["v23_gates"] = v23_gates
    v23_gate_ok = bool(v23_gates.get("ok", True))
    report["production_ready"] = bool(
        gate["ok"]
        and all_dataset_ok
        and report["manifest_sha_ok"]
        and strata_gate_ok
        and v23_gate_ok
    )
    report["totals_match"] = bool(
        int(manifest.get("total_examples", -1)) == total_examples
        and int(manifest.get("total_raw_bytes", -1)) == total_raw
        and int(manifest.get("disk_bytes", -1)) == actual_disk
    )
    report["ok"] = bool(
        report["manifest_sha_ok"]
        and all_dataset_ok
        and report["totals_match"]
        and report["zero_leakage_ok"]
        and total_quarantined == 0
        and total_f_neg == 0
        and report["b_non_applicable_excluded"]
        and blob_packs_ok
        and strata_gate_ok
        and v23_gate_ok
    )
    if production:
        report["ok"] = bool(report["ok"] and gate["ok"])
        if not gate["ok"] and raise_on_production_gate:
            raise ProductionAuditGateError(gate)
    return report


__all__ = ["check_v23_gates", "verify_manifest"]
