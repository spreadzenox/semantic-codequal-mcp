"""Domaine synthétique ``geometry`` : géométrie computationnelle et GIS."""

from __future__ import annotations

import random

DOMAIN = "geometry"
FIELDS = {
    "values": "x_coords",
    "weights": "y_coords",
    "labels": "polygon_ids",
    "queries": "query_x",
    "threshold": "axis_cut",
    "width": "sweep_width",
    "top_k": "top_vertices",
    "term": "bezier_depth",
    "rate": "slope_rate",
    "scale": "grid_factor",
    "ranked": "sorted_x",
    "modulus": "cross_mod",
}
KEY_WIDTH = 4
DUP_FAMILIES = ("weighted_moment", "polygon_tally", "sweep_window_scan", "x_rank_lookup")
PERF_FAMILIES = (
    "linear_scan_vs_bisect",
    "string_concat_vs_join",
    "manual_sort_vs_builtin",
    "optimal_linear_scan",
)
DUP_SPECS = (
    {
        "template_id": "weighted_moment",
        "kind": "weighted_sum",
        "description": "moment pondéré par les coordonnées y",
    },
    {
        "template_id": "polygon_tally",
        "kind": "grouped_tally",
        "description": "agrégation des polygones au-dessus de l'axe",
    },
    {
        "template_id": "sweep_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de balayage sur les abscisses",
    },
    {
        "template_id": "x_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de requêtes et somme au-dessus du seuil",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "linear_scan_vs_bisect",
        "pattern": "linear_scan_vs_bisect",
        "description": "balayage linéaire par requête contre tri et recherche binaire — "
        "géométrie computationnelle et GIS",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "string_concat_vs_join",
        "pattern": "string_concat_vs_join",
        "description": "concaténation incrémentale de chaînes — géométrie computationnelle et GIS",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "manual_sort_vs_builtin",
        "pattern": "manual_sort_vs_builtin",
        "description": "tri par insertion en boucle — géométrie computationnelle et GIS",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_linear_scan",
        "pattern": "optimal_linear_scan",
        "description": "parcours linéaire unique déjà optimal — géométrie computationnelle et GIS",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1342 * 1000003 + int(seed) * 1009 + n)
    x_coords = [0 + rng.randrange(1000 - 0) for _ in range(n)]
    y_coords = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["TRI", "QUAD", "HEX", "PENT", "POLY", "RECT", "LINE", "ARC"]
    polygon_ids = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    query_x = [
        rng.choice(x_coords) if index % 3 else rng.randrange(0 - 5, 1000 + 5) for index in range(qn)
    ]
    low_cut = max(1, (1000 - 0) // 3)
    high_cut = max(2, 2 * (1000 - 0) // 3) + 1
    axis_cut = 0 + rng.randrange(low_cut, high_cut)
    sweep_width = 3 + rng.randrange(5)
    top_vertices = 4 + rng.randrange(5)
    bezier_depth = 18 + rng.randrange(3)
    slope_rate = 5 + rng.randrange(15)
    grid_factor = 2 + rng.randrange(7)
    sorted_x = sorted(x_coords)
    cross_mod = 3 + rng.randrange(7)
    return {
        "x_coords": x_coords,
        "y_coords": y_coords,
        "polygon_ids": polygon_ids,
        "query_x": query_x,
        "axis_cut": axis_cut,
        "sweep_width": sweep_width,
        "top_vertices": top_vertices,
        "bezier_depth": bezier_depth,
        "slope_rate": slope_rate,
        "grid_factor": grid_factor,
        "sorted_x": sorted_x,
        "cross_mod": cross_mod,
    }


def solve_weighted_moment(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : moment pondéré par les coordonnées y."""

    values = [int(value) for value in data["x_coords"]]
    weights = [int(value) for value in data["y_coords"]]
    cut = int(data["axis_cut"])
    unit = max(1, int(data["grid_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_polygon_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des polygones au-dessus de l'axe."""

    labels = [str(value) for value in data["polygon_ids"]]
    values = [int(value) for value in data["x_coords"]]
    cut = int(data["axis_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_sweep_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de balayage sur les abscisses."""

    values = [int(value) for value in data["x_coords"]]
    width = int(data["sweep_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_x_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de requêtes et somme au-dessus du seuil."""

    values = [int(value) for value in data["x_coords"]]
    queries = [int(value) for value in data["query_x"]]
    cut = int(data["axis_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_moment,
    DUP_FAMILIES[1]: solve_polygon_tally,
    DUP_FAMILIES[2]: solve_sweep_window_scan,
    DUP_FAMILIES[3]: solve_x_rank_lookup,
}
