"""Executeurs Modal L4 reels pour Phase 4 et volumes temporaires.

Aucun import de ``modal``, ``torch``, ``transformers`` ou ``numpy`` n'est
effectue a l'import de ce module. Les imports lourds sont exclusivement
paresseux et ne se declenchent que dans les fonctions d'execution reelles.
Le mode par defaut reste ``--dry-run`` (0 reseau, 0 $ GPU).
"""

from __future__ import annotations

import contextlib
import io
import json
import math
import os
import shutil
import tempfile
from collections.abc import Callable, Mapping, Sequence
from pathlib import Path
from typing import Any

from . import modal_app
from .budget import (
    DEFAULT_LEASE_GRACE_S,
    DEFAULT_MARGIN_RATIO,
    DEFAULT_MAX_TIMEOUT_S,
    GPU_HOURLY_RATES_USD,
    BudgetError,
    BudgetRegistry,
)
from .campaign import (
    CampaignError,
    CampaignVerificationError,
    CleanupError,
    ConcurrentCampaignError,
    RegistryLock,
    resolve_db_path,
    validate_execution_guards,
    verify_downloaded_bundle,
)
from .embed import (
    BATCH_WINDOWS,
    EMBEDDING_DIM,
    MAX_TOKENS_PER_BATCH,
    MODEL_ID,
    MODEL_LICENSE,
    MODEL_REVISION,
    PARITY_MIN_COSINE,
    PILOT_TIMEOUT_S,
    WINDOW_TOKENS,
    EmbedError,
    ParityCheckError,
    parity_cosine_check,
    verify_model_revision,
)
from .manifest import build_manifest, sha256_file, write_manifest
from .modal_app import cleanup_temporary_volume, volume_name_for_job

_ORIGINAL_CLEANUP = cleanup_temporary_volume

PHASE4_PYTHON_VERSION = "3.13"
PHASE4_PIP_PACKAGES: tuple[str, ...] = (
    "torch==2.5.1",
    "transformers==4.48.3",
    "einops==0.8.1",
    "onnx==1.18.0",
    "numpy>=1.26,<2.3",
    "scipy>=1.14",
    "huggingface_hub>=0.28",
    "safetensors>=0.4",
)
PHASE4_IMAGE_SPEC: dict[str, Any] = {
    "base": "debian_slim",
    "python_version": PHASE4_PYTHON_VERSION,
    "pip_packages": list(PHASE4_PIP_PACKAGES),
    "local_python_sources": ["sci_ml_jobs", "sci_bench"],
}
EMBED_MAX_TIMEOUT_S = float(PILOT_TIMEOUT_S)
TRAIN_MAX_TIMEOUT_S = 1800.0
PILOT_B4_BUDGET_LIMIT_USD = 0.50
DEFAULT_PILOT_B4_CAP_USD = 0.49
REMOTE_OUTPUT_DIR = "/artifacts/out"
_HEX = set("0123456789abcdefABCDEF")


class RemoteModalError(CampaignError):
    """Erreur de contrat des executeurs distants Phase 4."""


def _validate_sha256_hex(value: Any, name: str) -> str:
    if (
        not isinstance(value, str)
        or len(value) != 64
        or any(char not in _HEX for char in value)
    ):
        raise RemoteModalError(f"{name} doit etre un digest SHA-256 de 64 hex")
    return value.lower()


def build_phase4_image() -> Any:
    """Construit l'image Modal distante Phase 4 (import paresseux de modal)."""
    import modal

    image = modal.Image.debian_slim(
        python_version=PHASE4_PYTHON_VERSION
    ).pip_install(*PHASE4_PIP_PACKAGES)
    return image.add_local_python_source("sci_ml_jobs", "sci_bench")


def _extract_actual_cost(
    remote_result: Mapping[str, Any] | None, reserved_cost: float
) -> float:
    if not remote_result:
        return 0.0
    if "actual_cost_usd" in remote_result and remote_result["actual_cost_usd"] is not None:
        value = remote_result["actual_cost_usd"]
        if isinstance(value, bool) or not isinstance(value, (int, float)):
            raise CampaignVerificationError("actual_cost_usd invalide")
        cost = float(value)
    elif "elapsed_s" in remote_result and remote_result["elapsed_s"] is not None:
        elapsed = remote_result["elapsed_s"]
        if isinstance(elapsed, bool) or not isinstance(elapsed, (int, float)):
            raise CampaignVerificationError("elapsed_s invalide")
        elapsed_f = float(elapsed)
        if not math.isfinite(elapsed_f) or elapsed_f < 0.0:
            raise CampaignVerificationError("elapsed_s doit etre >= 0")
        cost = GPU_HOURLY_RATES_USD["L4"] * (elapsed_f / 3600.0)
    else:
        cost = 0.0
    if not math.isfinite(cost) or cost < 0.0:
        raise CampaignVerificationError("cout reel invalide")
    if cost > reserved_cost + 1e-6:
        # Le cout confirme reste visible meme s'il depasse la reservation.
        return round(cost, 6)
    return round(cost, 6)


def _publish_atomically(staging_dir: Path, destination: Path) -> None:
    if destination.exists():
        raise RemoteModalError(f"Destination deja existante: {destination}")
    destination.parent.mkdir(parents=True, exist_ok=True)
    os.rename(staging_dir, destination)


def _download_volume_output(
    volume: Any, staging: Path, *, remote_prefix: str = "/out"
) -> list[str]:
    """Telecharge les fichiers d'un prefixe Volume dans ``staging``."""
    prefix_rel = remote_prefix.strip("/")
    entries = volume.listdir(remote_prefix, recursive=True)
    downloaded: list[str] = []
    for entry in entries:
        raw_path = getattr(entry, "path", None)
        if raw_path is None:
            raw_path = str(entry)
        raw_path = str(raw_path).replace("\\", "/")
        entry_type = str(getattr(entry, "type", "")).lower()
        if raw_path.endswith("/") or "directory" in entry_type:
            continue
        normalized = raw_path.lstrip("/")
        if normalized == prefix_rel or normalized == f"{prefix_rel}/":
            continue
        if normalized.startswith(f"{prefix_rel}/"):
            relative = normalized[len(prefix_rel) + 1 :]
        else:
            relative = normalized
        if not relative or ".." in Path(relative).parts:
            continue
        if normalized.startswith(f"{prefix_rel}/"):
            remote_path = "/" + normalized
        elif raw_path.startswith("/"):
            remote_path = raw_path
        else:
            remote_path = f"/{prefix_rel}/{relative}"
        target = staging / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        payload = volume.read_file(remote_path)
        if isinstance(payload, (bytes, bytearray)):
            data = bytes(payload)
        else:
            buffer = bytearray()
            for chunk in payload:
                buffer.extend(chunk)
            data = bytes(buffer)
        target.write_bytes(data)
        downloaded.append(relative)
    if not downloaded:
        raise CampaignVerificationError(
            f"Aucun fichier telecharge depuis le Volume {remote_prefix}"
        )
    return sorted(downloaded)


def _reload_remote_volume(volume_name: str) -> None:
    import modal

    volume = modal.Volume.from_name(volume_name)
    volume.reload()


def _commit_remote_volume(volume_name: str) -> None:
    import modal

    volume = modal.Volume.from_name(volume_name)
    volume.commit()


# --- Execution distante embedding B4 -------------------------------------


def _load_code_rank_encoder(
    *, device: str = "cuda", dtype: str = "bfloat16"
) -> tuple[Any, Any]:
    """Charge l'encodeur epingle; trust_remote_code uniquement sur revision verifiee."""
    verify_model_revision(MODEL_REVISION)
    try:
        from . import embed

        return embed.load_encoder(MODEL_ID, MODEL_REVISION, device=device, dtype=dtype)
    except Exception as primary_error:  # NomicBert: trust_remote_code + safetensors local
        import torch
        from huggingface_hub import snapshot_download
        from transformers import AutoModel, AutoTokenizer

        local_snapshot = snapshot_download(
            repo_id=MODEL_ID,
            revision=MODEL_REVISION,
        )
        if Path(local_snapshot).name != MODEL_REVISION:
            raise EmbedError(
                f"revision snapshot divergente: {local_snapshot} != {MODEL_REVISION}"
            ) from primary_error
        tokenizer = AutoTokenizer.from_pretrained(
            local_snapshot,
            trust_remote_code=True,
        )
        model = AutoModel.from_pretrained(
            local_snapshot,
            trust_remote_code=True,
        )
        config_commit = getattr(model.config, "_commit_hash", None)
        if config_commit is not None and str(config_commit) != MODEL_REVISION:
            raise EmbedError(
                f"revision HuggingFace divergente: {config_commit} != {MODEL_REVISION}"
            ) from primary_error
        torch_dtype = getattr(torch, dtype)
        model = model.to(device=device, dtype=torch_dtype)
        model.eval()
        return model, tokenizer


def _remote_embed_core(payload: Mapping[str, Any]) -> dict[str, Any]:
    """Corps distant L4: encodage B4, parite FP32/BF16, manifeste et metriques."""
    import time

    import numpy as np

    from . import embed, pilot_b4

    started = time.monotonic()
    revision = str(payload.get("revision", MODEL_REVISION))
    verify_model_revision(revision)
    model_id = str(payload.get("model_id", MODEL_ID))
    if model_id != MODEL_ID:
        raise EmbedError(f"modele {model_id!r} non allowliste")
    inputs_path = Path(str(payload.get("inputs_path", "/artifacts/inputs.jsonl")))
    output_dir = Path(str(payload.get("output_dir", REMOTE_OUTPUT_DIR)))
    output_dir.mkdir(parents=True, exist_ok=True)
    items = [
        json.loads(line)
        for line in inputs_path.read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    item_ids = [str(item["item_id"]) for item in items]
    texts = [str(item["source"]) for item in items]

    model, tokenizer = _load_code_rank_encoder(device="cuda", dtype="bfloat16")
    sample_positions = list(range(min(8, len(texts))))
    sample_texts = [texts[index] for index in sample_positions] or [""]
    reference_model: Any = None
    reference_tokenizer: Any = None
    try:
        reference_model, reference_tokenizer = _load_code_rank_encoder(
            device="cuda", dtype="float32"
        )
        reference = embed.embed_texts(
            sample_texts,
            model=reference_model,
            tokenizer=reference_tokenizer,
            device="cuda",
            dtype="float32",
            window_tokens=WINDOW_TOKENS,
            batch_windows=BATCH_WINDOWS,
            max_tokens_per_batch=MAX_TOKENS_PER_BATCH,
            revision=revision,
        )
    finally:
        reference_model = None
        reference_tokenizer = None
    candidate = embed.embed_texts(
        sample_texts,
        model=model,
        tokenizer=tokenizer,
        device="cuda",
        dtype="bfloat16",
        window_tokens=WINDOW_TOKENS,
        batch_windows=BATCH_WINDOWS,
        max_tokens_per_batch=MAX_TOKENS_PER_BATCH,
        revision=revision,
    )
    try:
        parity = parity_cosine_check(
            reference["embeddings"],
            candidate["embeddings"],
            min_cosine=PARITY_MIN_COSINE,
        )
    except ParityCheckError as exc:
        raise EmbedError(f"parite numerique invalide: {exc}") from exc
    if not parity.passed or parity.non_finite_count != 0:
        raise EmbedError(
            f"parite cosinus insuffisante: {parity.min_cosine} < {PARITY_MIN_COSINE}"
        )

    encoded = embed.embed_texts(
        texts,
        model=model,
        tokenizer=tokenizer,
        device="cuda",
        dtype="bfloat16",
        window_tokens=WINDOW_TOKENS,
        batch_windows=BATCH_WINDOWS,
        max_tokens_per_batch=MAX_TOKENS_PER_BATCH,
        revision=revision,
    )
    embeddings = np.asarray(encoded["embeddings"], dtype=np.float32)
    if embeddings.ndim != 2 or embeddings.shape[1] != EMBEDDING_DIM:
        raise EmbedError(f"embeddings de forme invalide: {embeddings.shape}")
    if not bool(np.isfinite(embeddings).all()):
        raise EmbedError("embeddings finaux non finis")
    if embeddings.shape[0] != len(items):
        raise EmbedError("nombre d'embeddings different du nombre d'items")
    elapsed_s = max(time.monotonic() - started, 1e-6)

    np.savez_compressed(
        output_dir / "embeddings_fp16.npz",
        embeddings=embeddings.astype(np.float16),
        item_ids=np.asarray(item_ids, dtype=np.str_),
        shape=np.asarray([len(item_ids), EMBEDDING_DIM], dtype=np.int32),
    )
    index_payload = {
        "model_id": MODEL_ID,
        "revision": MODEL_REVISION,
        "license": MODEL_LICENSE,
        "window_tokens": WINDOW_TOKENS,
        "batch_windows": BATCH_WINDOWS,
        "dtype": "float16",
        "embedding_dim": EMBEDDING_DIM,
        "item_ids": item_ids,
        "row_by_item_id": {item_id: row for row, item_id in enumerate(item_ids)},
        "window_counts": encoded["window_counts"],
        "token_counts": encoded["token_counts"],
        "truncated": encoded["truncated"],
    }
    (output_dir / "embed_index.json").write_text(
        json.dumps(index_payload, indent=2, sort_keys=True, allow_nan=False) + "\n",
        encoding="utf-8",
    )
    peak_vram_mb = 0.0
    try:
        import torch

        if torch.cuda.is_available():
            peak_vram_mb = float(torch.cuda.max_memory_allocated()) / (1024.0 * 1024.0)
    except Exception:
        peak_vram_mb = 0.0
    pilot_metrics = pilot_b4.summarize_benchmark(
        n_vectors=len(item_ids),
        n_tokens=sum(int(value) for value in encoded["token_counts"]),
        elapsed_s=elapsed_s,
        transfer_s=0.0,
        peak_vram_mb=peak_vram_mb,
        parity_report=parity.to_dict(),
    )
    pilot_metrics.update(
        {
            "model_id": MODEL_ID,
            "revision": MODEL_REVISION,
            "license": MODEL_LICENSE,
            "window_tokens": WINDOW_TOKENS,
            "batch_windows": BATCH_WINDOWS,
            "truncated_fraction": (
                sum(1 for flag in encoded["truncated"] if flag) / len(item_ids)
                if item_ids
                else 0.0
            ),
            "device": "cuda",
            "dtype_compute": "bfloat16",
            "dtype_storage": "float16",
        }
    )
    (output_dir / "pilot_metrics.json").write_text(
        json.dumps(pilot_metrics, indent=2, sort_keys=True, allow_nan=False) + "\n",
        encoding="utf-8",
    )
    manifest = build_manifest(
        output_dir,
        model_name="code-rank-embed-b4",
        artifact_type="tokenizer",
        ir_version="1",
        git_commit=str(payload.get("git_commit", "unknown")),
        metrics=pilot_metrics,
        files=["embeddings_fp16.npz", "embed_index.json", "pilot_metrics.json"],
    )
    manifest_path = write_manifest(manifest, output_dir / "manifest.json")
    return {
        "manifest_sha256": sha256_file(manifest_path),
        "elapsed_s": elapsed_s,
        "pilot_metrics": pilot_metrics,
        "parity": parity.to_dict(),
        "model_id": MODEL_ID,
        "revision": MODEL_REVISION,
        "n_vectors": len(item_ids),
        "files": ["embed_index.json", "embeddings_fp16.npz", "pilot_metrics.json"],
    }


def _default_remote_embed_runner(
    *,
    staging: Path,
    texts_payload: Sequence[Mapping[str, Any]],
    volume_name: str,
    job_id: str,
    timeout_s: float,
    git_commit: str = "unknown",
    **_kwargs: Any,
) -> dict[str, Any]:
    import modal

    payload_bytes = b"".join(
        (
            json.dumps(
                {"item_id": str(item["item_id"]), "source": str(item["source"])},
                sort_keys=True,
                ensure_ascii=False,
            )
            + "\n"
        ).encode("utf-8")
        for item in texts_payload
    )
    volume = modal.Volume.from_name(volume_name, create_if_missing=True)
    with volume.batch_upload() as batch:
        batch.put_file(io.BytesIO(payload_bytes), "/inputs.jsonl")
    app = modal.App("sci-ml-phase4-embed")
    params = {
        "job_id": job_id,
        "volume_name": volume_name,
        "model_id": MODEL_ID,
        "revision": MODEL_REVISION,
        "inputs_path": "/artifacts/inputs.jsonl",
        "output_dir": REMOTE_OUTPUT_DIR,
        "git_commit": git_commit,
        "timeout_s": int(timeout_s),
    }

    @app.function(
        image=build_phase4_image(),
        gpu="L4",
        cpu=2.0,
        memory=8192,
        max_containers=1,
        retries=0,
        timeout=int(timeout_s),
        serialized=True,
        volumes={"/artifacts": volume},
    )
    def embed_job(parameters: dict[str, Any]) -> dict[str, Any]:
        from sci_ml_jobs.remote_modal import (
            _commit_remote_volume,
            _reload_remote_volume,
            _remote_embed_core,
        )

        _reload_remote_volume(str(parameters["volume_name"]))
        result = _remote_embed_core(parameters)
        _commit_remote_volume(str(parameters["volume_name"]))
        return result

    with app.run():
        result = embed_job.remote(params)
    _download_volume_output(volume, staging)
    return dict(result) if isinstance(result, Mapping) else {}


def execute_modal_embed_b4(
    texts_payload: Sequence[Mapping[str, Any]],
    destination: str | Path,
    db_path: str | Path | None = None,
    *,
    credit_usd: float | None = None,
    spend_limit_usd: float | None = 0.0,
    timeout_s: float = EMBED_MAX_TIMEOUT_S,
    budget_cap_usd: float = DEFAULT_PILOT_B4_CAP_USD,
    execute_real: bool = False,
    remote_runner: Callable[..., Mapping[str, Any] | None] | None = None,
    volume_cleaner: Callable[[str], None] | None = None,
    git_commit: str = "unknown",
) -> dict[str, Any]:
    """Execute le pilote B4 (ou son dry-run) sous garde-fous budgetaires."""
    if (
        isinstance(timeout_s, bool)
        or not isinstance(timeout_s, (int, float))
        or not math.isfinite(float(timeout_s))
        or float(timeout_s) <= 0.0
        or float(timeout_s) > EMBED_MAX_TIMEOUT_S
    ):
        raise RemoteModalError(
            f"timeout_s pilote B4 doit etre dans (0, {EMBED_MAX_TIMEOUT_S}]"
        )
    if (
        isinstance(budget_cap_usd, bool)
        or not isinstance(budget_cap_usd, (int, float))
        or not math.isfinite(float(budget_cap_usd))
        or float(budget_cap_usd) <= 0.0
        or float(budget_cap_usd) >= PILOT_B4_BUDGET_LIMIT_USD
    ):
        raise RemoteModalError(
            f"budget_cap_usd pilote B4 doit etre strictement < "
            f"{PILOT_B4_BUDGET_LIMIT_USD:.2f} $"
        )
    if not isinstance(texts_payload, Sequence) or isinstance(texts_payload, (str, bytes)):
        raise RemoteModalError("texts_payload doit etre une sequence d'objets {item_id, source}")
    normalized_payload: list[dict[str, str]] = []
    seen_ids: set[str] = set()
    for item in texts_payload:
        if not isinstance(item, Mapping):
            raise RemoteModalError("chaque item de texts_payload doit etre un objet")
        item_id = item.get("item_id")
        source = item.get("source")
        if not isinstance(item_id, str) or not item_id:
            raise RemoteModalError("item_id requis dans texts_payload")
        if not isinstance(source, str) or not source:
            raise RemoteModalError("source requise dans texts_payload")
        if item_id in seen_ids:
            raise RemoteModalError(f"item_id duplique dans texts_payload: {item_id}")
        seen_ids.add(item_id)
        normalized_payload.append({"item_id": item_id, "source": source})

    result = _run_remote_job(
        kind="pilot_b4",
        model_name="code-rank-embed-b4",
        destination=destination,
        db_path=db_path,
        credit_usd=credit_usd,
        spend_limit_usd=spend_limit_usd,
        timeout_s=float(timeout_s),
        max_timeout_s=EMBED_MAX_TIMEOUT_S,
        budget_cap_usd=float(budget_cap_usd),
        execute_real=execute_real,
        remote_runner=remote_runner,
        volume_cleaner=volume_cleaner,
        default_runner=_default_remote_embed_runner,
        runner_kwargs={
            "texts_payload": normalized_payload,
            "git_commit": git_commit,
        },
        plan_extra={
            "model_id": MODEL_ID,
            "revision": MODEL_REVISION,
            "license": MODEL_LICENSE,
            "window_tokens": WINDOW_TOKENS,
            "batch_windows": BATCH_WINDOWS,
            "parity_min_cosine": PARITY_MIN_COSINE,
            "n_texts": len(normalized_payload),
            "pilot_budget_usd": PILOT_B4_BUDGET_LIMIT_USD,
        },
        git_commit=git_commit,
    )
    result.setdefault("model_id", MODEL_ID)
    result.setdefault("revision", MODEL_REVISION)
    return result


# --- Execution distante entrainement + export ABI v1 ----------------------


def _json_safe(value: Any) -> Any:
    if isinstance(value, Mapping):
        return {str(key): _json_safe(item) for key, item in value.items()}
    if isinstance(value, (list, tuple)):
        return [_json_safe(item) for item in value]
    if hasattr(value, "item") and not isinstance(value, (str, bytes)):
        try:
            return value.item()
        except Exception:
            return str(value)
    if isinstance(value, float) and not math.isfinite(value):
        return None
    return value


def _remote_train_core(payload: Mapping[str, Any]) -> dict[str, Any]:
    """Corps distant L4: entrainement pair+cost, calibration, audit, export."""
    import hashlib
    import time

    import numpy as np

    from . import export, train_cost, train_pair
    from .manifest import build_manifest, sha256_file, write_manifest

    started = time.monotonic()
    pack_path = Path(
        str(payload.get("train_pack_path", "/artifacts/inputs/train_pack.npz"))
    )
    meta_path = Path(
        str(payload.get("pack_meta_path", "/artifacts/inputs/pack_meta.json"))
    )
    output_dir = Path(str(payload.get("output_dir", REMOTE_OUTPUT_DIR)))
    output_dir.mkdir(parents=True, exist_ok=True)
    meta = json.loads(meta_path.read_text(encoding="utf-8"))
    data = np.load(pack_path, allow_pickle=False)

    import torch

    semantic_records = list(meta.get("semantic_records", []))
    cost_records = list(meta.get("cost_records", []))
    view_x = np.asarray(data["view_x"], dtype=np.float32)
    view_valid = np.asarray(data["view_valid"], dtype=np.float32)
    view_modalities = np.asarray(data["view_modalities"], dtype=np.float32)
    cost_pooled = np.asarray(data["cost_pooled"], dtype=np.float32)
    cost_context = np.asarray(data["cost_context"], dtype=np.float32)
    cost_valid = np.asarray(data["cost_valid"], dtype=np.float32)

    def tensor(values: Any) -> Any:
        return torch.tensor(np.asarray(values, dtype=np.float32))

    pair_train: list[dict[str, Any]] = []
    pair_tune: list[dict[str, Any]] = []
    for index, record in enumerate(semantic_records):
        views_tensors = [
            (
                tensor(view_x[index, view_index]),
                tensor(view_valid[index, view_index]),
                tensor(view_modalities[index, view_index]),
            )
            for view_index in range(4)
        ]
        entry = {
            "label": str(record.get("label", "F")),
            "views_tensors": views_tensors,
            "critical_unknown_fraction": float(
                record.get("critical_unknown_fraction", 0.0)
            ),
        }
        split = str(record.get("split", ""))
        subsplit = str(record.get("subsplit", ""))
        if split == "train":
            pair_train.append(entry)
        elif split == "validation" and subsplit == "tune":
            pair_tune.append(entry)

    pair_result = train_pair.train_pair_torch(
        pair_train,
        pair_tune,
        epochs=int(payload.get("pair_epochs", 12)),
        batch_size=int(payload.get("pair_batch_size", 128)),
        learning_rate=float(payload.get("learning_rate", 3e-4)),
        seed=int(payload.get("seed", 42)),
    )
    pair_weights = pair_result["weights"]

    def pair_view_logits(index: int) -> list[tuple[float, float]]:
        logits: list[tuple[float, float]] = []
        for view_index in range(4):
            raw = train_pair.pair_forward_logits(
                pair_weights,
                view_x[index, view_index].tolist(),
                view_valid[index, view_index].tolist(),
                view_modalities[index, view_index].tolist(),
            )
            logits.append((float(raw[0]), float(raw[1])))
        return logits

    pair_prob_records: dict[str, list[dict[str, Any]]] = {
        "tune": [],
        "calib_temp": [],
        "calib_conformal": [],
        "audit": [],
    }
    for index, record in enumerate(semantic_records):
        if str(record.get("split", "")) != "validation":
            continue
        subsplit = str(record.get("subsplit", ""))
        if subsplit not in pair_prob_records:
            continue
        pair_prob_records[subsplit].append(
            {
                "label": str(record.get("label", "")),
                "views": pair_view_logits(index),
                "critical_unknown_fraction": float(
                    record.get("critical_unknown_fraction", 0.0)
                ),
            }
        )
    temperatures = train_pair.fit_temperatures(
        pair_prob_records["calib_temp"],
        min_temperature=float(payload.get("min_temperature", 0.05)),
        max_temperature=float(payload.get("max_temperature", 20.0)),
    )
    temperature = float(temperatures["temperature"])
    temperature_f = float(temperatures["temperature_f"])
    alpha = float(payload.get("alpha", 0.05))
    q_pair = train_pair.conformal_pair_quantiles(
        pair_prob_records["calib_conformal"],
        temperature,
        temperature_f,
        alpha=alpha,
    )
    monotone_calibration = [
        train_pair.project_monotone_r0_r3(
            record["views"], temperature, temperature_f
        ).to_dict()
        for record in pair_prob_records["calib_temp"]
    ]
    pair_audit = train_pair.audit_pair_predictions(
        pair_prob_records["audit"],
        temperature=temperature,
        temperature_f=temperature_f,
        q_pair_r0_r3=q_pair,
        alpha=alpha,
        tau=float(payload.get("tau", 0.9)),
        max_f=float(payload.get("max_f", 0.2)),
    )

    cost_train: list[dict[str, Any]] = []
    for index, record in enumerate(cost_records):
        entry = {
            "pooled": cost_pooled[index].tolist(),
            "context": cost_context[index].tolist(),
            "valid": cost_valid[index].tolist(),
            "class_targets": record.get("class_targets"),
            "quantile_targets": record.get("quantile_targets"),
            "flag_targets": record.get("flag_targets"),
        }
        if str(record.get("split", "")) == "train":
            cost_train.append(entry)
    cost_result = train_cost.train_cost_torch(
        cost_train,
        epochs=int(payload.get("cost_epochs", 12)),
        learning_rate=float(payload.get("learning_rate", 3e-4)),
        seed=int(payload.get("seed", 42)),
    )
    cost_weights = cost_result["weights"]

    def cost_outputs(index: int) -> dict[str, list[float]]:
        return train_cost.cost_forward(
            cost_pooled[index].tolist(),
            cost_context[index].tolist(),
            cost_valid[index].tolist(),
            cost_weights,
        )

    conformal_cost_records: list[dict[str, Any]] = []
    audit_cost_records: list[dict[str, Any]] = []
    for index, record in enumerate(cost_records):
        if str(record.get("split", "")) != "validation":
            continue
        subsplit = str(record.get("subsplit", ""))
        outputs = cost_outputs(index)
        if subsplit == "calib_conformal":
            conformal_cost_records.append(
                {
                    "targets": record.get("quantile_targets"),
                    "raw_quantiles": outputs["quantiles"],
                }
            )
        if subsplit == "audit":
            flags = outputs["flags"]
            audit_cost_records.append(
                {
                    "is_optimal": bool(record.get("is_optimal", False)),
                    "is_improvement": bool(record.get("is_improvement", False)),
                    "gap_ok": bool(record.get("gap_ok", True)),
                    "opaque_dominant": bool(record.get("opaque_dominant", False)),
                    "prob_already_optimal": train_pair.sigmoid(float(flags[0])),
                    "uncertainty": train_pair.sigmoid(float(flags[1])),
                }
            )
    q_cost = train_cost.conformal_cost_widening(
        conformal_cost_records, alpha=alpha
    )
    cost_audit = train_cost.audit_cost_predictions(audit_cost_records)

    pair_mean = meta.get("feature_stats", {}).get("mean")
    pair_std = meta.get("feature_stats", {}).get("std")
    if not isinstance(pair_mean, list) or len(pair_mean) != train_pair.PAIR_FEATURE_DIM:
        pair_mean = [0.0] * train_pair.PAIR_FEATURE_DIM
    if not isinstance(pair_std, list) or len(pair_std) != train_pair.PAIR_FEATURE_DIM:
        pair_std = [1.0] * train_pair.PAIR_FEATURE_DIM
    mean = [float(value) for value in pair_mean]
    std = [float(value) if float(value) > 0.0 else 1.0 for value in pair_std]

    encoder_sha256 = meta.get("encoder_sha256")
    if not (
        isinstance(encoder_sha256, str)
        and len(encoder_sha256) == 64
        and all(char in "0123456789abcdefABCDEF" for char in encoder_sha256)
    ):
        encoder_sha256 = hashlib.sha256(
            f"{MODEL_ID}:{MODEL_REVISION}".encode()
        ).hexdigest()
    split_sha256 = meta.get("split_sha256")
    if not (
        isinstance(split_sha256, str)
        and len(split_sha256) == 64
        and all(char in "0123456789abcdefABCDEF" for char in split_sha256)
    ):
        split_sha256 = hashlib.sha256(
            json.dumps(
                [
                    {
                        "example_id": record.get("example_id"),
                        "split": record.get("split"),
                        "subsplit": record.get("subsplit"),
                    }
                    for record in semantic_records
                ]
            ).encode()
        ).hexdigest()

    audit_passed = bool(
        pair_audit.get("audit_passed") and cost_audit.get("audit_passed")
    )
    tau = float(payload.get("tau", 0.9))
    max_f = float(payload.get("max_f", 0.2))
    calibration = export.make_calibration(
        temperature=temperature,
        temperature_f=temperature_f,
        tau=tau,
        max_f=max_f,
        q_pair_r0_r3=q_pair,
        q_cost=q_cost,
        audit_passed=audit_passed,
        encoder_sha256=encoder_sha256,
        split_sha256=split_sha256,
        alpha=alpha,
        blast_version=int(meta.get("blast_version", 1)),
    )
    weights = {**pair_weights, **cost_weights}
    model_name = str(payload.get("model_name", "sci-poc-v1"))
    git_commit = str(payload.get("git_commit", "unknown"))
    metrics = _json_safe(
        {
            "pair_audit": pair_audit,
            "cost_audit": cost_audit,
            "audit_passed": audit_passed,
            "best_validation_loss": pair_result.get("best_validation_loss"),
            "n_pair_train": len(pair_train),
            "n_cost_train": len(cost_train),
            "temperature": temperature,
            "temperature_f": temperature_f,
        }
    )
    manifest = export.export_bundle(
        output_dir,
        weights,
        calibration,
        mean=mean,
        std=std,
        model_name=model_name,
        git_commit=git_commit,
        metrics=metrics,
    )
    train_metrics = _json_safe(
        {
            "pair_history": pair_result.get("history", []),
            "cost_history": cost_result.get("history", []),
            "best_validation_loss": pair_result.get("best_validation_loss"),
            "calibration": {
                "temperature": temperature,
                "temperature_f": temperature_f,
                "tau": tau,
                "max_f": max_f,
                "q_pair_r0_r3": q_pair,
                "q_cost": q_cost,
                "alpha": alpha,
            },
            "pair_audit": pair_audit,
            "cost_audit": cost_audit,
            "monotone_calibration_count": len(monotone_calibration),
            "n_pair_train": len(pair_train),
            "n_cost_train": len(cost_train),
            "model_name": model_name,
            "git_commit": git_commit,
        }
    )
    train_metrics_path = output_dir / "train_metrics.json"
    train_metrics_path.write_text(
        json.dumps(train_metrics, indent=2, sort_keys=True, allow_nan=False) + "\n",
        encoding="utf-8",
    )
    final_manifest = build_manifest(
        output_dir,
        model_name=model_name,
        artifact_type="onnx",
        ir_version="1",
        git_commit=git_commit,
        metrics=metrics,
        created_at_utc=manifest["created_at_utc"],
        files=[*export.REQUIRED_BUNDLE_FILES, "train_metrics.json"],
    )
    manifest_path = write_manifest(final_manifest, output_dir / "manifest.json")
    elapsed_s = max(time.monotonic() - started, 1e-6)
    return {
        "manifest_sha256": sha256_file(manifest_path),
        "elapsed_s": elapsed_s,
        "train_metrics": train_metrics,
        "calibration": calibration,
        "files": sorted(
            [*export.REQUIRED_BUNDLE_FILES, "manifest.json", "train_metrics.json"]
        ),
    }


def _default_remote_train_runner(
    *,
    staging: Path,
    train_pack_path: str | Path,
    pack_meta_path: str | Path,
    volume_name: str,
    job_id: str,
    timeout_s: float,
    model_name: str = "sci-poc-v1",
    git_commit: str = "unknown",
    **_kwargs: Any,
) -> dict[str, Any]:
    import modal

    volume = modal.Volume.from_name(volume_name, create_if_missing=True)
    with volume.batch_upload() as batch:
        batch.put_file(str(train_pack_path), "/inputs/train_pack.npz")
        batch.put_file(str(pack_meta_path), "/inputs/pack_meta.json")
    app = modal.App("sci-ml-phase4-train")
    params = {
        "job_id": job_id,
        "volume_name": volume_name,
        "train_pack_path": "/artifacts/inputs/train_pack.npz",
        "pack_meta_path": "/artifacts/inputs/pack_meta.json",
        "output_dir": REMOTE_OUTPUT_DIR,
        "model_name": model_name,
        "git_commit": git_commit,
        "timeout_s": int(timeout_s),
    }

    @app.function(
        image=build_phase4_image(),
        gpu="L4",
        cpu=2.0,
        memory=8192,
        max_containers=1,
        retries=0,
        timeout=int(timeout_s),
        serialized=True,
        volumes={"/artifacts": volume},
    )
    def train_job(parameters: dict[str, Any]) -> dict[str, Any]:
        from sci_ml_jobs.remote_modal import (
            _commit_remote_volume,
            _reload_remote_volume,
            _remote_train_core,
        )

        _reload_remote_volume(str(parameters["volume_name"]))
        result = _remote_train_core(parameters)
        _commit_remote_volume(str(parameters["volume_name"]))
        return result

    with app.run():
        result = train_job.remote(params)
    _download_volume_output(volume, staging)
    return dict(result) if isinstance(result, Mapping) else {}


def execute_modal_train_bundle(
    train_pack_path: str | Path,
    pack_meta_path: str | Path,
    destination: str | Path,
    db_path: str | Path | None = None,
    *,
    credit_usd: float | None = None,
    spend_limit_usd: float | None = 0.0,
    timeout_s: float = TRAIN_MAX_TIMEOUT_S,
    budget_cap_usd: float = 10.0,
    execute_real: bool = False,
    model_name: str = "sci-poc-v1",
    git_commit: str = "unknown",
    remote_runner: Callable[..., Mapping[str, Any] | None] | None = None,
    volume_cleaner: Callable[[str], None] | None = None,
) -> dict[str, Any]:
    """Execute l'entrainement Phase 4 L4 (ou son dry-run) et exporte ABI v1."""
    if (
        isinstance(timeout_s, bool)
        or not isinstance(timeout_s, (int, float))
        or not math.isfinite(float(timeout_s))
        or float(timeout_s) <= 0.0
        or float(timeout_s) > TRAIN_MAX_TIMEOUT_S
    ):
        raise RemoteModalError(
            f"timeout_s entrainement doit etre dans (0, {TRAIN_MAX_TIMEOUT_S}]"
        )
    pack = Path(train_pack_path)
    meta = Path(pack_meta_path)
    if not pack.is_file():
        raise RemoteModalError(f"train_pack introuvable: {pack}")
    if not meta.is_file():
        raise RemoteModalError(f"pack_meta introuvable: {meta}")
    result = _run_remote_job(
        kind="train_bundle",
        model_name=model_name,
        destination=destination,
        db_path=db_path,
        credit_usd=credit_usd,
        spend_limit_usd=spend_limit_usd,
        timeout_s=float(timeout_s),
        max_timeout_s=TRAIN_MAX_TIMEOUT_S,
        budget_cap_usd=float(budget_cap_usd),
        execute_real=execute_real,
        remote_runner=remote_runner,
        volume_cleaner=volume_cleaner,
        default_runner=_default_remote_train_runner,
        runner_kwargs={
            "train_pack_path": pack,
            "pack_meta_path": meta,
            "model_name": model_name,
            "git_commit": git_commit,
        },
        plan_extra={
            "model_name": model_name,
            "train_pack": str(pack),
            "pack_meta": str(meta),
        },
        git_commit=git_commit,
    )
    result.setdefault("model_name", model_name)
    return result


# --- Orchestration commune reservation/cleanup/settle ---------------------


def _run_remote_job(
    *,
    kind: str,
    model_name: str,
    destination: str | Path,
    db_path: str | Path | None,
    credit_usd: float | None,
    spend_limit_usd: float | None,
    timeout_s: float,
    max_timeout_s: float,
    budget_cap_usd: float,
    execute_real: bool,
    remote_runner: Callable[..., Mapping[str, Any] | None] | None,
    volume_cleaner: Callable[[str], None] | None,
    default_runner: Callable[..., Mapping[str, Any] | None],
    runner_kwargs: Mapping[str, Any],
    plan_extra: Mapping[str, Any],
    git_commit: str,
) -> dict[str, Any]:
    guards = validate_execution_guards(
        execute_real=execute_real,
        gpu="L4",
        timeout_s=timeout_s,
        budget_cap_usd=budget_cap_usd,
        margin_ratio=DEFAULT_MARGIN_RATIO,
        spend_limit_usd=spend_limit_usd,
        credit_usd=credit_usd,
    )
    resolved_db = resolve_db_path(db_path)
    registry = BudgetRegistry(
        resolved_db,
        budget_cap_usd=guards["effective_cap_usd"],
        margin_ratio=DEFAULT_MARGIN_RATIO,
        max_timeout_s=max(DEFAULT_MAX_TIMEOUT_S, max_timeout_s),
        lease_grace_s=DEFAULT_LEASE_GRACE_S,
    )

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
                    "job_kind": kind,
                    "job_id": job_id,
                    "gpu_profile": "L4",
                    "timeout_s": timeout_s,
                    "margin_ratio": DEFAULT_MARGIN_RATIO,
                    "reserved_cost_usd": reservation.reserved_cost_usd,
                    "budget_cap_usd": guards["effective_cap_usd"],
                    "max_containers": 1,
                    "retries": 0,
                    "model_name": model_name,
                    "git_commit": git_commit,
                    "temporary_volume": volume_name,
                    "cleanup_argv": modal_app.cleanup_command(job_id),
                    "network_calls": 0,
                    "gpu_execution": False,
                    **dict(plan_extra),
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
        dest = Path(destination)
        dest.parent.mkdir(parents=True, exist_ok=True)
        staging = Path(tempfile.mkdtemp(prefix=f".staging-{job_id}-", dir=dest.parent))
        runner = remote_runner if remote_runner is not None else default_runner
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
        remote_result: dict[str, Any] = {}
        primary_error: BaseException | None = None
        cleanup_error: BaseException | None = None
        settle_error: BaseException | None = None

        try:
            try:
                raw_result = runner(
                    staging=staging,
                    volume_name=volume_name,
                    job_id=job_id,
                    timeout_s=timeout_s,
                    **dict(runner_kwargs),
                )
                if raw_result is not None and not isinstance(raw_result, Mapping):
                    raise CampaignVerificationError(
                        "Le resultat distant doit etre un objet JSON"
                    )
                remote_result = dict(raw_result or {})
                actual_cost = _extract_actual_cost(remote_result, reserved_cost)
                expected_digest = remote_result.get("manifest_sha256")
                expected_digest = _validate_sha256_hex(
                    expected_digest, "manifest_sha256"
                )
                verified = verify_downloaded_bundle(
                    staging, expected_manifest_sha256=expected_digest
                )
                manifest_verified = verified["manifest"]
                manifest_sha256 = verified["manifest_sha256"]
                _publish_atomically(staging, dest)
                status = "succeeded"
            except BaseException as exc:  # noqa: BLE001 - cleanup/settle obligatoires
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
                if status == "succeeded":
                    status = "failed"
            try:
                registry.settle(job_id, actual_cost, status)
            except BaseException as exc:  # noqa: BLE001 - remonter apres finally
                settle_error = exc

        if primary_error is not None:
            raise primary_error
        if cleanup_error is not None:
            raise CleanupError(
                f"Nettoyage du volume temporaire {volume_name} echoue: {cleanup_error}"
            ) from cleanup_error
        if settle_error is not None:
            raise RemoteModalError(f"Reglement budget echoue: {settle_error}") from settle_error
        if status != "succeeded" or manifest_verified is None:
            raise RemoteModalError("Job distant non publie")
        final_summary = registry.summary()
        if final_summary.active_count != 0 or final_summary.active_reserved_usd != 0.0:
            raise RemoteModalError(
                "Reservation active residuelle apres settlement du job distant"
            )
        result: dict[str, Any] = {
            "mode": "real",
            "job_kind": kind,
            "job_id": job_id,
            "status": status,
            "gpu_profile": "L4",
            "max_containers": 1,
            "retries": 0,
            "timeout_s": timeout_s,
            "budget_cap_usd": guards["effective_cap_usd"],
            "reserved_cost_usd": reserved_cost,
            "actual_cost_usd": actual_cost,
            "model_name": model_name,
            "git_commit": git_commit,
            "temporary_volume": volume_name,
            "volume_cleanup_performed": True,
            "volume_deleted": True,
            "destination": str(dest),
            "manifest_sha256": manifest_sha256,
            "files": sorted(entry["path"] for entry in manifest_verified["files"]),
            "budget_after": final_summary.to_dict(),
        }
        for key in ("elapsed_s", "pilot_metrics", "train_metrics", "parity"):
            if key in remote_result:
                result[key] = remote_result[key]
        return result


__all__ = [
    "DEFAULT_PILOT_B4_CAP_USD",
    "EMBED_MAX_TIMEOUT_S",
    "PHASE4_IMAGE_SPEC",
    "PHASE4_PIP_PACKAGES",
    "PILOT_B4_BUDGET_LIMIT_USD",
    "REMOTE_OUTPUT_DIR",
    "RemoteModalError",
    "TRAIN_MAX_TIMEOUT_S",
    "build_phase4_image",
    "execute_modal_embed_b4",
    "execute_modal_train_bundle",
]
