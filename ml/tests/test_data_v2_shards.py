from __future__ import annotations

import json
import shutil
from pathlib import Path
from typing import Any

import pyarrow.parquet as pq
import pytest

import sci_data_v2.components as components_mod
import sci_data_v2.shard_writer as writer_mod
import sci_data_v2.verify_v2 as verify_mod
from sci_data_v2.cli import build_parser, main
from sci_data_v2.schema import (
    DATASET_DUP,
    DATASET_PERF,
    LOGICAL_TARGET_BYTES_PER_DATASET,
    MAX_PARQUET_SHARD_BYTES,
    SPLITS,
    validate_dup_row,
    validate_perf_sample,
)
from sci_data_v2.shard_writer import (
    AUDIT_ALREADY_OPTIMAL_REQUIRED,
    ProductionAuditGateError,
    ShardWriterError,
    build_shards,
    production_audit_gate,
)
from sci_data_v2.verify_v2 import verify_manifest


def _dup_example(index: int) -> dict[str, Any]:
    negative = index % 3 == 0
    name = f"dup_case_{index:05d}"
    return {
        "example_id": f"dup:test:{index:05d}",
        "dataset": DATASET_DUP,
        "axis": "dup",
        "source": "synthetic",
        "provenance": "test:dup",
        "source_id": f"src-dup-{index}",
        "canonical_repo": f"synthetic/domain-{index % 7}/family-{index}",
        "problem_family": f"family-dup-{index}",
        "transform_origin": f"origin-dup-{index}",
        "template": f"template-dup-{index}",
        "code_hash": f"code-dup-{index}",
        "ir_hash": f"ir-dup-{index}",
        "near_dup_group": f"group-dup-{index}",
        "left_source": f"def {name}(xs: list[int]) -> int:\n    return sum(xs) + {index}\n",
        "right_source": (f"def {name}(xs: list[int]) -> int:\n    return {index} + sum(xs)\n"),
        "left_name": name,
        "right_name": name,
        "left_function_id": f"lfid-{index}",
        "right_function_id": f"rfid-{index}",
        "polarity": "negative" if negative else "positive",
        "label": "D" if negative else "B",
        "clone_type": "Type-2",
        "stratum": f"synthetic:test-{index % 3}",
        "domain": "test_domain",
    }


def _perf_example(index: int, *, already_optimal: bool | None = None) -> dict[str, Any]:
    if already_optimal is None:
        already_optimal = index % 2 == 0
    name = f"perf_case_{index:05d}"
    return {
        "example_id": f"perf:test:{index:05d}",
        "dataset": DATASET_PERF,
        "axis": "perf",
        "source": "synthetic",
        "provenance": "test:perf",
        "source_id": f"src-perf-{index}",
        "canonical_repo": f"synthetic/domain-{index % 7}/perf-{index}",
        "problem_family": f"family-perf-{index}",
        "transform_origin": f"origin-perf-{index}",
        "template": f"template-perf-{index}",
        "template_family": "test_perf_family",
        "code_hash": f"code-perf-{index}",
        "ir_hash": f"ir-perf-{index}",
        "near_dup_group": f"group-perf-{index}",
        "reference_source": f"def {name}(n: int) -> int:\n    return n + {index}\n",
        "candidate_source": f"def {name}(n: int) -> int:\n    return {index} + n\n",
        "reference_name": name,
        "candidate_name": name,
        "reference_function_id": f"rfid-perf-{index}",
        "candidate_function_id": f"cfid-perf-{index}",
        "sizes": [16, 32, 64],
        "polarity": "positive",
        "label": "A",
        "target": "already_optimal" if already_optimal else "optimized",
        "already_optimal": already_optimal,
        "opaque_dominant": False,
        "optimality": "already_optimal" if already_optimal else "improvable",
        "stratum": f"synthetic:test-{index % 3}",
        "domain": "test_domain",
        "metadata": {"expected_metric": "time"},
    }


def _make_dataset() -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    dup = [_dup_example(index) for index in range(40)]
    perf = [_perf_example(index) for index in range(40)]
    return dup, perf


def test_build_shards_parquet_blobs_six_splits_manifest_and_verify(tmp_path: Path) -> None:
    dup, perf = _make_dataset()
    duplicate_id = dict(dup[0])
    duplicate_content = dict(dup[1])
    duplicate_content["example_id"] = "dup:test:duplicate-content"
    duplicate_content["template"] = "template-dup-duplicate"
    dup_with_dups = [*dup, duplicate_id, duplicate_content]
    out = tmp_path / "data"
    manifest = build_shards(
        dup_examples=dup_with_dups,
        perf_examples=perf,
        output_dir=out,
        seed=42,
        shard_target_bytes=2048,
    )
    report = verify_manifest(out)
    assert report["ok"] is True
    assert report["manifest_sha_ok"] is True
    assert report["zero_leakage_ok"] is True
    assert report["verify_zero_leakage"] is True
    assert report["quarantined"] == 0
    assert report["f_labeled_negative"] == 0
    assert report["f_examples"] == 0
    assert report["totals_match"] is True
    assert report["total_examples"] == 80
    assert report["total_raw_bytes"] > 0
    assert report["disk_bytes"] > 0
    assert report["disk_bytes"] >= int(report["datasets"][DATASET_DUP]["total_shard_disk_bytes"])
    assert manifest["production_audit_gate"]["required"] == AUDIT_ALREADY_OPTIMAL_REQUIRED
    assert manifest["production_ready"] is False
    assert report["production_ready"] is False
    dup_report = report["datasets"][DATASET_DUP]
    perf_report = report["datasets"][DATASET_PERF]
    assert dup_report["ok"] is True
    assert perf_report["ok"] is True
    assert dup_report["dedup_ok"] is True
    assert dup_report["invalid_examples"] == 0
    assert dup_report["labels_ok"] is True
    assert dup_report["total_examples"] == 40
    assert perf_report["total_examples"] == 40
    assert set(dup_report["splits"]) == set(SPLITS)
    assert set(perf_report["splits"]) == set(SPLITS)
    assert sum(counter.get("B", 0) for counter in dup_report["labels_by_split"].values()) > 0
    # Fichiers Parquet Zstd, blobs SHA-256, manifestes et index SQLite.
    parquet_files = sorted(out.rglob("*.parquet"))
    assert parquet_files
    assert all(path.stat().st_size > 0 for path in parquet_files)
    for path in parquet_files:
        assert path.stat().st_size <= MAX_PARQUET_SHARD_BYTES
        table = pq.read_table(path)
        assert "payload" in table.column_names
        meta = pq.read_metadata(path)
        for col_index in range(meta.num_columns):
            assert meta.row_group(0).column(col_index).compression == "ZSTD"
    pack_files = sorted((out / "blobs" / "packs").glob("*.zst"))
    assert pack_files
    assert not (out / "blobs" / "sha256").exists()
    assert report["blob_packs_ok"] is True
    assert report["blob_packs"]["packs"] >= 1
    assert report["blob_packs"]["verified_packs"] == report["blob_packs"]["packs"]
    assert report["blob_packs"]["blobs"] > 0
    assert manifest["blob_pack_count"] == len(pack_files)
    for pack in pack_files:
        assert pack.stat().st_size > 0
    index_conn = __import__("sqlite3").connect(out / "index.sqlite")
    try:
        assert index_conn.execute("SELECT COUNT(*) FROM blob_packs").fetchone()[0] == len(
            pack_files
        )
        assert index_conn.execute("SELECT COUNT(*) FROM blobs").fetchone()[0] > 0
        assert (
            index_conn.execute("SELECT COUNT(*) FROM dataset_blobs").fetchone()[0]
            >= index_conn.execute("SELECT COUNT(*) FROM blobs").fetchone()[0]
        )
    finally:
        index_conn.close()
    assert (out / "manifest.json").is_file()
    assert (out / DATASET_DUP / "manifest.json").is_file()
    assert (out / DATASET_PERF / "manifest.json").is_file()
    assert (out / "index.sqlite").is_file()
    assert (out / "component_registry.sqlite").is_file()
    assert manifest["logical_dedup_bytes"][DATASET_DUP] > 0
    assert manifest["logical_dedup_bytes"][DATASET_PERF] > 0
    assert report["disk_bytes"] == manifest["disk_bytes"]
    dup_manifest = json.loads((out / DATASET_DUP / "manifest.json").read_text(encoding="utf-8"))
    assert dup_manifest["dedup"]["dropped_duplicate_id"] == 1
    assert dup_manifest["dedup"]["dropped_duplicate_content"] == 1
    assert dup_manifest["dedup"]["kept_examples"] == 40
    assert dup_manifest["schema"] == "dup_v2/1"
    assert dup_manifest["shard_format"] == "parquet-zstd"
    # Verification CLI renvoie 0.
    assert main(["verify", "--output-dir", str(out), "--report", str(tmp_path / "r.json")]) == 0
    assert json.loads((tmp_path / "r.json").read_text(encoding="utf-8"))["ok"] is True


def test_verify_detects_tampered_shard_and_manifest(tmp_path: Path) -> None:
    dup, perf = _make_dataset()
    out = tmp_path / "data"
    build_shards(
        dup_examples=dup[:20],
        perf_examples=perf[:20],
        output_dir=out,
        seed=3,
    )
    assert verify_manifest(out)["ok"] is True
    tampered = tmp_path / "tampered"
    shutil.copytree(out, tampered)
    first_shard = sorted(tampered.rglob("*.parquet"))[0]
    with first_shard.open("ab") as handle:
        handle.write(b"corruption")
    bad = verify_manifest(tampered)
    assert bad["ok"] is False
    assert bad["manifest_sha_ok"] is True
    assert any(not ds["shards_sha_ok"] for ds in bad["datasets"].values())
    # Pack de blobs altere -> sha/content mismatch.
    blob_tampered = tmp_path / "blob_tampered"
    shutil.copytree(out, blob_tampered)
    first_pack = sorted((blob_tampered / "blobs" / "packs").glob("*.zst"))[0]
    first_pack.write_bytes(b"tampered")
    blob_report = verify_manifest(blob_tampered)
    assert blob_report["ok"] is False
    assert blob_report["blob_packs_ok"] is False
    assert any(not ds["blobs_sha_ok"] for ds in blob_report["datasets"].values())
    # Manifeste racine modifie sans recalcul SHA -> refus.
    manifest_path = out / "manifest.json"
    payload = json.loads(manifest_path.read_text(encoding="utf-8"))
    payload["total_examples"] = 999999
    manifest_path.write_text(json.dumps(payload), encoding="utf-8")
    bad_manifest = verify_manifest(out)
    assert bad_manifest["manifest_sha_ok"] is False
    assert bad_manifest["ok"] is False
    # CLI verify retourne non nul sur donnees alterees.
    assert main(["verify", "--output-dir", str(out)]) != 0


def test_writer_rejects_f_negative_and_production_gate(tmp_path: Path) -> None:
    dup, perf = _make_dataset()
    bad_negative = dict(dup[0])
    bad_negative["polarity"] = "negative"
    bad_negative["label"] = "F"
    with pytest.raises(ShardWriterError):
        build_shards(
            dup_examples=[bad_negative],
            perf_examples=perf[:5],
            output_dir=tmp_path / "bad",
        )
    # Les lignes SOTA strictes rejettent B + applicable=false (cf. schema).
    out_small = tmp_path / "small"
    with pytest.raises(ProductionAuditGateError):
        build_shards(
            dup_examples=dup[:10],
            perf_examples=perf[:10],
            output_dir=out_small,
            require_production_audit=True,
        )
    assert not (out_small / "manifest.json").exists()


def test_validation_audit_production_gate_requires_audit_and_test_support(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    # Le gate complet exige >=250 depots distincts en audit ET test + 10 Go
    # logiques. On verifie ici le support des deux partitions et le plancher
    # logique avec des seuils reduits.
    monkeypatch.setattr(writer_mod, "AUDIT_OPTIMAL_REQUIRED", 2)
    monkeypatch.setattr(writer_mod, "LOGICAL_TARGET_BYTES_PER_DATASET", 1)
    monkeypatch.setattr(writer_mod, "OPTIMAL_CANDIDATE_REPOS_TARGET", 2)
    monkeypatch.setattr(components_mod, "OPTIMAL_CANDIDATE_REPOS_TARGET", 2)
    monkeypatch.setattr(verify_mod, "AUDIT_OPTIMAL_REQUIRED", 2)
    monkeypatch.setattr(verify_mod, "LOGICAL_TARGET_BYTES_PER_DATASET", 1)
    perf_examples = []
    for index in range(8):
        record = _perf_example(index, already_optimal=True)
        record["example_id"] = f"perf:prod:{index:06d}"
        record["canonical_repo"] = f"synthetic/prod/repo-{index:06d}"
        record["template"] = f"template-prod-{index:06d}"
        record["problem_family"] = f"family-prod-{index:06d}"
        record["source_id"] = f"src-prod-{index:06d}"
        record["near_dup_group"] = f"group-prod-{index:06d}"
        record["reference_source"] = f"def f_{index}(n: int) -> int:\n    return n + {index}\n"
        record["candidate_source"] = f"def f_{index}(n: int) -> int:\n    return {index} + n\n"
        perf_examples.append(record)
    out = tmp_path / "prod"
    manifest = build_shards(
        dup_examples=[_dup_example(1)],
        perf_examples=perf_examples,
        output_dir=out,
        seed=42,
        require_production_audit=True,
    )
    gate = manifest["production_audit_gate"]
    assert gate["ok"] is True
    assert gate["audit_already_optimal"] >= 2
    assert gate["test_optimal"] >= 2
    assert gate["distinct_audit_sources"] >= 2
    assert gate["distinct_test_sources"] >= 2
    assert manifest["production_ready"] is True
    report = verify_manifest(out, production=True)
    assert report["ok"] is True
    assert report["production_ready"] is True
    assert report["zero_leakage_ok"] is True
    assert report["quarantined"] == 0
    assert report["f_labeled_negative"] == 0
    assert report["production_audit_gate"]["ok"] is True
    assert report["datasets"][DATASET_PERF]["audit_already_optimal"] >= 2
    assert report["datasets"][DATASET_PERF]["test_optimal"] >= 2
    # Verifie que les seuils par defaut restent bien 250 / 10 Go.
    import sci_data_v2.schema as real_schema

    assert real_schema.AUDIT_OPTIMAL_REQUIRED == 250
    assert real_schema.LOGICAL_TARGET_BYTES_PER_DATASET == 10_000_000_000
    # Index SQLite directement.
    import sqlite3

    conn = sqlite3.connect(out / "index.sqlite")
    try:
        gate_index = production_audit_gate(conn)
    finally:
        conn.close()
    assert gate_index["ok"] is True
    assert gate_index["audit_already_optimal"] == gate["audit_already_optimal"]


def test_closed_schema_validation_rules() -> None:
    from sci_data_v2.schema import (
        build_resolution_views,
        make_measure,
        sha256_text,
    )

    left = "def f(x: int) -> int:\n    return x + 1\n"
    right = "def f(y: int) -> int:\n    return y + 1\n"
    side = {
        "repo": "a/b",
        "revision": "r1",
        "path": "m.py",
        "spdx": "MIT",
        "blob": sha256_text(left),
        "ir": sha256_text(left),
        "fn_id": "fn-1",
        "function": {"start_byte": 0, "end_byte": len(left.encode())},
        "region": {"start_byte": 0, "end_byte": len(left.encode())},
        "segments": [{"start_byte": 0, "end_byte": len(left.encode())}],
        "ordinals": [0, 0],
        "scope": "module",
    }
    row = {
        "schema": "dup_v2/1",
        "id": sha256_text("id"),
        "component": sha256_text("component"),
        "family": sha256_text("family"),
        "chain": sha256_text("chain"),
        "split": "train",
        "task": "function",
        "query_id": None,
        "left": side,
        "right": side,
        "relation": "inter_fn",
        "clone_type": 2,
        "label": "F",
        "applicable": True,
        "duplicate": None,
        "factorable": None,
        "relevant": None,
        "boilerplate": False,
        "hard_negative": False,
        "oracle": sha256_text("oracle"),
        "gold_pairs": [],
        "bindings": None,
        "reason_codes": ["test"],
        "negative_source": None,
        "sampling_probability": 1.0,
        "views": build_resolution_views(left, right),
    }
    assert validate_dup_row(row) == []
    # Schema ferme: cle inconnue refusee.
    assert validate_dup_row({**row, "extra": 1})
    # F marque negatif ou avec booleen non null interdit.
    assert validate_dup_row({**row, "hard_negative": True})
    assert validate_dup_row({**row, "duplicate": True})
    # B non applicable exclu.
    assert validate_dup_row({**row, "label": "B", "applicable": False})
    # Ordre de vues impose R3,R2,R1,R0.
    bad_views = [dict(view) for view in row["views"]]
    bad_views[1], bad_views[2] = bad_views[2], bad_views[1]
    assert validate_dup_row(
        {
            **row,
            "label": "B",
            "duplicate": True,
            "factorable": True,
            "relevant": True,
            "views": bad_views,
        }
    )
    # Echantillon perf ferme.
    measure = make_measure(
        cpu_ns=[10, 20],
        wall_ns=[10, 20],
        peak_extra_bytes=[5, 5],
        protocol=sha256_text("proto"),
    )
    sample = {
        "schema": "perf_v2/1",
        "id": sha256_text("sid"),
        "component": sha256_text("comp"),
        "repo": "a/b",
        "revision": "r1",
        "path": "m.py",
        "spdx": "MIT",
        "blob": sha256_text(left),
        "fn_id": "fn-1",
        "region": {"start_byte": 0, "end_byte": len(left.encode())},
        "ir": sha256_text(left),
        "split": "audit",
        "scenario": sha256_text("scenario"),
        "environment": sha256_text("env"),
        "n": 16,
        "m": None,
        "k": None,
        "graph": sha256_text("graph"),
        "site_rows": sha256_text("sites"),
        "context": sha256_text("ctx"),
        "static_report": sha256_text("static"),
        "baseline": measure,
        "alternatives": [],
        "reference": None,
        "opaque": [False, False],
        "classes": [None, None],
        "targets": [None, None, None, None, None],
        "optimal": True,
        "actionable": False,
        "uncertain": False,
        "hotspot_ids": [],
        "oracle": sha256_text("oracle"),
        "views": [sha256_text(str(i)) for i in range(4)],
    }
    assert validate_perf_sample(sample) == []
    assert validate_perf_sample({**sample, "unknown_field": 1})
    assert validate_perf_sample({**sample, "opaque": [True, False], "optimal": None})
    assert validate_perf_sample({**sample, "uncertain": True, "optimal": True})
    assert LOGICAL_TARGET_BYTES_PER_DATASET == 10_000_000_000


def test_cli_parser_includes_harvest_and_catalog_command(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    parser = build_parser()
    subparsers_action = next(
        action for action in parser._actions if hasattr(action, "choices") and action.choices
    )
    assert {
        "catalog",
        "mine-oss",
        "generate-synth",
        "build-shards",
        "verify",
        "smoke-test",
        "harvest",
    } <= set(subparsers_action.choices)
    target = tmp_path / "catalog.json"
    rc = main(["catalog", "--limit", "12", "--output", str(target)])
    assert rc == 0
    output = json.loads(capsys.readouterr().out)
    assert output["selected_count"] == 12
    assert output["selected_stats"]["all_permissive"] is True
    assert target.is_file()
    assert json.loads(target.read_text(encoding="utf-8"))
