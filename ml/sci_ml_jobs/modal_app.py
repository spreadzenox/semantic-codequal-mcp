"""Squelette d'application Modal securise et CLI --dry-run hors ligne.

IMPORTANT: aucune fonction de ce module n'effectue d'appel reseau a l'import ni
pendant --dry-run. Les imports de `modal` et les operations GPU sont paresseux
et ne s'executent que dans une commande reelle explicitement autorisee.
"""

from __future__ import annotations

import argparse
import contextlib
import json
import re
import shlex
import sys
from collections.abc import Sequence
from pathlib import Path
from typing import Any

from .budget import (
    ALLOWED_GPU_PROFILES,
    DEFAULT_BUDGET_CAP_USD,
    DEFAULT_LEASE_GRACE_S,
    DEFAULT_MARGIN_RATIO,
    DEFAULT_MAX_TIMEOUT_S,
    GPU_HOURLY_RATES_USD,
    BudgetError,
    BudgetRegistry,
)

# Specification declarative de l'image distante. Les paquets lourds (PyTorch,
# ONNX) restent exclusivement dans l'image GPU distante, jamais sur le VPS.
REMOTE_IMAGE_SPEC: dict[str, Any] = {
    "base": "debian_slim",
    "python_version": "3.13",
    "pip_packages": [
        "torch==2.5.1",
        "onnx==1.17.0",
        "onnxruntime-gpu==1.20.1",
        "numpy>=1.26,<3",
    ],
}
TEMP_VOLUME_PREFIX = "sci-ml-job-"
_VOLUME_NAME_RE = re.compile(r"^[a-z0-9][a-z0-9-]{0,62}$")


def volume_name_for_job(job_id: str) -> str:
    """Nom de volume temporaire explicite et deterministe derive du job_id."""
    if not isinstance(job_id, str) or not job_id.strip():
        raise ValueError("job_id requis pour nommer le volume temporaire")
    safe = re.sub(r"[^a-z0-9-]+", "-", job_id.lower()).strip("-")
    if not safe:
        raise ValueError("job_id invalide pour nommer le volume temporaire")
    name = f"{TEMP_VOLUME_PREFIX}{safe}"
    return name[:63]


def cleanup_command(job_id: str) -> list[str]:
    """Commande CLI de suppression du volume temporaire apres verification."""
    volume_name = volume_name_for_job(job_id)
    return ["modal", "volume", "rm", volume_name, "--yes"]


def build_remote_image() -> Any:
    """Construit l'image Modal paresseusement (jamais appele en --dry-run)."""
    import modal  # import paresseux: aucun reseau a l'import du module

    return modal.Image.debian_slim(
        python_version=REMOTE_IMAGE_SPEC["python_version"]
    ).pip_install(*REMOTE_IMAGE_SPEC["pip_packages"])


def cleanup_temporary_volume(volume_name: str) -> None:
    """Supprime un volume temporaire Modal apres rapatriement verifie.

    Cette fonction n'est jamais appelee par --dry-run. Elle exige un nom
    conforme au prefixe temporaire pour eviter toute suppression accidentelle.
    """
    if not isinstance(volume_name, str) or not _VOLUME_NAME_RE.fullmatch(volume_name):
        raise ValueError(f"Nom de volume invalide: {volume_name!r}")
    if not volume_name.startswith(TEMP_VOLUME_PREFIX):
        raise ValueError(
            f"Refus de supprimer un volume non temporaire: {volume_name!r}"
        )
    import modal  # import paresseux

    modal.Volume.objects.delete(volume_name)


def define_remote_job_function(job_id: str, timeout_s: float) -> Any:
    """Definit une fonction distante bornee (chemin GPU explicite uniquement)."""
    if not isinstance(timeout_s, (int, float)) or isinstance(timeout_s, bool):
        raise ValueError("timeout_s invalide")
    if timeout_s <= 0 or timeout_s > DEFAULT_MAX_TIMEOUT_S:
        raise ValueError(
            f"timeout_s doit etre dans (0, {DEFAULT_MAX_TIMEOUT_S}] secondes"
        )
    import modal

    volume_name = volume_name_for_job(job_id)
    app = modal.App("sci-ml-jobs")
    volume = modal.Volume.from_name(volume_name, create_if_missing=True)

    @app.function(
        image=build_remote_image(),
        gpu="L4",
        timeout=int(timeout_s),
        volumes={"/artifacts": volume},
    )
    def run_job(parameters: dict[str, Any]) -> dict[str, Any]:
        return {"job_id": job_id, "parameters": parameters}

    return run_job


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="python -m sci_ml_jobs.modal_app",
        description=(
            "Planificateur securise de job GPU Modal. Seul --dry-run est "
            "autorise par defaut; aucun lancement GPU reel n'est effectue."
        ),
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Valide la reservation budgetaire et affiche le plan JSON sans appel reseau",
    )
    parser.add_argument(
        "--gpu",
        default="L4",
        help=f"Profil GPU allowliste: {', '.join(sorted(ALLOWED_GPU_PROFILES))}",
    )
    parser.add_argument(
        "--timeout-s", type=float, default=600.0, help="Timeout serveur en secondes"
    )
    parser.add_argument("--model-name", default="code-rank-embed")
    parser.add_argument(
        "--artifact-type",
        default="onnx",
        choices=["onnx", "tokenizer", "calibration", "code_blosum"],
    )
    parser.add_argument("--ir-version", default="1")
    parser.add_argument("--git-commit", default="unknown")
    parser.add_argument("--budget-cap", type=float, default=DEFAULT_BUDGET_CAP_USD)
    parser.add_argument("--margin", type=float, default=DEFAULT_MARGIN_RATIO)
    parser.add_argument("--max-timeout", type=float, default=DEFAULT_MAX_TIMEOUT_S)
    parser.add_argument("--lease-grace", type=float, default=DEFAULT_LEASE_GRACE_S)
    parser.add_argument(
        "--db",
        type=Path,
        default=None,
        help="Chemin SQLite du registre budget (defaut: SCI_ML_BUDGET_DB ou ~/.local/share)",
    )
    return parser


def main(argv: Sequence[str] | None = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)

    if not args.dry_run:
        print(
            json.dumps(
                {
                    "error": "real_gpu_execution_disabled",
                    "message": (
                        "Aucun lancement GPU reel n'est autorise sans validation "
                        "explicite. Utilisez --dry-run pour valider le plan hors ligne."
                    ),
                },
                sort_keys=True,
            ),
            file=sys.stderr,
        )
        return 2

    try:
        registry = BudgetRegistry(
            args.db,
            budget_cap_usd=args.budget_cap,
            margin_ratio=args.margin,
            max_timeout_s=args.max_timeout,
            lease_grace_s=args.lease_grace,
        )
        job_id = registry.reserve(args.gpu, args.timeout_s)
    except BudgetError as exc:
        print(
            json.dumps(
                {"error": type(exc).__name__, "message": str(exc)},
                sort_keys=True,
            ),
            file=sys.stderr,
        )
        return 1

    try:
        reservation = registry.get_reservation(job_id)
        volume_name = volume_name_for_job(job_id)
        cleanup_argv = cleanup_command(job_id)
        plan: dict[str, Any] = {
            "mode": "dry_run",
            "job_id": job_id,
            "gpu_profile": args.gpu,
            "hourly_rate_usd": GPU_HOURLY_RATES_USD[args.gpu],
            "timeout_s": args.timeout_s,
            "timeout_server_s": int(args.timeout_s),
            "margin_ratio": args.margin,
            "reserved_cost_usd": reservation.reserved_cost_usd,
            "budget_cap_usd": args.budget_cap,
            "model_name": args.model_name,
            "artifact_type": args.artifact_type,
            "ir_version": args.ir_version,
            "git_commit": args.git_commit,
            "image": {
                "base": REMOTE_IMAGE_SPEC["base"],
                "python_version": REMOTE_IMAGE_SPEC["python_version"],
                "pip_packages": list(REMOTE_IMAGE_SPEC["pip_packages"]),
            },
            "temporary_volume": volume_name,
            "cleanup_command": shlex.join(cleanup_argv),
            "cleanup_argv": cleanup_argv,
            "network_calls": 0,
            "gpu_execution": False,
        }
        registry.settle(job_id, 0.0, "cancelled")
    except Exception:
        # Fail-closed: ne jamais laisser une reservation dry-run active.
        with contextlib.suppress(BudgetError):
            registry.settle(job_id, 0.0, "cancelled")
        raise

    summary = registry.summary()
    plan["reservation_released"] = True
    plan["actual_cost_usd"] = 0.0
    plan["budget_after"] = summary.to_dict()
    print(json.dumps(plan, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
