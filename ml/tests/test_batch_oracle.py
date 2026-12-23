from __future__ import annotations

import json
from pathlib import Path

import pytest

from sci_data.batch_oracle import (
    BatchOracle,
    CostPairRequest,
    SemanticPairRequest,
    side_cache_key,
    verify_batch_parity,
)
from sci_data.sandbox import docker_available

requires_docker = pytest.mark.skipif(
    not docker_available(),
    reason="Docker rootless est requis pour les tests d'integration batch oracle",
)


def _oracle(tmp_path: Path) -> BatchOracle:
    return BatchOracle(
        tmp_root=tmp_path / "oracle-tmp",
        cache_path=tmp_path / "cache.sqlite3",
    )


def test_side_cache_key_is_deterministic_and_sensitive_to_contract() -> None:
    vectors = [[1, "a"], [0, ""]]
    common = {
        "kind": "semantic",
        "source": "def f(x: int) -> int:\n    return x + 1\n",
        "function_name": "f",
        "vectors": vectors,
        "contract": "semantic_v1",
        "seed": 42,
        "image_digest": "sha256:abc",
        "limits": {"as_bytes": 1, "cpu_s": 5},
    }
    first = side_cache_key(**common)
    second = side_cache_key(**common)
    assert first == second
    assert len(first) == 64
    changed = dict(common, seed=43)
    assert side_cache_key(**changed) != first
    changed_source = dict(common, source=common["source"] + "# change\n")
    assert side_cache_key(**changed_source) != first
    changed_vectors = dict(common, vectors=[[1, "a"], [2, "b"]])
    assert side_cache_key(**changed_vectors) != first


@requires_docker
def test_batch_isolation_between_cases_env_global_and_file(tmp_path: Path) -> None:
    oracle = _oracle(tmp_path)
    side_a = (
        "def probe(x: int) -> int:\n"
        "    import os\n"
        "    os.environ['POC_BATCH_LEAK'] = '1'\n"
        "    try:\n"
        "        with open('/work/leak.txt', 'w', encoding='utf-8') as handle:\n"
        "            handle.write('leak')\n"
        "    except OSError:\n"
        "        pass\n"
        "    return 1\n"
    )
    side_b = (
        "def probe(x: int) -> int:\n"
        "    import os\n"
        "    leaked_env = os.environ.get('POC_BATCH_LEAK') is not None\n"
        "    leaked_file = os.path.exists('/work/leak.txt')\n"
        "    leaked_global = bool(globals().get('_POC_BATCH_LEAK'))\n"
        "    return int(leaked_env or leaked_file or leaked_global)\n"
    )
    sides = [
        {
            "id": "a",
            "source": side_a,
            "function_name": "probe",
            "vectors": [[1]],
        },
        {
            "id": "b",
            "source": side_b,
            "function_name": "probe",
            "vectors": [[1]],
        },
    ]
    results = oracle.run_semantic_sides(
        sides, workers=1, batch_size=24, use_cache=False
    )
    try:
        assert results["a"]["status"] == "ok"
        assert results["b"]["status"] == "ok"
        # Les deux cotes ont ete executes dans le MEME conteneur (meme lot).
        assert results["a"]["container_name"] == results["b"]["container_name"]
        assert results["a"]["results"][0]["status"] == "return"
        assert results["a"]["results"][0]["value"] == ["int", 1]
        assert results["b"]["results"][0]["status"] == "return"
        assert results["b"]["results"][0]["value"] == ["int", 0]
        assert oracle.stats.containers_launched == 1
    finally:
        oracle.close()


@requires_docker
def test_rlimit_timeout_and_memory_are_classified_f_not_negative(
    tmp_path: Path,
) -> None:
    oracle = _oracle(tmp_path)
    try:
        infinite = (
            "def spin(x: int) -> int:\n"
            "    while True:\n"
            "        x += 1\n"
            "    return x\n"
        )
        normal = "def spin(x: int) -> int:\n    return x + 1\n"
        timeout = oracle.evaluate_semantic_pairs(
            [
                SemanticPairRequest(
                    pair_id="timeout",
                    left_source=infinite,
                    right_source=normal,
                    timeout_s=0.5,
                    call_timeout_s=0.25,
                )
            ],
            workers=1,
            replay_divergences=False,
        )[0]
        assert timeout["raw_label"] == "F"
        assert timeout["label"] == "F"
        assert timeout["label"] not in {"D", "E"}

        memory_hog = (
            "def alloc(x: int) -> int:\n"
            "    data = bytearray(300 * 1024 * 1024)\n"
            "    return len(data) + x\n"
        )
        memory = oracle.evaluate_semantic_pairs(
            [
                SemanticPairRequest(
                    pair_id="memory",
                    left_source=memory_hog,
                    right_source=normal,
                    timeout_s=5.0,
                    call_timeout_s=1.0,
                )
            ],
            workers=1,
            replay_divergences=False,
            use_cache=False,
        )[0]
        assert memory["raw_label"] == "F"
        assert memory["label"] == "F"
        assert "memoire" in memory["reason"].lower() or "timeout" in memory["reason"].lower()
    finally:
        oracle.close()


@requires_docker
def test_cache_sha256_hits_and_never_caches_timeout_or_errors(tmp_path: Path) -> None:
    oracle = _oracle(tmp_path)
    try:
        left = "def f(x: int) -> int:\n    if x > 0:\n        return x * 2\n    return 0\n"
        right = "def f(y: int) -> int:\n    if y > 0:\n        return y * 2\n    return 0\n"
        request = SemanticPairRequest(pair_id="cached", left_source=left, right_source=right)
        first = oracle.evaluate_semantic_pairs([request], workers=1)[0]
        assert first["raw_label"] == "A"
        stats_after_first = oracle.stats.to_dict()
        assert stats_after_first["containers_launched"] == 1
        assert stats_after_first["cache_writes"] >= 2
        second = oracle.evaluate_semantic_pairs([request], workers=1)[0]
        assert second["raw_label"] == first["raw_label"]
        assert second["label"] == first["label"]
        stats_after_second = oracle.stats.to_dict()
        assert stats_after_second["containers_launched"] == 1
        assert stats_after_second["cache_hits"] >= 2

        timeout_request = SemanticPairRequest(
            pair_id="timeout-cache",
            left_source="def g(x: int) -> int:\n    while True:\n        x += 1\n",
            right_source="def g(x: int) -> int:\n    return x\n",
            timeout_s=0.4,
            call_timeout_s=0.2,
        )
        timeout_first = oracle.evaluate_semantic_pairs(
            [timeout_request], workers=1, use_cache=True
        )[0]
        assert timeout_first["raw_label"] == "F"
        containers_before = oracle.stats.containers_launched
        skipped_before = oracle.stats.cache_skipped_errors
        timeout_second = oracle.evaluate_semantic_pairs(
            [timeout_request], workers=1, use_cache=True
        )[0]
        assert timeout_second["raw_label"] == "F"
        assert oracle.stats.containers_launched == containers_before + 1
        assert oracle.stats.cache_skipped_errors > skipped_before
    finally:
        oracle.close()


@requires_docker
def test_real_docker_parity_mini_batch_against_oracle_py(tmp_path: Path) -> None:
    positive_left = (
        "def normalize(x: int) -> int:\n"
        "    total = x + 1\n"
        "    if total > 5:\n"
        "        total = total * 2\n"
        "    return total\n"
    )
    positive_right = (
        "def normalize(value: int) -> int:\n"
        "    acc = value + 1\n"
        "    if acc > 5:\n"
        "        acc = acc * 2\n"
        "    return acc\n"
    )
    negative_left = (
        "def sign(x: int) -> int:\n"
        "    if x > 0:\n"
        "        return 1\n"
        "    return 0\n"
    )
    negative_right = (
        "def sign(x: int) -> int:\n"
        "    if x >= 0:\n"
        "        return 1\n"
        "    return 0\n"
    )
    reference = (
        "def compute(n: int) -> int:\n"
        "    total = 0\n"
        "    for value in range(n):\n"
        "        total += (value % 7) * 3\n"
        "    return total\n"
    )
    candidate = (
        "def compute(n: int) -> int:\n"
        "    acc = 0\n"
        "    for item in range(n):\n"
        "        acc += (item % 7) * 3\n"
        "    return acc\n"
    )
    cases = [
        {
            "case_id": "sem-pos",
            "axis": "semantic",
            "left_source": positive_left,
            "right_source": positive_right,
            "left_name": "normalize",
            "right_name": "normalize",
        },
        {
            "case_id": "sem-neg",
            "axis": "semantic",
            "left_source": negative_left,
            "right_source": negative_right,
            "left_name": "sign",
            "right_name": "sign",
        },
        {
            "case_id": "cost-pos",
            "axis": "cost",
            "reference_source": reference,
            "candidate_source": candidate,
            "reference_name": "compute",
            "candidate_name": "compute",
            "sizes": [64, 256, 1024],
        },
    ]
    batch = _oracle(tmp_path)
    try:
        parity = verify_batch_parity(
            cases,
            batch_oracle=batch,
            workers=2,
            replay_divergences=False,
        )
    finally:
        batch.close()
    stored = json.loads(json.dumps(parity))
    assert stored["total_cases"] == 3
    assert stored["raw_label_agreement"] == 1.0
    assert all(case["raw_label_agree"] for case in stored["cases"])
    for case in stored["cases"]:
        if case["axis"] == "cost":
            assert case["deterministic_fields_agree"] is True
    # Les ecarts de timing CPU eventuels sont documentes dans timing et ne
    # contredisent jamais les labels bruts ni les classes de complexite.
    for discrepancy in stored["disagreements"]:
        assert discrepancy["raw_label_agree"] is True
        if discrepancy["axis"] == "cost":
            assert discrepancy["deterministic_fields_agree"] is True
            assert discrepancy["timing_ok"] is False
    assert stored["timing"]["peak_bytes_max_abs"] <= 256
    assert stored["single_oracle_stats"]["containers"] == 6
    assert stored["batch_oracle_stats"]["containers_launched"] < 6


@requires_docker
def test_batch_cost_pair_reports_cost_truth_and_string_concat_shape(
    tmp_path: Path,
) -> None:
    oracle = _oracle(tmp_path)
    try:
        reference = (
            "def render(n: int) -> int:\n"
            "    parts = [str(i) for i in range(n)]\n"
            "    return len(''.join(parts))\n"
        )
        candidate = (
            "def render(n: int) -> int:\n"
            "    out = ''\n"
            "    for i in range(n):\n"
            "        out += str(i)\n"
            "    return len(out)\n"
        )
        result = oracle.evaluate_cost_pairs(
            [
                CostPairRequest(
                    pair_id="concat",
                    reference_source=reference,
                    candidate_source=candidate,
                    reference_name="render",
                    candidate_name="render",
                    sizes=(64, 256, 1024),
                )
            ],
            workers=1,
        )[0]
        assert result["raw_label"] == "A"
        assert result["label"] == "A"
        truth = result["cost_truth"]
        assert truth is not None
        assert truth["complexity_class"] in {
            "O(1)",
            "O(log n)",
            "O(n)",
            "O(n log n)",
            "O(n^2)",
            "O(n^k)",
            "O(exp)",
        }
        assert truth["optimality"] in {"already_optimal", "improvable"}
    finally:
        oracle.close()
