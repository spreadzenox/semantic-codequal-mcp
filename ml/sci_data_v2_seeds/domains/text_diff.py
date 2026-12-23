"""Domaine synthétique ``text_diff`` : diff texte, Myers et patchs."""

from __future__ import annotations

import random

DOMAIN = "text_diff"
FIELDS = {
    "values": "line_lengths",
    "weights": "edit_costs",
    "labels": "chunk_tags",
    "queries": "hunk_ids",
    "threshold": "length_cut",
    "width": "context_width",
    "top_k": "top_hunks",
    "term": "max_edits",
    "rate": "match_rate",
    "scale": "delta_factor",
    "ranked": "sorted_lengths",
    "modulus": "hash_mod",
}
KEY_WIDTH = 3
DUP_FAMILIES = ("weighted_edit_cost", "chunk_tally", "context_window_scan", "hunk_rank_lookup")
PERF_FAMILIES = (
    "string_concat_vs_join",
    "naive_recurrence_vs_iterative",
    "materialize_any_vs_shortcircuit",
    "optimal_bisect_index",
)
DUP_SPECS = (
    {
        "template_id": "weighted_edit_cost",
        "kind": "weighted_sum",
        "description": "coût d'édition pondéré par les longueurs de lignes",
    },
    {
        "template_id": "chunk_tally",
        "kind": "grouped_tally",
        "description": "agrégation des blocs au-dessus du seuil",
    },
    {
        "template_id": "context_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de contexte sur les lignes",
    },
    {
        "template_id": "hunk_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de hunks et coût total",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "string_concat_vs_join",
        "pattern": "string_concat_vs_join",
        "description": "concaténation incrémentale de chaînes — diff texte, Myers et patchs",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "naive_recurrence_vs_iterative",
        "pattern": "naive_recurrence_vs_iterative",
        "description": "récurrence exponentielle sans mémoïsation — diff texte, Myers et patchs",
        "asymptotic_classes": {"suboptimal": "O(2^n)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "materialize_any_vs_shortcircuit",
        "pattern": "materialize_any_vs_shortcircuit",
        "description": "matérialisation avant any et court-circuit — diff texte, Myers et patchs",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "ram",
    },
    {
        "scenario_id": "optimal_bisect_index",
        "pattern": "optimal_bisect_index",
        "description": "recherche binaire sur index trié déjà optimale — diff texte, Myers "
        "et patchs",
        "asymptotic_classes": {"suboptimal": "O(log n)", "optimal": "O(log n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1860 * 1000003 + int(seed) * 1009 + n)
    line_lengths = [0 + rng.randrange(300 - 0) for _ in range(n)]
    edit_costs = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["EQ", "INS", "DEL", "REP", "CTX", "HDR", "EOF", "META"]
    chunk_tags = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    hunk_ids = [
        rng.choice(line_lengths) if index % 3 else rng.randrange(0 - 5, 300 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (300 - 0) // 3)
    high_cut = max(2, 2 * (300 - 0) // 3) + 1
    length_cut = 0 + rng.randrange(low_cut, high_cut)
    context_width = 3 + rng.randrange(5)
    top_hunks = 4 + rng.randrange(5)
    max_edits = 18 + rng.randrange(3)
    match_rate = 5 + rng.randrange(15)
    delta_factor = 2 + rng.randrange(7)
    sorted_lengths = sorted(line_lengths)
    hash_mod = 3 + rng.randrange(7)
    return {
        "line_lengths": line_lengths,
        "edit_costs": edit_costs,
        "chunk_tags": chunk_tags,
        "hunk_ids": hunk_ids,
        "length_cut": length_cut,
        "context_width": context_width,
        "top_hunks": top_hunks,
        "max_edits": max_edits,
        "match_rate": match_rate,
        "delta_factor": delta_factor,
        "sorted_lengths": sorted_lengths,
        "hash_mod": hash_mod,
    }


def solve_weighted_edit_cost(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : coût d'édition pondéré par les longueurs de lignes."""

    values = [int(value) for value in data["line_lengths"]]
    weights = [int(value) for value in data["edit_costs"]]
    cut = int(data["length_cut"])
    unit = max(1, int(data["delta_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_chunk_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des blocs au-dessus du seuil."""

    labels = [str(value) for value in data["chunk_tags"]]
    values = [int(value) for value in data["line_lengths"]]
    cut = int(data["length_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_context_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de contexte sur les lignes."""

    values = [int(value) for value in data["line_lengths"]]
    width = int(data["context_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_hunk_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de hunks et coût total."""

    values = [int(value) for value in data["line_lengths"]]
    queries = [int(value) for value in data["hunk_ids"]]
    cut = int(data["length_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_edit_cost,
    DUP_FAMILIES[1]: solve_chunk_tally,
    DUP_FAMILIES[2]: solve_context_window_scan,
    DUP_FAMILIES[3]: solve_hunk_rank_lookup,
}
