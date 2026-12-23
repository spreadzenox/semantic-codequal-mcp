"""Domaine synthétique ``logistics`` : logistique, bin-packing et tournées."""

from __future__ import annotations

import random

DOMAIN = "logistics"
FIELDS = {
    "values": "distances",
    "weights": "parcel_loads",
    "labels": "route_codes",
    "queries": "depot_ids",
    "threshold": "distance_cut",
    "width": "leg_width",
    "top_k": "top_routes",
    "term": "hub_hops",
    "rate": "fuel_rate",
    "scale": "weight_factor",
    "ranked": "sorted_distances",
    "modulus": "route_mod",
}
KEY_WIDTH = 4
DUP_FAMILIES = ("weighted_route_load", "route_tally", "leg_window_scan", "depot_rank_lookup")
PERF_FAMILIES = (
    "naive_recurrence_vs_iterative",
    "materialize_sum_vs_stream",
    "membership_list_vs_set",
    "optimal_bisect_index",
)
DUP_SPECS = (
    {
        "template_id": "weighted_route_load",
        "kind": "weighted_sum",
        "description": "charge de tournée pondérée par la distance",
    },
    {
        "template_id": "route_tally",
        "kind": "grouped_tally",
        "description": "agrégation des routes au-dessus du seuil",
    },
    {
        "template_id": "leg_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de tronçons sur les distances",
    },
    {
        "template_id": "depot_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de dépôts et distance totale",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "naive_recurrence_vs_iterative",
        "pattern": "naive_recurrence_vs_iterative",
        "description": "récurrence exponentielle sans mémoïsation — logistique, "
        "bin-packing et tournées",
        "asymptotic_classes": {"suboptimal": "O(2^n)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "materialize_sum_vs_stream",
        "pattern": "materialize_sum_vs_stream",
        "description": "matérialisation de liste intermédiaire pour une somme — "
        "logistique, bin-packing et tournées",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "ram",
    },
    {
        "scenario_id": "membership_list_vs_set",
        "pattern": "membership_list_vs_set",
        "description": "recherche d'appartenance répétée dans une liste — logistique, "
        "bin-packing et tournées",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_bisect_index",
        "pattern": "optimal_bisect_index",
        "description": "recherche binaire sur index trié déjà optimale — logistique, "
        "bin-packing et tournées",
        "asymptotic_classes": {"suboptimal": "O(log n)", "optimal": "O(log n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1564 * 1000003 + int(seed) * 1009 + n)
    distances = [1 + rng.randrange(900 - 1) for _ in range(n)]
    parcel_loads = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["DEPOT", "HUB-A", "HUB-B", "HUB-C", "ZONE-1", "ZONE-2", "ZONE-3", "ZONE-4"]
    route_codes = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    depot_ids = [
        rng.choice(distances) if index % 3 else rng.randrange(1 - 5, 900 + 5) for index in range(qn)
    ]
    low_cut = max(1, (900 - 1) // 3)
    high_cut = max(2, 2 * (900 - 1) // 3) + 1
    distance_cut = 1 + rng.randrange(low_cut, high_cut)
    leg_width = 3 + rng.randrange(5)
    top_routes = 4 + rng.randrange(5)
    hub_hops = 18 + rng.randrange(3)
    fuel_rate = 5 + rng.randrange(15)
    weight_factor = 2 + rng.randrange(7)
    sorted_distances = sorted(distances)
    route_mod = 3 + rng.randrange(7)
    return {
        "distances": distances,
        "parcel_loads": parcel_loads,
        "route_codes": route_codes,
        "depot_ids": depot_ids,
        "distance_cut": distance_cut,
        "leg_width": leg_width,
        "top_routes": top_routes,
        "hub_hops": hub_hops,
        "fuel_rate": fuel_rate,
        "weight_factor": weight_factor,
        "sorted_distances": sorted_distances,
        "route_mod": route_mod,
    }


def solve_weighted_route_load(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : charge de tournée pondérée par la distance."""

    values = [int(value) for value in data["distances"]]
    weights = [int(value) for value in data["parcel_loads"]]
    cut = int(data["distance_cut"])
    unit = max(1, int(data["weight_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_route_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des routes au-dessus du seuil."""

    labels = [str(value) for value in data["route_codes"]]
    values = [int(value) for value in data["distances"]]
    cut = int(data["distance_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_leg_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de tronçons sur les distances."""

    values = [int(value) for value in data["distances"]]
    width = int(data["leg_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_depot_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de dépôts et distance totale."""

    values = [int(value) for value in data["distances"]]
    queries = [int(value) for value in data["depot_ids"]]
    cut = int(data["distance_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_route_load,
    DUP_FAMILIES[1]: solve_route_tally,
    DUP_FAMILIES[2]: solve_leg_window_scan,
    DUP_FAMILIES[3]: solve_depot_rank_lookup,
}
