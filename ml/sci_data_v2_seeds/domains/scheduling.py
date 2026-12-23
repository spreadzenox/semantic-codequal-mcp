"""Domaine synthétique ``scheduling`` : ordonnancement de tâches et files."""

from __future__ import annotations

import random

DOMAIN = "scheduling"
FIELDS = {
    "values": "job_durations",
    "weights": "priorities",
    "labels": "queue_names",
    "queries": "ready_times",
    "threshold": "duration_cut",
    "width": "slot_width",
    "top_k": "top_jobs",
    "term": "horizon",
    "rate": "urgency_rate",
    "scale": "tick_factor",
    "ranked": "sorted_durations",
    "modulus": "slot_mod",
}
KEY_WIDTH = 4
DUP_FAMILIES = ("weighted_priority", "queue_tally", "slot_window_scan", "ready_rank_lookup")
PERF_FAMILIES = (
    "window_scan_vs_prefix",
    "pop_front_vs_deque",
    "triple_nested_vs_residue_pairs",
    "optimal_sort_topk",
)
DUP_SPECS = (
    {
        "template_id": "weighted_priority",
        "kind": "weighted_sum",
        "description": "priorité pondérée par la durée des tâches",
    },
    {
        "template_id": "queue_tally",
        "kind": "grouped_tally",
        "description": "agrégation des files au-dessus du seuil",
    },
    {
        "template_id": "slot_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de créneaux sur les durées",
    },
    {
        "template_id": "ready_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de disponibilité et charge totale",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "window_scan_vs_prefix",
        "pattern": "window_scan_vs_prefix",
        "description": "fenêtres glissantes recalculées contre sommes préfixes — "
        "ordonnancement de tâches et files",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "pop_front_vs_deque",
        "pattern": "pop_front_vs_deque",
        "description": "consommation d'une file en tête de liste — ordonnancement de "
        "tâches et files",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "triple_nested_vs_residue_pairs",
        "pattern": "triple_nested_vs_residue_pairs",
        "description": "comptage de triplets par triple boucle — ordonnancement de tâches et files",
        "asymptotic_classes": {"suboptimal": "O(n^3)", "optimal": "O(n^2)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_sort_topk",
        "pattern": "optimal_sort_topk",
        "description": "tri unique puis somme du top-k déjà optimal — ordonnancement de "
        "tâches et files",
        "asymptotic_classes": {"suboptimal": "O(n log n)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1379 * 1000003 + int(seed) * 1009 + n)
    job_durations = [1 + rng.randrange(600 - 1) for _ in range(n)]
    priorities = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["ETL", "SYNC", "BACKUP", "ALERT", "REPORT", "INDEX", "AUDIT", "CLEAN"]
    queue_names = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    ready_times = [
        rng.choice(job_durations) if index % 3 else rng.randrange(1 - 5, 600 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (600 - 1) // 3)
    high_cut = max(2, 2 * (600 - 1) // 3) + 1
    duration_cut = 1 + rng.randrange(low_cut, high_cut)
    slot_width = 3 + rng.randrange(5)
    top_jobs = 4 + rng.randrange(5)
    horizon = 18 + rng.randrange(3)
    urgency_rate = 5 + rng.randrange(15)
    tick_factor = 2 + rng.randrange(7)
    sorted_durations = sorted(job_durations)
    slot_mod = 3 + rng.randrange(7)
    return {
        "job_durations": job_durations,
        "priorities": priorities,
        "queue_names": queue_names,
        "ready_times": ready_times,
        "duration_cut": duration_cut,
        "slot_width": slot_width,
        "top_jobs": top_jobs,
        "horizon": horizon,
        "urgency_rate": urgency_rate,
        "tick_factor": tick_factor,
        "sorted_durations": sorted_durations,
        "slot_mod": slot_mod,
    }


def solve_weighted_priority(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : priorité pondérée par la durée des tâches."""

    values = [int(value) for value in data["job_durations"]]
    weights = [int(value) for value in data["priorities"]]
    cut = int(data["duration_cut"])
    unit = max(1, int(data["tick_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_queue_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des files au-dessus du seuil."""

    labels = [str(value) for value in data["queue_names"]]
    values = [int(value) for value in data["job_durations"]]
    cut = int(data["duration_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_slot_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de créneaux sur les durées."""

    values = [int(value) for value in data["job_durations"]]
    width = int(data["slot_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_ready_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de disponibilité et charge totale."""

    values = [int(value) for value in data["job_durations"]]
    queries = [int(value) for value in data["ready_times"]]
    cut = int(data["duration_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_priority,
    DUP_FAMILIES[1]: solve_queue_tally,
    DUP_FAMILIES[2]: solve_slot_window_scan,
    DUP_FAMILIES[3]: solve_ready_rank_lookup,
}
