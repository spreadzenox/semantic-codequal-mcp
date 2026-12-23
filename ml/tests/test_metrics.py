from __future__ import annotations

import math

import pytest

from sci_bench.metrics import (
    COST_CLASSES,
    ForbiddenBinaryLabelError,
    InvalidLabelError,
    MetricError,
    abstention_rate,
    abstention_summary,
    binary_metrics,
    binary_metrics_by_repo,
    brier_score,
    calibration_metrics,
    cost_class_rank,
    cost_metrics,
    cost_rank_correlations,
    degradation_r3_to_r0,
    ece,
    false_block_metrics,
    false_positive_rate_optimal,
    kendall_tau_b,
    label_to_binary,
    mrr,
    optimal_false_positive_rate,
    paired_cluster_bootstrap,
    ranking_metrics,
    recall_at_k,
    spearman_correlation,
)


def test_binary_metrics_matrix_and_end_to_end_recall_with_abstentions() -> None:
    y_true = [True, True, False, False, True]
    y_pred = [True, "UNKNOWN", False, True, None]
    metrics = binary_metrics(y_true, y_pred)
    assert (metrics.tp, metrics.fp, metrics.fn, metrics.tn) == (1, 1, 0, 1)
    assert metrics.n_decided == 3
    assert metrics.abstentions == 2
    assert metrics.positive_abstentions == 2
    assert metrics.negative_abstentions == 0
    assert metrics.support_positive == 3
    assert metrics.precision == pytest.approx(0.5)
    assert metrics.recall == pytest.approx(1.0)
    assert metrics.f1 == pytest.approx(2 * 0.5 * 1.0 / 1.5)
    assert metrics.e2e_recall == pytest.approx(1 / 3)
    with pytest.raises(MetricError):
        binary_metrics([True], [True, False])


def test_binary_metrics_null_denominators_and_forbidden_f_label() -> None:
    empty = binary_metrics([], [])
    assert empty.precision is None
    assert empty.recall is None
    assert empty.f1 is None
    assert empty.e2e_recall is None
    negatives = binary_metrics([False, False], [False, False])
    assert negatives.precision is None
    assert negatives.recall is None
    assert negatives.f1 is None
    assert negatives.e2e_recall is None
    assert negatives.tn == 2
    with pytest.raises(ForbiddenBinaryLabelError):
        binary_metrics(["F"], [False])
    # Prediction F is treated as an abstention, never as a negative.
    pred_f = binary_metrics([True], ["F"])
    assert pred_f.abstentions == 1
    assert pred_f.fp == 0
    assert pred_f.fn == 0
    assert pred_f.e2e_recall == 0.0
    with pytest.raises(InvalidLabelError):
        binary_metrics(["B"], [True])


def test_labels_a_to_f_strict_and_operational_conversion() -> None:
    assert label_to_binary("A") is True
    assert label_to_binary("D") is False
    assert label_to_binary("B") is None
    assert label_to_binary("C") is None
    assert label_to_binary("E") is None
    with pytest.raises(ForbiddenBinaryLabelError):
        label_to_binary("F")
    assert label_to_binary("B", grid="operational", b_applicable=True) is True
    assert label_to_binary("B", grid="operational", b_applicable=False) is None
    assert label_to_binary("C", grid="operational") is True
    assert label_to_binary("E", grid="operational") is False
    with pytest.raises(MetricError):
        label_to_binary("B", grid="operational")
    with pytest.raises(InvalidLabelError):
        label_to_binary("Z")
    with pytest.raises(MetricError):
        label_to_binary("A", grid="other")


def test_micro_and_macro_metrics_by_repo() -> None:
    y_true = [True, True, False, False, True, False]
    y_pred = [True, False, False, False, True, True]
    repos = ["repo-a", "repo-a", "repo-a", "repo-b", "repo-b", "repo-b"]
    report = binary_metrics_by_repo(y_true, y_pred, repos)
    assert set(report["per_repo"]) == {"repo-a", "repo-b"}
    assert report["per_repo"]["repo-a"]["tp"] == 1
    assert report["per_repo"]["repo-a"]["fn"] == 1
    assert report["per_repo"]["repo-b"]["fp"] == 1
    assert report["micro"]["tp"] == 2
    assert report["micro"]["fp"] == 1
    assert report["micro"]["fn"] == 1
    assert report["micro"]["precision"] == pytest.approx(2 / 3)
    assert report["macro"]["repo_count"] == 2
    expected_macro_precision = (
        report["per_repo"]["repo-a"]["precision"]
        + report["per_repo"]["repo-b"]["precision"]
    ) / 2
    assert report["macro"]["precision"] == pytest.approx(expected_macro_precision)
    with pytest.raises(MetricError):
        binary_metrics_by_repo([True], [True], ["a", "b"])


def test_recall_at_k_mrr_map_and_unjudged_share() -> None:
    queries = [
        {
            "relevant": ["a", "b"],
            "ranked": ["a", "c", "b", "d"],
            "unjudged": 1,
            "candidate_count": 4,
        },
        {
            "relevant": ["x"],
            "ranked": ["y", "x", "z"],
            "unjudged": 1,
            "candidate_count": 6,
        },
        {"relevant": [], "ranked": ["nobody"]},
    ]
    report = ranking_metrics(queries, ks=(1, 5, 10, 50))
    assert report.query_count == 3
    assert report.evaluated_queries == 2
    assert report.recall_at_k[1] == pytest.approx((0.5 + 0.0) / 2)
    assert report.recall_at_k[5] == pytest.approx(1.0)
    assert report.recall_at_k[10] == pytest.approx(1.0)
    assert report.recall_at_k[50] == pytest.approx(1.0)
    assert report.mrr == pytest.approx((1.0 + 0.5) / 2)
    assert report.map == pytest.approx(((1.0 + 2 / 3) / 2 + 0.5) / 2)
    assert report.unjudged_candidate_share == pytest.approx(2 / 10)
    assert recall_at_k(queries, 1) == pytest.approx(0.25)
    assert mrr(queries) == pytest.approx(0.75)
    assert report.to_dict()["recall_at_k"]["1"] == pytest.approx(0.25)
    empty = ranking_metrics([])
    assert empty.mrr is None and empty.map is None
    assert all(value is None for value in empty.recall_at_k.values())
    with pytest.raises(MetricError):
        ranking_metrics(queries, ks=(0,))


def test_abstention_and_false_block_metrics() -> None:
    assert abstention_rate([]) is None
    decisions = [True, "UNKNOWN", None, False, "ABSTAIN"]
    assert abstention_rate(decisions) == pytest.approx(3 / 5)
    groups = ["tool-a", "tool-a", "tool-b", "tool-b", "tool-b"]
    summary = abstention_summary(decisions, group_by=groups)
    assert summary["eligible"] == 5
    assert summary["unknown"] == 3
    assert summary["by_group"]["tool-a"] == {
        "eligible": 2,
        "unknown": 1,
        "rate": 0.5,
    }
    assert summary["by_group"]["tool-b"]["rate"] == pytest.approx(2 / 3)
    with pytest.raises(MetricError):
        abstention_summary(decisions, group_by=["only-one"])

    records = [
        {"is_regressive": False, "blocked": True},   # false block
        {"is_regressive": False, "blocked": False},  # true negative
        {"is_regressive": True, "blocked": True},    # true block
        {"is_regressive": True, "blocked": False},   # missed regression
        {"is_regressive": False, "blocked": True, "admissible": False},
    ]
    metrics = false_block_metrics(records)
    assert metrics["admissible_diffs"] == 4
    assert metrics["non_regressive_diffs"] == 2
    assert metrics["false_blocks"] == 1
    assert metrics["false_block_rate"] == pytest.approx(0.5)
    assert metrics["total_blocks"] == 2
    assert metrics["false_blocks_over_blocks"] == pytest.approx(0.5)
    assert metrics["regression_recall"] == pytest.approx(0.5)
    empty = false_block_metrics([{"is_regressive": True, "blocked": False}])
    assert empty["false_block_rate"] is None
    assert empty["false_blocks_over_blocks"] is None
    assert empty["regression_recall"] == 0.0


def test_calibration_ece_brier_and_abstention_filtering() -> None:
    y_true = [True, True, False, False]
    probs = [0.9, 0.8, 0.2, 0.1]
    assert ece(y_true, probs) == pytest.approx(0.15)
    assert brier_score(y_true, probs) == pytest.approx(0.025)
    report = calibration_metrics(y_true, probs, abstained=[False, True, False, False])
    assert report["all"]["n_scored"] == 4
    assert report["all"]["ece"] == pytest.approx(0.15)
    assert report["all"]["brier"] == pytest.approx(0.025)
    assert report["filtered_non_abstained"]["n_scored"] == 3
    assert report["filtered_non_abstained"]["ece"] == pytest.approx(0.4 / 3)
    assert report["filtered_non_abstained"]["brier"] == pytest.approx(0.06 / 3)
    assert report["n_abstained"] == 1
    assert report["n_eligible"] == 4
    with_none = calibration_metrics([True, False], [None, 0.1])
    assert with_none["all"]["n_scored"] == 1
    assert ece([], []) is None
    assert brier_score([], []) is None
    with pytest.raises(ForbiddenBinaryLabelError):
        ece(["F"], [0.5])
    with pytest.raises(MetricError):
        ece([True], [1.2])


def test_paired_cluster_bootstrap_ci_is_deterministic_and_exploratory_under_10() -> None:
    component_records: dict[str, list[dict[str, float]]] = {}
    for index in range(12):
        component_records[f"c{index:02d}"] = [
            {"left": float(index % 3), "right": float(index % 3) + 0.25},
            {"left": 1.0, "right": 1.5},
        ]

    def mean_diff(records: list[dict[str, float]]) -> float:
        return sum(r["right"] - r["left"] for r in records) / len(records)

    first = paired_cluster_bootstrap(
        component_records, mean_diff, n_resamples=200, seed=11
    )
    second = paired_cluster_bootstrap(
        component_records, mean_diff, n_resamples=200, seed=11
    )
    assert first == second
    assert first.estimate == pytest.approx(0.375)
    assert first.n_components == 12
    assert first.exploratory is False
    assert first.ci_low is not None and first.ci_high is not None
    assert first.ci_low <= first.estimate <= first.ci_high
    assert first.valid_resamples == 200

    small = {f"c{i}": [{"value": float(i)}] for i in range(6)}
    exploratory = paired_cluster_bootstrap(
        small, lambda records: sum(r["value"] for r in records) / len(records)
    )
    assert exploratory.exploratory is True
    assert exploratory.n_components == 6
    # Sequence-of-pairs input is normalized identically.
    pairs = [(key, value[0]) for key, value in small.items()]
    from_pairs = paired_cluster_bootstrap(
        pairs, lambda records: sum(r["value"] for r in records) / len(records)
    )
    assert from_pairs.estimate == exploratory.estimate
    assert from_pairs.ci_low == exploratory.ci_low
    empty = paired_cluster_bootstrap({}, mean_diff)
    assert empty.estimate is None and empty.ci_low is None


def test_degradation_r3_to_r0_passes_when_bounds_within_threshold() -> None:
    records = []
    for index in range(12):
        # Baseline errors identical at both levels: delta ECE = 0, delta conf = 0.
        records.append(
            {
                "component_id": f"c{index:02d}",
                "label": "A",
                "probability_r3": 0.9,
                "probability_r0": 0.9,
            }
        )
        records.append(
            {
                "component_id": f"c{index:02d}",
                "label": "D",
                "probability_r3": 0.1,
                "probability_r0": 0.1,
            }
        )
        records.append(
            {
                "component_id": f"c{index:02d}",
                "label": "A",
                "probability_r3": 0.2,
                "probability_r0": 0.2,
            }
        )
    report = degradation_r3_to_r0(records, n_resamples=150, seed=5)
    assert report["passed"] is True
    assert report["delta_ece"]["passed"] is True
    assert report["delta_mean_error_confidence"]["passed"] is True
    assert report["delta_ece"]["estimate"] == pytest.approx(0.0)
    assert report["delta_mean_error_confidence"]["estimate"] == pytest.approx(0.0)
    assert report["delta_ece"]["upper_bound"] <= 0.02
    assert report["delta_mean_error_confidence"]["upper_bound"] <= 0.02
    assert report["exploratory"] is False
    assert report["new_errors_high_confidence_fraction"] is None


def test_degradation_r3_to_r0_fails_and_reports_high_confidence_new_errors() -> None:
    records = [
        {
            "component_id": f"c{index:02d}",
            "label": "D",
            "probability_r3": 0.1,
            "probability_r0": 0.9,
        }
        for index in range(12)
    ]
    report = degradation_r3_to_r0(records, n_resamples=100, seed=2)
    assert report["passed"] is False
    assert report["delta_ece"]["passed"] is False
    assert report["delta_mean_error_confidence"]["passed"] is False
    assert report["delta_ece"]["estimate"] == pytest.approx(0.8)
    assert report["delta_ece"]["ci95_high"] > 0.02
    assert report["delta_mean_error_confidence"]["estimate"] == pytest.approx(0.8)
    assert report["new_errors_count"] == 12
    assert report["new_errors_high_confidence_count"] == 12
    assert report["new_errors_high_confidence_fraction"] == pytest.approx(1.0)
    with pytest.raises(ForbiddenBinaryLabelError):
        degradation_r3_to_r0(
            [
                {
                    "component_id": "c1",
                    "label": "F",
                    "probability_r3": 0.5,
                    "probability_r0": 0.5,
                }
            ]
        )
    with pytest.raises(MetricError):
        degradation_r3_to_r0([])


def test_cost_metrics_grid_abstention_confusion_and_correlations() -> None:
    assert COST_CLASSES == (
        "O(1)",
        "O(log n)",
        "O(n)",
        "O(n log n)",
        "O(n^2)",
        "O(n^k)",
        "O(exp)",
    )
    assert cost_class_rank("O(n²)") == 4
    assert cost_class_rank("exp") == 6
    assert cost_class_rank("polynomial") == 5
    y_true = ["O(1)", "O(n)", "O(n log n)", "O(exp)", "O(n)"]
    y_pred = ["O(1)", "O(n^2)", None, "O(exp)", "O(n)"]
    metrics = cost_metrics(y_true, y_pred)
    assert metrics["n_eligible"] == 5
    assert metrics["n_decided"] == 4
    assert metrics["n_abstained"] == 1
    assert metrics["abstention_rate"] == pytest.approx(0.2)
    assert metrics["exact_matches"] == 3
    assert metrics["exact_error_rate"] == pytest.approx(0.25)
    assert metrics["ordinal_distance_sum"] == 2
    assert metrics["ordinal_distance_mean"] == pytest.approx(0.5)
    matrix = metrics["confusion_matrix"]
    assert matrix["O(1)"]["O(1)"] == 1
    assert matrix["O(n)"]["O(n^2)"] == 1
    assert matrix["O(n)"]["O(n)"] == 1
    assert matrix["O(exp)"]["O(exp)"] == 1
    assert metrics["rank_correlations"]["n"] == 4
    assert metrics["rank_correlations"]["spearman"] is not None
    assert optimal_false_positive_rate([False], [True])["false_positive_rate"] is None
    correlations = cost_rank_correlations(
        ["O(1)", "O(n)", "O(exp)"], ["O(log n)", "O(n)", "exp"]
    )
    assert correlations["n"] == 3
    with pytest.raises(MetricError):
        cost_class_rank("O(unknown)")


def test_spearman_and_kendall_tau_b_handle_ties_and_degenerate_inputs() -> None:
    x = [1, 2, 2, 3]
    y = [1, 2, 3, 4]
    assert spearman_correlation(x, y) == pytest.approx(0.948683298, rel=1e-6)
    assert kendall_tau_b(x, y) == pytest.approx(0.912870929, rel=1e-6)
    assert spearman_correlation([1, 2, 3], [3, 2, 1]) == pytest.approx(-1.0)
    assert kendall_tau_b([1, 2, 3], [3, 2, 1]) == pytest.approx(-1.0)
    assert spearman_correlation([1], [2]) is None
    assert kendall_tau_b([1], [2]) is None
    assert spearman_correlation([1, 1, 1], [1, 2, 3]) is None
    assert kendall_tau_b([1, 1, 1], [1, 1, 1]) is None
    assert spearman_correlation([1, 2], [1, 2]) == pytest.approx(1.0)
    with pytest.raises(MetricError):
        spearman_correlation([1, 2], [1])
    assert math.isclose(spearman_correlation(x, x), 1.0, rel_tol=1e-12)


def test_optimal_false_positive_rate_on_already_optimal_code() -> None:
    report = optimal_false_positive_rate(
        [True, True, True, True, False],
        [True, False, None, False, True],
    )
    assert report["optimal_total"] == 4
    assert report["false_positives"] == 1
    assert report["correct_negatives"] == 2
    assert report["abstained"] == 1
    assert report["false_positive_rate"] == pytest.approx(0.25)
    assert report["decided_false_positive_rate"] == pytest.approx(1 / 3)
    assert report["abstention_rate"] == pytest.approx(0.25)
    assert false_positive_rate_optimal([True, True], [False, False]) == 0.0
    assert false_positive_rate_optimal([False], [True]) is None
    with pytest.raises(MetricError):
        optimal_false_positive_rate([True], [True, False])
