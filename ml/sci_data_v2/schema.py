"""Schemas fermes SOTA v2, splits 6-voies et comptabilite logique/disque.

Ce module est la source de verite unique pour :

* ``dup_v2/1`` et ``dup_v2/natural/1`` (``Span``, ``Side``, ``View``, ``Row``) ;
* ``perf_v2/1`` (``Measure``, ``Alternative``, ``Sample``) ;
* les six partitions strictement disjointes ``train``, ``tune``,
  ``calib_temp``, ``calib_conformal``, ``audit``, ``test`` ;
* les invariants bloquants (F => trois nulls, jamais F negatif, B non
  applicable exclu, vues R3..R0 ordonnees et monotones) ;
* les constantes de comptabilite ``logical_dedup_bytes`` / ``disk_bytes``.

Toutes les fonctions de validation retournent une liste d'erreurs (vide si le
document est conforme). Les schemas sont fermes : toute cle inconnue est une
erreur.
"""

from __future__ import annotations

import hashlib
import json
import math
import re
from collections.abc import Mapping, Sequence
from typing import Any

DATASET_DUP = "dup_v2"
DATASET_PERF = "perf_v2"
DATASETS: tuple[str, ...] = (DATASET_DUP, DATASET_PERF)
SCHEMA_DUP_V2 = "dup_v2/1"
SCHEMA_DUP_NATURAL_V2 = "dup_v2/natural/1"
SCHEMA_PERF_V2 = "perf_v2/1"
DUP_SCHEMAS: tuple[str, ...] = (SCHEMA_DUP_V2, SCHEMA_DUP_NATURAL_V2)
PERF_SCHEMAS: tuple[str, ...] = (SCHEMA_PERF_V2,)

# Six partitions strictement disjointes par composante connexe et famille.
SPLITS: tuple[str, ...] = (
    "train",
    "tune",
    "calib_temp",
    "calib_conformal",
    "audit",
    "test",
)
SPLITS_SIX_WAY = SPLITS
SPLIT_RATIOS: dict[str, float] = {
    "train": 0.50,
    "tune": 0.08,
    "calib_temp": 0.08,
    "calib_conformal": 0.10,
    "audit": 0.12,
    "test": 0.12,
}
# Compatibilite avec les tests/outils historiques : les sous-partitions de
# validation sont desormais de premier niveau.
VALIDATION_SUBSPLITS: tuple[str, ...] = (
    "tune",
    "calib_temp",
    "calib_conformal",
    "audit",
)
LOGICAL_TARGET_BYTES_PER_DATASET = 10_000_000_000  # 10 Go decimaux
MAX_TOTAL_DISK_GB = 26.0
MAX_DISK_BYTES_TOTAL = int(MAX_TOTAL_DISK_GB * 1_000_000_000)
MAX_PARQUET_SHARD_BYTES = 128 * 1024 * 1024
AUDIT_OPTIMAL_REQUIRED = 250
OPTIMAL_CANDIDATE_REPOS_TARGET = 360

PERF_ANTIPATTERNS: tuple[str, ...] = (
    "nested_loop_o_n2",
    "membership_in_list",
    "string_concat_loop",
    "bytes_concat_loop",
    "repeated_slice_copy",
    "regex_compile_in_loop",
    "naive_fibonacci_no_memo",
    "materialization_sum_generator",
    "materialization_any_all_generator",
    "sorted_in_loop",
    "n_plus_one_lookup",
)
ALREADY_OPTIMAL_FAMILIES: tuple[str, ...] = (
    "optimal_constant_arith",
    "optimal_linear_scan",
    "optimal_set_membership",
    "optimal_join_build",
    "optimal_dict_lookup",
    "optimal_prefix_sum",
    "optimal_bisect_search",
    "optimal_heap_topk",
    "optimal_counter_frequency",
    "optimal_two_pointer",
    "optimal_comprehension_sum",
    "optimal_string_format_map",
)
DUP_VARIANT_FAMILIES: tuple[str, ...] = (
    "type2_expression_rewrite",
    "loop_comprehension",
    "inline_helper",
    "algebraic_boolean",
    "fragment_host_binding",
    "resolution_chain",
    "hard_negative_off_by_one",
    "hard_negative_operator",
    "hard_negative_side_effect",
    "hard_negative_short_circuit",
    "boilerplate_oo_negative",
    "one_line_negative",
)

RESOLUTION_LABELS: dict[int, str] = {3: "R3", 2: "R2", 1: "R1", 0: "R0"}
VIEW_ORDER: tuple[int, ...] = (3, 2, 1, 0)

_ALLOWED_SPDX: tuple[str, ...] = (
    "MIT",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "PSF-2.0",
    "0BSD",
    "Unlicense",
)
ALLOWED_SPDX = _ALLOWED_SPDX
PERMISSIVE_SPDX = frozenset(ALLOWED_SPDX)

_SHA_RE = re.compile(r"^[0-9a-f]{64}$")
_HEX_ANY_RE = re.compile(r"^[0-9a-f]+$")
_LABELS = frozenset({"A", "B", "C", "D", "E", "F"})
_TASKS = frozenset({"function", "fragment", "retrieval"})
_RELATIONS = frozenset({"inter_file", "inter_fn", "intra_fn"})

SPAN_KEYS = ("start_byte", "end_byte")
SIDE_KEYS = (
    "repo",
    "revision",
    "path",
    "spdx",
    "blob",
    "ir",
    "fn_id",
    "function",
    "region",
    "segments",
    "ordinals",
    "scope",
)
VIEW_KEYS = (
    "r",
    "removed",
    "left_facts",
    "right_facts",
    "features",
    "valid",
    "modalities",
    "proof_ids",
    "critical_missing",
    "quality_counts",
    "denominators",
)
DUP_ROW_KEYS = (
    "schema",
    "id",
    "component",
    "family",
    "chain",
    "split",
    "task",
    "query_id",
    "left",
    "right",
    "relation",
    "clone_type",
    "label",
    "applicable",
    "duplicate",
    "factorable",
    "relevant",
    "boilerplate",
    "hard_negative",
    "oracle",
    "gold_pairs",
    "bindings",
    "reason_codes",
    "negative_source",
    "sampling_probability",
    "views",
)
MEASURE_KEYS = (
    "cpu_ns",
    "wall_ns",
    "peak_extra_bytes",
    "allocated_bytes",
    "ops",
    "censored",
    "protocol",
)
ALTERNATIVE_KEYS = (
    "id",
    "source",
    "proof",
    "preconditions",
    "applicable",
    "measure",
    "changed_sites",
)
SAMPLE_KEYS = (
    "schema",
    "id",
    "component",
    "repo",
    "revision",
    "path",
    "spdx",
    "blob",
    "fn_id",
    "region",
    "ir",
    "split",
    "scenario",
    "environment",
    "n",
    "m",
    "k",
    "graph",
    "site_rows",
    "context",
    "static_report",
    "baseline",
    "alternatives",
    "reference",
    "opaque",
    "classes",
    "targets",
    "optimal",
    "actionable",
    "uncertain",
    "hotspot_ids",
    "oracle",
    "views",
)


# --- Utilitaires deterministes ---------------------------------------------


def sha256_text(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_json(value: Any) -> str:
    return sha256_text(canonical_json(value))


def canonical_json(value: Any) -> str:
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def stable_example_id(prefix: str, payload: Mapping[str, Any]) -> str:
    digest = sha256_text(canonical_json(payload))
    return f"{prefix}:{digest[:20]}"


def example_content_hash(example: Mapping[str, Any]) -> str:
    """Empreinte de contenu anti-bourrage (row SOTA ou exemple historique)."""
    if isinstance(example.get("schema"), str) and str(example["schema"]).startswith("dup_v2/"):
        row = example
        left = row.get("left") if isinstance(row.get("left"), Mapping) else {}
        right = row.get("right") if isinstance(row.get("right"), Mapping) else {}
        payload = {
            "schema": row.get("schema"),
            "left": left.get("blob"),
            "right": right.get("blob"),
            "label": row.get("label"),
            "relation": row.get("relation"),
            "clone_type": row.get("clone_type"),
            "duplicate": row.get("duplicate"),
            "factorable": row.get("factorable"),
            "relevant": row.get("relevant"),
        }
        return sha256_text(canonical_json(payload))
    if example.get("schema") == SCHEMA_PERF_V2:
        payload = {
            "schema": SCHEMA_PERF_V2,
            "blob": example.get("blob"),
            "baseline": example.get("baseline"),
            "reference": example.get("reference"),
            "optimal": example.get("optimal"),
            "actionable": example.get("actionable"),
            "uncertain": example.get("uncertain"),
            "scenario": example.get("scenario"),
            "environment": example.get("environment"),
        }
        return sha256_text(canonical_json(payload))
    dataset = example.get("dataset", "")
    if dataset == DATASET_PERF or example.get("axis") == "perf":
        payload = {
            "dataset": dataset,
            "left": example.get("reference_source", example.get("left_source", "")),
            "right": example.get("candidate_source", example.get("right_source", "")),
            "label": example.get("label"),
            "polarity": example.get("polarity"),
            "target": example.get("target", ""),
            "already_optimal": bool(example.get("already_optimal", False)),
            "opaque_dominant": bool(example.get("opaque_dominant", False)),
        }
    else:
        payload = {
            "dataset": dataset,
            "left": example.get("left_source", ""),
            "right": example.get("right_source", ""),
            "left_name": example.get("left_name"),
            "right_name": example.get("right_name"),
            "label": example.get("label"),
            "polarity": example.get("polarity"),
        }
    return sha256_text(canonical_json(payload))


def is_negative_example(example: Mapping[str, Any]) -> bool:
    if isinstance(example.get("schema"), str) and str(example["schema"]).startswith("dup_v2/"):
        label = str(example.get("label", ""))
        if label in {"D", "E"}:
            return True
        return bool(example.get("hard_negative", False)) or (
            example.get("negative_source") is not None
        )
    if example.get("schema") == SCHEMA_PERF_V2:
        return str(example.get("label", "")) in {"D", "E"} or bool(
            example.get("_legacy_negative", False)
        )
    polarity = str(example.get("polarity", "")).lower()
    if polarity in {"negative", "hard_negative", "boilerplate_negative"}:
        return True
    return bool(example.get("is_negative", False))


def _is_int(value: Any) -> bool:
    return isinstance(value, int) and not isinstance(value, bool)


def _err(errors: list[str], path: str, message: str) -> None:
    errors.append(f"{path}: {message}")


def _check_closed_mapping(
    value: Any, expected_keys: Sequence[str], path: str, errors: list[str]
) -> bool:
    if not isinstance(value, Mapping):
        _err(errors, path, "objet attendu")
        return False
    actual = set(value.keys())
    expected = set(expected_keys)
    missing = sorted(expected - actual)
    extra = sorted(actual - expected)
    if missing:
        _err(errors, path, f"cles manquantes: {missing}")
    if extra:
        _err(errors, path, f"cles inconnues (schema ferme): {extra}")
    return not missing and not extra


def _check_sha(value: Any, path: str, errors: list[str], *, nullable: bool = False) -> None:
    if value is None and nullable:
        return
    if not isinstance(value, str) or not _SHA_RE.fullmatch(value):
        _err(errors, path, "sha256 hex minuscule 64 attendu")


def _check_str(
    value: Any,
    path: str,
    errors: list[str],
    *,
    nullable: bool = False,
    allow_empty: bool = True,
) -> None:
    if value is None and nullable:
        return
    if not isinstance(value, str):
        _err(errors, path, "str attendu")
        return
    if not allow_empty and not value:
        _err(errors, path, "str non vide attendu")
    try:
        value.encode("utf-8")
    except UnicodeEncodeError:
        _err(errors, path, "str UTF-8 invalide")


def _check_bool(value: Any, path: str, errors: list[str], *, nullable: bool = False) -> None:
    if value is None and nullable:
        return
    if not isinstance(value, bool):
        _err(errors, path, "bool attendu")


def _check_u64(value: Any, path: str, errors: list[str], *, nullable: bool = False) -> None:
    if value is None and nullable:
        return
    if not _is_int(value) or value < 0:
        _err(errors, path, "u64 attendu")


def _check_spdx(value: Any, path: str, errors: list[str]) -> None:
    if not isinstance(value, str) or value not in PERMISSIVE_SPDX:
        _err(errors, path, f"SPDX permissif dans {sorted(PERMISSIVE_SPDX)} attendu")


def _check_str_list(value: Any, path: str, errors: list[str]) -> None:
    if not isinstance(value, list):
        _err(errors, path, "liste de str attendue")
        return
    for index, item in enumerate(value):
        _check_str(item, f"{path}[{index}]", errors)


def validate_span(span: Any, path: str, errors: list[str]) -> bool:
    if not _check_closed_mapping(span, SPAN_KEYS, path, errors):
        return False
    start = span.get("start_byte")
    end = span.get("end_byte")
    _check_u64(start, f"{path}.start_byte", errors)
    _check_u64(end, f"{path}.end_byte", errors)
    if _is_int(start) and _is_int(end) and end < start:
        _err(errors, path, "end_byte < start_byte")
    return True


def validate_side(side: Any, path: str, errors: list[str]) -> bool:
    if not _check_closed_mapping(side, SIDE_KEYS, path, errors):
        return False
    for key in ("repo", "revision", "path", "fn_id", "scope"):
        _check_str(side.get(key), f"{path}.{key}", errors, allow_empty=False)
    _check_spdx(side.get("spdx"), f"{path}.spdx", errors)
    _check_sha(side.get("blob"), f"{path}.blob", errors)
    _check_sha(side.get("ir"), f"{path}.ir", errors)
    validate_span(side.get("function"), f"{path}.function", errors)
    validate_span(side.get("region"), f"{path}.region", errors)
    segments = side.get("segments")
    if not isinstance(segments, list) or not segments:
        _err(errors, f"{path}.segments", "liste non vide de Span attendue")
    else:
        for index, segment in enumerate(segments):
            validate_span(segment, f"{path}.segments[{index}]", errors)
    ordinals = side.get("ordinals")
    if (
        not isinstance(ordinals, list)
        or len(ordinals) != 2
        or any(not _is_int(item) or item < 0 or item > 0xFFFFFFFF for item in ordinals)
    ):
        _err(errors, f"{path}.ordinals", "[u32,u32] attendu")
    return True


def default_quality_counts() -> list[Any]:
    """Structure [2,3,4] deterministe de compteurs de qualite."""
    return [[[0 for _ in range(4)] for _ in range(3)] for _ in range(2)]


def default_denominators() -> list[list[int]]:
    """Structure [2,3] de denominateurs figes sur la tranche R3."""
    return [[0, 0, 0], [0, 0, 0]]


def _check_shape(value: Any, dims: Sequence[int], path: str, errors: list[str]) -> None:
    if not dims:
        if not _is_int(value) or value < 0:
            _err(errors, path, "entier non negatif attendu")
        return
    if not isinstance(value, list) or len(value) != dims[0]:
        _err(errors, path, f"liste de longueur {dims[0]} attendue")
        return
    for index, item in enumerate(value):
        _check_shape(item, dims[1:], f"{path}[{index}]", errors)


def validate_view(view: Any, path: str, errors: list[str]) -> bool:
    if not _check_closed_mapping(view, VIEW_KEYS, path, errors):
        return False
    r = view.get("r")
    if not _is_int(r) or r not in VIEW_ORDER:
        _err(errors, f"{path}.r", "r dans {3,2,1,0} attendu")
    _check_str_list(view.get("removed"), f"{path}.removed", errors)
    for key in ("left_facts", "right_facts", "features", "valid", "modalities"):
        _check_sha(view.get(key), f"{path}.{key}", errors)
    _check_str_list(view.get("proof_ids"), f"{path}.proof_ids", errors)
    _check_bool(view.get("critical_missing"), f"{path}.critical_missing", errors)
    _check_shape(view.get("quality_counts"), (2, 3, 4), f"{path}.quality_counts", errors)
    _check_shape(view.get("denominators"), (2, 3), f"{path}.denominators", errors)
    return True


def validate_views(views: Any, path: str, errors: list[str], *, schema: str) -> None:
    if not isinstance(views, list):
        _err(errors, path, "liste de View attendue")
        return
    if schema == SCHEMA_DUP_V2:
        if len(views) != 4:
            _err(errors, path, "exactement 4 vues R3,R2,R1,R0 attendues")
            return
        expected = list(VIEW_ORDER)
    else:
        if not (1 <= len(views) <= 4):
            _err(errors, path, "1 a 4 vues naturelles attendues")
            return
        expected = None
    rs: list[int] = []
    for index, view in enumerate(views):
        validate_view(view, f"{path}[{index}]", errors)
        if isinstance(view, Mapping):
            rs.append(view.get("r"))
    if expected is not None and rs != expected:
        _err(errors, path, f"ordre des vues {rs} != {expected} (R3,R2,R1,R0)")
    if (
        schema == SCHEMA_DUP_NATURAL_V2
        and rs
        and (len(set(rs)) != len(rs) or rs != sorted(rs, reverse=True))
    ):
        _err(errors, path, "vues naturelles non ordonnees/dupliquees")
    # Emboitement monotone R3 -> R0 : removed croit, pas de vue plus riche apres
    # une vue critique manquante.
    previous_removed: set[str] | None = None
    critical_seen = False
    for index, view in enumerate(views):
        if not isinstance(view, Mapping):
            continue
        removed = view.get("removed")
        if isinstance(removed, list) and all(isinstance(item, str) for item in removed):
            current = set(removed)
            if previous_removed is not None and not previous_removed <= current:
                _err(errors, f"{path}[{index}].removed", "vue non monotone (retrait non cumulatif)")
            previous_removed = current
        if index == 0 and view.get("r") == 3 and view.get("critical_missing") is True:
            _err(errors, f"{path}[0].critical_missing", "R3 ne peut etre critique manquante")
        if critical_seen and view.get("critical_missing") is False:
            _err(errors, f"{path}[{index}].critical_missing", "emboitement critique non monotone")
        if view.get("critical_missing") is True:
            critical_seen = True
    if schema == SCHEMA_DUP_V2 and views:
        last = views[-1]
        if isinstance(last, Mapping) and last.get("r") == 0:
            _err_check = last.get("critical_missing")
            if _err_check is not True:
                _err(errors, f"{path}[3].critical_missing", "R0 doit marquer critical_missing=true")


def validate_gold_pairs(gold_pairs: Any, path: str, errors: list[str]) -> None:
    if not isinstance(gold_pairs, list):
        _err(errors, path, "liste de paires de Span attendue")
        return
    for index, pair in enumerate(gold_pairs):
        if not isinstance(pair, list) or len(pair) != 2:
            _err(errors, f"{path}[{index}]", "[Span,Span] attendu")
            continue
        validate_span(pair[0], f"{path}[{index}][0]", errors)
        validate_span(pair[1], f"{path}[{index}][1]", errors)


def validate_dup_row(row: Any) -> list[str]:
    """Valide une ligne ``dup_v2/1`` ou ``dup_v2/natural/1`` (schema ferme)."""
    errors: list[str] = []
    if not _check_closed_mapping(row, DUP_ROW_KEYS, "row", errors):
        return errors
    schema = row.get("schema")
    if schema not in DUP_SCHEMAS:
        _err(errors, "row.schema", f"schema dans {DUP_SCHEMAS} attendu")
    _check_sha(row.get("id"), "row.id", errors)
    _check_sha(row.get("component"), "row.component", errors)
    _check_sha(row.get("family"), "row.family", errors)
    _check_sha(row.get("chain"), "row.chain", errors)
    if row.get("split") not in SPLITS:
        _err(errors, "row.split", f"split dans {SPLITS} attendu")
    if row.get("task") not in _TASKS:
        _err(errors, "row.task", f"task dans {sorted(_TASKS)} attendu")
    _check_sha(row.get("query_id"), "row.query_id", errors, nullable=True)
    validate_side(row.get("left"), "row.left", errors)
    validate_side(row.get("right"), "row.right", errors)
    if row.get("relation") not in _RELATIONS:
        _err(errors, "row.relation", f"relation dans {sorted(_RELATIONS)} attendu")
    clone_type = row.get("clone_type")
    if clone_type is not None and (not _is_int(clone_type) or clone_type not in {1, 2, 3, 4}):
        _err(errors, "row.clone_type", "1|2|3|4|null attendu")
    label = row.get("label")
    if label not in _LABELS:
        _err(errors, "row.label", "label A|B|C|D|E|F attendu")
    applicable = row.get("applicable")
    _check_bool(applicable, "row.applicable", errors)
    _check_bool(row.get("duplicate"), "row.duplicate", errors, nullable=True)
    _check_bool(row.get("factorable"), "row.factorable", errors, nullable=True)
    _check_bool(row.get("relevant"), "row.relevant", errors, nullable=True)
    _check_bool(row.get("boilerplate"), "row.boilerplate", errors)
    _check_bool(row.get("hard_negative"), "row.hard_negative", errors)
    _check_sha(row.get("oracle"), "row.oracle", errors)
    validate_gold_pairs(row.get("gold_pairs"), "row.gold_pairs", errors)
    _check_sha(row.get("bindings"), "row.bindings", errors, nullable=True)
    _check_str_list(row.get("reason_codes"), "row.reason_codes", errors)
    _check_str(row.get("negative_source"), "row.negative_source", errors, nullable=True)
    sampling = row.get("sampling_probability")
    if (
        isinstance(sampling, bool)
        or not isinstance(sampling, (int, float))
        or not math.isfinite(float(sampling))
        or not (0.0 < float(sampling) <= 1.0)
    ):
        _err(errors, "row.sampling_probability", "f64 dans (0,1] attendu")
    if isinstance(schema, str):
        validate_views(row.get("views"), "row.views", errors, schema=schema)
    # Invariants bloquants.
    if label == "F":
        for key in ("duplicate", "factorable", "relevant"):
            if row.get(key) is not None:
                _err(errors, f"row.{key}", "F => trois nulls exiges (aucun negatif F)")
        if row.get("hard_negative") is True:
            _err(errors, "row.hard_negative", "F ne peut pas etre marque negatif")
        if row.get("negative_source") is not None:
            _err(errors, "row.negative_source", "F ne peut pas porter negative_source")
    if label == "B" and applicable is False:
        _err(errors, "row.applicable", "B non applicable exclu")
    if label in {"D", "E"}:
        if applicable is not True:
            _err(errors, "row.applicable", "negatif D/E doit etre applicable")
        if row.get("duplicate") is not False:
            _err(errors, "row.duplicate", "negatif D/E doit avoir duplicate=false")
    if label in {"A", "B", "C"} and applicable is True and row.get("duplicate") is not True:
        _err(errors, "row.duplicate", "positif A/B/C applicable doit avoir duplicate=true")
    if label == "C" and row.get("factorable") is not True and row.get("duplicate") is True:
        # C peut etre non factorable dans certains protocoles, mais reste
        # explicitement booleen (deja verifie ci-dessus).
        pass
    return errors


def validate_measure(measure: Any, path: str, errors: list[str]) -> bool:
    if not _check_closed_mapping(measure, MEASURE_KEYS, path, errors):
        return False
    for key in ("cpu_ns", "wall_ns", "peak_extra_bytes"):
        values = measure.get(key)
        if not isinstance(values, list) or not values:
            _err(errors, f"{path}.{key}", "liste non vide d'entiers >= 0 attendue")
            continue
        for index, item in enumerate(values):
            _check_u64(item, f"{path}.{key}[{index}]", errors)
    lengths = {
        len(measure.get(key) or [])
        for key in ("cpu_ns", "wall_ns", "peak_extra_bytes")
        if isinstance(measure.get(key), list)
    }
    if len(lengths) > 1:
        _err(errors, path, "cpu_ns/wall_ns/peak_extra_bytes doivent avoir la meme longueur")
    allocated = measure.get("allocated_bytes")
    if allocated is not None:
        if not isinstance(allocated, list) or not allocated:
            _err(errors, f"{path}.allocated_bytes", "u64[] non vide ou null attendu")
        else:
            for index, item in enumerate(allocated):
                _check_u64(item, f"{path}.allocated_bytes[{index}]", errors)
    _check_u64(measure.get("ops"), f"{path}.ops", errors, nullable=True)
    _check_bool(measure.get("censored"), f"{path}.censored", errors)
    _check_sha(measure.get("protocol"), f"{path}.protocol", errors)
    return True


def validate_alternative(alt: Any, path: str, errors: list[str]) -> bool:
    if not _check_closed_mapping(alt, ALTERNATIVE_KEYS, path, errors):
        return False
    _check_sha(alt.get("id"), f"{path}.id", errors)
    for key in ("source", "proof", "preconditions"):
        _check_sha(alt.get(key), f"{path}.{key}", errors)
    _check_bool(alt.get("applicable"), f"{path}.applicable", errors)
    measure = alt.get("measure")
    if measure is not None:
        validate_measure(measure, f"{path}.measure", errors)
    _check_str_list(alt.get("changed_sites"), f"{path}.changed_sites", errors)
    if alt.get("applicable") is True and measure is None:
        _err(errors, f"{path}.measure", "alternative applicable doit porter une mesure")
    return True


def validate_perf_sample(sample: Any) -> list[str]:
    """Valide un ``Sample`` ``perf_v2/1`` (schema ferme)."""
    errors: list[str] = []
    if not _check_closed_mapping(sample, SAMPLE_KEYS, "sample", errors):
        return errors
    if sample.get("schema") != SCHEMA_PERF_V2:
        _err(errors, "sample.schema", f"schema {SCHEMA_PERF_V2!r} attendu")
    _check_sha(sample.get("id"), "sample.id", errors)
    _check_sha(sample.get("component"), "sample.component", errors)
    for key in ("repo", "revision", "path", "fn_id"):
        _check_str(sample.get(key), f"sample.{key}", errors, allow_empty=False)
    _check_spdx(sample.get("spdx"), "sample.spdx", errors)
    _check_sha(sample.get("blob"), "sample.blob", errors)
    validate_span(sample.get("region"), "sample.region", errors)
    _check_sha(sample.get("ir"), "sample.ir", errors)
    if sample.get("split") not in SPLITS:
        _err(errors, "sample.split", f"split dans {SPLITS} attendu")
    for key in (
        "scenario",
        "environment",
        "graph",
        "site_rows",
        "context",
        "static_report",
        "oracle",
    ):
        _check_sha(sample.get(key), f"sample.{key}", errors)
    for key in ("n", "m", "k"):
        _check_u64(sample.get(key), f"sample.{key}", errors, nullable=True)
    validate_measure(sample.get("baseline"), "sample.baseline", errors)
    alternatives = sample.get("alternatives")
    if not isinstance(alternatives, list):
        _err(errors, "sample.alternatives", "liste d'Alternative attendue")
    else:
        seen_ids: set[str] = set()
        for index, alt in enumerate(alternatives):
            validate_alternative(alt, f"sample.alternatives[{index}]", errors)
            if isinstance(alt, Mapping):
                alt_id = str(alt.get("id", ""))
                if alt_id in seen_ids:
                    _err(errors, f"sample.alternatives[{index}].id", "id alternative duplique")
                seen_ids.add(alt_id)
    _check_sha(sample.get("reference"), "sample.reference", errors, nullable=True)
    opaque = sample.get("opaque")
    if (
        not isinstance(opaque, list)
        or len(opaque) != 2
        or any(not isinstance(item, bool) for item in opaque)
    ):
        _err(errors, "sample.opaque", "[bool,bool] attendu")
    classes = sample.get("classes")
    if classes is not None:
        if not isinstance(classes, list) or len(classes) != 2:
            _err(errors, "sample.classes", "u8?[2] attendu")
        else:
            for index, item in enumerate(classes):
                if item is not None and (not _is_int(item) or not 0 <= item <= 255):
                    _err(errors, f"sample.classes[{index}]", "u8 ou null attendu")
    targets = sample.get("targets")
    if targets is not None:
        if not isinstance(targets, list) or len(targets) != 5:
            _err(errors, "sample.targets", "f64?[5] attendu")
        else:
            for index, item in enumerate(targets):
                if item is not None and (
                    isinstance(item, bool)
                    or not isinstance(item, (int, float))
                    or not math.isfinite(float(item))
                ):
                    _err(errors, f"sample.targets[{index}]", "f64 fini ou null attendu")
    _check_bool(sample.get("optimal"), "sample.optimal", errors, nullable=True)
    _check_bool(sample.get("actionable"), "sample.actionable", errors, nullable=True)
    _check_bool(sample.get("uncertain"), "sample.uncertain", errors)
    _check_str_list(sample.get("hotspot_ids"), "sample.hotspot_ids", errors)
    views = sample.get("views")
    if not isinstance(views, list) or len(views) != 4:
        _err(errors, "sample.views", "sha[4] attendu")
    else:
        for index, item in enumerate(views):
            _check_sha(item, f"sample.views[{index}]", errors)
    # Invariants de decision.
    if sample.get("uncertain") is True and (
        sample.get("optimal") is True or sample.get("actionable") is True
    ):
        _err(errors, "sample", "cas incertain ne peut etre optimal/actionnable")
    if sample.get("actionable") is True and sample.get("optimal") is True:
        _err(errors, "sample", "actionable et optimal incompatibles (gain prouve)")
    if opaque is not None and isinstance(opaque, list) and len(opaque) == 2 and any(opaque):
        if sample.get("optimal") is not None or sample.get("actionable") is not None:
            _err(errors, "sample.optimal", "axe opaque dominant => labels absents (null)")
        if sample.get("uncertain") is not True:
            _err(errors, "sample.uncertain", "axe opaque dominant => incertitude 1")
    return errors


# --- Constructeurs conformes -------------------------------------------------


def make_span(start_byte: int, end_byte: int) -> dict[str, int]:
    return {"start_byte": int(start_byte), "end_byte": int(end_byte)}


def make_view(
    *,
    r: int,
    removed: Sequence[str],
    left_facts: str,
    right_facts: str,
    features: str,
    valid: str,
    modalities: str,
    proof_ids: Sequence[str] = (),
    critical_missing: bool = False,
    quality_counts: Any | None = None,
    denominators: Any | None = None,
) -> dict[str, Any]:
    return {
        "r": int(r),
        "removed": [str(item) for item in removed],
        "left_facts": left_facts,
        "right_facts": right_facts,
        "features": features,
        "valid": valid,
        "modalities": modalities,
        "proof_ids": [str(item) for item in proof_ids],
        "critical_missing": bool(critical_missing),
        "quality_counts": quality_counts
        if quality_counts is not None
        else default_quality_counts(),
        "denominators": denominators if denominators is not None else default_denominators(),
    }


def build_resolution_views(
    left_source: str,
    right_source: str,
    *,
    proof_ids: Sequence[str] = (),
    base_r: int = 3,
    features_sha: str | None = None,
    modalities_sha: str | None = None,
) -> list[dict[str, Any]]:
    """Construit les 4 vues monotones R3->R2->R1->R0 (ordre canonique).

    Les faits sont derives des sources degradees de facon deterministe ; les
    denominateurs sont figes sur la tranche R3. R0 est critique manquante
    (semantique requise indisponible, entrees ML nulles) et ne vote jamais.
    """
    from sci_data.mutators import degrade_source  # import local: evite les cycles

    chain: dict[int, str] = {}
    for level in (3, 2, 1, 0):
        if level == 3:
            chain[level] = left_source
        else:
            try:
                chain[level] = degrade_source(left_source, level)
            except Exception:
                chain[level] = left_source
    removed_by_level: dict[int, list[str]] = {
        3: [],
        2: ["types_annotations"],
        1: ["types_annotations", "appels_builtins_dynamiques"],
        0: ["types_annotations", "appels_builtins_dynamiques", "imports_noms_dynamiques"],
    }
    # Denominateurs figes sur R3 : (cote droitenb, categories) comptes simples
    # deterministes mais non nuls pour les sources non vides.
    left_tokens = [tok for tok in left_source.replace("\n", " ").split() if tok]
    right_tokens = [tok for tok in right_source.replace("\n", " ").split() if tok]
    r3_denoms = [
        [max(1, min(254, len(left_tokens))), max(1, min(254, len(left_source))), 1],
        [max(1, min(254, len(right_tokens))), max(1, min(254, len(right_source))), 1],
    ]
    views: list[dict[str, Any]] = []
    for r in VIEW_ORDER:
        degraded_left = chain.get(r, left_source)
        degraded_right = chain.get(r, right_source) if r == 3 else left_source
        # Pour R2..R0, les deux cotes sont projetes au meme niveau de resolution
        # afin que l'emboitement reste monotone et reproductible.
        if r < 3:
            for level in (2, 1, 0):
                if r >= level:
                    try:
                        degraded_right = degrade_source(right_source, r)
                    except Exception:
                        degraded_right = right_source
                    break
            try:
                degraded_left = degrade_source(left_source, r)
            except Exception:
                degraded_left = left_source
        removed = list(removed_by_level[r])
        facts_payload = {
            "r": r,
            "left": sha256_text(degraded_left),
            "right": sha256_text(degraded_right),
            "removed": removed,
        }
        left_facts = sha256_json({"side": "left", **facts_payload})
        right_facts = sha256_json({"side": "right", **facts_payload})
        features = sha256_json({"r": r, "features": [left_facts, right_facts], "removed": removed})
        valid = sha256_json({"r": r, "valid": r > 0})
        modalities = sha256_json({"r": r, "modalities": ["structural"] if r > 0 else []})
        if r == 0:
            # Entrees ML toutes nulles : hashes deterministes de vecteurs nuls.
            left_facts = sha256_json({"side": "left", "r": 0, "null": True})
            right_facts = sha256_json({"side": "right", "r": 0, "null": True})
            features = sha256_json({"r": 0, "features": None, "null": True})
            valid = sha256_json({"r": 0, "valid": None})
            modalities = sha256_json({"r": 0, "modalities": []})
        quality_counts = [
            [[1 if (r + a + b + c) % 5 else 0 for c in range(4)] for b in range(3)]
            for a in range(2)
        ]
        views.append(
            make_view(
                r=r,
                removed=removed,
                left_facts=left_facts,
                right_facts=right_facts,
                features=features
                if features_sha is None
                else sha256_json({"r": r, "base": features, "extra": features_sha}),
                valid=valid,
                modalities=modalities
                if modalities_sha is None
                else sha256_json({"r": r, "base": modalities, "extra": modalities_sha}),
                proof_ids=proof_ids if r > 0 else [],
                critical_missing=(r == 0),
                quality_counts=quality_counts,
                denominators=[list(row) for row in r3_denoms],
            )
        )
    return views


def make_measure(
    *,
    cpu_ns: Sequence[int],
    wall_ns: Sequence[int],
    peak_extra_bytes: Sequence[int],
    allocated_bytes: Sequence[int] | None = None,
    ops: int | None = None,
    censored: bool = False,
    protocol: str,
) -> dict[str, Any]:
    return {
        "cpu_ns": [int(v) for v in cpu_ns],
        "wall_ns": [int(v) for v in wall_ns],
        "peak_extra_bytes": [int(v) for v in peak_extra_bytes],
        "allocated_bytes": (
            [int(v) for v in allocated_bytes] if allocated_bytes is not None else None
        ),
        "ops": None if ops is None else int(ops),
        "censored": bool(censored),
        "protocol": str(protocol),
    }


def make_alternative(
    *,
    alt_id: str,
    source_sha: str,
    proof_sha: str,
    preconditions_sha: str,
    applicable: bool,
    measure: Mapping[str, Any] | None,
    changed_sites: Sequence[str] = (),
) -> dict[str, Any]:
    return {
        "id": alt_id,
        "source": source_sha,
        "proof": proof_sha,
        "preconditions": preconditions_sha,
        "applicable": bool(applicable),
        "measure": dict(measure) if measure is not None else None,
        "changed_sites": [str(site) for site in changed_sites],
    }


def logical_bytes_of_sources(sources: Sequence[str]) -> int:
    """Octets UTF-8 utiles d'un ensemble de sources uniques (sans metadonnees)."""
    return sum(len(source.encode("utf-8")) for source in sources)


# --- Compatibilite legacy ----------------------------------------------------


def validate_example_common(example: Mapping[str, Any]) -> list[str]:
    """Valide les champs minimaux d'un exemple historique V2."""
    errors: list[str] = []
    for key in ("example_id", "dataset", "canonical_repo", "problem_family", "transform_origin"):
        value = example.get(key)
        if not isinstance(value, str) or not value.strip():
            errors.append(f"champ manquant/vide: {key}")
    dataset = example.get("dataset")
    if dataset not in DATASETS:
        errors.append(f"dataset invalide: {dataset!r}")
    if dataset == DATASET_DUP:
        for key in ("left_source", "right_source"):
            if not isinstance(example.get(key), str) or not example[key].strip():
                errors.append(f"source manquante: {key}")
        if not isinstance(example.get("polarity"), str) or not example["polarity"]:
            errors.append("polarity manquante")
    elif dataset == DATASET_PERF:
        for key in ("reference_source", "candidate_source"):
            if not isinstance(example.get(key), str) or not example[key].strip():
                errors.append(f"source manquante: {key}")
        if not isinstance(example.get("polarity"), str) or not example["polarity"]:
            errors.append("polarity manquante")
    return errors
