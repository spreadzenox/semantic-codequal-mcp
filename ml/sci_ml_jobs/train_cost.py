"""Axe B: student cout CPU/RAM, quantiles ordonnes et audit optimalite.

Les helpers sont en Python standard (testables hors ligne, 0 $ GPU). Le reseau
PyTorch distant est defini dans ``train_cost_torch`` avec import paresseux.
"""

from __future__ import annotations

import math
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from typing import Any

from .train_pair import (
    _flat_floats,
    _log_sigmoid,
    _serialize_linear_param,
    sigmoid,
    softplus,
)

SITE_DIM = 32
SITE_HIDDEN_DIM = 64
POOLED_DIM = 256
CONTEXT_DIM = 8
COST_CLASSES = 7
COST_QUANTILES = 5
COST_FLAGS = 2
QUANTILE_LEVELS: tuple[float, ...] = (0.05, 0.50, 0.95)
ALPHA_DEFAULT = 0.05


class CostAuditError(ValueError):
    """Erreur de contrat lors de l'audit cout."""


@dataclass(frozen=True)
class SiteCostInput:
    loop_factors: int = 0
    call_factors: int = 0
    loop_path_len: int = 0
    call_path_len: int = 0
    intrinsic_cpu: Any = 0.0
    amplified_cpu: Any = 0.0
    peak_extra_bytes: Any = 0.0
    cumulative_alloc_bytes: Any = 0.0
    output_bytes: Any = None
    loop_bounds_count: int = 0
    retained_peak: bool = False
    opaque_symbol: Any = None
    catalog_target: Any = None
    optimality_gap_has_gain: bool = True


def _field(source: Any, names: Sequence[str], default: Any = None) -> Any:
    if isinstance(source, Mapping):
        for name in names:
            if name in source:
                return source[name]
        return default
    for name in names:
        if hasattr(source, name):
            return getattr(source, name)
    return default


def symbolic_magnitude(cost: Any) -> float:
    """Magnitude log1p d'un cout symbolique (constant ou nombre de variables)."""
    if cost is None:
        return 0.0
    if isinstance(cost, (int, float)) and not isinstance(cost, bool):
        value = float(cost)
        if not math.isfinite(value):
            raise ValueError("cout symbolique non fini")
        return math.log1p(max(0.0, value))
    if isinstance(cost, Mapping):
        constant = cost.get("constant_value")
        if callable(constant):
            constant = constant()
        if constant is not None:
            return math.log1p(max(0.0, float(constant)))
        text = str(cost.get("text", cost.get("expression", cost)))
    else:
        constant = getattr(cost, "constant_value", None)
        if callable(constant):
            constant = constant()
        if constant is not None:
            return math.log1p(max(0.0, float(constant)))
        text = str(cost)
    variables = sum(1 for char in text if char.isascii() and char.isalpha())
    return math.log1p(max(1, variables))


def extract_site_features(site: Any) -> tuple[list[float], list[float]]:
    """Features site [32] + valid [32] alignees avec ``crates/sci-core/src/ml.rs``."""
    loop_factors = _field(site, ("loop_factors",), None)
    if loop_factors is None:
        factors = _field(site, ("factors",), []) or []
        loop_factors = sum(
            1
            for factor in factors
            if str(_field(factor, ("kind", "type"), "")).lower().endswith("loop")
        )
    call_factors = _field(site, ("call_factors",), None)
    if call_factors is None:
        factors = _field(site, ("factors",), []) or []
        call_factors = sum(
            1
            for factor in factors
            if str(_field(factor, ("kind", "type"), "")).lower().endswith("call")
        )
    loop_path_len = _field(site, ("loop_path_len",), None)
    if loop_path_len is None:
        loop_path = _field(site, ("loop_path",), []) or []
        loop_path_len = len(loop_path)
    call_path_len = _field(site, ("call_path_len",), None)
    if call_path_len is None:
        call_path = _field(site, ("call_path",), []) or []
        call_path_len = len(call_path)
    loop_bounds_count = _field(site, ("loop_bounds_count",), None)
    if loop_bounds_count is None:
        loop_bounds = _field(site, ("loop_bounds",), []) or []
        loop_bounds_count = len(loop_bounds)

    features = [0.0] * SITE_DIM
    valid = [1.0] * SITE_DIM
    features[0] = math.log1p(max(0, int(loop_factors)))
    features[8] = math.log1p(max(0, int(call_factors)))
    features[16] = math.log1p(max(0, int(loop_path_len)))
    features[17] = math.log1p(max(0, int(call_path_len)))
    features[18] = symbolic_magnitude(
        _field(site, ("intrinsic_cpu", "intrinsic.cpu"), None)
        if _field(site, ("intrinsic_cpu",), None) is not None
        else _field(_field(site, ("intrinsic",), {}), ("cpu",), 0.0)
    )
    features[19] = symbolic_magnitude(
        _field(site, ("amplified_cpu",), None)
        if _field(site, ("amplified_cpu",), None) is not None
        else _field(_field(site, ("amplified",), {}), ("cpu",), 0.0)
    )
    features[20] = symbolic_magnitude(
        _field(site, ("peak_extra_bytes",), None)
        if _field(site, ("peak_extra_bytes",), None) is not None
        else _field(_field(site, ("amplified",), {}), ("peak_extra_bytes",), 0.0)
    )
    features[21] = symbolic_magnitude(
        _field(site, ("cumulative_alloc_bytes",), None)
        if _field(site, ("cumulative_alloc_bytes",), None) is not None
        else _field(
            _field(site, ("amplified",), {}), ("cumulative_alloc_bytes",), 0.0
        )
    )
    output_bytes = _field(site, ("output_bytes",), None)
    if output_bytes is None:
        output_bytes = _field(_field(site, ("intrinsic",), {}), ("output_bytes",), None)
    features[22] = symbolic_magnitude(output_bytes)
    features[23] = float(int(loop_bounds_count))
    features[24] = 0.0
    features[25] = 8.0
    retained_peak = bool(_field(site, ("retained_peak",), False))
    features[26] = 1.0 if retained_peak else 0.0
    features[27] = 1.0 if retained_peak else 0.0
    features[28] = 0.0
    opaque_symbol = _field(site, ("opaque_symbol",), None)
    opaque_present = opaque_symbol is not None and opaque_symbol is not False
    features[29] = 1.0 if opaque_present else 0.0
    features[30] = 1.0 if opaque_present else 0.0
    catalog_target = _field(site, ("catalog_target",), None)
    gap_has_gain = bool(_field(site, ("optimality_gap_has_gain",), True))
    features[31] = (
        1.0 if catalog_target is not None and gap_has_gain else 0.0
    )
    valid[0] = 1.0 if int(loop_factors) > 0 else 0.0
    valid[8] = 1.0 if int(call_factors) > 0 else 0.0
    return features, valid


def extract_context_features(
    *,
    site_count: int = 0,
    n: float = 0.0,
    m: float = 0.0,
    k: float = 0.0,
    chunk_coverage: float = 1.0,
    resolved_contracts: float = 1.0,
    embeddings_present: float = 0.0,
) -> tuple[list[float], list[float]]:
    """Contexte [8] + valid [8] (meme convention que le builder Rust)."""
    context = [
        float(n),
        float(m),
        float(k),
        float(site_count),
        float(chunk_coverage),
        float(resolved_contracts),
        float(embeddings_present),
        1.0 if site_count > 0 else 0.0,
    ]
    valid = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0]
    return context, valid


def pool_site_hiddens(
    hiddens: Sequence[Sequence[float]],
    chunk_projections: Sequence[Sequence[float]] | None = None,
) -> list[float]:
    """Moyenne + max des hidden sites puis moyenne 128D des chunks -> [256]."""
    mean_hidden = [0.0] * SITE_HIDDEN_DIM
    max_hidden = [0.0] * SITE_HIDDEN_DIM
    rows = []
    for index, hidden in enumerate(hiddens):
        value = _flat_floats(hidden, SITE_HIDDEN_DIM, f"hidden[{index}]")
        rows.append(value)
    if rows:
        for row in rows:
            for position, item in enumerate(row):
                mean_hidden[position] += item
                if item > max_hidden[position]:
                    max_hidden[position] = item
        for position in range(SITE_HIDDEN_DIM):
            mean_hidden[position] /= len(rows)
    chunk_mean = [0.0] * 128
    if chunk_projections:
        chunk_rows = [
            _flat_floats(row, 128, f"chunk_projection[{index}]")
            for index, row in enumerate(chunk_projections)
        ]
        for row in chunk_rows:
            for position, item in enumerate(row):
                chunk_mean[position] += item
        for position in range(128):
            chunk_mean[position] /= len(chunk_rows)
    return [*mean_hidden, *max_hidden, *chunk_mean]


def linear_forward(
    inputs: Sequence[float],
    weight: Sequence[float],
    bias: Sequence[float],
    in_dim: int,
    out_dim: int,
) -> list[float]:
    vector = _flat_floats(inputs, in_dim, "inputs")
    weights = _flat_floats(weight, in_dim * out_dim, "weight")
    biases = _flat_floats(bias, out_dim, "bias")
    output = [0.0] * out_dim
    for row in range(in_dim):
        value = vector[row]
        if value == 0.0:
            continue
        base = row * out_dim
        for col in range(out_dim):
            output[col] += value * weights[base + col]
    for col in range(out_dim):
        output[col] += biases[col]
    return output


def site_forward(
    site: Sequence[float],
    valid: Sequence[float],
    weights: Mapping[str, Any],
) -> list[float]:
    site_values = _flat_floats(site, SITE_DIM, "site")
    mask_values = _flat_floats(valid, SITE_DIM, "valid")
    masked = [value * mask for value, mask in zip(site_values, mask_values, strict=True)]
    hidden = linear_forward(
        masked,
        weights["site_fc1_weight"],
        weights["site_fc1_bias"],
        SITE_DIM,
        SITE_HIDDEN_DIM,
    )
    return [max(0.0, value) for value in hidden]


def cost_forward(
    pooled: Sequence[float],
    context: Sequence[float],
    valid: Sequence[float],
    weights: Mapping[str, Any],
) -> dict[str, list[float]]:
    pooled_values = _flat_floats(pooled, POOLED_DIM, "pooled")
    context_values = _flat_floats(context, CONTEXT_DIM, "context")
    valid_values = _flat_floats(valid, CONTEXT_DIM, "valid")
    hidden_pre = linear_forward(
        pooled_values,
        weights["cost_fc1_weight"],
        weights["cost_fc1_bias"],
        POOLED_DIM,
        32,
    )
    hidden = [max(0.0, value) for value in hidden_pre]
    classes_a = linear_forward(
        hidden,
        weights["cost_classes_a_weight"],
        weights["cost_classes_a_bias"],
        32,
        14,
    )
    scaled_context = [
        value * mask for value, mask in zip(context_values, valid_values, strict=True)
    ]
    classes_b = linear_forward(
        scaled_context,
        weights["cost_classes_b_weight"],
        weights["cost_classes_b_bias"],
        CONTEXT_DIM,
        14,
    )
    classes = [a + b for a, b in zip(classes_a, classes_b, strict=True)]
    quantiles = linear_forward(
        pooled_values,
        weights["cost_quantiles_weight"],
        weights["cost_quantiles_bias"],
        POOLED_DIM,
        15,
    )
    flags = linear_forward(
        scaled_context,
        weights["cost_flags_weight"],
        weights["cost_flags_bias"],
        CONTEXT_DIM,
        2,
    )
    return {"classes": classes, "quantiles": quantiles, "flags": flags}


def ordered_quantiles(
    base: float, lower_raw: float, upper_raw: float
) -> tuple[float, float, float]:
    """Triplet (q05, median, q95) ordonne par increments softplus."""
    lower_spread = softplus(lower_raw)
    upper_spread = softplus(upper_raw)
    median = float(base)
    return median - lower_spread, median, median + upper_spread


def softmax(values: Sequence[float]) -> list[float]:
    if not values:
        raise ValueError("softmax sur sequence vide")
    maximum = max(values)
    exps = [math.exp(value - maximum) for value in values]
    total = sum(exps)
    if not math.isfinite(total) or total <= 0.0:
        return [1.0 / len(values)] * len(values)
    return [value / total for value in exps]


def cross_entropy(logits: Sequence[float], target: int) -> float:
    if isinstance(target, bool) or not isinstance(target, int):
        raise ValueError("classe cible entiere attendue")
    if target < 0 or target >= len(logits):
        raise ValueError("classe cible hors bornes")
    maximum = max(logits)
    log_sum = maximum + math.log(sum(math.exp(v - maximum) for v in logits))
    return log_sum - logits[target]


def kl_divergence(
    teacher_probs: Sequence[float],
    student_logits: Sequence[float],
    *,
    temperature: float = 2.0,
) -> float:
    if temperature <= 0.0 or not math.isfinite(temperature):
        raise ValueError("temperature KL doit etre > 0")
    if len(teacher_probs) != len(student_logits):
        raise ValueError("teacher/student de tailles differentes")
    total_teacher = sum(teacher_probs)
    if total_teacher <= 0.0:
        raise ValueError("distribution teacher vide")
    teacher = [max(0.0, value) / total_teacher for value in teacher_probs]
    student = softmax([value / temperature for value in student_logits])
    total = 0.0
    for t_value, s_value in zip(teacher, student, strict=True):
        if t_value > 0.0:
            if s_value <= 0.0:
                return math.inf
            total += t_value * math.log(t_value / s_value)
    return total


def pinball_loss(prediction: float, target: float, tau: float) -> float:
    if not (0.0 < tau < 1.0):
        raise ValueError("tau doit etre dans (0, 1)")
    error = target - prediction
    return tau * error if error >= 0.0 else (tau - 1.0) * error


def cost_multitask_loss(
    *,
    classes_logits: Sequence[float],
    class_targets: Sequence[int | None],
    quantiles_raw: Sequence[float],
    quantile_targets: Sequence[float | None],
    flags_logits: Sequence[float],
    flag_targets: Sequence[float | None],
    teacher_probs: Sequence[Sequence[float]] | None = None,
    kl_weight: float = 0.5,
    temperature_kl: float = 2.0,
) -> dict[str, float]:
    """Perte Axe B: CE CPU/pic (+KL), pinball quantiles, BCE optimal/incertain."""
    logits = _flat_floats(classes_logits, 2 * COST_CLASSES, "classes_logits")
    raw_quantiles = _flat_floats(quantiles_raw, COST_QUANTILES * 3, "quantiles_raw")
    flags = _flat_floats(flags_logits, COST_FLAGS, "flags_logits")
    if len(class_targets) != 2:
        raise ValueError("class_targets doit avoir 2 entrees (CPU, pic)")
    if len(quantile_targets) != COST_QUANTILES:
        raise ValueError("quantile_targets doit avoir 5 entrees")
    if len(flag_targets) != COST_FLAGS:
        raise ValueError("flag_targets doit avoir 2 entrees")

    ce_terms: list[float] = []
    kl_terms: list[float] = []
    for axis in range(2):
        target = class_targets[axis]
        axis_logits = logits[axis * COST_CLASSES : (axis + 1) * COST_CLASSES]
        if target is not None:
            ce_terms.append(cross_entropy(axis_logits, int(target)))
        if teacher_probs is not None and teacher_probs[axis] is not None:
            kl_terms.append(
                kl_divergence(
                    teacher_probs[axis], axis_logits, temperature=temperature_kl
                )
            )
    pinball_terms: list[float] = []
    for slot in range(COST_QUANTILES):
        target = quantile_targets[slot]
        if target is None:
            continue
        base = raw_quantiles[slot * 3]
        lower_raw = raw_quantiles[slot * 3 + 1]
        upper_raw = raw_quantiles[slot * 3 + 2]
        lower, median, upper = ordered_quantiles(base, lower_raw, upper_raw)
        pinball_terms.append(
            pinball_loss(lower, float(target), QUANTILE_LEVELS[0])
            + pinball_loss(median, float(target), QUANTILE_LEVELS[1])
            + pinball_loss(upper, float(target), QUANTILE_LEVELS[2])
        )
    bce_terms: list[float] = []
    for index in range(COST_FLAGS):
        target = flag_targets[index]
        if target is not None:
            target_value = float(target)
            bce_terms.append(-_bce_flag(flags[index], target_value))
    ce_loss = sum(ce_terms) / len(ce_terms) if ce_terms else 0.0
    kl_loss = sum(kl_terms) / len(kl_terms) if kl_terms else 0.0
    pinball_loss_value = (
        sum(pinball_terms) / len(pinball_terms) if pinball_terms else 0.0
    )
    bce_loss = sum(bce_terms) / len(bce_terms) if bce_terms else 0.0
    total = ce_loss + kl_weight * kl_loss + 0.5 * pinball_loss_value + bce_loss
    return {
        "loss": total,
        "ce": ce_loss,
        "kl": kl_loss,
        "pinball": pinball_loss_value,
        "bce": bce_loss,
    }


def _bce_flag(logit: float, target: float) -> float:
    return target * _log_sigmoid(logit) + (1.0 - target) * _log_sigmoid(-logit)


def conformal_quantile_value(
    violations: Sequence[float], *, alpha: float = ALPHA_DEFAULT
) -> float:
    if not (0.0 < alpha < 1.0):
        raise ValueError("alpha doit etre dans (0, 1)")
    values = _flat_floats(violations, len(violations), "violations")
    for value in values:
        if value < -1e-12:
            raise ValueError("violation negative")
    if not values:
        return 1.0
    ordered = sorted(max(0.0, value) for value in values)
    rank = math.ceil((len(ordered) + 1) * (1.0 - alpha) - 1e-12)
    if rank > len(ordered):
        return 1.0
    return max(0.0, ordered[max(1, rank) - 1])


def conformal_cost_widening(
    calibration_records: Sequence[Mapping[str, Any]],
    *,
    alpha: float = ALPHA_DEFAULT,
) -> list[float]:
    """Calcule q_cost (5 elargissements non negatifs) sur ``calib_conformal``."""
    violations: list[list[float]] = [[] for _ in range(COST_QUANTILES)]
    for record in calibration_records:
        targets = record.get("targets", record.get("quantile_targets"))
        raw = record.get("raw_quantiles", record.get("quantiles_raw"))
        if targets is None or raw is None:
            continue
        target_values = [float(value) for value in targets]
        raw_values = [float(value) for value in raw]
        if len(target_values) != COST_QUANTILES:
            raise CostAuditError("targets doit avoir 5 entrees")
        if len(raw_values) != COST_QUANTILES * 3:
            raise CostAuditError("raw_quantiles doit avoir 15 entrees")
        for slot in range(COST_QUANTILES):
            lower, _median, upper = ordered_quantiles(
                raw_values[slot * 3],
                raw_values[slot * 3 + 1],
                raw_values[slot * 3 + 2],
            )
            target = target_values[slot]
            if not math.isfinite(target):
                raise CostAuditError("target non finie")
            violations[slot].append(max(0.0, lower - target, target - upper))
    return [
        conformal_quantile_value(slot_violations, alpha=alpha)
        for slot_violations in violations
    ]


# --- Borne exacte BetaInv (controle des faux positifs) --------------------


def _betacf(a: float, b: float, x: float) -> float:
    max_iter = 200
    eps = 3e-14
    fp_min = 1e-300
    qab = a + b
    qap = a + 1.0
    qam = a - 1.0
    c = 1.0
    d = 1.0 - qab * x / qap
    if abs(d) < fp_min:
        d = fp_min
    d = 1.0 / d
    h = d
    for m in range(1, max_iter + 1):
        m2 = 2 * m
        aa = m * (b - m) * x / ((qam + m2) * (a + m2))
        d = 1.0 + aa * d
        if abs(d) < fp_min:
            d = fp_min
        c = 1.0 + aa / c
        if abs(c) < fp_min:
            c = fp_min
        d = 1.0 / d
        h *= d * c
        aa = -(a + m) * (qab + m) * x / ((a + m2) * (qap + m2))
        d = 1.0 + aa * d
        if abs(d) < fp_min:
            d = fp_min
        c = 1.0 + aa / c
        if abs(c) < fp_min:
            c = fp_min
        d = 1.0 / d
        delta = d * c
        h *= delta
        if abs(delta - 1.0) < eps:
            break
    return h


def regularized_incomplete_beta(x: float, a: float, b: float) -> float:
    if not (a > 0.0 and b > 0.0):
        raise ValueError("a et b doivent etre > 0")
    if x <= 0.0:
        return 0.0
    if x >= 1.0:
        return 1.0
    log_beta = math.lgamma(a + b) - math.lgamma(a) - math.lgamma(b)
    front = math.exp(log_beta + a * math.log(x) + b * math.log1p(-x))
    if x < (a + 1.0) / (a + b + 2.0):
        return front * _betacf(a, b, x) / a
    return 1.0 - front * _betacf(b, a, 1.0 - x) / b


def beta_inverse(p: float, a: float, b: float) -> float:
    """Quantile Beta(a, b) par bissection sur la fonction beta incomplète."""
    if not (0.0 <= p <= 1.0):
        raise ValueError("p doit etre dans [0, 1]")
    if p == 0.0:
        return 0.0
    if p == 1.0:
        return 1.0
    low = 0.0
    high = 1.0
    for _ in range(120):
        mid = (low + high) / 2.0
        value = regularized_incomplete_beta(mid, a, b)
        if value < p:
            low = mid
        else:
            high = mid
    return (low + high) / 2.0


def binomial_upper_bound(
    alerts: int, total: int, *, alpha: float = ALPHA_DEFAULT, routes: int = 1
) -> float:
    """Borne superieure exacte unilaterale ``BetaInv(1-alpha/m, k+1, n-k)``."""
    if isinstance(alerts, bool) or isinstance(total, bool):
        raise ValueError("alerts/total doivent etre des entiers")
    if total < 0 or alerts < 0 or alerts > total:
        raise ValueError("compteurs invalides (0 <= k <= n)")
    if routes <= 0:
        raise ValueError("routes doit etre > 0")
    if not (0.0 < alpha < 1.0) or alpha / routes >= 1.0:
        raise ValueError("alpha invalide")
    if total == 0 or alerts == total:
        return 1.0
    return beta_inverse(1.0 - alpha / routes, alerts + 1.0, total - alerts)


def _prediction_flags(record: Mapping[str, Any]) -> tuple[float, float]:
    if "prob_already_optimal" in record or "uncertainty" in record:
        prob = float(record.get("prob_already_optimal", 0.0))
        unc = float(record.get("uncertainty", 0.0))
    else:
        raw = record.get("flags_logits", record.get("flags"))
        if raw is None:
            raise CostAuditError("record sans prob_already_optimal ni flags")
        values = [
            float(value)
            for value in (raw if isinstance(raw, (list, tuple)) else list(raw))
        ]
        if len(values) != COST_FLAGS:
            raise CostAuditError("flags doit avoir 2 entrees")
        prob = sigmoid(values[0])
        unc = sigmoid(values[1])
    if not (math.isfinite(prob) and math.isfinite(unc)):
        raise CostAuditError("probabilites non finies")
    if not (0.0 <= prob <= 1.0 and 0.0 <= unc <= 1.0):
        raise CostAuditError("probabilites hors [0, 1]")
    return prob, unc


def audit_cost_predictions(
    records: Sequence[Mapping[str, Any]],
    *,
    alpha: float = ALPHA_DEFAULT,
    routes: int = 1,
    fpr_limit: float = 0.05,
    min_recall: float = 0.70,
    prob_threshold: float = 0.05,
    uncertainty_threshold: float = 0.10,
) -> dict[str, Any]:
    """Audit independant: borne BetaInv FPR optimal <= 5 %, rappel >= 0,70."""
    optimal_total = 0
    false_positives = 0
    improvement_total = 0
    improvement_recalled = 0
    abstained_alerts = 0
    for record in records:
        if "is_optimal" in record:
            is_optimal = bool(record["is_optimal"])
        elif "already_optimal" in record:
            is_optimal = bool(record["already_optimal"])
        else:
            raise CostAuditError("record sans is_optimal/already_optimal")
        is_improvement = bool(
            record.get("is_improvement", record.get("improvement_candidate", not is_optimal))
        )
        prob, uncertainty = _prediction_flags(record)
        gap_ok = bool(record.get("gap_ok", True))
        opaque = bool(record.get("opaque_dominant", False))
        eligible = (
            not opaque
            and gap_ok
            and prob < prob_threshold
            and uncertainty <= uncertainty_threshold
        )
        if is_optimal:
            optimal_total += 1
            if eligible:
                false_positives += 1
            if record.get("abstained"):
                abstained_alerts += 1
        elif is_improvement:
            improvement_total += 1
            if eligible:
                improvement_recalled += 1
    fpr = false_positives / optimal_total if optimal_total else None
    recall = improvement_recalled / improvement_total if improvement_total else None
    upper_bound = (
        binomial_upper_bound(false_positives, optimal_total, alpha=alpha, routes=routes)
        if optimal_total
        else None
    )
    fpr_bound_ok = upper_bound is not None and upper_bound <= fpr_limit
    fpr_observed_ok = fpr is not None and fpr <= fpr_limit
    recall_ok = recall is not None and recall >= min_recall
    reasons: list[str] = []
    if not optimal_total:
        reasons.append("no optimal examples in audit")
    if not improvement_total:
        reasons.append("no improvement examples in audit")
    if upper_bound is not None and upper_bound > fpr_limit:
        reasons.append(f"FPR upper bound {upper_bound:.4f} > {fpr_limit}")
    if fpr is not None and fpr > fpr_limit:
        reasons.append(f"FPR observe {fpr:.4f} > {fpr_limit}")
    if recall is not None and recall < min_recall:
        reasons.append(f"recall {recall:.4f} < {min_recall}")
    audit_passed = fpr_bound_ok and fpr_observed_ok and recall_ok
    return {
        "n_optimal": optimal_total,
        "false_positives": false_positives,
        "false_positive_rate": fpr,
        "fpr_upper_bound": upper_bound,
        "fpr_limit": fpr_limit,
        "fpr_bound_ok": fpr_bound_ok,
        "n_improvement": improvement_total,
        "improvements_recalled": improvement_recalled,
        "recall_improvements": recall,
        "min_recall": min_recall,
        "recall_ok": recall_ok,
        "abstained_optimal": abstained_alerts,
        "alpha": alpha,
        "routes": routes,
        "audit_passed": audit_passed,
        "reasons": reasons,
    }


def train_cost_torch(
    train_records: Sequence[Mapping[str, Any]],
    *,
    epochs: int = 12,
    learning_rate: float = 3e-4,
    seed: int = 42,
) -> dict[str, Any]:
    """Entrainement PyTorch distant (import paresseux, jamais execute hors GPU)."""
    import torch
    from torch import nn
    from torch.nn import functional as F

    torch.manual_seed(seed)

    class CostNet(nn.Module):
        def __init__(self) -> None:
            super().__init__()
            self.site = nn.Linear(SITE_DIM, SITE_HIDDEN_DIM)
            self.fc1 = nn.Linear(POOLED_DIM, 32)
            self.classes_a = nn.Linear(32, 14)
            self.classes_b = nn.Linear(CONTEXT_DIM, 14)
            self.quantiles = nn.Linear(POOLED_DIM, 15)
            self.flags = nn.Linear(CONTEXT_DIM, 2)

        def forward(
            self,
            pooled: torch.Tensor,
            context: torch.Tensor,
            valid: torch.Tensor,
        ) -> tuple[torch.Tensor, torch.Tensor, torch.Tensor]:
            hidden = torch.relu(self.fc1(pooled))
            ctx = context * valid
            classes = self.classes_a(hidden) + self.classes_b(ctx)
            quantiles = self.quantiles(pooled)
            flags = self.flags(ctx)
            return classes, quantiles, flags

    model = CostNet()
    optimizer = torch.optim.AdamW(model.parameters(), lr=learning_rate)
    history: list[float] = []
    for _ in range(epochs):
        model.train()
        epoch_loss = 0.0
        for record in train_records:
            pooled = torch.tensor(record["pooled"], dtype=torch.float32).unsqueeze(0)
            context = torch.tensor(record["context"], dtype=torch.float32).unsqueeze(0)
            valid = torch.tensor(record["valid"], dtype=torch.float32).unsqueeze(0)
            optimizer.zero_grad()
            classes, quantiles, flags = model(pooled, context, valid)
            loss = torch.zeros(())
            class_targets = record.get("class_targets")
            if class_targets is not None:
                for axis, target in enumerate(class_targets):
                    if target is not None:
                        logits = classes[0, axis * 7 : (axis + 1) * 7]
                        loss = loss + F.cross_entropy(
                            logits.unsqueeze(0), torch.tensor([int(target)])
                        )
            quantile_targets = record.get("quantile_targets")
            if quantile_targets is not None:
                raw = quantiles[0]
                for slot, target in enumerate(quantile_targets):
                    if target is None:
                        continue
                    base = raw[slot * 3]
                    lower = base - F.softplus(raw[slot * 3 + 1])
                    upper = base + F.softplus(raw[slot * 3 + 2])
                    target_tensor = torch.tensor(float(target))
                    loss = loss + (
                        torch.maximum(
                            0.05 * (target_tensor - lower),
                            -0.95 * (target_tensor - lower),
                        )
                        + torch.maximum(
                            0.50 * (target_tensor - base),
                            -0.50 * (target_tensor - base),
                        )
                        + torch.maximum(
                            0.95 * (target_tensor - upper),
                            -0.05 * (target_tensor - upper),
                        )
                    )
            flag_targets = record.get("flag_targets")
            if flag_targets is not None:
                for index, target in enumerate(flag_targets):
                    if target is not None:
                        loss = loss + F.binary_cross_entropy_with_logits(
                            flags[0, index], torch.tensor(float(target))
                        )
            loss.backward()
            optimizer.step()
            epoch_loss += float(loss.detach().cpu())
        history.append(epoch_loss / max(1, len(train_records)))
    state = {
        name: _serialize_linear_param(tensor)
        for name, tensor in model.state_dict().items()
    }
    weights = {
        "site_fc1_weight": state["site.weight"],
        "site_fc1_bias": state["site.bias"],
        "cost_fc1_weight": state["fc1.weight"],
        "cost_fc1_bias": state["fc1.bias"],
        "cost_classes_a_weight": state["classes_a.weight"],
        "cost_classes_a_bias": state["classes_a.bias"],
        "cost_classes_b_weight": state["classes_b.weight"],
        "cost_classes_b_bias": state["classes_b.bias"],
        "cost_quantiles_weight": state["quantiles.weight"],
        "cost_quantiles_bias": state["quantiles.bias"],
        "cost_flags_weight": state["flags.weight"],
        "cost_flags_bias": state["flags.bias"],
    }
    return {"weights": weights, "history": history}


site_features = extract_site_features
context_features = extract_context_features
q_cost_conformal = conformal_cost_widening
audit_cost = audit_cost_predictions
beta_inv = beta_inverse


__all__ = [
    "ALPHA_DEFAULT",
    "COST_CLASSES",
    "COST_FLAGS",
    "COST_QUANTILES",
    "CONTEXT_DIM",
    "POOLED_DIM",
    "SITE_DIM",
    "SITE_HIDDEN_DIM",
    "CostAuditError",
    "SiteCostInput",
    "audit_cost_predictions",
    "beta_inverse",
    "binomial_upper_bound",
    "conformal_cost_widening",
    "conformal_quantile_value",
    "cost_forward",
    "cost_multitask_loss",
    "extract_context_features",
    "extract_site_features",
    "ordered_quantiles",
    "pool_site_hiddens",
    "regularized_incomplete_beta",
    "site_forward",
    "symbolic_magnitude",
    "train_cost_torch",
]
