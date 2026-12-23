from __future__ import annotations

import pytest

from sci_data.mutators import degrade_source
from sci_data.oracle import (
    DEFAULT_SIZES,
    ORACLE_IMAGE,
    SandboxOracle,
    ensure_oracle_image,
    evaluate_cost_pair,
    evaluate_semantic_pair,
    fit_complexity_class,
    generate_input_vectors,
    infer_parameters,
)
from sci_data.sandbox import docker_available

pytestmark = pytest.mark.skipif(
    not docker_available(),
    reason="Docker rootless est requis pour les tests d'integration sandbox",
)


def _oracle() -> SandboxOracle:
    return SandboxOracle(image=ORACLE_IMAGE, allow_pull=True)


def test_oracle_image_present_and_type_inference() -> None:
    status = ensure_oracle_image(ORACLE_IMAGE)
    assert status.available is True
    assert status.image == ORACLE_IMAGE
    assert status.digest is not None
    source = (
        "def combine(n: int, label: str) -> str:\n"
        "    return (label + '-') * n\n"
    )
    specs = infer_parameters(source, "combine")
    assert [(spec.name, spec.kind) for spec in specs] == [
        ("n", "int"),
        ("label", "str"),
    ]
    vectors = generate_input_vectors(source, "combine")
    assert len(vectors) >= 3
    assert all(len(vector) == 2 for vector in vectors)
    assert all(isinstance(vector[0], int) and isinstance(vector[1], str) for vector in vectors)
    assert len({repr(vector) for vector in vectors}) == len(vectors)


def test_sandboxed_positive_negative_effect_and_timeout_f() -> None:
    oracle = _oracle()
    positive_left = (
        "def f(x: int, y: int) -> int:\n"
        "    total = x + y\n"
        "    if total > 5:\n"
        "        return total * 2\n"
        "    return total\n"
    )
    positive_right = (
        "def f(x: int, y: int) -> int:\n"
        "    result = x + y\n"
        "    if result > 5:\n"
        "        return result * 2\n"
        "    return result\n"
    )
    positive = evaluate_semantic_pair(
        positive_left, positive_right, left_name="f", right_name="f", oracle=oracle
    )
    assert positive["label"] == "A"
    trace = positive["oracle_trace"]
    assert trace["image"] == ORACLE_IMAGE
    assert trace["sandbox"]["network"] == "none"
    assert trace["sandbox"]["read_only"] is True
    assert trace["sandbox"]["cap_drop"] == "ALL"
    assert trace["sandbox"]["user"] == "65532:65532"
    assert trace["left"]["container_name"] != trace["right"]["container_name"]
    assert trace["left"]["timed_out"] is False
    assert trace["right"]["timed_out"] is False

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
    negative = evaluate_semantic_pair(
        negative_left, negative_right, left_name="sign", right_name="sign", oracle=oracle
    )
    assert negative["label"] == "D"
    assert (
        negative["oracle_trace"]["left"]["container_name"]
        != negative["oracle_trace"]["right"]["container_name"]
    )

    effect_left = "def f(xs: list[int]) -> int:\n    xs.append(9)\n    return 1\n"
    effect_right = "def f(xs: list[int]) -> int:\n    return 1\n"
    effect = evaluate_semantic_pair(
        effect_left, effect_right, left_name="f", right_name="f", oracle=oracle
    )
    assert effect["label"] == "E"

    timeout_left = "def f(x: int) -> int:\n    while True:\n        x += 1\n    return x\n"
    timeout_right = "def f(x: int) -> int:\n    return x + 1\n"
    timeout = evaluate_semantic_pair(
        timeout_left,
        timeout_right,
        left_name="f",
        right_name="f",
        call_timeout_s=0.25,
        timeout_s=3.0,
        oracle=oracle,
    )
    assert timeout["label"] == "F"
    assert timeout["label"] not in {"D", "E"}
    assert "timeout" in timeout["reason"].lower()


def test_sandboxed_cost_multi_n_optimality_and_already_optimal() -> None:
    oracle = _oracle()
    reference = (
        "def lookup(n: int) -> int:\n"
        "    members = set(range(n))\n"
        "    total = 0\n"
        "    for value in range(n):\n"
        "        if value in members:\n"
        "            total += 1\n"
        "    return total\n"
    )
    candidate = (
        "def lookup(n: int) -> int:\n"
        "    members = list(range(n))\n"
        "    total = 0\n"
        "    for value in range(n):\n"
        "        if value in members:\n"
        "            total += 1\n"
        "    return total\n"
    )
    result = evaluate_cost_pair(
        reference,
        candidate,
        reference_name="lookup",
        candidate_name="lookup",
        sizes=DEFAULT_SIZES,
        oracle=oracle,
    )
    assert result["label"] == "A"
    truth = result["cost_truth"]
    assert truth is not None
    assert truth["sizes"] == [64, 256, 1024]
    assert truth["reference_complexity_class"] == "O(n)"
    assert truth["complexity_class"] == "O(n^2)"
    assert truth["optimality"] == "improvable"
    assert truth["already_optimal"] is False
    assert truth["optimality_gap"] > 0
    for side in ("reference", "candidate"):
        measurements = truth[side]["measurements"]
        assert set(measurements) == {"64", "256", "1024"}
        for item in measurements.values():
            assert item["cpu_s"] >= 0
            assert item["wall_s"] >= 0
            assert item["peak_bytes"] >= 0
            assert item["cumulative_bytes"] >= 0
    assert result["oracle_trace"]["reference"]["container_name"] != result["oracle_trace"][
        "candidate"
    ]["container_name"]

    already_left = "def const(n: int) -> int:\n    return n * 2 + 1\n"
    already_right = "def const(n: int) -> int:\n    value = n * 2\n    return value + 1\n"
    already = evaluate_cost_pair(
        already_left,
        already_right,
        reference_name="const",
        candidate_name="const",
        sizes=DEFAULT_SIZES,
        oracle=oracle,
    )
    already_truth = already["cost_truth"]
    assert already_truth is not None
    assert already_truth["complexity_class"] == "O(1)"
    assert already_truth["reference_complexity_class"] == "O(1)"
    assert already_truth["optimality"] == "already_optimal"
    assert already_truth["already_optimal"] is True
    assert already_truth["optimality_gap"] == 0.0


def test_degradation_equivalence_and_fit_edge_cases() -> None:
    oracle = _oracle()
    source = (
        "def score(values: list[int], bonus: int = 1) -> int:\n"
        "    total = len(values) + bonus\n"
        "    if total > 2:\n"
        "        total = sum(sorted(values)[:2]) + total\n"
        "    return total\n"
    )
    degraded = degrade_source(source, 0)
    result = evaluate_semantic_pair(
        source, degraded, left_name="score", right_name="score", oracle=oracle
    )
    assert result["label"] == "A"
    fit = fit_complexity_class([64, 256, 1024], [1.0, 1.01, 0.99])
    assert fit["class"] == "O(1)"
    fit_square = fit_complexity_class([64, 256, 1024], [4096.0, 65536.0, 1048576.0])
    assert fit_square["class"] == "O(n^2)"
