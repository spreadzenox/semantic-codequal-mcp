"""Partition strictement disjointe par composantes connexes d'identites.

Le graphe relie deux exemples qui partagent un depot canonique, une famille de
problemes, une origine de transformation, une empreinte exacte (code ou IR), un
groupe de quasi-duplication ou un identifiant de fonction. Les composantes
connexes completes sont assignees a train/validation/test de facon deterministe
et stratifiee au mieux. Un exemple incremental qui relie deux splits existants
est mis en quarantaine avec un motif explicite.
"""

from __future__ import annotations

import hashlib
import math
from collections import Counter, defaultdict
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field
from typing import Any

SPLITS: tuple[str, ...] = ("train", "validation", "test")
DEFAULT_RATIOS: dict[str, float] = {"train": 0.70, "validation": 0.15, "test": 0.15}
QUARANTINED = "quarantined"

IDENTITY_FIELDS: tuple[str, ...] = (
    "canonical_repo",
    "problem_family",
    "transform_origin",
    "code_hash",
    "ir_hash",
    "near_dup_group",
)
FUNCTION_ID_FIELDS: tuple[str, ...] = (
    "left_function_id",
    "right_function_id",
    "function_a_id",
    "function_b_id",
    "function_id",
)
FUNCTION_ID_LIST_FIELDS: tuple[str, ...] = (
    "function_ids",
    "functions",
    "ancestor_function_ids",
)
LEAKAGE_CATEGORIES: tuple[str, ...] = (
    *IDENTITY_FIELDS,
    "function_id",
)
SYNTHETIC_SOURCES: frozenset[str] = frozenset(
    {"synthetic", "generated", "llm", "transformed", "template"}
)


class SplitError(ValueError):
    """Erreur de validation du partitionnement."""


class LeakageError(SplitError):
    """Controle bloquant: une identite apparait dans plusieurs splits."""

    def __init__(self, report: LeakageReport) -> None:
        self.report = report
        summary = ", ".join(
            f"{field}={len(values)}" for field, values in report.intersections.items() if values
        )
        super().__init__(f"Fuite inter-splits detectee ({summary})")


def _get(obj: Any, key: str, default: Any = None) -> Any:
    if isinstance(obj, Mapping):
        return obj.get(key, default)
    return getattr(obj, key, default)


def _example_id(example: Any) -> str:
    value = _get(example, "example_id")
    if value is None and not isinstance(example, Mapping):
        value = getattr(example, "id", None)
    if not isinstance(value, str) or not value:
        raise SplitError("Chaque exemple doit porter un example_id non vide")
    return value


def _as_id_list(value: Any) -> list[str]:
    if value is None:
        return []
    if isinstance(value, str):
        return [value] if value else []
    if isinstance(value, Mapping):
        nested = value.get("function_id") or value.get("id")
        return [str(nested)] if nested else []
    if isinstance(value, Sequence):
        return [str(item) for item in value if item is not None and str(item) != ""]
    return [str(value)]


def extract_function_ids(example: Any) -> tuple[str, ...]:
    """Retourne les identifiants de fonctions (paire, fonction, ancetres)."""
    ids: list[str] = []
    for field_name in FUNCTION_ID_FIELDS:
        value = _get(example, field_name)
        if value is not None and str(value) != "":
            ids.append(str(value))
    for field_name in FUNCTION_ID_LIST_FIELDS:
        ids.extend(_as_id_list(_get(example, field_name)))
    return tuple(dict.fromkeys(ids))


def identity_tokens(example: Any) -> list[tuple[str, str]]:
    """Jetons d'identite normalises (categorie, valeur) pour le graphe."""
    tokens: list[tuple[str, str]] = []
    for field_name in IDENTITY_FIELDS:
        value = _get(example, field_name)
        if value is not None and str(value) != "":
            tokens.append((field_name, str(value)))
    for function_id in extract_function_ids(example):
        tokens.append(("function_id", function_id))
    return tokens


def _stratum_of(example: Any) -> str:
    value = _get(example, "stratum")
    if value is None or str(value) == "":
        return "default"
    return str(value)


def _is_business_code(example: Any) -> bool:
    explicit = _get(example, "is_business_code")
    if explicit is not None:
        return bool(explicit)
    real = _get(example, "is_real_code")
    if real is not None:
        return bool(real)
    source = _get(example, "source")
    if source is None:
        source = _get(example, "provenance")
    return not (isinstance(source, str) and source.strip().lower() in SYNTHETIC_SOURCES)


class _UnionFind:
    def __init__(self, items: Sequence[str]) -> None:
        self.parent = {item: item for item in items}

    def find(self, item: str) -> str:
        root = item
        while self.parent[root] != root:
            root = self.parent[root]
        while self.parent[item] != root:
            next_item = self.parent[item]
            self.parent[item] = root
            item = next_item
        return root

    def union(self, left: str, right: str) -> None:
        root_left = self.find(left)
        root_right = self.find(right)
        if root_left == root_right:
            return
        if root_left < root_right:
            self.parent[root_right] = root_left
        else:
            self.parent[root_left] = root_right


def _normalize_examples(examples: Sequence[Any]) -> dict[str, Any]:
    by_id: dict[str, Any] = {}
    for example in examples:
        example_id = _example_id(example)
        if example_id in by_id:
            raise SplitError(f"example_id duplique: {example_id!r}")
        by_id[example_id] = example
    return by_id


def build_identity_components(examples: Sequence[Any]) -> list[list[str]]:
    """Composantes connexes completes du graphe d'identite, ordre deterministe."""
    by_id = _normalize_examples(examples)
    uf = _UnionFind(sorted(by_id))
    token_owner: dict[tuple[str, str], str] = {}
    for example_id in sorted(by_id):
        for token in identity_tokens(by_id[example_id]):
            other = token_owner.get(token)
            if other is None:
                token_owner[token] = example_id
            else:
                uf.union(other, example_id)
    groups: dict[str, list[str]] = defaultdict(list)
    for example_id in sorted(by_id):
        groups[uf.find(example_id)].append(example_id)
    return sorted((sorted(group) for group in groups.values()), key=lambda group: group[0])


def _digest_key(seed: int, example_ids: Sequence[str]) -> str:
    payload = f"{seed}:" + ",".join(example_ids)
    return hashlib.sha256(payload.encode("utf-8")).hexdigest()


def _validate_ratios(
    ratios: Mapping[str, float] | Sequence[float] | None,
) -> dict[str, float]:
    if ratios is None:
        raw = dict(DEFAULT_RATIOS)
    elif isinstance(ratios, Mapping):
        raw = dict(ratios)
    elif isinstance(ratios, Sequence) and not isinstance(ratios, (str, bytes)):
        if len(ratios) != len(SPLITS):
            raise SplitError(f"Les ratios doivent couvrir exactement {SPLITS}")
        raw = dict(zip(SPLITS, ratios, strict=True))
    else:
        raise SplitError("ratios doit etre un mapping ou une sequence de 3 nombres")
    if set(raw) != set(SPLITS):
        raise SplitError(f"Les ratios doivent couvrir exactement {SPLITS}")
    clean: dict[str, float] = {}
    for split in SPLITS:
        value = raw[split]
        if isinstance(value, bool) or not isinstance(value, (int, float)):
            raise SplitError(f"Ratio invalide pour {split}: {value!r}")
        number = float(value)
        if not math.isfinite(number) or number <= 0:
            raise SplitError(f"Ratio invalide pour {split}: {value!r}")
        clean[split] = number
    total = sum(clean.values())
    if abs(total - 1.0) > 1e-6:
        raise SplitError(f"La somme des ratios doit valoir 1.0, recu {total}")
    return clean


def _component_stratum(by_id: Mapping[str, Any], component: Sequence[str]) -> str:
    counts = Counter(_stratum_of(by_id[example_id]) for example_id in component)
    return min(counts, key=lambda name: (-counts[name], name))


def _assign_component_group(
    components: Sequence[Sequence[str]],
    *,
    seed: int,
    ratios: Mapping[str, float],
) -> dict[str, str]:
    assigned_counts = {split: 0 for split in SPLITS}
    assigned_total = 0
    result: dict[str, str] = {}
    ordered = sorted(
        components,
        key=lambda comp: (-len(comp), _digest_key(seed, sorted(comp)), sorted(comp)),
    )
    for component in ordered:
        size = len(component)
        projected_total = assigned_total + size
        split = max(
            SPLITS,
            key=lambda candidate: (
                ratios[candidate] * projected_total - assigned_counts[candidate]
            ),
        )
        assigned_counts[split] += size
        assigned_total = projected_total
        for example_id in component:
            result[example_id] = split
    return result


@dataclass
class SplitAssignment:
    """Resultat d'assignation: split par exemple, quarantaine et metadonnees."""

    assignments: dict[str, str]
    quarantine_reasons: dict[str, str] = field(default_factory=dict)
    examples: tuple[Any, ...] = field(default_factory=tuple, repr=False)
    seed: int = 42
    ratios: dict[str, float] = field(default_factory=lambda: dict(DEFAULT_RATIOS))
    components: dict[str, list[str]] = field(default_factory=dict)
    giant_component_fraction: float = 0.0
    leakage_report: LeakageReport | None = None

    def counts(self) -> dict[str, int]:
        counts = Counter(self.assignments.values())
        return {state: int(counts.get(state, 0)) for state in (*SPLITS, QUARANTINED)}

    def for_split(self, split: str) -> list[str]:
        return sorted(
            example_id
            for example_id, assigned in self.assignments.items()
            if assigned == split
        )


@dataclass(frozen=True)
class LeakageReport:
    ok: bool
    intersections: dict[str, dict[str, list[str]]]
    counts: dict[str, int]
    component_counts: dict[str, int]
    quarantined_count: int
    total_examples: int
    target_ratios: dict[str, float]
    stratification_gap: dict[str, Any]
    business_code_fraction: dict[str, float | None]

    def to_dict(self) -> dict[str, Any]:
        return {
            "ok": self.ok,
            "intersections": self.intersections,
            "counts": self.counts,
            "component_counts": self.component_counts,
            "quarantined_count": self.quarantined_count,
            "total_examples": self.total_examples,
            "target_ratios": self.target_ratios,
            "stratification_gap": self.stratification_gap,
            "business_code_fraction": self.business_code_fraction,
        }


def verify_zero_leakage(
    assignments: SplitAssignment | Mapping[str, str],
    examples: Sequence[Any] | None = None,
    *,
    target_ratios: Mapping[str, float] | None = None,
    raise_on_leak: bool = True,
) -> LeakageReport:
    """Controle bloquant 0 intersection inter-splits sur toutes les identites.

    Publie les effectifs, l'ecart de stratification et la fraction de code
    metier reel par split. Leve ``LeakageError`` si ``raise_on_leak`` est vrai.
    """
    if isinstance(assignments, SplitAssignment):
        assignment_map = dict(assignments.assignments)
        assignment_examples = assignments.examples
        source_examples = examples if examples is not None else assignment_examples
        effective_ratios = _validate_ratios(
            target_ratios if target_ratios is not None else assignments.ratios
        )
        component_map = assignments.components
    else:
        assignment_map = dict(assignments)
        if examples is None:
            raise SplitError(
                "verify_zero_leakage exige les exemples quand un mapping simple est fourni"
            )
        source_examples = examples
        effective_ratios = _validate_ratios(target_ratios)
        component_map = {}

    by_id = _normalize_examples(source_examples)
    if not component_map:
        computed_components = build_identity_components(list(by_id.values()))
        component_map = {
            example_id: component
            for component in computed_components
            for example_id in component
        }
    missing = sorted(set(assignment_map) - set(by_id))
    if missing:
        raise SplitError(f"Exemples absents pour verifier les assignations: {missing[:5]}")
    valid_states = set(SPLITS) | {QUARANTINED}
    invalid_states = sorted(
        {state for state in assignment_map.values() if state not in valid_states}
    )
    if invalid_states:
        raise SplitError(f"Etats d'assignation invalides: {invalid_states}")

    split_ids: dict[str, set[str]] = {split: set() for split in SPLITS}
    for example_id, split in assignment_map.items():
        if split in split_ids:
            split_ids[split].add(example_id)

    token_splits: dict[tuple[str, str], set[str]] = defaultdict(set)
    for split in SPLITS:
        for example_id in split_ids[split]:
            for field_name, value in identity_tokens(by_id[example_id]):
                token_splits[(field_name, value)].add(split)

    intersections: dict[str, dict[str, list[str]]] = {
        category: {} for category in LEAKAGE_CATEGORIES
    }
    for (field_name, value), splits in sorted(token_splits.items()):
        if len(splits) > 1:
            intersections[field_name][value] = sorted(splits)
    intersections = {field: values for field, values in intersections.items() if values}

    counts = {split: len(split_ids[split]) for split in SPLITS}
    quarantined_count = sum(1 for state in assignment_map.values() if state == QUARANTINED)
    counts[QUARANTINED] = quarantined_count

    split_components: dict[str, set[tuple[str, ...]]] = {split: set() for split in SPLITS}
    for example_id, split in assignment_map.items():
        if split not in split_components or example_id not in component_map:
            continue
        split_components[split].add(tuple(component_map[example_id]))
    component_counts = {
        split: len(split_components[split]) for split in SPLITS
    }

    stratum_counts: dict[str, dict[str, int]] = {}
    for split in SPLITS:
        for example_id in split_ids[split]:
            stratum = _stratum_of(by_id[example_id])
            stratum_counts.setdefault(stratum, {name: 0 for name in SPLITS})[split] += 1
    # Include strata only present in quarantined examples? They are excluded from split gap.
    max_abs_deviation = 0.0
    for counts_for_stratum in stratum_counts.values():
        total = sum(counts_for_stratum.values())
        if total == 0:
            continue
        for split in SPLITS:
            deviation = abs(counts_for_stratum[split] / total - effective_ratios[split])
            max_abs_deviation = max(max_abs_deviation, deviation)
    global_counts = {split: counts[split] for split in SPLITS}
    global_total = sum(global_counts.values())
    global_shares = {
        split: (global_counts[split] / global_total if global_total else None)
        for split in SPLITS
    }
    stratification_gap = {
        "max_abs_deviation": max_abs_deviation,
        "by_stratum": dict(sorted(stratum_counts.items())),
        "global_counts": global_counts,
        "global_shares": global_shares,
        "target_ratios": effective_ratios,
    }

    def _business_fraction(ids: Sequence[str]) -> float | None:
        if not ids:
            return None
        business = sum(1 for example_id in ids if _is_business_code(by_id[example_id]))
        return business / len(ids)

    all_ids = sorted(assignment_map)
    business_fraction = {
        "overall": _business_fraction(all_ids),
        **{split: _business_fraction(sorted(split_ids[split])) for split in SPLITS},
    }

    report = LeakageReport(
        ok=not intersections,
        intersections=intersections,
        counts=counts,
        component_counts=component_counts,
        quarantined_count=quarantined_count,
        total_examples=len(assignment_map),
        target_ratios=effective_ratios,
        stratification_gap=stratification_gap,
        business_code_fraction=business_fraction,
    )
    if not report.ok and raise_on_leak:
        raise LeakageError(report)
    return report


def assign_splits(
    examples: Sequence[Any],
    *,
    seed: int = 42,
    ratios: Mapping[str, float] | None = None,
    verify: bool = True,
) -> SplitAssignment:
    """Assigne les composantes connexes completes en train/validation/test."""
    if isinstance(seed, bool) or not isinstance(seed, int):
        raise SplitError("seed doit etre un entier")
    clean_ratios = _validate_ratios(ratios)
    by_id = _normalize_examples(examples)
    components = build_identity_components(examples)
    component_strata: dict[str, list[Sequence[str]]] = defaultdict(list)
    example_to_component: dict[str, list[str]] = {}
    for component in components:
        stratum = _component_stratum(by_id, component)
        component_strata[stratum].append(component)
        for example_id in component:
            example_to_component[example_id] = component

    assignments: dict[str, str] = {}
    for stratum in sorted(component_strata):
        group_assignments = _assign_component_group(
            component_strata[stratum], seed=seed, ratios=clean_ratios
        )
        assignments.update(group_assignments)

    largest = max((len(component) for component in components), default=0)
    result = SplitAssignment(
        assignments={example_id: assignments[example_id] for example_id in sorted(assignments)},
        examples=tuple(examples),
        seed=seed,
        ratios=clean_ratios,
        components=example_to_component,
        giant_component_fraction=(largest / len(by_id) if by_id else 0.0),
    )
    if verify:
        result.leakage_report = verify_zero_leakage(result)
    return result


def _find_bridge_evidence(
    component: Sequence[str],
    by_id: Mapping[str, Any],
    existing_splits: Mapping[str, str],
) -> tuple[list[str], str | None]:
    splits_seen: set[str] = set()
    token_owners: dict[tuple[str, str], list[tuple[str, str]]] = defaultdict(list)
    for example_id in component:
        split = existing_splits.get(example_id)
        if split not in SPLITS:
            continue
        splits_seen.add(split)
        for field_name, value in identity_tokens(by_id[example_id]):
            token_owners[(field_name, value)].append((example_id, split))
    if len(splits_seen) < 2:
        return sorted(splits_seen), None
    for (field_name, value), owners in sorted(token_owners.items()):
        owner_splits = sorted({split for _, split in owners})
        if len(owner_splits) >= 2:
            example_list = ", ".join(sorted({eid for eid, _ in owners})[:4])
            return (
                sorted(splits_seen),
                f"Relie les splits existants {sorted(splits_seen)} via "
                f"{field_name}={value!r} (exemples: {example_list})",
            )
    return sorted(splits_seen), (
        f"Relie les splits existants {sorted(splits_seen)} par composantes connexes"
    )


def assign_incremental(
    existing_examples: Sequence[Any],
    existing_assignments: SplitAssignment | Mapping[str, str],
    new_examples: Sequence[Any],
    *,
    seed: int = 42,
    ratios: Mapping[str, float] | None = None,
) -> SplitAssignment:
    """Assigne de nouveaux exemples sans jamais traverser deux splits existants.

    Une nouvelle composante qui touche au moins deux splits existants est
    entierement mise en quarantaine avec un motif explicite. Une composante qui
    touche un seul split rejoint ce split; sinon elle est repartie de facon
    deterministe et stratifiee.
    """
    clean_ratios = _validate_ratios(ratios)
    if isinstance(existing_assignments, SplitAssignment):
        existing_map = dict(existing_assignments.assignments)
    else:
        existing_map = dict(existing_assignments)
    existing_by_id = _normalize_examples(existing_examples)
    new_by_id = _normalize_examples(new_examples)
    overlap = set(existing_by_id) & set(new_by_id)
    if overlap:
        raise SplitError(
            f"example_id deja present dans les exemples existants: {sorted(overlap)[:5]}"
        )
    combined_examples = list(existing_by_id.values()) + list(new_by_id.values())
    combined_by_id = {**existing_by_id, **new_by_id}
    components = build_identity_components(combined_examples)

    assignments: dict[str, str] = {}
    quarantine_reasons: dict[str, str] = {}
    new_only_components: list[list[str]] = []
    for component in components:
        new_ids = [example_id for example_id in component if example_id in new_by_id]
        if not new_ids:
            continue
        splits_seen, evidence = _find_bridge_evidence(component, combined_by_id, existing_map)
        if len(splits_seen) >= 2:
            reason = f"Quarantaine: {evidence or 'composante relie plusieurs splits'}"
            for example_id in new_ids:
                assignments[example_id] = QUARANTINED
                quarantine_reasons[example_id] = reason
        elif len(splits_seen) == 1:
            for example_id in new_ids:
                assignments[example_id] = splits_seen[0]
        else:
            new_only_components.append(new_ids)

    if new_only_components:
        new_only_assignments = _assign_component_group(
            new_only_components, seed=seed, ratios=clean_ratios
        )
        assignments.update(new_only_assignments)

    example_to_component: dict[str, list[str]] = {}
    for component in components:
        new_ids = [example_id for example_id in component if example_id in new_by_id]
        for example_id in new_ids:
            example_to_component[example_id] = new_ids
    largest_new = max((len(comp) for comp in new_only_components), default=0)
    return SplitAssignment(
        assignments={example_id: assignments[example_id] for example_id in sorted(assignments)},
        quarantine_reasons=quarantine_reasons,
        examples=tuple(new_examples),
        seed=seed,
        ratios=clean_ratios,
        components=example_to_component,
        giant_component_fraction=(
            largest_new / len(new_by_id) if new_by_id else 0.0
        ),
    )
