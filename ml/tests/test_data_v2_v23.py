"""Tests de la mise a niveau v2.3 (mesures appariees AB/BA + Pareto)."""

from __future__ import annotations

import copy
import math
from pathlib import Path
from typing import Any

from sci_data_v2 import upgrade_v23 as up
from sci_data_v2 import verify_v2 as verify_mod
from sci_data_v2.schema import sha256_text, validate_perf_sample

PROTOCOL = "a" * 64


def _measure(ops: int = 100) -> dict[str, Any]:
    return {
        "cpu_ns": [1000, 2000, 3000, 4000, 5000],
        "wall_ns": [1100, 2100, 3100, 4100, 5100],
        "peak_extra_bytes": [256, 512, 768, 1024, 1280],
        "allocated_bytes": [256, 512, 768, 1024, 1280],
        "ops": ops,
        "censored": False,
        "protocol": PROTOCOL,
    }


def _alternative(*, applicable: bool = True) -> dict[str, Any]:
    return {
        "id": sha256_text("alt-id"),
        "source": sha256_text("alt-source"),
        "proof": sha256_text("alt-proof"),
        "preconditions": sha256_text("alt-preconditions"),
        "applicable": applicable,
        "measure": _measure(50) if applicable else None,
        "changed_sites": ["0"],
    }


def _perf_row(
    row_id: str | None = None,
    *,
    split: str = "train",
    repo: str = "synthetic/seeds/nlp/perf:nlp:materialize_sum_vs_stream:pair:abc",
    optimal: bool | None = False,
    actionable: bool | None = True,
    uncertain: bool = False,
    opaque: tuple[bool, bool] = (False, False),
    targets: list[float | None] | None = None,
    alt_applicable: bool = True,
    classes: list[int | None] | None = None,
    hotspots: list[str] | None = None,
) -> dict[str, Any]:
    rid = row_id or sha256_text(f"row:{split}:{repo}:{optimal}:{actionable}:{opaque}")
    alt = _alternative(applicable=alt_applicable)
    return {
        "schema": "perf_v2/1",
        "id": rid,
        "component": sha256_text("component"),
        "repo": repo,
        "revision": "rev-1",
        "path": "perf.py",
        "spdx": "MIT",
        "blob": sha256_text("base-source"),
        "fn_id": "solve",
        "region": {"start_byte": 0, "end_byte": 10},
        "ir": sha256_text("ir"),
        "split": split,
        "scenario": sha256_text("scenario"),
        "environment": sha256_text("environment"),
        "n": 100,
        "m": None,
        "k": None,
        "graph": sha256_text("graph"),
        "site_rows": sha256_text("site_rows"),
        "context": sha256_text("context"),
        "static_report": sha256_text("static_report"),
        "baseline": _measure(100),
        "alternatives": [alt],
        "reference": sha256_text("reference"),
        "opaque": list(opaque),
        "classes": classes if classes is not None else [2, 1],
        "targets": targets if targets is not None else [1.0, 2.0, 3.0, None, None],
        "optimal": optimal,
        "actionable": actionable,
        "uncertain": uncertain,
        "hotspot_ids": hotspots if hotspots is not None else ["unit:0-10"],
        "oracle": sha256_text("oracle"),
        "views": [sha256_text(f"view:{index}") for index in range(4)],
    }


def _ok_result(
    row_id: str,
    *,
    cpu: tuple[int, int] = (400, 100),
    peak: tuple[int, int] = (10000, 2000),
    ops: tuple[int, int] = (1000, 100),
    n: int = 128,
    k: int = 2,
) -> dict[str, Any]:
    return {
        "id": row_id,
        "status": "ok",
        "n": n,
        "k": k,
        "ops_base": ops[0],
        "ops_alt": ops[1],
        "cpu_pairs": [[cpu[0], cpu[1]] for _ in range(7)],
        "wall_pairs": [[cpu[0] + 5, cpu[1] + 5] for _ in range(7)],
        "peak_pairs": [[peak[0], peak[1]] for _ in range(3)],
        "alloc_pairs": [[peak[0], peak[1]] for _ in range(3)],
    }


def test_v23_choose_inner_k_scales_caps_and_matches_ab() -> None:
    assert up.choose_inner_k(10_000) > 1
    assert up.choose_inner_k(40_000) > 1
    assert up.choose_inner_k(5_000_000) == 1
    assert up.choose_inner_k(0) == 1
    small = up.choose_inner_k(20_000)
    slower = up.choose_inner_k(40_000)
    assert small >= slower >= 1
    assert small * 20_000 >= up.MIN_INNER_NS
    capped = up.choose_inner_k(20_000, 5_000_000)
    assert capped == 1
    assert up.choose_inner_k(1_000, 1_000) <= up.MAX_INNER_K


def test_v23_paired_gain_computation_bootstrap_and_ram_lower() -> None:
    cpu_pairs = [(400, 100)] * 7
    gains = up.compute_cpu_gain(cpu_pairs, seed=7, bootstrap_replicates=200)
    assert gains["g_cpu"] == math.log(4.0)
    assert gains["g_cpu_lo"] == math.log(4.0)
    again = up.compute_cpu_gain(cpu_pairs, seed=7, bootstrap_replicates=200)
    assert gains == again
    noisy = [(400, 100), (380, 100), (420, 100), (390, 100), (410, 100), (370, 100), (430, 100)]
    noisy_gain = up.compute_cpu_gain(noisy, seed=11, bootstrap_replicates=500)
    assert noisy_gain["g_cpu_lo"] <= noisy_gain["g_cpu"]
    assert noisy_gain["g_cpu_lo"] > 0.0
    ram_pairs = [(1000, 500), (1200, 500), (1100, 500)]
    ram = up.compute_ram_gain(ram_pairs)
    assert ram["g_ram"] == math.log(1100.0 / 500.0)
    assert ram["g_ram_lo"] == math.log(1000.0 / 500.0)
    combined = up.compute_paired_gains(cpu_pairs, ram_pairs, seed=1, bootstrap_replicates=100)
    assert combined["g_cpu"] == math.log(4.0)
    assert combined["g_ram"] == ram["g_ram"]
    assert combined["g_ram_lo"] == ram["g_ram_lo"]


def test_v23_reconcile_pareto_strict_tradeoff_and_below_threshold() -> None:
    win = up.reconcile_pareto(
        eq=True,
        g_cpu=1.2,
        g_cpu_lo=0.9,
        g_ram=0.1,
        g_ram_lo=0.05,
    )
    assert win["actionable"] is True
    assert win["optimal"] is False
    assert win["uncertain"] is False
    ram_win = up.reconcile_pareto(
        eq=True,
        g_cpu=0.2,
        g_cpu_lo=0.02,
        g_ram=1.7,
        g_ram_lo=1.5,
    )
    assert ram_win["actionable"] is True
    tradeoff = up.reconcile_pareto(
        eq=True,
        g_cpu=2.0,
        g_cpu_lo=1.8,
        g_ram=-0.5,
        g_ram_lo=-0.6,
    )
    assert tradeoff["actionable"] is False
    assert tradeoff["optimal"] is False
    assert tradeoff["uncertain"] is False
    below = up.reconcile_pareto(
        eq=True,
        g_cpu=0.1,
        g_cpu_lo=0.05,
        g_ram=0.1,
        g_ram_lo=0.02,
    )
    assert below["actionable"] is False
    assert below["reason"] == "below_threshold"
    mismatch = up.reconcile_pareto(
        eq=False,
        g_cpu=3.0,
        g_cpu_lo=2.5,
        g_ram=2.0,
        g_ram_lo=1.5,
    )
    assert mismatch["actionable"] is False
    assert mismatch["optimal"] is False
    assert mismatch["uncertain"] is False


def test_v23_apply_strict_win_updates_measures_targets_and_schema() -> None:
    row = _perf_row()
    assert validate_perf_sample(row) == []
    result = _ok_result(row["id"], cpu=(400, 100), peak=(10000, 2000), ops=(1000, 100))
    report = up.apply_v23_measurements([row], {row["id"]: result}, bootstrap_replicates=200)
    assert report["stats"]["measured"] == 1
    assert report["stats"]["actionable_true"] == 1
    assert validate_perf_sample(row) == []
    assert row["targets"][0] == math.log1p(1000)
    assert row["targets"][1] == math.log1p(10000)
    assert row["targets"][2] == math.log1p(10000)
    assert row["targets"][3] == pytest_approx(math.log(4.0))
    assert row["targets"][4] == pytest_approx(math.log(5.0))
    assert row["actionable"] is True
    assert row["optimal"] is False
    assert row["uncertain"] is False
    assert row["n"] == 128
    baseline = row["baseline"]
    assert baseline["ops"] == 1000
    assert baseline["censored"] is False
    assert len(baseline["cpu_ns"]) == 7
    assert len(baseline["wall_ns"]) == 7
    assert len(baseline["peak_extra_bytes"]) == 7
    assert baseline["allocated_bytes"]
    alt_measure = row["alternatives"][0]["measure"]
    assert alt_measure["ops"] == 100
    assert alt_measure["censored"] is False
    assert len(alt_measure["cpu_ns"]) == 7
    assert len(alt_measure["peak_extra_bytes"]) == 7
    assert row["baseline"]["cpu_ns"][0] == 200
    assert alt_measure["cpu_ns"][0] == 50


def pytest_approx(value: float) -> Any:
    import pytest

    return pytest.approx(value, rel=1e-9, abs=1e-9)


def test_v23_apply_cpu_for_ram_tradeoff_and_below_threshold() -> None:
    tradeoff = _perf_row(
        repo="synthetic/seeds/caching/perf:caching:membership_list_vs_set:pair:abc"
    )
    tradeoff["classes"] = [4, 2]
    tradeoff["hotspot_ids"] = ["membership:0-10"]
    up.apply_v23_measurements(
        [tradeoff],
        {tradeoff["id"]: _ok_result(tradeoff["id"], cpu=(400, 100), peak=(1000, 3000))},
        bootstrap_replicates=200,
    )
    assert validate_perf_sample(tradeoff) == []
    assert tradeoff["actionable"] is False
    assert tradeoff["optimal"] is False
    assert tradeoff["uncertain"] is False
    assert tradeoff["targets"][3] > 0.0
    assert tradeoff["targets"][4] < 0.0
    assert tradeoff["classes"] == [4, 2]
    assert tradeoff["hotspot_ids"] == ["membership:0-10"]
    below = _perf_row(repo="synthetic/seeds/logistics/perf:logistics:old_below:pair:abc")
    up.apply_v23_measurements(
        [below],
        {below["id"]: _ok_result(below["id"], cpu=(110, 100), peak=(1050, 1000))},
        bootstrap_replicates=200,
    )
    assert validate_perf_sample(below) == []
    assert below["actionable"] is False
    assert below["optimal"] is False
    assert below["uncertain"] is False
    assert below["targets"][3] is not None and below["targets"][4] is not None


def test_v23_apply_equivalence_failure_masks_targets35_and_records_reason() -> None:
    row = _perf_row(
        repo="synthetic/seeds/nlp/perf:nlp:materialize_any_vs_shortcircuit:pair:abc",
        targets=[1.0, 2.0, 3.0, 4.0, 5.0],
    )
    report = up.apply_v23_measurements(
        [row],
        {
            row["id"]: {
                "id": row["id"],
                "status": "equivalence_mismatch",
                "error": "res_base != res_alt",
                "n": 100,
            }
        },
        bootstrap_replicates=50,
    )
    assert row["targets"][3] is None
    assert row["targets"][4] is None
    assert row["targets"][:3] == [1.0, 2.0, 3.0]
    assert report["stats"]["failed"] == 1
    assert report["failures"]
    assert report["failures"][0]["status"] == "equivalence_mismatch"
    assert "equivalence_failure" in report["stats"]
    assert validate_perf_sample(row) == []


def test_v23_apply_leaves_opaque_and_optimal_oss_rows_untouched() -> None:
    opaque = _perf_row(
        split="tune",
        repo="synthetic/v21/perf/x/opaque_eval-abc",
        optimal=None,
        actionable=None,
        uncertain=True,
        opaque=(True, False),
        classes=[None, None],
        alt_applicable=True,
        targets=[None, None, None, None, None],
    )
    opaque_before = copy.deepcopy(opaque)
    oss = _perf_row(
        split="audit",
        repo="pypi/example",
        optimal=True,
        actionable=False,
        uncertain=False,
        alt_applicable=True,
    )
    oss_before = copy.deepcopy(oss)
    non_applicable = _perf_row(
        split="test",
        repo="synthetic/seeds/nlp/perf:nlp:optimal_linear_scan:pair:abc",
        alt_applicable=False,
    )
    non_applicable_before = copy.deepcopy(non_applicable)
    report = up.apply_v23_measurements(
        [opaque, oss, non_applicable],
        {
            opaque["id"]: _ok_result(opaque["id"]),
            oss["id"]: _ok_result(oss["id"]),
            non_applicable["id"]: _ok_result(non_applicable["id"]),
        },
        bootstrap_replicates=50,
    )
    assert opaque == opaque_before
    assert oss == oss_before
    assert non_applicable == non_applicable_before
    assert report["stats"]["opaque_kept"] == 1
    assert report["stats"]["protected_optimal_oss"] == 1
    assert report["stats"]["non_applicable_kept"] == 1


def test_v23_validate_rows_gates_and_pattern_key() -> None:
    valid: list[dict[str, Any]] = []
    counts = {
        "train": 1000,
        "tune": 150,
        "calib_temp": 10,
        "calib_conformal": 10,
        "audit": 200,
        "test": 200,
    }
    for split, count in counts.items():
        for index in range(count):
            valid.append(
                {
                    "id": f"{split}-{index}",
                    "split": split,
                    "repo": "synthetic/seeds/nlp/perf:nlp:materialize_sum_vs_stream:pair:abc",
                    "actionable": True,
                    "targets": [0.0, 0.0, 0.0, 1.0, 0.5],
                    "opaque": [False, False],
                }
            )
    assert up.validate_v23_rows(valid)["ok"] is True

    missing = copy.deepcopy(valid)
    for row in missing:
        if row["split"] == "train":
            row["targets"] = [0.0, 0.0, 0.0, None, None]
    missing_report = up.validate_v23_rows(missing)
    assert missing_report["ok"] is False
    assert any("coverage" in failure for failure in missing_report["failures"])

    negative = copy.deepcopy(valid)
    negative[0]["targets"] = [0.0, 0.0, 0.0, 1.0, -0.2]
    negative_report = up.validate_v23_rows(negative)
    assert negative_report["ok"] is False
    assert any("violations Pareto" in failure for failure in negative_report["failures"])

    low = [row for row in valid if row["split"] != "train"][:]
    low.append(copy.deepcopy(valid[0]))
    low_report = up.validate_v23_rows(low)
    assert low_report["ok"] is False
    assert any("actionable=" in failure for failure in low_report["failures"])
    assert up.perf_pattern_key(valid[0]) == "materialize_sum_vs_stream"
    assert up.perf_pattern_key({"repo": "pypi/example"}) == "oss"
    assert up.perf_pattern_key({"repo": "synthetic/v21/perf/x/foo"}) == "v21"
    assert up.perf_pattern_key(
        {"repo": "synthetic/x/synth-perf:y:1", "hotspot_ids": ["regex_compile_in_loop"]}
    ) == "seeds_old:regex_compile_in_loop"


def _stats() -> dict[str, dict[str, int]]:
    values = {
        "train": 1200,
        "tune": 300,
        "calib_temp": 300,
        "calib_conformal": 300,
        "audit": 400,
        "test": 400,
    }
    return {
        split: {"total": value, "measured": value, "violations": 0}
        for split, value in values.items()
    }


def _gate_kwargs() -> dict[str, Any]:
    return {
        "violations": 0,
        "disk_bytes": 15_000_000_000,
        "logical_dedup_bytes": {"dup_v2": 15_000_000_000, "perf_v2": 15_000_000_000},
        "verify_zero_leakage": True,
        "quarantined": 0,
        "f_labeled_negative": 0,
        "blob_packs_ok": True,
        "strata_ok": True,
    }


def test_v23_verify_gates_accept_valid_and_reject_missing_negative_low_support() -> None:
    valid = verify_mod.check_v23_gates(_stats(), **_gate_kwargs())
    assert valid["ok"] is True
    assert valid["failures"] == []
    assert valid["support"]["train"] == {"actionable": 1200, "min": 1000}
    missing = _stats()
    missing["train"]["measured"] = 500
    missing_report = verify_mod.check_v23_gates(missing, **_gate_kwargs())
    assert missing_report["ok"] is False
    assert any("coverage" in failure for failure in missing_report["failures"])
    negative = _stats()
    negative["audit"]["violations"] = 1
    negative_report = verify_mod.check_v23_gates(negative, **_gate_kwargs())
    assert negative_report["ok"] is False
    assert any("Pareto" in failure for failure in negative_report["failures"])
    low = _stats()
    low["train"]["total"] = 200
    low["train"]["measured"] = 200
    low_report = verify_mod.check_v23_gates(low, **_gate_kwargs())
    assert low_report["ok"] is False
    assert any("actionable=200 < 1000" in failure for failure in low_report["failures"])
    bad_disk = verify_mod.check_v23_gates(
        _stats(),
        **{**_gate_kwargs(), "disk_bytes": 21 * 1024**3},
    )
    assert bad_disk["ok"] is False and bad_disk["disk_limit_ok"] is False
    bad_leak = verify_mod.check_v23_gates(
        _stats(), **{**_gate_kwargs(), "verify_zero_leakage": False}
    )
    assert bad_leak["ok"] is False
    bad_size = verify_mod.check_v23_gates(
        _stats(),
        **{**_gate_kwargs(), "logical_dedup_bytes": {"dup_v2": 5, "perf_v2": 5}},
    )
    assert bad_size["ok"] is False


def test_v23_runner_local_ok_mismatch_and_timeout(tmp_path: Path) -> None:
    base_source = (
        "def solve(data):\n"
        "    total = 0\n"
        "    for value in data['xs']:\n"
        "        total += value * value\n"
        "    return total\n"
    )
    alt_source = (
        "def solve(data):\n"
        "    return sum(value * value for value in data['xs'])\n"
    )
    mismatch_source = (
        "def solve(data):\n"
        "    return sum(value * value for value in data['xs']) + 1\n"
    )
    loop_source = "def solve(data):\n    while True:\n        pass\n"
    candidate = {"call": "data", "data": {"xs": list(range(16))}}
    jobs = [
        {
            "id": "ok",
            "base_source": base_source,
            "alt_source": alt_source,
            "entry": "solve",
            "n": 16,
            "category": "test",
            "timeout": 2.0,
            "candidate": candidate,
        },
        {
            "id": "mismatch",
            "base_source": base_source,
            "alt_source": mismatch_source,
            "entry": "solve",
            "n": 16,
            "category": "test",
            "timeout": 2.0,
            "candidate": candidate,
        },
        {
            "id": "timeout",
            "base_source": loop_source,
            "alt_source": alt_source,
            "entry": "solve",
            "n": 16,
            "category": "test",
            "timeout": 0.3,
            "candidate": candidate,
        },
    ]
    results = up.run_paired_runner_local(jobs, tmp_root=tmp_path)
    ok = results["ok"]
    assert ok["status"] == "ok"
    assert ok["ops_base"] > 0 and ok["ops_alt"] > 0
    assert len(ok["cpu_pairs"]) == 7
    assert len(ok["wall_pairs"]) == 7
    assert len(ok["peak_pairs"]) == 3
    assert len(ok["alloc_pairs"]) == 3
    assert ok["k"] >= 1
    assert results["mismatch"]["status"] == "equivalence_mismatch"
    assert results["timeout"]["status"] == "timeout"
