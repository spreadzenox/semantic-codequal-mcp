"""File persistante SQLite WAL, leases, reprise et garde-fous ressources VPS.

Aucun appel reseau ou GPU. Toutes les transitions de jobs sont transactionnelles
et une tentative perimee ne peut jamais publier d'artefact ni terminer un job.
"""

from __future__ import annotations

import hashlib
import hmac
import json
import math
import os
import sqlite3
import time
import uuid
from collections.abc import Callable, Mapping
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any

JOB_STATES: tuple[str, ...] = (
    "queued",
    "running",
    "done",
    "retry_wait",
    "failed",
    "quarantined",
)
PRIORITY_MIN = 0
PRIORITY_MAX = 3
DEFAULT_LEASE_SECONDS = 60.0
DEFAULT_BUSY_TIMEOUT_MS = 5000
DEFAULT_MAX_ATTEMPTS = 3


class QueueError(Exception):
    """Erreur de base de la file."""


class QueueValidationError(QueueError):
    """Parametre invalide."""


class LeaseRejectedError(QueueError):
    """Tentative perimee ou jeton non courant."""


class StaleAttemptError(LeaseRejectedError):
    """Jeton de tentative different du jeton courant."""


class LeaseExpiredError(LeaseRejectedError):
    """Bail echoue: publication interdite."""


def _validate_finite_nonnegative(value: Any, name: str) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise QueueValidationError(f"{name} doit etre un nombre")
    number = float(value)
    if not math.isfinite(number) or number < 0:
        raise QueueValidationError(f"{name} doit etre fini et >= 0")
    return number


def _validate_positive(value: Any, name: str) -> float:
    number = _validate_finite_nonnegative(value, name)
    if number <= 0:
        raise QueueValidationError(f"{name} doit etre > 0")
    return number


def canonical_json(value: Any, name: str) -> str:
    """Serialise de facon stable les versions/parametres de la cle logique."""
    if isinstance(value, str):
        text = value.strip()
        if not text:
            raise QueueValidationError(f"{name} doit etre une chaine non vide")
        return text
    if isinstance(value, Mapping):
        if not value:
            return "{}"
        try:
            return json.dumps(
                value, sort_keys=True, separators=(",", ":"), ensure_ascii=False, allow_nan=False
            )
        except (TypeError, ValueError) as exc:
            raise QueueValidationError(f"{name} non serialisable en JSON: {exc}") from exc
    raise QueueValidationError(f"{name} doit etre une chaine ou un mapping JSON")


@dataclass(frozen=True)
class JobSpec:
    step: str
    canonical_inputs_hash: str
    versions: Any = "{}"
    params: Any = "{}"
    seed: int = 0
    priority: int = 1
    max_attempts: int = DEFAULT_MAX_ATTEMPTS

    def normalized(self) -> JobSpec:
        if not isinstance(self.step, str) or not self.step.strip():
            raise QueueValidationError("step doit etre une chaine non vide")
        if (
            not isinstance(self.canonical_inputs_hash, str)
            or not self.canonical_inputs_hash.strip()
        ):
            raise QueueValidationError("canonical_inputs_hash doit etre non vide")
        if isinstance(self.seed, bool) or not isinstance(self.seed, int):
            raise QueueValidationError("seed doit etre un entier")
        if isinstance(self.priority, bool) or not isinstance(self.priority, int):
            raise QueueValidationError("priority doit etre un entier")
        if not PRIORITY_MIN <= self.priority <= PRIORITY_MAX:
            raise QueueValidationError(
                f"priority doit etre dans [{PRIORITY_MIN}, {PRIORITY_MAX}]"
            )
        if isinstance(self.max_attempts, bool) or not isinstance(self.max_attempts, int):
            raise QueueValidationError("max_attempts doit etre un entier")
        if self.max_attempts < 1:
            raise QueueValidationError("max_attempts doit etre >= 1")
        return JobSpec(
            step=self.step.strip(),
            canonical_inputs_hash=self.canonical_inputs_hash.strip(),
            versions=canonical_json(self.versions, "versions"),
            params=canonical_json(self.params, "params"),
            seed=self.seed,
            priority=self.priority,
            max_attempts=self.max_attempts,
        )


@dataclass(frozen=True)
class Job:
    id: int
    step: str
    canonical_inputs_hash: str
    versions: str
    params: str
    seed: int
    priority: int
    status: str
    attempt_count: int
    max_attempts: int
    attempt_token: str | None
    lease_until: float | None
    available_at: float
    created_at: float
    updated_at: float
    last_error: str | None

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


@dataclass(frozen=True)
class Lease:
    job_id: int
    attempt_id: int
    attempt_token: str
    attempt_number: int
    lease_until: float
    worker: str | None = None

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


@dataclass(frozen=True)
class Artifact:
    id: int
    job_id: int
    attempt_id: int | None
    sha256: str
    path: str
    size_bytes: int
    kind: str
    created_at: float

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


@dataclass(frozen=True)
class Checkpoint:
    id: int
    job_id: int
    attempt_token: str
    cursor: str
    state_hash: str | None
    payload: str | None
    created_at: float

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


@dataclass(frozen=True)
class MetricRecord:
    id: int
    job_id: int | None
    step: str | None
    name: str
    value: float
    created_at: float

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


@dataclass(frozen=True)
class RecoveryRecord:
    job_id: int
    attempt_id: int | None
    attempt_token: str | None
    attempt_number: int
    new_status: str
    reason: str = "lease_expired"

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


@dataclass(frozen=True)
class HostResources:
    available_ram_gb: float
    free_disk_gb: float


@dataclass(frozen=True)
class GuardDecision:
    allowed: bool
    reason: str | None
    resources: HostResources | None = None


def read_host_resources(path: str | Path = "/") -> HostResources:
    """Lit MemAvailable (/proc/meminfo) et l'espace libre du systeme de fichiers."""
    available_ram_gb = 0.0
    meminfo = Path("/proc/meminfo")
    if meminfo.is_file():
        for line in meminfo.read_text(encoding="utf-8").splitlines():
            if line.startswith("MemAvailable:"):
                parts = line.split()
                if len(parts) >= 2:
                    try:
                        kib = float(parts[1])
                    except ValueError:
                        kib = 0.0
                    available_ram_gb = kib / (1024.0 * 1024.0)
                break
    stat = os.statvfs(path)
    free_disk_gb = (stat.f_bavail * stat.f_frsize) / (1024.0**3)
    return HostResources(available_ram_gb=available_ram_gb, free_disk_gb=free_disk_gb)


@dataclass
class HostResourceGuard:
    """Garde-fou hote: pause sous 3.0 Go de RAM disponible ou 30.0 Go libres."""

    min_available_ram_gb: float = 3.0
    min_free_disk_gb: float = 30.0
    probe: Callable[[], HostResources] | None = None

    def __post_init__(self) -> None:
        self.min_available_ram_gb = _validate_finite_nonnegative(
            self.min_available_ram_gb, "min_available_ram_gb"
        )
        self.min_free_disk_gb = _validate_finite_nonnegative(
            self.min_free_disk_gb, "min_free_disk_gb"
        )

    def resources(self) -> HostResources:
        if self.probe is not None:
            probe_result = self.probe()
            if not isinstance(probe_result, HostResources):
                raise QueueValidationError("probe doit retourner HostResources")
            return probe_result
        return read_host_resources()

    def check(self) -> GuardDecision:
        try:
            resources = self.resources()
        except OSError as exc:
            return GuardDecision(
                allowed=False,
                reason=f"HostResourceGuard: lecture ressources impossible: {exc}",
                resources=None,
            )
        reasons: list[str] = []
        if resources.available_ram_gb < self.min_available_ram_gb:
            reasons.append(
                "RAM disponible hote "
                f"{resources.available_ram_gb:.2f} Go < {self.min_available_ram_gb:.2f} Go"
            )
        if resources.free_disk_gb < self.min_free_disk_gb:
            reasons.append(
                "Disque libre hote "
                f"{resources.free_disk_gb:.2f} Go < {self.min_free_disk_gb:.2f} Go"
            )
        if reasons:
            return GuardDecision(
                allowed=False, reason="; ".join(reasons), resources=resources
            )
        return GuardDecision(allowed=True, reason=None, resources=resources)

    def is_allowed(self) -> bool:
        return self.check().allowed


@dataclass(frozen=True)
class QuotaDecision:
    allowed: bool
    paused: bool
    reason: str | None
    used_ram_gb: float
    used_disk_gb: float


@dataclass
class ProjectQuota:
    """Quota agrege projet avec hysteresis: pause 1.7 Go / 18 Go, reprise < 1.5 Go / 17 Go."""

    ram_limit_gb: float = 2.0
    disk_limit_gb: float = 20.0
    ram_pause_gb: float = 1.7
    disk_pause_gb: float = 18.0
    ram_resume_gb: float = 1.5
    disk_resume_gb: float = 17.0
    probe: Callable[[], tuple[float, float]] | None = None
    _paused: bool = False
    _used_ram_gb: float = 0.0
    _used_disk_gb: float = 0.0

    def __post_init__(self) -> None:
        self.ram_limit_gb = _validate_positive(self.ram_limit_gb, "ram_limit_gb")
        self.disk_limit_gb = _validate_positive(self.disk_limit_gb, "disk_limit_gb")
        self.ram_pause_gb = _validate_nonnegative_quota(self.ram_pause_gb, "ram_pause_gb")
        self.disk_pause_gb = _validate_nonnegative_quota(self.disk_pause_gb, "disk_pause_gb")
        self.ram_resume_gb = _validate_nonnegative_quota(self.ram_resume_gb, "ram_resume_gb")
        self.disk_resume_gb = _validate_nonnegative_quota(
            self.disk_resume_gb, "disk_resume_gb"
        )
        if not (self.ram_resume_gb <= self.ram_pause_gb <= self.ram_limit_gb):
            raise QueueValidationError(
                "Seuils RAM invalides: attendu resume <= pause <= limite"
            )
        if not (self.disk_resume_gb <= self.disk_pause_gb <= self.disk_limit_gb):
            raise QueueValidationError(
                "Seuils disque invalides: attendu resume <= pause <= limite"
            )

    def update_usage(self, used_ram_gb: float, used_disk_gb: float) -> None:
        self._used_ram_gb = _validate_finite_nonnegative(used_ram_gb, "used_ram_gb")
        self._used_disk_gb = _validate_finite_nonnegative(used_disk_gb, "used_disk_gb")

    def _read_usage(
        self, used_ram_gb: float | None, used_disk_gb: float | None
    ) -> tuple[float, float]:
        if used_ram_gb is not None or used_disk_gb is not None:
            if used_ram_gb is None or used_disk_gb is None:
                raise QueueValidationError("Fournir used_ram_gb et used_disk_gb ensemble")
            return (
                _validate_finite_nonnegative(used_ram_gb, "used_ram_gb"),
                _validate_finite_nonnegative(used_disk_gb, "used_disk_gb"),
            )
        if self.probe is not None:
            ram, disk = self.probe()
            return (
                _validate_finite_nonnegative(ram, "used_ram_gb"),
                _validate_finite_nonnegative(disk, "used_disk_gb"),
            )
        return self._used_ram_gb, self._used_disk_gb

    def check(
        self,
        used_ram_gb: float | None = None,
        used_disk_gb: float | None = None,
    ) -> QuotaDecision:
        ram, disk = self._read_usage(used_ram_gb, used_disk_gb)
        self._used_ram_gb = ram
        self._used_disk_gb = disk
        reasons: list[str] = []
        if not self._paused:
            if ram >= self.ram_pause_gb:
                reasons.append(
                    f"RAM projet {ram:.2f} Go >= seuil pause {self.ram_pause_gb:.2f} Go"
                )
            if disk >= self.disk_pause_gb:
                reasons.append(
                    f"Disque projet {disk:.2f} Go >= seuil pause {self.disk_pause_gb:.2f} Go"
                )
            if reasons:
                self._paused = True
        else:
            ram_ok = ram < self.ram_resume_gb
            disk_ok = disk < self.disk_resume_gb
            if ram_ok and disk_ok:
                self._paused = False
            else:
                if not ram_ok:
                    reasons.append(
                        f"RAM projet {ram:.2f} Go >= seuil reprise {self.ram_resume_gb:.2f} Go"
                    )
                if not disk_ok:
                    reasons.append(
                        f"Disque projet {disk:.2f} Go >= seuil reprise "
                        f"{self.disk_resume_gb:.2f} Go"
                    )
        if ram > self.ram_limit_gb:
            reasons.append(
                f"RAM projet {ram:.2f} Go > plafond {self.ram_limit_gb:.2f} Go"
            )
            self._paused = True
        if disk > self.disk_limit_gb:
            reasons.append(
                f"Disque projet {disk:.2f} Go > plafond {self.disk_limit_gb:.2f} Go"
            )
            self._paused = True
        if self._paused:
            reason = "; ".join(reasons) if reasons else "Quota projet en pause (hysteresis)"
            return QuotaDecision(
                allowed=False, paused=True, reason=reason, used_ram_gb=ram, used_disk_gb=disk
            )
        return QuotaDecision(
            allowed=True, paused=False, reason=None, used_ram_gb=ram, used_disk_gb=disk
        )

    @property
    def paused(self) -> bool:
        return self._paused


def _validate_nonnegative_quota(value: Any, name: str) -> float:
    return _validate_finite_nonnegative(value, name)


SCHEMA_SQL = """
CREATE TABLE IF NOT EXISTS jobs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    step TEXT NOT NULL,
    canonical_inputs_hash TEXT NOT NULL,
    versions TEXT NOT NULL,
    params TEXT NOT NULL,
    seed INTEGER NOT NULL,
    priority INTEGER NOT NULL CHECK (priority BETWEEN 0 AND 3),
    status TEXT NOT NULL CHECK (
        status IN ('queued', 'running', 'done', 'retry_wait', 'failed', 'quarantined')
    ),
    attempt_count INTEGER NOT NULL DEFAULT 0 CHECK (attempt_count >= 0),
    max_attempts INTEGER NOT NULL DEFAULT 3 CHECK (max_attempts >= 1),
    attempt_token TEXT,
    lease_until REAL,
    available_at REAL NOT NULL,
    created_at REAL NOT NULL,
    updated_at REAL NOT NULL,
    last_error TEXT,
    UNIQUE (step, canonical_inputs_hash, versions, params, seed)
);
CREATE INDEX IF NOT EXISTS idx_jobs_dispatch
    ON jobs (status, priority, created_at, id);
CREATE INDEX IF NOT EXISTS idx_jobs_lease
    ON jobs (status, lease_until);

CREATE TABLE IF NOT EXISTS attempts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    attempt_number INTEGER NOT NULL,
    attempt_token TEXT NOT NULL UNIQUE,
    status TEXT NOT NULL,
    worker TEXT,
    started_at REAL NOT NULL,
    heartbeat_at REAL,
    ended_at REAL,
    error TEXT,
    UNIQUE (job_id, attempt_number)
);
CREATE INDEX IF NOT EXISTS idx_attempts_job ON attempts (job_id, attempt_number);

CREATE TABLE IF NOT EXISTS artifacts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    attempt_id INTEGER REFERENCES attempts(id) ON DELETE SET NULL,
    sha256 TEXT NOT NULL,
    path TEXT NOT NULL,
    size_bytes INTEGER NOT NULL CHECK (size_bytes >= 0),
    kind TEXT NOT NULL DEFAULT 'result',
    created_at REAL NOT NULL,
    UNIQUE (job_id, sha256, path)
);
CREATE INDEX IF NOT EXISTS idx_artifacts_job ON artifacts (job_id);

CREATE TABLE IF NOT EXISTS checkpoints (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    attempt_token TEXT NOT NULL,
    cursor TEXT NOT NULL,
    state_hash TEXT,
    payload TEXT,
    created_at REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_checkpoints_job ON checkpoints (job_id, id);

CREATE TABLE IF NOT EXISTS metrics (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id INTEGER REFERENCES jobs(id) ON DELETE CASCADE,
    step TEXT,
    name TEXT NOT NULL,
    value REAL NOT NULL,
    created_at REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_metrics_job ON metrics (job_id);
"""


class JobQueue:
    """File SQLite WAL avec reservation atomique, leases et publication sure."""

    def __init__(
        self,
        db_path: str | Path,
        *,
        host_guard: HostResourceGuard | None = None,
        quota: ProjectQuota | None = None,
        clock: Callable[[], float] | None = None,
        artifacts_dir: str | Path | None = None,
        lease_seconds: float = DEFAULT_LEASE_SECONDS,
        busy_timeout_ms: int = DEFAULT_BUSY_TIMEOUT_MS,
    ) -> None:
        self.db_path = Path(db_path)
        self.db_path.parent.mkdir(parents=True, exist_ok=True)
        self.host_guard = host_guard if host_guard is not None else HostResourceGuard()
        self.quota = quota if quota is not None else ProjectQuota()
        self._clock = clock or time.time
        self.lease_seconds = _validate_positive(lease_seconds, "lease_seconds")
        if isinstance(busy_timeout_ms, bool) or not isinstance(busy_timeout_ms, int):
            raise QueueValidationError("busy_timeout_ms doit etre un entier")
        if busy_timeout_ms < 0:
            raise QueueValidationError("busy_timeout_ms doit etre >= 0")
        self.busy_timeout_ms = busy_timeout_ms
        self.artifacts_dir = (
            Path(artifacts_dir)
            if artifacts_dir is not None
            else self.db_path.parent / "artifacts"
        )
        self.artifacts_dir.mkdir(parents=True, exist_ok=True)
        self.last_pause_reason: str | None = None
        self._init_schema()

    def _now(self, now: float | None = None) -> float:
        value = self._clock() if now is None else now
        if isinstance(value, bool) or not isinstance(value, (int, float)):
            raise QueueValidationError("horloge invalide")
        number = float(value)
        if not math.isfinite(number):
            raise QueueValidationError("horloge non finie")
        return number

    def _connect(self) -> sqlite3.Connection:
        conn = sqlite3.connect(
            self.db_path,
            timeout=max(self.busy_timeout_ms / 1000.0, 0.001),
            isolation_level=None,
        )
        conn.row_factory = sqlite3.Row
        conn.execute("PRAGMA journal_mode=WAL")
        conn.execute(f"PRAGMA busy_timeout={self.busy_timeout_ms}")
        conn.execute("PRAGMA foreign_keys=ON")
        conn.execute("PRAGMA synchronous=NORMAL")
        return conn

    def _init_schema(self) -> None:
        conn = self._connect()
        try:
            conn.execute("BEGIN IMMEDIATE")
            for statement in SCHEMA_SQL.strip().split(";"):
                if statement.strip():
                    conn.execute(statement)
            conn.execute("COMMIT")
        except Exception:
            if conn.in_transaction:
                conn.execute("ROLLBACK")
            raise
        finally:
            conn.close()

    @staticmethod
    def _row_to_job(row: sqlite3.Row) -> Job:
        return Job(
            id=int(row["id"]),
            step=row["step"],
            canonical_inputs_hash=row["canonical_inputs_hash"],
            versions=row["versions"],
            params=row["params"],
            seed=int(row["seed"]),
            priority=int(row["priority"]),
            status=row["status"],
            attempt_count=int(row["attempt_count"]),
            max_attempts=int(row["max_attempts"]),
            attempt_token=row["attempt_token"],
            lease_until=None if row["lease_until"] is None else float(row["lease_until"]),
            available_at=float(row["available_at"]),
            created_at=float(row["created_at"]),
            updated_at=float(row["updated_at"]),
            last_error=row["last_error"],
        )

    @staticmethod
    def _row_to_lease(
        row: sqlite3.Row, attempt_id: int | None = None, worker: str | None = None
    ) -> Lease:
        return Lease(
            job_id=int(row["job_id"]),
            attempt_id=int(row["attempt_id"] if attempt_id is None else attempt_id),
            attempt_token=row["attempt_token"],
            attempt_number=int(row["attempt_number"]),
            lease_until=float(row["lease_until"]),
            worker=worker if worker is not None else row["worker"],
        )

    def enqueue_spec(self, spec: JobSpec, *, now: float | None = None) -> int:
        normalized = spec.normalized()
        current = self._now(now)
        conn = self._connect()
        try:
            conn.execute("BEGIN IMMEDIATE")
            conn.execute(
                """
                INSERT OR IGNORE INTO jobs (
                    step, canonical_inputs_hash, versions, params, seed, priority,
                    status, attempt_count, max_attempts, attempt_token, lease_until,
                    available_at, created_at, updated_at, last_error
                ) VALUES (?, ?, ?, ?, ?, ?, 'queued', 0, ?, NULL, NULL, ?, ?, ?, NULL)
                """,
                (
                    normalized.step,
                    normalized.canonical_inputs_hash,
                    normalized.versions,
                    normalized.params,
                    normalized.seed,
                    normalized.priority,
                    normalized.max_attempts,
                    current,
                    current,
                    current,
                ),
            )
            row = conn.execute(
                """
                SELECT id FROM jobs
                WHERE step = ? AND canonical_inputs_hash = ? AND versions = ?
                  AND params = ? AND seed = ?
                """,
                (
                    normalized.step,
                    normalized.canonical_inputs_hash,
                    normalized.versions,
                    normalized.params,
                    normalized.seed,
                ),
            ).fetchone()
            if row is None:
                raise QueueError("Insertion du job impossible")
            job_id = int(row["id"])
            conn.execute("COMMIT")
            return job_id
        except Exception:
            if conn.in_transaction:
                conn.execute("ROLLBACK")
            raise
        finally:
            conn.close()

    def enqueue(
        self,
        *,
        step: str,
        canonical_inputs_hash: str,
        versions: Any = "{}",
        params: Any = "{}",
        seed: int = 0,
        priority: int = 1,
        max_attempts: int = DEFAULT_MAX_ATTEMPTS,
        now: float | None = None,
    ) -> int:
        spec = JobSpec(
            step=step,
            canonical_inputs_hash=canonical_inputs_hash,
            versions=versions,
            params=params,
            seed=seed,
            priority=priority,
            max_attempts=max_attempts,
        )
        return self.enqueue_spec(spec, now=now)

    def get_job(self, job_id: int) -> Job | None:
        conn = self._connect()
        try:
            row = conn.execute("SELECT * FROM jobs WHERE id = ?", (job_id,)).fetchone()
        finally:
            conn.close()
        return None if row is None else self._row_to_job(row)

    def list_jobs(self) -> list[Job]:
        conn = self._connect()
        try:
            rows = conn.execute("SELECT * FROM jobs ORDER BY id").fetchall()
        finally:
            conn.close()
        return [self._row_to_job(row) for row in rows]

    def status_counts(self) -> dict[str, int]:
        conn = self._connect()
        try:
            rows = conn.execute(
                "SELECT status, COUNT(*) AS cnt FROM jobs GROUP BY status"
            ).fetchall()
        finally:
            conn.close()
        counts = {state: 0 for state in JOB_STATES}
        for row in rows:
            counts[row["status"]] = int(row["cnt"])
        return counts

    def set_project_usage(self, used_ram_gb: float, used_disk_gb: float) -> QuotaDecision:
        self.quota.update_usage(used_ram_gb, used_disk_gb)
        return self.quota.check()

    def pause_reason(self) -> str | None:
        guard_decision = self.host_guard.check()
        quota_decision = self.quota.check()
        reasons = [
            reason
            for reason in (guard_decision.reason, quota_decision.reason)
            if reason is not None
        ]
        if reasons:
            return "; ".join(reasons)
        return None

    def reserve_next(
        self,
        *,
        worker: str | None = None,
        lease_seconds: float | None = None,
        now: float | None = None,
    ) -> Lease | None:
        lease_s = (
            self.lease_seconds
            if lease_seconds is None
            else _validate_positive(lease_seconds, "lease_seconds")
        )
        guard_decision = self.host_guard.check()
        quota_decision = self.quota.check()
        reasons = [
            reason
            for reason in (guard_decision.reason, quota_decision.reason)
            if reason is not None
        ]
        if reasons:
            self.last_pause_reason = "; ".join(reasons)
            return None
        self.last_pause_reason = None
        current = self._now(now)
        conn = self._connect()
        try:
            conn.execute("BEGIN IMMEDIATE")
            row = conn.execute(
                """
                SELECT * FROM jobs
                WHERE status = 'queued'
                   OR (status = 'retry_wait' AND available_at <= ?)
                ORDER BY priority ASC, created_at ASC, id ASC
                LIMIT 1
                """,
                (current,),
            ).fetchone()
            if row is None:
                conn.execute("COMMIT")
                return None
            job_id = int(row["id"])
            next_attempt = int(row["attempt_count"]) + 1
            token = uuid.uuid4().hex
            lease_until = current + lease_s
            conn.execute(
                """
                UPDATE jobs
                SET status = 'running', attempt_count = ?, attempt_token = ?,
                    lease_until = ?, updated_at = ?, last_error = NULL
                WHERE id = ? AND status IN ('queued', 'retry_wait')
                """,
                (next_attempt, token, lease_until, current, job_id),
            )
            cursor = conn.execute(
                """
                INSERT INTO attempts (
                    job_id, attempt_number, attempt_token, status, worker,
                    started_at, heartbeat_at, ended_at, error
                ) VALUES (?, ?, ?, 'running', ?, ?, ?, NULL, NULL)
                """,
                (job_id, next_attempt, token, worker, current, current),
            )
            attempt_id = int(cursor.lastrowid)
            conn.execute("COMMIT")
            return Lease(
                job_id=job_id,
                attempt_id=attempt_id,
                attempt_token=token,
                attempt_number=next_attempt,
                lease_until=lease_until,
                worker=worker,
            )
        except Exception:
            if conn.in_transaction:
                conn.execute("ROLLBACK")
            raise
        finally:
            conn.close()

    def _require_active_lease(
        self,
        conn: sqlite3.Connection,
        lease: Lease,
        now: float,
    ) -> sqlite3.Row:
        row = conn.execute("SELECT * FROM jobs WHERE id = ?", (lease.job_id,)).fetchone()
        if row is None:
            raise StaleAttemptError(f"Job inconnu: {lease.job_id}")
        if row["status"] != "running":
            raise StaleAttemptError(
                f"Job {lease.job_id} n'est plus running (statut={row['status']})"
            )
        current_token = row["attempt_token"]
        if not isinstance(current_token, str) or not hmac.compare_digest(
            current_token, lease.attempt_token
        ):
            raise StaleAttemptError(
                f"Jeton de tentative perime pour job {lease.job_id}"
            )
        lease_until = row["lease_until"]
        if lease_until is None or float(lease_until) <= now:
            raise LeaseExpiredError(
                f"Bail expire pour job {lease.job_id} (lease_until={lease_until})"
            )
        return row

    def heartbeat(
        self,
        lease: Lease,
        *,
        extend_seconds: float | None = None,
        now: float | None = None,
    ) -> Lease:
        extension = (
            self.lease_seconds
            if extend_seconds is None
            else _validate_positive(extend_seconds, "extend_seconds")
        )
        current = self._now(now)
        conn = self._connect()
        try:
            conn.execute("BEGIN IMMEDIATE")
            row = self._require_active_lease(conn, lease, current)
            new_lease_until = current + extension
            conn.execute(
                "UPDATE jobs SET lease_until = ?, updated_at = ? WHERE id = ?",
                (new_lease_until, current, lease.job_id),
            )
            conn.execute(
                "UPDATE attempts SET heartbeat_at = ? WHERE attempt_token = ?",
                (current, lease.attempt_token),
            )
            conn.execute("COMMIT")
            return Lease(
                job_id=lease.job_id,
                attempt_id=lease.attempt_id,
                attempt_token=lease.attempt_token,
                attempt_number=int(row["attempt_count"]),
                lease_until=new_lease_until,
                worker=lease.worker,
            )
        except Exception:
            if conn.in_transaction:
                conn.execute("ROLLBACK")
            raise
        finally:
            conn.close()

    def checkpoint(
        self,
        lease: Lease,
        *,
        cursor: str | int,
        state_hash: str | None = None,
        payload: Mapping[str, Any] | str | None = None,
        now: float | None = None,
    ) -> int:
        current = self._now(now)
        cursor_text = str(cursor)
        if not cursor_text:
            raise QueueValidationError("cursor doit etre non vide")
        serialized_payload: str | None
        if payload is None:
            serialized_payload = None
        elif isinstance(payload, str):
            serialized_payload = payload
        elif isinstance(payload, Mapping):
            serialized_payload = json.dumps(
                payload, sort_keys=True, separators=(",", ":"), ensure_ascii=False
            )
        else:
            raise QueueValidationError("payload doit etre un mapping ou une chaine")
        conn = self._connect()
        try:
            conn.execute("BEGIN IMMEDIATE")
            row = self._require_active_lease(conn, lease, current)
            cursor_row = conn.execute(
                """
                INSERT INTO checkpoints (
                    job_id, attempt_token, cursor, state_hash, payload, created_at
                ) VALUES (?, ?, ?, ?, ?, ?)
                """,
                (
                    int(row["id"]),
                    lease.attempt_token,
                    cursor_text,
                    state_hash,
                    serialized_payload,
                    current,
                ),
            )
            checkpoint_id = int(cursor_row.lastrowid)
            conn.execute("COMMIT")
            return checkpoint_id
        except Exception:
            if conn.in_transaction:
                conn.execute("ROLLBACK")
            raise
        finally:
            conn.close()

    def latest_checkpoint(self, job_id: int) -> Checkpoint | None:
        conn = self._connect()
        try:
            row = conn.execute(
                "SELECT * FROM checkpoints WHERE job_id = ? ORDER BY id DESC LIMIT 1",
                (job_id,),
            ).fetchone()
        finally:
            conn.close()
        if row is None:
            return None
        return Checkpoint(
            id=int(row["id"]),
            job_id=int(row["job_id"]),
            attempt_token=row["attempt_token"],
            cursor=row["cursor"],
            state_hash=row["state_hash"],
            payload=row["payload"],
            created_at=float(row["created_at"]),
        )

    def _record_metrics_tx(
        self,
        conn: sqlite3.Connection,
        *,
        job_id: int,
        step: str,
        metrics: Mapping[str, float] | None,
        now: float,
    ) -> None:
        if metrics is None:
            return
        if not isinstance(metrics, Mapping):
            raise QueueValidationError("metrics doit etre un mapping")
        for name, value in sorted(metrics.items()):
            if not isinstance(name, str) or not name:
                raise QueueValidationError("Nom de metrique invalide")
            if isinstance(value, bool) or not isinstance(value, (int, float)):
                raise QueueValidationError(f"metrics[{name}] doit etre un nombre")
            number = float(value)
            if not math.isfinite(number):
                raise QueueValidationError(f"metrics[{name}] doit etre fini")
            conn.execute(
                """
                INSERT INTO metrics (job_id, step, name, value, created_at)
                VALUES (?, ?, ?, ?, ?)
                """,
                (job_id, step, name, number, now),
            )

    def record_metrics(
        self,
        lease: Lease,
        metrics: Mapping[str, float],
        *,
        now: float | None = None,
    ) -> None:
        current = self._now(now)
        conn = self._connect()
        try:
            conn.execute("BEGIN IMMEDIATE")
            row = self._require_active_lease(conn, lease, current)
            self._record_metrics_tx(
                conn,
                job_id=int(row["id"]),
                step=row["step"],
                metrics=metrics,
                now=current,
            )
            conn.execute("COMMIT")
        except Exception:
            if conn.in_transaction:
                conn.execute("ROLLBACK")
            raise
        finally:
            conn.close()

    def publish_result(
        self,
        lease: Lease,
        payload: bytes | str,
        *,
        filename: str = "result.bin",
        kind: str = "result",
        metrics: Mapping[str, float] | None = None,
        now: float | None = None,
    ) -> Artifact:
        """Ecrit un resultat temporaire verifie, publie atomiquement puis commit DB."""
        current = self._now(now)
        data = payload.encode("utf-8") if isinstance(payload, str) else bytes(payload)
        safe_name = Path(filename).name
        if not safe_name or safe_name in {".", ".."}:
            raise QueueValidationError("filename invalide")
        if not isinstance(kind, str) or not kind:
            raise QueueValidationError("kind doit etre non vide")
        digest = hashlib.sha256(data).hexdigest()
        job_dir = self.artifacts_dir / str(lease.job_id)
        target = job_dir / f"{digest}-{safe_name}"

        conn = self._connect()
        try:
            # Verification preliminaire: un bail deja expire ne doit rien ecrire.
            conn.execute("BEGIN IMMEDIATE")
            self._require_active_lease(conn, lease, current)
            conn.execute("COMMIT")
        except Exception:
            if conn.in_transaction:
                conn.execute("ROLLBACK")
            conn.close()
            raise
        conn.close()

        job_dir.mkdir(parents=True, exist_ok=True)
        tmp_path = job_dir / f".tmp-{uuid.uuid4().hex}-{safe_name}"
        existed_before = target.exists()
        try:
            with tmp_path.open("wb") as handle:
                handle.write(data)
                handle.flush()
                os.fsync(handle.fileno())
            verify_digest = hashlib.sha256(tmp_path.read_bytes()).hexdigest()
            if verify_digest != digest:
                raise QueueError("Digest du fichier temporaire divergent")
            os.replace(tmp_path, target)
        except Exception:
            if tmp_path.exists():
                tmp_path.unlink(missing_ok=True)
            raise

        conn = self._connect()
        try:
            conn.execute("BEGIN IMMEDIATE")
            row = self._require_active_lease(conn, lease, current)
            cursor = conn.execute(
                """
                INSERT INTO artifacts (
                    job_id, attempt_id, sha256, path, size_bytes, kind, created_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?)
                """,
                (
                    lease.job_id,
                    lease.attempt_id,
                    digest,
                    str(target),
                    len(data),
                    kind,
                    current,
                ),
            )
            artifact_id = int(cursor.lastrowid)
            self._record_metrics_tx(
                conn,
                job_id=int(row["id"]),
                step=row["step"],
                metrics=metrics,
                now=current,
            )
            conn.execute(
                """
                UPDATE jobs
                SET status = 'done', attempt_token = NULL, lease_until = NULL,
                    updated_at = ?, last_error = NULL
                WHERE id = ?
                """,
                (current, lease.job_id),
            )
            conn.execute(
                """
                UPDATE attempts
                SET status = 'succeeded', ended_at = ?, heartbeat_at = ?
                WHERE attempt_token = ?
                """,
                (current, current, lease.attempt_token),
            )
            conn.execute("COMMIT")
        except Exception:
            if conn.in_transaction:
                conn.execute("ROLLBACK")
            if not existed_before:
                target.unlink(missing_ok=True)
            raise
        finally:
            conn.close()
        return Artifact(
            id=artifact_id,
            job_id=lease.job_id,
            attempt_id=lease.attempt_id,
            sha256=digest,
            path=str(target),
            size_bytes=len(data),
            kind=kind,
            created_at=current,
        )

    def complete_job(
        self,
        lease: Lease,
        *,
        metrics: Mapping[str, float] | None = None,
        now: float | None = None,
    ) -> None:
        current = self._now(now)
        conn = self._connect()
        try:
            conn.execute("BEGIN IMMEDIATE")
            row = self._require_active_lease(conn, lease, current)
            self._record_metrics_tx(
                conn,
                job_id=int(row["id"]),
                step=row["step"],
                metrics=metrics,
                now=current,
            )
            conn.execute(
                """
                UPDATE jobs
                SET status = 'done', attempt_token = NULL, lease_until = NULL,
                    updated_at = ?, last_error = NULL
                WHERE id = ?
                """,
                (current, lease.job_id),
            )
            conn.execute(
                """
                UPDATE attempts
                SET status = 'succeeded', ended_at = ?, heartbeat_at = ?
                WHERE attempt_token = ?
                """,
                (current, current, lease.attempt_token),
            )
            conn.execute("COMMIT")
        except Exception:
            if conn.in_transaction:
                conn.execute("ROLLBACK")
            raise
        finally:
            conn.close()

    def fail_attempt(
        self,
        lease: Lease,
        error: str,
        *,
        retryable: bool = False,
        backoff_seconds: float = 0.0,
        quarantine: bool = False,
        now: float | None = None,
    ) -> str:
        """Enregistre l'echec d'une tentative et choisit l'etat suivant."""
        current = self._now(now)
        backoff = _validate_finite_nonnegative(backoff_seconds, "backoff_seconds")
        if not isinstance(error, str):
            raise QueueValidationError("error doit etre une chaine")
        conn = self._connect()
        try:
            conn.execute("BEGIN IMMEDIATE")
            row = self._require_active_lease(conn, lease, current)
            attempt_count = int(row["attempt_count"])
            max_attempts = int(row["max_attempts"])
            if quarantine:
                new_status = "quarantined"
                attempt_status = "quarantined"
            elif retryable and attempt_count < max_attempts:
                new_status = "retry_wait"
                attempt_status = "failed"
            else:
                new_status = "failed"
                attempt_status = "failed"
            available_at = current + backoff if new_status == "retry_wait" else current
            conn.execute(
                """
                UPDATE jobs
                SET status = ?, attempt_token = NULL, lease_until = NULL,
                    available_at = ?, updated_at = ?, last_error = ?
                WHERE id = ?
                """,
                (new_status, available_at, current, error, lease.job_id),
            )
            conn.execute(
                """
                UPDATE attempts
                SET status = ?, ended_at = ?, heartbeat_at = ?, error = ?
                WHERE attempt_token = ?
                """,
                (attempt_status, current, current, error, lease.attempt_token),
            )
            conn.execute("COMMIT")
            return new_status
        except Exception:
            if conn.in_transaction:
                conn.execute("ROLLBACK")
            raise
        finally:
            conn.close()

    def recover_expired_leases(self, *, now: float | None = None) -> list[RecoveryRecord]:
        """Remet les leases echues en file (ou failed) sans doublon logique."""
        current = self._now(now)
        conn = self._connect()
        recovered: list[RecoveryRecord] = []
        try:
            conn.execute("BEGIN IMMEDIATE")
            rows = conn.execute(
                """
                SELECT * FROM jobs
                WHERE status = 'running' AND lease_until IS NOT NULL AND lease_until <= ?
                ORDER BY id
                """,
                (current,),
            ).fetchall()
            for row in rows:
                job_id = int(row["id"])
                token = row["attempt_token"]
                attempt_row = conn.execute(
                    """
                    SELECT id, attempt_number FROM attempts
                    WHERE job_id = ? AND attempt_token = ?
                    """,
                    (job_id, token),
                ).fetchone()
                attempt_id = None if attempt_row is None else int(attempt_row["id"])
                attempt_number = (
                    int(attempt_row["attempt_number"])
                    if attempt_row is not None
                    else int(row["attempt_count"])
                )
                new_status = (
                    "queued"
                    if int(row["attempt_count"]) < int(row["max_attempts"])
                    else "failed"
                )
                if token is not None:
                    conn.execute(
                        """
                        UPDATE attempts
                        SET status = 'expired', ended_at = ?, error = 'lease_expired'
                        WHERE attempt_token = ?
                        """,
                        (current, token),
                    )
                conn.execute(
                    """
                    UPDATE jobs
                    SET status = ?, attempt_token = NULL, lease_until = NULL,
                        available_at = ?, updated_at = ?, last_error = 'lease_expired'
                    WHERE id = ?
                    """,
                    (new_status, current, current, job_id),
                )
                recovered.append(
                    RecoveryRecord(
                        job_id=job_id,
                        attempt_id=attempt_id,
                        attempt_token=token,
                        attempt_number=attempt_number,
                        new_status=new_status,
                    )
                )
            conn.execute("COMMIT")
        except Exception:
            if conn.in_transaction:
                conn.execute("ROLLBACK")
            raise
        finally:
            conn.close()
        return recovered

    def list_attempts(self, job_id: int) -> list[dict[str, Any]]:
        conn = self._connect()
        try:
            rows = conn.execute(
                "SELECT * FROM attempts WHERE job_id = ? ORDER BY attempt_number",
                (job_id,),
            ).fetchall()
        finally:
            conn.close()
        return [dict(row) for row in rows]

    def list_artifacts(self, job_id: int) -> list[Artifact]:
        conn = self._connect()
        try:
            rows = conn.execute(
                "SELECT * FROM artifacts WHERE job_id = ? ORDER BY id", (job_id,)
            ).fetchall()
        finally:
            conn.close()
        return [
            Artifact(
                id=int(row["id"]),
                job_id=int(row["job_id"]),
                attempt_id=None if row["attempt_id"] is None else int(row["attempt_id"]),
                sha256=row["sha256"],
                path=row["path"],
                size_bytes=int(row["size_bytes"]),
                kind=row["kind"],
                created_at=float(row["created_at"]),
            )
            for row in rows
        ]

    def list_metrics(self, job_id: int | None = None) -> list[MetricRecord]:
        conn = self._connect()
        try:
            if job_id is None:
                rows = conn.execute("SELECT * FROM metrics ORDER BY id").fetchall()
            else:
                rows = conn.execute(
                    "SELECT * FROM metrics WHERE job_id = ? ORDER BY id", (job_id,)
                ).fetchall()
        finally:
            conn.close()
        return [
            MetricRecord(
                id=int(row["id"]),
                job_id=None if row["job_id"] is None else int(row["job_id"]),
                step=row["step"],
                name=row["name"],
                value=float(row["value"]),
                created_at=float(row["created_at"]),
            )
            for row in rows
        ]

    def reconcile_orphan_artifacts(self) -> list[str]:
        """Retire les fichiers orphelins absents de la table artifacts (hors tmp)."""
        conn = self._connect()
        try:
            rows = conn.execute("SELECT path FROM artifacts").fetchall()
        finally:
            conn.close()
        referenced = {str(Path(row["path"]).resolve()) for row in rows}
        removed: list[str] = []
        if not self.artifacts_dir.exists():
            return removed
        for path in sorted(self.artifacts_dir.rglob("*")):
            if not path.is_file() or path.name.startswith(".tmp-"):
                continue
            if str(path.resolve()) not in referenced:
                path.unlink(missing_ok=True)
                removed.append(str(path))
        return removed

    def close(self) -> None:
        """Aucune connexion persistante n'est conservee; methode de compatibilite."""

    def __enter__(self) -> JobQueue:
        return self

    def __exit__(self, *exc_info: object) -> None:
        self.close()


PersistentQueue = JobQueue
SQLiteJobQueue = JobQueue
