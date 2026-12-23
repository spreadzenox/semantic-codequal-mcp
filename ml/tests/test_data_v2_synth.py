from __future__ import annotations

import ast
import asyncio
import json
from collections import Counter
from pathlib import Path
from typing import Any

import pytest

from sci_data.oracle import ORACLE_IMAGE
from sci_data.sandbox import docker_available, image_available
from sci_data_v2.schema import (
    ALREADY_OPTIMAL_FAMILIES,
    DUP_VARIANT_FAMILIES,
    PERF_ANTIPATTERNS,
)
from sci_data_v2.synth_gen import (
    DOMAIN_MIN_COUNT,
    SYNTH_DOMAINS,
    FilterReport,
    PerfCandidate,
    StrictDockerFilter,
    annotate_hotspot,
    docker_isolation_contract,
    generate_perf_candidates,
    load_llm_batch_jsonl,
    prepare_llm_candidates,
    process_llm_batch,
    process_llm_batch_async,
    render_dup_family,
    render_perf_candidate,
)

requires_docker = pytest.mark.skipif(
    not (docker_available() and image_available(ORACLE_IMAGE)),
    reason="Docker et image oracle python:3.13-alpine requis",
)


def _all_function_names(source: str) -> list[str]:
    tree = ast.parse(source)
    return [
        node.name
        for node in ast.walk(tree)
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
    ]


def test_dup_generator_covers_variants_domains_and_is_deterministic() -> None:
    assert len(SYNTH_DOMAINS) >= DOMAIN_MIN_COUNT
    assert len(set(SYNTH_DOMAINS)) == len(SYNTH_DOMAINS)
    families = [render_dup_family(index, seed=0) for index in range(24)]
    flat = [candidate for family in families for candidate in family]
    assert flat
    variants = {candidate.record["template_family"] for candidate in flat}
    assert set(DUP_VARIANT_FAMILIES) <= variants
    example_ids = [candidate.record["example_id"] for candidate in flat]
    assert len(example_ids) == len(set(example_ids))
    domains = {candidate.record["domain"] for candidate in flat}
    assert len(domains) >= 15
    for candidate in flat:
        record = candidate.record
        assert record["dataset"] == "dup_v2"
        assert record["label"] == "PENDING"
        assert candidate.expected_polarity == record["polarity"]
        assert record["polarity"] in {"positive", "negative"}
        ast.parse(record["left_source"])
        ast.parse(record["right_source"])
        assert candidate.vectors
        assert all(isinstance(vector, list) for vector in candidate.vectors)
        assert _all_function_names(record["left_source"])
    resolution = [c for c in flat if c.record["template_family"] == "resolution_chain"]
    assert {c.record["metadata"]["resolution_right"] for c in resolution} >= {"R2", "R1", "R0"}
    # Determinisme strict.
    again = [render_dup_family(index, seed=0) for index in range(24)]
    assert [c.record["example_id"] for c in flat] == [
        c.record["example_id"] for family in again for c in family
    ]
    negative_kinds = {
        c.record["metadata"].get("negative_kind")
        for c in flat
        if c.record["polarity"] == "negative"
    }
    assert {
        "off_by_one",
        "operator_inverted",
        "side_effect_changed",
        "short_circuit_boundary",
        "boilerplate_oo",
        "one_line_expression",
    } <= negative_kinds


def test_perf_generator_covers_all_domains_antipatterns_optimal_and_opaque() -> None:
    candidates = generate_perf_candidates(100, seed=0)
    assert len(candidates) == 100
    records = [candidate.record for candidate in candidates]
    ids = [record["example_id"] for record in records]
    assert len(ids) == len(set(ids))
    domains = {record["domain"] for record in records}
    assert len(domains) >= DOMAIN_MIN_COUNT
    assert len(domains) == len(set(SYNTH_DOMAINS))
    templates = {record["template_family"] for record in records}
    assert set(PERF_ANTIPATTERNS) <= templates
    assert {f"already_optimal/{family}" for family in ALREADY_OPTIMAL_FAMILIES} <= templates
    assert "opaque_dominant/io_read" in templates
    targets = Counter(record["target"] for record in records)
    assert targets["optimized"] > 0
    assert targets["already_optimal"] > 0
    assert targets["opaque_abstain"] > 0
    for record in records:
        ast.parse(record["reference_source"])
        ast.parse(record["candidate_source"])
        if record["already_optimal"]:
            assert record["target"] == "already_optimal"
            assert record["polarity"] == "positive"
            assert record["opaque_dominant"] is False
        if record["opaque_dominant"]:
            assert record["target"] == "opaque_abstain"
            assert record["polarity"] == "abstain"
            assert record["metadata"]["expected_label"] == "UNKNOWN"
        assert record["sizes"]
        assert all(size > 0 for size in record["sizes"])
    # Nombre optimal et opaque conformes au cycle (~30% / ~10%).
    assert 20 <= targets["already_optimal"] <= 40
    assert 5 <= targets["opaque_abstain"] <= 15
    # Determinisme.
    assert [r["example_id"] for r in records] == [
        c.record["example_id"] for c in generate_perf_candidates(100, seed=0)
    ]
    single = render_perf_candidate(7, seed=0)
    assert single.record["example_id"] == records[7]["example_id"]


def test_hotspot_annotation_and_isolation_contract() -> None:
    candidates = generate_perf_candidates(30, seed=0)
    for candidate in candidates:
        record = candidate.record
        pattern = str(record.get("metadata", {}).get("hotspot_expected", ""))
        hotspot = annotate_hotspot(record["reference_source"], record["reference_name"], pattern)
        assert isinstance(hotspot["line"], int)
        assert hotspot["line"] >= 1
        assert hotspot["kind"] == pattern
        assert hotspot["line_text"]
    contract = docker_isolation_contract()
    assert contract["network_none"] is True
    assert contract["read_only"] is True
    assert contract["cap_drop_all"] is True
    assert contract["no_new_privileges"] is True
    assert contract["non_root_user"] is True
    assert contract["secrets_mounted"] is False
    assert contract["env_injected"] is False
    assert annotate_hotspot("def broken(:\n", None, "x")["line"] is None
    assert annotate_hotspot("x = 1\n", None, "x")["line"] is None


def test_llm_batch_hook_normalizes_and_uses_same_filter_interface(tmp_path: Path) -> None:
    batch_path = tmp_path / "llm_batch.jsonl"
    rows = [
        {
            "id": "dup-ok",
            "kind": "dup",
            "domain": "finance_trading",
            "left_source": "def f(x: int) -> int:\n    return x + 1\n",
            "right_source": "def f(x: int) -> int:\n    return 1 + x\n",
            "vectors": [[1], [2], [3]],
            "polarity": "positive",
        },
        {
            "id": "dup-bad-syntax",
            "kind": "dup",
            "left_source": "def broken(:\n",
            "right_source": "def f(x):\n    return x\n",
        },
        {
            "id": "perf-ok",
            "kind": "perf",
            "domain": "sql_etl",
            "reference_source": "def f(n: int) -> int:\n    return n\n",
            "candidate_source": "def f(n: int) -> int:\n    return n\n",
            "sizes": [16, 32, 64],
            "already_optimal": True,
        },
    ]
    batch_path.write_text("\n".join(json.dumps(row) for row in rows) + "\n", encoding="utf-8")
    loaded = load_llm_batch_jsonl(batch_path)
    assert len(loaded) == 3
    dup_candidates, perf_candidates = prepare_llm_candidates(loaded, seed=5)
    assert len(dup_candidates) == 1
    assert len(perf_candidates) == 1
    assert dup_candidates[0].record["source"] == "llm"
    assert perf_candidates[0].record["already_optimal"] is True
    assert perf_candidates[0].record["sizes"] == [16, 32, 64]

    class FakeEngine:
        def __init__(self) -> None:
            self.dup_seen: list[Any] = []
            self.perf_seen: list[Any] = []

        def filter_dup_candidates(self, candidates: Any, *, batch_size: int = 28) -> Any:
            self.dup_seen = list(candidates)
            accepted = []
            for candidate in candidates:
                record = dict(candidate.record)
                record["label"] = "B"
                accepted.append(record)
            return accepted, FilterReport(axis="dup_v2", accepted=len(accepted))

        def filter_perf_candidates(self, candidates: Any, *, batch_size: int = 24) -> Any:
            self.perf_seen = list(candidates)
            accepted = []
            for candidate in candidates:
                record = dict(candidate.record)
                record["label"] = "A"
                accepted.append(record)
            return accepted, FilterReport(axis="perf_v2", accepted=len(accepted))

    engine = FakeEngine()
    summary = process_llm_batch(batch_path, engine=engine)  # type: ignore[arg-type]
    assert summary["input_records"] == 3
    assert summary["dup_candidates"] == 1
    assert summary["perf_candidates"] == 1
    assert len(summary["dup_accepted"]) == 1
    assert len(summary["perf_accepted"]) == 1
    assert summary["dup_report"]["accepted"] == 1
    assert summary["perf_report"]["accepted"] == 1
    async_summary = asyncio.run(
        process_llm_batch_async(batch_path, engine=FakeEngine())  # type: ignore[arg-type]
    )
    assert async_summary["dup_candidates"] == 1


@requires_docker
def test_docker_real_filter_dup_and_perf_network_none(tmp_path: Path) -> None:
    engine = StrictDockerFilter(
        tmp_root=tmp_path / "oracle_tmp",
        cache_path=tmp_path / "oracle_cache.sqlite3",
        workers=2,
    )
    try:
        dup_candidates = []
        for index in (0, 1):
            family = render_dup_family(index, seed=0)
            dup_candidates.append(next(c for c in family if c.expected_polarity == "positive"))
        family_resolution = render_dup_family(5, seed=0)
        dup_candidates.append(
            next(
                c for c in family_resolution if c.record["metadata"].get("resolution_right") == "R0"
            )
        )
        for index in (6, 8):
            family = render_dup_family(index, seed=0)
            dup_candidates.append(next(c for c in family if c.expected_polarity == "negative"))
        accepted_dup, dup_report = engine.filter_dup_candidates(dup_candidates, batch_size=28)
        dup_info = dup_report.to_dict()
        assert dup_info["accepted"] == len(accepted_dup)
        assert dup_info["accepted"] >= 4
        assert dup_info["isolation"]["network_none"] is True
        assert dup_info["isolation"]["read_only"] is True
        assert dup_info["f_rejected_negatives"] == 0
        for record in accepted_dup:
            if record["polarity"] == "positive":
                assert record["label"] in {"A", "B", "C"}
                assert record["valid_inputs"] >= 3
            else:
                assert record["label"] in {"D", "E"}
                assert record["oracle_label_raw"] in {"D", "E"}
            assert record["validation"]["network"] == "none"
            assert record["validation"]["engine"] == "batch_oracle_docker"
            assert record["label"] != "F"

        perf_pool = generate_perf_candidates(20, seed=0)
        by_family = {c.record["template_family"]: c for c in perf_pool}

        def pick(family: str) -> PerfCandidate:
            candidate = by_family[family]
            return PerfCandidate(
                record=dict(candidate.record),
                sizes=candidate.sizes,
                expected_class=candidate.expected_class,
            )

        selected_perf: list[Any] = [
            pick("nested_loop_o_n2"),
            pick("materialization_sum_generator"),
            pick("already_optimal/optimal_constant_arith"),
            pick("opaque_dominant/io_read"),
        ]
        tampered = dict(by_family["membership_in_list"].record)
        tampered["example_id"] = "perf:test:tampered-divergent"
        tampered["candidate_source"] = tampered["candidate_source"].replace(
            "    return total\n", "    return total + 1\n"
        )
        selected_perf.append(tampered)
        accepted_perf, perf_report = engine.filter_perf_candidates(selected_perf, batch_size=24)
        perf_info = perf_report.to_dict()
        assert perf_info["accepted"] == len(accepted_perf)
        assert perf_info["rejected"] >= 1
        assert perf_info["f_rejected_negatives"] == 0
        assert perf_info["isolation"]["network_none"] is True
        accepted_templates = {record["template_family"]: record for record in accepted_perf}
        assert "nested_loop_o_n2" in accepted_templates
        nested = accepted_templates["nested_loop_o_n2"]
        assert nested["label"] == "A"
        assert nested["optimality"] == "improvable"
        assert nested["already_optimal"] is False
        assert nested["gain"]["time_speedup_largest"] >= 1.3
        assert nested["hotspot"]["line"] >= 1
        assert nested["validation"]["network"] == "none"
        assert "materialization_sum_generator" in accepted_templates
        materialized = accepted_templates["materialization_sum_generator"]
        assert (
            materialized["gain"]["time_speedup_largest"] >= 1.3
            or materialized["gain"]["memory_gain_largest"] >= 1.5
        )
        assert "already_optimal/optimal_constant_arith" in accepted_templates
        optimal = accepted_templates["already_optimal/optimal_constant_arith"]
        assert optimal["optimality"] == "already_optimal"
        assert optimal["already_optimal"] is True
        assert "opaque_dominant/io_read" in accepted_templates
        opaque = accepted_templates["opaque_dominant/io_read"]
        assert opaque["label"] == "UNKNOWN"
        assert opaque["polarity"] == "abstain"
        assert opaque["optimality"] == "abstain"
        assert opaque["target"] == "opaque_abstain"
        all_ids = {record["example_id"] for record in accepted_perf}
        assert "perf:test:tampered-divergent" not in all_ids
    finally:
        engine.close()


def test_generation_helpers_require_valid_args() -> None:
    with pytest.raises(ValueError):
        generate_perf_candidates(-1)
    with pytest.raises(FileNotFoundError):
        load_llm_batch_jsonl("/tmp/definitely_missing_sci_v2_batch.jsonl")
