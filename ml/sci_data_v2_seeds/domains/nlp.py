"""Domaine synthétique ``nlp`` : recherche textuelle et tokenisation."""

from __future__ import annotations

import random

DOMAIN = "nlp"
FIELDS = {
    "values": "term_freqs",
    "weights": "idf_weights",
    "labels": "tokens",
    "queries": "query_ids",
    "threshold": "freq_cut",
    "width": "context_width",
    "top_k": "top_terms",
    "term": "doc_depth",
    "rate": "boost_rate",
    "scale": "score_factor",
    "ranked": "sorted_freqs",
    "modulus": "hash_mod",
}
KEY_WIDTH = 4
DUP_FAMILIES = ("weighted_bm25", "token_tally", "context_window_scan", "term_rank_lookup")
PERF_FAMILIES = (
    "manual_sort_vs_builtin",
    "materialize_any_vs_shortcircuit",
    "string_concat_vs_join",
    "optimal_linear_scan",
)
DUP_SPECS = (
    {
        "template_id": "weighted_bm25",
        "kind": "weighted_sum",
        "description": "score BM25 pondéré par les poids idf",
    },
    {
        "template_id": "token_tally",
        "kind": "grouped_tally",
        "description": "décompte des jetons au-dessus du seuil de fréquence",
    },
    {
        "template_id": "context_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de contexte sur les fréquences de termes",
    },
    {
        "template_id": "term_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de requêtes et masse de termes retenus",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "manual_sort_vs_builtin",
        "pattern": "manual_sort_vs_builtin",
        "description": "tri par insertion en boucle — recherche textuelle et tokenisation",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "materialize_any_vs_shortcircuit",
        "pattern": "materialize_any_vs_shortcircuit",
        "description": "matérialisation avant any et court-circuit — recherche textuelle "
        "et tokenisation",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "ram",
    },
    {
        "scenario_id": "string_concat_vs_join",
        "pattern": "string_concat_vs_join",
        "description": "concaténation incrémentale de chaînes — recherche textuelle et "
        "tokenisation",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_linear_scan",
        "pattern": "optimal_linear_scan",
        "description": "parcours linéaire unique déjà optimal — recherche textuelle et "
        "tokenisation",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1194 * 1000003 + int(seed) * 1009 + n)
    term_freqs = [0 + rng.randrange(200 - 0) for _ in range(n)]
    idf_weights = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["alpha", "beta", "gamma", "delta", "epsilon", "zeta", "eta", "theta"]
    tokens = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    query_ids = [
        rng.choice(term_freqs) if index % 3 else rng.randrange(0 - 5, 200 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (200 - 0) // 3)
    high_cut = max(2, 2 * (200 - 0) // 3) + 1
    freq_cut = 0 + rng.randrange(low_cut, high_cut)
    context_width = 3 + rng.randrange(5)
    top_terms = 4 + rng.randrange(5)
    doc_depth = 18 + rng.randrange(3)
    boost_rate = 5 + rng.randrange(15)
    score_factor = 2 + rng.randrange(7)
    sorted_freqs = sorted(term_freqs)
    hash_mod = 3 + rng.randrange(7)
    return {
        "term_freqs": term_freqs,
        "idf_weights": idf_weights,
        "tokens": tokens,
        "query_ids": query_ids,
        "freq_cut": freq_cut,
        "context_width": context_width,
        "top_terms": top_terms,
        "doc_depth": doc_depth,
        "boost_rate": boost_rate,
        "score_factor": score_factor,
        "sorted_freqs": sorted_freqs,
        "hash_mod": hash_mod,
    }


def solve_weighted_bm25(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : score BM25 pondéré par les poids idf."""

    values = [int(value) for value in data["term_freqs"]]
    weights = [int(value) for value in data["idf_weights"]]
    cut = int(data["freq_cut"])
    unit = max(1, int(data["score_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_token_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : décompte des jetons au-dessus du seuil de fréquence."""

    labels = [str(value) for value in data["tokens"]]
    values = [int(value) for value in data["term_freqs"]]
    cut = int(data["freq_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_context_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de contexte sur les fréquences de termes."""

    values = [int(value) for value in data["term_freqs"]]
    width = int(data["context_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_term_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de requêtes et masse de termes retenus."""

    values = [int(value) for value in data["term_freqs"]]
    queries = [int(value) for value in data["query_ids"]]
    cut = int(data["freq_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_bm25,
    DUP_FAMILIES[1]: solve_token_tally,
    DUP_FAMILIES[2]: solve_context_window_scan,
    DUP_FAMILIES[3]: solve_term_rank_lookup,
}
