"""Domaine synthétique ``graphs`` : graphes et routage de plus court chemin."""

from __future__ import annotations

import random

DOMAIN = "graphs"
FIELDS = {
    "values": "edge_weights",
    "weights": "capacities",
    "labels": "edge_names",
    "queries": "source_nodes",
    "threshold": "weight_cut",
    "width": "path_width",
    "top_k": "top_neighbors",
    "term": "hops",
    "rate": "damping_rate",
    "scale": "distance_factor",
    "ranked": "sorted_weights",
    "modulus": "cycle_mod",
}
KEY_WIDTH = 3
DUP_FAMILIES = ("weighted_route_cost", "edge_tally", "path_window_scan", "node_rank_lookup")
PERF_FAMILIES = (
    "triple_nested_vs_residue_pairs",
    "linear_scan_vs_bisect",
    "pop_front_vs_deque",
    "optimal_sort_topk",
)
DUP_SPECS = (
    {
        "template_id": "weighted_route_cost",
        "kind": "weighted_sum",
        "description": "coût d'arête pondéré par la capacité",
    },
    {
        "template_id": "edge_tally",
        "kind": "grouped_tally",
        "description": "agrégation des arêtes au-dessus du seuil",
    },
    {
        "template_id": "path_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de chemins sur les poids d'arêtes",
    },
    {
        "template_id": "node_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de nœuds sources et poids total",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "triple_nested_vs_residue_pairs",
        "pattern": "triple_nested_vs_residue_pairs",
        "description": "comptage de triplets par triple boucle — graphes et routage de "
        "plus court chemin",
        "asymptotic_classes": {"suboptimal": "O(n^3)", "optimal": "O(n^2)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "linear_scan_vs_bisect",
        "pattern": "linear_scan_vs_bisect",
        "description": "balayage linéaire par requête contre tri et recherche binaire — "
        "graphes et routage de plus court chemin",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "pop_front_vs_deque",
        "pattern": "pop_front_vs_deque",
        "description": "consommation d'une file en tête de liste — graphes et routage de "
        "plus court chemin",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_sort_topk",
        "pattern": "optimal_sort_topk",
        "description": "tri unique puis somme du top-k déjà optimal — graphes et routage "
        "de plus court chemin",
        "asymptotic_classes": {"suboptimal": "O(n log n)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1231 * 1000003 + int(seed) * 1009 + n)
    edge_weights = [1 + rng.randrange(500 - 1) for _ in range(n)]
    capacities = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["A->B", "B->C", "C->D", "D->E", "E->F", "F->G", "G->H", "H->A"]
    edge_names = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    source_nodes = [
        rng.choice(edge_weights) if index % 3 else rng.randrange(1 - 5, 500 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (500 - 1) // 3)
    high_cut = max(2, 2 * (500 - 1) // 3) + 1
    weight_cut = 1 + rng.randrange(low_cut, high_cut)
    path_width = 3 + rng.randrange(5)
    top_neighbors = 4 + rng.randrange(5)
    hops = 18 + rng.randrange(3)
    damping_rate = 5 + rng.randrange(15)
    distance_factor = 2 + rng.randrange(7)
    sorted_weights = sorted(edge_weights)
    cycle_mod = 3 + rng.randrange(7)
    return {
        "edge_weights": edge_weights,
        "capacities": capacities,
        "edge_names": edge_names,
        "source_nodes": source_nodes,
        "weight_cut": weight_cut,
        "path_width": path_width,
        "top_neighbors": top_neighbors,
        "hops": hops,
        "damping_rate": damping_rate,
        "distance_factor": distance_factor,
        "sorted_weights": sorted_weights,
        "cycle_mod": cycle_mod,
    }


def solve_weighted_route_cost(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : coût d'arête pondéré par la capacité."""

    values = [int(value) for value in data["edge_weights"]]
    weights = [int(value) for value in data["capacities"]]
    cut = int(data["weight_cut"])
    unit = max(1, int(data["distance_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_edge_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des arêtes au-dessus du seuil."""

    labels = [str(value) for value in data["edge_names"]]
    values = [int(value) for value in data["edge_weights"]]
    cut = int(data["weight_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_path_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de chemins sur les poids d'arêtes."""

    values = [int(value) for value in data["edge_weights"]]
    width = int(data["path_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_node_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de nœuds sources et poids total."""

    values = [int(value) for value in data["edge_weights"]]
    queries = [int(value) for value in data["source_nodes"]]
    cut = int(data["weight_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_route_cost,
    DUP_FAMILIES[1]: solve_edge_tally,
    DUP_FAMILIES[2]: solve_path_window_scan,
    DUP_FAMILIES[3]: solve_node_rank_lookup,
}
