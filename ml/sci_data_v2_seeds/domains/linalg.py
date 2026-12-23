"""Domaine synthétique ``linalg`` : algèbre linéaire et matrices creuses."""

from __future__ import annotations

import random

DOMAIN = "linalg"
FIELDS = {
    "values": "matrix_norms",
    "weights": "sparsity_weights",
    "labels": "row_labels",
    "queries": "column_ids",
    "threshold": "norm_cut",
    "width": "tile_width",
    "top_k": "top_rows",
    "term": "power_steps",
    "rate": "damp_rate",
    "scale": "norm_factor",
    "ranked": "sorted_norms",
    "modulus": "block_mod",
}
KEY_WIDTH = 4
DUP_FAMILIES = ("weighted_inner", "row_tally", "tile_window_scan", "column_rank_lookup")
PERF_FAMILIES = (
    "window_scan_vs_prefix",
    "pop_front_vs_deque",
    "triple_nested_vs_residue_pairs",
    "optimal_linear_scan",
)
DUP_SPECS = (
    {
        "template_id": "weighted_inner",
        "kind": "weighted_sum",
        "description": "produit interne pondéré par la parcimonie",
    },
    {
        "template_id": "row_tally",
        "kind": "grouped_tally",
        "description": "agrégation des lignes au-dessus du seuil",
    },
    {
        "template_id": "tile_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de tuiles sur les normes",
    },
    {
        "template_id": "column_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de colonnes et norme totale",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "window_scan_vs_prefix",
        "pattern": "window_scan_vs_prefix",
        "description": "fenêtres glissantes recalculées contre sommes préfixes — algèbre "
        "linéaire et matrices creuses",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "pop_front_vs_deque",
        "pattern": "pop_front_vs_deque",
        "description": "consommation d'une file en tête de liste — algèbre linéaire et "
        "matrices creuses",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "triple_nested_vs_residue_pairs",
        "pattern": "triple_nested_vs_residue_pairs",
        "description": "comptage de triplets par triple boucle — algèbre linéaire et "
        "matrices creuses",
        "asymptotic_classes": {"suboptimal": "O(n^3)", "optimal": "O(n^2)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_linear_scan",
        "pattern": "optimal_linear_scan",
        "description": "parcours linéaire unique déjà optimal — algèbre linéaire et "
        "matrices creuses",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1786 * 1000003 + int(seed) * 1009 + n)
    matrix_norms = [0 + rng.randrange(1000 - 0) for _ in range(n)]
    sparsity_weights = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["ROW-0", "ROW-1", "ROW-2", "ROW-3", "ROW-4", "ROW-5", "ROW-6", "ROW-7"]
    row_labels = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    column_ids = [
        rng.choice(matrix_norms) if index % 3 else rng.randrange(0 - 5, 1000 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (1000 - 0) // 3)
    high_cut = max(2, 2 * (1000 - 0) // 3) + 1
    norm_cut = 0 + rng.randrange(low_cut, high_cut)
    tile_width = 3 + rng.randrange(5)
    top_rows = 4 + rng.randrange(5)
    power_steps = 18 + rng.randrange(3)
    damp_rate = 5 + rng.randrange(15)
    norm_factor = 2 + rng.randrange(7)
    sorted_norms = sorted(matrix_norms)
    block_mod = 3 + rng.randrange(7)
    return {
        "matrix_norms": matrix_norms,
        "sparsity_weights": sparsity_weights,
        "row_labels": row_labels,
        "column_ids": column_ids,
        "norm_cut": norm_cut,
        "tile_width": tile_width,
        "top_rows": top_rows,
        "power_steps": power_steps,
        "damp_rate": damp_rate,
        "norm_factor": norm_factor,
        "sorted_norms": sorted_norms,
        "block_mod": block_mod,
    }


def solve_weighted_inner(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : produit interne pondéré par la parcimonie."""

    values = [int(value) for value in data["matrix_norms"]]
    weights = [int(value) for value in data["sparsity_weights"]]
    cut = int(data["norm_cut"])
    unit = max(1, int(data["norm_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_row_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des lignes au-dessus du seuil."""

    labels = [str(value) for value in data["row_labels"]]
    values = [int(value) for value in data["matrix_norms"]]
    cut = int(data["norm_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_tile_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de tuiles sur les normes."""

    values = [int(value) for value in data["matrix_norms"]]
    width = int(data["tile_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_column_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de colonnes et norme totale."""

    values = [int(value) for value in data["matrix_norms"]]
    queries = [int(value) for value in data["column_ids"]]
    cut = int(data["norm_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_inner,
    DUP_FAMILIES[1]: solve_row_tally,
    DUP_FAMILIES[2]: solve_tile_window_scan,
    DUP_FAMILIES[3]: solve_column_rank_lookup,
}
