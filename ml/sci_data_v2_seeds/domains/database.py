"""Domaine synthétique ``database`` : bases de données, B-tree et WAL."""

from __future__ import annotations

import random

DOMAIN = "database"
FIELDS = {
    "values": "page_ids",
    "weights": "dirty_weights",
    "labels": "table_pages",
    "queries": "lookup_keys",
    "threshold": "page_cut",
    "width": "wal_width",
    "top_k": "top_pages",
    "term": "checkpoint_interval",
    "rate": "fill_rate",
    "scale": "page_factor",
    "ranked": "sorted_pages",
    "modulus": "hash_mod",
}
KEY_WIDTH = 4
DUP_FAMILIES = ("weighted_page_cost", "page_tally", "wal_window_scan", "page_rank_lookup")
PERF_FAMILIES = (
    "materialize_any_vs_shortcircuit",
    "membership_list_vs_set",
    "naive_recurrence_vs_iterative",
    "optimal_bisect_index",
)
DUP_SPECS = (
    {
        "template_id": "weighted_page_cost",
        "kind": "weighted_sum",
        "description": "coût de page pondéré par le facteur dirty",
    },
    {
        "template_id": "page_tally",
        "kind": "grouped_tally",
        "description": "agrégation des pages au-dessus du seuil",
    },
    {
        "template_id": "wal_window_scan",
        "kind": "window_scan",
        "description": "fenêtres WAL sur les identifiants de page",
    },
    {
        "template_id": "page_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de clés et volume de pages",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "materialize_any_vs_shortcircuit",
        "pattern": "materialize_any_vs_shortcircuit",
        "description": "matérialisation avant any et court-circuit — bases de données, "
        "B-tree et WAL",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "ram",
    },
    {
        "scenario_id": "membership_list_vs_set",
        "pattern": "membership_list_vs_set",
        "description": "recherche d'appartenance répétée dans une liste — bases de "
        "données, B-tree et WAL",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "naive_recurrence_vs_iterative",
        "pattern": "naive_recurrence_vs_iterative",
        "description": "récurrence exponentielle sans mémoïsation — bases de données, "
        "B-tree et WAL",
        "asymptotic_classes": {"suboptimal": "O(2^n)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_bisect_index",
        "pattern": "optimal_bisect_index",
        "description": "recherche binaire sur index trié déjà optimale — bases de données, "
        "B-tree et WAL",
        "asymptotic_classes": {"suboptimal": "O(log n)", "optimal": "O(log n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1712 * 1000003 + int(seed) * 1009 + n)
    page_ids = [1 + rng.randrange(5000 - 1) for _ in range(n)]
    dirty_weights = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["PAGE-0", "PAGE-1", "PAGE-2", "PAGE-3", "PAGE-4", "PAGE-5", "PAGE-6", "PAGE-7"]
    table_pages = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    lookup_keys = [
        rng.choice(page_ids) if index % 3 else rng.randrange(1 - 5, 5000 + 5) for index in range(qn)
    ]
    low_cut = max(1, (5000 - 1) // 3)
    high_cut = max(2, 2 * (5000 - 1) // 3) + 1
    page_cut = 1 + rng.randrange(low_cut, high_cut)
    wal_width = 3 + rng.randrange(5)
    top_pages = 4 + rng.randrange(5)
    checkpoint_interval = 18 + rng.randrange(3)
    fill_rate = 5 + rng.randrange(15)
    page_factor = 2 + rng.randrange(7)
    sorted_pages = sorted(page_ids)
    hash_mod = 3 + rng.randrange(7)
    return {
        "page_ids": page_ids,
        "dirty_weights": dirty_weights,
        "table_pages": table_pages,
        "lookup_keys": lookup_keys,
        "page_cut": page_cut,
        "wal_width": wal_width,
        "top_pages": top_pages,
        "checkpoint_interval": checkpoint_interval,
        "fill_rate": fill_rate,
        "page_factor": page_factor,
        "sorted_pages": sorted_pages,
        "hash_mod": hash_mod,
    }


def solve_weighted_page_cost(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : coût de page pondéré par le facteur dirty."""

    values = [int(value) for value in data["page_ids"]]
    weights = [int(value) for value in data["dirty_weights"]]
    cut = int(data["page_cut"])
    unit = max(1, int(data["page_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_page_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des pages au-dessus du seuil."""

    labels = [str(value) for value in data["table_pages"]]
    values = [int(value) for value in data["page_ids"]]
    cut = int(data["page_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_wal_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres WAL sur les identifiants de page."""

    values = [int(value) for value in data["page_ids"]]
    width = int(data["wal_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_page_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de clés et volume de pages."""

    values = [int(value) for value in data["page_ids"]]
    queries = [int(value) for value in data["lookup_keys"]]
    cut = int(data["page_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_page_cost,
    DUP_FAMILIES[1]: solve_page_tally,
    DUP_FAMILIES[2]: solve_wal_window_scan,
    DUP_FAMILIES[3]: solve_page_rank_lookup,
}
