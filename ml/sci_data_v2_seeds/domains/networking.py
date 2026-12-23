"""Domaine synthétique ``networking`` : réseau HTTP et limitation de débit."""

from __future__ import annotations

import random

DOMAIN = "networking"
FIELDS = {
    "values": "packet_sizes",
    "weights": "retry_costs",
    "labels": "header_keys",
    "queries": "request_ids",
    "threshold": "size_cut",
    "width": "rate_window",
    "top_k": "top_routes",
    "term": "retry_depth",
    "rate": "limit_rate",
    "scale": "burst_factor",
    "ranked": "sorted_sizes",
    "modulus": "bucket_mod",
}
KEY_WIDTH = 4
DUP_FAMILIES = ("weighted_bandwidth", "header_tally", "rate_window_scan", "request_rank_lookup")
PERF_FAMILIES = (
    "materialize_sum_vs_stream",
    "window_scan_vs_prefix",
    "nested_pair_vs_hash",
    "optimal_bisect_index",
)
DUP_SPECS = (
    {
        "template_id": "weighted_bandwidth",
        "kind": "weighted_sum",
        "description": "bande passante pondérée par le coût de retry",
    },
    {
        "template_id": "header_tally",
        "kind": "grouped_tally",
        "description": "comptage des en-têtes au-dessus du seuil",
    },
    {
        "template_id": "rate_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de débit sur les tailles de paquets",
    },
    {
        "template_id": "request_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de requêtes et volume total",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "materialize_sum_vs_stream",
        "pattern": "materialize_sum_vs_stream",
        "description": "matérialisation de liste intermédiaire pour une somme — réseau "
        "HTTP et limitation de débit",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "ram",
    },
    {
        "scenario_id": "window_scan_vs_prefix",
        "pattern": "window_scan_vs_prefix",
        "description": "fenêtres glissantes recalculées contre sommes préfixes — réseau "
        "HTTP et limitation de débit",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "nested_pair_vs_hash",
        "pattern": "nested_pair_vs_hash",
        "description": "appariement quadratique sur paires — réseau HTTP et limitation de débit",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_bisect_index",
        "pattern": "optimal_bisect_index",
        "description": "recherche binaire sur index trié déjà optimale — réseau HTTP et "
        "limitation de débit",
        "asymptotic_classes": {"suboptimal": "O(log n)", "optimal": "O(log n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1268 * 1000003 + int(seed) * 1009 + n)
    packet_sizes = [20 + rng.randrange(2000 - 20) for _ in range(n)]
    retry_costs = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["HOST", "PATH", "METHOD", "ACCEPT", "COOKIE", "AGENT", "REFERER", "LENGTH"]
    header_keys = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    request_ids = [
        rng.choice(packet_sizes) if index % 3 else rng.randrange(20 - 5, 2000 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (2000 - 20) // 3)
    high_cut = max(2, 2 * (2000 - 20) // 3) + 1
    size_cut = 20 + rng.randrange(low_cut, high_cut)
    rate_window = 3 + rng.randrange(5)
    top_routes = 4 + rng.randrange(5)
    retry_depth = 18 + rng.randrange(3)
    limit_rate = 5 + rng.randrange(15)
    burst_factor = 2 + rng.randrange(7)
    sorted_sizes = sorted(packet_sizes)
    bucket_mod = 3 + rng.randrange(7)
    return {
        "packet_sizes": packet_sizes,
        "retry_costs": retry_costs,
        "header_keys": header_keys,
        "request_ids": request_ids,
        "size_cut": size_cut,
        "rate_window": rate_window,
        "top_routes": top_routes,
        "retry_depth": retry_depth,
        "limit_rate": limit_rate,
        "burst_factor": burst_factor,
        "sorted_sizes": sorted_sizes,
        "bucket_mod": bucket_mod,
    }


def solve_weighted_bandwidth(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : bande passante pondérée par le coût de retry."""

    values = [int(value) for value in data["packet_sizes"]]
    weights = [int(value) for value in data["retry_costs"]]
    cut = int(data["size_cut"])
    unit = max(1, int(data["burst_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_header_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : comptage des en-têtes au-dessus du seuil."""

    labels = [str(value) for value in data["header_keys"]]
    values = [int(value) for value in data["packet_sizes"]]
    cut = int(data["size_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_rate_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de débit sur les tailles de paquets."""

    values = [int(value) for value in data["packet_sizes"]]
    width = int(data["rate_window"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_request_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de requêtes et volume total."""

    values = [int(value) for value in data["packet_sizes"]]
    queries = [int(value) for value in data["request_ids"]]
    cut = int(data["size_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_bandwidth,
    DUP_FAMILIES[1]: solve_header_tally,
    DUP_FAMILIES[2]: solve_rate_window_scan,
    DUP_FAMILIES[3]: solve_request_rank_lookup,
}
