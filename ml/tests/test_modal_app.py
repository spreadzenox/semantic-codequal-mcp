from __future__ import annotations

import json
import os
import socket
import subprocess
import sys
from pathlib import Path

import pytest

from sci_ml_jobs import modal_app
from sci_ml_jobs.budget import BudgetRegistry


def test_dry_run_cli_offline_and_releases_budget(tmp_path: Path) -> None:
    db = tmp_path / "budget.sqlite3"
    env = {
        "PATH": os.environ.get("PATH", ""),
        "HOME": str(tmp_path / "empty-home"),
        "SCI_ML_BUDGET_DB": str(db),
        "PYTHONNOUSERSITE": "1",
    }
    (tmp_path / "empty-home").mkdir()
    proc = subprocess.run(
        [
            sys.executable,
            "-m",
            "sci_ml_jobs.modal_app",
            "--dry-run",
            "--gpu",
            "L4",
            "--timeout-s",
            "600",
            "--budget-cap",
            "10.0",
            "--db",
            str(db),
        ],
        capture_output=True,
        text=True,
        env=env,
        timeout=30,
        check=False,
    )
    assert proc.returncode == 0, proc.stderr
    plan = json.loads(proc.stdout)
    assert plan["mode"] == "dry_run"
    assert plan["gpu_profile"] == "L4"
    assert plan["timeout_s"] == 600.0
    assert plan["timeout_server_s"] == 600
    assert plan["reserved_cost_usd"] > 0
    assert plan["budget_cap_usd"] == 10.0
    assert plan["network_calls"] == 0
    assert plan["gpu_execution"] is False
    assert plan["reservation_released"] is True
    assert plan["actual_cost_usd"] == 0.0
    assert plan["temporary_volume"] == f"sci-ml-job-{plan['job_id']}"
    assert plan["cleanup_command"] == f"modal volume rm {plan['temporary_volume']} --yes"
    assert plan["budget_after"]["active_reserved_usd"] == 0.0
    assert plan["budget_after"]["spent_usd"] == 0.0
    assert plan["budget_after"]["active_count"] == 0

    registry = BudgetRegistry(db, budget_cap_usd=10.0)
    reservations = registry.list_reservations()
    assert len(reservations) == 1
    assert reservations[0].status == "cancelled"
    assert reservations[0].actual_cost_usd == 0.0
    assert registry.summary().committed_usd == 0.0


def test_dry_run_repeatable_without_budget_leak(tmp_path: Path) -> None:
    db = tmp_path / "budget.sqlite3"
    args = [
        "--dry-run",
        "--gpu",
        "L40S",
        "--timeout-s",
        "300",
        "--budget-cap",
        "3.0",
        "--db",
        str(db),
    ]
    for _ in range(3):
        assert modal_app.main(args) == 0
    registry = BudgetRegistry(db, budget_cap_usd=3.0)
    assert len(registry.list_reservations()) == 3
    assert registry.summary().committed_usd == 0.0


def test_dry_run_rejects_budget_cap_without_reservation(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    db = tmp_path / "budget.sqlite3"
    # L40S 3600s ~ 2.47 USD with 15% margin > 1.0 cap.
    code = modal_app.main(
        [
            "--dry-run",
            "--gpu",
            "L40S",
            "--timeout-s",
            "3600",
            "--budget-cap",
            "1.0",
            "--db",
            str(db),
        ]
    )
    assert code == 1
    captured = capsys.readouterr()
    payload = json.loads(captured.err)
    assert payload["error"] == "BudgetExceededError"
    assert captured.out == ""
    registry = BudgetRegistry(db, budget_cap_usd=1.0)
    assert registry.list_reservations() == []


def test_dry_run_rejects_unknown_gpu_and_timeout(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    db = tmp_path / "budget.sqlite3"
    assert modal_app.main(["--dry-run", "--gpu", "H100", "--db", str(db)]) == 1
    err = json.loads(capsys.readouterr().err)
    assert err["error"] == "UnknownGpuProfileError"

    assert (
        modal_app.main(
            ["--dry-run", "--gpu", "L4", "--timeout-s", "3601", "--db", str(db)]
        )
        == 1
    )
    err = json.loads(capsys.readouterr().err)
    assert err["error"] == "InvalidTimeoutError"
    assert BudgetRegistry(db).list_reservations() == []


def test_dry_run_makes_no_network_call(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    def forbid_socket(*args: object, **kwargs: object) -> None:
        raise AssertionError("Aucun appel reseau autorise pendant --dry-run")

    monkeypatch.setattr(socket, "socket", forbid_socket)
    monkeypatch.setattr(socket, "create_connection", forbid_socket)
    assert (
        modal_app.main(
            [
                "--dry-run",
                "--gpu",
                "A100-80GB",
                "--timeout-s",
                "120",
                "--db",
                str(tmp_path / "budget.sqlite3"),
            ]
        )
        == 0
    )


def test_without_dry_run_refuses_real_execution(tmp_path: Path) -> None:
    db = tmp_path / "budget.sqlite3"
    code = modal_app.main(["--gpu", "L4", "--db", str(db)])
    assert code == 2
    assert not db.exists()


def test_volume_name_and_cleanup_command_are_safe() -> None:
    name = modal_app.volume_name_for_job("ABC-123/xyz")
    assert name == "sci-ml-job-abc-123-xyz"
    assert modal_app.cleanup_command("job-1") == [
        "modal",
        "volume",
        "rm",
        "sci-ml-job-job-1",
        "--yes",
    ]
    with pytest.raises(ValueError):
        modal_app.volume_name_for_job("")
    with pytest.raises(ValueError):
        modal_app.cleanup_temporary_volume("production-data")
    with pytest.raises(ValueError):
        modal_app.cleanup_temporary_volume("sci-ml-job-bad name")
    with pytest.raises(ValueError):
        modal_app.define_remote_job_function("job-1", 99999)


def test_remote_image_spec_keeps_heavy_gpu_packages_remote() -> None:
    packages = modal_app.REMOTE_IMAGE_SPEC["pip_packages"]
    assert modal_app.REMOTE_IMAGE_SPEC["python_version"] == "3.13"
    assert any(p.startswith("torch") for p in packages)
    assert any(p.startswith("onnx") for p in packages)
    # L'import du module ne doit pas importer modal ni effectuer d'appel reseau.
    proc = subprocess.run(
        [
            sys.executable,
            "-c",
            "import sys; import sci_ml_jobs.modal_app; "
            "assert 'modal' not in sys.modules, sorted(m for m in sys.modules if 'modal' in m)",
        ],
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )
    assert proc.returncode == 0, proc.stderr
