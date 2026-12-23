"""Pilote B4 CodeRankEmbed: plan hors ligne et job Modal distant paresseux.

Par defaut le CLI fonctionne en ``--dry-run`` sans aucun appel reseau. Le vrai
lancement exige ``--execute-real`` et passe par les garde-fous de
``campaign.py`` (plafond pilote < 0,50 $, L4, timeout <= 1200 s).
"""

from __future__ import annotations

import argparse
import contextlib
import json
import math
import sys
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any

from .budget import (
    DEFAULT_LEASE_GRACE_S,
    DEFAULT_MARGIN_RATIO,
    GPU_HOURLY_RATES_USD,
    BudgetError,
    BudgetRegistry,
)
from .embed import (
    BATCH_WINDOWS,
    MAX_TOKENS_PER_BATCH,
    MODEL_ID,
    MODEL_LICENSE,
    MODEL_REVISION,
    PARITY_MIN_COSINE,
    PILOT_BUDGET_USD,
    PILOT_GPU,
    PILOT_TIMEOUT_S,
    REMOTE_IMAGE_SPEC,
    WINDOW_TOKENS,
    compute_b4_metrics,
    pad_window_batch,
    parity_cosine_check,
    window_token_ids,
)
from .modal_app import cleanup_command, volume_name_for_job

ANCILLARY_RESERVE_USD = 0.10


class PilotBudgetError(ValueError):
    """Le plan pilote depasse le plafond < 0,50 $ ou les bornes L4/1200 s."""


def validate_pilot_limits(
    *,
    gpu: str = PILOT_GPU,
    timeout_s: float = PILOT_TIMEOUT_S,
    margin_ratio: float = DEFAULT_MARGIN_RATIO,
) -> dict[str, Any]:
    if gpu != PILOT_GPU:
        raise PilotBudgetError(f"profil GPU pilote impose: {PILOT_GPU}")
    if (
        isinstance(timeout_s, bool)
        or not isinstance(timeout_s, (int, float))
        or not math.isfinite(timeout_s)
        or timeout_s <= 0.0
        or timeout_s > PILOT_TIMEOUT_S
    ):
        raise PilotBudgetError(
            f"timeout_s doit etre dans (0, {PILOT_TIMEOUT_S}] secondes"
        )
    if (
        isinstance(margin_ratio, bool)
        or not isinstance(margin_ratio, (int, float))
        or not math.isfinite(margin_ratio)
        or margin_ratio < 0.0
    ):
        raise PilotBudgetError("margin_ratio doit etre >= 0")
    reserved = round(
        GPU_HOURLY_RATES_USD[PILOT_GPU] * (float(timeout_s) / 3600.0) * (1.0 + margin_ratio),
        6,
    )
    total_max = round(reserved + ANCILLARY_RESERVE_USD, 6)
    if total_max >= PILOT_BUDGET_USD:
        raise PilotBudgetError(
            f"cout pilote maximal {total_max:.6f} >= plafond {PILOT_BUDGET_USD:.2f} $"
        )
    return {
        "gpu_profile": gpu,
        "timeout_s": float(timeout_s),
        "reserved_cost_usd": reserved,
        "ancillary_reserve_usd": ANCILLARY_RESERVE_USD,
        "total_max_usd": total_max,
        "pilot_budget_usd": PILOT_BUDGET_USD,
    }


def summarize_benchmark(
    *,
    n_vectors: int,
    n_tokens: int,
    elapsed_s: float,
    transfer_s: float = 0.0,
    peak_vram_mb: float = 0.0,
    parity_report: Mapping[str, Any] | None = None,
) -> dict[str, Any]:
    """Debut, debit vecteurs/tokens, VRAM pic, transfert et garde budget."""
    if n_vectors < 0 or n_tokens < 0:
        raise ValueError("n_vectors/n_tokens doivent etre >= 0")
    if not math.isfinite(elapsed_s) or elapsed_s <= 0.0:
        raise ValueError("elapsed_s doit etre > 0")
    if not math.isfinite(transfer_s) or transfer_s < 0.0:
        raise ValueError("transfer_s doit etre >= 0")
    if not math.isfinite(peak_vram_mb) or peak_vram_mb < 0.0:
        raise ValueError("peak_vram_mb doit etre >= 0")
    gpu_cost = GPU_HOURLY_RATES_USD[PILOT_GPU] * (elapsed_s / 3600.0)
    total_cost = gpu_cost + ANCILLARY_RESERVE_USD
    result: dict[str, Any] = {
        "n_vectors": n_vectors,
        "n_tokens": n_tokens,
        "elapsed_s": elapsed_s,
        "vectors_per_s": n_vectors / elapsed_s,
        "tokens_per_s": n_tokens / elapsed_s,
        "transfer_s": transfer_s,
        "peak_vram_mb": peak_vram_mb,
        "estimated_gpu_cost_usd": round(gpu_cost, 6),
        "estimated_total_cost_usd": round(total_cost, 6),
        "within_pilot_budget": total_cost < PILOT_BUDGET_USD,
    }
    if parity_report is not None:
        result["parity"] = dict(parity_report)
        result["parity_ok"] = bool(parity_report.get("passed"))
    return result


def run_remote_pilot(payload: Mapping[str, Any], volume_name: str) -> dict[str, Any]:
    """Job Modal distant paresseux (importe modal/torch seulement ici)."""
    import modal

    from .embed import build_remote_image, load_encoder

    timeout_s = int(payload.get("timeout_s", PILOT_TIMEOUT_S))
    if timeout_s <= 0 or timeout_s > int(PILOT_TIMEOUT_S):
        raise PilotBudgetError("timeout distant hors bornes pilote")
    app = modal.App("sci-ml-pilot-b4")
    volume = modal.Volume.from_name(volume_name, create_if_missing=True)

    @app.function(
        image=build_remote_image(),
        gpu=PILOT_GPU,
        timeout=timeout_s,
        max_containers=1,
        retries=0,
        volumes={"/artifacts": volume},
    )
    def pilot_job(parameters: dict[str, Any]) -> dict[str, Any]:
        import torch

        model, tokenizer = load_encoder(
            MODEL_ID, MODEL_REVISION, device="cuda", dtype="bfloat16"
        )
        parity = parity_cosine_check(
            parameters.get("reference_vectors", [[1.0, 0.0]]),
            parameters.get("candidate_vectors", [[1.0, 0.0]]),
        )
        return {
            "model_id": MODEL_ID,
            "revision": MODEL_REVISION,
            "window_tokens": WINDOW_TOKENS,
            "batch_windows": BATCH_WINDOWS,
            "max_tokens_per_batch": MAX_TOKENS_PER_BATCH,
            "parity": parity.to_dict(),
            "cuda_available": bool(torch.cuda.is_available()),
            "volume": "/artifacts",
        }

    return pilot_job.remote(dict(payload))


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="python -m sci_ml_jobs.pilot_b4",
        description=(
            "Pilote B4 CodeRankEmbed hors ligne par defaut; --execute-real "
            "exige les garde-fous budget et Spend limit = 0 $."
        ),
    )
    parser.add_argument("--dry-run", action="store_true", help="Plan local sans reseau")
    parser.add_argument("--execute-real", action="store_true", help="Lancement Modal reel")
    parser.add_argument("--gpu", default=PILOT_GPU)
    parser.add_argument("--timeout-s", type=float, default=PILOT_TIMEOUT_S)
    parser.add_argument("--budget-cap", type=float, default=PILOT_BUDGET_USD)
    parser.add_argument("--margin", type=float, default=DEFAULT_MARGIN_RATIO)
    parser.add_argument("--lease-grace", type=float, default=DEFAULT_LEASE_GRACE_S)
    parser.add_argument("--db", type=Path, default=None)
    parser.add_argument("--output-dir", type=Path, default=None)
    parser.add_argument("--spend-limit-usd", type=float, default=None)
    parser.add_argument("--credit-usd", type=float, default=None)
    parser.add_argument("--git-commit", default="unknown")
    return parser


def _dry_run_plan(
    *,
    db: Path | None,
    gpu: str,
    timeout_s: float,
    budget_cap_usd: float,
    margin_ratio: float,
    lease_grace_s: float,
) -> dict[str, Any]:
    limits = validate_pilot_limits(gpu=gpu, timeout_s=timeout_s, margin_ratio=margin_ratio)
    effective_cap = min(float(budget_cap_usd), PILOT_BUDGET_USD)
    registry = BudgetRegistry(
        db,
        budget_cap_usd=effective_cap,
        margin_ratio=margin_ratio,
        max_timeout_s=PILOT_TIMEOUT_S,
        lease_grace_s=lease_grace_s,
    )
    job_id = registry.reserve(gpu, timeout_s)
    try:
        reservation = registry.get_reservation(job_id)
        volume_name = volume_name_for_job(job_id)
        plan: dict[str, Any] = {
            "mode": "dry_run",
            "job_kind": "pilot_b4",
            "job_id": job_id,
            "gpu_profile": gpu,
            "hourly_rate_usd": GPU_HOURLY_RATES_USD[gpu],
            "timeout_s": float(timeout_s),
            "margin_ratio": margin_ratio,
            "reserved_cost_usd": reservation.reserved_cost_usd,
            "budget_cap_usd": effective_cap,
            "budget_limit_usd": PILOT_BUDGET_USD,
            **limits,
            "model_id": MODEL_ID,
            "revision": MODEL_REVISION,
            "license": MODEL_LICENSE,
            "window_tokens": WINDOW_TOKENS,
            "batch_windows": BATCH_WINDOWS,
            "max_tokens_per_batch": MAX_TOKENS_PER_BATCH,
            "parity_min_cosine": PARITY_MIN_COSINE,
            "image": {
                "base": REMOTE_IMAGE_SPEC["base"],
                "python_version": REMOTE_IMAGE_SPEC["python_version"],
                "pip_packages": list(REMOTE_IMAGE_SPEC["pip_packages"]),
            },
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


def main(argv: Sequence[str] | None = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)
    if args.execute_real and args.dry_run:
        print(
            json.dumps({"error": "conflicting_modes"}, sort_keys=True),
            file=sys.stderr,
        )
        return 2

    if args.execute_real:
        from .campaign import run_campaign_job

        if args.output_dir is None:
            print(
                json.dumps({"error": "output_dir_required"}, sort_keys=True),
                file=sys.stderr,
            )
            return 1
        try:
            result = run_campaign_job(
                db_path=args.db,
                gpu=args.gpu,
                timeout_s=args.timeout_s,
                budget_cap_usd=min(args.budget_cap, PILOT_BUDGET_USD),
                margin_ratio=args.margin,
                lease_grace_s=args.lease_grace,
                execute_real=True,
                spend_limit_usd=args.spend_limit_usd,
                credit_usd=args.credit_usd,
                destination=args.output_dir,
                model_name="code-rank-embed-b4",
                git_commit=args.git_commit,
                parameters={
                    "job_kind": "pilot_b4",
                    "model_id": MODEL_ID,
                    "revision": MODEL_REVISION,
                    "window_tokens": WINDOW_TOKENS,
                },
            )
        except Exception as exc:  # pragma: no cover - chemin reel non teste hors ligne
            print(
                json.dumps(
                    {"error": type(exc).__name__, "message": str(exc)}, sort_keys=True
                ),
                file=sys.stderr,
            )
            return 1
        print(json.dumps(result, indent=2, sort_keys=True, default=str))
        return 0

    try:
        plan = _dry_run_plan(
            db=args.db,
            gpu=args.gpu,
            timeout_s=args.timeout_s,
            budget_cap_usd=args.budget_cap,
            margin_ratio=args.margin,
            lease_grace_s=args.lease_grace,
        )
    except (BudgetError, PilotBudgetError) as exc:
        print(
            json.dumps({"error": type(exc).__name__, "message": str(exc)}, sort_keys=True),
            file=sys.stderr,
        )
        return 1
    print(json.dumps(plan, indent=2, sort_keys=True))
    return 0


__all__ = [
    "PILOT_BUDGET_USD",
    "PILOT_GPU",
    "PILOT_TIMEOUT_S",
    "PilotBudgetError",
    "compute_b4_metrics",
    "main",
    "pad_window_batch",
    "summarize_benchmark",
    "validate_pilot_limits",
    "window_token_ids",
]

if __name__ == "__main__":
    raise SystemExit(main())
