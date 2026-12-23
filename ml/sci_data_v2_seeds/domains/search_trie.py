"""Domaine synthétique ``search_trie`` : recherche, trie et autocomplétion."""

from __future__ import annotations

import random

DOMAIN = "search_trie"
FIELDS = {
    "values": "node_depths",
    "weights": "branch_counts",
    "labels": "prefixes",
    "queries": "query_prefixes",
    "threshold": "depth_cut",
    "width": "prefix_width",
    "top_k": "top_suffixes",
    "term": "max_depth",
    "rate": "prune_rate",
    "scale": "fanout_factor",
    "ranked": "sorted_depths",
    "modulus": "radix_mod",
}
KEY_WIDTH = 3
DUP_FAMILIES = ("weighted_trie_walk", "prefix_tally", "prefix_window_scan", "suffix_rank_lookup")
PERF_FAMILIES = (
    "pop_front_vs_deque",
    "manual_sort_vs_builtin",
    "linear_scan_vs_bisect",
    "optimal_constant_formula",
)
DUP_SPECS = (
    {
        "template_id": "weighted_trie_walk",
        "kind": "weighted_sum",
        "description": "parcours de trie pondéré par les branches",
    },
    {
        "template_id": "prefix_tally",
        "kind": "grouped_tally",
        "description": "agrégation des préfixes au-dessus du seuil",
    },
    {
        "template_id": "prefix_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de préfixes sur les profondeurs",
    },
    {
        "template_id": "suffix_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de requêtes et profondeur totale",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "pop_front_vs_deque",
        "pattern": "pop_front_vs_deque",
        "description": "consommation d'une file en tête de liste — recherche, trie et "
        "autocomplétion",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "manual_sort_vs_builtin",
        "pattern": "manual_sort_vs_builtin",
        "description": "tri par insertion en boucle — recherche, trie et autocomplétion",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "linear_scan_vs_bisect",
        "pattern": "linear_scan_vs_bisect",
        "description": "balayage linéaire par requête contre tri et recherche binaire — "
        "recherche, trie et autocomplétion",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_constant_formula",
        "pattern": "optimal_constant_formula",
        "description": "formule fermée déjà optimale en temps constant — recherche, trie "
        "et autocomplétion",
        "asymptotic_classes": {"suboptimal": "O(1)", "optimal": "O(1)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1897 * 1000003 + int(seed) * 1009 + n)
    node_depths = [0 + rng.randrange(100 - 0) for _ in range(n)]
    branch_counts = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["pre", "pro", "con", "com", "dis", "mis", "sub", "tri"]
    prefixes = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    query_prefixes = [
        rng.choice(node_depths) if index % 3 else rng.randrange(0 - 5, 100 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (100 - 0) // 3)
    high_cut = max(2, 2 * (100 - 0) // 3) + 1
    depth_cut = 0 + rng.randrange(low_cut, high_cut)
    prefix_width = 3 + rng.randrange(5)
    top_suffixes = 4 + rng.randrange(5)
    max_depth = 18 + rng.randrange(3)
    prune_rate = 5 + rng.randrange(15)
    fanout_factor = 2 + rng.randrange(7)
    sorted_depths = sorted(node_depths)
    radix_mod = 3 + rng.randrange(7)
    return {
        "node_depths": node_depths,
        "branch_counts": branch_counts,
        "prefixes": prefixes,
        "query_prefixes": query_prefixes,
        "depth_cut": depth_cut,
        "prefix_width": prefix_width,
        "top_suffixes": top_suffixes,
        "max_depth": max_depth,
        "prune_rate": prune_rate,
        "fanout_factor": fanout_factor,
        "sorted_depths": sorted_depths,
        "radix_mod": radix_mod,
    }


def solve_weighted_trie_walk(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : parcours de trie pondéré par les branches."""

    values = [int(value) for value in data["node_depths"]]
    weights = [int(value) for value in data["branch_counts"]]
    cut = int(data["depth_cut"])
    unit = max(1, int(data["fanout_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_prefix_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des préfixes au-dessus du seuil."""

    labels = [str(value) for value in data["prefixes"]]
    values = [int(value) for value in data["node_depths"]]
    cut = int(data["depth_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_prefix_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de préfixes sur les profondeurs."""

    values = [int(value) for value in data["node_depths"]]
    width = int(data["prefix_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_suffix_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de requêtes et profondeur totale."""

    values = [int(value) for value in data["node_depths"]]
    queries = [int(value) for value in data["query_prefixes"]]
    cut = int(data["depth_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_trie_walk,
    DUP_FAMILIES[1]: solve_prefix_tally,
    DUP_FAMILIES[2]: solve_prefix_window_scan,
    DUP_FAMILIES[3]: solve_suffix_rank_lookup,
}
