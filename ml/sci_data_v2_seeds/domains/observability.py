"""Domaine synthétique ``observability`` : observabilité et parsing de logs."""

from __future__ import annotations

import random

DOMAIN = "observability"
FIELDS = {
    "values": "latency_ms",
    "weights": "sample_weights",
    "labels": "service_names",
    "queries": "trace_ids",
    "threshold": "latency_cut",
    "width": "bucket_width",
    "top_k": "top_services",
    "term": "retention_days",
    "rate": "error_rate",
    "scale": "metric_factor",
    "ranked": "sorted_latency",
    "modulus": "bucket_mod",
}
KEY_WIDTH = 3
DUP_FAMILIES = ("weighted_latency", "service_tally", "bucket_window_scan", "trace_rank_lookup")
PERF_FAMILIES = (
    "materialize_sum_vs_stream",
    "window_scan_vs_prefix",
    "nested_pair_vs_hash",
    "optimal_sort_topk",
)
DUP_SPECS = (
    {
        "template_id": "weighted_latency",
        "kind": "weighted_sum",
        "description": "latence pondérée par les poids d'échantillonnage",
    },
    {
        "template_id": "service_tally",
        "kind": "grouped_tally",
        "description": "agrégation des services au-dessus du seuil",
    },
    {
        "template_id": "bucket_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de buckets sur les latences",
    },
    {
        "template_id": "trace_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de traces et latence totale",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "materialize_sum_vs_stream",
        "pattern": "materialize_sum_vs_stream",
        "description": "matérialisation de liste intermédiaire pour une somme — "
        "observabilité et parsing de logs",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "ram",
    },
    {
        "scenario_id": "window_scan_vs_prefix",
        "pattern": "window_scan_vs_prefix",
        "description": "fenêtres glissantes recalculées contre sommes préfixes — "
        "observabilité et parsing de logs",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "nested_pair_vs_hash",
        "pattern": "nested_pair_vs_hash",
        "description": "appariement quadratique sur paires — observabilité et parsing de logs",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_sort_topk",
        "pattern": "optimal_sort_topk",
        "description": "tri unique puis somme du top-k déjà optimal — observabilité et "
        "parsing de logs",
        "asymptotic_classes": {"suboptimal": "O(n log n)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1675 * 1000003 + int(seed) * 1009 + n)
    latency_ms = [1 + rng.randrange(3000 - 1) for _ in range(n)]
    sample_weights = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["API", "AUTH", "DB", "CACHE", "QUEUE", "WORKER", "EDGE", "WEB"]
    service_names = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    trace_ids = [
        rng.choice(latency_ms) if index % 3 else rng.randrange(1 - 5, 3000 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (3000 - 1) // 3)
    high_cut = max(2, 2 * (3000 - 1) // 3) + 1
    latency_cut = 1 + rng.randrange(low_cut, high_cut)
    bucket_width = 3 + rng.randrange(5)
    top_services = 4 + rng.randrange(5)
    retention_days = 18 + rng.randrange(3)
    error_rate = 5 + rng.randrange(15)
    metric_factor = 2 + rng.randrange(7)
    sorted_latency = sorted(latency_ms)
    bucket_mod = 3 + rng.randrange(7)
    return {
        "latency_ms": latency_ms,
        "sample_weights": sample_weights,
        "service_names": service_names,
        "trace_ids": trace_ids,
        "latency_cut": latency_cut,
        "bucket_width": bucket_width,
        "top_services": top_services,
        "retention_days": retention_days,
        "error_rate": error_rate,
        "metric_factor": metric_factor,
        "sorted_latency": sorted_latency,
        "bucket_mod": bucket_mod,
    }


def solve_weighted_latency(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : latence pondérée par les poids d'échantillonnage."""

    values = [int(value) for value in data["latency_ms"]]
    weights = [int(value) for value in data["sample_weights"]]
    cut = int(data["latency_cut"])
    unit = max(1, int(data["metric_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_service_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des services au-dessus du seuil."""

    labels = [str(value) for value in data["service_names"]]
    values = [int(value) for value in data["latency_ms"]]
    cut = int(data["latency_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_bucket_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de buckets sur les latences."""

    values = [int(value) for value in data["latency_ms"]]
    width = int(data["bucket_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_trace_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de traces et latence totale."""

    values = [int(value) for value in data["latency_ms"]]
    queries = [int(value) for value in data["trace_ids"]]
    cut = int(data["latency_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_latency,
    DUP_FAMILIES[1]: solve_service_tally,
    DUP_FAMILIES[2]: solve_bucket_window_scan,
    DUP_FAMILIES[3]: solve_trace_rank_lookup,
}
