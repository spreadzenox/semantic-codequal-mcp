"""Domaine synthétique ``ranking_recsys`` : classement, recommandation et diversification."""

from __future__ import annotations

import random

DOMAIN = "ranking_recsys"
FIELDS = {
    "values": "item_scores",
    "weights": "user_affinity",
    "labels": "item_ids",
    "queries": "user_ids",
    "threshold": "score_cut",
    "width": "session_width",
    "top_k": "top_items",
    "term": "rank_diversity",
    "rate": "decay_rate",
    "scale": "norm_factor",
    "ranked": "sorted_scores",
    "modulus": "category_mod",
}
KEY_WIDTH = 4
DUP_FAMILIES = ("weighted_rank_score", "item_tally", "session_window_scan", "user_rank_lookup")
PERF_FAMILIES = (
    "triple_nested_vs_residue_pairs",
    "linear_scan_vs_bisect",
    "pop_front_vs_deque",
    "optimal_constant_formula",
)
DUP_SPECS = (
    {
        "template_id": "weighted_rank_score",
        "kind": "weighted_sum",
        "description": "score de classement pondéré par l'affinité utilisateur",
    },
    {
        "template_id": "item_tally",
        "kind": "grouped_tally",
        "description": "agrégation des items au-dessus du seuil",
    },
    {
        "template_id": "session_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de session sur les scores",
    },
    {
        "template_id": "user_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs d'utilisateurs et score total",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "triple_nested_vs_residue_pairs",
        "pattern": "triple_nested_vs_residue_pairs",
        "description": "comptage de triplets par triple boucle — classement, "
        "recommandation et diversification",
        "asymptotic_classes": {"suboptimal": "O(n^3)", "optimal": "O(n^2)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "linear_scan_vs_bisect",
        "pattern": "linear_scan_vs_bisect",
        "description": "balayage linéaire par requête contre tri et recherche binaire — "
        "classement, recommandation et diversification",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "pop_front_vs_deque",
        "pattern": "pop_front_vs_deque",
        "description": "consommation d'une file en tête de liste — classement, "
        "recommandation et diversification",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_constant_formula",
        "pattern": "optimal_constant_formula",
        "description": "formule fermée déjà optimale en temps constant — classement, "
        "recommandation et diversification",
        "asymptotic_classes": {"suboptimal": "O(1)", "optimal": "O(1)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(2045 * 1000003 + int(seed) * 1009 + n)
    item_scores = [0 + rng.randrange(1000 - 0) for _ in range(n)]
    user_affinity = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["ITEM-01", "ITEM-02", "ITEM-03", "ITEM-04", "ITEM-05", "ITEM-06", "ITEM-07", "ITEM-08"]
    item_ids = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    user_ids = [
        rng.choice(item_scores) if index % 3 else rng.randrange(0 - 5, 1000 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (1000 - 0) // 3)
    high_cut = max(2, 2 * (1000 - 0) // 3) + 1
    score_cut = 0 + rng.randrange(low_cut, high_cut)
    session_width = 3 + rng.randrange(5)
    top_items = 4 + rng.randrange(5)
    rank_diversity = 18 + rng.randrange(3)
    decay_rate = 5 + rng.randrange(15)
    norm_factor = 2 + rng.randrange(7)
    sorted_scores = sorted(item_scores)
    category_mod = 3 + rng.randrange(7)
    return {
        "item_scores": item_scores,
        "user_affinity": user_affinity,
        "item_ids": item_ids,
        "user_ids": user_ids,
        "score_cut": score_cut,
        "session_width": session_width,
        "top_items": top_items,
        "rank_diversity": rank_diversity,
        "decay_rate": decay_rate,
        "norm_factor": norm_factor,
        "sorted_scores": sorted_scores,
        "category_mod": category_mod,
    }


def solve_weighted_rank_score(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : score de classement pondéré par l'affinité utilisateur."""

    values = [int(value) for value in data["item_scores"]]
    weights = [int(value) for value in data["user_affinity"]]
    cut = int(data["score_cut"])
    unit = max(1, int(data["norm_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_item_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des items au-dessus du seuil."""

    labels = [str(value) for value in data["item_ids"]]
    values = [int(value) for value in data["item_scores"]]
    cut = int(data["score_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_session_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de session sur les scores."""

    values = [int(value) for value in data["item_scores"]]
    width = int(data["session_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_user_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs d'utilisateurs et score total."""

    values = [int(value) for value in data["item_scores"]]
    queries = [int(value) for value in data["user_ids"]]
    cut = int(data["score_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_rank_score,
    DUP_FAMILIES[1]: solve_item_tally,
    DUP_FAMILIES[2]: solve_session_window_scan,
    DUP_FAMILIES[3]: solve_user_rank_lookup,
}
