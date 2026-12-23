"""Domaine synthétique ``sql_etl`` : moteur de requêtes et ETL par lots."""

from __future__ import annotations

import random

DOMAIN = "sql_etl"
FIELDS = {
    "values": "row_counts",
    "weights": "selectivity",
    "labels": "table_names",
    "queries": "key_ranges",
    "threshold": "filter_cut",
    "width": "batch_window",
    "top_k": "top_tables",
    "term": "join_depth",
    "rate": "select_rate",
    "scale": "page_factor",
    "ranked": "sorted_counts",
    "modulus": "shard_mod",
}
KEY_WIDTH = 4
DUP_FAMILIES = ("weighted_scan_cost", "table_tally", "batch_window_scan", "key_range_rank_lookup")
PERF_FAMILIES = (
    "naive_recurrence_vs_iterative",
    "materialize_sum_vs_stream",
    "membership_list_vs_set",
    "optimal_constant_formula",
)
DUP_SPECS = (
    {
        "template_id": "weighted_scan_cost",
        "kind": "weighted_sum",
        "description": "coût de scan pondéré par la sélectivité",
    },
    {
        "template_id": "table_tally",
        "kind": "grouped_tally",
        "description": "agrégation des tables au-dessus du filtre",
    },
    {
        "template_id": "batch_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de lots sur les compteurs de lignes",
    },
    {
        "template_id": "key_range_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de plages de clés et volume total",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "naive_recurrence_vs_iterative",
        "pattern": "naive_recurrence_vs_iterative",
        "description": "récurrence exponentielle sans mémoïsation — moteur de requêtes et "
        "ETL par lots",
        "asymptotic_classes": {"suboptimal": "O(2^n)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "materialize_sum_vs_stream",
        "pattern": "materialize_sum_vs_stream",
        "description": "matérialisation de liste intermédiaire pour une somme — moteur de "
        "requêtes et ETL par lots",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "ram",
    },
    {
        "scenario_id": "membership_list_vs_set",
        "pattern": "membership_list_vs_set",
        "description": "recherche d'appartenance répétée dans une liste — moteur de "
        "requêtes et ETL par lots",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_constant_formula",
        "pattern": "optimal_constant_formula",
        "description": "formule fermée déjà optimale en temps constant — moteur de "
        "requêtes et ETL par lots",
        "asymptotic_classes": {"suboptimal": "O(1)", "optimal": "O(1)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1157 * 1000003 + int(seed) * 1009 + n)
    row_counts = [0 + rng.randrange(1000 - 0) for _ in range(n)]
    selectivity = [1 + rng.randrange(12) for _ in range(n)]
    vocab = [
        "orders",
        "users",
        "events",
        "products",
        "invoices",
        "shipments",
        "refunds",
        "sessions",
    ]
    table_names = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    key_ranges = [
        rng.choice(row_counts) if index % 3 else rng.randrange(0 - 5, 1000 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (1000 - 0) // 3)
    high_cut = max(2, 2 * (1000 - 0) // 3) + 1
    filter_cut = 0 + rng.randrange(low_cut, high_cut)
    batch_window = 3 + rng.randrange(5)
    top_tables = 4 + rng.randrange(5)
    join_depth = 18 + rng.randrange(3)
    select_rate = 5 + rng.randrange(15)
    page_factor = 2 + rng.randrange(7)
    sorted_counts = sorted(row_counts)
    shard_mod = 3 + rng.randrange(7)
    return {
        "row_counts": row_counts,
        "selectivity": selectivity,
        "table_names": table_names,
        "key_ranges": key_ranges,
        "filter_cut": filter_cut,
        "batch_window": batch_window,
        "top_tables": top_tables,
        "join_depth": join_depth,
        "select_rate": select_rate,
        "page_factor": page_factor,
        "sorted_counts": sorted_counts,
        "shard_mod": shard_mod,
    }


def solve_weighted_scan_cost(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : coût de scan pondéré par la sélectivité."""

    values = [int(value) for value in data["row_counts"]]
    weights = [int(value) for value in data["selectivity"]]
    cut = int(data["filter_cut"])
    unit = max(1, int(data["page_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_table_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des tables au-dessus du filtre."""

    labels = [str(value) for value in data["table_names"]]
    values = [int(value) for value in data["row_counts"]]
    cut = int(data["filter_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_batch_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de lots sur les compteurs de lignes."""

    values = [int(value) for value in data["row_counts"]]
    width = int(data["batch_window"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_key_range_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de plages de clés et volume total."""

    values = [int(value) for value in data["row_counts"]]
    queries = [int(value) for value in data["key_ranges"]]
    cut = int(data["filter_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_scan_cost,
    DUP_FAMILIES[1]: solve_table_tally,
    DUP_FAMILIES[2]: solve_batch_window_scan,
    DUP_FAMILIES[3]: solve_key_range_rank_lookup,
}
