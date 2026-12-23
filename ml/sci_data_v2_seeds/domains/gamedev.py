"""Domaine synthétique ``gamedev`` : logique de jeu, grilles et pathfinding."""

from __future__ import annotations

import random

DOMAIN = "gamedev"
FIELDS = {
    "values": "tile_scores",
    "weights": "move_weights",
    "labels": "board_cells",
    "queries": "target_cells",
    "threshold": "score_cut",
    "width": "pattern_width",
    "top_k": "top_moves",
    "term": "search_depth",
    "rate": "heuristic_rate",
    "scale": "score_factor",
    "ranked": "sorted_scores",
    "modulus": "board_mod",
}
KEY_WIDTH = 2
DUP_FAMILIES = ("weighted_board", "cell_tally", "pattern_window_scan", "cell_rank_lookup")
PERF_FAMILIES = (
    "manual_sort_vs_builtin",
    "materialize_any_vs_shortcircuit",
    "string_concat_vs_join",
    "optimal_constant_formula",
)
DUP_SPECS = (
    {
        "template_id": "weighted_board",
        "kind": "weighted_sum",
        "description": "score de plateau pondéré par les coups",
    },
    {
        "template_id": "cell_tally",
        "kind": "grouped_tally",
        "description": "agrégation des cases au-dessus du seuil",
    },
    {
        "template_id": "pattern_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de motif sur les scores de case",
    },
    {
        "template_id": "cell_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de cibles et score total",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "manual_sort_vs_builtin",
        "pattern": "manual_sort_vs_builtin",
        "description": "tri par insertion en boucle — logique de jeu, grilles et pathfinding",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "materialize_any_vs_shortcircuit",
        "pattern": "materialize_any_vs_shortcircuit",
        "description": "matérialisation avant any et court-circuit — logique de jeu, "
        "grilles et pathfinding",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "ram",
    },
    {
        "scenario_id": "string_concat_vs_join",
        "pattern": "string_concat_vs_join",
        "description": "concaténation incrémentale de chaînes — logique de jeu, grilles et "
        "pathfinding",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_constant_formula",
        "pattern": "optimal_constant_formula",
        "description": "formule fermée déjà optimale en temps constant — logique de jeu, "
        "grilles et pathfinding",
        "asymptotic_classes": {"suboptimal": "O(1)", "optimal": "O(1)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1601 * 1000003 + int(seed) * 1009 + n)
    tile_scores = [0 + rng.randrange(100 - 0) for _ in range(n)]
    move_weights = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["A1", "B2", "C3", "D4", "E5", "F6", "G7", "H8"]
    board_cells = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    target_cells = [
        rng.choice(tile_scores) if index % 3 else rng.randrange(0 - 5, 100 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (100 - 0) // 3)
    high_cut = max(2, 2 * (100 - 0) // 3) + 1
    score_cut = 0 + rng.randrange(low_cut, high_cut)
    pattern_width = 3 + rng.randrange(5)
    top_moves = 4 + rng.randrange(5)
    search_depth = 18 + rng.randrange(3)
    heuristic_rate = 5 + rng.randrange(15)
    score_factor = 2 + rng.randrange(7)
    sorted_scores = sorted(tile_scores)
    board_mod = 3 + rng.randrange(7)
    return {
        "tile_scores": tile_scores,
        "move_weights": move_weights,
        "board_cells": board_cells,
        "target_cells": target_cells,
        "score_cut": score_cut,
        "pattern_width": pattern_width,
        "top_moves": top_moves,
        "search_depth": search_depth,
        "heuristic_rate": heuristic_rate,
        "score_factor": score_factor,
        "sorted_scores": sorted_scores,
        "board_mod": board_mod,
    }


def solve_weighted_board(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : score de plateau pondéré par les coups."""

    values = [int(value) for value in data["tile_scores"]]
    weights = [int(value) for value in data["move_weights"]]
    cut = int(data["score_cut"])
    unit = max(1, int(data["score_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_cell_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des cases au-dessus du seuil."""

    labels = [str(value) for value in data["board_cells"]]
    values = [int(value) for value in data["tile_scores"]]
    cut = int(data["score_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_pattern_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de motif sur les scores de case."""

    values = [int(value) for value in data["tile_scores"]]
    width = int(data["pattern_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_cell_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de cibles et score total."""

    values = [int(value) for value in data["tile_scores"]]
    queries = [int(value) for value in data["target_cells"]]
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
    DUP_FAMILIES[0]: solve_weighted_board,
    DUP_FAMILIES[1]: solve_cell_tally,
    DUP_FAMILIES[2]: solve_pattern_window_scan,
    DUP_FAMILIES[3]: solve_cell_rank_lookup,
}
