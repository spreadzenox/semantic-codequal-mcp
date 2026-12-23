"""Calibration Code-BLOSUM MLE sur CPU (0 $ GPU).

Le module n'utilise que le split ``train`` pour les comptages (A/B/C positifs
contre D/E difficiles), ignore strictement F, les auto-correspondances et les
tokens hors alphabet, puis selectionne lambda sur ``validation`` avant de
verifier l'esperance negative sur fond D/E.
"""

from __future__ import annotations

import hashlib
import json
import math
import os
import tempfile
from collections import defaultdict
from collections.abc import Iterable, Mapping, Sequence
from pathlib import Path
from typing import Any

BLAST_VERSION = 1
ALPHABET_VERSION = 1
GAP_OPEN = 5
GAP_EXTEND = 1
X_DROP = 12
LAMBDAS: tuple[int, ...] = (1, 10, 100)
SCORE_MIN = -12
SCORE_MAX = 12
DEFAULT_SEED = 42

# Alphabet versionne aligne sur les opcodes emis par sci-frontend-py et
# manipules par sci-blast (BLAST_VERSION=1).
SCIBLAST_ALPHABET: tuple[str, ...] = tuple(
    sorted(
        {
            "phi",
            "py.aiter",
            "py.argument.keyword",
            "py.async_function.define",
            "py.async_iter.available",
            "py.async_iter.next",
            "py.await",
            "py.binary_operator",
            "py.binding_intact",
            "py.bind_local",
            "py.boolean_operator",
            "py.branch",
            "py.break",
            "py.call",
            "py.call_opaque",
            "py.class.define",
            "py.comparison_operator",
            "py.comprehension",
            "py.comprehension.insert",
            "py.continue",
            "py.decorator.opaque",
            "py.default.keyword_only",
            "py.default.positional",
            "py.default.positional_only",
            "py.delattr",
            "py.delete_name",
            "py.delitem",
            "py.exception.clear_binding",
            "py.exception.current",
            "py.exception.match",
            "py.expression.opaque",
            "py.falsy",
            "py.function.define",
            "py.generator.body",
            "py.generator_expression",
            "py.getattr_opaque",
            "py.global",
            "py.import",
            "py.import_opaque",
            "py.inplace.+",
            "py.inplace.-",
            "py.inplace.*",
            "py.interpolation",
            "py.iter",
            "py.iter.next",
            "py.literal",
            "py.literal.dict",
            "py.literal.list",
            "py.literal.set",
            "py.literal.string",
            "py.literal.tuple",
            "py.load_builtin",
            "py.load_cell",
            "py.load_global",
            "py.load_local",
            "py.load_unbound_cell",
            "py.name",
            "py.none",
            "py.nonlocal",
            "py.not_operator",
            "py.operator.!=",
            "py.operator.*",
            "py.operator.+",
            "py.operator.-",
            "py.operator./",
            "py.operator.<",
            "py.operator.<=",
            "py.operator.==",
            "py.operator.>",
            "py.operator.>=",
            "py.operator.and",
            "py.operator.in",
            "py.operator.is",
            "py.operator.or",
            "py.operator.//",
            "py.operator.%",
            "py.operator.**",
            "py.param.keyword_only",
            "py.param.kwargs",
            "py.param.positional",
            "py.param.positional_only",
            "py.param.varargs",
            "py.pass",
            "py.raise",
            "py.return",
            "py.setattr",
            "py.setitem",
            "py.slice",
            "py.store_cell",
            "py.store_class",
            "py.store_global",
            "py.store_local",
            "py.subscript",
            "py.syntax.unknown",
            "py.truth",
            "py.unary_operator",
            "py.unbound",
            "py.unpack",
            "py.with.aenter",
            "py.with.aexit",
            "py.with.enter",
            "py.with.exit",
            "py.yield",
            "py.yield_from",
        }
    )
)
GAP_TOKENS: frozenset[str] = frozenset({"-", "_", "<gap>", "gap", ""})
POSITIVE_LABELS: frozenset[str] = frozenset({"A", "B", "C"})
NEGATIVE_LABELS: frozenset[str] = frozenset({"D", "E"})
FORBIDDEN_LABEL = "F"
TRAIN_SPLIT = "train"
VALIDATION_SPLITS: frozenset[str] = frozenset({"validation", "val", "valid"})


class BlosumFitError(ValueError):
    """Erreur de contrat lors de la calibration Code-BLOSUM."""


class NegativeExpectationError(BlosumFitError):
    """L'esperance sur fond D/E n'est pas strictement negative."""


def _empty_matrix(size: int) -> list[list[float]]:
    return [[0.0] * size for _ in range(size)]


def _normalize_split(record: Mapping[str, Any]) -> str:
    split = record.get("split", "")
    if not isinstance(split, str):
        return ""
    return split.strip().lower()


def _label(record: Mapping[str, Any]) -> str:
    raw = record.get("label", "")
    if not isinstance(raw, str):
        return ""
    return raw.strip().upper()


def _is_self_match(record: Mapping[str, Any]) -> bool:
    if record.get("self_match") or record.get("same_function"):
        return True
    left_id = record.get("left_id", record.get("id_left"))
    right_id = record.get("right_id", record.get("id_right"))
    return bool(
        left_id is not None and right_id is not None and str(left_id) == str(right_id)
    )


def _iter_columns(record: Mapping[str, Any]) -> list[tuple[Any, Any]]:
    for key in ("columns", "aligned_tokens", "token_pairs", "substitutions"):
        raw = record.get(key)
        if raw is None:
            continue
        if not isinstance(raw, Iterable) or isinstance(raw, (str, bytes)):
            raise BlosumFitError(f"record: {key} doit etre une sequence de colonnes")
        columns: list[tuple[Any, Any]] = []
        for item in raw:
            if isinstance(item, Mapping):
                left = item.get("left", item.get("a", item.get("token_a")))
                right = item.get("right", item.get("b", item.get("token_b")))
            elif isinstance(item, (list, tuple)) and len(item) == 2:
                left, right = item
            else:
                raise BlosumFitError("colonne alignee invalide (paire attendue)")
            columns.append((left, right))
        return columns
    left_tokens = record.get("tokens_left")
    right_tokens = record.get("tokens_right")
    if left_tokens is not None and right_tokens is not None:
        if len(left_tokens) != len(right_tokens):
            raise BlosumFitError("tokens_left et tokens_right de longueurs differentes")
        return list(zip(left_tokens, right_tokens, strict=True))
    return []


def _filter_columns(
    columns: Sequence[tuple[Any, Any]], index: Mapping[str, int]
) -> tuple[list[tuple[int, int]], int]:
    filtered: list[tuple[int, int]] = []
    out_of_vocab = 0
    for left, right in columns:
        if left is None or right is None:
            continue
        left_token = str(left)
        right_token = str(right)
        if left_token in GAP_TOKENS or right_token in GAP_TOKENS:
            continue
        if left_token not in index or right_token not in index:
            out_of_vocab += 1
            continue
        filtered.append((index[left_token], index[right_token]))
    return filtered, out_of_vocab


def collect_counts(
    records: Iterable[Mapping[str, Any]],
    *,
    alphabet: Sequence[str] = SCIBLAST_ALPHABET,
) -> dict[str, Any]:
    """Compte C_+/C_- sur ``train`` uniquement, familles et colonnes ponderees."""
    alphabet_list = list(alphabet)
    if len(set(alphabet_list)) != len(alphabet_list) or not alphabet_list:
        raise BlosumFitError("alphabet invalide (unique et non vide requis)")
    index = {token: position for position, token in enumerate(alphabet_list)}
    size = len(alphabet_list)
    stats = {
        "skipped_non_train": 0,
        "skipped_F": 0,
        "skipped_other_label": 0,
        "skipped_self": 0,
        "skipped_empty": 0,
        "out_of_vocab_columns": 0,
        "pairs_included": 0,
        "columns_weighted": 0.0,
    }
    eligible: list[tuple[Mapping[str, Any], str, list[tuple[int, int]]]] = []
    for record in records:
        split = _normalize_split(record)
        if split != TRAIN_SPLIT:
            stats["skipped_non_train"] += 1
            continue
        label = _label(record)
        if label == FORBIDDEN_LABEL:
            stats["skipped_F"] += 1
            continue
        if label not in POSITIVE_LABELS | NEGATIVE_LABELS:
            stats["skipped_other_label"] += 1
            continue
        if _is_self_match(record):
            stats["skipped_self"] += 1
            continue
        columns = _iter_columns(record)
        filtered, out_of_vocab = _filter_columns(columns, index)
        stats["out_of_vocab_columns"] += out_of_vocab
        if not filtered:
            stats["skipped_empty"] += 1
            continue
        eligible.append((record, label, filtered))

    family_counts: dict[Any, int] = defaultdict(int)
    family_ids: list[Any] = []
    for record_index, (record, _label_value, _columns) in enumerate(eligible):
        family = record.get("family", record.get("family_id", record.get("component")))
        if family is None:
            family = record.get("repo")
        if family is None:
            family = ("__pair__", record_index)
        family_ids.append(family)
        family_counts[family] += 1

    positive = _empty_matrix(size)
    negative = _empty_matrix(size)
    for (_record, label_value, columns), family in zip(
        eligible, family_ids, strict=True
    ):
        pair_weight = 1.0 / family_counts[family]
        column_weight = pair_weight / len(columns)
        target = positive if label_value in POSITIVE_LABELS else negative
        for left_index, right_index in columns:
            half = column_weight / 2.0
            target[left_index][right_index] += half
            target[right_index][left_index] += half
        stats["pairs_included"] += 1
        stats["columns_weighted"] += pair_weight
    return {
        "alphabet": alphabet_list,
        "positive": positive,
        "negative": negative,
        "stats": stats,
    }


def compute_marginal_pi(
    positive: Sequence[Sequence[float]],
    negative: Sequence[Sequence[float]],
) -> list[float]:
    """Frequence marginale commune lissee add-one (sum pi_i = 1)."""
    size = len(positive)
    marginals = [0.0] * size
    for row in range(size):
        marginals[row] = sum(positive[row]) + sum(negative[row])
    total = sum(marginals)
    return [(value + 1.0) / (total + size) for value in marginals]


def _round_half_away(value: float) -> int:
    if value >= 0.0:
        return int(math.floor(value + 0.5))
    return -int(math.floor(-value + 0.5))


def build_score_matrix(
    positive: Sequence[Sequence[float]],
    negative: Sequence[Sequence[float]],
    pi: Sequence[float],
    lambda_: float,
) -> list[list[int]]:
    """Score entier ``clip(round(2 log2(P_+/P_-)), -12, 12)``."""
    if lambda_ <= 0.0 or not math.isfinite(lambda_):
        raise BlosumFitError("lambda doit etre fini > 0")
    size = len(positive)
    n_pos = sum(sum(row) for row in positive)
    n_neg = sum(sum(row) for row in negative)
    denom_pos = n_pos + lambda_
    denom_neg = n_neg + lambda_
    matrix: list[list[int]] = []
    for row in range(size):
        line: list[int] = []
        for col in range(size):
            smoothing = lambda_ * pi[row] * pi[col]
            p_pos = (positive[row][col] + smoothing) / denom_pos
            p_neg = (negative[row][col] + smoothing) / denom_neg
            raw = 2.0 * math.log2(p_pos / p_neg)
            score = _round_half_away(raw)
            line.append(max(SCORE_MIN, min(SCORE_MAX, score)))
        matrix.append(line)
    return matrix


def shift_matrix(matrix: Sequence[Sequence[int]], offset: int) -> list[list[int]]:
    return [
        [max(SCORE_MIN, min(SCORE_MAX, int(value) + offset)) for value in row]
        for row in matrix
    ]


def _pair_score(
    matrix: Sequence[Sequence[int]],
    columns: Sequence[tuple[int, int]],
) -> float:
    if not columns:
        return 0.0
    return sum(matrix[left][right] for left, right in columns) / len(columns)


def evaluate_matrix(
    matrix: Sequence[Sequence[int]],
    records: Iterable[Mapping[str, Any]],
    *,
    alphabet: Sequence[str] = SCIBLAST_ALPHABET,
    split: str = "validation",
) -> dict[str, Any]:
    """Evalue une matrice sur un split (jamais train) sans auto-correspondance."""
    alphabet_list = list(alphabet)
    index = {token: position for position, token in enumerate(alphabet_list)}
    accepted_splits = VALIDATION_SPLITS if split == "validation" else {split.lower()}
    positive_scores: list[float] = []
    negative_scores: list[float] = []
    skipped_F = 0
    skipped_self = 0
    skipped_empty = 0
    for record in records:
        if _normalize_split(record) not in accepted_splits:
            continue
        label = _label(record)
        if label == FORBIDDEN_LABEL:
            skipped_F += 1
            continue
        if label not in POSITIVE_LABELS | NEGATIVE_LABELS:
            continue
        if _is_self_match(record):
            skipped_self += 1
            continue
        columns, _ = _filter_columns(_iter_columns(record), index)
        if not columns:
            skipped_empty += 1
            continue
        score = _pair_score(matrix, columns)
        if label in POSITIVE_LABELS:
            positive_scores.append(score)
        else:
            negative_scores.append(score)
    pos_mean = (
        sum(positive_scores) / len(positive_scores) if positive_scores else None
    )
    neg_mean = (
        sum(negative_scores) / len(negative_scores) if negative_scores else None
    )
    separation = (
        pos_mean - neg_mean
        if pos_mean is not None and neg_mean is not None
        else None
    )
    return {
        "split": split,
        "n_positive": len(positive_scores),
        "n_negative": len(negative_scores),
        "positive_mean": pos_mean,
        "negative_mean": neg_mean,
        "separation": separation,
        "negative_expectation_ok": neg_mean is not None and neg_mean < 0.0,
        "skipped_F": skipped_F,
        "skipped_self": skipped_self,
        "skipped_empty": skipped_empty,
    }


def select_lambda(
    counts: Mapping[str, Any],
    validation_records: Iterable[Mapping[str, Any]],
    *,
    lambdas: Sequence[int] = LAMBDAS,
    alphabet: Sequence[str] | None = None,
) -> dict[str, Any]:
    """Selectionne lambda dans {1, 10, 100} maximisant la separation validation."""
    alphabet_list = list(alphabet if alphabet is not None else counts["alphabet"])
    records = list(validation_records)
    positive = counts["positive"]
    negative = counts["negative"]
    pi = compute_marginal_pi(positive, negative)
    candidates: dict[int, dict[str, Any]] = {}
    best_lambda: int | None = None
    best_separation = -math.inf
    for lambda_ in lambdas:
        matrix = build_score_matrix(positive, negative, pi, float(lambda_))
        metrics = evaluate_matrix(
            matrix, records, alphabet=alphabet_list, split="validation"
        )
        candidates[int(lambda_)] = {"matrix": matrix, "metrics": metrics}
        separation = metrics["separation"]
        if separation is None:
            continue
        if separation > best_separation + 1e-12 or (
            abs(separation - best_separation) <= 1e-12
            and (best_lambda is None or int(lambda_) < best_lambda)
        ):
            best_separation = separation
            best_lambda = int(lambda_)
    if best_lambda is None:
        # Sans validation exploitable on garde un lambda deterministe.
        best_lambda = int(lambdas[len(lambdas) // 2])
    return {
        "lambda": best_lambda,
        "matrices": candidates,
        "pi": pi,
        "best_separation": best_separation if math.isfinite(best_separation) else None,
    }


def fit_code_blosum(
    records: Iterable[Mapping[str, Any]],
    *,
    alphabet: Sequence[str] = SCIBLAST_ALPHABET,
    lambdas: Sequence[int] = LAMBDAS,
    seed: int = DEFAULT_SEED,
    gap_open: int = GAP_OPEN,
    gap_extend: int = GAP_EXTEND,
    x_drop: int = X_DROP,
) -> dict[str, Any]:
    """Calibre Code-BLOSUM complet, hors ligne et sans fuite de split."""
    all_records = list(records)
    counts = collect_counts(all_records, alphabet=alphabet)
    selection = select_lambda(counts, all_records, lambdas=lambdas, alphabet=alphabet)
    best_lambda = selection["lambda"]
    base_matrix = selection["matrices"][best_lambda]["matrix"]
    metrics = dict(selection["matrices"][best_lambda]["metrics"])
    offset = 0
    matrix = base_matrix
    # Ajustement global en validation si l'esperance D/E n'est pas negative.
    while (
        metrics["n_negative"] > 0
        and metrics["negative_mean"] is not None
        and metrics["negative_mean"] >= 0.0
        and offset > -24
    ):
        offset -= 1
        matrix = shift_matrix(base_matrix, offset)
        metrics = evaluate_matrix(
            matrix, all_records, alphabet=alphabet, split="validation"
        )
    metrics["offset"] = offset
    metrics["negative_expectation_ok"] = (
        metrics["negative_mean"] is not None and metrics["negative_mean"] < 0.0
    )
    result: dict[str, Any] = {
        "schema": "sci-code-blosum/1",
        "version": ALPHABET_VERSION,
        "blast_version": BLAST_VERSION,
        "alphabet": list(alphabet),
        "alphabet_size": len(alphabet),
        "matrix": matrix,
        "base_matrix": base_matrix,
        "gap_open": int(gap_open),
        "gap_extend": int(gap_extend),
        "x_drop": int(x_drop),
        "lambda": int(best_lambda),
        "best_lambda": int(best_lambda),
        "lambdas_tested": [int(value) for value in lambdas],
        "lambda_selection": {
            "candidates": {
                str(key): value["metrics"]
                for key, value in selection["matrices"].items()
            }
        },
        "offset": offset,
        "seed": int(seed),
        "negative_expectation_ok": bool(metrics["negative_expectation_ok"]),
        "validation_metrics": metrics,
        "train_stats": counts["stats"],
    }
    digest_source = {
        "alphabet": result["alphabet"],
        "matrix": result["matrix"],
        "gap_open": result["gap_open"],
        "gap_extend": result["gap_extend"],
        "x_drop": result["x_drop"],
        "lambda": result["lambda"],
        "offset": result["offset"],
        "seed": result["seed"],
        "blast_version": result["blast_version"],
    }
    canonical = json.dumps(
        digest_source, sort_keys=True, separators=(",", ":"), allow_nan=False
    )
    result["digest"] = hashlib.sha256(canonical.encode("utf-8")).hexdigest()
    return result


def write_code_blosum(result: Mapping[str, Any], path: str | Path) -> Path:
    """Ecrit ``code_blosum.json`` atomiquement apres verification D/E."""
    metrics = result.get("validation_metrics", {})
    if not isinstance(metrics, Mapping) or not metrics.get("negative_expectation_ok"):
        raise NegativeExpectationError(
            "Esperance negative sur fond D/E non verifiee: export refuse"
        )
    target = Path(path)
    target.parent.mkdir(parents=True, exist_ok=True)
    payload = (
        json.dumps(result, indent=2, sort_keys=True, ensure_ascii=False, allow_nan=False)
        + "\n"
    )
    handle, temp_name = tempfile.mkstemp(
        prefix=".code-blosum-", suffix=".tmp", dir=target.parent
    )
    try:
        with os.fdopen(handle, "w", encoding="utf-8", newline="\n") as stream:
            stream.write(payload)
        os.replace(temp_name, target)
    except Exception:
        Path(temp_name).unlink(missing_ok=True)
        raise
    return target


def score_for_token_pair(
    result: Mapping[str, Any], left_token: str, right_token: str
) -> int | None:
    """Score entier d'une paire de tokens, ou None hors alphabet versionne."""
    alphabet = result["alphabet"]
    index = {token: position for position, token in enumerate(alphabet)}
    if left_token not in index or right_token not in index:
        return None
    return int(result["matrix"][index[left_token]][index[right_token]])


fit_blosum = fit_code_blosum
write_blosum = write_code_blosum
