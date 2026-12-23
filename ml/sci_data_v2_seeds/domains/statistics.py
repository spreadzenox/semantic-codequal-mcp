"""Domaine synthétique ``statistics`` : statistiques et méthodes Monte-Carlo."""

from __future__ import annotations

import random

DOMAIN = "statistics"
FIELDS = {
    "values": "samples",
    "weights": "likelihood_weights",
    "labels": "strata",
    "queries": "quantile_ids",
    "threshold": "sample_cut",
    "width": "batch_width",
    "top_k": "top_samples",
    "term": "resamples",
    "rate": "prior_rate",
    "scale": "scale_factor",
    "ranked": "sorted_samples",
    "modulus": "bin_mod",
}
KEY_WIDTH = 2
DUP_FAMILIES = ("weighted_moment", "strata_tally", "batch_window_scan", "quantile_rank_lookup")
PERF_FAMILIES = (
    "membership_list_vs_set",
    "nested_pair_vs_hash",
    "materialize_sum_vs_stream",
    "optimal_sort_topk",
)
DUP_SPECS = (
    {
        "template_id": "weighted_moment",
        "kind": "weighted_sum",
        "description": "moment pondéré par la vraisemblance",
    },
    {
        "template_id": "strata_tally",
        "kind": "grouped_tally",
        "description": "agrégation des strates au-dessus du seuil",
    },
    {
        "template_id": "batch_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de lots sur les échantillons",
    },
    {
        "template_id": "quantile_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de quantiles et somme filtrée",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "membership_list_vs_set",
        "pattern": "membership_list_vs_set",
        "description": "recherche d'appartenance répétée dans une liste — statistiques et "
        "méthodes Monte-Carlo",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "nested_pair_vs_hash",
        "pattern": "nested_pair_vs_hash",
        "description": "appariement quadratique sur paires — statistiques et méthodes Monte-Carlo",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "materialize_sum_vs_stream",
        "pattern": "materialize_sum_vs_stream",
        "description": "matérialisation de liste intermédiaire pour une somme — "
        "statistiques et méthodes Monte-Carlo",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "ram",
    },
    {
        "scenario_id": "optimal_sort_topk",
        "pattern": "optimal_sort_topk",
        "description": "tri unique puis somme du top-k déjà optimal — statistiques et "
        "méthodes Monte-Carlo",
        "asymptotic_classes": {"suboptimal": "O(n log n)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1823 * 1000003 + int(seed) * 1009 + n)
    samples = [0 + rng.randrange(500 - 0) for _ in range(n)]
    likelihood_weights = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["S1", "S2", "S3", "S4", "S5", "S6", "S7", "S8"]
    strata = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    quantile_ids = [
        rng.choice(samples) if index % 3 else rng.randrange(0 - 5, 500 + 5) for index in range(qn)
    ]
    low_cut = max(1, (500 - 0) // 3)
    high_cut = max(2, 2 * (500 - 0) // 3) + 1
    sample_cut = 0 + rng.randrange(low_cut, high_cut)
    batch_width = 3 + rng.randrange(5)
    top_samples = 4 + rng.randrange(5)
    resamples = 18 + rng.randrange(3)
    prior_rate = 5 + rng.randrange(15)
    scale_factor = 2 + rng.randrange(7)
    sorted_samples = sorted(samples)
    bin_mod = 3 + rng.randrange(7)
    return {
        "samples": samples,
        "likelihood_weights": likelihood_weights,
        "strata": strata,
        "quantile_ids": quantile_ids,
        "sample_cut": sample_cut,
        "batch_width": batch_width,
        "top_samples": top_samples,
        "resamples": resamples,
        "prior_rate": prior_rate,
        "scale_factor": scale_factor,
        "sorted_samples": sorted_samples,
        "bin_mod": bin_mod,
    }


def solve_weighted_moment(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : moment pondéré par la vraisemblance."""

    values = [int(value) for value in data["samples"]]
    weights = [int(value) for value in data["likelihood_weights"]]
    cut = int(data["sample_cut"])
    unit = max(1, int(data["scale_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_strata_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des strates au-dessus du seuil."""

    labels = [str(value) for value in data["strata"]]
    values = [int(value) for value in data["samples"]]
    cut = int(data["sample_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_batch_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de lots sur les échantillons."""

    values = [int(value) for value in data["samples"]]
    width = int(data["batch_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_quantile_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de quantiles et somme filtrée."""

    values = [int(value) for value in data["samples"]]
    queries = [int(value) for value in data["quantile_ids"]]
    cut = int(data["sample_cut"])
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
    DUP_FAMILIES[1]: solve_strata_tally,
    DUP_FAMILIES[2]: solve_batch_window_scan,
    DUP_FAMILIES[3]: solve_quantile_rank_lookup,
}
