"""Domaine synthétique ``auth_rbac`` : authentification, RBAC et politiques."""

from __future__ import annotations

import random

DOMAIN = "auth_rbac"
FIELDS = {
    "values": "role_levels",
    "weights": "permission_costs",
    "labels": "principal_tags",
    "queries": "request_roles",
    "threshold": "level_cut",
    "width": "audit_width",
    "top_k": "top_grants",
    "term": "delegation_depth",
    "rate": "trust_rate",
    "scale": "scope_factor",
    "ranked": "sorted_levels",
    "modulus": "policy_mod",
}
KEY_WIDTH = 4
DUP_FAMILIES = ("weighted_policy", "principal_tally", "audit_window_scan", "role_rank_lookup")
PERF_FAMILIES = (
    "triple_nested_vs_residue_pairs",
    "linear_scan_vs_bisect",
    "pop_front_vs_deque",
    "optimal_linear_scan",
)
DUP_SPECS = (
    {
        "template_id": "weighted_policy",
        "kind": "weighted_sum",
        "description": "politique pondérée par le coût des permissions",
    },
    {
        "template_id": "principal_tally",
        "kind": "grouped_tally",
        "description": "agrégation des rôles au-dessus du seuil",
    },
    {
        "template_id": "audit_window_scan",
        "kind": "window_scan",
        "description": "fenêtres d'audit sur les niveaux de rôle",
    },
    {
        "template_id": "role_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de requêtes et total autorisé",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "triple_nested_vs_residue_pairs",
        "pattern": "triple_nested_vs_residue_pairs",
        "description": "comptage de triplets par triple boucle — authentification, RBAC et "
        "politiques",
        "asymptotic_classes": {"suboptimal": "O(n^3)", "optimal": "O(n^2)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "linear_scan_vs_bisect",
        "pattern": "linear_scan_vs_bisect",
        "description": "balayage linéaire par requête contre tri et recherche binaire — "
        "authentification, RBAC et politiques",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "pop_front_vs_deque",
        "pattern": "pop_front_vs_deque",
        "description": "consommation d'une file en tête de liste — authentification, RBAC "
        "et politiques",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_linear_scan",
        "pattern": "optimal_linear_scan",
        "description": "parcours linéaire unique déjà optimal — authentification, RBAC et "
        "politiques",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1638 * 1000003 + int(seed) * 1009 + n)
    role_levels = [0 + rng.randrange(100 - 0) for _ in range(n)]
    permission_costs = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["ADMIN", "WRITE", "READ", "EXEC", "AUDIT", "BILL", "TENANT", "ROOT"]
    principal_tags = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    request_roles = [
        rng.choice(role_levels) if index % 3 else rng.randrange(0 - 5, 100 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (100 - 0) // 3)
    high_cut = max(2, 2 * (100 - 0) // 3) + 1
    level_cut = 0 + rng.randrange(low_cut, high_cut)
    audit_width = 3 + rng.randrange(5)
    top_grants = 4 + rng.randrange(5)
    delegation_depth = 18 + rng.randrange(3)
    trust_rate = 5 + rng.randrange(15)
    scope_factor = 2 + rng.randrange(7)
    sorted_levels = sorted(role_levels)
    policy_mod = 3 + rng.randrange(7)
    return {
        "role_levels": role_levels,
        "permission_costs": permission_costs,
        "principal_tags": principal_tags,
        "request_roles": request_roles,
        "level_cut": level_cut,
        "audit_width": audit_width,
        "top_grants": top_grants,
        "delegation_depth": delegation_depth,
        "trust_rate": trust_rate,
        "scope_factor": scope_factor,
        "sorted_levels": sorted_levels,
        "policy_mod": policy_mod,
    }


def solve_weighted_policy(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : politique pondérée par le coût des permissions."""

    values = [int(value) for value in data["role_levels"]]
    weights = [int(value) for value in data["permission_costs"]]
    cut = int(data["level_cut"])
    unit = max(1, int(data["scope_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_principal_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des rôles au-dessus du seuil."""

    labels = [str(value) for value in data["principal_tags"]]
    values = [int(value) for value in data["role_levels"]]
    cut = int(data["level_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_audit_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres d'audit sur les niveaux de rôle."""

    values = [int(value) for value in data["role_levels"]]
    width = int(data["audit_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_role_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de requêtes et total autorisé."""

    values = [int(value) for value in data["role_levels"]]
    queries = [int(value) for value in data["request_roles"]]
    cut = int(data["level_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_policy,
    DUP_FAMILIES[1]: solve_principal_tally,
    DUP_FAMILIES[2]: solve_audit_window_scan,
    DUP_FAMILIES[3]: solve_role_rank_lookup,
}
