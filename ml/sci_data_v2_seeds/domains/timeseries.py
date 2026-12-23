"""Domaine synthétique ``timeseries`` : séries temporelles et fenêtres glissantes."""

from __future__ import annotations

import random

DOMAIN = "timeseries"
FIELDS = {
    "values": "sensor_readings",
    "weights": "forecast_weights",
    "labels": "series_names",
    "queries": "query_steps",
    "threshold": "anomaly_cut",
    "width": "rolling_width",
    "top_k": "top_points",
    "term": "season_length",
    "rate": "decay_rate",
    "scale": "scale_factor",
    "ranked": "sorted_readings",
    "modulus": "season_mod",
}
KEY_WIDTH = 3
DUP_FAMILIES = ("weighted_forecast", "series_tally", "rolling_window_scan", "reading_rank_lookup")
PERF_FAMILIES = (
    "string_concat_vs_join",
    "naive_recurrence_vs_iterative",
    "materialize_any_vs_shortcircuit",
    "optimal_constant_formula",
)
DUP_SPECS = (
    {
        "template_id": "weighted_forecast",
        "kind": "weighted_sum",
        "description": "prévision pondérée par les poids de série",
    },
    {
        "template_id": "series_tally",
        "kind": "grouped_tally",
        "description": "agrégation des séries au-dessus du seuil",
    },
    {
        "template_id": "rolling_window_scan",
        "kind": "window_scan",
        "description": "fenêtres glissantes sur les relevés capteurs",
    },
    {
        "template_id": "reading_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs temporels et total au-dessus du seuil",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "string_concat_vs_join",
        "pattern": "string_concat_vs_join",
        "description": "concaténation incrémentale de chaînes — séries temporelles et "
        "fenêtres glissantes",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "naive_recurrence_vs_iterative",
        "pattern": "naive_recurrence_vs_iterative",
        "description": "récurrence exponentielle sans mémoïsation — séries temporelles et "
        "fenêtres glissantes",
        "asymptotic_classes": {"suboptimal": "O(2^n)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "materialize_any_vs_shortcircuit",
        "pattern": "materialize_any_vs_shortcircuit",
        "description": "matérialisation avant any et court-circuit — séries temporelles et "
        "fenêtres glissantes",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "ram",
    },
    {
        "scenario_id": "optimal_constant_formula",
        "pattern": "optimal_constant_formula",
        "description": "formule fermée déjà optimale en temps constant — séries "
        "temporelles et fenêtres glissantes",
        "asymptotic_classes": {"suboptimal": "O(1)", "optimal": "O(1)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1453 * 1000003 + int(seed) * 1009 + n)
    sensor_readings = [0 + rng.randrange(300 - 0) for _ in range(n)]
    forecast_weights = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["CPU", "MEM", "DISK", "NET", "TEMP", "LOAD", "IOPS", "LAT"]
    series_names = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    query_steps = [
        rng.choice(sensor_readings) if index % 3 else rng.randrange(0 - 5, 300 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (300 - 0) // 3)
    high_cut = max(2, 2 * (300 - 0) // 3) + 1
    anomaly_cut = 0 + rng.randrange(low_cut, high_cut)
    rolling_width = 3 + rng.randrange(5)
    top_points = 4 + rng.randrange(5)
    season_length = 18 + rng.randrange(3)
    decay_rate = 5 + rng.randrange(15)
    scale_factor = 2 + rng.randrange(7)
    sorted_readings = sorted(sensor_readings)
    season_mod = 3 + rng.randrange(7)
    return {
        "sensor_readings": sensor_readings,
        "forecast_weights": forecast_weights,
        "series_names": series_names,
        "query_steps": query_steps,
        "anomaly_cut": anomaly_cut,
        "rolling_width": rolling_width,
        "top_points": top_points,
        "season_length": season_length,
        "decay_rate": decay_rate,
        "scale_factor": scale_factor,
        "sorted_readings": sorted_readings,
        "season_mod": season_mod,
    }


def solve_weighted_forecast(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : prévision pondérée par les poids de série."""

    values = [int(value) for value in data["sensor_readings"]]
    weights = [int(value) for value in data["forecast_weights"]]
    cut = int(data["anomaly_cut"])
    unit = max(1, int(data["scale_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_series_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des séries au-dessus du seuil."""

    labels = [str(value) for value in data["series_names"]]
    values = [int(value) for value in data["sensor_readings"]]
    cut = int(data["anomaly_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_rolling_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres glissantes sur les relevés capteurs."""

    values = [int(value) for value in data["sensor_readings"]]
    width = int(data["rolling_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_reading_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs temporels et total au-dessus du seuil."""

    values = [int(value) for value in data["sensor_readings"]]
    queries = [int(value) for value in data["query_steps"]]
    cut = int(data["anomaly_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_forecast,
    DUP_FAMILIES[1]: solve_series_tally,
    DUP_FAMILIES[2]: solve_rolling_window_scan,
    DUP_FAMILIES[3]: solve_reading_rank_lookup,
}
