"""Domaine synthétique ``signal_image`` : traitement du signal et images raster."""

from __future__ import annotations

import random

DOMAIN = "signal_image"
FIELDS = {
    "values": "pixel_values",
    "weights": "filter_kernel",
    "labels": "channel_names",
    "queries": "row_positions",
    "threshold": "intensity_cut",
    "width": "kernel_width",
    "top_k": "top_peaks",
    "term": "filter_depth",
    "rate": "gain_rate",
    "scale": "quant_factor",
    "ranked": "sorted_pixels",
    "modulus": "filter_mod",
}
KEY_WIDTH = 4
DUP_FAMILIES = ("weighted_gradient", "channel_tally", "kernel_window_scan", "pixel_rank_lookup")
PERF_FAMILIES = (
    "pop_front_vs_deque",
    "manual_sort_vs_builtin",
    "linear_scan_vs_bisect",
    "optimal_linear_scan",
)
DUP_SPECS = (
    {
        "template_id": "weighted_gradient",
        "kind": "weighted_sum",
        "description": "gradient pondéré par le noyau de filtre",
    },
    {
        "template_id": "channel_tally",
        "kind": "grouped_tally",
        "description": "agrégation des canaux au-dessus du seuil",
    },
    {
        "template_id": "kernel_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de noyau sur les valeurs de pixels",
    },
    {
        "template_id": "pixel_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de lignes et intensité totale",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "pop_front_vs_deque",
        "pattern": "pop_front_vs_deque",
        "description": "consommation d'une file en tête de liste — traitement du signal et "
        "images raster",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "manual_sort_vs_builtin",
        "pattern": "manual_sort_vs_builtin",
        "description": "tri par insertion en boucle — traitement du signal et images raster",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "linear_scan_vs_bisect",
        "pattern": "linear_scan_vs_bisect",
        "description": "balayage linéaire par requête contre tri et recherche binaire — "
        "traitement du signal et images raster",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_linear_scan",
        "pattern": "optimal_linear_scan",
        "description": "parcours linéaire unique déjà optimal — traitement du signal et "
        "images raster",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1490 * 1000003 + int(seed) * 1009 + n)
    pixel_values = [0 + rng.randrange(255 - 0) for _ in range(n)]
    filter_kernel = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["RED", "GREEN", "BLUE", "ALPHA", "LUMA", "CHROMA", "DEPTH", "EDGE"]
    channel_names = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    row_positions = [
        rng.choice(pixel_values) if index % 3 else rng.randrange(0 - 5, 255 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (255 - 0) // 3)
    high_cut = max(2, 2 * (255 - 0) // 3) + 1
    intensity_cut = 0 + rng.randrange(low_cut, high_cut)
    kernel_width = 3 + rng.randrange(5)
    top_peaks = 4 + rng.randrange(5)
    filter_depth = 18 + rng.randrange(3)
    gain_rate = 5 + rng.randrange(15)
    quant_factor = 2 + rng.randrange(7)
    sorted_pixels = sorted(pixel_values)
    filter_mod = 3 + rng.randrange(7)
    return {
        "pixel_values": pixel_values,
        "filter_kernel": filter_kernel,
        "channel_names": channel_names,
        "row_positions": row_positions,
        "intensity_cut": intensity_cut,
        "kernel_width": kernel_width,
        "top_peaks": top_peaks,
        "filter_depth": filter_depth,
        "gain_rate": gain_rate,
        "quant_factor": quant_factor,
        "sorted_pixels": sorted_pixels,
        "filter_mod": filter_mod,
    }


def solve_weighted_gradient(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : gradient pondéré par le noyau de filtre."""

    values = [int(value) for value in data["pixel_values"]]
    weights = [int(value) for value in data["filter_kernel"]]
    cut = int(data["intensity_cut"])
    unit = max(1, int(data["quant_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_channel_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des canaux au-dessus du seuil."""

    labels = [str(value) for value in data["channel_names"]]
    values = [int(value) for value in data["pixel_values"]]
    cut = int(data["intensity_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_kernel_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de noyau sur les valeurs de pixels."""

    values = [int(value) for value in data["pixel_values"]]
    width = int(data["kernel_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_pixel_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de lignes et intensité totale."""

    values = [int(value) for value in data["pixel_values"]]
    queries = [int(value) for value in data["row_positions"]]
    cut = int(data["intensity_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_gradient,
    DUP_FAMILIES[1]: solve_channel_tally,
    DUP_FAMILIES[2]: solve_kernel_window_scan,
    DUP_FAMILIES[3]: solve_pixel_rank_lookup,
}
