"""Domaine synthétique ``caching`` : caches LRU, Bloom et index mémoire."""

from __future__ import annotations

import random

DOMAIN = "caching"
FIELDS = {
    "values": "access_counts",
    "weights": "entry_sizes",
    "labels": "cache_keys",
    "queries": "lookup_keys",
    "threshold": "count_cut",
    "width": "probe_width",
    "top_k": "top_entries",
    "term": "ttl_steps",
    "rate": "hit_rate",
    "scale": "capacity_factor",
    "ranked": "sorted_counts",
    "modulus": "eviction_mod",
}
KEY_WIDTH = 4
DUP_FAMILIES = ("weighted_frequency", "key_tally", "probe_window_scan", "key_rank_lookup")
PERF_FAMILIES = (
    "membership_list_vs_set",
    "nested_pair_vs_hash",
    "materialize_sum_vs_stream",
    "optimal_bisect_index",
)
DUP_SPECS = (
    {
        "template_id": "weighted_frequency",
        "kind": "weighted_sum",
        "description": "fréquence pondérée par la taille d'entrée",
    },
    {
        "template_id": "key_tally",
        "kind": "grouped_tally",
        "description": "agrégation des clés au-dessus du seuil",
    },
    {
        "template_id": "probe_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de sondage sur les compteurs d'accès",
    },
    {
        "template_id": "key_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de clés consultées et total filtré",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "membership_list_vs_set",
        "pattern": "membership_list_vs_set",
        "description": "recherche d'appartenance répétée dans une liste — caches LRU, "
        "Bloom et index mémoire",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "nested_pair_vs_hash",
        "pattern": "nested_pair_vs_hash",
        "description": "appariement quadratique sur paires — caches LRU, Bloom et index mémoire",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "materialize_sum_vs_stream",
        "pattern": "materialize_sum_vs_stream",
        "description": "matérialisation de liste intermédiaire pour une somme — caches "
        "LRU, Bloom et index mémoire",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "ram",
    },
    {
        "scenario_id": "optimal_bisect_index",
        "pattern": "optimal_bisect_index",
        "description": "recherche binaire sur index trié déjà optimale — caches LRU, Bloom "
        "et index mémoire",
        "asymptotic_classes": {"suboptimal": "O(log n)", "optimal": "O(log n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1416 * 1000003 + int(seed) * 1009 + n)
    access_counts = [0 + rng.randrange(500 - 0) for _ in range(n)]
    entry_sizes = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["user:", "item:", "page:", "cart:", "sess:", "conf:", "feed:", "rate:"]
    cache_keys = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    lookup_keys = [
        rng.choice(access_counts) if index % 3 else rng.randrange(0 - 5, 500 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (500 - 0) // 3)
    high_cut = max(2, 2 * (500 - 0) // 3) + 1
    count_cut = 0 + rng.randrange(low_cut, high_cut)
    probe_width = 3 + rng.randrange(5)
    top_entries = 4 + rng.randrange(5)
    ttl_steps = 18 + rng.randrange(3)
    hit_rate = 5 + rng.randrange(15)
    capacity_factor = 2 + rng.randrange(7)
    sorted_counts = sorted(access_counts)
    eviction_mod = 3 + rng.randrange(7)
    return {
        "access_counts": access_counts,
        "entry_sizes": entry_sizes,
        "cache_keys": cache_keys,
        "lookup_keys": lookup_keys,
        "count_cut": count_cut,
        "probe_width": probe_width,
        "top_entries": top_entries,
        "ttl_steps": ttl_steps,
        "hit_rate": hit_rate,
        "capacity_factor": capacity_factor,
        "sorted_counts": sorted_counts,
        "eviction_mod": eviction_mod,
    }


def solve_weighted_frequency(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : fréquence pondérée par la taille d'entrée."""

    values = [int(value) for value in data["access_counts"]]
    weights = [int(value) for value in data["entry_sizes"]]
    cut = int(data["count_cut"])
    unit = max(1, int(data["capacity_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_key_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des clés au-dessus du seuil."""

    labels = [str(value) for value in data["cache_keys"]]
    values = [int(value) for value in data["access_counts"]]
    cut = int(data["count_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_probe_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de sondage sur les compteurs d'accès."""

    values = [int(value) for value in data["access_counts"]]
    width = int(data["probe_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_key_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de clés consultées et total filtré."""

    values = [int(value) for value in data["access_counts"]]
    queries = [int(value) for value in data["lookup_keys"]]
    cut = int(data["count_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_frequency,
    DUP_FAMILIES[1]: solve_key_tally,
    DUP_FAMILIES[2]: solve_probe_window_scan,
    DUP_FAMILIES[3]: solve_key_rank_lookup,
}
