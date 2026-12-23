"""Tests de la mise a niveau v2.2 (ops reelles, retrieval 40..60 candidats)."""

from __future__ import annotations

import math
from collections import Counter
from pathlib import Path

from sci_data_v2 import repair_v21 as repair
from sci_data_v2 import upgrade_v22 as up
from sci_data_v2.components import SharedComponentRegistry, row_identity_tokens
from sci_data_v2.ops_measure import (
    SEEDS_NEW_SCALE_RANGES,
    V21_SCALE_RANGES,
    build_perf_job,
    run_runner_local,
)
from sci_data_v2.schema import validate_dup_row
from sci_data_v2.sci_oracle import normalize_result

FAKE = "0" * 64


def _proof(relation: str, level: str, *, artifact: str = "p" * 64):
    return normalize_result(
        {
            "proof_level": level,
            "assumptions": [],
            "data": {
                "relation": relation,
                "proof_artifact": artifact if relation != "unknown" else None,
                "missing_coverage": [],
            },
            "counterexamples": [],
        }
    )


def test_v22_scale_ranges_are_deterministic_and_capped():
    cap_cases = {
        "naive_recurrence_vs_iterative": 16,
        "triple_nested_vs_residue_pairs": 24,
    }
    for pattern, cap in cap_cases.items():
        lo, hi = SEEDS_NEW_SCALE_RANGES[pattern]
        assert hi <= cap
    for template in ("floyd_closure", "triple_residue_count", "dp_cube", "triple_tensor"):
        assert V21_SCALE_RANGES[template][1] <= 24
    for template in ("bitmask_scan", "powerset_materialize", "bitstrings_materialize"):
        assert V21_SCALE_RANGES[template][1] <= 16
    row = {
        "id": "1" * 64,
        "repo": (
            "synthetic/seeds/observability/"
            "perf:observability:naive_recurrence_vs_iterative:pair:abc"
        ),
        "path": "perf.py",
        "split": "tune",
        "opaque": [False, False],
    }
    source = (
        'def solve(data):\n'
        "    n = max(0, int(data['latency_cut']))\n"
        "    def rec(k):\n"
        "        return 1 if k <= 1 else rec(k - 1) + rec(k - 2)\n"
        "    return rec(n)\n"
    )
    first = build_perf_job(row, source)
    second = build_perf_job(row, source)
    assert first is not None and second is not None
    assert first["n"] == second["n"] <= 16
    assert first["candidates"] == second["candidates"]
    assert first["candidates"][0]["data"]["latency_cut"] == first["n"]


def test_v22_has_no_synthetic_target_for_opaque_or_failure():
    opaque = {
        "id": "2" * 64,
        "repo": "synthetic/v21/perf/x/opaque_eval-abc",
        "path": "x/opaque_eval.py",
        "split": "tune",
        "opaque": [True, False],
        "targets": [None, None, None, None, None],
        "baseline": {"ops": None},
        "classes": [None, None],
    }
    result = up.apply_perf_measurements([opaque], {})
    assert opaque["targets"][0] is None and opaque["targets"][1] is None
    assert "opaque_kept" in result
    non_opaque = {
        "id": "3" * 64,
        "repo": "synthetic/v21/perf/x/const_formula-abc",
        "path": "x/const_formula.py",
        "split": "tune",
        "opaque": [False, False],
        "targets": [math.log1p(49), 1.0, None, None, None],
        "baseline": {"ops": 48},
        "classes": [0, 0],
    }
    up.apply_perf_measurements(
        [non_opaque], {"3" * 64: {"id": "3" * 64, "status": "timeout", "n": 256}}
    )
    assert non_opaque["targets"][:2] == [None, None]
    assert non_opaque["baseline"]["ops"] is None


def test_v22_runner_counts_real_instructions_and_peak(tmp_path: Path):
    source = (
        "def solve(data):\n"
        "    out = [x * x for x in data['xs']]\n"
        "    return sum(out)\n"
    )
    small = {
        "id": "small",
        "source": source,
        "entry": "solve",
        "category": "test",
        "n": 10,
        "timeout": 1.5,
        "candidates": [{"call": "data", "data": {"xs": list(range(10))}}],
    }
    large = {
        **small,
        "id": "large",
        "n": 40,
        "candidates": [{"call": "data", "data": {"xs": list(range(40))}}],
    }
    looping = {
        "id": "loop",
        "source": "def solve(data):\n    while True:\n        pass\n",
        "entry": "solve",
        "category": "test",
        "n": 1,
        "timeout": 0.25,
        "candidates": [{"call": "data", "data": {"xs": []}}],
    }
    results = run_runner_local([small, large, looping], tmp_root=tmp_path)
    assert results["small"]["status"] == "ok"
    assert results["large"]["status"] == "ok"
    assert results["small"]["ops"] > 0
    assert results["large"]["ops"] > results["small"]["ops"]
    assert results["large"]["peak"] >= results["small"]["peak"] >= 0
    assert results["loop"]["status"] == "timeout"


def test_v22_retrieval_enrichment_reaches_48_and_preserves_validity(tmp_path: Path):
    cands = repair._retrieval_candidates("tune", 0)
    sink = repair.BlobSink()
    existing: list[dict] = []
    for cand in cands:
        if cand["intent"] == "positive":
            proof = _proof("equal", "P4_DEMONSTRATED")
        elif cand["intent"] == "negative":
            proof = _proof("different", "P4_DEMONSTRATED")
        else:
            proof = None
        row = repair._dup_row_from_candidate(cand, proof, sink)
        assert row is not None
        row["component"] = FAKE
        existing.append(row)
    query_id = existing[0]["query_id"]
    doc = {
        "doc_id": "doc000000001",
        "text": "def helper_doc(xs):\n    return sum(xs) + 1\n",
        "kind": "oss",
        "origin": "example/repo",
        "domain": "oss",
        "component": "other-component",
    }
    new_rows, info = up.build_retrieval_enrichment(
        existing,
        dict(sink.blobs),
        {
            split: [doc]
            for split in ("train", "tune", "calib_temp", "calib_conformal", "audit", "test")
        },
    )
    assert info["summary"]["new_rows"] == 48 - len(existing)
    assert info["summary"]["pool_min"] == 48 and info["summary"]["pool_max"] == 48
    pool = existing + new_rows
    assert len(pool) == 48
    relevant_true = [r for r in pool if r["relevant"] is True]
    relevant_false = [r for r in pool if r["relevant"] is False]
    assert 1 <= len(relevant_true) <= 3 and len(relevant_false) == 48 - len(relevant_true)
    assert all(r["task"] == "retrieval" and r["query_id"] == query_id for r in new_rows)
    categories = Counter(r["reason_codes"][0].split("/")[1] for r in new_rows)
    assert {"hard_negative", "boilerplate", "corpus", "diverse"} <= set(categories)
    for row in new_rows:
        assert row["relevant"] is False and row["duplicate"] is False
        assert validate_dup_row(row) == []
        assert row["label"] in {"D", "E"}
        assert query_id not in row["right"]["path"] and query_id not in row["right"]["repo"]
        assert row["left"]["blob"] == existing[0]["left"]["blob"]
    assert len({r["id"] for r in pool}) == len(pool)
    # Les jetons nouveaux peuvent etre rattaches a la composante existante.
    registry = SharedComponentRegistry(tmp_path / "registry.sqlite")
    try:
        registry._conn.execute(
            "INSERT INTO components(component, split, has_optimal, first_dataset) "
            "VALUES (?, 'tune', 0, 'dup_v2')",
            (FAKE,),
        )
        registry._conn.commit()
        tokens = {t for row in new_rows for t in row_identity_tokens(row, "dup_v2")}
        existing_tokens = set(registry.snapshot()[1])
        inserted = registry.register_component_tokens(FAKE, tokens)
        assert inserted == len(tokens - existing_tokens)
        assert registry.split_for_component(FAKE) == "tune"
    finally:
        registry.close()


def test_v22_perf_job_for_all_four_categories_is_valid():
    v21 = {
        "id": "4" * 64,
        "repo": "synthetic/v21/perf/observability/linear_threshold_sum-abc",
        "path": "observability/linear_threshold_sum.py",
        "split": "tune",
        "opaque": [False, False],
    }
    source = (
        "def solve(data):\n"
        "    total = 0\n"
        "    for x in data['latency_ms']:\n"
        "        total += x\n"
        "    return total\n"
    )
    job = build_perf_job(v21, source)
    assert job is not None and job["entry"] == "solve"
    assert V21_SCALE_RANGES["linear_threshold_sum"][0] <= job["n"] <= V21_SCALE_RANGES[
        "linear_threshold_sum"
    ][1]
    old = {
        "id": "5" * 64,
        "repo": "synthetic/observability/synth-perf:observability:000001",
        "path": "synthetic_perf.py",
        "split": "tune",
        "opaque": [False, False],
    }
    old_source = (
        "def perf_observability_membership_in_list_00001(n: int) -> int:\n"
        "    return n\n"
    )
    old_job = build_perf_job(old, old_source)
    assert old_job is not None and old_job["candidates"][0]["args"] == [old_job["n"]]
    oss = {
        "id": "6" * 64,
        "repo": "pypi/example",
        "path": "example/module.py",
        "split": "tune",
        "opaque": [False, False],
    }
    oss_source = "def add_one(value: int) -> int:\n    return value + 1\n"
    oss_job = build_perf_job(oss, oss_source)
    assert oss_job is not None and oss_job["entry"] == "add_one"
    assert 8 <= oss_job["n"] <= 16
    assert len(oss_job["candidates"]) >= 1


def test_v22_validate_targets_rejects_degenerate_perf(tmp_path: Path):
    rows = []
    for split in ("train", "tune", "calib_temp", "calib_conformal", "audit", "test"):
        for index in range(5):
            rows.append(
                {
                    "id": f"{split}-{index}".ljust(64, "0"),
                    "split": split,
                    "opaque": [False, False],
                    "targets": [None, None, None, None, None],
                }
            )
    report = up.validate_v22_targets(rows)
    assert report["ok"] is False and report["failures"]
    assert report["ratio"] == 0.0
    assert all(
        any(word in failure for word in ("measured", "distinct", "pstdev", "ratio"))
        for failure in report["failures"]
    )
