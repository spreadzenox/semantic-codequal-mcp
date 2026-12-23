from __future__ import annotations

import hashlib
import sqlite3
from pathlib import Path

import pytest

from sci_data.queue import (
    HostResourceGuard,
    HostResources,
    JobQueue,
    LeaseExpiredError,
    LeaseRejectedError,
    ProjectQuota,
    QueueValidationError,
)


class MutableClock:
    def __init__(self, value: float = 1000.0) -> None:
        self.value = value

    def __call__(self) -> float:
        return self.value


def healthy_guard(ram: float = 8.0, disk: float = 100.0) -> HostResourceGuard:
    return HostResourceGuard(
        probe=lambda: HostResources(available_ram_gb=ram, free_disk_gb=disk)
    )


def make_queue(tmp_path: Path, **kwargs: object) -> JobQueue:
    clock = kwargs.pop("clock", None)
    guard = kwargs.pop("host_guard", None) or healthy_guard()
    return JobQueue(
        tmp_path / "queue.sqlite3",
        host_guard=guard,
        clock=clock,  # type: ignore[arg-type]
        **kwargs,  # type: ignore[arg-type]
    )


def enqueue_sample(queue: JobQueue, suffix: str = "1", **kwargs: object) -> int:
    payload = {
        "step": "parse",
        "canonical_inputs_hash": f"inputs-{suffix}",
        "versions": {"frontend": "1", "ir": "2"},
        "params": {"normalize": "N1"},
        "seed": 7,
        "priority": 1,
    }
    payload.update(kwargs)
    return queue.enqueue(**payload)  # type: ignore[arg-type]


def test_schema_wal_foreign_keys_unique_logical_key(tmp_path: Path) -> None:
    queue = make_queue(tmp_path)
    db = tmp_path / "queue.sqlite3"
    assert db.is_file()
    conn = sqlite3.connect(db)
    try:
        tables = {
            row[0]
            for row in conn.execute(
                "SELECT name FROM sqlite_master WHERE type='table'"
            ).fetchall()
        }
        assert {"jobs", "attempts", "artifacts", "checkpoints", "metrics"} <= tables
        assert conn.execute("PRAGMA journal_mode").fetchone()[0].lower() == "wal"
    finally:
        conn.close()
    raw = queue._connect()
    try:
        assert raw.execute("PRAGMA foreign_keys").fetchone()[0] == 1
        assert raw.execute("PRAGMA busy_timeout").fetchone()[0] == 5000
        with pytest.raises(sqlite3.IntegrityError):
            raw.execute(
                "INSERT INTO attempts (job_id, attempt_number, attempt_token, status, started_at) "
                "VALUES (9999, 1, 'tok', 'running', 0.0)"
            )
    finally:
        raw.close()

    first = enqueue_sample(queue, versions={"ir": "2", "frontend": "1"})
    same = enqueue_sample(queue, versions={"frontend": "1", "ir": "2"})
    assert first == same
    assert len(queue.list_jobs()) == 1
    other_seed = enqueue_sample(queue, seed=8)
    other_params = enqueue_sample(queue, params={"normalize": "N2"})
    assert len({first, other_seed, other_params}) == 3
    with pytest.raises(QueueValidationError):
        enqueue_sample(queue, suffix="priority", priority=4)
    with pytest.raises(QueueValidationError):
        enqueue_sample(queue, suffix="empty", step="  ")
    with pytest.raises(QueueValidationError):
        enqueue_sample(queue, suffix="bool", seed=True)


def test_atomic_reservation_orders_by_priority_created_at_id(tmp_path: Path) -> None:
    clock = MutableClock(100.0)
    queue = make_queue(tmp_path, clock=clock)
    low = enqueue_sample(queue, "low", priority=3, now=100.0)
    high_late = enqueue_sample(queue, "high-late", priority=0, now=102.0)
    high_early = enqueue_sample(queue, "high-early", priority=0, now=101.0)
    medium = enqueue_sample(queue, "medium", priority=2, now=100.0)
    waiting = enqueue_sample(queue, "waiting", priority=3, now=103.0)
    lease1 = queue.reserve_next(worker="w1")
    lease2 = queue.reserve_next(worker="w2")
    lease3 = queue.reserve_next(worker="w3")
    lease4 = queue.reserve_next(worker="w4")
    assert lease1 is not None and lease2 is not None
    assert lease3 is not None and lease4 is not None
    assert [lease1.job_id, lease2.job_id, lease3.job_id, lease4.job_id] == [
        high_early,
        high_late,
        medium,
        low,
    ]
    assert queue.get_job(high_early).status == "running"
    assert queue.get_job(low).status == "running"
    assert queue.get_job(waiting).status == "queued"
    lease5 = queue.reserve_next(worker="w5")
    assert lease5 is not None and lease5.job_id == waiting
    assert queue.reserve_next() is None
    assert queue.status_counts()["running"] == 5
    assert queue.status_counts()["queued"] == 0


def test_heartbeat_extends_lease_and_stale_publication_is_rejected(tmp_path: Path) -> None:
    clock = MutableClock(100.0)
    queue = make_queue(tmp_path, clock=clock)
    job_id = enqueue_sample(queue, "heartbeat")
    lease = queue.reserve_next(lease_seconds=10.0)
    assert lease is not None
    clock.value = 105.0
    renewed = queue.heartbeat(lease, extend_seconds=10.0)
    assert renewed.lease_until == pytest.approx(115.0)
    clock.value = 106.0
    with pytest.raises(QueueValidationError):
        queue.heartbeat(renewed, extend_seconds=0)
    clock.value = 116.0
    with pytest.raises(LeaseExpiredError):
        queue.heartbeat(renewed)
    with pytest.raises(LeaseExpiredError):
        queue.publish_result(renewed, b"late", filename="result.bin")
    assert queue.get_job(job_id).status == "running"
    assert queue.list_artifacts(job_id) == []
    job_dir = queue.artifacts_dir / str(job_id)
    assert not job_dir.exists() or not list(job_dir.iterdir())

    clock.value = 120.0
    recovered = queue.recover_expired_leases()
    assert [record.job_id for record in recovered] == [job_id]
    lease2 = queue.reserve_next(lease_seconds=10.0)
    assert lease2 is not None and lease2.attempt_token != lease.attempt_token
    with pytest.raises(LeaseRejectedError):
        queue.publish_result(lease, b"stale-token", filename="result.bin")
    assert queue.list_artifacts(job_id) == []
    artifact = queue.publish_result(lease2, b"fresh", filename="result.bin")
    assert artifact.sha256 == hashlib.sha256(b"fresh").hexdigest()
    assert Path(artifact.path).read_bytes() == b"fresh"
    assert queue.get_job(job_id).status == "done"
    with pytest.raises(LeaseRejectedError):
        queue.publish_result(lease2, b"duplicate", filename="result.bin")
    assert len(queue.list_artifacts(job_id)) == 1


def test_crash_recovery_requeues_without_loss_or_logical_duplicate(tmp_path: Path) -> None:
    clock = MutableClock(500.0)
    queue = make_queue(tmp_path, clock=clock)
    job_id = enqueue_sample(queue, "crash", max_attempts=2)
    lease = queue.reserve_next(lease_seconds=5.0)
    assert lease is not None
    checkpoint_id = queue.checkpoint(lease, cursor="batch-1", payload={"done": 3})
    assert checkpoint_id > 0
    clock.value = 504.0
    assert queue.recover_expired_leases() == []
    clock.value = 506.0
    recovered = queue.recover_expired_leases()
    assert len(recovered) == 1
    assert recovered[0].job_id == job_id
    assert recovered[0].new_status == "queued"
    assert recovered[0].attempt_number == 1
    job = queue.get_job(job_id)
    assert job is not None
    assert job.status == "queued"
    assert job.attempt_count == 1
    assert len(queue.list_jobs()) == 1
    assert enqueue_sample(queue, "crash", max_attempts=2) == job_id
    latest = queue.latest_checkpoint(job_id)
    assert latest is not None and latest.cursor == "batch-1"

    lease2 = queue.reserve_next(lease_seconds=5.0)
    assert lease2 is not None
    assert lease2.attempt_number == 2
    queue.publish_result(lease2, "done", filename="done.txt")
    assert queue.get_job(job_id).status == "done"
    attempts = queue.list_attempts(job_id)
    assert [attempt["status"] for attempt in attempts] == ["expired", "succeeded"]
    assert queue.status_counts()["done"] == 1


def test_recovery_marks_exhausted_job_failed(tmp_path: Path) -> None:
    clock = MutableClock(10.0)
    queue = make_queue(tmp_path, clock=clock)
    job_id = enqueue_sample(queue, "exhaust", max_attempts=1)
    lease = queue.reserve_next(lease_seconds=1.0)
    assert lease is not None
    clock.value = 12.0
    recovered = queue.recover_expired_leases()
    assert len(recovered) == 1
    assert recovered[0].new_status == "failed"
    assert queue.get_job(job_id).status == "failed"
    assert queue.reserve_next() is None


def test_fail_retry_backoff_max_attempts_and_quarantine(tmp_path: Path) -> None:
    clock = MutableClock(200.0)
    queue = make_queue(tmp_path, clock=clock)
    job_id = enqueue_sample(queue, "retry", max_attempts=2)
    lease = queue.reserve_next(lease_seconds=10.0)
    assert lease is not None
    with pytest.raises(LeaseRejectedError):
        queue.fail_attempt(
            lease, "boom", retryable=True, backoff_seconds=30.0, quarantine=True, now=211.0
        )
    # Lease is not expired at 200; test expiry rejection above used future now only.
    status = queue.fail_attempt(lease, "timeout infra", retryable=True, backoff_seconds=30.0)
    assert status == "retry_wait"
    assert queue.reserve_next(now=229.0) is None
    clock.value = 230.0
    lease2 = queue.reserve_next(lease_seconds=10.0)
    assert lease2 is not None
    assert lease2.attempt_number == 2
    status = queue.fail_attempt(lease2, "again", retryable=True, backoff_seconds=5.0)
    assert status == "failed"
    assert queue.get_job(job_id).status == "failed"
    assert queue.reserve_next() is None

    quarantined_id = enqueue_sample(queue, "quarantine", max_attempts=3)
    lease3 = queue.reserve_next(lease_seconds=10.0)
    assert lease3 is not None and lease3.job_id == quarantined_id
    assert queue.fail_attempt(lease3, "licence", quarantine=True) == "quarantined"
    assert queue.get_job(quarantined_id).status == "quarantined"


def test_publish_result_is_atomic_with_metrics_and_checkpoints(tmp_path: Path) -> None:
    clock = MutableClock(300.0)
    queue = make_queue(tmp_path, clock=clock)
    job_id = enqueue_sample(queue, "publish")
    lease = queue.reserve_next(lease_seconds=30.0)
    assert lease is not None
    checkpoint_id = queue.checkpoint(
        lease, cursor="cursor-1", state_hash="abc", payload={"batch": 1}
    )
    assert checkpoint_id > 0
    queue.record_metrics(lease, {"items": 12.5, "wall_s": 1.25})
    payload = b"deterministic result payload"
    artifact = queue.publish_result(
        lease,
        payload,
        filename="output.json",
        kind="result",
        metrics={"accuracy": 0.91},
    )
    assert artifact.size_bytes == len(payload)
    assert artifact.sha256 == hashlib.sha256(payload).hexdigest()
    assert Path(artifact.path).read_bytes() == payload
    assert artifact.path.startswith(str(queue.artifacts_dir))
    job = queue.get_job(job_id)
    assert job is not None and job.status == "done"
    assert job.attempt_token is None and job.lease_until is None
    metrics = {metric.name: metric.value for metric in queue.list_metrics(job_id)}
    assert metrics == pytest.approx({"items": 12.5, "wall_s": 1.25, "accuracy": 0.91})
    latest = queue.latest_checkpoint(job_id)
    assert latest is not None
    assert latest.cursor == "cursor-1" and latest.state_hash == "abc"
    assert queue.reconcile_orphan_artifacts() == []


def test_reconcile_orphan_artifacts_removes_unreferenced_files(tmp_path: Path) -> None:
    queue = make_queue(tmp_path)
    orphan_dir = queue.artifacts_dir / "999"
    orphan_dir.mkdir(parents=True)
    orphan = orphan_dir / "orphan.bin"
    orphan.write_bytes(b"orphan")
    tmp_file = orphan_dir / ".tmp-partial"
    tmp_file.write_bytes(b"partial")
    removed = queue.reconcile_orphan_artifacts()
    assert removed == [str(orphan)]
    assert not orphan.exists()
    assert tmp_file.exists()


def test_host_resource_guard_pauses_below_ram_and_disk_thresholds(tmp_path: Path) -> None:
    state = {"ram": 2.99, "disk": 100.0}
    guard = HostResourceGuard(
        probe=lambda: HostResources(state["ram"], state["disk"])
    )
    queue = make_queue(tmp_path, host_guard=guard)
    job_id = enqueue_sample(queue, "guard")
    assert queue.reserve_next() is None
    assert "RAM" in (queue.last_pause_reason or "")
    assert queue.get_job(job_id).status == "queued"

    state["ram"] = 3.0
    state["disk"] = 29.99
    assert queue.reserve_next() is None
    assert "Disque" in (queue.last_pause_reason or "")
    assert not guard.is_allowed()

    state["disk"] = 30.0
    lease = queue.reserve_next()
    assert lease is not None and lease.job_id == job_id
    assert queue.last_pause_reason is None
    exact_guard = HostResourceGuard(
        min_available_ram_gb=3.0,
        min_free_disk_gb=30.0,
        probe=lambda: HostResources(3.0, 30.0),
    )
    assert exact_guard.check().allowed is True


def test_project_quota_hysteresis_and_queue_integration(tmp_path: Path) -> None:
    quota = ProjectQuota()
    assert quota.check(1.6, 10.0).allowed is True
    paused = quota.check(1.7, 10.0)
    assert paused.allowed is False and paused.paused is True
    assert "RAM" in (paused.reason or "")
    # Hysteresis: still paused between resume (1.5) and pause (1.7).
    assert quota.check(1.55, 10.0).allowed is False
    assert quota.check(1.49, 10.0).allowed is True
    disk_paused = quota.check(1.0, 18.0)
    assert disk_paused.allowed is False
    assert quota.check(1.0, 17.0).allowed is False
    assert quota.check(1.0, 16.99).allowed is True
    hard = quota.check(2.1, 1.0)
    assert hard.allowed is False
    with pytest.raises(QueueValidationError):
        ProjectQuota(ram_limit_gb=1.0, ram_pause_gb=1.2)
    with pytest.raises(QueueValidationError):
        ProjectQuota(disk_resume_gb=19.0)

    queue = make_queue(tmp_path, quota=ProjectQuota())
    job_id = enqueue_sample(queue, "quota")
    decision = queue.set_project_usage(1.8, 1.0)
    assert decision.allowed is False
    assert queue.reserve_next() is None
    assert "RAM projet" in (queue.last_pause_reason or "")
    queue.set_project_usage(1.2, 1.0)
    lease = queue.reserve_next()
    assert lease is not None and lease.job_id == job_id
