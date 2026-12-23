from __future__ import annotations

from typing import Any

import pytest

from sci_data.splits import (
    LeakageError,
    SplitError,
    assign_incremental,
    assign_splits,
    build_identity_components,
    verify_zero_leakage,
)


def make_example(example_id: str, **overrides: Any) -> dict[str, Any]:
    base: dict[str, Any] = {
        "example_id": example_id,
        "canonical_repo": None,
        "problem_family": None,
        "transform_origin": None,
        "code_hash": None,
        "ir_hash": None,
        "near_dup_group": None,
        "left_function_id": None,
        "right_function_id": None,
        "stratum": "python_pair",
        "is_business_code": True,
    }
    base.update(overrides)
    return base


def test_identity_components_connect_all_identity_dimensions() -> None:
    examples = [
        make_example("e1", canonical_repo="repo-a"),
        make_example("e2", canonical_repo="repo-a", problem_family="fam"),
        make_example("e3", problem_family="fam", transform_origin="tx"),
        make_example("e4", transform_origin="tx", code_hash="code"),
        make_example("e5", code_hash="code", ir_hash="ir"),
        make_example("e6", ir_hash="ir", near_dup_group="nd"),
        make_example("e7", near_dup_group="nd", left_function_id="f-left"),
        make_example("e8", right_function_id="f-left", problem_family="fam2"),
        make_example("e9", ancestor_function_ids=["f-right"], problem_family="fam2"),
        make_example("e10", left_function_id="f-right"),
        make_example("isolated"),
    ]
    components = build_identity_components(examples)
    as_sets = [set(component) for component in components]
    assert {f"e{i}" for i in range(1, 11)} in as_sets
    assert {"isolated"} in as_sets
    assert len(components) == 2


def test_assign_splits_deterministic_complete_components_and_stratified() -> None:
    examples: list[dict[str, Any]] = []
    for group in range(8):
        for member in range(4):
            stratum = "python_pair" if group < 4 else "llvm_pair"
            examples.append(
                make_example(
                    f"g{group}-m{member}",
                    canonical_repo=f"repo-{group}",
                    problem_family=f"fam-{group}",
                    stratum=stratum,
                    is_business_code=(member != 3),
                )
            )
    first = assign_splits(examples, seed=7)
    second = assign_splits(examples, seed=7)
    assert first.assignments == second.assignments
    assert len(first.assignments) == len(examples)
    assert set(first.assignments.values()) <= {"train", "validation", "test"}
    for group in range(8):
        splits = {first.assignments[f"g{group}-m{m}"] for m in range(4)}
        assert len(splits) == 1, f"composante {group} coupee entre splits: {splits}"
    counts = first.counts()
    assert counts["train"] > counts["validation"]
    assert counts["train"] > counts["test"]
    assert counts["train"] + counts["validation"] + counts["test"] == 32
    assert first.leakage_report is not None
    assert first.leakage_report.ok is True
    assert first.leakage_report.counts["train"] == counts["train"]


def test_verify_zero_leakage_blocks_each_identity_category() -> None:
    cases = [
        ("canonical_repo", {"canonical_repo": "same-repo"}),
        ("problem_family", {"problem_family": "same-family"}),
        ("transform_origin", {"transform_origin": "same-origin"}),
        ("code_hash", {"code_hash": "deadbeef"}),
        ("ir_hash", {"ir_hash": "ir-deadbeef"}),
        ("near_dup_group", {"near_dup_group": "nd-1"}),
        ("function_id", {"left_function_id": "func-shared"}),
    ]
    for category, shared in cases:
        train_example = make_example("train-1", **shared)
        test_example = make_example("test-1")
        if category == "function_id":
            test_example["right_function_id"] = "func-shared"
        else:
            test_example.update(shared)
        examples = [
            train_example,
            test_example,
            make_example("val-1", canonical_repo="repo-val"),
        ]
        assignments = {"train-1": "train", "test-1": "test", "val-1": "validation"}
        with pytest.raises(LeakageError) as exc_info:
            verify_zero_leakage(assignments, examples)
        report = exc_info.value.report
        assert report.ok is False
        assert category in report.intersections
    # Non-blocking report exposes the same intersections.
    report = verify_zero_leakage(
        {"train-1": "train", "test-1": "test"},
        [
            make_example("train-1", canonical_repo="r"),
            make_example("test-1", canonical_repo="r"),
        ],
        raise_on_leak=False,
    )
    assert report.ok is False
    assert report.intersections["canonical_repo"]["r"] == ["test", "train"]


def test_verify_zero_leakage_publishes_counts_gap_and_business_fraction() -> None:
    examples = [
        make_example("t1", canonical_repo="r1", is_business_code=True),
        make_example("t2", canonical_repo="r2", is_business_code=True),
        make_example("t3", canonical_repo="r3", is_business_code=False),
        make_example("t4", canonical_repo="r4", is_business_code=True),
        make_example("v1", canonical_repo="r5", is_business_code=True),
        make_example("e1", canonical_repo="r6", is_business_code=False),
    ]
    assignments = {
        "t1": "train",
        "t2": "train",
        "t3": "train",
        "t4": "train",
        "v1": "validation",
        "e1": "test",
    }
    report = verify_zero_leakage(assignments, examples, target_ratios=(0.7, 0.15, 0.15))
    assert report.ok is True
    assert report.intersections == {}
    assert report.counts == {"train": 4, "validation": 1, "test": 1, "quarantined": 0}
    assert report.total_examples == 6
    assert report.business_code_fraction["train"] == pytest.approx(0.75)
    assert report.business_code_fraction["overall"] == pytest.approx(4 / 6)
    assert report.business_code_fraction["validation"] == pytest.approx(1.0)
    assert report.business_code_fraction["test"] == pytest.approx(0.0)
    gap = report.stratification_gap
    assert gap["global_counts"] == {"train": 4, "validation": 1, "test": 1}
    assert gap["max_abs_deviation"] > 0
    # Invalid target ratios sum must fail before publishing anything.
    with pytest.raises(SplitError):
        verify_zero_leakage(assignments, examples, target_ratios=(0.8, 0.15, 0.15))


def test_incremental_quarantines_example_bridging_three_splits_explicitly() -> None:
    existing = [
        make_example("e-train", canonical_repo="r1", problem_family="fam-a"),
        make_example("e-val", canonical_repo="r2", problem_family="fam-b"),
        make_example("e-test", canonical_repo="r3", problem_family="fam-c"),
    ]
    existing_assignments = {
        "e-train": "train",
        "e-val": "validation",
        "e-test": "test",
    }
    bridging = make_example("new-bridge", canonical_repo="r1", problem_family="fam-c")
    linked_new = make_example("new-linked", code_hash="shared-with-bridge")
    bridging["code_hash"] = "shared-with-bridge"
    result = assign_incremental(
        existing,
        existing_assignments,
        [bridging, linked_new],
    )
    assert result.assignments["new-bridge"] == "quarantined"
    assert result.assignments["new-linked"] == "quarantined"
    reason = result.quarantine_reasons["new-bridge"]
    assert "Quarantaine" in reason
    assert "test" in reason and "train" in reason
    assert result.counts()["quarantined"] == 2


def test_incremental_joins_single_split_or_assigns_new_component_without_leakage() -> None:
    existing = [
        make_example("e-train", canonical_repo="repo-train", problem_family="fam-train"),
        make_example("e-val", canonical_repo="repo-val", problem_family="fam-val"),
        make_example("e-test", canonical_repo="repo-test", problem_family="fam-test"),
    ]
    existing_assignments = {"e-train": "train", "e-val": "validation", "e-test": "test"}
    new_examples = [
        make_example("joined-train", canonical_repo="repo-train"),
        make_example("fresh-1", canonical_repo="repo-new-1"),
        make_example("fresh-2", canonical_repo="repo-new-2"),
        make_example("fresh-3", canonical_repo="repo-new-3"),
    ]
    incremental = assign_incremental(
        existing, existing_assignments, new_examples, seed=3
    )
    assert incremental.assignments["joined-train"] == "train"
    assert incremental.assignments["joined-train"] != "quarantined"
    assert "joined-train" not in incremental.quarantine_reasons
    assert set(incremental.assignments[emp] for emp in ("fresh-1", "fresh-2", "fresh-3")) <= {
        "train",
        "validation",
        "test",
    }
    merged_examples = existing + new_examples
    merged_assignments = {**existing_assignments, **incremental.assignments}
    report = verify_zero_leakage(merged_assignments, merged_examples)
    assert report.ok is True


def test_assign_splits_reports_giant_component_and_validates_inputs() -> None:
    examples = [
        make_example(f"e{i}", canonical_repo="giant" if i < 8 else f"r{i}")
        for i in range(10)
    ]
    result = assign_splits(examples)
    assert result.giant_component_fraction == pytest.approx(0.8)
    assert result.leakage_report is not None
    assert result.leakage_report.ok is True
    assert sum(result.leakage_report.component_counts.values()) == 3
    with pytest.raises(SplitError):
        assign_splits(examples, ratios={"train": 0.5, "validation": 0.2, "test": 0.2})
    with pytest.raises(SplitError):
        assign_splits([make_example("dup"), make_example("dup")])
    with pytest.raises(SplitError):
        verify_zero_leakage({"missing": "train"}, [make_example("other")])
