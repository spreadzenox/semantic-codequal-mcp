"""Orchestrateur Modal fail-closed sous verrou unique et plafond budgetaire.

Par defaut le CLI tourne en ``--dry-run`` hors ligne (0 appel reseau, 0 $ GPU).
Le lancement reel exige ``--execute-real``, ``--spend-limit-usd 0`` et un
credit declare suffisant. Un seul lanceur et un seul conteneur L4 a la fois.
"""

from __future__ import annotations

import argparse
import contextlib
import fcntl
import json
import logging
import math
import os
import shutil
import sys
import tempfile
from collections.abc import Callable, Mapping, Sequence
from pathlib import Path
from typing import Any

from . import modal_app
from .budget import (
    DEFAULT_BUDGET_CAP_USD,
    DEFAULT_LEASE_GRACE_S,
    DEFAULT_MARGIN_RATIO,
    DEFAULT_MAX_TIMEOUT_S,
    ENV_DB_PATH,
    GPU_HOURLY_RATES_USD,
    BudgetError,
    BudgetExceededError,
    BudgetRegistry,
)
from .manifest import ManifestError, sha256_file, verify_manifest
from .modal_app import cleanup_command, volume_name_for_job

_ORIGINAL_CLEANUP = modal_app.cleanup_temporary_volume
cleanup_temporary_volume = _ORIGINAL_CLEANUP

LOGGER = logging.getLogger(__name__)

HARD_BUDGET_CAP_USD = 15.0
MAX_CONTAINERS = 1
REMOTE_RETRIES = 0
MIN_MARGIN_RATIO = 0.15
_HEX = set("0123456789abcdefABCDEF")


class CampaignError(Exception):
    """Erreur de base de l'orchestrateur de campagne."""


class GuardError(CampaignError):
    """Garde-fou budget/credit/Spend limit non satisfait."""


class ConcurrentCampaignError(CampaignError):
    """Un lanceur ou un conteneur actif existe deja."""


class CampaignVerificationError(CampaignError):
    """Echec de verification du manifeste ou de l'inventaire telecharge."""


class CleanupError(CampaignError):
    """Echec de suppression du volume temporaire Modal."""


def resolve_db_path(db_path: str | Path | None) -> Path:
    if db_path is None:
        configured = os.environ.get(ENV_DB_PATH)
        if configured:
            return Path(configured)
        return Path.home() / ".local" / "share" / "sci-ml-jobs" / "budget.sqlite3"
    return Path(db_path)


class RegistryLock:
    """Verrou exclusif non bloquant sur le registre SQLite via flock."""

    def __init__(self, db_path: str | Path | None = None) -> None:
        self.db_path = resolve_db_path(db_path)
        self.lock_path = Path(f"{self.db_path}.lock")
        self._handle: Any = None

    def __enter__(self) -> RegistryLock:
        self.lock_path.parent.mkdir(parents=True, exist_ok=True)
        handle = self.lock_path.open("a+", encoding="utf-8")
        try:
            fcntl.flock(handle.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError as exc:
            handle.close()
            raise ConcurrentCampaignError(
                f"Verrou de campagne deja detenu: {self.lock_path}"
            ) from exc
        with contextlib.suppress(OSError):
            handle.seek(0)
            handle.truncate()
            handle.write(f"{os.getpid()}\n")
            handle.flush()
        self._handle = handle
        return self

    def __exit__(self, exc_type: Any, exc: Any, tb: Any) -> None:
        if self._handle is not None:
            with contextlib.suppress(OSError):
                fcntl.flock(self._handle.fileno(), fcntl.LOCK_UN)
            self._handle.close()
            self._handle = None


def validate_execution_guards(
    *,
    execute_real: bool,
    gpu: str,
    timeout_s: float,
    budget_cap_usd: float,
    margin_ratio: float,
    spend_limit_usd: float | None,
    credit_usd: float | None,
) -> dict[str, Any]:
    """Valide L4 unique, timeout <= 3600 s, marge >= 15 %, plafond et credits."""
    if gpu != "L4":
        raise GuardError("La campagne n'autorise qu'un seul profil L4")
    if (
        isinstance(timeout_s, bool)
        or not isinstance(timeout_s, (int, float))
        or not math.isfinite(timeout_s)
        or timeout_s <= 0.0
        or timeout_s > DEFAULT_MAX_TIMEOUT_S
    ):
        raise GuardError(
            f"timeout_s doit etre dans (0, {DEFAULT_MAX_TIMEOUT_S}] secondes"
        )
    if (
        isinstance(margin_ratio, bool)
        or not isinstance(margin_ratio, (int, float))
        or not math.isfinite(margin_ratio)
        or margin_ratio < MIN_MARGIN_RATIO - 1e-12
    ):
        raise GuardError("margin_ratio doit etre >= 0.15 (marge de securite 15 %)")
    if (
        isinstance(budget_cap_usd, bool)
        or not isinstance(budget_cap_usd, (int, float))
        or not math.isfinite(budget_cap_usd)
        or budget_cap_usd <= 0.0
    ):
        raise GuardError("budget_cap_usd doit etre un nombre fini > 0")
    effective_cap = min(float(budget_cap_usd), HARD_BUDGET_CAP_USD)
    reserved_cost = round(
        GPU_HOURLY_RATES_USD["L4"] * (float(timeout_s) / 3600.0) * (1.0 + margin_ratio),
        6,
    )
    if reserved_cost > effective_cap + 1e-9:
        raise BudgetExceededError(
            f"Reservation L4 {reserved_cost:.6f} USD depasse le plafond effectif "
            f"{effective_cap:.6f} USD"
        )
    if execute_real:
        if spend_limit_usd is None or isinstance(spend_limit_usd, bool):
            raise GuardError("Spend limit == $0 doit etre declare explicitement")
        if (
            not isinstance(spend_limit_usd, (int, float))
            or not math.isfinite(spend_limit_usd)
            or abs(float(spend_limit_usd)) > 1e-12
        ):
            raise GuardError("Spend limit Modal doit etre exactement 0 $")
        if credit_usd is None or isinstance(credit_usd, bool):
            raise GuardError("credit_usd declare requis pour --execute-real")
        if (
            not isinstance(credit_usd, (int, float))
            or not math.isfinite(credit_usd)
            or credit_usd < 0.0
        ):
            raise GuardError("credit_usd doit etre un nombre fini >= 0")
        if float(credit_usd) < reserved_cost:
            raise GuardError(
                f"credit insuffisant: {credit_usd:.6f} < reserve {reserved_cost:.6f} USD"
            )
    return {
        "effective_cap_usd": effective_cap,
        "reserved_cost_usd": reserved_cost,
        "margin_ratio": float(margin_ratio),
        "max_containers": MAX_CONTAINERS,
        "retries": REMOTE_RETRIES,
    }


def _extract_actual_cost(
    remote_result: Mapping[str, Any] | None, reserved_cost: float
) -> float:
    if not remote_result:
        return 0.0
    if "actual_cost_usd" in remote_result:
        value = remote_result["actual_cost_usd"]
        if isinstance(value, bool) or not isinstance(value, (int, float)):
            raise CampaignVerificationError("actual_cost_usd invalide")
        cost = float(value)
    elif "elapsed_s" in remote_result:
        elapsed = remote_result["elapsed_s"]
        if isinstance(elapsed, bool) or not isinstance(elapsed, (int, float)):
            raise CampaignVerificationError("elapsed_s invalide")
        if not math.isfinite(float(elapsed)) or float(elapsed) < 0.0:
            raise CampaignVerificationError("elapsed_s doit etre >= 0")
        cost = GPU_HOURLY_RATES_USD["L4"] * (float(elapsed) / 3600.0)
    else:
        cost = 0.0
    if not math.isfinite(cost) or cost < 0.0:
        raise CampaignVerificationError("cout reel invalide")
    if cost > reserved_cost + 1e-6:
        # Un cout confirme superieur a la reservation doit rester visible mais
        # ne doit jamais etre masque en 0.
        LOGGER.warning(
            "Cout confirme %.6f superieur a la reservation %.6f", cost, reserved_cost
        )
    return round(cost, 6)


def verify_downloaded_bundle(
    staging_dir: str | Path,
    *,
    expected_manifest_sha256: str,
) -> dict[str, Any]:
    """Verifie digest externe, inventaire exact, tailles et SHA-256."""
    if (
        not isinstance(expected_manifest_sha256, str)
        or len(expected_manifest_sha256) != 64
        or any(char not in _HEX for char in expected_manifest_sha256)
    ):
        raise CampaignVerificationError(
            "Digest SHA-256 attendu du manifeste requis (64 hex)"
        )
    root = Path(staging_dir)
    if not root.is_dir():
        raise CampaignVerificationError(f"Dossier staging introuvable: {root}")
    manifest_path = root / "manifest.json"
    if not manifest_path.is_file() or manifest_path.is_symlink():
        raise CampaignVerificationError("manifest.json absent ou lien symbolique")
    actual_digest = sha256_file(manifest_path)
    if actual_digest.lower() != expected_manifest_sha256.lower():
        raise CampaignVerificationError(
            f"Digest manifeste divergent: attendu {expected_manifest_sha256}, "
            f"observe {actual_digest}"
        )
    try:
        manifest = verify_manifest(manifest_path, root)
    except ManifestError as exc:
        raise CampaignVerificationError(str(exc)) from exc
    listed = {entry["path"] for entry in manifest["files"]}
    actual_files: set[str] = set()
    for candidate in root.rglob("*"):
        if candidate.is_symlink():
            raise CampaignVerificationError(
                f"Lien symbolique interdit dans le bundle: {candidate}"
            )
        if candidate.is_file():
            relative = candidate.relative_to(root).as_posix()
            if relative != "manifest.json":
                actual_files.add(relative)
    if actual_files != listed:
        extra = sorted(actual_files - listed)
        missing = sorted(listed - actual_files)
        raise CampaignVerificationError(
            f"Inventaire divergent: extra={extra}, manquants={missing}"
        )
    return {
        "manifest": manifest,
        "manifest_sha256": actual_digest.lower(),
        "files": sorted(listed),
    }


def _publish_atomically(staging_dir: Path, destination: Path) -> None:
    if destination.exists():
        raise CampaignError(f"Destination deja existante: {destination}")
    destination.parent.mkdir(parents=True, exist_ok=True)
    os.rename(staging_dir, destination)


def _default_remote_executor(
    *,
    staging: Path,
    parameters: Mapping[str, Any],
    volume_name: str,
    job_id: str,
    timeout_s: float,
) -> dict[str, Any]:
    """Execute le job Modal reel (import paresseux, jamais appele en dry-run)."""
    import modal

    from .modal_app import build_remote_image

    app = modal.App("sci-ml-campaign")
    volume = modal.Volume.from_name(volume_name, create_if_missing=True)

    @app.function(
        image=build_remote_image(),
        gpu="L4",
        timeout=int(timeout_s),
        max_containers=MAX_CONTAINERS,
        retries=REMOTE_RETRIES,
        volumes={"/artifacts": volume},
    )
    def run_job(payload: dict[str, Any]) -> dict[str, Any]:
        return {
            "job_id": job_id,
            "parameters": payload,
            "manifest_sha256": payload.get("manifest_sha256"),
            "artifacts_dir": "/artifacts",
        }

    result = run_job.remote(dict(parameters))
    # Telechargement borne du volume temporaire vers le staging local.
    listings = volume.listdir("/", recursive=True)
    for entry in listings:
        raw_path = getattr(entry, "path", None)
        if raw_path is None:
            raw_path = str(entry)
        if not raw_path or raw_path.endswith("/"):
            continue
        relative = raw_path.lstrip("/")
        if not relative or ".." in Path(relative).parts:
            continue
        target = staging / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        data = volume.read_file(raw_path)
        target.write_bytes(data)
    return dict(result) if isinstance(result, Mapping) else {}


def run_campaign_job(
    *,
    db_path: str | Path | None = None,
    gpu: str = "L4",
    timeout_s: float = 1200.0,
    budget_cap_usd: float = DEFAULT_BUDGET_CAP_USD,
    margin_ratio: float = DEFAULT_MARGIN_RATIO,
    lease_grace_s: float = DEFAULT_LEASE_GRACE_S,
    execute_real: bool = False,
    spend_limit_usd: float | None = None,
    credit_usd: float | None = None,
    destination: str | Path | None = None,
    model_name: str = "sci-poc-v1",
    git_commit: str = "unknown",
    parameters: Mapping[str, Any] | None = None,
    expected_manifest_sha256: str | None = None,
    remote_executor: Callable[..., Mapping[str, Any] | None] | None = None,
    volume_cleaner: Callable[[str], None] | None = None,
) -> dict[str, Any]:
    """Reserve -> running -> remote -> staging verifie -> rename -> cleanup -> settle."""
    guards = validate_execution_guards(
        execute_real=execute_real,
        gpu=gpu,
        timeout_s=timeout_s,
        budget_cap_usd=budget_cap_usd,
        margin_ratio=margin_ratio,
        spend_limit_usd=spend_limit_usd,
        credit_usd=credit_usd,
    )
    if execute_real and destination is None:
        raise GuardError("destination requise pour --execute-real")
    resolved_db = resolve_db_path(db_path)
    registry = BudgetRegistry(
        resolved_db,
        budget_cap_usd=guards["effective_cap_usd"],
        margin_ratio=margin_ratio,
        max_timeout_s=DEFAULT_MAX_TIMEOUT_S,
        lease_grace_s=lease_grace_s,
    )
    params = dict(parameters or {})

    with RegistryLock(resolved_db):
        summary_before = registry.summary()
        if summary_before.active_count > 0:
            raise ConcurrentCampaignError(
                "Un job GPU est deja actif/reserve; lancement concurrent interdit"
            )
        job_id = registry.reserve("L4", timeout_s)
        volume_name = volume_name_for_job(job_id)
        if not execute_real:
            try:
                reservation = registry.get_reservation(job_id)
                plan: dict[str, Any] = {
                    "mode": "dry_run",
                    "job_id": job_id,
                    "gpu_profile": "L4",
                    "timeout_s": float(timeout_s),
                    "margin_ratio": float(margin_ratio),
                    "reserved_cost_usd": reservation.reserved_cost_usd,
                    "budget_cap_usd": guards["effective_cap_usd"],
                    "max_containers": MAX_CONTAINERS,
                    "retries": REMOTE_RETRIES,
                    "model_name": model_name,
                    "git_commit": git_commit,
                    "parameters": params,
                    "temporary_volume": volume_name,
                    "cleanup_command": cleanup_command(job_id),
                    "cleanup_argv": cleanup_command(job_id),
                    "network_calls": 0,
                    "gpu_execution": False,
                }
                registry.settle(job_id, 0.0, "cancelled")
            except Exception:
                with contextlib.suppress(BudgetError):
                    registry.settle(job_id, 0.0, "cancelled")
                raise
            summary = registry.summary()
            plan["reservation_released"] = True
            plan["actual_cost_usd"] = 0.0
            plan["budget_after"] = summary.to_dict()
            return plan

        registry.mark_running(job_id)
        reserved_cost = float(registry.get_reservation(job_id).reserved_cost_usd)
        dest = Path(destination)  # type: ignore[arg-type]
        dest.parent.mkdir(parents=True, exist_ok=True)
        staging = Path(
            tempfile.mkdtemp(prefix=f".staging-{job_id}-", dir=dest.parent)
        )
        runner = remote_executor if remote_executor is not None else _default_remote_executor
        if volume_cleaner is not None:
            cleaner = volume_cleaner
        elif cleanup_temporary_volume is not _ORIGINAL_CLEANUP:
            cleaner = cleanup_temporary_volume
        else:
            cleaner = modal_app.cleanup_temporary_volume
        status = "failed"
        actual_cost = 0.0
        manifest_verified: dict[str, Any] | None = None
        manifest_sha256: str | None = None
        primary_error: BaseException | None = None
        cleanup_error: BaseException | None = None
        settle_error: BaseException | None = None

        try:
            try:
                remote_result = runner(
                    staging=staging,
                    parameters=params,
                    volume_name=volume_name,
                    job_id=job_id,
                    timeout_s=float(timeout_s),
                )
                if remote_result is not None and not isinstance(remote_result, Mapping):
                    raise CampaignVerificationError(
                        "Le resultat distant doit etre un objet JSON"
                    )
                result_map = dict(remote_result or {})
                actual_cost = _extract_actual_cost(result_map, reserved_cost)
                expected_digest = expected_manifest_sha256 or result_map.get(
                    "manifest_sha256", result_map.get("manifest_digest")
                )
                if not isinstance(expected_digest, str):
                    raise CampaignVerificationError(
                        "Digest attendu du manifeste manquant dans le resultat distant"
                    )
                verified = verify_downloaded_bundle(
                    staging, expected_manifest_sha256=expected_digest
                )
                manifest_verified = verified["manifest"]
                manifest_sha256 = verified["manifest_sha256"]
                _publish_atomically(staging, dest)
                status = "succeeded"
            except BaseException as exc:  # noqa: BLE001 - settle/cleanup obligatoires
                primary_error = exc
                raise
        finally:
            with contextlib.suppress(OSError):
                if staging.exists():
                    shutil.rmtree(staging, ignore_errors=True)
            try:
                cleaner(volume_name)
            except BaseException as exc:  # noqa: BLE001 - journaliser et bloquer
                cleanup_error = exc
                LOGGER.error(
                    "Echec cleanup_temporary_volume(%s): %s", volume_name, exc
                )
                if status == "succeeded":
                    status = "failed"
            try:
                registry.settle(job_id, actual_cost, status)
            except BaseException as exc:  # noqa: BLE001 - remonter apres enfin
                settle_error = exc
                LOGGER.error("Echec settle(%s): %s", job_id, exc)

        if primary_error is not None:
            raise primary_error
        if cleanup_error is not None:
            raise CleanupError(
                f"Nettoyage du volume temporaire {volume_name} echoue: {cleanup_error}"
            ) from cleanup_error
        if settle_error is not None:
            raise CampaignError(f"Reglement budget echoue: {settle_error}") from settle_error
        if status != "succeeded" or manifest_verified is None:
            raise CampaignError("Campagne non publiee")
        final_summary = registry.summary()
        return {
            "mode": "real",
            "job_id": job_id,
            "status": status,
            "gpu_profile": "L4",
            "timeout_s": float(timeout_s),
            "reserved_cost_usd": reserved_cost,
            "actual_cost_usd": actual_cost,
            "budget_cap_usd": guards["effective_cap_usd"],
            "max_containers": MAX_CONTAINERS,
            "retries": REMOTE_RETRIES,
            "model_name": model_name,
            "git_commit": git_commit,
            "temporary_volume": volume_name,
            "volume_cleanup_performed": True,
            "destination": str(dest),
            "manifest_sha256": manifest_sha256,
            "files": sorted(entry["path"] for entry in manifest_verified["files"]),
            "budget_after": final_summary.to_dict(),
        }


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="python -m sci_ml_jobs.campaign",
        description=(
            "Orchestrateur Modal fail-closed. Sans --execute-real, mode dry-run "
            "hors ligne uniquement."
        ),
    )
    parser.add_argument("--dry-run", action="store_true", help="Plan local sans reseau")
    parser.add_argument("--execute-real", action="store_true", help="Execution GPU reelle")
    parser.add_argument("--gpu", default="L4")
    parser.add_argument("--timeout-s", type=float, default=1200.0)
    parser.add_argument("--budget-cap", type=float, default=DEFAULT_BUDGET_CAP_USD)
    parser.add_argument("--margin", type=float, default=DEFAULT_MARGIN_RATIO)
    parser.add_argument("--lease-grace", type=float, default=DEFAULT_LEASE_GRACE_S)
    parser.add_argument("--db", type=Path, default=None)
    parser.add_argument("--destination", type=Path, default=None)
    parser.add_argument("--output-dir", type=Path, default=None)
    parser.add_argument("--model-name", default="sci-poc-v1")
    parser.add_argument("--git-commit", default="unknown")
    parser.add_argument("--expected-manifest-sha256", default=None)
    parser.add_argument("--spend-limit-usd", type=float, default=None)
    parser.add_argument("--credit-usd", type=float, default=None)
    parser.add_argument("--params-json", default="{}")
    return parser


def main(argv: Sequence[str] | None = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)
    if args.dry_run and args.execute_real:
        print(json.dumps({"error": "conflicting_modes"}, sort_keys=True), file=sys.stderr)
        return 2
    try:
        parameters = json.loads(args.params_json)
    except json.JSONDecodeError as exc:
        print(
            json.dumps({"error": "invalid_params_json", "message": str(exc)}, sort_keys=True),
            file=sys.stderr,
        )
        return 2
    if not isinstance(parameters, dict):
        print(
            json.dumps({"error": "invalid_params_json"}, sort_keys=True), file=sys.stderr
        )
        return 2
    destination = args.destination if args.destination is not None else args.output_dir
    try:
        result = run_campaign_job(
            db_path=args.db,
            gpu=args.gpu,
            timeout_s=args.timeout_s,
            budget_cap_usd=args.budget_cap,
            margin_ratio=args.margin,
            lease_grace_s=args.lease_grace,
            execute_real=bool(args.execute_real),
            spend_limit_usd=args.spend_limit_usd,
            credit_usd=args.credit_usd,
            destination=destination,
            model_name=args.model_name,
            git_commit=args.git_commit,
            parameters=parameters,
            expected_manifest_sha256=args.expected_manifest_sha256,
        )
    except (BudgetError, CampaignError, GuardError, ValueError) as exc:
        print(
            json.dumps({"error": type(exc).__name__, "message": str(exc)}, sort_keys=True),
            file=sys.stderr,
        )
        return 1
    print(json.dumps(result, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
