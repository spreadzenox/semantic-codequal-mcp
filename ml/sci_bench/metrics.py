"""Metriques et calibrations du protocole benchmark (Phase 2/3).

Implementation stdlib pure: qualite binaire, classement, abstention, faux
blocages, calibration (ECE/Brier), bootstrap apparie par composantes de split,
critere de degradation R3 -> R0, et metriques de cout/optimalite (grille
O(1)..exp, Spearman, Kendall tau-b). Les labels F sont interdits en binaire et
tout ratio au denominateur nul vaut ``None``.
"""

from __future__ import annotations

import math
import random
from collections import Counter, defaultdict
from collections.abc import Callable, Mapping, Sequence
from dataclasses import asdict, dataclass
from typing import Any

SEMANTIC_LABELS: tuple[str, ...] = ("A", "B", "C", "D", "E", "F")
ABSTAIN_VALUES: frozenset[str] = frozenset({"UNKNOWN", "ABSTAIN", "ABSTENTION", "?"})
COST_CLASSES: tuple[str, ...] = (
    "O(1)",
    "O(log n)",
    "O(n)",
    "O(n log n)",
    "O(n^2)",
    "O(n^k)",
    "O(exp)",
)
_COST_ALIASES: dict[str, str] = {
    "o(1)": "O(1)",
    "1": "O(1)",
    "constant": "O(1)",
    "o(log n)": "O(log n)",
    "o(logn)": "O(log n)",
    "log": "O(log n)",
    "logarithmic": "O(log n)",
    "o(n)": "O(n)",
    "linear": "O(n)",
    "o(n log n)": "O(n log n)",
    "o(nlogn)": "O(n log n)",
    "n log n": "O(n log n)",
    "o(n^2)": "O(n^2)",
    "o(n²)": "O(n^2)",
    "o(n**2)": "O(n^2)",
    "quadratic": "O(n^2)",
    "o(n^3)": "O(n^k)",
    "o(n³)": "O(n^k)",
    "o(n^k)": "O(n^k)",
    "o(n^c)": "O(n^k)",
    "poly": "O(n^k)",
    "polynomial": "O(n^k)",
    "o(exp)": "O(exp)",
    "exp": "O(exp)",
    "exponential": "O(exp)",
    "o(2^n)": "O(exp)",
}


class MetricError(ValueError):
    """Erreur de validation des metriques."""


class InvalidLabelError(MetricError):
    """Label semantique inconnu."""


class ForbiddenBinaryLabelError(InvalidLabelError):
    """Label F interdit comme negatif (ou positif) binaire."""


def normalize_semantic_label(label: Any) -> str:
    if not isinstance(label, str):
        raise InvalidLabelError(f"Label semantique invalide: {label!r}")
    clean = label.strip().upper()
    if clean not in SEMANTIC_LABELS:
        raise InvalidLabelError(f"Label semantique inconnu: {label!r}")
    return clean


def label_to_binary(
    label: Any,
    *,
    grid: str = "strict",
    b_applicable: bool | None = None,
) -> bool | None:
    """Convertit A-F en binaire selon la grille stricte ou operationnelle.

    F n'est jamais un negatif binaire: levee explicite. Les labels exclus de la
    grille retournent ``None`` (hors denominateur). B operationnel exige
    ``b_applicable`` explicite; un B non applicable est exclu.
    """
    clean = normalize_semantic_label(label)
    if clean == "F":
        raise ForbiddenBinaryLabelError(
            "Label F interdit comme negatif binaire (indetermine hors binaire)"
        )
    if grid == "strict":
        if clean == "A":
            return True
        if clean == "D":
            return False
        return None
    if grid == "operational":
        if clean == "A":
            return True
        if clean == "D":
            return False
        if clean == "C":
            return True
        if clean == "E":
            return False
        if clean == "B":
            if b_applicable is None:
                raise MetricError("B operationnel exige b_applicable explicite")
            if not isinstance(b_applicable, bool):
                raise MetricError("b_applicable doit etre un booleen")
            return True if b_applicable else None
    raise MetricError(f"Grille binaire inconnue: {grid!r}")


def _coerce_truth(value: Any) -> bool:
    if isinstance(value, bool):
        return value
    if isinstance(value, int) and value in (0, 1):
        return bool(value)
    if isinstance(value, str):
        clean = value.strip().upper()
        if clean == "F":
            raise ForbiddenBinaryLabelError(
                "Label F interdit comme negatif binaire (indetermine hors binaire)"
            )
        if clean == "A":
            return True
        if clean == "D":
            return False
        if clean in SEMANTIC_LABELS:
            raise InvalidLabelError(
                f"Label {clean} hors grille binaire stricte; utiliser label_to_binary"
            )
        raise InvalidLabelError(f"Verite binaire invalide: {value!r}")
    raise InvalidLabelError(f"Verite binaire invalide: {value!r}")


def _coerce_prediction(value: Any) -> bool | None:
    if value is None:
        return None
    if isinstance(value, bool):
        return value
    if isinstance(value, int) and value in (0, 1):
        return bool(value)
    if isinstance(value, str):
        clean = value.strip().upper()
        if clean in ABSTAIN_VALUES:
            return None
        if clean == "F":
            # Une prediction indeterminee est une abstention, jamais un negatif.
            return None
        if clean == "A":
            return True
        if clean == "D":
            return False
        if clean in SEMANTIC_LABELS:
            raise InvalidLabelError(
                f"Prediction {clean} hors grille binaire stricte; utiliser label_to_binary"
            )
        raise InvalidLabelError(f"Prediction binaire invalide: {value!r}")
    raise InvalidLabelError(f"Prediction binaire invalide: {value!r}")


def _validate_probability(value: Any, name: str = "probability") -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise MetricError(f"{name} doit etre un nombre dans [0, 1]")
    number = float(value)
    if not math.isfinite(number) or number < 0.0 or number > 1.0:
        raise MetricError(f"{name} hors [0, 1]: {value!r}")
    return number


@dataclass(frozen=True)
class BinaryMetrics:
    n_eligible: int
    n_decided: int
    abstentions: int
    positive_abstentions: int
    negative_abstentions: int
    tp: int
    fp: int
    fn: int
    tn: int
    precision: float | None
    recall: float | None
    f1: float | None
    e2e_recall: float | None
    support_positive: int
    support_negative: int

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


def binary_metrics(y_true: Sequence[Any], y_pred: Sequence[Any]) -> BinaryMetrics:
    """Precision/rappel/F1 sur decisions rendues + rappel bout-en-bout."""
    truths = [_coerce_truth(value) for value in y_true]
    predictions = [_coerce_prediction(value) for value in y_pred]
    if len(truths) != len(predictions):
        raise MetricError("y_true et y_pred doivent avoir la meme longueur")
    tp = fp = fn = tn = 0
    pos_abstain = neg_abstain = 0
    for truth, prediction in zip(truths, predictions, strict=True):
        if prediction is None:
            if truth:
                pos_abstain += 1
            else:
                neg_abstain += 1
            continue
        if truth and prediction:
            tp += 1
        elif not truth and prediction:
            fp += 1
        elif truth and not prediction:
            fn += 1
        else:
            tn += 1
    n_decided = tp + fp + fn + tn
    abstentions = pos_abstain + neg_abstain
    support_positive = tp + fn + pos_abstain
    support_negative = tn + fp + neg_abstain
    precision = tp / (tp + fp) if (tp + fp) > 0 else None
    recall = tp / (tp + fn) if (tp + fn) > 0 else None
    if precision is None or recall is None:
        f1 = None
    elif precision + recall == 0:
        f1 = 0.0
    else:
        f1 = 2 * precision * recall / (precision + recall)
    e2e_recall = tp / support_positive if support_positive > 0 else None
    return BinaryMetrics(
        n_eligible=len(truths),
        n_decided=n_decided,
        abstentions=abstentions,
        positive_abstentions=pos_abstain,
        negative_abstentions=neg_abstain,
        tp=tp,
        fp=fp,
        fn=fn,
        tn=tn,
        precision=precision,
        recall=recall,
        f1=f1,
        e2e_recall=e2e_recall,
        support_positive=support_positive,
        support_negative=support_negative,
    )


def _mean_defined(values: Sequence[float | None]) -> float | None:
    clean = [value for value in values if value is not None]
    if not clean:
        return None
    return sum(clean) / len(clean)


def binary_metrics_by_repo(
    y_true: Sequence[Any],
    y_pred: Sequence[Any],
    repos: Sequence[str],
) -> dict[str, Any]:
    """Metriques par depot, micro (pool) et macro (moyenne par depot)."""
    if not (len(y_true) == len(y_pred) == len(repos)):
        raise MetricError("y_true, y_pred et repos doivent avoir la meme longueur")
    grouped: dict[str, list[int]] = defaultdict(list)
    for index, repo in enumerate(repos):
        if not isinstance(repo, str) or not repo:
            raise MetricError("identifiant de depot invalide")
        grouped[repo].append(index)
    per_repo: dict[str, dict[str, Any]] = {}
    for repo in sorted(grouped):
        indices = grouped[repo]
        metrics = binary_metrics(
            [y_true[i] for i in indices], [y_pred[i] for i in indices]
        )
        per_repo[repo] = metrics.to_dict()
    micro = binary_metrics(y_true, y_pred).to_dict()
    metric_names = ("precision", "recall", "f1", "e2e_recall")
    macro: dict[str, float | None] = {
        name: _mean_defined([entry[name] for entry in per_repo.values()])
        for name in metric_names
    }
    macro["repo_count"] = len(per_repo)
    return {"per_repo": per_repo, "micro": micro, "macro": macro}


@dataclass(frozen=True)
class RankingMetrics:
    recall_at_k: dict[int, float | None]
    mrr: float | None
    map: float | None
    query_count: int
    evaluated_queries: int
    unjudged_candidate_share: float | None

    def to_dict(self) -> dict[str, Any]:
        data = asdict(self)
        data["recall_at_k"] = {str(k): v for k, v in self.recall_at_k.items()}
        return data


@dataclass(frozen=True)
class _Query:
    relevant: frozenset[str]
    ranked: tuple[str, ...]
    unjudged: int | None
    candidates: int | None


def _normalize_query(query: Any) -> _Query:
    if isinstance(query, Mapping):
        relevant_raw = query.get("relevant", query.get("relevant_ids", ()))
        ranked_raw = query.get("ranked", query.get("candidates", query.get("ranking", ())))
        unjudged = query.get("unjudged")
        candidates = query.get("candidate_count", query.get("candidates_count"))
    else:
        relevant_raw = getattr(query, "relevant", ())
        ranked_raw = getattr(query, "ranked", ())
        unjudged = getattr(query, "unjudged", None)
        candidates = getattr(query, "candidates", None)
    if isinstance(relevant_raw, str):
        relevant_ids = {relevant_raw}
    else:
        relevant_ids = {str(item) for item in relevant_raw}
    ranked_ids = tuple(str(item) for item in ranked_raw)
    if unjudged is not None and (
        isinstance(unjudged, bool) or not isinstance(unjudged, int) or unjudged < 0
    ):
        raise MetricError("unjudged doit etre un entier >= 0")
    if candidates is not None:
        if isinstance(candidates, bool) or not isinstance(candidates, int) or candidates < 0:
            raise MetricError("candidate_count doit etre un entier >= 0")
        if unjudged is not None and unjudged > candidates:
            raise MetricError("unjudged ne peut pas depasser candidate_count")
    return _Query(
        relevant=frozenset(relevant_ids),
        ranked=ranked_ids,
        unjudged=unjudged,
        candidates=candidates,
    )


def _recall_at_k_query(query: _Query, k: int) -> float | None:
    if k < 1 or not query.relevant:
        return None
    top = set(query.ranked[:k])
    return len(top & query.relevant) / len(query.relevant)


def _reciprocal_rank(query: _Query, cutoff: int | None = None) -> float | None:
    if not query.relevant:
        return None
    ranked = query.ranked if cutoff is None else query.ranked[:cutoff]
    for rank, doc_id in enumerate(ranked, start=1):
        if doc_id in query.relevant:
            return 1.0 / rank
    return 0.0


def _average_precision(query: _Query, cutoff: int | None = None) -> float | None:
    if not query.relevant:
        return None
    ranked = query.ranked if cutoff is None else query.ranked[:cutoff]
    hits = 0
    seen: set[str] = set()
    precision_sum = 0.0
    for rank, doc_id in enumerate(ranked, start=1):
        if doc_id in query.relevant and doc_id not in seen:
            seen.add(doc_id)
            hits += 1
            precision_sum += hits / rank
    return precision_sum / len(query.relevant)


def ranking_metrics(
    queries: Sequence[Any],
    *,
    ks: Sequence[int] = (1, 5, 10, 50),
    cutoff: int | None = None,
) -> RankingMetrics:
    normalized = [_normalize_query(query) for query in queries]
    if cutoff is not None and (
        isinstance(cutoff, bool) or not isinstance(cutoff, int) or cutoff < 1
    ):
        raise MetricError("cutoff doit etre un entier >= 1")
    for k in ks:
        if isinstance(k, bool) or not isinstance(k, int) or k < 1:
            raise MetricError("K doivent etre des entiers >= 1")
    recall_values: dict[int, float | None] = {}
    for k in ks:
        values = [_recall_at_k_query(query, k) for query in normalized]
        recall_values[k] = _mean_defined(values)
    mrr_values = [_reciprocal_rank(query, cutoff) for query in normalized]
    map_values = [_average_precision(query, cutoff) for query in normalized]
    evaluated = sum(1 for query in normalized if query.relevant)
    unjudged_values = [query.unjudged for query in normalized if query.unjudged is not None]
    candidate_values = [query.candidates for query in normalized if query.candidates is not None]
    share: float | None = None
    if unjudged_values and sum(candidate_values) > 0:
        share = sum(unjudged_values) / sum(candidate_values)
    return RankingMetrics(
        recall_at_k=recall_values,
        mrr=_mean_defined(mrr_values),
        map=_mean_defined(map_values),
        query_count=len(normalized),
        evaluated_queries=evaluated,
        unjudged_candidate_share=share,
    )


def recall_at_k(queries: Sequence[Any], k: int) -> float | None:
    return ranking_metrics(queries, ks=(k,)).recall_at_k[k]


def mrr(queries: Sequence[Any], *, cutoff: int | None = None) -> float | None:
    return ranking_metrics(queries, ks=(1,), cutoff=cutoff).mrr


def mean_average_precision(
    queries: Sequence[Any], *, cutoff: int | None = None
) -> float | None:
    return ranking_metrics(queries, ks=(1,), cutoff=cutoff).map


def _is_abstain(value: Any) -> bool:
    if value is None:
        return True
    if isinstance(value, str):
        return value.strip().upper() in ABSTAIN_VALUES
    return False


def abstention_rate(decisions: Sequence[Any]) -> float | None:
    """UNKNOWN / eligibles; ``None`` si aucun element eligible."""
    if len(decisions) == 0:
        return None
    unknowns = sum(1 for decision in decisions if _is_abstain(decision))
    return unknowns / len(decisions)


def abstention_summary(
    decisions: Sequence[Any],
    *,
    group_by: Sequence[str] | None = None,
) -> dict[str, Any]:
    """Taux global et ventilation optionnelle par cause/outil/label/strate."""
    unknown = sum(1 for decision in decisions if _is_abstain(decision))
    total = len(decisions)
    report: dict[str, Any] = {
        "eligible": total,
        "unknown": unknown,
        "rate": (unknown / total if total > 0 else None),
    }
    if group_by is not None:
        if len(group_by) != total:
            raise MetricError("group_by doit avoir la meme longueur que decisions")
        groups: dict[str, dict[str, Any]] = {}
        grouped_total: Counter[str] = Counter()
        grouped_unknown: Counter[str] = Counter()
        for decision, group in zip(decisions, group_by, strict=True):
            key = str(group)
            grouped_total[key] += 1
            if _is_abstain(decision):
                grouped_unknown[key] += 1
        for key in sorted(grouped_total):
            eligible = grouped_total[key]
            groups[key] = {
                "eligible": eligible,
                "unknown": grouped_unknown[key],
                "rate": grouped_unknown[key] / eligible if eligible else None,
            }
        report["by_group"] = groups
    return report


def false_block_metrics(records: Sequence[Any]) -> dict[str, Any]:
    """Faux blocages sur diffs non regressifs et rappel sur diffs regressifs."""
    admissible = non_regressive = regressive_total = false_blocks = 0
    total_blocks = true_blocks = 0
    for record in records:
        if isinstance(record, Mapping):
            if "admissible" in record and not bool(record["admissible"]):
                continue
            regressive = record.get(
                "is_regressive", record.get("regression", record.get("true_regression"))
            )
            blocked = record.get("blocked", record.get("block"))
        elif isinstance(record, (tuple, list)) and len(record) >= 2:
            regressive, blocked = record[0], record[1]
            if len(record) >= 3 and not bool(record[2]):
                continue
        else:
            raise MetricError(f"Enregistrement de faux blocage invalide: {record!r}")
        if not isinstance(regressive, bool) or not isinstance(blocked, bool):
            raise MetricError("is_regressive et blocked doivent etre booleens")
        admissible += 1
        if blocked:
            total_blocks += 1
        if regressive:
            regressive_total += 1
            if blocked:
                true_blocks += 1
        else:
            non_regressive += 1
            if blocked:
                false_blocks += 1
    return {
        "admissible_diffs": admissible,
        "non_regressive_diffs": non_regressive,
        "false_blocks": false_blocks,
        "false_block_rate": (
            false_blocks / non_regressive if non_regressive > 0 else None
        ),
        "total_blocks": total_blocks,
        "false_blocks_over_blocks": (
            false_blocks / total_blocks if total_blocks > 0 else None
        ),
        "regressive_diffs": regressive_total,
        "regression_recall": (
            true_blocks / regressive_total if regressive_total > 0 else None
        ),
    }


def false_block_rate(records: Sequence[Any]) -> float | None:
    return false_block_metrics(records)["false_block_rate"]


def reliability_bins(
    y_true: Sequence[Any],
    probs: Sequence[float],
    *,
    n_bins: int = 10,
) -> list[dict[str, float | int]]:
    """Bins de confiance a largeur fixe [0, 1] avec effectif et taux observe."""
    truths = [_coerce_truth(value) for value in y_true]
    probabilities = [_validate_probability(value) for value in probs]
    if len(truths) != len(probabilities):
        raise MetricError("y_true et probs doivent avoir la meme longueur")
    if isinstance(n_bins, bool) or not isinstance(n_bins, int) or n_bins < 1:
        raise MetricError("n_bins doit etre un entier >= 1")
    counts = [0] * n_bins
    conf_sum = [0.0] * n_bins
    true_sum = [0.0] * n_bins
    for truth, probability in zip(truths, probabilities, strict=True):
        index = min(int(probability * n_bins), n_bins - 1)
        counts[index] += 1
        conf_sum[index] += probability
        true_sum[index] += 1.0 if truth else 0.0
    bins: list[dict[str, float | int]] = []
    for index in range(n_bins):
        count = counts[index]
        bins.append(
            {
                "bin": index,
                "lower": index / n_bins,
                "upper": (index + 1) / n_bins,
                "count": count,
                "mean_confidence": (conf_sum[index] / count if count else None),
                "observed_rate": (true_sum[index] / count if count else None),
            }
        )
    return bins


def ece(
    y_true: Sequence[Any],
    probs: Sequence[float],
    *,
    n_bins: int = 10,
) -> float | None:
    """Expected Calibration Error a 10 bins de largeur fixe, ponderee effectif."""
    bins = reliability_bins(y_true, probs, n_bins=n_bins)
    total = sum(int(entry["count"]) for entry in bins)
    if total == 0:
        return None
    value = 0.0
    for entry in bins:
        count = int(entry["count"])
        if count == 0:
            continue
        mean_conf = float(entry["mean_confidence"])
        observed = float(entry["observed_rate"])
        value += (count / total) * abs(observed - mean_conf)
    return value


def brier_score(y_true: Sequence[Any], probs: Sequence[float]) -> float | None:
    truths = [_coerce_truth(value) for value in y_true]
    probabilities = [_validate_probability(value) for value in probs]
    if len(truths) != len(probabilities):
        raise MetricError("y_true et probs doivent avoir la meme longueur")
    if not truths:
        return None
    return sum(
        (probability - (1.0 if truth else 0.0)) ** 2
        for truth, probability in zip(truths, probabilities, strict=True)
    ) / len(truths)


def calibration_metrics(
    y_true: Sequence[Any],
    probs: Sequence[float | None],
    *,
    abstained: Sequence[bool] | None = None,
    n_bins: int = 10,
) -> dict[str, Any]:
    """ECE/Brier avec et sans filtrage des abstentions, avec effectifs scores."""
    if not (len(y_true) == len(probs)):
        raise MetricError("y_true et probs doivent avoir la meme longueur")
    if abstained is not None and len(abstained) != len(y_true):
        raise MetricError("abstained doit avoir la meme longueur que y_true")
    all_truth: list[Any] = []
    all_prob: list[float] = []
    filtered_truth: list[Any] = []
    filtered_prob: list[float] = []
    abstained_count = 0
    for index, (truth, probability) in enumerate(zip(y_true, probs, strict=True)):
        is_abstained = bool(abstained[index]) if abstained is not None else False
        if is_abstained:
            abstained_count += 1
        if probability is None:
            continue
        _validate_probability(probability)
        all_truth.append(truth)
        all_prob.append(probability)
        if not is_abstained:
            filtered_truth.append(truth)
            filtered_prob.append(probability)

    def _summary(truth_values: Sequence[Any], prob_values: Sequence[float]) -> dict[str, Any]:
        return {
            "ece": ece(truth_values, prob_values, n_bins=n_bins) if prob_values else None,
            "brier": brier_score(truth_values, prob_values) if prob_values else None,
            "n_scored": len(prob_values),
        }

    all_summary = _summary(all_truth, all_prob)
    filtered_summary = _summary(filtered_truth, filtered_prob)
    return {
        "all": all_summary,
        "filtered_non_abstained": filtered_summary,
        "with_abstention_scored": all_summary,
        "without_abstention_filtered": filtered_summary,
        "n_eligible": len(y_true),
        "n_abstained": abstained_count,
    }


@dataclass(frozen=True)
class BootstrapResult:
    estimate: float | None
    ci_low: float | None
    ci_high: float | None
    n_components: int
    n_resamples: int
    valid_resamples: int
    confidence: float
    exploratory: bool

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


def _percentile(values: Sequence[float], quantile: float) -> float | None:
    if not values:
        return None
    ordered = sorted(values)
    if len(ordered) == 1:
        return ordered[0]
    position = (len(ordered) - 1) * quantile
    lower = math.floor(position)
    upper = math.ceil(position)
    if lower == upper:
        return ordered[lower]
    weight = position - lower
    return ordered[lower] * (1 - weight) + ordered[upper] * weight


def _group_component_records(
    component_records: Mapping[str, Sequence[Any]] | Sequence[tuple[str, Any]],
) -> dict[str, list[Any]]:
    grouped: dict[str, list[Any]] = {}
    if isinstance(component_records, Mapping):
        for key, values in component_records.items():
            grouped[str(key)] = list(values)
    else:
        for item in component_records:
            if not isinstance(item, (tuple, list)) or len(item) != 2:
                raise MetricError(
                    "component_records doit contenir des couples (composante, donnee)"
                )
            key, value = item
            grouped.setdefault(str(key), []).append(value)
    return {key: grouped[key] for key in sorted(grouped)}


def paired_cluster_bootstrap(
    component_records: Mapping[str, Sequence[Any]] | Sequence[tuple[str, Any]],
    metric_fn: Callable[[list[Any]], float | None],
    *,
    n_resamples: int = 1000,
    seed: int = 42,
    confidence: float = 0.95,
    exploratory_threshold: int = 10,
) -> BootstrapResult:
    """Bootstrap apparie par composantes de split (reéchantillonnage cluster)."""
    if isinstance(seed, bool) or not isinstance(seed, int):
        raise MetricError("seed doit etre un entier")
    if isinstance(n_resamples, bool) or not isinstance(n_resamples, int) or n_resamples < 1:
        raise MetricError("n_resamples doit etre un entier >= 1")
    if not math.isfinite(confidence) or not 0.0 < confidence < 1.0:
        raise MetricError("confidence doit etre dans (0, 1)")
    grouped = _group_component_records(component_records)
    keys = sorted(grouped)
    n_components = len(keys)
    if n_components == 0:
        return BootstrapResult(
            estimate=None,
            ci_low=None,
            ci_high=None,
            n_components=0,
            n_resamples=n_resamples,
            valid_resamples=0,
            confidence=confidence,
            exploratory=True,
        )
    all_records: list[Any] = []
    for key in keys:
        all_records.extend(grouped[key])
    estimate = metric_fn(list(all_records))
    rng = random.Random(seed)
    sampled_values: list[float] = []
    for _ in range(n_resamples):
        draws = [keys[rng.randrange(n_components)] for _ in range(n_components)]
        resampled: list[Any] = []
        for key in draws:
            resampled.extend(grouped[key])
        value = metric_fn(resampled)
        if value is None:
            continue
        if not math.isfinite(value):
            continue
        sampled_values.append(float(value))
    alpha = 1.0 - confidence
    ci_low = _percentile(sampled_values, alpha / 2.0)
    ci_high = _percentile(sampled_values, 1.0 - alpha / 2.0)
    return BootstrapResult(
        estimate=estimate,
        ci_low=ci_low,
        ci_high=ci_high,
        n_components=n_components,
        n_resamples=n_resamples,
        valid_resamples=len(sampled_values),
        confidence=confidence,
        exploratory=n_components < exploratory_threshold,
    )


def _record_field(record: Any, names: Sequence[str], default: Any = None) -> Any:
    if isinstance(record, Mapping):
        for name in names:
            if name in record:
                return record[name]
        return default
    for name in names:
        if hasattr(record, name):
            return getattr(record, name)
    return default


def _ece_bool_probs(truths: Sequence[bool], probs: Sequence[float], n_bins: int) -> float | None:
    if not truths:
        return None
    counts = [0] * n_bins
    conf = [0.0] * n_bins
    obs = [0.0] * n_bins
    for truth, probability in zip(truths, probs, strict=True):
        index = min(int(probability * n_bins), n_bins - 1)
        counts[index] += 1
        conf[index] += probability
        obs[index] += 1.0 if truth else 0.0
    total = len(truths)
    value = 0.0
    for index in range(n_bins):
        if counts[index]:
            value += (counts[index] / total) * abs(
                obs[index] / counts[index] - conf[index] / counts[index]
            )
    return value


def degradation_r3_to_r0(
    records: Sequence[Any],
    *,
    n_resamples: int = 1000,
    seed: int = 42,
    n_bins: int = 10,
    threshold: float = 0.02,
    confidence: float = 0.95,
    decision_threshold: float = 0.5,
    high_confidence: float = 0.9,
) -> dict[str, Any]:
    """Verifie les criteres de degradation R3 -> R0 sur paires appariees.

    Chaque enregistrement porte label (A/D/bool), probability_r3, probability_r0
    et component/split_component. Critere: borne superieure IC 95 % de l'augmentation
    d'ECE et de la confiance moyenne des erreurs au palier degrade <= 0.02.
    """
    if not math.isfinite(threshold) or threshold < 0:
        raise MetricError("threshold doit etre >= 0")
    if not math.isfinite(decision_threshold) or not 0.0 <= decision_threshold <= 1.0:
        raise MetricError("decision_threshold doit etre dans [0, 1]")
    if not math.isfinite(high_confidence) or not 0.0 <= high_confidence <= 1.0:
        raise MetricError("high_confidence doit etre dans [0, 1]")
    normalized: list[dict[str, Any]] = []
    component_records: dict[str, list[dict[str, Any]]] = defaultdict(list)
    for index, record in enumerate(records):
        label_raw = _record_field(record, ("label", "y_true", "truth"))
        if label_raw is None:
            label_value = _record_field(record, ("is_equivalent", "binary"))
            if label_value is None:
                raise MetricError("Chaque enregistrement R3/R0 exige un label")
            truth = _coerce_truth(label_value)
        else:
            truth = _coerce_truth(label_raw)
        p_r3_raw = _record_field(
            record, ("probability_r3", "p_r3", "r3_probability", "r3")
        )
        p_r0_raw = _record_field(
            record, ("probability_r0", "p_r0", "r0_probability", "r0")
        )
        if p_r3_raw is None or p_r0_raw is None:
            raise MetricError("Chaque enregistrement exige probability_r3 et probability_r0")
        p_r3 = _validate_probability(p_r3_raw, "probability_r3")
        p_r0 = _validate_probability(p_r0_raw, "probability_r0")
        component_raw = _record_field(
            record,
            ("component_id", "split_component", "component", "example_id", "id"),
            f"record-{index}",
        )
        component_id = str(component_raw)
        entry = {
            "truth": truth,
            "p_r3": p_r3,
            "p_r0": p_r0,
            "component": component_id,
        }
        normalized.append(entry)
        component_records[component_id].append(entry)

    if not normalized:
        raise MetricError("Aucun enregistrement R3/R0 fourni")

    def _arrays(
        entries: Sequence[dict[str, Any]],
    ) -> tuple[list[bool], list[float], list[float]]:
        return (
            [bool(entry["truth"]) for entry in entries],
            [float(entry["p_r3"]) for entry in entries],
            [float(entry["p_r0"]) for entry in entries],
        )

    def _delta_ece(entries: Sequence[dict[str, Any]]) -> float | None:
        if not entries:
            return None
        truths, p_r3, p_r0 = _arrays(entries)
        ece_r3 = _ece_bool_probs(truths, p_r3, n_bins)
        ece_r0 = _ece_bool_probs(truths, p_r0, n_bins)
        if ece_r3 is None or ece_r0 is None:
            return None
        return ece_r0 - ece_r3

    def _error_flags(truths: Sequence[bool], probs: Sequence[float]) -> list[bool]:
        return [
            ((probability >= decision_threshold) != truth)
            for truth, probability in zip(truths, probs, strict=True)
        ]

    def _delta_error_confidence(entries: Sequence[dict[str, Any]]) -> float | None:
        if not entries:
            return None
        truths, p_r3, p_r0 = _arrays(entries)
        errors_r0 = _error_flags(truths, p_r0)
        indices = [i for i, is_error in enumerate(errors_r0) if is_error]
        if not indices:
            return None
        mean_r0 = sum(p_r0[i] for i in indices) / len(indices)
        mean_r3 = sum(p_r3[i] for i in indices) / len(indices)
        return mean_r0 - mean_r3

    def _new_error_stats(
        entries: Sequence[dict[str, Any]],
    ) -> tuple[int, int, float | None]:
        if not entries:
            return 0, 0, None
        truths, p_r3, p_r0 = _arrays(entries)
        errors_r3 = _error_flags(truths, p_r3)
        errors_r0 = _error_flags(truths, p_r0)
        new_error_indices = [
            i
            for i, (was_error, is_error) in enumerate(zip(errors_r3, errors_r0, strict=True))
            if is_error and not was_error
        ]
        high = sum(1 for i in new_error_indices if p_r0[i] >= high_confidence)
        denominator = len(new_error_indices)
        fraction = high / denominator if denominator > 0 else None
        return high, denominator, fraction

    component_mapping = {key: list(values) for key, values in sorted(component_records.items())}
    ece_bootstrap = paired_cluster_bootstrap(
        component_mapping,
        _delta_ece,
        n_resamples=n_resamples,
        seed=seed,
        confidence=confidence,
    )
    conf_bootstrap = paired_cluster_bootstrap(
        component_mapping,
        _delta_error_confidence,
        n_resamples=n_resamples,
        seed=seed,
        confidence=confidence,
    )

    def _criterion(result: BootstrapResult) -> dict[str, Any]:
        passed = (
            result.estimate is not None
            and result.ci_high is not None
            and result.ci_high <= threshold + 1e-12
        )
        return {
            "estimate": result.estimate,
            "ci95_low": result.ci_low,
            "ci95_high": result.ci_high,
            "upper_bound": result.ci_high,
            "threshold": threshold,
            "passed": bool(passed),
            "n_components": result.n_components,
            "exploratory": result.exploratory,
        }

    ece_criterion = _criterion(ece_bootstrap)
    conf_criterion = _criterion(conf_bootstrap)
    high_count, new_error_count, new_error_fraction = _new_error_stats(normalized)
    exploratory = len(component_records) < 10
    return {
        "delta_ece": ece_criterion,
        "delta_mean_error_confidence": conf_criterion,
        "new_errors_high_confidence_fraction": new_error_fraction,
        "new_errors_high_confidence_count": high_count,
        "new_errors_count": new_error_count,
        "new_errors_high_confidence_threshold": high_confidence,
        "n_records": len(normalized),
        "n_components": len(component_records),
        "exploratory": exploratory,
        "passed": bool(ece_criterion["passed"] and conf_criterion["passed"]),
    }


def normalize_cost_class(label: Any) -> str:
    if not isinstance(label, str) or not label.strip():
        raise MetricError(f"Classe de cout invalide: {label!r}")
    clean = " ".join(label.strip().lower().split())
    if clean not in _COST_ALIASES:
        raise MetricError(f"Classe de cout inconnue: {label!r}")
    return _COST_ALIASES[clean]


def cost_class_rank(label: Any) -> int:
    return COST_CLASSES.index(normalize_cost_class(label))


def _average_ranks(values: Sequence[float]) -> list[float]:
    ordered = sorted(range(len(values)), key=lambda i: values[i])
    ranks = [0.0] * len(values)
    start = 0
    while start < len(ordered):
        end = start + 1
        while end < len(ordered) and values[ordered[end]] == values[ordered[start]]:
            end += 1
        average_rank = (start + 1 + end) / 2.0
        for position in range(start, end):
            ranks[ordered[position]] = average_rank
        start = end
    return ranks


def _validate_numeric_pair(
    x: Sequence[float], y: Sequence[float]
) -> tuple[list[float], list[float]]:
    if len(x) != len(y):
        raise MetricError("x et y doivent avoir la meme longueur")
    xs: list[float] = []
    ys: list[float] = []
    for left, right in zip(x, y, strict=True):
        if isinstance(left, bool) or not isinstance(left, (int, float)):
            raise MetricError(f"Valeur numerique invalide: {left!r}")
        if isinstance(right, bool) or not isinstance(right, (int, float)):
            raise MetricError(f"Valeur numerique invalide: {right!r}")
        left_f = float(left)
        right_f = float(right)
        if not math.isfinite(left_f) or not math.isfinite(right_f):
            raise MetricError("Correlations definies sur valeurs finies uniquement")
        xs.append(left_f)
        ys.append(right_f)
    return xs, ys


def spearman_correlation(x: Sequence[float], y: Sequence[float]) -> float | None:
    """Correlation de rang de Spearman avec rangs moyens pour les ex aequo."""
    xs, ys = _validate_numeric_pair(x, y)
    if len(xs) < 2:
        return None
    rank_x = _average_ranks(xs)
    rank_y = _average_ranks(ys)
    mean_x = sum(rank_x) / len(rank_x)
    mean_y = sum(rank_y) / len(rank_y)
    covariance = sum(
        (left - mean_x) * (right - mean_y)
        for left, right in zip(rank_x, rank_y, strict=True)
    )
    var_x = sum((left - mean_x) ** 2 for left in rank_x)
    var_y = sum((right - mean_y) ** 2 for right in rank_y)
    if var_x == 0 or var_y == 0:
        return None
    value = covariance / math.sqrt(var_x * var_y)
    return max(-1.0, min(1.0, value))


def kendall_tau_b(x: Sequence[float], y: Sequence[float]) -> float | None:
    """Kendall tau-b avec correction des ex aequo."""
    xs, ys = _validate_numeric_pair(x, y)
    n = len(xs)
    if n < 2:
        return None
    concordant = discordant = ties_x = ties_y = 0
    for i in range(n):
        for j in range(i + 1, n):
            dx = (xs[i] > xs[j]) - (xs[i] < xs[j])
            dy = (ys[i] > ys[j]) - (ys[i] < ys[j])
            if dx == 0:
                ties_x += 1
            if dy == 0:
                ties_y += 1
            if dx * dy > 0:
                concordant += 1
            elif dx * dy < 0:
                discordant += 1
    total_pairs = n * (n - 1) // 2
    denominator = math.sqrt((total_pairs - ties_x) * (total_pairs - ties_y))
    if denominator == 0:
        return None
    return (concordant - discordant) / denominator


def cost_metrics(
    y_true: Sequence[Any],
    y_pred: Sequence[Any],
) -> dict[str, Any]:
    """Erreur exacte, distance ordinale, matrice de confusion et correlations."""
    truths = [normalize_cost_class(label) for label in y_true]
    if len(truths) != len(y_pred):
        raise MetricError("y_true et y_pred doivent avoir la meme longueur")
    matrix: dict[str, dict[str, int]] = {
        true_class: {pred_class: 0 for pred_class in COST_CLASSES}
        for true_class in COST_CLASSES
    }
    decided_true: list[str] = []
    decided_pred: list[str] = []
    abstained = 0
    for truth, prediction in zip(truths, y_pred, strict=True):
        if _is_abstain(prediction):
            abstained += 1
            continue
        pred_class = normalize_cost_class(prediction)
        matrix[truth][pred_class] += 1
        decided_true.append(truth)
        decided_pred.append(pred_class)
    n_decided = len(decided_true)
    exact_matches = sum(
        1 for truth, pred in zip(decided_true, decided_pred, strict=True) if truth == pred
    )
    ordinal_distance_sum = sum(
        abs(cost_class_rank(truth) - cost_class_rank(pred))
        for truth, pred in zip(decided_true, decided_pred, strict=True)
    )
    true_ranks = [float(cost_class_rank(label)) for label in decided_true]
    pred_ranks = [float(cost_class_rank(label)) for label in decided_pred]
    spread = spearman_correlation(true_ranks, pred_ranks)
    tau = kendall_tau_b(true_ranks, pred_ranks)
    n_eligible = len(truths)
    return {
        "n_eligible": n_eligible,
        "n_decided": n_decided,
        "n_abstained": abstained,
        "abstention_rate": abstained / n_eligible if n_eligible > 0 else None,
        "exact_matches": exact_matches,
        "exact_error_rate": (
            1.0 - exact_matches / n_decided if n_decided > 0 else None
        ),
        "ordinal_distance_sum": ordinal_distance_sum,
        "ordinal_distance_mean": (
            ordinal_distance_sum / n_decided if n_decided > 0 else None
        ),
        "confusion_matrix": matrix,
        "rank_correlations": {
            "spearman": spread,
            "kendall_tau_b": tau,
            "n": n_decided,
        },
    }


def cost_rank_correlations(y_true: Sequence[Any], y_pred: Sequence[Any]) -> dict[str, Any]:
    truths: list[float] = []
    predictions: list[float] = []
    if len(y_true) != len(y_pred):
        raise MetricError("y_true et y_pred doivent avoir la meme longueur")
    for truth, prediction in zip(y_true, y_pred, strict=True):
        if _is_abstain(prediction):
            continue
        truths.append(float(cost_class_rank(truth)))
        predictions.append(float(cost_class_rank(prediction)))
    return {
        "spearman": spearman_correlation(truths, predictions),
        "kendall_tau_b": kendall_tau_b(truths, predictions),
        "n": len(truths),
    }


def optimal_false_positive_rate(
    is_optimal: Sequence[bool],
    flagged: Sequence[Any],
) -> dict[str, Any]:
    """Taux de faux positifs sur code deja optimal (abstentions ventilees)."""
    if len(is_optimal) != len(flagged):
        raise MetricError("is_optimal et flagged doivent avoir la meme longueur")
    optimal_total = false_positives = correct_negatives = abstained = 0
    for optimal, flag in zip(is_optimal, flagged, strict=True):
        if not isinstance(optimal, bool):
            raise MetricError("is_optimal doit etre booleen")
        if not optimal:
            continue
        optimal_total += 1
        if _is_abstain(flag):
            abstained += 1
            continue
        if not isinstance(flag, bool):
            raise MetricError("flagged doit etre booleen ou abstention")
        if flag:
            false_positives += 1
        else:
            correct_negatives += 1
    decided = false_positives + correct_negatives
    return {
        "optimal_total": optimal_total,
        "false_positives": false_positives,
        "correct_negatives": correct_negatives,
        "abstained": abstained,
        "false_positive_rate": (
            false_positives / optimal_total if optimal_total > 0 else None
        ),
        "decided_false_positive_rate": (
            false_positives / decided if decided > 0 else None
        ),
        "abstention_rate": abstained / optimal_total if optimal_total > 0 else None,
    }


def false_positive_rate_optimal(
    is_optimal: Sequence[bool],
    flagged: Sequence[Any],
) -> float | None:
    return optimal_false_positive_rate(is_optimal, flagged)["false_positive_rate"]
