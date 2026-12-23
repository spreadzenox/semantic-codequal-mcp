"""Axe A: fusion pairwise 328D, MaxSim tuile, calibration et conformal.

Les helpers de ce module sont en Python standard (sans NumPy/PyTorch) afin de
pouvoir etre testes hors ligne sur le VPS. L'entrainement PyTorch reel est
isole dans ``train_pair_torch`` qui importe torch paresseusement.
"""

from __future__ import annotations

import math
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from typing import Any

from sci_bench.metrics import brier_score, ece

PAIR_FEATURE_DIM = 328
EMBEDDING_DIM = 768
PROJECTED_DIM = 128
MAXSIM_DIM = 8
BLAST_DIM = 16
IR_DIM = 24
QUALITY_DIM = 24
MODALITY_DIM = 8

PROJECTED_OFFSET = 0
MAXSIM_OFFSET = 256
BLAST_OFFSET = 264
IR_OFFSET = 280
QUALITY_OFFSET = 304
PAIR_TILE = 32
MAXSIM_STATS = 8

FEATURE_DIMENSIONS: dict[str, int] = {
    "blast": 16,
    "classes": 7,
    "context": 8,
    "embeddings": 768,
    "flags": 2,
    "hidden": 64,
    "ir": 24,
    "maxsim": 8,
    "modalities": 8,
    "pooled": 256,
    "projected": 128,
    "quality": 24,
    "quantiles": 5,
    "site": 32,
    "x": 328,
}

POSITIVE_LABELS: frozenset[str] = frozenset({"A", "B", "C"})
NEGATIVE_LABELS: frozenset[str] = frozenset({"D", "E"})
FORBIDDEN_BINARY_LABEL = "F"


def feature_names() -> list[str]:
    """Noms canoniques des 328 features ABI v1, dans l'ordre du contrat Rust."""
    names: list[str] = []
    names.extend(f"proj_diff_{index}" for index in range(PROJECTED_DIM))
    names.extend(f"proj_prod_{index}" for index in range(PROJECTED_DIM))
    names.extend(f"maxsim_{index}" for index in range(MAXSIM_DIM))
    names.extend(f"blast_{index}" for index in range(BLAST_DIM))
    names.extend(f"ir_{index}" for index in range(IR_DIM))
    names.extend(f"quality_{index}" for index in range(QUALITY_DIM))
    return names


def _materialize(values: Any) -> Any:
    if hasattr(values, "detach"):
        values = values.detach()
    if hasattr(values, "cpu"):
        values = values.cpu()
    if hasattr(values, "tolist"):
        return values.tolist()
    return values


def _serialize_linear_param(tensor: Any) -> list[float]:
    """Serialise un tenseur Linear PyTorch (out, in) vers (in, out) aplati 1D."""
    if hasattr(tensor, "detach") and hasattr(tensor, "ndim"):
        detached = tensor.detach().cpu()
        if int(detached.ndim) == 2:
            raw = detached.transpose(0, 1).contiguous().reshape(-1).tolist()
        else:
            raw = detached.reshape(-1).tolist()
        return [float(value) for value in raw]
    materialized = _materialize(tensor)
    if not isinstance(materialized, (list, tuple)):
        materialized = list(materialized)
    if materialized and isinstance(materialized[0], (list, tuple)):
        rows = [list(row) for row in materialized]
        n_out = len(rows)
        n_in = len(rows[0])
        return [
            float(rows[out_index][in_index])
            for in_index in range(n_in)
            for out_index in range(n_out)
        ]
    return [float(value) for value in materialized]


def _flat_floats(values: Any, length: int, name: str) -> list[float]:
    materialized = _materialize(values)
    if not isinstance(materialized, (list, tuple)):
        materialized = list(materialized)
    if len(materialized) != length:
        raise ValueError(f"{name}: attendu {length} valeurs, recu {len(materialized)}")
    result: list[float] = []
    for index, item in enumerate(materialized):
        if isinstance(item, bool) or not isinstance(item, (int, float)):
            raise ValueError(f"{name}[{index}] doit etre un nombre")
        number = float(item)
        if not math.isfinite(number):
            raise ValueError(f"{name}[{index}] doit etre fini")
        result.append(number)
    return result


def _mean_vector(values: Any, dim: int, name: str) -> list[float]:
    materialized = _materialize(values)
    if not isinstance(materialized, (list, tuple)):
        materialized = list(materialized)
    if not materialized:
        raise ValueError(f"{name}: vecteur vide")
    first = materialized[0]
    if isinstance(first, (list, tuple)):
        rows = [
            _flat_floats(row, dim, f"{name}[{index}]")
            for index, row in enumerate(materialized)
        ]
        if not rows:
            raise ValueError(f"{name}: aucune ligne")
        return [sum(row[index] for row in rows) / len(rows) for index in range(dim)]
    return _flat_floats(materialized, dim, name)


@dataclass(frozen=True)
class PairFeatures:
    """Vecteur ABI v1 brut + masques de validite et de modalites."""

    x: list[float]
    valid: list[float]
    modalities: list[float]
    critical_unknown_fraction: float = 0.0

    def __post_init__(self) -> None:
        if len(self.x) != PAIR_FEATURE_DIM or len(self.valid) != PAIR_FEATURE_DIM:
            raise ValueError(f"x et valid doivent avoir {PAIR_FEATURE_DIM} entrees")
        if len(self.modalities) != MODALITY_DIM:
            raise ValueError(f"modalities doit avoir {MODALITY_DIM} entrees")
        if not math.isfinite(self.critical_unknown_fraction):
            raise ValueError("critical_unknown_fraction doit etre fini")

    def to_dict(self) -> dict[str, Any]:
        return {
            "x": list(self.x),
            "valid": list(self.valid),
            "modalities": list(self.modalities),
            "critical_unknown_fraction": self.critical_unknown_fraction,
        }


def _finite_optional(value: Any) -> bool:
    return isinstance(value, (int, float)) and not isinstance(value, bool) and math.isfinite(value)


def extract_pair_features(
    *,
    proj_left: Any = None,
    proj_right: Any = None,
    maxsim: Any = None,
    blast: Any = None,
    ir: Any = None,
    quality: Any = None,
    modalities: Any = None,
    valid: Any = None,
    critical_unknown_fraction: float | None = None,
) -> PairFeatures:
    """Construit les features 328D alignees avec ``crates/sci-core/src/ml.rs``.

    Les blocs projetes (0..255) sont derives des moyennes projetees L2:
    difference absolue (0..127) puis produit (128..255). Les blocs MaxSim,
    BLAST, IR et qualite occupent respectivement 256..263, 264..279, 280..303
    et 304..327.
    """
    x = [0.0] * PAIR_FEATURE_DIM
    mask = [0.0] * PAIR_FEATURE_DIM
    has_proj = proj_left is not None and proj_right is not None
    if has_proj:
        left = _mean_vector(proj_left, PROJECTED_DIM, "proj_left")
        right = _mean_vector(proj_right, PROJECTED_DIM, "proj_right")
        for index in range(PROJECTED_DIM):
            x[index] = abs(left[index] - right[index])
            x[PROJECTED_DIM + index] = left[index] * right[index]
            mask[index] = 1.0
            mask[PROJECTED_DIM + index] = 1.0

    blocks: list[tuple[int, int, Any, str]] = [
        (MAXSIM_OFFSET, MAXSIM_DIM, maxsim, "maxsim"),
        (BLAST_OFFSET, BLAST_DIM, blast, "blast"),
        (IR_OFFSET, IR_DIM, ir, "ir"),
        (QUALITY_OFFSET, QUALITY_DIM, quality, "quality"),
    ]
    present: dict[str, bool] = {"proj": has_proj}
    parsed: dict[str, list[float] | None] = {}
    for offset, dim, values, name in blocks:
        if values is None:
            parsed[name] = None
            present[name] = False
            continue
        parsed_block = _flat_floats(values, dim, name)
        parsed[name] = parsed_block
        present[name] = True
        for index, value in enumerate(parsed_block):
            x[offset + index] = value
            mask[offset + index] = 1.0

    if valid is not None:
        mask = _flat_floats(valid, PAIR_FEATURE_DIM, "valid")

    if modalities is not None:
        modality_values = _flat_floats(modalities, MODALITY_DIM, "modalities")
    else:
        modality_values = [
            1.0 if present["proj"] else 0.0,
            1.0 if present["maxsim"] else 0.0,
            1.0 if present["blast"] else 0.0,
            1.0 if present["ir"] else 0.0,
            1.0 if present["ir"] else 0.0,
            1.0 if present["ir"] else 0.0,
            1.0 if present["quality"] else 0.0,
            1.0 if present["ir"] else 0.0,
        ]

    if critical_unknown_fraction is None:
        unknown_values: list[float] = []
        quality_block = parsed["quality"]
        if quality_block is not None:
            for group_offset in (2, 6, 10):
                if mask[QUALITY_OFFSET + group_offset - 2] > 0.0:
                    unknown_values.append(quality_block[group_offset])
        critical = sum(unknown_values) / len(unknown_values) if unknown_values else 0.0
    else:
        if not _finite_optional(critical_unknown_fraction):
            raise ValueError("critical_unknown_fraction doit etre fini")
        critical = float(critical_unknown_fraction)
    critical = min(1.0, max(0.0, critical))
    return PairFeatures(
        x=x,
        valid=mask,
        modalities=modality_values,
        critical_unknown_fraction=critical,
    )


def normalize_pair_features(
    raw: Sequence[float],
    valid: Sequence[float],
    mean: Sequence[float] | None = None,
    std: Sequence[float] | None = None,
) -> list[float]:
    """Z-score train puis remise a zero des entrees masquees (contrat Rust)."""
    raw_values = _flat_floats(raw, PAIR_FEATURE_DIM, "raw")
    mask_values = _flat_floats(valid, PAIR_FEATURE_DIM, "valid")
    mean_values = (
        [0.0] * PAIR_FEATURE_DIM
        if mean is None
        else _flat_floats(mean, PAIR_FEATURE_DIM, "mean")
    )
    std_values = (
        [1.0] * PAIR_FEATURE_DIM
        if std is None
        else _flat_floats(std, PAIR_FEATURE_DIM, "std")
    )
    output: list[float] = []
    for index in range(PAIR_FEATURE_DIM):
        scale = std_values[index]
        if not math.isfinite(scale) or scale <= 0.0:
            raise ValueError(f"std[{index}] doit etre fini et > 0")
        if mask_values[index] <= 0.0:
            output.append(0.0)
            continue
        value = (raw_values[index] - mean_values[index]) / scale
        if not math.isfinite(value):
            raise ValueError(f"raw[{index}] produit une valeur non finie")
        output.append(value)
    return output


def _dot(left: Sequence[float], right: Sequence[float]) -> float:
    total = 0.0
    for a, b in zip(left, right, strict=True):
        total += a * b
    return total


def maxsim_from_maxima(row_max: Sequence[float], col_max: Sequence[float]) -> list[float]:
    """Les huit statistiques MaxSim a partir des maxima lignes/colonnes."""
    if not row_max or not col_max:
        return [0.0] * MAXSIM_STATS
    m = len(row_max)
    n = len(col_max)
    r_a = sum(row_max) / m
    r_b = sum(col_max) / n
    combined = sorted([*row_max, *col_max])
    minimum = combined[0]
    maximum = combined[-1]
    if any(value <= 0.0 for value in combined):
        harmonic = 0.0
    else:
        reciprocal_sum = sum(1.0 / value for value in combined)
        harmonic = combined.__len__() / reciprocal_sum if reciprocal_sum > 0.0 else 0.0

    def percentile(fraction: float) -> float:
        if len(combined) == 1:
            return combined[0]
        position = min(1.0, max(0.0, fraction)) * (len(combined) - 1)
        lower = math.floor(position)
        upper = math.ceil(position)
        if lower == upper:
            return combined[lower]
        weight = position - lower
        return combined[lower] * (1.0 - weight) + combined[upper] * weight

    p10 = percentile(0.10)
    p90 = percentile(0.90)
    higher = max(r_a, r_b)
    reciprocal = min(r_a, r_b) / higher if higher > 0.0 else 0.0
    return [r_a, r_b, minimum, maximum, harmonic, p10, p90, reciprocal]


def tiled_maxsim(
    left: Sequence[Sequence[float]],
    right: Sequence[Sequence[float]],
    *,
    tile: int = PAIR_TILE,
    dim: int = PROJECTED_DIM,
) -> list[float]:
    """MaxSim par tuiles 32x32, ``M_ij = max(0, a_i . b_j)`` sans matrice complete."""
    if tile <= 0:
        raise ValueError("tile doit etre > 0")
    if not left or not right:
        return [0.0] * MAXSIM_STATS
    left_rows = [_flat_floats(row, dim, f"left[{index}]") for index, row in enumerate(left)]
    right_rows = [_flat_floats(row, dim, f"right[{index}]") for index, row in enumerate(right)]
    row_max = [0.0] * len(left_rows)
    col_max = [0.0] * len(right_rows)
    start_i = 0
    while start_i < len(left_rows):
        end_i = min(start_i + tile, len(left_rows))
        start_j = 0
        while start_j < len(right_rows):
            end_j = min(start_j + tile, len(right_rows))
            for i in range(start_i, end_i):
                for j in range(start_j, end_j):
                    score = _dot(left_rows[i], right_rows[j])
                    if score <= 0.0:
                        score = 0.0
                    if score > row_max[i]:
                        row_max[i] = score
                    if score > col_max[j]:
                        col_max[j] = score
            start_j = end_j
        start_i = end_i
    return maxsim_from_maxima(row_max, col_max)


def reference_maxsim(
    left: Sequence[Sequence[float]],
    right: Sequence[Sequence[float]],
    *,
    dim: int = PROJECTED_DIM,
) -> list[float]:
    """Implementation matrice complete de reference pour les audits de parite."""
    if not left or not right:
        return [0.0] * MAXSIM_STATS
    left_rows = [_flat_floats(row, dim, f"left[{index}]") for index, row in enumerate(left)]
    right_rows = [_flat_floats(row, dim, f"right[{index}]") for index, row in enumerate(right)]
    row_max = [0.0] * len(left_rows)
    col_max = [0.0] * len(right_rows)
    for i, left_row in enumerate(left_rows):
        for j, right_row in enumerate(right_rows):
            score = max(0.0, _dot(left_row, right_row))
            row_max[i] = max(row_max[i], score)
            col_max[j] = max(col_max[j], score)
    return maxsim_from_maxima(row_max, col_max)


def sigmoid(value: float) -> float:
    if value >= 0.0:
        return 1.0 / (1.0 + math.exp(-value))
    exponent = math.exp(value)
    return exponent / (1.0 + exponent)


def softplus(value: float) -> float:
    if value > 20.0:
        return value
    if value < -20.0:
        return math.exp(value)
    return math.log1p(math.exp(value))


def _log_sigmoid(value: float) -> float:
    if value >= 0.0:
        return -softplus(-value)
    return value - softplus(value)


def _binary_nll(logits: Sequence[float], labels: Sequence[float], temperature: float) -> float:
    if temperature <= 0.0 or not math.isfinite(temperature):
        return math.inf
    total = 0.0
    for logit, label in zip(logits, labels, strict=True):
        scaled = logit / temperature
        total -= label * _log_sigmoid(scaled) + (1.0 - label) * _log_sigmoid(-scaled)
    return total / max(1, len(logits))


def fit_temperature(
    logits: Sequence[float],
    labels: Sequence[float],
    *,
    min_temperature: float = 0.05,
    max_temperature: float = 20.0,
) -> float:
    """Temperature Scaling T>0 minimisant la NLL binaire (recherche doree)."""
    logit_values = _flat_floats(logits, len(logits), "logits")
    label_values = _flat_floats(labels, len(labels), "labels")
    if len(logit_values) != len(label_values):
        raise ValueError("logits et labels doivent avoir la meme longueur")
    for label in label_values:
        if label not in (0.0, 1.0):
            raise ValueError("labels binaires attendus (0/1)")
    if not logit_values:
        return 1.0
    if min_temperature <= 0.0 or max_temperature <= min_temperature:
        raise ValueError("bornes de temperature invalides")

    def objective(log_t: float) -> float:
        return _binary_nll(logit_values, label_values, math.exp(log_t))

    low = math.log(min_temperature)
    high = math.log(max_temperature)
    inv_phi = (math.sqrt(5.0) - 1.0) / 2.0
    c = high - inv_phi * (high - low)
    d = low + inv_phi * (high - low)
    fc = objective(c)
    fd = objective(d)
    for _ in range(90):
        if fc <= fd:
            high = d
            d = c
            fd = fc
            c = high - inv_phi * (high - low)
            fc = objective(c)
        else:
            low = c
            c = d
            fc = fd
            d = low + inv_phi * (high - low)
            fd = objective(d)
        if high - low < 1e-10:
            break
    best_log_t = (low + high) / 2.0
    return min(max_temperature, max(min_temperature, math.exp(best_log_t)))


def _record_views(record: Mapping[str, Any]) -> list[tuple[float, float]]:
    if "views" in record:
        raw_views = record["views"]
        views: list[tuple[float, float]] = []
        for index, view in enumerate(raw_views):
            if isinstance(view, Mapping):
                z = float(view.get("z", view.get("clone", view.get("logit_clone", 0.0))))
                h = float(view.get("h", view.get("indeterminate", view.get("logit_f", 0.0))))
            else:
                z = float(view[0])
                h = float(view[1])
            if not (math.isfinite(z) and math.isfinite(h)):
                raise ValueError(f"vue {index} non finie")
            views.append((z, h))
        if len(views) != 4:
            raise ValueError(f"4 vues R0..R3 attendues, recu {len(views)}")
        return views
    if "logits" in record:
        logits = _flat_floats(record["logits"], 2, "logits")
        return [(logits[0], logits[1])] * 4
    z = float(record.get("z", record.get("clone_logit", record.get("logit_clone", 0.0))))
    h = float(record.get("h", record.get("indeterminate_logit", record.get("logit_f", 0.0))))
    return [(z, h)] * 4


def fit_temperatures(
    records: Sequence[Mapping[str, Any]],
    *,
    min_temperature: float = 0.05,
    max_temperature: float = 20.0,
) -> dict[str, Any]:
    """Ajuste T (clone) et U (indetermine) sur le sous-split ``calib_temp``."""
    clone_logits: list[float] = []
    clone_labels: list[float] = []
    indet_logits: list[float] = []
    indet_labels: list[float] = []
    for record in records:
        label = str(record.get("label", "")).strip().upper()
        if label not in POSITIVE_LABELS | NEGATIVE_LABELS | {FORBIDDEN_BINARY_LABEL}:
            continue
        views = _record_views(record)
        final_logit = views[-1]
        if label in POSITIVE_LABELS | NEGATIVE_LABELS:
            clone_logits.append(final_logit[0])
            clone_labels.append(1.0 if label in POSITIVE_LABELS else 0.0)
        indet_logits.append(final_logit[1])
        indet_labels.append(1.0 if label == FORBIDDEN_BINARY_LABEL else 0.0)
    temperature = fit_temperature(
        clone_logits,
        clone_labels,
        min_temperature=min_temperature,
        max_temperature=max_temperature,
    )
    temperature_f = fit_temperature(
        indet_logits,
        indet_labels,
        min_temperature=min_temperature,
        max_temperature=max_temperature,
    )
    return {
        "temperature": temperature,
        "temperature_f": temperature_f,
        "n_clone": len(clone_logits),
        "n_indeterminate": len(indet_logits),
    }


@dataclass(frozen=True)
class MonotoneProjection:
    """Projection structurelle R0..R3 monotone et signe contradictoire."""

    p_raw: list[float]
    u_raw: list[float]
    confidences: list[float]
    indeterminate: list[float]
    p_by_level: list[float]
    p: float
    confidence: float
    u: float
    sign: int | None
    contradiction: bool
    abstained: bool

    def to_dict(self) -> dict[str, Any]:
        return {
            "p_raw": list(self.p_raw),
            "u_raw": list(self.u_raw),
            "confidences": list(self.confidences),
            "indeterminate": list(self.indeterminate),
            "p_by_level": list(self.p_by_level),
            "p": self.p,
            "confidence": self.confidence,
            "u": self.u,
            "sign": self.sign,
            "contradiction": self.contradiction,
            "abstained": self.abstained,
        }


def project_monotone_r0_r3(
    views: Sequence[Any],
    temperature: float = 1.0,
    temperature_f: float = 1.0,
) -> MonotoneProjection:
    """Projection monotone R0..R3 conforme au contrat de degradation Rust."""
    if not (math.isfinite(temperature) and temperature > 0.0):
        raise ValueError("temperature doit etre > 0")
    if not (math.isfinite(temperature_f) and temperature_f > 0.0):
        raise ValueError("temperature_f doit etre > 0")
    parsed: list[tuple[float, float]] = []
    for index, view in enumerate(views):
        if isinstance(view, Mapping):
            z = float(view.get("z", view.get("clone", view.get("logit_clone", 0.0))))
            h = float(view.get("h", view.get("indeterminate", view.get("logit_f", 0.0))))
        else:
            z = float(view[0])
            h = float(view[1])
        if not (math.isfinite(z) and math.isfinite(h)):
            raise ValueError(f"vue {index} non finie")
        parsed.append((z, h))
    if len(parsed) != 4:
        raise ValueError(f"4 vues R0..R3 attendues, recu {len(parsed)}")

    p_raw = [sigmoid(z / temperature) for z, _ in parsed]
    u_raw = [sigmoid(h / temperature_f) for _, h in parsed]
    raw_confidence = [abs(2.0 * p - 1.0) * (1.0 - u) for p, u in zip(p_raw, u_raw, strict=True)]

    confidences = [0.0, 0.0, 0.0, 0.0]
    for level in range(1, 4):
        confidences[level] = max(confidences[level - 1], raw_confidence[level])
    indeterminate = [1.0, 1.0, 1.0, 1.0]
    for level in range(1, 4):
        indeterminate[level] = min(indeterminate[level - 1], u_raw[level])

    sign: int | None = None
    contradiction = False
    sign_by_level: list[int | None] = []
    for level, p in enumerate(p_raw):
        if level == 0:
            sign_by_level.append(None)
            continue
        if p > 0.5 + 1e-6:
            current_sign: int | None = 1
        elif p < 0.5 - 1e-6:
            current_sign = -1
        else:
            current_sign = None
        if current_sign is not None:
            if sign is None:
                sign = current_sign
            elif sign != current_sign:
                contradiction = True
        sign_by_level.append(sign)

    p_by_level: list[float] = []
    for level in range(4):
        level_sign = sign_by_level[level]
        confidence = confidences[level]
        probability = (
            0.5 if level_sign is None else (1.0 + level_sign * confidence) / 2.0
        )
        p_by_level.append(min(1.0, max(0.0, probability)))

    final_p = p_by_level[3]
    return MonotoneProjection(
        p_raw=p_raw,
        u_raw=u_raw,
        confidences=confidences,
        indeterminate=indeterminate,
        p_by_level=p_by_level,
        p=final_p,
        confidence=confidences[3],
        u=indeterminate[3],
        sign=sign,
        contradiction=contradiction,
        abstained=contradiction,
    )


def conformal_quantile(residuals: Sequence[float], alpha: float = 0.05) -> float:
    """Quantile split-conformal au rang ``ceil((n+1)(1-alpha))`` (1 si impossible)."""
    if not (0.0 < alpha < 1.0):
        raise ValueError("alpha doit etre dans (0, 1)")
    values = _flat_floats(residuals, len(residuals), "residuals")
    if not values:
        return 1.0
    ordered = sorted(values)
    rank = math.ceil((len(ordered) + 1) * (1.0 - alpha) - 1e-12)
    if rank > len(ordered):
        return 1.0
    if rank < 1:
        rank = 1
    return ordered[rank - 1]


def conformal_pair_quantiles(
    records: Sequence[Mapping[str, Any]],
    temperature: float,
    temperature_f: float,
    *,
    alpha: float = 0.05,
) -> list[float]:
    """Calcule ``q_pair_r0_r3`` puis elargit de facon monotone R3 -> R0."""
    residuals: list[list[float]] = [[] for _ in range(4)]
    for record in records:
        label = str(record.get("label", "")).strip().upper()
        if label not in POSITIVE_LABELS | NEGATIVE_LABELS:
            continue
        views = _record_views(record)
        projection = project_monotone_r0_r3(views, temperature, temperature_f)
        positive = label in POSITIVE_LABELS
        for level in range(4):
            p = projection.p_by_level[level]
            p_true = p if positive else 1.0 - p
            residuals[level].append(1.0 - p_true)
    quantiles = [conformal_quantile(level_residuals, alpha) for level_residuals in residuals]
    quantiles = [min(1.0, max(0.0, value)) for value in quantiles]
    for level in range(2, -1, -1):
        quantiles[level] = max(quantiles[level], quantiles[level + 1])
    return quantiles


def audit_pair_predictions(
    records: Sequence[Mapping[str, Any]],
    *,
    temperature: float,
    temperature_f: float,
    q_pair_r0_r3: Sequence[float],
    alpha: float = 0.05,
    max_ece: float = 0.08,
    max_f: float = 0.2,
    tau: float = 0.9,
    n_bins: int = 10,
) -> dict[str, Any]:
    """Audit independant: couverture, abstention, ECE et monotonie R0..R3."""
    quantiles = _flat_floats(q_pair_r0_r3, 4, "q_pair_r0_r3")
    if any(value < 0.0 or value > 1.0 for value in quantiles):
        raise ValueError("q_pair_r0_r3 doit etre dans [0, 1]")
    q_monotone_ok = all(quantiles[index] >= quantiles[index + 1] - 1e-12 for index in range(3))

    labels_binary: list[int] = []
    probabilities: list[float] = []
    covered = 0
    abstained = 0
    contradiction_count = 0
    monotone_violations = 0
    confidence_increase_violations = 0
    unknown_gt_fraction_violations = 0
    q_final = quantiles[3]

    for record in records:
        label = str(record.get("label", "")).strip().upper()
        if label not in POSITIVE_LABELS | NEGATIVE_LABELS:
            continue
        views = _record_views(record)
        projection = project_monotone_r0_r3(views, temperature, temperature_f)
        p = projection.p_by_level[3]
        positive = label in POSITIVE_LABELS
        labels_binary.append(1 if positive else 0)
        probabilities.append(p)

        residual = (1.0 - p) if positive else p
        if residual <= q_final + 1e-9:
            covered += 1

        in_zero = p <= q_final + 1e-12
        in_one = p >= 1.0 - q_final - 1e-12
        if in_zero and not in_one:
            predicted_class: int | None = 0
        elif in_one and not in_zero:
            predicted_class = 1
        else:
            predicted_class = None
        if predicted_class == 1 and p < tau:
            predicted_class = None
        if predicted_class == 0 and p >= tau:
            predicted_class = None
        critical_unknown = float(record.get("critical_unknown_fraction", 0.0))
        if critical_unknown > 0.40:
            unknown_gt_fraction_violations += 1
        is_abstained = (
            projection.contradiction
            or projection.u > max_f
            or predicted_class is None
            or critical_unknown > 0.40
        )
        if projection.contradiction:
            contradiction_count += 1
        if is_abstained:
            abstained += 1
        for level in range(1, 4):
            if projection.confidences[level] + 1e-12 < projection.confidences[level - 1]:
                monotone_violations += 1
            if projection.indeterminate[level] > projection.indeterminate[level - 1] + 1e-12:
                monotone_violations += 1
            if projection.confidences[level - 1] > projection.confidences[level] + 1e-12:
                confidence_increase_violations += 1

    n = len(labels_binary)
    if n == 0:
        return {
            "n": 0,
            "coverage": None,
            "coverage_required": 1.0 - alpha,
            "coverage_ok": False,
            "abstention_rate": None,
            "abstained": 0,
            "contradictions": 0,
            "ece": None,
            "brier": None,
            "max_ece": max_ece,
            "ece_ok": False,
            "monotone_violations": monotone_violations,
            "confidence_increase_violations": confidence_increase_violations,
            "q_monotone_ok": q_monotone_ok,
            "unknown_gt_fraction_violations": unknown_gt_fraction_violations,
            "audit_passed": False,
            "reasons": ["no eligible audit examples"],
        }

    coverage = covered / n
    abstention_rate = abstained / n
    ece_value = ece(labels_binary, probabilities, n_bins=n_bins)
    brier_value = brier_score(labels_binary, probabilities)
    coverage_required = 1.0 - alpha
    coverage_ok = coverage >= coverage_required - 1e-9
    ece_ok = ece_value is not None and ece_value <= max_ece
    reasons: list[str] = []
    if not coverage_ok:
        reasons.append(f"coverage {coverage:.4f} < {coverage_required:.4f}")
    if not ece_ok:
        reasons.append(f"ece {ece_value} > {max_ece}")
    if monotone_violations:
        reasons.append(f"{monotone_violations} monotonicity violations")
    if confidence_increase_violations:
        reasons.append(
            f"{confidence_increase_violations} confidence increases R3->R0"
        )
    if not q_monotone_ok:
        reasons.append("q_pair_r0_r3 is not monotone R3->R0")
    audit_passed = coverage_ok and ece_ok and monotone_violations == 0 and q_monotone_ok
    return {
        "n": n,
        "coverage": coverage,
        "coverage_required": coverage_required,
        "coverage_ok": coverage_ok,
        "abstention_rate": abstention_rate,
        "abstained": abstained,
        "contradictions": contradiction_count,
        "ece": ece_value,
        "brier": brier_value,
        "max_ece": max_ece,
        "ece_ok": ece_ok,
        "monotone_violations": monotone_violations,
        "confidence_increase_violations": confidence_increase_violations,
        "q_monotone_ok": q_monotone_ok,
        "unknown_gt_fraction_violations": unknown_gt_fraction_violations,
        "audit_passed": audit_passed,
        "reasons": reasons,
    }


def _bce_with_logit(logit: float, target: float) -> float:
    return -(target * _log_sigmoid(logit) + (1.0 - target) * _log_sigmoid(-logit))


def pair_multitask_loss(
    records: Sequence[Mapping[str, Any]],
    *,
    indeterminate_weight: float = 0.5,
    monotone_weight: float = 0.2,
) -> dict[str, float]:
    """Calcule la perte multi-tache Axe A en Python pur.

    ``L = BCE(z, y | label != F) + 0.5 BCE(h, 1_F) + 0.2 sum(relu(c_low - c_high))``.
    """
    clone_sum = 0.0
    clone_count = 0
    indeterminate_sum = 0.0
    monotone_sum = 0.0
    total_records = 0
    for record in records:
        label = str(record.get("label", "")).strip().upper()
        if label not in POSITIVE_LABELS | NEGATIVE_LABELS | {FORBIDDEN_BINARY_LABEL}:
            continue
        views = _record_views(record)
        total_records += 1
        z_final, h_final = views[-1]
        if label != FORBIDDEN_BINARY_LABEL:
            target = 1.0 if label in POSITIVE_LABELS else 0.0
            clone_sum += _bce_with_logit(z_final, target)
            clone_count += 1
        indeterminate_sum += _bce_with_logit(
            h_final, 1.0 if label == FORBIDDEN_BINARY_LABEL else 0.0
        )
        confidences = []
        for z, h in views:
            p = sigmoid(z)
            u = sigmoid(h)
            confidences.append(abs(2.0 * p - 1.0) * (1.0 - u))
        for level in range(1, 4):
            monotone_sum += max(0.0, confidences[level - 1] - confidences[level])
    if total_records == 0:
        return {
            "loss": 0.0,
            "clone_bce": 0.0,
            "indeterminate_bce": 0.0,
            "monotone_penalty": 0.0,
        }
    clone_nll = clone_sum / clone_count if clone_count else 0.0
    indet_nll = indeterminate_sum / total_records
    monotone = monotone_sum / total_records
    total = clone_nll + indeterminate_weight * indet_nll + monotone_weight * monotone
    return {
        "loss": total,
        "clone_bce": clone_nll,
        "indeterminate_bce": indet_nll,
        "monotone_penalty": monotone,
    }


def pair_forward_logits(
    weights: Mapping[str, Any],
    normalized_x: Sequence[float],
    valid: Sequence[float],
    modalities: Sequence[float],
) -> list[float]:
    """Forward Python pur du reseau pair (meme topologie que pair.onnx)."""
    x_values = _flat_floats(normalized_x, PAIR_FEATURE_DIM, "normalized_x")
    mask_values = _flat_floats(valid, PAIR_FEATURE_DIM, "valid")
    modality_values = _flat_floats(modalities, MODALITY_DIM, "modalities")
    features = [value * mask for value, mask in zip(x_values, mask_values, strict=True)]
    features.extend(modality_values)

    def linear(
        inputs: list[float], weight: list[float], bias: list[float], rows: int, cols: int
    ) -> list[float]:
        output = [0.0] * cols
        for row in range(rows):
            value = inputs[row]
            if value == 0.0:
                continue
            base = row * cols
            for col in range(cols):
                output[col] += value * weight[base + col]
        for col in range(cols):
            output[col] += bias[col]
        return output

    w1 = _flat_floats(weights["pair_fc1_weight"], 336 * 128, "pair_fc1_weight")
    b1 = _flat_floats(weights["pair_fc1_bias"], 128, "pair_fc1_bias")
    hidden1 = [max(0.0, value) for value in linear(features, w1, b1, 336, 128)]
    w2 = _flat_floats(weights["pair_fc2_weight"], 128 * 64, "pair_fc2_weight")
    b2 = _flat_floats(weights["pair_fc2_bias"], 64, "pair_fc2_bias")
    hidden2 = [max(0.0, value) for value in linear(hidden1, w2, b2, 128, 64)]
    w3 = _flat_floats(weights["pair_fc3_weight"], 64 * 2, "pair_fc3_weight")
    b3 = _flat_floats(weights["pair_fc3_bias"], 2, "pair_fc3_bias")
    return linear(hidden2, w3, b3, 64, 2)


def train_pair_torch(
    train_records: Sequence[Mapping[str, Any]],
    validation_records: Sequence[Mapping[str, Any]],
    *,
    epochs: int = 12,
    batch_size: int = 128,
    learning_rate: float = 3e-4,
    seed: int = 42,
) -> dict[str, Any]:
    """Entrainement PyTorch distant (import paresseux, jamais execute hors GPU)."""
    import torch
    from torch import nn

    torch.manual_seed(seed)

    class PairNet(nn.Module):
        def __init__(self) -> None:
            super().__init__()
            self.projection = nn.Linear(EMBEDDING_DIM, PROJECTED_DIM)
            self.fc1 = nn.Linear(PAIR_FEATURE_DIM + MODALITY_DIM, 128)
            self.fc2 = nn.Linear(128, 64)
            self.fc3 = nn.Linear(64, 2)
            self.dropout = nn.Dropout(0.1)

        def forward(
            self, x: torch.Tensor, valid: torch.Tensor, modalities: torch.Tensor
        ) -> torch.Tensor:
            features = torch.cat([x * valid, modalities], dim=-1)
            hidden = torch.relu(self.fc1(self.dropout(features)))
            hidden = torch.relu(self.fc2(self.dropout(hidden)))
            return self.fc3(hidden)

        def project(self, embedding: torch.Tensor) -> torch.Tensor:
            return self.projection(embedding)

    device = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    model = PairNet().to(device)
    optimizer = torch.optim.AdamW(model.parameters(), lr=learning_rate)
    best_state = None
    best_loss = math.inf
    history: list[dict[str, float]] = []

    def batch_loss(batch: Sequence[Mapping[str, Any]]) -> torch.Tensor:
        from torch.nn import functional as F

        x_views: list[torch.Tensor] = []
        v_views: list[torch.Tensor] = []
        m_views: list[torch.Tensor] = []
        clone_mask_list: list[bool] = []
        clone_target_list: list[float] = []
        indet_target_list: list[float] = []
        for record in batch:
            label = str(record.get("label", "F")).strip().upper()
            views = record["views_tensors"]
            x_views.append(torch.stack([pair[0].reshape(-1) for pair in views]))
            v_views.append(torch.stack([pair[1].reshape(-1) for pair in views]))
            m_views.append(torch.stack([pair[2].reshape(-1) for pair in views]))
            clone_mask_list.append(label in POSITIVE_LABELS | NEGATIVE_LABELS)
            clone_target_list.append(1.0 if label in POSITIVE_LABELS else 0.0)
            indet_target_list.append(1.0 if label == FORBIDDEN_BINARY_LABEL else 0.0)

        x_batch = torch.stack(x_views).to(device=device, dtype=torch.float32)
        v_batch = torch.stack(v_views).to(device=device, dtype=torch.float32)
        m_batch = torch.stack(m_views).to(device=device, dtype=torch.float32)
        logits = model(x_batch, v_batch, m_batch)
        z_final = logits[:, -1, 0]
        h_final = logits[:, -1, 1]
        clone_mask = torch.tensor(clone_mask_list, dtype=torch.bool, device=device)
        if bool(clone_mask.any()):
            clone_targets = torch.tensor(
                clone_target_list, dtype=torch.float32, device=device
            )
            clone_loss = F.binary_cross_entropy_with_logits(
                z_final[clone_mask], clone_targets[clone_mask]
            )
        else:
            clone_loss = torch.zeros((), device=device)
        indet_targets = torch.tensor(
            indet_target_list, dtype=torch.float32, device=device
        )
        indet_loss = F.binary_cross_entropy_with_logits(h_final, indet_targets)
        p = torch.sigmoid(logits[:, :, 0])
        u = torch.sigmoid(logits[:, :, 1])
        conf = torch.abs(2.0 * p - 1.0) * (1.0 - u)
        monotone_loss = torch.relu(conf[:, :-1] - conf[:, 1:]).mean()
        return clone_loss + 0.5 * indet_loss + 0.2 * monotone_loss

    records = [record for record in train_records if "views_tensors" in record]
    valid_records = [
        record for record in validation_records if "views_tensors" in record
    ]
    for _ in range(epochs):
        model.train()
        epoch_loss = 0.0
        for start in range(0, len(records), batch_size):
            batch = records[start : start + batch_size]
            if not batch:
                continue
            optimizer.zero_grad()
            loss = batch_loss(batch)
            loss.backward()
            optimizer.step()
            epoch_loss += float(loss.detach().cpu()) * len(batch)
        history.append({"epoch_loss": epoch_loss / max(1, len(records))})
        if valid_records:
            model.eval()
            total_val_loss = 0.0
            with torch.no_grad():
                for start in range(0, len(valid_records), batch_size):
                    chunk = valid_records[start : start + batch_size]
                    if chunk:
                        total_val_loss += float(batch_loss(chunk).cpu()) * len(chunk)
            validation_loss = total_val_loss / len(valid_records)
            if validation_loss < best_loss:
                best_loss = validation_loss
                best_state = {
                    name: _serialize_linear_param(tensor)
                    for name, tensor in model.state_dict().items()
                }
    if best_state is None:
        best_state = {
            name: _serialize_linear_param(tensor)
            for name, tensor in model.state_dict().items()
        }
    weights = {
        "project_weight": best_state["projection.weight"],
        "project_bias": best_state["projection.bias"],
        "pair_fc1_weight": best_state["fc1.weight"],
        "pair_fc1_bias": best_state["fc1.bias"],
        "pair_fc2_weight": best_state["fc2.weight"],
        "pair_fc2_bias": best_state["fc2.bias"],
        "pair_fc3_weight": best_state["fc3.weight"],
        "pair_fc3_bias": best_state["fc3.bias"],
    }
    return {"weights": weights, "history": history, "best_validation_loss": best_loss}


extract_features = extract_pair_features
normalize_features = normalize_pair_features
temperature_scale = fit_temperature
monotone_projection = project_monotone_r0_r3
conformal_pair_q = conformal_pair_quantiles
audit_pair = audit_pair_predictions
