"""Domaine synthétique ``parsing`` : lexing et analyse syntaxique."""

from __future__ import annotations

import random

DOMAIN = "parsing"
FIELDS = {
    "values": "token_ids",
    "weights": "precedence",
    "labels": "lexemes",
    "queries": "lookahead_ids",
    "threshold": "token_cut",
    "width": "lookahead_width",
    "top_k": "top_rules",
    "term": "nesting_depth",
    "rate": "shift_rate",
    "scale": "op_factor",
    "ranked": "sorted_tokens",
    "modulus": "state_mod",
}
KEY_WIDTH = 4
DUP_FAMILIES = ("weighted_parse_cost", "lexeme_tally", "lookahead_windows", "token_rank_lookup")
PERF_FAMILIES = (
    "nested_pair_vs_hash",
    "triple_nested_vs_residue_pairs",
    "window_scan_vs_prefix",
    "optimal_bisect_index",
)
DUP_SPECS = (
    {
        "template_id": "weighted_parse_cost",
        "kind": "weighted_sum",
        "description": "coût d'analyse pondéré par la précédence",
    },
    {
        "template_id": "lexeme_tally",
        "kind": "grouped_tally",
        "description": "comptage des lexèmes au-dessus du seuil",
    },
    {
        "template_id": "lookahead_windows",
        "kind": "window_scan",
        "description": "fenêtres de lookahead sur les jetons",
    },
    {
        "template_id": "token_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs des jetons et total filtré",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "nested_pair_vs_hash",
        "pattern": "nested_pair_vs_hash",
        "description": "appariement quadratique sur paires — lexing et analyse syntaxique",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "triple_nested_vs_residue_pairs",
        "pattern": "triple_nested_vs_residue_pairs",
        "description": "comptage de triplets par triple boucle — lexing et analyse syntaxique",
        "asymptotic_classes": {"suboptimal": "O(n^3)", "optimal": "O(n^2)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "window_scan_vs_prefix",
        "pattern": "window_scan_vs_prefix",
        "description": "fenêtres glissantes recalculées contre sommes préfixes — lexing et "
        "analyse syntaxique",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_bisect_index",
        "pattern": "optimal_bisect_index",
        "description": "recherche binaire sur index trié déjà optimale — lexing et analyse "
        "syntaxique",
        "asymptotic_classes": {"suboptimal": "O(log n)", "optimal": "O(log n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1120 * 1000003 + int(seed) * 1009 + n)
    token_ids = [0 + rng.randrange(120 - 0) for _ in range(n)]
    precedence = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["IDENT", "NUMBER", "PLUS", "MINUS", "LPAREN", "RPAREN", "STRING", "EOF"]
    lexemes = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    lookahead_ids = [
        rng.choice(token_ids) if index % 3 else rng.randrange(0 - 5, 120 + 5) for index in range(qn)
    ]
    low_cut = max(1, (120 - 0) // 3)
    high_cut = max(2, 2 * (120 - 0) // 3) + 1
    token_cut = 0 + rng.randrange(low_cut, high_cut)
    lookahead_width = 3 + rng.randrange(5)
    top_rules = 4 + rng.randrange(5)
    nesting_depth = 18 + rng.randrange(3)
    shift_rate = 5 + rng.randrange(15)
    op_factor = 2 + rng.randrange(7)
    sorted_tokens = sorted(token_ids)
    state_mod = 3 + rng.randrange(7)
    return {
        "token_ids": token_ids,
        "precedence": precedence,
        "lexemes": lexemes,
        "lookahead_ids": lookahead_ids,
        "token_cut": token_cut,
        "lookahead_width": lookahead_width,
        "top_rules": top_rules,
        "nesting_depth": nesting_depth,
        "shift_rate": shift_rate,
        "op_factor": op_factor,
        "sorted_tokens": sorted_tokens,
        "state_mod": state_mod,
    }


def solve_weighted_parse_cost(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : coût d'analyse pondéré par la précédence."""

    values = [int(value) for value in data["token_ids"]]
    weights = [int(value) for value in data["precedence"]]
    cut = int(data["token_cut"])
    unit = max(1, int(data["op_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_lexeme_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : comptage des lexèmes au-dessus du seuil."""

    labels = [str(value) for value in data["lexemes"]]
    values = [int(value) for value in data["token_ids"]]
    cut = int(data["token_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_lookahead_windows(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de lookahead sur les jetons."""

    values = [int(value) for value in data["token_ids"]]
    width = int(data["lookahead_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_token_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs des jetons et total filtré."""

    values = [int(value) for value in data["token_ids"]]
    queries = [int(value) for value in data["lookahead_ids"]]
    cut = int(data["token_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_parse_cost,
    DUP_FAMILIES[1]: solve_lexeme_tally,
    DUP_FAMILIES[2]: solve_lookahead_windows,
    DUP_FAMILIES[3]: solve_token_rank_lookup,
}
