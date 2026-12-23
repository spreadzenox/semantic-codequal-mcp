"""Domaine synthétique ``config_validation`` : configuration, templating et validation."""

from __future__ import annotations

import random

DOMAIN = "config_validation"
FIELDS = {
    "values": "field_lengths",
    "weights": "rule_weights",
    "labels": "section_names",
    "queries": "rule_ids",
    "threshold": "length_cut",
    "width": "schema_width",
    "top_k": "top_rules",
    "term": "max_depth",
    "rate": "severity_rate",
    "scale": "weight_factor",
    "ranked": "sorted_lengths",
    "modulus": "hash_mod",
}
KEY_WIDTH = 3
DUP_FAMILIES = ("weighted_rule_score", "section_tally", "schema_window_scan", "rule_rank_lookup")
PERF_FAMILIES = (
    "materialize_sum_vs_stream",
    "window_scan_vs_prefix",
    "nested_pair_vs_hash",
    "optimal_linear_scan",
)
DUP_SPECS = (
    {
        "template_id": "weighted_rule_score",
        "kind": "weighted_sum",
        "description": "score de règle pondéré par le poids de validation",
    },
    {
        "template_id": "section_tally",
        "kind": "grouped_tally",
        "description": "agrégation des sections au-dessus du seuil",
    },
    {
        "template_id": "schema_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de schéma sur les longueurs de champs",
    },
    {
        "template_id": "rule_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de règles et sévérité totale",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "materialize_sum_vs_stream",
        "pattern": "materialize_sum_vs_stream",
        "description": "matérialisation de liste intermédiaire pour une somme — "
        "configuration, templating et validation",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "ram",
    },
    {
        "scenario_id": "window_scan_vs_prefix",
        "pattern": "window_scan_vs_prefix",
        "description": "fenêtres glissantes recalculées contre sommes préfixes — "
        "configuration, templating et validation",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "nested_pair_vs_hash",
        "pattern": "nested_pair_vs_hash",
        "description": "appariement quadratique sur paires — configuration, templating et "
        "validation",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_linear_scan",
        "pattern": "optimal_linear_scan",
        "description": "parcours linéaire unique déjà optimal — configuration, templating "
        "et validation",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(2082 * 1000003 + int(seed) * 1009 + n)
    field_lengths = [0 + rng.randrange(200 - 0) for _ in range(n)]
    rule_weights = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["server", "client", "auth", "cache", "db", "queue", "log", "net"]
    section_names = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    rule_ids = [
        rng.choice(field_lengths) if index % 3 else rng.randrange(0 - 5, 200 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (200 - 0) // 3)
    high_cut = max(2, 2 * (200 - 0) // 3) + 1
    length_cut = 0 + rng.randrange(low_cut, high_cut)
    schema_width = 3 + rng.randrange(5)
    top_rules = 4 + rng.randrange(5)
    max_depth = 18 + rng.randrange(3)
    severity_rate = 5 + rng.randrange(15)
    weight_factor = 2 + rng.randrange(7)
    sorted_lengths = sorted(field_lengths)
    hash_mod = 3 + rng.randrange(7)
    return {
        "field_lengths": field_lengths,
        "rule_weights": rule_weights,
        "section_names": section_names,
        "rule_ids": rule_ids,
        "length_cut": length_cut,
        "schema_width": schema_width,
        "top_rules": top_rules,
        "max_depth": max_depth,
        "severity_rate": severity_rate,
        "weight_factor": weight_factor,
        "sorted_lengths": sorted_lengths,
        "hash_mod": hash_mod,
    }


def solve_weighted_rule_score(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : score de règle pondéré par le poids de validation."""

    values = [int(value) for value in data["field_lengths"]]
    weights = [int(value) for value in data["rule_weights"]]
    cut = int(data["length_cut"])
    unit = max(1, int(data["weight_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_section_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des sections au-dessus du seuil."""

    labels = [str(value) for value in data["section_names"]]
    values = [int(value) for value in data["field_lengths"]]
    cut = int(data["length_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_schema_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de schéma sur les longueurs de champs."""

    values = [int(value) for value in data["field_lengths"]]
    width = int(data["schema_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_rule_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de règles et sévérité totale."""

    values = [int(value) for value in data["field_lengths"]]
    queries = [int(value) for value in data["rule_ids"]]
    cut = int(data["length_cut"])
    total = 0
    for value in values:
        if value >= cut:
            total += value
    counts: list[int] = []
    for query in queries:
        c = 0
        for value in values:
            if value <= query:
                c += 1
        counts.append(c)
    return {"total": total, "counts": counts}


REFERENCE_SOLVERS = {
    DUP_FAMILIES[0]: solve_weighted_rule_score,
    DUP_FAMILIES[1]: solve_section_tally,
    DUP_FAMILIES[2]: solve_schema_window_scan,
    DUP_FAMILIES[3]: solve_rule_rank_lookup,
}
