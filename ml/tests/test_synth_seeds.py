"""Tests de la banque paramétrique synthétique multi-domaines V2."""

from __future__ import annotations

import ast
import json
import textwrap
import time
import tracemalloc
from collections import Counter
from collections.abc import Iterator
from functools import lru_cache
from typing import Any

import pytest

from sci_data_v2_seeds import (
    DOMAIN_MODULES,
    DOMAINS,
    DUP_FAMILIES,
    PERF_FAMILIES,
    get_domain_module,
    iter_dup_records,
    iter_perf_records,
    make_inputs,
)

EXPECTED_DOMAINS = {
    "finance",
    "bioinformatics",
    "chemistry",
    "parsing",
    "sql_etl",
    "nlp",
    "graphs",
    "networking",
    "crypto_encoding",
    "geometry",
    "scheduling",
    "caching",
    "timeseries",
    "signal_image",
    "ecommerce",
    "logistics",
    "gamedev",
    "auth_rbac",
    "observability",
    "database",
    "compression",
    "linalg",
    "statistics",
    "text_diff",
    "search_trie",
    "workflow_dag",
    "iot_streams",
    "billing_ledger",
    "ranking_recsys",
    "config_validation",
}
SEVEN_CLASSES = {
    "O(1)",
    "O(log n)",
    "O(n)",
    "O(n log n)",
    "O(n^2)",
    "O(n^3)",
    "O(2^n)",
}
ALLOWED_IMPORTS = {"bisect", "collections"}
BANNED_CALLS = {
    "open",
    "exec",
    "eval",
    "compile",
    "__import__",
    "socket",
    "subprocess",
    "system",
    "popen",
    "remove",
    "unlink",
    "write_text",
}


@lru_cache(maxsize=4096)
def _load_solve(source: str) -> Any:
    namespace: dict[str, Any] = {}
    exec(compile(source, "<synth-seed>", "exec"), namespace)
    return namespace["solve"]


def _decoded_span(code: str, span: list[int]) -> str:
    payload = code.encode("utf-8")
    start, end = span
    assert isinstance(start, int)
    assert isinstance(end, int)
    assert 0 <= start < end <= len(payload)
    return payload[start:end].decode("utf-8")


def _assert_span_ast_valid(code: str, span: list[int]) -> str:
    text = _decoded_span(code, span)
    assert text.strip()
    ast.parse(textwrap.dedent(text))
    return text


def _assert_function_ast(source: str) -> ast.FunctionDef:
    tree = ast.parse(source)
    functions = [
        node for node in tree.body if isinstance(node, ast.FunctionDef) and node.name == "solve"
    ]
    assert len(functions) == 1
    return functions[0]


def _assert_clean_source(source: str) -> None:
    tree = ast.parse(source)
    for node in tree.body:
        assert isinstance(
            node,
            (ast.Expr, ast.Import, ast.ImportFrom, ast.FunctionDef, ast.ClassDef),
        )
        if isinstance(node, ast.Expr):
            assert isinstance(node.value, ast.Constant)
            assert isinstance(node.value.value, str)
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for alias in node.names:
                assert alias.name.split(".")[0] in ALLOWED_IMPORTS
        elif isinstance(node, ast.ImportFrom):
            module = (node.module or "").split(".")[0]
            assert module in ALLOWED_IMPORTS
        elif isinstance(node, ast.Call) and isinstance(node.func, ast.Name):
            assert node.func.id not in BANNED_CALLS
        elif isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute):
            assert node.func.attr not in BANNED_CALLS


def _cpu_per_call(fn: Any, data: dict[str, Any], repeats: int = 5) -> float:
    out = fn(data)
    assert out is not None or out is None
    start = time.perf_counter()
    fn(data)
    base = time.perf_counter() - start
    loops = max(1, min(40, int(0.0004 / max(base, 1e-9))))
    best = float("inf")
    for _ in range(repeats):
        start = time.perf_counter()
        for _ in range(loops):
            fn(data)
        elapsed = (time.perf_counter() - start) / loops
        best = min(best, elapsed)
    return best


def _peak_bytes(fn: Any, data: dict[str, Any]) -> int:
    tracemalloc.start()
    fn(data)
    _, peak = tracemalloc.get_traced_memory()
    tracemalloc.stop()
    return peak


def test_domains_inputs_and_family_metadata() -> None:
    assert isinstance(DOMAINS, list)
    assert len(DOMAINS) >= 30
    assert len(set(DOMAINS)) == len(DOMAINS)
    assert set(DOMAINS) == EXPECTED_DOMAINS
    assert set(DOMAIN_MODULES) == set(DOMAINS)

    for domain in DOMAINS:
        assert len(DUP_FAMILIES[domain]) >= 4
        assert len(set(DUP_FAMILIES[domain])) == len(DUP_FAMILIES[domain])
        assert len(PERF_FAMILIES[domain]) >= 4
        assert len(set(PERF_FAMILIES[domain])) == len(PERF_FAMILIES[domain])
        module = get_domain_module(domain)
        fields = module.FIELDS
        assert set(fields) >= {
            "values",
            "weights",
            "labels",
            "queries",
            "threshold",
            "width",
            "top_k",
            "term",
            "rate",
            "scale",
            "ranked",
            "modulus",
        }
        solvers = module.REFERENCE_SOLVERS
        assert set(solvers) == set(DUP_FAMILIES[domain])
        for size in (64, 128, 256, 512, 1024):
            first = make_inputs(domain, size, 17)
            second = make_inputs(domain, size, 17)
            assert first == second
            assert isinstance(first, dict)
            assert first
            json.dumps(first)
            n = max(64, size)
            values = first[fields["values"]]
            assert len(values) == n
            assert len(first[fields["weights"]]) == n
            assert len(first[fields["labels"]]) == n
            assert all(isinstance(v, int) for v in values)
            assert all(isinstance(v, str) for v in first[fields["labels"]])
            assert first[fields["ranked"]] == sorted(values)
            assert len(first[fields["queries"]]) >= 8
            assert first[fields["width"]] >= 1
            assert first[fields["scale"]] >= 2
            assert first[fields["modulus"]] >= 2
        sample = make_inputs(domain, 64, 5)
        for solver in solvers.values():
            result = solver(sample)
            json.dumps(result)


def test_dup_positive_equivalence_hard_negatives_and_spans() -> None:
    records = list(iter_dup_records(seed=17, count_per_domain=20))
    assert records
    family_ids = [record["family_id"] for record in records]
    template_ids = [record["template_id"] for record in records]
    assert len(family_ids) == len(set(family_ids))
    assert len(template_ids) == len(set(template_ids))
    kinds = Counter(record["record_kind"] for record in records)
    assert kinds["positive_pair"] > 0
    assert kinds["hard_negative"] > 0
    assert kinds["boilerplate_negative"] > 0
    assert {record["domain"] for record in records} == set(DOMAINS)

    negative_kinds: set[str] = set()
    boilerplate_kinds: set[str] = set()
    variant_kinds: set[str] = set()
    fragment_kinds: set[str] = set()

    for record in records:
        assert record["dataset"] == "dup_v2"
        assert record["domain"] in DOMAINS
        assert record["template"] in DUP_FAMILIES[record["domain"]]
        assert record["base_template_id"] == record["template"]
        assert record["left_name"] == "solve"
        assert record["right_name"] == "solve"
        _assert_function_ast(record["left_source"])
        _assert_function_ast(record["right_source"])
        _assert_clean_source(record["left_source"])
        _assert_clean_source(record["right_source"])
        assert record["left_source"].encode("utf-8").decode("utf-8")
        assert record["right_source"].encode("utf-8").decode("utf-8")
        assert isinstance(record["make_inputs"], dict)
        assert record["make_inputs"]["domain"] == record["domain"]
        json.dumps(record["inputs"])
        json.dumps(record["metadata"])

        for fragment in record["fragments"]:
            left_span = fragment["left_span"]
            right_span = fragment["right_span"]
            assert fragment["start_byte"] == left_span[0]
            assert fragment["end_byte"] == left_span[1]
            assert fragment["left_start_byte"] == left_span[0]
            assert fragment["left_end_byte"] == left_span[1]
            assert fragment["right_start_byte"] == right_span[0]
            assert fragment["right_end_byte"] == right_span[1]
            _assert_span_ast_valid(record["left_source"], left_span)
            _assert_span_ast_valid(record["right_source"], right_span)
            assert len(fragment["left_spans"]) >= 2
            assert len(fragment["right_spans"]) >= 2
            for other_span in fragment["left_spans"]:
                _assert_span_ast_valid(record["left_source"], other_span)
            for other_span in fragment["right_spans"]:
                _assert_span_ast_valid(record["right_source"], other_span)

        left_fn = _load_solve(record["left_source"])
        right_fn = _load_solve(record["right_source"])
        if record["record_kind"] == "positive_pair":
            assert record["polarity"] == "positive"
            assert record["fragments"]
            assert record["left_span"] == record["fragments"][0]["left_span"]
            assert record["right_span"] == record["fragments"][0]["right_span"]
            assert len(record["inputs"]) >= 2
            for sample in record["inputs"]:
                assert left_fn(sample) == right_fn(sample)
            variant_kinds.add(record["metadata"]["variant_kind"])
            fragment_kinds.add(record["metadata"]["fragment_kind"])
            assert 30 <= record["metadata"]["left_lines"] <= 120
            assert 30 <= record["metadata"]["right_lines"] <= 120
        elif record["record_kind"] == "hard_negative":
            assert record["polarity"] == "hard_negative"
            witness = record["witness_input"]
            assert isinstance(witness, dict)
            assert left_fn(witness) != right_fn(witness)
            assert record["metadata"]["negative_kind"]
            negative_kinds.add(record["metadata"]["negative_kind"])
        else:
            assert record["record_kind"] == "boilerplate_negative"
            assert record["polarity"] == "boilerplate_negative"
            witness = record["witness_input"]
            assert left_fn(witness) != right_fn(witness)
            assert "super().__init__" in record["left_source"]
            assert record["metadata"]["negative_kind"].startswith("boilerplate_")
            boilerplate_kinds.add(record["metadata"]["negative_kind"])

    assert variant_kinds == {
        "type1_renamed",
        "type2_expression_rewrite",
        "type3_inserted_logging",
        "type4_algorithm_alternative",
    }
    assert fragment_kinds == {
        "type1_contiguous_renamed",
        "type2_contiguous_reordered",
        "type3_near_contiguous_inserted_logging",
        "type4_near_contiguous_algebraic_rewrite",
    }
    assert {"off_by_one", "operator_inverted", "wrong_acc_init", "alias_bug", "truncation"} <= (
        negative_kinds
    )
    assert len(boilerplate_kinds) >= 3


def test_perf_classes_hotspot_spans_equivalence_and_purity() -> None:
    records = list(iter_perf_records(seed=11, count_per_domain=8))
    assert records
    assert len({record["family_id"] for record in records}) == len(records)
    assert len({record["template_id"] for record in records}) == len(records)
    classes: set[str] = set()
    hotspot_kinds: set[str] = set()
    seen_domains: set[str] = set()
    patterns: set[str] = set()
    pair_count = 0
    optimal_count = 0

    for record in records:
        assert record["dataset"] == "perf_v2"
        assert record["domain"] in DOMAINS
        seen_domains.add(record["domain"])
        patterns.add(record["pattern"])
        assert record["already_optimal"] == (record["record_kind"] == "perf_already_optimal")
        assert record["reference_source"] == record["left_source"]
        assert record["candidate_source"] == record["right_source"]
        assert record["left_name"] == "solve"
        assert record["right_name"] == "solve"
        classes.update(record["asymptotic_classes"].values())
        assert record["asymptotic_classes"]["suboptimal"] in SEVEN_CLASSES
        assert record["asymptotic_classes"]["optimal"] in SEVEN_CLASSES
        assert record["cpu_or_ram"] in {"cpu", "ram"}
        assert record["sizes"] == [64, 128, 256, 512, 1024]
        assert record["hotspot_spans"]
        _assert_function_ast(record["reference_source"])
        _assert_function_ast(record["candidate_source"])
        _assert_clean_source(record["reference_source"])
        _assert_clean_source(record["candidate_source"])

        if record["already_optimal"]:
            optimal_count += 1
            assert record["reference_source"] == record["candidate_source"]
            assert record["metadata"]["hotspot_side"] == "optimal"
        else:
            pair_count += 1
            assert record["metadata"]["hotspot_side"] == "suboptimal"
            assert record["reference_source"] != record["candidate_source"]

        for hotspot in record["hotspot_spans"]:
            if hotspot["side"] == "suboptimal":
                source = record["reference_source"]
            else:
                source = record["candidate_source"]
            span = hotspot["span"]
            assert hotspot["start_byte"] == span[0]
            assert hotspot["end_byte"] == span[1]
            assert hotspot["left_span"] == span
            text = _assert_span_ast_valid(source, span)
            tree = ast.parse(textwrap.dedent(text))
            assert any(
                isinstance(
                    node,
                    (ast.For, ast.While, ast.ListComp, ast.Assign, ast.Return, ast.FunctionDef),
                )
                for node in tree.body
            )
            hotspot_kinds.add(hotspot["kind"])

        reference_fn = _load_solve(record["reference_source"])
        candidate_fn = _load_solve(record["candidate_source"])
        specs_by_size = {spec["size"]: spec for spec in record["input_specs"]}
        assert set(specs_by_size) == set(record["sizes"])
        for size in (64, 128):
            spec = specs_by_size[size]
            sample = make_inputs(record["domain"], spec["size"], spec["seed"])
            assert reference_fn(sample) == candidate_fn(sample)

    assert seen_domains == set(DOMAINS)
    assert classes >= SEVEN_CLASSES
    assert pair_count > 0
    assert optimal_count > 0
    assert "O(2^n)" in classes
    assert "O(n^3)" in classes
    assert "O(1)" in classes
    assert "O(log n)" in classes
    assert {"materialization_sum_generator", "membership_in_list", "nested_loop_o_n2"} <= (
        hotspot_kinds
    )
    assert len(patterns) >= 12


def test_perf_measured_cpu_and_ram_gains_on_representative_sample() -> None:
    records = list(iter_perf_records(seed=42, count_per_domain=4))
    pairs_by_pattern: dict[str, dict[str, Any]] = {}
    for record in records:
        if not record["already_optimal"]:
            pairs_by_pattern.setdefault(record["pattern"], record)
    assert len(pairs_by_pattern) >= 10

    for pattern, record in sorted(pairs_by_pattern.items()):
        spec = record["input_specs"][-1]
        assert spec["size"] == 1024
        sample = make_inputs(record["domain"], spec["size"], spec["seed"])
        reference_fn = _load_solve(record["reference_source"])
        candidate_fn = _load_solve(record["candidate_source"])
        assert reference_fn(sample) == candidate_fn(sample)

        if record["cpu_or_ram"] == "ram":
            reference_peak = _peak_bytes(reference_fn, sample)
            candidate_peak = _peak_bytes(candidate_fn, sample)
            reduction = 1.0 - (candidate_peak / max(1, reference_peak))
            assert reduction >= 0.30, (
                f"{pattern}: réduction pic RAM insuffisante {reduction:.3f} "
                f"({reference_peak} -> {candidate_peak})"
            )
        else:
            reference_time = _cpu_per_call(reference_fn, sample, repeats=4)
            candidate_time = _cpu_per_call(candidate_fn, sample, repeats=4)
            ratio = reference_time / max(candidate_time, 1e-12)
            assert ratio >= 2.0, (
                f"{pattern}: gain CPU insuffisant x{ratio:.2f} "
                f"({reference_time:.6f}s -> {candidate_time:.6f}s)"
            )


def test_all_utf8_fragment_and_hotspot_spans_are_valid() -> None:
    checked_fragments = 0
    for record in iter_dup_records(seed=3, count_per_domain=10):
        for fragment in record["fragments"]:
            for key in ("left_span", "right_span"):
                span = fragment[key]
                source = record["left_source"] if key == "left_span" else record["right_source"]
                _assert_span_ast_valid(source, span)
                checked_fragments += 1
    assert checked_fragments > 0

    checked_hotspots = 0
    for record in iter_perf_records(seed=3, count_per_domain=10):
        assert record["hotspot_span"] == record["hotspot_spans"][0]
        for hotspot in record["hotspot_spans"]:
            source = (
                record["reference_source"]
                if hotspot["side"] in {"suboptimal", "reference"}
                else record["candidate_source"]
            )
            text = _assert_span_ast_valid(source, hotspot["span"])
            code_bytes = source.encode("utf-8")
            raw = code_bytes[hotspot["start_byte"] : hotspot["end_byte"]]
            assert raw.decode("utf-8") == text
            checked_hotspots += 1
    assert checked_hotspots > 0

    # Les offsets doivent être des offsets d'octets UTF-8, pas des indices de caractères.
    found_non_ascii_prefix = False
    for record in iter_dup_records(seed=9, count_per_domain=4):
        if not record["fragments"]:
            continue
        source = record["left_source"]
        start, end = record["fragments"][0]["left_span"]
        before = source.encode("utf-8")[:start].decode("utf-8")
        if len(before.encode("utf-8")) != len(before):
            found_non_ascii_prefix = True
            text = source.encode("utf-8")[start:end].decode("utf-8")
            assert text
            ast.parse(textwrap.dedent(text))
            break
    assert found_non_ascii_prefix


def test_determinism_uniqueness_and_compositional_variation() -> None:
    dup_a = list(iter_dup_records(seed=123, count_per_domain=6))
    dup_b = list(iter_dup_records(seed=123, count_per_domain=6))
    assert dup_a == dup_b
    perf_a = list(iter_perf_records(seed=123, count_per_domain=4))
    perf_b = list(iter_perf_records(seed=123, count_per_domain=4))
    assert perf_a == perf_b

    dup_other_seed = list(iter_dup_records(seed=124, count_per_domain=6))
    assert {r["family_id"] for r in dup_a}.isdisjoint({r["family_id"] for r in dup_other_seed})
    assert {r["template_id"] for r in dup_a}.isdisjoint({r["template_id"] for r in dup_other_seed})
    assert {r["left_source"] for r in dup_a}.isdisjoint({r["left_source"] for r in dup_other_seed})

    dup_wide = list(iter_dup_records(seed=999, count_per_domain=40))
    perf_wide = list(iter_perf_records(seed=999, count_per_domain=20))
    assert len(dup_wide) == len(DOMAINS) * 40
    assert len(perf_wide) == len(DOMAINS) * 20
    assert len({r["family_id"] for r in dup_wide}) == len(dup_wide)
    assert len({r["template_id"] for r in dup_wide}) == len(dup_wide)
    assert len({r["family_id"] for r in perf_wide}) == len(perf_wide)
    assert len({r["template_id"] for r in perf_wide}) == len(perf_wide)

    positive_sources = [r["left_source"] for r in dup_wide if r["record_kind"] == "positive_pair"]
    assert len(set(positive_sources)) == len(positive_sources)
    perf_sources = [r["reference_source"] for r in perf_wide]
    assert len(set(perf_sources)) == len(perf_sources)
    assert len(set(r["family_id"] for r in dup_wide)) >= 1000

    is_iterator = iter_dup_records(seed=1, count_per_domain=0)
    assert isinstance(is_iterator, Iterator)
    assert list(is_iterator) == []
    with pytest.raises(ValueError):
        list(iter_dup_records(seed=1, count_per_domain=-1))
