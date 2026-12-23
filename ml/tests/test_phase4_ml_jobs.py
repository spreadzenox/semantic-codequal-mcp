from __future__ import annotations

import json
import math
import random
import socket
import subprocess
import sys
from pathlib import Path
from typing import Any

import pytest

from sci_bench.metrics import ece
from sci_ml_jobs import (
    campaign,
    embed,
    export,
    fit_blosum,
    pilot_b4,
    train_cost,
    train_pair,
)
from sci_ml_jobs.budget import BudgetExceededError, BudgetRegistry
from sci_ml_jobs.manifest import (
    build_manifest,
    sha256_file,
    verify_manifest,
    write_manifest,
)
from sci_ml_jobs.train_pair import (
    PAIR_FEATURE_DIM,
    conformal_pair_quantiles,
    conformal_quantile,
    extract_pair_features,
    fit_temperature,
    fit_temperatures,
    normalize_pair_features,
    pair_multitask_loss,
    project_monotone_r0_r3,
    reference_maxsim,
    tiled_maxsim,
)


def _write_valid_bundle(root: Path, artifact_name: str = "artifact.bin") -> str:
    root.mkdir(parents=True, exist_ok=True)
    (root / artifact_name).write_bytes(b"synthetic-artifact-payload")
    manifest = build_manifest(
        root,
        model_name="sci-test-v1",
        artifact_type="onnx",
        ir_version="1",
        git_commit="test-commit",
        metrics={"ece": 0.0},
        created_at_utc="2026-12-15T00:00:00Z",
        files=[artifact_name],
    )
    write_manifest(manifest, root / "manifest.json")
    return sha256_file(root / "manifest.json")


# --- 1. campaign.py garde-fous -------------------------------------------


def test_campaign_default_dry_run_offline_and_releases_budget(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], monkeypatch: pytest.MonkeyPatch
) -> None:
    db = tmp_path / "budget.sqlite3"

    def forbid_network(*args: object, **kwargs: object) -> None:
        raise AssertionError("aucun appel reseau en dry-run")

    monkeypatch.setattr(socket, "socket", forbid_network)
    monkeypatch.setattr(socket, "create_connection", forbid_network)
    monkeypatch.setattr(
        campaign,
        "cleanup_temporary_volume",
        lambda *_args, **_kwargs: (_ for _ in ()).throw(
            AssertionError("cleanup interdit en dry-run")
        ),
    )
    code = campaign.main(["--db", str(db), "--timeout-s", "600"])
    assert code == 0
    plan = json.loads(capsys.readouterr().out)
    assert plan["mode"] == "dry_run"
    assert plan["gpu_profile"] == "L4"
    assert plan["network_calls"] == 0
    assert plan["gpu_execution"] is False
    assert plan["max_containers"] == 1
    assert plan["retries"] == 0
    assert plan["reservation_released"] is True
    assert plan["actual_cost_usd"] == 0.0
    assert plan["budget_after"]["spent_usd"] == 0.0
    assert plan["budget_after"]["active_count"] == 0
    assert plan["temporary_volume"] == f"sci-ml-job-{plan['job_id']}"
    registry = BudgetRegistry(db, budget_cap_usd=10.0)
    reservations = registry.list_reservations()
    assert len(reservations) == 1
    assert reservations[0].status == "cancelled"
    assert reservations[0].actual_cost_usd == 0.0
    assert registry.summary().committed_usd == 0.0


def test_campaign_real_requires_explicit_spend_zero_and_sufficient_credit(
    tmp_path: Path,
) -> None:
    db = tmp_path / "budget.sqlite3"
    common = {
        "db_path": db,
        "timeout_s": 600.0,
        "execute_real": True,
        "destination": tmp_path / "out",
        "remote_executor": lambda **_kwargs: (_ for _ in ()).throw(
            AssertionError("remote ne doit pas etre appele")
        ),
    }
    with pytest.raises(campaign.GuardError):
        campaign.run_campaign_job(**common, spend_limit_usd=None, credit_usd=30.0)
    with pytest.raises(campaign.GuardError):
        campaign.run_campaign_job(**common, spend_limit_usd=1.0, credit_usd=30.0)
    with pytest.raises(campaign.GuardError):
        campaign.run_campaign_job(**common, spend_limit_usd=0.0, credit_usd=0.001)
    with pytest.raises(campaign.GuardError):
        campaign.run_campaign_job(**common, spend_limit_usd=0.0, credit_usd=None)
    with pytest.raises(campaign.GuardError):
        campaign.run_campaign_job(
            **{**common, "timeout_s": 3601.0}, spend_limit_usd=0.0, credit_usd=30.0
        )
    with pytest.raises(campaign.GuardError):
        campaign.run_campaign_job(
            **{**common, "gpu": "L40S"}, spend_limit_usd=0.0, credit_usd=30.0
        )
    with pytest.raises(BudgetExceededError):
        campaign.run_campaign_job(
            **{**common, "timeout_s": 3600.0, "budget_cap_usd": 0.5},
            spend_limit_usd=0.0,
            credit_usd=30.0,
        )
    assert not db.exists() or BudgetRegistry(db).list_reservations() == []


def test_campaign_cli_real_without_guards_fails_without_reservation(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    db = tmp_path / "budget.sqlite3"
    code = campaign.main(
        [
            "--execute-real",
            "--db",
            str(db),
            "--destination",
            str(tmp_path / "out"),
            "--timeout-s",
            "600",
        ]
    )
    assert code == 1
    error = json.loads(capsys.readouterr().err)
    assert error["error"] == "GuardError"
    assert not db.exists()


def test_campaign_real_downloads_verifies_publishes_cleans_and_settles(
    tmp_path: Path,
) -> None:
    db = tmp_path / "budget.sqlite3"
    destination = tmp_path / "published"
    cleanup_calls: list[str] = []

    def remote_executor(*, staging: Path, **_kwargs: Any) -> dict[str, Any]:
        digest = _write_valid_bundle(staging)
        return {"manifest_sha256": digest, "actual_cost_usd": 0.123456}

    result = campaign.run_campaign_job(
        db_path=db,
        timeout_s=600.0,
        budget_cap_usd=10.0,
        execute_real=True,
        spend_limit_usd=0.0,
        credit_usd=30.0,
        destination=destination,
        model_name="sci-test-v1",
        git_commit="test-commit",
        parameters={"kind": "unit"},
        remote_executor=remote_executor,
        volume_cleaner=cleanup_calls.append,
    )
    assert result["mode"] == "real"
    assert result["status"] == "succeeded"
    assert result["actual_cost_usd"] == pytest.approx(0.123456)
    assert result["files"] == ["artifact.bin"]
    assert result["volume_cleanup_performed"] is True
    assert cleanup_calls == [f"sci-ml-job-{result['job_id']}"]
    assert (destination / "artifact.bin").read_bytes() == b"synthetic-artifact-payload"
    assert verify_manifest(destination / "manifest.json", destination)["model_name"] == (
        "sci-test-v1"
    )
    assert list(tmp_path.glob(".staging-*")) == []
    registry = BudgetRegistry(db, budget_cap_usd=10.0)
    reservations = registry.list_reservations()
    assert len(reservations) == 1
    assert reservations[0].status == "succeeded"
    assert reservations[0].actual_cost_usd == pytest.approx(0.123456)
    assert registry.summary().active_count == 0
    assert registry.summary().spent_usd == pytest.approx(0.123456)


def test_campaign_cleanup_called_even_on_remote_exception_and_settles_failed(
    tmp_path: Path,
) -> None:
    db = tmp_path / "budget.sqlite3"
    cleanup_calls: list[str] = []

    def failing_remote(**_kwargs: Any) -> dict[str, Any]:
        raise RuntimeError("boom GPU")

    with pytest.raises(RuntimeError, match="boom GPU"):
        campaign.run_campaign_job(
            db_path=db,
            timeout_s=300.0,
            execute_real=True,
            spend_limit_usd=0.0,
            credit_usd=30.0,
            destination=tmp_path / "out-failed",
            remote_executor=failing_remote,
            volume_cleaner=cleanup_calls.append,
        )
    assert len(cleanup_calls) == 1
    assert cleanup_calls[0].startswith("sci-ml-job-")
    registry = BudgetRegistry(db, budget_cap_usd=10.0)
    reservations = registry.list_reservations()
    assert len(reservations) == 1
    assert reservations[0].status == "failed"
    assert reservations[0].actual_cost_usd == 0.0
    assert registry.summary().active_count == 0
    assert not (tmp_path / "out-failed").exists()
    assert list(tmp_path.glob(".staging-*")) == []


def test_campaign_verification_failure_blocks_publish_and_cleans(tmp_path: Path) -> None:
    db = tmp_path / "budget.sqlite3"
    cleanup_calls: list[str] = []

    def corrupt_remote(*, staging: Path, **_kwargs: Any) -> dict[str, Any]:
        _write_valid_bundle(staging)
        return {"manifest_sha256": "0" * 64, "actual_cost_usd": 0.05}

    with pytest.raises(campaign.CampaignVerificationError, match="Digest"):
        campaign.run_campaign_job(
            db_path=db,
            timeout_s=300.0,
            execute_real=True,
            spend_limit_usd=0.0,
            credit_usd=30.0,
            destination=tmp_path / "never",
            remote_executor=corrupt_remote,
            volume_cleaner=cleanup_calls.append,
        )
    assert len(cleanup_calls) == 1
    assert not (tmp_path / "never").exists()
    registry = BudgetRegistry(db, budget_cap_usd=10.0)
    reservation = registry.list_reservations()[0]
    assert reservation.status == "failed"
    assert reservation.actual_cost_usd == pytest.approx(0.05)


def test_campaign_rejects_concurrent_active_job_and_flock(tmp_path: Path) -> None:
    db = tmp_path / "budget.sqlite3"
    registry = BudgetRegistry(db, budget_cap_usd=10.0)
    active_job = registry.reserve("L4", 600.0)
    calls: list[str] = []
    with pytest.raises(campaign.ConcurrentCampaignError):
        campaign.run_campaign_job(
            db_path=db,
            timeout_s=300.0,
            execute_real=True,
            spend_limit_usd=0.0,
            credit_usd=30.0,
            destination=tmp_path / "blocked",
            remote_executor=lambda **_kwargs: {"actual_cost_usd": 0.0},
            volume_cleaner=calls.append,
        )
    assert calls == []
    assert registry.get_reservation(active_job).status == "reserved"

    with (
        campaign.RegistryLock(db),
        pytest.raises(campaign.ConcurrentCampaignError),
        campaign.RegistryLock(db),
    ):
        pass


# --- 2. pilot_b4.py / embed.py -------------------------------------------


def test_window_token_ids_uses_192_useful_tokens_and_pads_masks() -> None:
    tokens = list(range(385))
    windows = embed.window_token_ids(tokens)
    assert [len(window) for window in windows] == [192, 192, 1]
    assert windows[0] == list(range(192))
    assert windows[-1] == [384]
    assert embed.window_token_ids(tokens, max_windows=2) == windows[:2]
    assert embed.window_token_ids([]) == []
    with pytest.raises(embed.EmbedError):
        embed.window_token_ids([1, 2], window_tokens=0)
    padded, mask = embed.pad_window_batch([[1, 2, 3], [4]])
    assert padded == [[1, 2, 3], [4, 0, 0]]
    assert mask == [[1, 1, 1], [1, 0, 0]]
    assert embed.pad_window_batch([]) == ([], [])


def test_parity_cosine_check_accepts_close_and_rejects_nan_and_drift() -> None:
    reference = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
    candidate = [[0.9999, 0.001, 0.0], [0.0, 1.0, 0.0001]]
    report = embed.parity_cosine_check(reference, candidate)
    assert report.passed is True
    assert report.min_cosine >= 0.999
    assert report.rows == 2
    assert report.to_dict()["passed"] is True

    drifted = embed.parity_cosine_check(reference, [[0.2, 1.0, 0.0], [0.0, 1.0, 0.0]])
    assert drifted.passed is False
    assert drifted.min_cosine < 0.999

    with pytest.raises(embed.ParityCheckError):
        embed.parity_cosine_check(reference, [[float("nan"), 0.0, 0.0], [0.0, 1.0, 0.0]])
    with pytest.raises(embed.ParityCheckError):
        embed.parity_cosine_check(
            reference, [[1.0, float("inf"), 0.0], [0.0, 1.0, 0.0]]
        )


def test_b4_cosine_ranking_and_metrics_via_sci_bench() -> None:
    corpus = {
        "a": [1.0, 0.0, 0.0],
        "b": [0.0, 1.0, 0.0],
        "c": [0.7, 0.7, 0.0],
    }
    ranking = embed.cosine_ranking([1.0, 0.01, 0.0], corpus, k=3, exclude_id="a")
    assert [identifier for identifier, _score in ranking] == ["c", "b"]
    queries = [
        {
            "id": "q1",
            "vector": [1.0, 0.0, 0.0],
            "relevant": ["a"],
            "truncated": False,
        },
        {
            "id": "q2",
            "vector": [0.0, 1.0, 0.0],
            "relevant": ["b"],
            "truncated": True,
        },
    ]
    metrics = embed.evaluate_b4(queries, corpus, ks=(1, 2))
    assert metrics["recall_at_k"]["1"] == pytest.approx(1.0)
    assert metrics["mrr"] == pytest.approx(1.0)
    assert metrics["truncated_fraction"] == pytest.approx(0.5)
    assert pilot_b4.compute_b4_metrics(queries, corpus, ks=(1,))["recall_at_k"]["1"] == 1.0


def test_pilot_b4_dry_run_offline_budget_and_limits(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], monkeypatch: pytest.MonkeyPatch
) -> None:
    db = tmp_path / "pilot.sqlite3"

    def forbid_network(*args: object, **kwargs: object) -> None:
        raise AssertionError("aucun appel reseau autorise")

    monkeypatch.setattr(socket, "socket", forbid_network)
    monkeypatch.setattr(socket, "create_connection", forbid_network)
    code = pilot_b4.main(["--db", str(db), "--timeout-s", "1200"])
    assert code == 0
    plan = json.loads(capsys.readouterr().out)
    assert plan["mode"] == "dry_run"
    assert plan["gpu_profile"] == "L4"
    assert plan["timeout_s"] == 1200.0
    assert plan["reserved_cost_usd"] < 0.50
    assert plan["total_max_usd"] < 0.50
    assert plan["pilot_budget_usd"] == 0.50
    assert plan["model_id"] == embed.MODEL_ID
    assert plan["revision"] == embed.MODEL_REVISION
    assert plan["window_tokens"] == 192
    assert plan["batch_windows"] == 64
    assert plan["parity_min_cosine"] == 0.999
    assert plan["network_calls"] == 0
    assert plan["gpu_execution"] is False
    assert plan["image"]["python_version"] == "3.12"
    packages = " ".join(plan["image"]["pip_packages"])
    for package in (
        "torch",
        "transformers",
        "einops",
        "onnx",
        "numpy",
        "scipy",
        "huggingface_hub",
    ):
        assert package in packages
    registry = BudgetRegistry(db, budget_cap_usd=0.50)
    assert registry.summary().committed_usd == 0.0
    assert registry.list_reservations()[0].status == "cancelled"

    assert pilot_b4.main(["--db", str(db), "--timeout-s", "1201"]) == 1
    capsys.readouterr()
    assert pilot_b4.main(["--db", str(db), "--gpu", "L40S"]) == 1
    capsys.readouterr()


def test_pilot_benchmark_summary_and_pinned_revision_guard() -> None:
    good = pilot_b4.summarize_benchmark(
        n_vectors=100,
        n_tokens=2000,
        elapsed_s=10.0,
        transfer_s=1.5,
        peak_vram_mb=512.0,
        parity_report={"passed": True, "min_cosine": 0.9995},
    )
    assert good["vectors_per_s"] == pytest.approx(10.0)
    assert good["tokens_per_s"] == pytest.approx(200.0)
    assert good["within_pilot_budget"] is True
    assert good["parity_ok"] is True
    over = pilot_b4.summarize_benchmark(n_vectors=10, n_tokens=10, elapsed_s=3600.0)
    assert over["within_pilot_budget"] is False
    with pytest.raises(pilot_b4.PilotBudgetError):
        pilot_b4.validate_pilot_limits(timeout_s=1201.0)
    with pytest.raises(embed.EmbedError):
        embed.verify_model_revision("deadbeef")
    with pytest.raises(embed.EmbedError):
        embed.load_encoder(revision="deadbeef")


def test_phase4_modules_import_without_heavy_or_network_packages() -> None:
    proc = subprocess.run(
        [
            sys.executable,
            "-c",
            "import sys; import sci_ml_jobs.campaign, sci_ml_jobs.pilot_b4, "
            "sci_ml_jobs.embed, sci_ml_jobs.export, sci_ml_jobs.fit_blosum, "
            "sci_ml_jobs.train_pair, sci_ml_jobs.train_cost; "
            "forbidden = {'modal', 'torch', 'transformers', 'numpy', 'scipy', "
            "'onnx', 'onnxruntime'}; "
            "loaded = forbidden.intersection(sys.modules); "
            "assert not loaded, loaded",
        ],
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )
    assert proc.returncode == 0, proc.stderr


# --- 3. fit_blosum.py ------------------------------------------------------


TOKENS = (
    "py.operator.+",
    "py.operator.-",
    "py.load_global",
    "py.call",
    "py.branch",
    "py.literal",
)


def _blosum_records() -> list[dict[str, Any]]:
    return [
        {
            "split": "train",
            "label": "A",
            "family": "fam_pos_1",
            "columns": [
                (TOKENS[0], TOKENS[0]),
                (TOKENS[1], TOKENS[1]),
                (TOKENS[0], TOKENS[1]),
                (TOKENS[2], TOKENS[2]),
            ],
        },
        {
            "split": "train",
            "label": "B",
            "family": "fam_pos_2",
            "columns": [(TOKENS[0], TOKENS[0]), (TOKENS[1], TOKENS[1])],
        },
        {
            "split": "train",
            "label": "C",
            "family": "fam_pos_3",
            "columns": [(TOKENS[0], TOKENS[0]), (TOKENS[2], TOKENS[2])],
        },
        {
            "split": "train",
            "label": "D",
            "family": "fam_neg_1",
            "columns": [
                (TOKENS[0], TOKENS[3]),
                (TOKENS[1], TOKENS[4]),
                (TOKENS[2], TOKENS[5]),
                (TOKENS[3], TOKENS[3]),
            ],
        },
        {
            "split": "train",
            "label": "E",
            "family": "fam_neg_2",
            "columns": [
                (TOKENS[0], TOKENS[4]),
                (TOKENS[1], TOKENS[5]),
                (TOKENS[2], TOKENS[3]),
            ],
        },
        {
            "split": "validation",
            "label": "A",
            "columns": [
                (TOKENS[0], TOKENS[0]),
                (TOKENS[1], TOKENS[1]),
                (TOKENS[0], TOKENS[1]),
            ],
        },
        {
            "split": "validation",
            "label": "D",
            "columns": [
                (TOKENS[0], TOKENS[3]),
                (TOKENS[1], TOKENS[4]),
                (TOKENS[2], TOKENS[5]),
            ],
        },
    ]


def test_fit_blosum_lambda_selection_symmetry_and_export(tmp_path: Path) -> None:
    result = fit_blosum.fit_code_blosum(_blosum_records())
    assert result["lambda"] in (1, 10, 100)
    assert set(result["lambda_selection"]["candidates"]) == {"1", "10", "100"}
    chosen = result["lambda_selection"]["candidates"][str(result["lambda"])]
    for candidate in result["lambda_selection"]["candidates"].values():
        assert chosen["separation"] >= candidate["separation"] - 1e-9
    matrix = result["matrix"]
    assert len(matrix) == len(result["alphabet"])
    for row_index, row in enumerate(matrix):
        assert len(row) == len(result["alphabet"])
        for col_index, value in enumerate(row):
            assert isinstance(value, int)
            assert -12 <= value <= 12
            assert value == matrix[col_index][row_index]
    metrics = result["validation_metrics"]
    assert metrics["negative_mean"] < 0.0
    assert metrics["positive_mean"] > 0.0
    assert metrics["negative_expectation_ok"] is True
    assert result["blast_version"] == 1
    assert result["gap_open"] == 5
    assert result["gap_extend"] == 1
    assert result["x_drop"] == 12
    assert result["digest"] and len(result["digest"]) == 64
    assert fit_blosum.score_for_token_pair(result, TOKENS[0], TOKENS[0]) > 0
    assert fit_blosum.score_for_token_pair(result, TOKENS[0], TOKENS[3]) < 0
    target = tmp_path / "code_blosum.json"
    fit_blosum.write_code_blosum(result, target)
    written = json.loads(target.read_text(encoding="utf-8"))
    assert written["matrix"] == matrix
    assert written["lambda"] == result["lambda"]
    assert written["alphabet"] == result["alphabet"]
    assert written["validation_metrics"]["negative_expectation_ok"] is True


def test_fit_blosum_strictly_excludes_f_self_matches_and_non_train_splits() -> None:
    base_records = _blosum_records()
    base_counts = fit_blosum.collect_counts(base_records)
    polluting = list(base_records) + [
        {
            "split": "train",
            "label": "F",
            "family": "fam_f",
            "columns": [(TOKENS[0], TOKENS[0])] * 20 + [(TOKENS[1], TOKENS[1])] * 20,
        },
        {
            "split": "train",
            "label": "A",
            "family": "self",
            "columns": [(TOKENS[0], TOKENS[0])] * 10,
            "self_match": True,
        },
        {
            "split": "train",
            "label": "D",
            "family": "same_id",
            "columns": [(TOKENS[0], TOKENS[3])] * 10,
            "left_id": "x",
            "right_id": "x",
        },
        {
            "split": "test",
            "label": "A",
            "family": "test_leak",
            "columns": [(TOKENS[0], TOKENS[0])] * 30,
        },
        {
            "split": "validation",
            "label": "A",
            "family": "val_leak",
            "columns": [(TOKENS[0], TOKENS[0])] * 30,
        },
    ]
    polluted_counts = fit_blosum.collect_counts(polluting)
    assert polluted_counts["positive"] == base_counts["positive"]
    assert polluted_counts["negative"] == base_counts["negative"]
    assert polluted_counts["stats"]["skipped_F"] == 1
    assert polluted_counts["stats"]["skipped_self"] == 2
    assert polluted_counts["stats"]["skipped_non_train"] == (
        base_counts["stats"]["skipped_non_train"] + 2
    )

    base_result = fit_blosum.fit_code_blosum(base_records)
    polluted_result = fit_blosum.fit_code_blosum(
        [
            *base_records,
            polluting[len(base_records)],
            polluting[len(base_records) + 1],
            polluting[len(base_records) + 2],
            polluting[len(base_records) + 3],
        ]
    )
    assert polluted_result["matrix"] == base_result["matrix"]
    assert polluted_result["lambda"] == base_result["lambda"]
    assert polluted_result["seed"] == 42


def test_fit_blosum_family_weight_one_and_export_negative_guard(tmp_path: Path) -> None:
    records = [
        {
            "split": "train",
            "label": "A",
            "family": "same_family",
            "columns": [(TOKENS[0], TOKENS[0])],
        },
        {
            "split": "train",
            "label": "B",
            "family": "same_family",
            "columns": [(TOKENS[0], TOKENS[0])],
        },
        {
            "split": "train",
            "label": "D",
            "family": "other_family",
            "columns": [(TOKENS[1], TOKENS[1])],
        },
        {
            "split": "validation",
            "label": "A",
            "columns": [(TOKENS[0], TOKENS[0])],
        },
        {
            "split": "validation",
            "label": "D",
            "columns": [(TOKENS[1], TOKENS[1])],
        },
    ]
    counts = fit_blosum.collect_counts(records)
    index0 = counts["alphabet"].index(TOKENS[0])
    index1 = counts["alphabet"].index(TOKENS[1])
    assert counts["positive"][index0][index0] == pytest.approx(1.0)
    assert counts["negative"][index1][index1] == pytest.approx(1.0)
    assert counts["stats"]["pairs_included"] == 3
    gap_columns = fit_blosum.collect_counts(
        [
            {
                "split": "train",
                "label": "A",
                "family": "g",
                "columns": [(TOKENS[0], "-"), (TOKENS[0], TOKENS[0])],
            }
        ]
    )
    assert gap_columns["positive"][index0][index0] == pytest.approx(1.0)

    result = fit_blosum.fit_code_blosum(_blosum_records())
    broken = json.loads(json.dumps(result))
    broken["validation_metrics"]["negative_expectation_ok"] = False
    with pytest.raises(fit_blosum.NegativeExpectationError):
        fit_blosum.write_code_blosum(broken, tmp_path / "refused.json")


# --- 4. train_pair.py ------------------------------------------------------


def test_pair_feature_extraction_328_layout_and_normalization() -> None:
    proj_left = [0.5] * 128
    proj_right = [0.25] * 128
    maxsim = [float(value) for value in range(8)]
    blast = [float(value) / 10.0 for value in range(16)]
    ir = [0.2] * 24
    quality = [0.0] * 24
    quality[2] = 0.3
    quality[6] = 0.6
    quality[10] = 0.9
    features = extract_pair_features(
        proj_left=proj_left,
        proj_right=proj_right,
        maxsim=maxsim,
        blast=blast,
        ir=ir,
        quality=quality,
    )
    assert len(features.x) == PAIR_FEATURE_DIM
    assert len(features.valid) == PAIR_FEATURE_DIM
    assert len(features.modalities) == 8
    assert features.x[0] == pytest.approx(0.25)
    assert features.x[128] == pytest.approx(0.125)
    assert features.x[256] == pytest.approx(0.0)
    assert features.x[257] == pytest.approx(1.0)
    assert features.x[264] == pytest.approx(0.0)
    assert features.x[265] == pytest.approx(0.1)
    assert features.x[280] == pytest.approx(0.2)
    assert features.x[304] == pytest.approx(0.0)
    assert features.x[306] == pytest.approx(0.3)
    assert all(mask == 1.0 for mask in features.valid)
    assert features.modalities == [1.0] * 8
    assert features.critical_unknown_fraction == pytest.approx((0.3 + 0.6 + 0.9) / 3.0)

    partial = extract_pair_features(blast=blast)
    assert partial.valid[0] == 0.0
    assert partial.valid[264] == 1.0
    assert partial.valid[304] == 0.0
    assert partial.modalities[0] == 0.0
    assert partial.modalities[2] == 1.0
    assert partial.modalities[6] == 0.0
    assert partial.critical_unknown_fraction == 0.0

    mean = [0.0] * PAIR_FEATURE_DIM
    std = [1.0] * PAIR_FEATURE_DIM
    mean[0] = 0.25
    std[0] = 0.5
    raw = [0.0] * PAIR_FEATURE_DIM
    raw[0] = 0.75
    raw[1] = 99.0
    valid = [1.0] * PAIR_FEATURE_DIM
    valid[1] = 0.0
    normalized = normalize_pair_features(raw, valid, mean, std)
    assert normalized[0] == pytest.approx(1.0)
    assert normalized[1] == 0.0
    with pytest.raises(ValueError):
        normalize_pair_features(raw, valid, mean, [0.0] * PAIR_FEATURE_DIM)

    fixture_path = Path(__file__).resolve().parents[2] / "fixtures/ml/valid/features.json"
    fixture = json.loads(fixture_path.read_text(encoding="utf-8"))
    assert train_pair.feature_names() == fixture["feature_names"]
    assert fixture["dimensions"] == train_pair.FEATURE_DIMENSIONS


def test_tiled_maxsim_matches_reference_and_empty_or_identity() -> None:
    rng = random.Random(42)
    left = [[rng.uniform(-1.0, 1.0) for _ in range(8)] for _ in range(40)]
    right = [[rng.uniform(-1.0, 1.0) for _ in range(8)] for _ in range(35)]
    tiled = tiled_maxsim(left, right, tile=32, dim=8)
    reference = reference_maxsim(left, right, dim=8)
    assert len(tiled) == 8
    for actual, expected in zip(tiled, reference, strict=True):
        assert actual == pytest.approx(expected, abs=1e-12)
    assert tiled_maxsim([], right, dim=8) == [0.0] * 8
    assert tiled_maxsim(left, [], dim=8) == [0.0] * 8
    basis = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0]]
    identity = tiled_maxsim(basis, basis, tile=32, dim=4)
    assert identity == pytest.approx([1.0] * 8)
    orthogonal = tiled_maxsim(
        basis, [[0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]], tile=32, dim=4
    )
    assert orthogonal == pytest.approx([0.0] * 8)


def _binary_nll(logits: list[float], labels: list[float], temperature: float) -> float:
    total = 0.0
    for logit, label in zip(logits, labels, strict=True):
        scaled = logit / temperature
        log_pos = -math.log1p(math.exp(-scaled)) if scaled >= 0 else (
            scaled - math.log1p(math.exp(scaled))
        )
        log_neg = -scaled + log_pos
        total -= label * log_pos + (1.0 - label) * log_neg
    return total / len(logits)


def test_temperature_scaling_reduces_nll_and_fits_both_heads() -> None:
    logits = [3.0, -3.0] * 40 + [3.0, -3.0, 3.0, -3.0, 3.0, -3.0, 3.0, -3.0]
    labels = [1.0, 0.0] * 40 + [0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0]
    before = _binary_nll(logits, labels, 1.0)
    temperature = fit_temperature(logits, labels)
    assert temperature > 0.0
    after = _binary_nll(logits, labels, temperature)
    assert after <= before + 1e-9
    assert temperature > 1.0

    records = [
        {
            "label": "A",
            "views": [(3.0, -3.0), (3.0, -3.0), (3.0, -3.0), (3.0, -3.0)],
        },
        {
            "label": "D",
            "views": [(-3.0, -3.0), (-3.0, -3.0), (-3.0, -3.0), (-3.0, -3.0)],
        },
        {
            "label": "F",
            "views": [(0.0, 4.0), (0.0, 4.0), (0.0, 4.0), (0.0, 4.0)],
        },
    ]
    fitted = fit_temperatures(records)
    assert fitted["temperature"] > 0.0
    assert fitted["temperature_f"] > 0.0
    assert math.isfinite(fitted["temperature"]) and math.isfinite(fitted["temperature_f"])


def test_monotone_projection_structural_guarantee_200_random_chains() -> None:
    rng = random.Random(20261216)
    for _ in range(200):
        views = [
            (rng.uniform(-8.0, 8.0), rng.uniform(-8.0, 8.0)) for _ in range(4)
        ]
        projection = project_monotone_r0_r3(views, temperature=1.1, temperature_f=0.9)
        assert projection.confidences[0] == 0.0
        assert projection.indeterminate[0] == 1.0
        for level in range(1, 4):
            assert projection.confidences[level] >= projection.confidences[level - 1] - 1e-12
            assert projection.indeterminate[level] <= projection.indeterminate[level - 1] + 1e-12
        assert all(0.0 <= value <= 1.0 for value in projection.confidences)
        assert all(0.0 <= value <= 1.0 for value in projection.indeterminate)
        assert all(0.0 <= value <= 1.0 for value in projection.p_by_level)
        assert 0.0 <= projection.p <= 1.0
        # Confiance calculee sur la chaine complete == max des vues R1..R3.
        for level in range(4):
            expected = max(
                [0.0]
                + [
                    abs(2.0 * projection.p_raw[index] - 1.0)
                    * (1.0 - projection.u_raw[index])
                    for index in range(1, level + 1)
                ]
            )
            assert projection.confidences[level] == pytest.approx(expected)
    contradiction = project_monotone_r0_r3(
        [(4.0, -4.0), (4.0, -4.0), (4.0, -4.0), (-4.0, -4.0)]
    )
    assert contradiction.contradiction is True
    assert contradiction.abstained is True
    assert contradiction.sign == 1
    assert contradiction.confidences[3] >= contradiction.confidences[0]
    r0_bias = project_monotone_r0_r3(
        [(-0.02, 0.04), (1.0, -1.0), (1.5, -1.5), (4.0, -2.0)]
    )
    assert r0_bias.contradiction is False
    assert r0_bias.sign == 1
    assert r0_bias.p_by_level[0] == 0.5
    assert r0_bias.p_by_level[3] > 0.8
    with pytest.raises(ValueError):
        project_monotone_r0_r3([(0.0, 0.0)] * 4, temperature=0.0)


def test_conformal_pair_quantiles_rank_monotonicity_and_audit() -> None:
    assert conformal_quantile([0.1, 0.2, 0.3, 0.4], alpha=0.25) == pytest.approx(0.4)
    assert conformal_quantile([0.1, 0.2, 0.3, 0.4], alpha=0.05) == 1.0
    assert conformal_quantile([], alpha=0.05) == 1.0

    calibration_records = []
    for index in range(40):
        label = "A" if index % 2 == 0 else "D"
        z = 3.0 if label == "A" else -3.0
        calibration_records.append(
            {"label": label, "views": [(z, -4.0)] * 4}
        )
    quantiles = conformal_pair_quantiles(
        calibration_records, temperature=1.0, temperature_f=1.0, alpha=0.05
    )
    assert len(quantiles) == 4
    assert all(0.0 <= value <= 1.0 for value in quantiles)
    assert quantiles[0] >= quantiles[1] >= quantiles[2] >= quantiles[3]

    audit_records = []
    for index in range(60):
        label = "B" if index % 2 == 0 else "E"
        z = 4.0 if label == "B" else -4.0
        audit_records.append(
            {
                "label": label,
                "views": [(z, -5.0)] * 4,
                "critical_unknown_fraction": 0.0,
            }
        )
    audit = train_pair.audit_pair_predictions(
        audit_records,
        temperature=1.0,
        temperature_f=1.0,
        q_pair_r0_r3=quantiles,
        alpha=0.05,
        max_ece=0.08,
    )
    assert audit["coverage"] >= 0.95
    assert audit["ece"] <= 0.08
    assert audit["monotone_violations"] == 0
    assert audit["confidence_increase_violations"] == 0
    assert audit["audit_passed"] is True

    failed = train_pair.audit_pair_predictions(
        audit_records,
        temperature=1.0,
        temperature_f=1.0,
        q_pair_r0_r3=[0.0, 0.0, 0.0, 0.0],
        alpha=0.05,
        max_ece=0.0,
    )
    assert failed["audit_passed"] is False
    assert failed["coverage_ok"] is False
    assert ece([1, 0], [0.9, 0.1]) is not None


def test_pair_multitask_loss_is_finite_and_weighted() -> None:
    records = [
        {
            "label": "A",
            "views": [(3.0, -4.0), (3.0, -4.0), (3.0, -4.0), (3.0, -4.0)],
        },
        {
            "label": "F",
            "views": [(-2.0, 3.0), (-2.0, 3.0), (-2.0, 3.0), (-2.0, 3.0)],
        },
    ]
    losses = pair_multitask_loss(records)
    assert losses["loss"] > 0.0
    assert losses["clone_bce"] >= 0.0
    assert losses["indeterminate_bce"] >= 0.0
    assert losses["monotone_penalty"] >= 0.0
    assert math.isfinite(losses["loss"])


# --- 5. train_cost.py ------------------------------------------------------


def test_cost_site_features_32_and_context_8_aligned_rust() -> None:
    site = train_cost.SiteCostInput(
        loop_factors=2,
        call_factors=3,
        loop_path_len=4,
        call_path_len=5,
        intrinsic_cpu={"constant_value": 3.0},
        amplified_cpu={"constant_value": 7.0},
        peak_extra_bytes={"constant_value": 8.0},
        cumulative_alloc_bytes={"constant_value": 0.0},
        output_bytes=None,
        loop_bounds_count=7,
        retained_peak=True,
        opaque_symbol="opaque",
        catalog_target="sort",
        optimality_gap_has_gain=True,
    )
    features, valid = train_cost.extract_site_features(site)
    assert len(features) == 32
    assert len(valid) == 32
    assert features[0] == pytest.approx(math.log1p(2))
    assert features[8] == pytest.approx(math.log1p(3))
    assert features[16] == pytest.approx(math.log1p(4))
    assert features[17] == pytest.approx(math.log1p(5))
    assert features[18] == pytest.approx(math.log1p(3))
    assert features[19] == pytest.approx(math.log1p(7))
    assert features[20] == pytest.approx(math.log1p(8))
    assert features[21] == 0.0
    assert features[22] == 0.0
    assert features[23] == 7.0
    assert features[24] == 0.0
    assert features[25] == 8.0
    assert features[26] == 1.0
    assert features[27] == 1.0
    assert features[28] == 0.0
    assert features[29] == 1.0
    assert features[30] == 1.0
    assert features[31] == 1.0
    assert valid[0] == 1.0 and valid[8] == 1.0
    assert all(value == 1.0 for value in valid)

    empty_features, empty_valid = train_cost.extract_site_features(
        train_cost.SiteCostInput()
    )
    assert empty_features[0] == 0.0
    assert empty_features[8] == 0.0
    assert empty_features[25] == 8.0
    assert empty_features[31] == 0.0
    assert empty_valid[0] == 0.0
    assert empty_valid[8] == 0.0
    assert all(empty_valid[index] == 1.0 for index in range(32) if index not in (0, 8))

    context, context_valid = train_cost.extract_context_features(site_count=5)
    assert context == [0.0, 0.0, 0.0, 5.0, 1.0, 1.0, 0.0, 1.0]
    assert context_valid == [0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0]
    empty_context, _ = train_cost.extract_context_features(site_count=0)
    assert empty_context[7] == 0.0


def test_cost_pool_site_hiddens_and_ordered_softplus_quantiles() -> None:
    hidden_a = [1.0] * 64
    hidden_b = [3.0] * 64
    chunk_a = [2.0] * 128
    chunk_b = [4.0] * 128
    pooled = train_cost.pool_site_hiddens([hidden_a, hidden_b], [chunk_a, chunk_b])
    assert len(pooled) == 256
    assert pooled[0:64] == [pytest.approx(2.0)] * 64
    assert pooled[64:128] == [pytest.approx(3.0)] * 64
    assert pooled[128:256] == [pytest.approx(3.0)] * 128
    assert train_cost.pool_site_hiddens([], None) == [0.0] * 256

    lower, median, upper = train_cost.ordered_quantiles(5.0, -2.0, 3.0)
    assert lower == pytest.approx(5.0 - train_cost.softplus(-2.0))
    assert median == 5.0
    assert upper == pytest.approx(5.0 + train_cost.softplus(3.0))
    assert lower <= median <= upper
    low_extreme = train_cost.ordered_quantiles(0.0, -1000.0, 100.0)
    assert low_extreme[0] == pytest.approx(0.0)
    assert low_extreme[2] >= 99.0
    assert train_cost.pinball_loss(1.0, 2.0, 0.9) == pytest.approx(0.9)
    assert train_cost.pinball_loss(2.0, 1.0, 0.1) == pytest.approx(0.9)


def test_conformal_cost_widening_q_cost_and_loss_heads() -> None:
    calibration = []
    for index in range(25):
        target_base = 1.0 if index < 24 else 2.0
        raw = []
        for _slot in range(5):
            raw.extend([1.0, -20.0, -20.0])
        calibration.append(
            {
                "targets": [target_base] * 5,
                "raw_quantiles": raw,
            }
        )
    q_cost = train_cost.conformal_cost_widening(calibration, alpha=0.05)
    assert len(q_cost) == 5
    assert all(value >= 0.0 for value in q_cost)
    assert all(value >= 1.0 - 1e-6 for value in q_cost)
    assert train_cost.conformal_quantile_value([0.0, 0.5, 1.0], alpha=0.05) == 1.0
    assert train_cost.conformal_quantile_value([0.0, 0.1, 0.2, 0.3], alpha=0.5) == (
        pytest.approx(0.2)
    )

    losses = train_cost.cost_multitask_loss(
        classes_logits=[0.1] * 14,
        class_targets=[0, 2],
        quantiles_raw=[0.0, 0.0, 0.0] * 5,
        quantile_targets=[0.5] * 5,
        flags_logits=[0.0, -1.0],
        flag_targets=[1.0, 0.0],
        teacher_probs=[[1.0 / 7.0] * 7, [1.0 / 7.0] * 7],
    )
    assert all(math.isfinite(value) for value in losses.values())
    assert losses["kl"] >= 0.0
    assert losses["ce"] >= 0.0
    assert losses["pinball"] > 0.0


def test_beta_bound_and_cost_audit_accepts_good_rejects_bad() -> None:
    assert train_cost.binomial_upper_bound(0, 59) <= 0.05
    assert train_cost.binomial_upper_bound(0, 59) == pytest.approx(
        1.0 - 0.05 ** (1.0 / 59.0), abs=1e-6
    )
    assert train_cost.binomial_upper_bound(5, 20) > 0.05
    assert train_cost.binomial_upper_bound(0, 0) == 1.0
    assert train_cost.binomial_upper_bound(5, 5) == 1.0
    assert train_cost.regularized_incomplete_beta(0.5, 2.0, 2.0) == pytest.approx(0.5)

    good_records = []
    for _ in range(100):
        good_records.append(
            {"is_optimal": True, "prob_already_optimal": 0.9, "uncertainty": 0.01}
        )
    for _ in range(20):
        good_records.append(
            {"is_optimal": False, "prob_already_optimal": 0.01, "uncertainty": 0.02}
        )
    good = train_cost.audit_cost_predictions(good_records)
    assert good["false_positive_rate"] == 0.0
    assert good["fpr_upper_bound"] <= 0.05
    assert good["recall_improvements"] == pytest.approx(1.0)
    assert good["audit_passed"] is True

    bad_optimal = [
        {"is_optimal": True, "prob_already_optimal": 0.01, "uncertainty": 0.01}
        for _ in range(10)
    ]
    bad_improvement = [
        {"is_optimal": False, "prob_already_optimal": 0.01, "uncertainty": 0.01}
        for _ in range(10)
    ]
    bad = train_cost.audit_cost_predictions(bad_optimal + bad_improvement)
    assert bad["false_positive_rate"] == 1.0
    assert bad["audit_passed"] is False

    low_recall = [
        {"is_optimal": True, "prob_already_optimal": 0.9, "uncertainty": 0.01}
        for _ in range(100)
    ] + [
        {
            "is_optimal": False,
            "prob_already_optimal": 0.01 if index < 5 else 0.9,
            "uncertainty": 0.01,
        }
        for index in range(20)
    ]
    recall_failed = train_cost.audit_cost_predictions(low_recall)
    assert recall_failed["recall_improvements"] == pytest.approx(0.25)
    assert recall_failed["audit_passed"] is False
    logit_audit = train_cost.audit_cost_predictions(
        [
            {"is_optimal": True, "flags_logits": [4.0, -4.0]},
            {"is_optimal": False, "flags_logits": [-4.0, -4.0]},
        ]
    )
    assert logit_audit["n_optimal"] == 1
    assert logit_audit["false_positives"] == 0


def test_cost_forward_matches_export_weights_and_flags() -> None:
    weights = export.default_weights(seed=3)
    pooled = [0.01 * ((index % 17) - 8) for index in range(256)]
    context = [0.1] * 8
    valid = [1.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 1.0]
    outputs = train_cost.cost_forward(pooled, context, valid, weights)
    assert len(outputs["classes"]) == 14
    assert len(outputs["quantiles"]) == 15
    assert len(outputs["flags"]) == 2
    assert all(math.isfinite(value) for value in outputs["classes"])
    site = [0.05 * (index % 5) for index in range(32)]
    hidden = train_cost.site_forward(site, [1.0] * 32, weights)
    assert len(hidden) == 64
    assert all(value >= 0.0 and math.isfinite(value) for value in hidden)


# --- 6. export.py ----------------------------------------------------------


def test_export_builds_complete_bundle_strictly_conforming_abi_v1(
    tmp_path: Path,
) -> None:
    bundle_dir = tmp_path / "bundle"
    weights = export.default_weights(seed=7)
    calibration = export.synthetic_calibration(seed=7)
    manifest = export.export_bundle(
        bundle_dir,
        weights,
        calibration,
        model_name="sci-test-v1",
        git_commit="test-commit",
        metrics={"ece": 0.0},
        created_at_utc="2026-12-15T00:00:00Z",
    )
    expected_files = set(export.REQUIRED_BUNDLE_FILES)
    actual_files = {path.name for path in bundle_dir.iterdir()}
    assert actual_files == expected_files | {"manifest.json"}
    assert set(manifest) == {
        "model_name",
        "artifact_type",
        "ir_version",
        "git_commit",
        "created_at_utc",
        "files",
        "metrics",
    }
    assert manifest["artifact_type"] == "onnx"
    assert manifest["ir_version"] == "1"
    assert manifest["model_name"] == "sci-test-v1"
    listed_paths = [entry["path"] for entry in manifest["files"]]
    assert listed_paths == sorted(expected_files)
    for entry in manifest["files"]:
        assert set(entry) == {"path", "sha256", "size_bytes"}
        payload = bundle_dir / entry["path"]
        assert entry["size_bytes"] == payload.stat().st_size
        assert entry["sha256"] == sha256_file(payload)
    assert verify_manifest(bundle_dir / "manifest.json", bundle_dir) == manifest

    for graph_name, abi in export.GRAPH_ABI.items():
        payload = (bundle_dir / graph_name).read_bytes()
        parsed = export.validate_onnx_contract(payload, graph_name)
        assert parsed["opsets"] == [("", 17)]
        assert [node["op_type"] for node in parsed["graph"]["nodes"]]
        assert all(
            node["op_type"] in export.ALLOWED_OPERATORS
            for node in parsed["graph"]["nodes"]
        )
        assert [
            (item["name"], item["shape"], item["elem_type"])
            for item in parsed["graph"]["inputs"]
        ] == [(name, tuple(shape), 1) for name, shape in abi["inputs"]]
        assert [
            (item["name"], item["shape"], item["elem_type"])
            for item in parsed["graph"]["outputs"]
        ] == [(name, tuple(shape), 1) for name, shape in abi["outputs"]]

    fixture_root = Path(__file__).resolve().parents[2] / "fixtures/ml/valid"
    features = json.loads((bundle_dir / "features.json").read_text(encoding="utf-8"))
    fixture_features = json.loads(
        (fixture_root / "features.json").read_text(encoding="utf-8")
    )
    assert features["version"] == "F1/1"
    assert features["dimensions"] == fixture_features["dimensions"]
    assert features["feature_names"] == fixture_features["feature_names"]
    assert len(features["feature_names"]) == 328
    assert len(features["mean"]) == 328
    assert len(features["std"]) == 328
    assert all(math.isfinite(value) for value in features["mean"])
    assert all(math.isfinite(value) and value > 0.0 for value in features["std"])

    calibration_payload = json.loads(
        (bundle_dir / "calibration.json").read_text(encoding="utf-8")
    )
    export.validate_calibration_payload(calibration_payload)
    fixture_calibration = json.loads(
        (fixture_root / "calibration.json").read_text(encoding="utf-8")
    )
    assert set(calibration_payload) == set(fixture_calibration)
    assert calibration_payload["abi"] == 1
    assert calibration_payload["opset"] == 17
    assert calibration_payload["normalizer_version"] == "N1/1"
    assert calibration_payload["blast_version"] == 1
    assert calibration_payload["cost_catalog"] == "sci-cost-catalog/1.0.0"
    assert len(calibration_payload["encoder_sha256"]) == 64
    assert len(calibration_payload["split_sha256"]) == 64
    assert calibration_payload["alpha"] == 0.05
    route = calibration_payload["routes"]["full-fp32"]
    assert set(route) == set(fixture_calibration["routes"]["full-fp32"])
    assert route["audit_passed"] is True


def test_export_onnx_graphs_execute_with_expected_shapes_and_parity(
    tmp_path: Path,
) -> None:
    bundle_dir = tmp_path / "bundle"
    weights = export.default_weights(seed=11)
    export.export_bundle(
        bundle_dir,
        weights,
        export.synthetic_calibration(seed=11),
        model_name="sci-parity-v1",
        git_commit="abc",
    )
    embedding = [0.001 * ((index % 31) - 15) for index in range(768)]
    project_out = export.run_onnx_graph(
        (bundle_dir / "project.onnx").read_bytes(), {"embedding": embedding}
    )["projected"]
    expected_project = train_cost.linear_forward(
        embedding,
        weights["project_weight"],
        weights["project_bias"],
        768,
        128,
    )
    assert len(project_out) == 128
    for actual, expected in zip(project_out, expected_project, strict=True):
        assert actual == pytest.approx(expected, abs=1e-5)

    site = [0.02 * ((index % 13) - 6) for index in range(32)]
    site_valid = [1.0 if index % 7 else 0.0 for index in range(32)]
    site_out = export.run_onnx_graph(
        (bundle_dir / "site.onnx").read_bytes(),
        {"site": site, "valid": site_valid},
    )["hidden"]
    expected_site = train_cost.site_forward(site, site_valid, weights)
    assert len(site_out) == 64
    for actual, expected in zip(site_out, expected_site, strict=True):
        assert actual == pytest.approx(expected, abs=1e-5)

    x = [0.01 * ((index % 29) - 14) for index in range(328)]
    valid = [1.0 if index % 5 else 0.0 for index in range(328)]
    modalities = [1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0]
    pair_out = export.run_onnx_graph(
        (bundle_dir / "pair.onnx").read_bytes(),
        {"x": x, "valid": valid, "modalities": modalities},
    )["logits"]
    features_in = [value * mask for value, mask in zip(x, valid, strict=True)] + modalities
    h1 = [
        max(0.0, value)
        for value in train_cost.linear_forward(
            features_in,
            weights["pair_fc1_weight"],
            weights["pair_fc1_bias"],
            336,
            128,
        )
    ]
    h2 = [
        max(0.0, value)
        for value in train_cost.linear_forward(
            h1, weights["pair_fc2_weight"], weights["pair_fc2_bias"], 128, 64
        )
    ]
    expected_pair = train_cost.linear_forward(
        h2, weights["pair_fc3_weight"], weights["pair_fc3_bias"], 64, 2
    )
    assert len(pair_out) == 2
    for actual, expected in zip(pair_out, expected_pair, strict=True):
        assert actual == pytest.approx(expected, abs=1e-5)

    pooled = [0.01 * ((index % 17) - 8) for index in range(256)]
    context = [0.1] * 8
    context_valid = [1.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 1.0]
    cost_outputs = export.run_onnx_graph(
        (bundle_dir / "cost.onnx").read_bytes(),
        {
            "pooled": pooled,
            "context": context,
            "valid": context_valid,
        },
    )
    expected_cost = train_cost.cost_forward(pooled, context, context_valid, weights)
    assert len(cost_outputs["classes"]) == 14
    assert len(cost_outputs["quantiles"]) == 15
    assert len(cost_outputs["flags"]) == 2
    for key in ("classes", "quantiles", "flags"):
        for actual, expected in zip(
            cost_outputs[key], expected_cost[key], strict=True
        ):
            assert actual == pytest.approx(expected, abs=1e-5)


def test_export_validation_rejects_invalid_calibration_features_and_onnx(
    tmp_path: Path,
) -> None:
    with pytest.raises(export.ExportError):
        export.build_features_json(std=[0.0] * 328)
    with pytest.raises(export.ExportError):
        export.build_features_json(mean=[0.0] * 10)
    with pytest.raises(export.ExportError):
        export.make_calibration(
            temperature=1.0,
            temperature_f=1.0,
            tau=0.0,
            max_f=0.2,
            q_pair_r0_r3=[1.0, 0.8, 0.3, 0.1],
            q_cost=[0.0] * 5,
            audit_passed=True,
            encoder_sha256="a" * 64,
            split_sha256="b" * 64,
        )
    with pytest.raises(export.ExportError):
        export.make_calibration(
            temperature=1.0,
            temperature_f=1.0,
            tau=0.9,
            max_f=0.2,
            q_pair_r0_r3=[1.0, 0.8, 0.3],
            q_cost=[0.0] * 5,
            audit_passed=True,
            encoder_sha256="a" * 64,
            split_sha256="b" * 64,
        )
    bad_weights = dict(export.default_weights(seed=1))
    del bad_weights["cost_flags_weight"]
    with pytest.raises(export.ExportError):
        export.build_graphs(bad_weights)
    bad_opset = export.build_onnx_model(
        graph_name="bad",
        nodes=[
            export._encode_node(
                "Gemm", "n", ["embedding", "W", "B"], ["projected"]
            )
        ],
        initializers=[
            export._encode_tensor_f32("W", (1, 1), [1.0]),
            export._encode_tensor_f32("B", (1, 1), [0.0]),
        ],
        inputs=[("embedding", (1, 1))],
        outputs=[("projected", (1, 1))],
        opset=16,
    )
    with pytest.raises(export.ExportError, match="opset"):
        export.validate_onnx_contract(bad_opset, "project.onnx", {
            "inputs": [("embedding", (1, 768))],
            "outputs": [("projected", (1, 128))],
        })


class _FakeArray:
    def __init__(self, nested: list[list[float]]) -> None:
        self._nested = nested
        self.shape = (len(nested), len(nested[0]) if nested else 0)

    def tolist(self) -> list[list[float]]:
        return [list(row) for row in self._nested]


def test_export_accepts_dotted_torch_like_transposed_weights_and_cli(
    tmp_path: Path,
) -> None:
    canonical = export.default_weights(seed=5)

    def transposed(key: str, rows: int, cols: int) -> _FakeArray:
        flat = canonical[key]
        matrix = [
            [flat[row * cols + col] for col in range(cols)] for row in range(rows)
        ]
        transpose = [[matrix[row][col] for row in range(rows)] for col in range(cols)]
        return _FakeArray(transpose)

    alias_weights: dict[str, Any] = {
        "project.weight": transposed("project_weight", 768, 128),
        "project.bias": _FakeArray([canonical["project_bias"]]),
        "pair.fc1.weight": transposed("pair_fc1_weight", 336, 128),
        "pair.fc1.bias": _FakeArray([canonical["pair_fc1_bias"]]),
        "pair.fc2.weight": transposed("pair_fc2_weight", 128, 64),
        "pair.fc2.bias": _FakeArray([canonical["pair_fc2_bias"]]),
        "pair.fc3.weight": transposed("pair_fc3_weight", 64, 2),
        "pair.fc3.bias": _FakeArray([canonical["pair_fc3_bias"]]),
        "site.fc1.weight": transposed("site_fc1_weight", 32, 64),
        "site.fc1.bias": _FakeArray([canonical["site_fc1_bias"]]),
        "cost.fc1.weight": transposed("cost_fc1_weight", 256, 32),
        "cost.fc1.bias": _FakeArray([canonical["cost_fc1_bias"]]),
        "cost.classes_a.weight": transposed("cost_classes_a_weight", 32, 14),
        "cost.classes_a.bias": _FakeArray([canonical["cost_classes_a_bias"]]),
        "cost.classes_b.weight": transposed("cost_classes_b_weight", 8, 14),
        "cost.classes_b.bias": _FakeArray([canonical["cost_classes_b_bias"]]),
        "cost.quantiles.weight": transposed("cost_quantiles_weight", 256, 15),
        "cost.quantiles.bias": _FakeArray([canonical["cost_quantiles_bias"]]),
        "cost.flags.weight": transposed("cost_flags_weight", 8, 2),
        "cost.flags.bias": _FakeArray([canonical["cost_flags_bias"]]),
    }
    normalized = export.normalize_weights(alias_weights)
    assert normalized["project_weight"] == pytest.approx(canonical["project_weight"])
    assert normalized["pair_fc1_weight"] == pytest.approx(canonical["pair_fc1_weight"])
    assert normalized["cost_quantiles_weight"] == pytest.approx(
        canonical["cost_quantiles_weight"]
    )
    out_dir = tmp_path / "cli-bundle"
    assert export.main(["--output-dir", str(out_dir), "--seed", "5"]) == 0
    assert (out_dir / "manifest.json").is_file()
    assert verify_manifest(out_dir / "manifest.json", out_dir)["artifact_type"] == "onnx"


def test_serialize_linear_param_matches_forward_and_onnx_gemm() -> None:
    canonical = export.default_weights(seed=7)

    def as_pt_linear_2d(key: str, in_f: int, out_f: int) -> _FakeArray:
        flat = canonical[key]
        pt_rows = [
            [flat[in_i * out_f + out_i] for in_i in range(in_f)]
            for out_i in range(out_f)
        ]
        return _FakeArray(pt_rows)

    class _FakeScalarTensor:
        def __init__(self, rows: list[list[float]] | list[float], ndim: int) -> None:
            self._rows = rows
            self.ndim = ndim

        def detach(self) -> _FakeScalarTensor:
            return self

        def cpu(self) -> _FakeScalarTensor:
            return self

        def transpose(self, dim0: int, dim1: int) -> _FakeScalarTensor:
            assert (dim0, dim1) == (0, 1) and self.ndim == 2
            rows = self._rows
            assert isinstance(rows[0], list)
            transposed = [
                [rows[r][c] for r in range(len(rows))]
                for c in range(len(rows[0]))
            ]
            return _FakeScalarTensor(transposed, 2)

        def contiguous(self) -> _FakeScalarTensor:
            return self

        def reshape(self, dim: int) -> _FakeScalarTensor:
            assert dim == -1
            if self.ndim == 2:
                flat = [val for row in self._rows for val in row]  # type: ignore[union-attr]
                return _FakeScalarTensor(flat, 1)
            return self

        def tolist(self) -> list[float] | list[list[float]]:
            return self._rows

    # Verify both pure nested-sequence fallback and Torch-like detach/transpose/reshape path.
    pair_pt_shapes = {
        "project_weight": (768, 128),
        "pair_fc1_weight": (336, 128),
        "pair_fc2_weight": (128, 64),
        "pair_fc3_weight": (64, 2),
        "site_fc1_weight": (32, 64),
        "cost_fc1_weight": (256, 32),
        "cost_classes_a_weight": (32, 14),
        "cost_classes_b_weight": (8, 14),
        "cost_quantiles_weight": (256, 15),
        "cost_flags_weight": (8, 2),
    }
    serialized: dict[str, list[float]] = {}
    for key, (in_f, out_f) in pair_pt_shapes.items():
        pt_rows = as_pt_linear_2d(key, in_f, out_f).tolist()
        via_seq = train_pair._serialize_linear_param(_FakeArray(pt_rows))
        via_torch_api = train_pair._serialize_linear_param(_FakeScalarTensor(pt_rows, 2))
        assert len(via_seq) == in_f * out_f
        assert via_seq == pytest.approx(canonical[key], abs=1e-6)
        assert via_torch_api == pytest.approx(canonical[key], abs=1e-6)
        serialized[key] = via_torch_api
    for key, values in canonical.items():
        if key not in pair_pt_shapes:
            bias_vec = train_pair._serialize_linear_param(_FakeScalarTensor(list(values), 1))
            assert len(bias_vec) == len(values)
            assert bias_vec == pytest.approx(values, abs=1e-6)
            serialized[key] = bias_vec

    # Compare pure Python forward functions vs ONNX reference evaluation for all 4 graphs.
    graphs = export.build_graphs(serialized)
    for graph_name, payload in graphs.items():
        export.validate_onnx_contract(payload, graph_name, export.GRAPH_ABI[graph_name])

    rng = random.Random(123)
    emb = [rng.uniform(-1.0, 1.0) for _ in range(768)]
    px = [rng.uniform(-1.0, 1.0) for _ in range(328)]
    pv = [1.0 if i % 3 else 0.0 for i in range(328)]
    pm = [1.0, 0.5, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0]
    sv = [rng.uniform(-1.0, 1.0) for _ in range(32)]
    sm = [1.0] * 32
    pooled = [rng.uniform(-1.0, 1.0) for _ in range(256)]
    ctx = [rng.uniform(-1.0, 1.0) for _ in range(8)]
    cvalid = [1.0, 0.0, 1.0, 1.0, 1.0, 0.0, 1.0, 1.0]

    py_logits = train_pair.pair_forward_logits(serialized, px, pv, pm)
    onnx_pair = export.run_onnx_graph(
        graphs["pair.onnx"], {"x": px, "valid": pv, "modalities": pm}
    )["logits"]
    assert py_logits == pytest.approx(onnx_pair, abs=1e-5)

    py_site = train_cost.site_forward(sv, sm, serialized)
    onnx_site = export.run_onnx_graph(
        graphs["site.onnx"], {"site": sv, "valid": sm}
    )["hidden"]
    assert py_site == pytest.approx(onnx_site, abs=1e-5)

    py_cost = train_cost.cost_forward(pooled, ctx, cvalid, serialized)
    onnx_cost = export.run_onnx_graph(
        graphs["cost.onnx"],
        {"pooled": pooled, "context": ctx, "valid": cvalid},
    )
    assert py_cost["classes"] == pytest.approx(onnx_cost["classes"], abs=1e-5)
    assert py_cost["quantiles"] == pytest.approx(onnx_cost["quantiles"], abs=1e-5)
    assert py_cost["flags"] == pytest.approx(onnx_cost["flags"], abs=1e-5)

    onnx_proj = export.run_onnx_graph(
        graphs["project.onnx"], {"embedding": emb}
    )["projected"]
    w_proj = serialized["project_weight"]
    b_proj = serialized["project_bias"]
    pt_proj = [
        sum(emb[i] * w_proj[i * 128 + j] for i in range(768)) + b_proj[j]
        for j in range(128)
    ]
    assert pt_proj == pytest.approx(onnx_proj, abs=1e-5)
