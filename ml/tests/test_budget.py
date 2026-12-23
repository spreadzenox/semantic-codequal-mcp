from __future__ import annotations

from datetime import UTC, datetime, timedelta
from pathlib import Path

import pytest

from sci_ml_jobs.budget import (
    ALLOWED_GPU_PROFILES,
    GPU_HOURLY_RATES_USD,
    BudgetExceededError,
    BudgetRegistry,
    InvalidCostError,
    InvalidStateTransitionError,
    InvalidTimeoutError,
    ReservationNotFoundError,
    UnknownGpuProfileError,
)


def test_reserve_accepted_under_cap_and_estimates_cost(tmp_path: Path) -> None:
    db = tmp_path / "nested" / "budget.sqlite3"
    registry = BudgetRegistry(db, budget_cap_usd=10.0, margin_ratio=0.15, max_timeout_s=3600)
    job_id = registry.reserve("L4", 3600)

    reservation = registry.get_reservation(job_id)
    expected = round(GPU_HOURLY_RATES_USD["L4"] * 1.0 * 1.15, 6)
    assert reservation.status == "reserved"
    assert reservation.gpu_profile == "L4"
    assert reservation.reserved_cost_usd == pytest.approx(expected)
    assert reservation.actual_cost_usd is None
    assert db.is_file()

    summary = registry.summary()
    assert summary.active_count == 1
    assert summary.active_reserved_usd == pytest.approx(expected)
    assert summary.spent_usd == 0.0
    assert summary.remaining_usd == pytest.approx(10.0 - expected)


def test_gpu_profiles_are_strictly_allowlisted() -> None:
    assert frozenset({"L4", "L40S", "A100-80GB"}) == ALLOWED_GPU_PROFILES
    assert set(GPU_HOURLY_RATES_USD) == set(ALLOWED_GPU_PROFILES)


def test_unknown_or_non_allowlisted_gpu_refused(tmp_path: Path) -> None:
    registry = BudgetRegistry(tmp_path / "budget.sqlite3")
    for profile in ("H100", "L4 ", "l4", "", "A100"):
        with pytest.raises(UnknownGpuProfileError):
            registry.reserve(profile, 60)
    assert registry.list_reservations() == []


@pytest.mark.parametrize("timeout_s", [0, -1, 3600.01, 7200, float("nan"), float("inf")])
def test_timeout_out_of_bounds_refused(tmp_path: Path, timeout_s: float) -> None:
    registry = BudgetRegistry(tmp_path / "budget.sqlite3", max_timeout_s=3600)
    with pytest.raises(InvalidTimeoutError):
        registry.reserve("L4", timeout_s)
    assert registry.summary().active_count == 0


def test_timeout_wrong_type_refused(tmp_path: Path) -> None:
    registry = BudgetRegistry(tmp_path / "budget.sqlite3", max_timeout_s=3600)
    with pytest.raises(InvalidTimeoutError):
        registry.reserve("L4", True)  # type: ignore[arg-type]
    with pytest.raises(InvalidTimeoutError):
        registry.reserve("L4", "60")  # type: ignore[arg-type]


def test_budget_cap_refuses_when_active_reservations_exceed(tmp_path: Path) -> None:
    registry = BudgetRegistry(tmp_path / "budget.sqlite3", budget_cap_usd=3.0, margin_ratio=0.15)
    first = registry.reserve("L40S", 3600)  # ~2.47 USD with margin
    with pytest.raises(BudgetExceededError):
        registry.reserve("L40S", 3600)
    assert registry.summary().active_count == 1
    assert len(registry.list_reservations()) == 1
    assert registry.get_reservation(first).status == "reserved"


def test_budget_cap_counts_active_plus_spent(tmp_path: Path) -> None:
    registry = BudgetRegistry(tmp_path / "budget.sqlite3", budget_cap_usd=4.0, margin_ratio=0.0)
    job = registry.reserve("L40S", 3600)  # 2.149056
    registry.mark_running(job)
    registry.settle(job, 2.2, "succeeded")
    # Remaining 1.799944: another 1h L40S must be refused, 10 min L40S fits.
    with pytest.raises(BudgetExceededError):
        registry.reserve("L40S", 3600)
    short = registry.reserve("L40S", 600)
    summary = registry.summary()
    assert summary.spent_usd == pytest.approx(2.2)
    assert summary.active_reserved_usd == pytest.approx(
        round(GPU_HOURLY_RATES_USD["L40S"] * (600 / 3600), 6)
    )
    assert registry.get_reservation(short).status == "reserved"


def test_mark_running_settle_and_release_budget(tmp_path: Path) -> None:
    registry = BudgetRegistry(tmp_path / "budget.sqlite3", budget_cap_usd=1.0, margin_ratio=0.0)
    job = registry.reserve("L4", 1800)
    running = registry.mark_running(job)
    assert running.status == "running"
    assert running.started_at_utc is not None

    settled = registry.settle(job, 0.40, "failed")
    assert settled.status == "failed"
    assert settled.actual_cost_usd == pytest.approx(0.40)
    assert settled.settled_at_utc is not None
    summary = registry.summary()
    assert summary.active_count == 0
    assert summary.active_reserved_usd == 0.0
    assert summary.spent_usd == pytest.approx(0.40)
    # Budget freed from active reservation: 0.60 remains, so a new 0.45 job fits.
    new_job = registry.reserve("L4", 1800)
    assert registry.get_reservation(new_job).reserved_cost_usd == pytest.approx(0.449928)


def test_settle_rejects_invalid_transitions_cost_and_unknown_job(tmp_path: Path) -> None:
    registry = BudgetRegistry(tmp_path / "budget.sqlite3")
    job = registry.reserve("L4", 60)
    with pytest.raises(InvalidStateTransitionError):
        registry.settle(job, 0.0, "running")
    with pytest.raises(InvalidCostError):
        registry.settle(job, -0.01, "failed")
    with pytest.raises(InvalidCostError):
        registry.settle(job, float("nan"), "failed")
    with pytest.raises(ReservationNotFoundError):
        registry.settle("missing-job", 0.0, "failed")

    registry.settle(job, 0.0, "cancelled")
    with pytest.raises(InvalidStateTransitionError):
        registry.settle(job, 0.0, "succeeded")
    with pytest.raises(InvalidStateTransitionError):
        registry.mark_running(job)


def test_expire_stale_releases_expired_leases(tmp_path: Path) -> None:
    t0 = datetime(2026, 12, 15, 12, 0, 0, tzinfo=UTC)
    registry = BudgetRegistry(
        tmp_path / "budget.sqlite3",
        budget_cap_usd=1.0,
        margin_ratio=0.0,
        lease_grace_s=60,
        clock=lambda: t0,
    )
    job = registry.reserve("L4", 600)  # ~0.15 USD, lease expires at t0 + 660s
    assert registry.expire_stale(now=t0 + timedelta(seconds=659)) == []
    assert registry.summary().active_count == 1

    expired = registry.expire_stale(now=t0 + timedelta(seconds=661))
    assert expired == [job]
    record = registry.get_reservation(job)
    assert record.status == "expired"
    assert record.actual_cost_usd == 0.0
    summary = registry.summary()
    assert summary.active_count == 0
    assert summary.committed_usd == 0.0
    # The full budget is available again after lease release.
    assert registry.reserve("L4", 3600) != job
    assert registry.expire_stale(now=t0 + timedelta(days=3650)) != []


def test_registry_persists_across_instances(tmp_path: Path) -> None:
    db = tmp_path / "budget.sqlite3"
    first = BudgetRegistry(db, budget_cap_usd=5.0)
    job = first.reserve("A100-80GB", 120)
    second = BudgetRegistry(db, budget_cap_usd=5.0)
    record = second.get_reservation(job)
    assert record.status == "reserved"
    assert record.gpu_profile == "A100-80GB"
    assert second.summary().active_reserved_usd == pytest.approx(record.reserved_cost_usd)
