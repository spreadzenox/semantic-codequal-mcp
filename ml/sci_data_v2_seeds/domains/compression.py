"""Domaine synthétique ``compression`` : compression RLE, LZ77 et Huffman."""

from __future__ import annotations

import random

DOMAIN = "compression"
FIELDS = {
    "values": "symbol_freqs",
    "weights": "code_lengths",
    "labels": "stream_tags",
    "queries": "symbol_ids",
    "threshold": "freq_cut",
    "width": "block_width",
    "top_k": "top_symbols",
    "term": "tree_depth",
    "rate": "ratio_rate",
    "scale": "byte_factor",
    "ranked": "sorted_freqs",
    "modulus": "shift_mod",
}
KEY_WIDTH = 3
DUP_FAMILIES = ("weighted_bit_cost", "symbol_tally", "block_window_scan", "symbol_rank_lookup")
PERF_FAMILIES = (
    "linear_scan_vs_bisect",
    "string_concat_vs_join",
    "manual_sort_vs_builtin",
    "optimal_constant_formula",
)
DUP_SPECS = (
    {
        "template_id": "weighted_bit_cost",
        "kind": "weighted_sum",
        "description": "coût binaire pondéré par la longueur de code",
    },
    {
        "template_id": "symbol_tally",
        "kind": "grouped_tally",
        "description": "agrégation des symboles au-dessus du seuil",
    },
    {
        "template_id": "block_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de blocs sur les fréquences",
    },
    {
        "template_id": "symbol_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de symboles et total filtré",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "linear_scan_vs_bisect",
        "pattern": "linear_scan_vs_bisect",
        "description": "balayage linéaire par requête contre tri et recherche binaire — "
        "compression RLE, LZ77 et Huffman",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "string_concat_vs_join",
        "pattern": "string_concat_vs_join",
        "description": "concaténation incrémentale de chaînes — compression RLE, LZ77 et Huffman",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "manual_sort_vs_builtin",
        "pattern": "manual_sort_vs_builtin",
        "description": "tri par insertion en boucle — compression RLE, LZ77 et Huffman",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_constant_formula",
        "pattern": "optimal_constant_formula",
        "description": "formule fermée déjà optimale en temps constant — compression RLE, "
        "LZ77 et Huffman",
        "asymptotic_classes": {"suboptimal": "O(1)", "optimal": "O(1)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1749 * 1000003 + int(seed) * 1009 + n)
    symbol_freqs = [0 + rng.randrange(400 - 0) for _ in range(n)]
    code_lengths = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["LIT", "RUN", "MATCH", "EOS", "COPY", "REF", "META", "TAIL"]
    stream_tags = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    symbol_ids = [
        rng.choice(symbol_freqs) if index % 3 else rng.randrange(0 - 5, 400 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (400 - 0) // 3)
    high_cut = max(2, 2 * (400 - 0) // 3) + 1
    freq_cut = 0 + rng.randrange(low_cut, high_cut)
    block_width = 3 + rng.randrange(5)
    top_symbols = 4 + rng.randrange(5)
    tree_depth = 18 + rng.randrange(3)
    ratio_rate = 5 + rng.randrange(15)
    byte_factor = 2 + rng.randrange(7)
    sorted_freqs = sorted(symbol_freqs)
    shift_mod = 3 + rng.randrange(7)
    return {
        "symbol_freqs": symbol_freqs,
        "code_lengths": code_lengths,
        "stream_tags": stream_tags,
        "symbol_ids": symbol_ids,
        "freq_cut": freq_cut,
        "block_width": block_width,
        "top_symbols": top_symbols,
        "tree_depth": tree_depth,
        "ratio_rate": ratio_rate,
        "byte_factor": byte_factor,
        "sorted_freqs": sorted_freqs,
        "shift_mod": shift_mod,
    }


def solve_weighted_bit_cost(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : coût binaire pondéré par la longueur de code."""

    values = [int(value) for value in data["symbol_freqs"]]
    weights = [int(value) for value in data["code_lengths"]]
    cut = int(data["freq_cut"])
    unit = max(1, int(data["byte_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_symbol_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des symboles au-dessus du seuil."""

    labels = [str(value) for value in data["stream_tags"]]
    values = [int(value) for value in data["symbol_freqs"]]
    cut = int(data["freq_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_block_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de blocs sur les fréquences."""

    values = [int(value) for value in data["symbol_freqs"]]
    width = int(data["block_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_symbol_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de symboles et total filtré."""

    values = [int(value) for value in data["symbol_freqs"]]
    queries = [int(value) for value in data["symbol_ids"]]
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
    DUP_FAMILIES[0]: solve_weighted_bit_cost,
    DUP_FAMILIES[1]: solve_symbol_tally,
    DUP_FAMILIES[2]: solve_block_window_scan,
    DUP_FAMILIES[3]: solve_symbol_rank_lookup,
}
