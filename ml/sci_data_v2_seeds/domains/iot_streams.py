"""Domaine synthétique ``iot_streams`` : IoT et fenêtrage de flux télémétrie."""

from __future__ import annotations

import random

DOMAIN = "iot_streams"
FIELDS = {
    "values": "telemetry_values",
    "weights": "sensor_trust",
    "labels": "device_ids",
    "queries": "event_ids",
    "threshold": "telemetry_cut",
    "width": "burst_width",
    "top_k": "top_devices",
    "term": "window_hops",
    "rate": "sampling_rate",
    "scale": "scale_factor",
    "ranked": "sorted_telemetry",
    "modulus": "bucket_mod",
}
KEY_WIDTH = 4
DUP_FAMILIES = ("weighted_telemetry", "device_tally", "burst_window_scan", "event_rank_lookup")
PERF_FAMILIES = (
    "naive_recurrence_vs_iterative",
    "materialize_sum_vs_stream",
    "membership_list_vs_set",
    "optimal_sort_topk",
)
DUP_SPECS = (
    {
        "template_id": "weighted_telemetry",
        "kind": "weighted_sum",
        "description": "télémétrie pondérée par la confiance capteur",
    },
    {
        "template_id": "device_tally",
        "kind": "grouped_tally",
        "description": "agrégation des appareils au-dessus du seuil",
    },
    {
        "template_id": "burst_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de rafales sur la télémétrie",
    },
    {
        "template_id": "event_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs d'événements et total filtré",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "naive_recurrence_vs_iterative",
        "pattern": "naive_recurrence_vs_iterative",
        "description": "récurrence exponentielle sans mémoïsation — IoT et fenêtrage de "
        "flux télémétrie",
        "asymptotic_classes": {"suboptimal": "O(2^n)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "materialize_sum_vs_stream",
        "pattern": "materialize_sum_vs_stream",
        "description": "matérialisation de liste intermédiaire pour une somme — IoT et "
        "fenêtrage de flux télémétrie",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "ram",
    },
    {
        "scenario_id": "membership_list_vs_set",
        "pattern": "membership_list_vs_set",
        "description": "recherche d'appartenance répétée dans une liste — IoT et fenêtrage "
        "de flux télémétrie",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_sort_topk",
        "pattern": "optimal_sort_topk",
        "description": "tri unique puis somme du top-k déjà optimal — IoT et fenêtrage de "
        "flux télémétrie",
        "asymptotic_classes": {"suboptimal": "O(n log n)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1971 * 1000003 + int(seed) * 1009 + n)
    telemetry_values = [0 + rng.randrange(1024 - 0) for _ in range(n)]
    sensor_trust = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["DEV-01", "DEV-02", "DEV-03", "DEV-04", "DEV-05", "DEV-06", "DEV-07", "DEV-08"]
    device_ids = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    event_ids = [
        rng.choice(telemetry_values) if index % 3 else rng.randrange(0 - 5, 1024 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (1024 - 0) // 3)
    high_cut = max(2, 2 * (1024 - 0) // 3) + 1
    telemetry_cut = 0 + rng.randrange(low_cut, high_cut)
    burst_width = 3 + rng.randrange(5)
    top_devices = 4 + rng.randrange(5)
    window_hops = 18 + rng.randrange(3)
    sampling_rate = 5 + rng.randrange(15)
    scale_factor = 2 + rng.randrange(7)
    sorted_telemetry = sorted(telemetry_values)
    bucket_mod = 3 + rng.randrange(7)
    return {
        "telemetry_values": telemetry_values,
        "sensor_trust": sensor_trust,
        "device_ids": device_ids,
        "event_ids": event_ids,
        "telemetry_cut": telemetry_cut,
        "burst_width": burst_width,
        "top_devices": top_devices,
        "window_hops": window_hops,
        "sampling_rate": sampling_rate,
        "scale_factor": scale_factor,
        "sorted_telemetry": sorted_telemetry,
        "bucket_mod": bucket_mod,
    }


def solve_weighted_telemetry(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : télémétrie pondérée par la confiance capteur."""

    values = [int(value) for value in data["telemetry_values"]]
    weights = [int(value) for value in data["sensor_trust"]]
    cut = int(data["telemetry_cut"])
    unit = max(1, int(data["scale_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_device_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des appareils au-dessus du seuil."""

    labels = [str(value) for value in data["device_ids"]]
    values = [int(value) for value in data["telemetry_values"]]
    cut = int(data["telemetry_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_burst_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de rafales sur la télémétrie."""

    values = [int(value) for value in data["telemetry_values"]]
    width = int(data["burst_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_event_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs d'événements et total filtré."""

    values = [int(value) for value in data["telemetry_values"]]
    queries = [int(value) for value in data["event_ids"]]
    cut = int(data["telemetry_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_telemetry,
    DUP_FAMILIES[1]: solve_device_tally,
    DUP_FAMILIES[2]: solve_burst_window_scan,
    DUP_FAMILIES[3]: solve_event_rank_lookup,
}
