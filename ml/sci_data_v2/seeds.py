"""Decouverte dynamique et optionnelle de ``ml/sci_data_v2_seeds``.

W2B produit la banque synthetique multi-domaines dans
``ml/sci_data_v2_seeds`` (API Python ``iter_dup_records`` et
``iter_perf_records``, 30 domaines). Ce module :

* decouvre le repertoire s'il existe sur disque, sans jamais echouer a
  l'import s'il est absent ;
* charge les enregistrements JSON/JSONL et, si le paquet Python est present,
  ingere ses iterateurs via l'API publique sans dependance d'import ;
* normalise les labels W2B (``EQUIVALENT``, ``DIFFERENT``,
  ``NON_FACTORABLE``, ``SUBOPTIMAL_TO_OPTIMAL``, ``ALREADY_OPTIMAL``) vers le
  format de moisson ``dup_v2``/``perf_v2`` ;
* fournit des statistiques et un mixeur commun pour ``dup_v2`` et ``perf_v2``.
"""

from __future__ import annotations

import contextlib
import importlib
import json
import os
import sys
from collections import Counter
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Any

from .clone_types import classify_clone_type
from .schema import (
    DATASET_DUP,
    DATASET_PERF,
    SCHEMA_DUP_NATURAL_V2,
    canonical_json,
    sha256_text,
)


def candidate_seed_dirs() -> list[Path]:
    """Chemins candidats deterministes, sans exigence d'existence."""
    here = Path(__file__).resolve()
    ml_dir = here.parents[1]  # .../ml
    repo_dir = ml_dir.parent
    candidates: list[Path] = []
    env = os.environ.get("SCI_DATA_V2_SEEDS")
    if env:
        candidates.append(Path(env))
    candidates.extend(
        [
            ml_dir / "sci_data_v2_seeds",
            repo_dir / "ml" / "sci_data_v2_seeds",
            Path.cwd() / "sci_data_v2_seeds",
            Path.cwd() / "ml" / "sci_data_v2_seeds",
        ]
    )
    seen: set[Path] = set()
    unique: list[Path] = []
    for path in candidates:
        try:
            resolved = path.resolve()
        except OSError:
            resolved = path
        if resolved in seen:
            continue
        seen.add(resolved)
        unique.append(resolved)
    return unique


def discover_seed_dir() -> Path | None:
    """Retourne le premier repertoire ``sci_data_v2_seeds`` present, sinon None."""
    for path in candidate_seed_dirs():
        if path.is_dir():
            return path
    return None


def seed_files(directory: Path | None = None) -> list[Path]:
    root = directory if directory is not None else discover_seed_dir()
    if root is None or not root.is_dir():
        return []
    files = sorted(
        path
        for path in root.rglob("*")
        if path.is_file() and path.suffix.lower() in {".jsonl", ".json", ".ndjson"}
    )
    return files


def _iter_payloads(path: Path) -> list[Mapping[str, Any]]:
    try:
        text = path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError):
        return []
    if path.suffix.lower() == ".json":
        try:
            payload = json.loads(text)
        except ValueError:
            payload = None
        if isinstance(payload, list):
            return [item for item in payload if isinstance(item, Mapping)]
        if isinstance(payload, Mapping):
            for key in ("examples", "records", "rows", "dup", "perf"):
                nested = payload.get(key)
                if isinstance(nested, list):
                    return [item for item in nested if isinstance(item, Mapping)]
            return [payload]
        return []
    records: list[Mapping[str, Any]] = []
    for line in text.splitlines():
        if not line.strip():
            continue
        try:
            item = json.loads(line)
        except ValueError:
            continue
        if isinstance(item, Mapping):
            records.append(item)
    return records


def _load_seed_module(directory: Path) -> Any | None:
    """Charge le paquet ``sci_data_v2_seeds`` s'il existe dans ``directory``."""
    if not (directory / "__init__.py").is_file():
        return None
    root = directory.resolve()
    try:
        existing = sys.modules.get("sci_data_v2_seeds")
        if existing is not None:
            existing_file = getattr(existing, "__file__", None)
            if existing_file and Path(existing_file).resolve().parent == root:
                return existing
        parent = str(root.parent)
        added = False
        if parent not in sys.path:
            sys.path.insert(0, parent)
            added = True
        try:
            module = importlib.import_module(root.name)
        finally:
            if added and parent in sys.path:
                with contextlib.suppress(ValueError):
                    sys.path.remove(parent)
        module_file = getattr(module, "__file__", None)
        if module_file and Path(module_file).resolve().parent == root:
            return module
        return None
    except Exception:
        return None


def _map_dup_seed(record: Mapping[str, Any], *, seed: int, index: int) -> dict[str, Any]:
    domain = str(record.get("domain") or "unspecified")
    family_id = str(record.get("family_id") or record.get("template_id") or f"seed-dup-{index}")
    template = str(record.get("template") or record.get("base_template_id") or "seed_dup")
    template_id = str(record.get("template_id") or family_id)
    polarity_raw = str(record.get("polarity") or "positive")
    label_raw = str(record.get("label") or "EQUIVALENT").upper()
    metadata = (
        dict(record.get("metadata") or {}) if isinstance(record.get("metadata"), Mapping) else {}
    )
    positive = polarity_raw == "positive" or label_raw == "EQUIVALENT"
    boilerplate = polarity_raw == "boilerplate_negative" or "NON_FACTORABLE" in label_raw
    if positive:
        # Equivalence seulement verifiee dynamiquement (oracle Docker) : C.
        # A/B exigent une preuve sci (P4 inconditionnelle / P3 conditionnelle).
        mapped_label = "C"
        mapped_polarity = "positive"
    elif boilerplate:
        mapped_label = "E"
        mapped_polarity = "negative"
    else:
        mapped_label = "D"
        mapped_polarity = "negative"
    if boilerplate:
        metadata["is_oo_boilerplate"] = True
        metadata.setdefault("negative_kind", "boilerplate_oo")
    elif not positive:
        metadata.setdefault("negative_kind", str(record.get("template") or "hard_negative"))
    left_source = str(record.get("left_source") or "")
    right_source = str(record.get("right_source") or "")
    return {
        "kind": "dup",
        "dataset": DATASET_DUP,
        "axis": "dup",
        "source": "seeds",
        "provenance": f"seeds:python:{seed}:{template_id}",
        "example_id": f"seeds:dup:{sha256_text(f'{seed}:{template_id}:{index}')[:24]}",
        "source_id": family_id,
        "canonical_repo": f"synthetic/seeds/{domain}/{family_id}",
        "problem_family": family_id,
        "transform_origin": f"seeds:{template_id}",
        "template": f"seeds_dup/{template}",
        "template_family": "seeds_dup",
        "code_hash": sha256_text(left_source),
        "ir_hash": sha256_text(canonical_json({"left": left_source, "right": right_source})),
        "near_dup_group": family_id,
        "left_source": left_source,
        "right_source": right_source,
        "left_name": record.get("left_name") or "solve",
        "right_name": record.get("right_name") or "solve",
        "left_function_id": sha256_text(f"{family_id}:left:{left_source}")[:24],
        "right_function_id": sha256_text(f"{family_id}:right:{right_source}")[:24],
        "polarity": mapped_polarity,
        "label": mapped_label,
        "clone_type": f"Type-{classify_clone_type(left_source, right_source)}",
        "stratum": f"seeds:{domain}",
        "domain": domain,
        "metadata": {
            **metadata,
            "seed_source": "sci_data_v2_seeds.python_api",
            "seed_record_kind": record.get("record_kind"),
            "seed_label_raw": record.get("label"),
            "seed_fragments": len(record.get("fragments") or []),
        },
    }


ASYMPTOTIC_CLASS_CODES: dict[str, int] = {
    "O(1)": 0,
    "O(log n)": 1,
    "O(n)": 2,
    "O(n log n)": 3,
    "O(n^2)": 4,
    "O(n^3)": 5,
    "O(2^n)": 6,
}


# Derivation statique du pic d'octets supplementaires (tracemalloc) du code de
# reference (``reference_source``) de chaque pattern W2B.
SEED_STATIC_PEAK_CLASS: dict[str, str] = {
    "membership_list_vs_set": "O(n)",
    "string_concat_vs_join": "O(n)",
    "pop_front_vs_deque": "O(n)",
    "nested_pair_vs_hash": "O(n)",
    "naive_recurrence_vs_iterative": "O(1)",
    "manual_sort_vs_builtin": "O(n)",
    "triple_nested_vs_residue_pairs": "O(n)",
    "materialize_sum_vs_stream": "O(n)",
    "materialize_any_vs_shortcircuit": "O(n)",
    "linear_scan_vs_bisect": "O(n)",
    "window_scan_vs_prefix": "O(n)",
    "optimal_constant_formula": "O(1)",
    "optimal_linear_scan": "O(n)",
    "optimal_sort_topk": "O(n)",
    "optimal_bisect_index": "O(1)",
}


def _perf_class_codes(record: Mapping[str, Any]) -> list[int | None]:
    """``classes = [cpu_class, peak_ram_class]`` statiques du code de reference.

    Les codes ne sont que des derivations statiques : la correction v2.1
    (``repair_v21``) ne les conserve que s'ils sont verifies par mesures Docker
    multi-echelles (axe masque a ``None`` sinon)."""
    classes = record.get("asymptotic_classes")
    mapping = classes if isinstance(classes, Mapping) else {}
    cpu = record.get("suboptimal_class") or mapping.get("suboptimal")
    peak = SEED_STATIC_PEAK_CLASS.get(str(record.get("pattern") or ""))
    return [
        ASYMPTOTIC_CLASS_CODES.get(str(cpu)) if cpu is not None else None,
        ASYMPTOTIC_CLASS_CODES.get(peak) if peak is not None else None,
    ]


def _perf_hotspot_ids(record: Mapping[str, Any]) -> list[str]:
    raw_spans = record.get("hotspot_spans")
    spans: list[Any] = list(raw_spans) if isinstance(raw_spans, list) else []
    single = record.get("hotspot_span")
    if isinstance(single, Mapping):
        spans.append(single)
    ids: list[str] = []
    for item in spans[:8]:
        if not isinstance(item, Mapping):
            continue
        kind = str(item.get("kind") or "hotspot")
        start = item.get("start_byte", item.get("span"))
        end = item.get("end_byte")
        if isinstance(start, list) and len(start) == 2:
            start, end = start[0], start[1]
        ids.append(f"{kind}:{start}-{end}")
    return ids


def _map_perf_seed(record: Mapping[str, Any], *, seed: int, index: int) -> dict[str, Any]:
    domain = str(record.get("domain") or "unspecified")
    family_id = str(record.get("family_id") or record.get("template_id") or f"seed-perf-{index}")
    template = str(record.get("template") or record.get("base_template_id") or "seed_perf")
    template_id = str(record.get("template_id") or family_id)
    already_optimal = bool(record.get("already_optimal", False))
    metadata = (
        dict(record.get("metadata") or {}) if isinstance(record.get("metadata"), Mapping) else {}
    )
    sizes = [int(size) for size in (record.get("sizes") or [16, 32, 64]) if isinstance(size, int)]
    if not sizes:
        sizes = [16, 32, 64]
    reference_source = str(record.get("reference_source") or record.get("left_source") or "")
    candidate_source = str(record.get("candidate_source") or record.get("right_source") or "")
    metadata.update(
        {
            "seed_source": "sci_data_v2_seeds.python_api",
            "seed_record_kind": record.get("record_kind"),
            "seed_label_raw": record.get("label"),
            "seed_scenario_id": record.get("scenario_id"),
            "seed_cpu_or_ram": record.get("cpu_or_ram"),
            "seed_suboptimal_class": record.get("suboptimal_class"),
            "seed_optimal_class": record.get("optimal_class"),
            "expected_metric": "memory_or_time" if record.get("cpu_or_ram") == "ram" else "time",
        }
    )
    return {
        "kind": "perf",
        "dataset": DATASET_PERF,
        "axis": "perf",
        "source": "seeds",
        "provenance": f"seeds:python:{seed}:{template_id}",
        "example_id": f"seeds:perf:{sha256_text(f'{seed}:{template_id}:{index}')[:24]}",
        "source_id": family_id,
        "canonical_repo": f"synthetic/seeds/{domain}/{family_id}",
        "problem_family": family_id,
        "transform_origin": f"seeds:{template_id}",
        "template": f"seeds_perf/{template}",
        "template_family": "seeds_perf",
        "code_hash": sha256_text(reference_source),
        "ir_hash": sha256_text(
            canonical_json({"reference": reference_source, "candidate": candidate_source})
        ),
        "near_dup_group": family_id,
        "reference_source": reference_source,
        "candidate_source": candidate_source,
        "reference_name": record.get("reference_name") or record.get("left_name") or "solve",
        "candidate_name": record.get("candidate_name") or record.get("right_name") or "solve",
        "reference_function_id": sha256_text(f"{family_id}:ref:{reference_source}")[:24],
        "candidate_function_id": sha256_text(f"{family_id}:cand:{candidate_source}")[:24],
        "sizes": sizes,
        "polarity": "positive",
        "label": "A",
        "target": "already_optimal" if already_optimal else "optimized",
        "already_optimal": already_optimal,
        "opaque_dominant": bool(record.get("opaque_dominant", False)),
        "optimality": "already_optimal" if already_optimal else "improvable",
        "stratum": f"seeds:{domain}",
        "domain": domain,
        "metadata": metadata,
        "_perf_classes": _perf_class_codes(record),
        "_perf_hotspots": _perf_hotspot_ids(record),
        "_perf_opaque": bool(record.get("opaque_dominant", False)),
    }


def normalize_seed_record(
    record: Mapping[str, Any], *, dataset: str, seed: int = 42, index: int = 0
) -> dict[str, Any] | None:
    """Normalise un enregistrement W2B (API Python ou fichier) pour harvest."""
    if dataset == DATASET_DUP:
        if "left_source" not in record or "right_source" not in record:
            return None
        if "label" in record and str(record.get("label", "")).upper() in {
            "EQUIVALENT",
            "DIFFERENT",
            "NON_FACTORABLE",
        }:
            return _map_dup_seed(record, seed=seed, index=index)
        if str(record.get("source")) == "seeds" and "example_id" in record:
            return dict(record)
        return dict(record)
    if dataset == DATASET_PERF:
        if "reference_source" not in record or "candidate_source" not in record:
            return None
        if str(record.get("label", "")).upper() in {
            "SUBOPTIMAL_TO_OPTIMAL",
            "ALREADY_OPTIMAL",
        }:
            return _map_perf_seed(record, seed=seed, index=index)
        return dict(record)
    return None


def load_python_seed_records(
    *,
    seed: int = 42,
    dup_count_per_domain: int = 10,
    perf_count_per_domain: int = 10,
    directory: str | Path | None = None,
    max_records: int | None = None,
) -> list[dict[str, Any]]:
    """Ingere l'API Python ``sci_data_v2_seeds`` si le paquet est present.

    Retourne une liste vide (sans lever) si le repertoire ou le paquet est
    absent ou inutilisable. Les enregistrements sont convertis vers le format
    commun de moisson ``dup_v2``/``perf_v2``.
    """
    root = Path(directory) if directory is not None else discover_seed_dir()
    if root is None or not root.is_dir():
        return []
    module = _load_seed_module(root)
    if module is None:
        return []
    records: list[dict[str, Any]] = []
    try:
        iter_dup = getattr(module, "iter_dup_records", None)
        iter_perf = getattr(module, "iter_perf_records", None)
        if callable(iter_dup):
            for index, raw in enumerate(
                iter_dup(seed=int(seed), count_per_domain=int(dup_count_per_domain))
            ):
                mapped = normalize_seed_record(
                    raw, dataset=DATASET_DUP, seed=int(seed), index=index
                )
                if mapped is not None:
                    records.append(mapped)
                    if max_records is not None and len(records) >= max_records:
                        return records
        if callable(iter_perf):
            for index, raw in enumerate(
                iter_perf(seed=int(seed), count_per_domain=int(perf_count_per_domain))
            ):
                mapped = normalize_seed_record(
                    raw, dataset=DATASET_PERF, seed=int(seed), index=index
                )
                if mapped is not None:
                    records.append(mapped)
                    if max_records is not None and len(records) >= max_records:
                        return records
    except Exception:
        return records
    return records


def load_seed_records(
    directory: str | Path | None = None,
    *,
    max_records: int | None = None,
    seed: int = 42,
    dup_count_per_domain: int = 10,
    perf_count_per_domain: int = 10,
    include_python_api: bool = True,
) -> list[dict[str, Any]]:
    """Charge les seeds JSON/JSONL et l'API Python presents (vide si absents)."""
    root = Path(directory) if directory is not None else discover_seed_dir()
    records: list[dict[str, Any]] = []
    for path in seed_files(root):
        for item in _iter_payloads(path):
            record = dict(item)
            record.setdefault("_seed_file", str(path))
            normalized = normalize_seed_record(
                record,
                dataset=str(record.get("dataset") or ""),
                seed=seed,
                index=len(records),
            )
            if normalized is not None:
                records.append(normalized)
            elif classify_seed_record(record) is not None:
                records.append(record)
            if max_records is not None and len(records) >= max_records:
                return records
    if include_python_api and root is not None and (root / "__init__.py").is_file():
        remaining = None if max_records is None else max(0, max_records - len(records))
        if remaining != 0:
            records.extend(
                load_python_seed_records(
                    seed=seed,
                    dup_count_per_domain=dup_count_per_domain,
                    perf_count_per_domain=perf_count_per_domain,
                    directory=root,
                    max_records=remaining,
                )
            )
    return records


def classify_seed_record(record: Mapping[str, Any]) -> str | None:
    """Retourne ``dup_v2`` / ``perf_v2`` / None selon la forme du seed."""
    dataset = str(record.get("dataset") or "")
    if dataset in {DATASET_DUP, DATASET_PERF}:
        return dataset
    axis = str(record.get("axis") or record.get("kind") or "").lower()
    if axis in {"perf", "perf_v2", "cost"} or "reference_source" in record:
        return DATASET_PERF
    if axis in {"dup", "dup_v2", "duplication"} or "left_source" in record:
        return DATASET_DUP
    schema = str(record.get("schema") or "")
    if schema.startswith("dup_v2/"):
        return DATASET_DUP
    if schema == "perf_v2/1":
        return DATASET_PERF
    return None


def seed_stats(
    records: Sequence[Mapping[str, Any]] | None = None,
) -> dict[str, Any]:
    root = discover_seed_dir()
    if records is None:
        records = load_seed_records(root) if root is not None else []
    counts: Counter[str] = Counter()
    domains: set[str] = set()
    files = seed_files(root) if root is not None else []
    for record in records:
        kind = classify_seed_record(record) or "unknown"
        counts[kind] += 1
        domain = record.get("domain")
        if isinstance(domain, str) and domain:
            domains.add(domain)
    python_api = root is not None and (root / "__init__.py").is_file()
    return {
        "present": root is not None,
        "path": str(root) if root is not None else None,
        "files": len(files),
        "records": len(records),
        "by_dataset": dict(sorted(counts.items())),
        "domains": len(domains),
        "python_api": python_api,
    }


def seed_natural_dup_schema(record: Mapping[str, Any]) -> bool:
    return str(record.get("schema")) == SCHEMA_DUP_NATURAL_V2


def mix_seed_records(
    records: Sequence[Mapping[str, Any]],
    *,
    dataset: str,
    limit: int = 0,
) -> list[dict[str, Any]]:
    """Filtre les seeds d'un dataset et marque leur provenance sans mutation."""
    selected: list[dict[str, Any]] = []
    for record in records:
        if classify_seed_record(record) != dataset:
            continue
        enriched = dict(record)
        enriched.setdefault("source", "seeds")
        enriched.setdefault("provenance", "sci_data_v2_seeds")
        if "canonical_repo" not in enriched and "repo" in enriched:
            enriched["canonical_repo"] = str(enriched["repo"])
        selected.append(enriched)
        if limit and len(selected) >= limit:
            break
    return selected


__all__ = [
    "candidate_seed_dirs",
    "classify_seed_record",
    "discover_seed_dir",
    "load_python_seed_records",
    "load_seed_records",
    "mix_seed_records",
    "normalize_seed_record",
    "seed_files",
    "seed_natural_dup_schema",
    "seed_stats",
]
