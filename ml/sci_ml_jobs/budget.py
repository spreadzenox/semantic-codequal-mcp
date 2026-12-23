"""Registre SQLite local de reservations GPU et garde-fous budget fail-closed.

Aucun appel reseau n'est effectue ici. Le registre refuse par defaut tout ce qui
n'est pas explicitement allowliste ou qui depasserait le plafond configure.
"""

from __future__ import annotations

import math
import os
import sqlite3
import uuid
from collections.abc import Callable
from dataclasses import asdict, dataclass
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

# Tarifs horaires de reference Modal issus de
# docs/research/gpu-providers-comparison.md (section 4, 15 decembre 2026):
# GPU seul + 2 coeurs physiques CPU + 8 Gio RAM, tarifs publics Modal Starter.
#   L4        : 0.7416 + 2*0.0000131*3600 + 8*0.00000222*3600 = 0.899856 $/h
#   L40S      : 1.9908 + ...                                  = 2.149056 $/h
#   A100-80GB : 2.6892 + ...                                  = 2.847456 $/h
GPU_HOURLY_RATES_USD: dict[str, float] = {
    "L4": 0.899856,
    "L40S": 2.149056,
    "A100-80GB": 2.847456,
}
ALLOWED_GPU_PROFILES: frozenset[str] = frozenset(GPU_HOURLY_RATES_USD)

# Plafond conservateur par defaut (credits/depense reelle inclus).
DEFAULT_BUDGET_CAP_USD = 10.0
# Marge de securite pour stockage/startup/transfert (15 % par defaut).
DEFAULT_MARGIN_RATIO = 0.15
# Duree maximale stricte d'un job GPU (1 heure par defaut).
DEFAULT_MAX_TIMEOUT_S = 3600.0
# Grace ajoutee au bail avant expiration d'une reservation active.
DEFAULT_LEASE_GRACE_S = 300.0

ACTIVE_STATUSES: tuple[str, ...] = ("reserved", "running")
SETTLE_STATUSES: frozenset[str] = frozenset({"succeeded", "failed", "cancelled"})
TERMINAL_STATUSES: tuple[str, ...] = ("succeeded", "failed", "cancelled", "expired")

ENV_DB_PATH = "SCI_ML_BUDGET_DB"


class BudgetError(Exception):
    """Erreur de base du registre budget."""


class UnknownGpuProfileError(BudgetError):
    """Profil GPU absent de l'allowlist."""


class InvalidTimeoutError(BudgetError):
    """Timeout invalide ou hors Bornes."""


class InvalidCostError(BudgetError):
    """Cout ou marge invalide."""


class BudgetExceededError(BudgetError):
    """Reservation refusee car le plafond serait depasse."""


class ReservationNotFoundError(BudgetError):
    """Identifiant de job inconnu du registre."""


class InvalidStateTransitionError(BudgetError):
    """Transition d'etat interdite pour la reservation."""


def _utc_now() -> datetime:
    return datetime.now(UTC)


def _iso(dt: datetime) -> str:
    return dt.astimezone(UTC).isoformat(timespec="milliseconds").replace("+00:00", "Z")


def _parse_iso(value: str) -> datetime:
    return datetime.fromisoformat(value.replace("Z", "+00:00")).astimezone(UTC)


def _validate_finite_number(value: Any, name: str) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise InvalidCostError(f"{name} doit etre un nombre")
    number = float(value)
    if not math.isfinite(number):
        raise InvalidCostError(f"{name} doit etre fini")
    return number


@dataclass(frozen=True)
class Reservation:
    job_id: str
    gpu_profile: str
    timeout_s: float
    hourly_rate_usd: float
    margin_ratio: float
    reserved_cost_usd: float
    actual_cost_usd: float | None
    status: str
    created_at_utc: str
    updated_at_utc: str
    started_at_utc: str | None
    settled_at_utc: str | None
    lease_expires_at_utc: str

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


@dataclass(frozen=True)
class BudgetSummary:
    budget_cap_usd: float
    active_reserved_usd: float
    spent_usd: float
    committed_usd: float
    remaining_usd: float
    active_count: int

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


class BudgetRegistry:
    """Registre SQLite durable des reservations et depenses GPU (fail-closed)."""

    def __init__(
        self,
        db_path: str | Path | None = None,
        *,
        budget_cap_usd: float = DEFAULT_BUDGET_CAP_USD,
        margin_ratio: float = DEFAULT_MARGIN_RATIO,
        max_timeout_s: float = DEFAULT_MAX_TIMEOUT_S,
        lease_grace_s: float = DEFAULT_LEASE_GRACE_S,
        clock: Callable[[], datetime] | None = None,
    ) -> None:
        if db_path is None:
            db_path = os.environ.get(ENV_DB_PATH) or (
                Path.home() / ".local" / "share" / "sci-ml-jobs" / "budget.sqlite3"
            )
        self.db_path = Path(db_path)
        self.db_path.parent.mkdir(parents=True, exist_ok=True)
        self.budget_cap_usd = _validate_finite_number(budget_cap_usd, "budget_cap_usd")
        if self.budget_cap_usd < 0:
            raise InvalidCostError("budget_cap_usd doit etre >= 0")
        self.margin_ratio = _validate_finite_number(margin_ratio, "margin_ratio")
        if self.margin_ratio < 0:
            raise InvalidCostError("margin_ratio doit etre >= 0")
        self.max_timeout_s = _validate_finite_number(max_timeout_s, "max_timeout_s")
        if self.max_timeout_s <= 0:
            raise InvalidTimeoutError("max_timeout_s doit etre > 0")
        self.lease_grace_s = _validate_finite_number(lease_grace_s, "lease_grace_s")
        if self.lease_grace_s < 0:
            raise InvalidTimeoutError("lease_grace_s doit etre >= 0")
        self._clock = clock or _utc_now
        self._init_schema()

    def _connect(self) -> sqlite3.Connection:
        conn = sqlite3.connect(self.db_path, timeout=5.0, isolation_level=None)
        conn.row_factory = sqlite3.Row
        conn.execute("PRAGMA journal_mode=WAL")
        conn.execute("PRAGMA busy_timeout=5000")
        conn.execute("PRAGMA foreign_keys=ON")
        return conn

    def _init_schema(self) -> None:
        conn = self._connect()
        try:
            conn.execute("BEGIN IMMEDIATE")
            conn.execute(
                """
                CREATE TABLE IF NOT EXISTS reservations (
                    job_id TEXT PRIMARY KEY,
                    gpu_profile TEXT NOT NULL,
                    timeout_s REAL NOT NULL,
                    hourly_rate_usd REAL NOT NULL,
                    margin_ratio REAL NOT NULL,
                    reserved_cost_usd REAL NOT NULL,
                    actual_cost_usd REAL,
                    status TEXT NOT NULL,
                    created_at_utc TEXT NOT NULL,
                    updated_at_utc TEXT NOT NULL,
                    started_at_utc TEXT,
                    settled_at_utc TEXT,
                    lease_expires_at_utc TEXT NOT NULL
                )
                """
            )
            conn.execute(
                "CREATE INDEX IF NOT EXISTS idx_reservations_status "
                "ON reservations(status)"
            )
            conn.execute("COMMIT")
        except Exception:
            conn.execute("ROLLBACK")
            raise
        finally:
            conn.close()

    def _now(self, now: datetime | None = None) -> datetime:
        if now is not None:
            if now.tzinfo is None:
                return now.replace(tzinfo=UTC)
            return now.astimezone(UTC)
        current = self._clock()
        if current.tzinfo is None:
            return current.replace(tzinfo=UTC)
        return current.astimezone(UTC)

    def _row_to_reservation(self, row: sqlite3.Row) -> Reservation:
        return Reservation(
            job_id=row["job_id"],
            gpu_profile=row["gpu_profile"],
            timeout_s=float(row["timeout_s"]),
            hourly_rate_usd=float(row["hourly_rate_usd"]),
            margin_ratio=float(row["margin_ratio"]),
            reserved_cost_usd=float(row["reserved_cost_usd"]),
            actual_cost_usd=(
                None if row["actual_cost_usd"] is None else float(row["actual_cost_usd"])
            ),
            status=row["status"],
            created_at_utc=row["created_at_utc"],
            updated_at_utc=row["updated_at_utc"],
            started_at_utc=row["started_at_utc"],
            settled_at_utc=row["settled_at_utc"],
            lease_expires_at_utc=row["lease_expires_at_utc"],
        )

    def estimate_cost_usd(self, gpu_profile: str, timeout_s: float) -> float:
        """Estime le cout reserve (prix complet x duree + marge), sans ecrire."""
        self._validate_gpu_profile(gpu_profile)
        timeout = self._validate_timeout(timeout_s)
        hourly_rate = GPU_HOURLY_RATES_USD[gpu_profile]
        cost = hourly_rate * (timeout / 3600.0) * (1.0 + self.margin_ratio)
        return round(cost, 6)

    @staticmethod
    def _validate_gpu_profile(gpu_profile: Any) -> None:
        if not isinstance(gpu_profile, str) or gpu_profile not in ALLOWED_GPU_PROFILES:
            allowed = ", ".join(sorted(ALLOWED_GPU_PROFILES))
            raise UnknownGpuProfileError(
                f"Profil GPU {gpu_profile!r} non allowliste (autorises: {allowed})"
            )

    def _validate_timeout(self, timeout_s: Any) -> float:
        if isinstance(timeout_s, bool) or not isinstance(timeout_s, (int, float)):
            raise InvalidTimeoutError("timeout_s doit etre un nombre")
        timeout = float(timeout_s)
        if not math.isfinite(timeout):
            raise InvalidTimeoutError("timeout_s doit etre fini")
        if timeout <= 0:
            raise InvalidTimeoutError("timeout_s doit etre > 0")
        if timeout > self.max_timeout_s:
            raise InvalidTimeoutError(
                f"timeout_s={timeout} depasse max_timeout_s={self.max_timeout_s}"
            )
        return timeout

    def _totals(self, conn: sqlite3.Connection) -> tuple[float, float, int]:
        active_row = conn.execute(
            "SELECT COALESCE(SUM(reserved_cost_usd), 0.0) AS total, COUNT(*) AS cnt "
            "FROM reservations WHERE status IN ('reserved', 'running')"
        ).fetchone()
        spent_row = conn.execute(
            "SELECT COALESCE(SUM(actual_cost_usd), 0.0) AS total "
            "FROM reservations WHERE status IN ('succeeded', 'failed', 'cancelled', 'expired')"
        ).fetchone()
        return (
            float(active_row["total"]),
            float(spent_row["total"]),
            int(active_row["cnt"]),
        )

    def reserve(
        self,
        gpu_profile: str,
        timeout_s: float,
        *,
        now: datetime | None = None,
    ) -> str:
        """Reserve un job borne apres controle fail-closed du plafond."""
        self._validate_gpu_profile(gpu_profile)
        timeout = self._validate_timeout(timeout_s)
        hourly_rate = GPU_HOURLY_RATES_USD[gpu_profile]
        reserved_cost = round(
            hourly_rate * (timeout / 3600.0) * (1.0 + self.margin_ratio), 6
        )
        current = self._now(now)
        iso_now = _iso(current)
        lease_expires = _iso(current + timedelta(seconds=timeout + self.lease_grace_s))
        job_id = str(uuid.uuid4())

        conn = self._connect()
        try:
            conn.execute("BEGIN IMMEDIATE")
            active_total, spent_total, _ = self._totals(conn)
            projected = active_total + spent_total + reserved_cost
            if projected > self.budget_cap_usd + 1e-9:
                conn.execute("ROLLBACK")
                raise BudgetExceededError(
                    "Reservation refusee: cout reserve "
                    f"{reserved_cost:.6f} + actifs {active_total:.6f} + deja depense "
                    f"{spent_total:.6f} = {projected:.6f} > plafond "
                    f"{self.budget_cap_usd:.6f} USD"
                )
            conn.execute(
                """
                INSERT INTO reservations (
                    job_id, gpu_profile, timeout_s, hourly_rate_usd, margin_ratio,
                    reserved_cost_usd, actual_cost_usd, status, created_at_utc,
                    updated_at_utc, started_at_utc, settled_at_utc, lease_expires_at_utc
                ) VALUES (?, ?, ?, ?, ?, ?, NULL, 'reserved', ?, ?, NULL, NULL, ?)
                """,
                (
                    job_id,
                    gpu_profile,
                    timeout,
                    hourly_rate,
                    self.margin_ratio,
                    reserved_cost,
                    iso_now,
                    iso_now,
                    lease_expires,
                ),
            )
            conn.execute("COMMIT")
        except BudgetExceededError:
            raise
        except Exception:
            if conn.in_transaction:
                conn.execute("ROLLBACK")
            raise
        finally:
            conn.close()
        return job_id

    def mark_running(self, job_id: str, *, now: datetime | None = None) -> Reservation:
        """Passe une reservation 'reserved' en 'running' et renouvelle son bail."""
        current = self._now(now)
        conn = self._connect()
        try:
            conn.execute("BEGIN IMMEDIATE")
            row = conn.execute(
                "SELECT * FROM reservations WHERE job_id = ?", (job_id,)
            ).fetchone()
            if row is None:
                conn.execute("ROLLBACK")
                raise ReservationNotFoundError(f"Job inconnu: {job_id}")
            if row["status"] != "reserved":
                conn.execute("ROLLBACK")
                raise InvalidStateTransitionError(
                    f"Impossible de passer {job_id} de {row['status']} a running"
                )
            lease_expires = _iso(
                current + timedelta(seconds=float(row["timeout_s"]) + self.lease_grace_s)
            )
            conn.execute(
                "UPDATE reservations SET status = 'running', started_at_utc = ?, "
                "updated_at_utc = ?, lease_expires_at_utc = ? WHERE job_id = ?",
                (_iso(current), _iso(current), lease_expires, job_id),
            )
            updated = conn.execute(
                "SELECT * FROM reservations WHERE job_id = ?", (job_id,)
            ).fetchone()
            conn.execute("COMMIT")
        except BudgetError:
            raise
        except Exception:
            if conn.in_transaction:
                conn.execute("ROLLBACK")
            raise
        finally:
            conn.close()
        assert updated is not None
        return self._row_to_reservation(updated)

    def settle(
        self,
        job_id: str,
        actual_cost_usd: float,
        status: str,
        *,
        now: datetime | None = None,
    ) -> Reservation:
        """Solde un job actif avec son cout reel et libere sa reservation."""
        if status not in SETTLE_STATUSES:
            raise InvalidStateTransitionError(
                f"Statut de reglement invalide {status!r} "
                f"(attendu: {', '.join(sorted(SETTLE_STATUSES))})"
            )
        actual_cost = _validate_finite_number(actual_cost_usd, "actual_cost_usd")
        if actual_cost < 0:
            raise InvalidCostError("actual_cost_usd doit etre >= 0")
        current = self._now(now)
        conn = self._connect()
        try:
            conn.execute("BEGIN IMMEDIATE")
            row = conn.execute(
                "SELECT * FROM reservations WHERE job_id = ?", (job_id,)
            ).fetchone()
            if row is None:
                conn.execute("ROLLBACK")
                raise ReservationNotFoundError(f"Job inconnu: {job_id}")
            if row["status"] not in ACTIVE_STATUSES:
                conn.execute("ROLLBACK")
                raise InvalidStateTransitionError(
                    f"Job {job_id} deja terminal ({row['status']}), impossible de le regler"
                )
            conn.execute(
                "UPDATE reservations SET actual_cost_usd = ?, status = ?, "
                "updated_at_utc = ?, settled_at_utc = ? WHERE job_id = ?",
                (round(actual_cost, 6), status, _iso(current), _iso(current), job_id),
            )
            updated = conn.execute(
                "SELECT * FROM reservations WHERE job_id = ?", (job_id,)
            ).fetchone()
            conn.execute("COMMIT")
        except BudgetError:
            raise
        except Exception:
            if conn.in_transaction:
                conn.execute("ROLLBACK")
            raise
        finally:
            conn.close()
        assert updated is not None
        return self._row_to_reservation(updated)

    def expire_stale(self, *, now: datetime | None = None) -> list[str]:
        """Libere les reservations actives dont le bail est echoue."""
        current = self._now(now)
        iso_now = _iso(current)
        conn = self._connect()
        try:
            conn.execute("BEGIN IMMEDIATE")
            rows = conn.execute(
                "SELECT job_id FROM reservations "
                "WHERE status IN ('reserved', 'running') AND lease_expires_at_utc <= ? "
                "ORDER BY job_id",
                (iso_now,),
            ).fetchall()
            job_ids = [row["job_id"] for row in rows]
            for job_id in job_ids:
                # Aucun cout confirme pour un bail expire: on libere la reservation
                # et on enregistre un reglement nul (pas de depense inventee).
                conn.execute(
                    "UPDATE reservations SET status = 'expired', actual_cost_usd = 0.0, "
                    "updated_at_utc = ?, settled_at_utc = ? WHERE job_id = ?",
                    (iso_now, iso_now, job_id),
                )
            conn.execute("COMMIT")
        except Exception:
            if conn.in_transaction:
                conn.execute("ROLLBACK")
            raise
        finally:
            conn.close()
        return job_ids

    def get_reservation(self, job_id: str) -> Reservation:
        conn = self._connect()
        try:
            row = conn.execute(
                "SELECT * FROM reservations WHERE job_id = ?", (job_id,)
            ).fetchone()
        finally:
            conn.close()
        if row is None:
            raise ReservationNotFoundError(f"Job inconnu: {job_id}")
        return self._row_to_reservation(row)

    def list_reservations(self) -> list[Reservation]:
        conn = self._connect()
        try:
            rows = conn.execute(
                "SELECT * FROM reservations ORDER BY created_at_utc, job_id"
            ).fetchall()
        finally:
            conn.close()
        return [self._row_to_reservation(row) for row in rows]

    def summary(self) -> BudgetSummary:
        conn = self._connect()
        try:
            active_total, spent_total, active_count = self._totals(conn)
        finally:
            conn.close()
        committed = round(active_total + spent_total, 6)
        remaining = round(max(0.0, self.budget_cap_usd - committed), 6)
        return BudgetSummary(
            budget_cap_usd=self.budget_cap_usd,
            active_reserved_usd=round(active_total, 6),
            spent_usd=round(spent_total, 6),
            committed_usd=committed,
            remaining_usd=remaining,
            active_count=active_count,
        )
