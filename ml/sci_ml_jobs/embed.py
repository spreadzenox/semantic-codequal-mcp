"""Pilote B4: helpers fenetrage/parite/classement et encodeur distant paresseux.

Aucun paquet GPU (torch, transformers, numpy, modal) n'est importe a l'import
de ce module. Les helpers de test sont en Python standard et acceptent aussi
des listes/tenseurs NumPy ou PyTorch via ``tolist()``.
"""

from __future__ import annotations

import math
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from typing import Any

from sci_bench.metrics import ranking_metrics

MODEL_ID = "nomic-ai/CodeRankEmbed"
MODEL_REVISION = "98f12e89dacca707cdd54906eaf675dd92d0118f"
MODEL_LICENSE = "MIT"
EMBEDDING_DIM = 768
WINDOW_TOKENS = 192
BATCH_WINDOWS = 64
MAX_TOKENS_PER_BATCH = 12_288
SPECIAL_TOKEN_LIMIT = 8_192
PARITY_MIN_COSINE = 0.999
PILOT_BUDGET_USD = 0.50
PILOT_GPU = "L4"
PILOT_TIMEOUT_S = 1200.0

REMOTE_IMAGE_SPEC: dict[str, Any] = {
    "base": "debian_slim",
    "python_version": "3.12",
    "pip_packages": [
        "torch==2.5.1",
        "transformers==4.46.3",
        "einops==0.8.0",
        "onnx==1.17.0",
        "numpy==2.1.3",
        "scipy==1.14.1",
        "huggingface_hub==0.26.2",
    ],
}


class EmbedError(ValueError):
    """Erreur de contrat d'embedding ou de parite."""


class ParityCheckError(EmbedError):
    """Parite numerique invalide (NaN/Inf ou dimensions incompatibles)."""


@dataclass(frozen=True)
class ParityReport:
    passed: bool
    min_cosine: float
    max_abs_diff: float
    rows: int
    min_cosine_required: float
    non_finite_count: int = 0

    def to_dict(self) -> dict[str, Any]:
        return {
            "passed": self.passed,
            "min_cosine": self.min_cosine,
            "max_abs_diff": self.max_abs_diff,
            "rows": self.rows,
            "min_cosine_required": self.min_cosine_required,
            "non_finite_count": self.non_finite_count,
        }


def _materialize(value: Any) -> Any:
    if hasattr(value, "detach"):
        value = value.detach()
    if hasattr(value, "cpu"):
        value = value.cpu()
    if hasattr(value, "tolist"):
        return value.tolist()
    return value


def _as_rows(value: Any, name: str) -> list[list[float]]:
    materialized = _materialize(value)
    if not isinstance(materialized, (list, tuple)):
        materialized = list(materialized)
    if not materialized:
        raise ParityCheckError(f"{name}: aucune valeur")
    first = materialized[0]
    rows_raw = list(materialized) if isinstance(first, (list, tuple)) else [materialized]
    rows: list[list[float]] = []
    width: int | None = None
    non_finite = 0
    for row_index, row_raw in enumerate(rows_raw):
        row_list = list(row_raw) if not isinstance(row_raw, (list, tuple)) else list(row_raw)
        if not row_list:
            raise ParityCheckError(f"{name}[{row_index}]: ligne vide")
        if width is None:
            width = len(row_list)
        elif len(row_list) != width:
            raise ParityCheckError(f"{name}: largeurs de lignes differentes")
        row: list[float] = []
        for item in row_list:
            if isinstance(item, bool) or not isinstance(item, (int, float)):
                raise ParityCheckError(f"{name}: valeur non numerique {item!r}")
            number = float(item)
            if not math.isfinite(number):
                non_finite += 1
            row.append(number)
        rows.append(row)
    if non_finite:
        raise ParityCheckError(f"{name}: {non_finite} valeur(s) NaN/Inf rejetee(s)")
    return rows


def window_token_ids(
    token_ids: Sequence[int],
    *,
    window_tokens: int = WINDOW_TOKENS,
    max_windows: int | None = None,
) -> list[list[int]]:
    """Decoupe une sequence en fenetres de ``window_tokens`` tokens utiles (192)."""
    if isinstance(window_tokens, bool) or not isinstance(window_tokens, int):
        raise EmbedError("window_tokens doit etre un entier")
    if window_tokens <= 0:
        raise EmbedError("window_tokens doit etre > 0")
    if max_windows is not None:
        if isinstance(max_windows, bool) or not isinstance(max_windows, int):
            raise EmbedError("max_windows doit etre un entier")
        if max_windows < 0:
            raise EmbedError("max_windows doit etre >= 0")
    tokens = [int(token) for token in token_ids]
    if not tokens:
        return []
    windows = [
        tokens[start : start + window_tokens]
        for start in range(0, len(tokens), window_tokens)
    ]
    if max_windows is not None:
        windows = windows[:max_windows]
    return windows


def pad_window_batch(
    windows: Sequence[Sequence[int]],
    *,
    pad_token_id: int = 0,
    padded_length: int | None = None,
) -> tuple[list[list[int]], list[list[int]]]:
    """Padding homogene d'un lot de fenetres avec masque d'attention actif."""
    if not windows:
        return [], []
    longest = max(len(window) for window in windows)
    target = longest if padded_length is None else max(longest, int(padded_length))
    padded_ids: list[list[int]] = []
    attention: list[list[int]] = []
    for window in windows:
        ids = [int(token) for token in window]
        useful = len(ids)
        padded_ids.append(ids + [int(pad_token_id)] * (target - useful))
        attention.append([1] * useful + [0] * (target - useful))
    return padded_ids, attention


def cosine_similarity(left: Sequence[float], right: Sequence[float]) -> float:
    left_row = _as_rows(left, "left")[0]
    right_row = _as_rows(right, "right")[0]
    if len(left_row) != len(right_row):
        raise EmbedError("vecteurs de dimensions differentes")
    dot = sum(a * b for a, b in zip(left_row, right_row, strict=True))
    norm_left = math.sqrt(sum(value * value for value in left_row))
    norm_right = math.sqrt(sum(value * value for value in right_row))
    if norm_left == 0.0 and norm_right == 0.0:
        return 1.0
    if norm_left == 0.0 or norm_right == 0.0:
        return 0.0
    return max(-1.0, min(1.0, dot / (norm_left * norm_right)))


def parity_cosine_check(
    reference: Any,
    candidate: Any,
    *,
    min_cosine: float = PARITY_MIN_COSINE,
) -> ParityReport:
    """Verifie cosine(ligne FP32, ligne basse precision) >= min_cosine, NaN rejete."""
    if not (math.isfinite(min_cosine) and min_cosine > 0.0):
        raise EmbedError("min_cosine doit etre > 0")
    ref_rows = _as_rows(reference, "reference")
    cand_rows = _as_rows(candidate, "candidate")
    if len(ref_rows) != len(cand_rows):
        raise ParityCheckError(
            f"nombre de lignes different: {len(ref_rows)} vs {len(cand_rows)}"
        )
    min_value = 1.0
    max_diff = 0.0
    for ref_row, cand_row in zip(ref_rows, cand_rows, strict=True):
        if len(ref_row) != len(cand_row):
            raise ParityCheckError("dimensions de vecteurs differentes")
        cosine = cosine_similarity(ref_row, cand_row)
        min_value = min(min_value, cosine)
        for a, b in zip(ref_row, cand_row, strict=True):
            max_diff = max(max_diff, abs(a - b))
    passed = math.isfinite(min_value) and min_value >= min_cosine
    return ParityReport(
        passed=passed,
        min_cosine=min_value,
        max_abs_diff=max_diff,
        rows=len(ref_rows),
        min_cosine_required=min_cosine,
    )


def _corpus_items(corpus: Any) -> list[tuple[Any, list[float]]]:
    items: list[tuple[Any, list[float]]] = []
    iterable = corpus.items() if isinstance(corpus, Mapping) else corpus
    for item in iterable:
        if isinstance(item, Mapping):
            identifier = item.get("id", item.get("doc_id"))
            vector = item.get("vector", item.get("embedding"))
        else:
            identifier, vector = item
        items.append((identifier, _as_rows(vector, f"corpus[{identifier}]")[0]))
    return items


def cosine_ranking(
    query: Any,
    corpus: Any,
    *,
    k: int = 10,
    exclude_id: Any = None,
) -> list[tuple[Any, float]]:
    """Classement B4 par cosinus brut, tri deterministe (-score, id)."""
    if isinstance(k, bool) or not isinstance(k, int) or k <= 0:
        raise EmbedError("k doit etre un entier > 0")
    query_vector = _as_rows(query, "query")[0]
    scored: list[tuple[Any, float]] = []
    for identifier, vector in _corpus_items(corpus):
        if exclude_id is not None and identifier == exclude_id:
            continue
        scored.append((identifier, cosine_similarity(query_vector, vector)))
    scored.sort(key=lambda entry: (-entry[1], str(entry[0])))
    return scored[:k]


def evaluate_b4(
    queries: Sequence[Mapping[str, Any]],
    corpus: Any,
    *,
    ks: Sequence[int] = (1, 5, 10, 50),
    exclude_self: bool = True,
) -> dict[str, Any]:
    """Calcule Recall@k/MRR/MAP B4 via ``sci_bench.metrics.ranking_metrics``."""
    max_k = max(ks)
    metric_queries: list[dict[str, Any]] = []
    truncated = 0
    for query in queries:
        query_id = query.get("id", query.get("query_id"))
        vector = query.get("vector", query.get("embedding"))
        relevant = query.get("relevant", query.get("relevant_ids", ()))
        ranking = cosine_ranking(
            vector,
            corpus,
            k=max_k,
            exclude_id=query_id if exclude_self else None,
        )
        ranked_ids = [identifier for identifier, _ in ranking]
        if query.get("truncated") or query.get("out_of_context"):
            truncated += 1
        metric_queries.append(
            {
                "relevant": list(relevant) if not isinstance(relevant, str) else [relevant],
                "ranked": ranked_ids,
                "candidate_count": len(ranked_ids),
            }
        )
    metrics = ranking_metrics(metric_queries, ks=ks).to_dict()
    metrics["truncated_fraction"] = truncated / len(queries) if queries else None
    return metrics


def _sha256_directory(path: str) -> str:
    import hashlib
    from pathlib import Path

    root = Path(path)
    if not root.is_dir():
        raise EmbedError(f"repertoire de code audite introuvable: {path}")
    digest = hashlib.sha256()
    for file_path in sorted(root.rglob("*.py")):
        digest.update(file_path.relative_to(root).as_posix().encode("utf-8"))
        digest.update(b"\0")
        digest.update(file_path.read_bytes())
        digest.update(b"\0")
    return digest.hexdigest()


def verify_model_revision(revision: str) -> str:
    if revision != MODEL_REVISION:
        raise EmbedError(
            f"revision {revision!r} refusee: epingler {MODEL_REVISION}"
        )
    return revision


def build_remote_image() -> Any:
    """Image Modal distante paresseuse (Python 3.12 + paquets GPU epingles)."""
    import modal

    return modal.Image.debian_slim(
        python_version=REMOTE_IMAGE_SPEC["python_version"]
    ).pip_install(*REMOTE_IMAGE_SPEC["pip_packages"])


def load_encoder(
    model_id: str = MODEL_ID,
    revision: str = MODEL_REVISION,
    *,
    device: str = "cuda",
    dtype: str = "bfloat16",
    audited_code_dir: str | None = None,
    audited_code_sha256: str | None = None,
) -> tuple[Any, Any]:
    """Charge CodeRankEmbed sans code distant opaque non verifie (import paresseux)."""
    verify_model_revision(revision)
    if model_id != MODEL_ID:
        raise EmbedError(f"modele {model_id!r} non allowliste")
    trust_remote_code = False
    if audited_code_dir is not None:
        if not audited_code_sha256:
            raise EmbedError("audited_code_sha256 requis avec audited_code_dir")
        actual = _sha256_directory(audited_code_dir)
        if actual != audited_code_sha256.lower():
            raise EmbedError("code local audite: digest divergent")
        trust_remote_code = True
    elif audited_code_sha256 is not None:
        raise EmbedError("audited_code_dir requis avec audited_code_sha256")

    import torch
    from transformers import AutoModel, AutoTokenizer

    source = audited_code_dir if trust_remote_code else model_id
    tokenizer = AutoTokenizer.from_pretrained(
        source,
        revision=None if trust_remote_code else revision,
        trust_remote_code=trust_remote_code,
    )
    model = AutoModel.from_pretrained(
        source,
        revision=None if trust_remote_code else revision,
        trust_remote_code=trust_remote_code,
    )
    torch_dtype = getattr(torch, dtype)
    model = model.to(device=device, dtype=torch_dtype)
    model.eval()
    return model, tokenizer


def embed_texts(
    texts: Sequence[str],
    *,
    model: Any = None,
    tokenizer: Any = None,
    device: str = "cuda",
    dtype: str = "bfloat16",
    window_tokens: int = WINDOW_TOKENS,
    batch_windows: int = BATCH_WINDOWS,
    max_tokens_per_batch: int = MAX_TOKENS_PER_BATCH,
    revision: str = MODEL_REVISION,
) -> dict[str, Any]:
    """Encode des textes en fenetres de 192 tokens, pooling puis L2 FP32.

    Importe torch/transformers uniquement a l'appel (branche GPU reelle).
    """
    import torch

    if model is None or tokenizer is None:
        model, tokenizer = load_encoder(revision=revision, device=device, dtype=dtype)
    if batch_windows <= 0 or max_tokens_per_batch <= 0:
        raise EmbedError("bornes de lots invalides")
    autocast_dtype = getattr(torch, dtype)
    embeddings: list[list[float]] = []
    window_counts: list[int] = []
    token_counts: list[int] = []
    truncated_flags: list[bool] = []
    with torch.no_grad():
        for text in texts:
            encoded = tokenizer.encode(text, add_special_tokens=False)
            windows = window_token_ids(encoded, window_tokens=window_tokens)
            truncated = len(windows) > batch_windows
            windows = windows[:batch_windows]
            if not windows:
                windows = [[]]
            window_vectors: list[list[float]] = []
            weights: list[int] = []
            for start in range(0, len(windows), batch_windows):
                chunk = windows[start : start + batch_windows]
                # Limite les tokens utiles par lot (padding hors budget).
                bounded: list[list[int]] = []
                token_budget = 0
                for window in chunk:
                    if bounded and token_budget + len(window) > max_tokens_per_batch:
                        break
                    bounded.append(window)
                    token_budget += len(window)
                padded, attention = pad_window_batch(
                    bounded, pad_token_id=getattr(tokenizer, "pad_token_id", 0) or 0
                )
                input_ids = torch.tensor(padded, dtype=torch.long, device=device)
                attention_mask = torch.tensor(attention, dtype=torch.long, device=device)
                with torch.autocast(device_type="cuda", dtype=autocast_dtype):
                    outputs = model(input_ids=input_ids, attention_mask=attention_mask)
                hidden = outputs.last_hidden_state.float()
                mask = attention_mask.unsqueeze(-1).float()
                pooled = (hidden * mask).sum(dim=1) / mask.sum(dim=1).clamp_min(1.0)
                norms = pooled.norm(dim=1, keepdim=True).clamp_min(1e-12)
                normalized = (pooled / norms).cpu().tolist()
                window_vectors.extend(normalized)
                weights.extend(max(1, len(window)) for window in bounded)
            if window_vectors:
                total_weight = sum(weights)
                combined = [
                    sum(
                        vector[index] * weight
                        for vector, weight in zip(window_vectors, weights, strict=True)
                    )
                    / total_weight
                    for index in range(EMBEDDING_DIM)
                ]
                norm = math.sqrt(sum(value * value for value in combined))
                if norm == 0.0:
                    combined = [0.0] * EMBEDDING_DIM
                else:
                    combined = [value / norm for value in combined]
            else:
                combined = [0.0] * EMBEDDING_DIM
            embeddings.append(combined)
            window_counts.append(len(windows))
            token_counts.append(len(encoded))
            truncated_flags.append(truncated)
    return {
        "embeddings": embeddings,
        "window_counts": window_counts,
        "token_counts": token_counts,
        "truncated": truncated_flags,
        "model_id": MODEL_ID,
        "revision": revision,
        "window_tokens": window_tokens,
    }


def compute_b4_metrics(
    queries: Sequence[Mapping[str, Any]],
    corpus: Any,
    *,
    ks: Sequence[int] = (1, 5, 10, 50),
) -> dict[str, Any]:
    """Alias public pour les metriques B4 (cosinus pur, sans supervision)."""
    return evaluate_b4(queries, corpus, ks=ks)
