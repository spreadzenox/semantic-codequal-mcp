"""Domaine synthétique ``workflow_dag`` : workflows, DAG et machines à états."""

from __future__ import annotations

import random

DOMAIN = "workflow_dag"
FIELDS = {
    "values": "task_durations",
    "weights": "edge_costs",
    "labels": "task_names",
    "queries": "ready_nodes",
    "threshold": "duration_cut",
    "width": "stage_width",
    "top_k": "top_tasks",
    "term": "max_stages",
    "rate": "retry_rate",
    "scale": "worker_factor",
    "ranked": "sorted_durations",
    "modulus": "dag_mod",
}
KEY_WIDTH = 4
DUP_FAMILIES = ("weighted_critical_path", "task_tally", "stage_window_scan", "node_rank_lookup")
PERF_FAMILIES = (
    "nested_pair_vs_hash",
    "triple_nested_vs_residue_pairs",
    "window_scan_vs_prefix",
    "optimal_linear_scan",
)
DUP_SPECS = (
    {
        "template_id": "weighted_critical_path",
        "kind": "weighted_sum",
        "description": "chemin critique pondéré par le coût des arêtes",
    },
    {
        "template_id": "task_tally",
        "kind": "grouped_tally",
        "description": "agrégation des tâches au-dessus du seuil",
    },
    {
        "template_id": "stage_window_scan",
        "kind": "window_scan",
        "description": "fenêtres d'étapes sur les durées de tâche",
    },
    {
        "template_id": "node_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de nœuds prêts et charge totale",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "nested_pair_vs_hash",
        "pattern": "nested_pair_vs_hash",
        "description": "appariement quadratique sur paires — workflows, DAG et machines à états",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "triple_nested_vs_residue_pairs",
        "pattern": "triple_nested_vs_residue_pairs",
        "description": "comptage de triplets par triple boucle — workflows, DAG et "
        "machines à états",
        "asymptotic_classes": {"suboptimal": "O(n^3)", "optimal": "O(n^2)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "window_scan_vs_prefix",
        "pattern": "window_scan_vs_prefix",
        "description": "fenêtres glissantes recalculées contre sommes préfixes — "
        "workflows, DAG et machines à états",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_linear_scan",
        "pattern": "optimal_linear_scan",
        "description": "parcours linéaire unique déjà optimal — workflows, DAG et machines à états",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1934 * 1000003 + int(seed) * 1009 + n)
    task_durations = [1 + rng.randrange(800 - 1) for _ in range(n)]
    edge_costs = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["EXTRACT", "CLEAN", "LOAD", "TRAIN", "EVAL", "DEPLOY", "NOTIFY", "ARCHIVE"]
    task_names = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    ready_nodes = [
        rng.choice(task_durations) if index % 3 else rng.randrange(1 - 5, 800 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (800 - 1) // 3)
    high_cut = max(2, 2 * (800 - 1) // 3) + 1
    duration_cut = 1 + rng.randrange(low_cut, high_cut)
    stage_width = 3 + rng.randrange(5)
    top_tasks = 4 + rng.randrange(5)
    max_stages = 18 + rng.randrange(3)
    retry_rate = 5 + rng.randrange(15)
    worker_factor = 2 + rng.randrange(7)
    sorted_durations = sorted(task_durations)
    dag_mod = 3 + rng.randrange(7)
    return {
        "task_durations": task_durations,
        "edge_costs": edge_costs,
        "task_names": task_names,
        "ready_nodes": ready_nodes,
        "duration_cut": duration_cut,
        "stage_width": stage_width,
        "top_tasks": top_tasks,
        "max_stages": max_stages,
        "retry_rate": retry_rate,
        "worker_factor": worker_factor,
        "sorted_durations": sorted_durations,
        "dag_mod": dag_mod,
    }


def solve_weighted_critical_path(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : chemin critique pondéré par le coût des arêtes."""

    values = [int(value) for value in data["task_durations"]]
    weights = [int(value) for value in data["edge_costs"]]
    cut = int(data["duration_cut"])
    unit = max(1, int(data["worker_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_task_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des tâches au-dessus du seuil."""

    labels = [str(value) for value in data["task_names"]]
    values = [int(value) for value in data["task_durations"]]
    cut = int(data["duration_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_stage_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres d'étapes sur les durées de tâche."""

    values = [int(value) for value in data["task_durations"]]
    width = int(data["stage_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_node_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de nœuds prêts et charge totale."""

    values = [int(value) for value in data["task_durations"]]
    queries = [int(value) for value in data["ready_nodes"]]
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
    DUP_FAMILIES[0]: solve_weighted_critical_path,
    DUP_FAMILIES[1]: solve_task_tally,
    DUP_FAMILIES[2]: solve_stage_window_scan,
    DUP_FAMILIES[3]: solve_node_rank_lookup,
}
