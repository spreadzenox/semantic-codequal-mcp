"""Domaine synthétique ``chemistry`` : stœchiométrie et chimie analytique."""

from __future__ import annotations

import random

DOMAIN = "chemistry"
FIELDS = {
    "values": "atomic_masses",
    "weights": "stoich_coeffs",
    "labels": "formulas",
    "queries": "sample_sizes",
    "threshold": "mass_cut",
    "width": "reaction_width",
    "top_k": "top_species",
    "term": "chain_length",
    "rate": "yield_rate",
    "scale": "molar_factor",
    "ranked": "sorted_masses",
    "modulus": "valence_mod",
}
KEY_WIDTH = 2
DUP_FAMILIES = ("weighted_yield", "formula_tally", "reaction_windows", "species_rank_lookup")
PERF_FAMILIES = (
    "pop_front_vs_deque",
    "manual_sort_vs_builtin",
    "linear_scan_vs_bisect",
    "optimal_sort_topk",
)
DUP_SPECS = (
    {
        "template_id": "weighted_yield",
        "kind": "weighted_sum",
        "description": "masse stœchiométrique pondérée par les coefficients",
    },
    {
        "template_id": "formula_tally",
        "kind": "grouped_tally",
        "description": "agrégation des formules au-dessus du seuil de masse",
    },
    {
        "template_id": "reaction_windows",
        "kind": "window_scan",
        "description": "fenêtres de réaction sur les masses atomiques",
    },
    {
        "template_id": "species_rank_lookup",
        "kind": "lookup_rank",
        "description": "recherche de rang des espèces et masse totale",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "pop_front_vs_deque",
        "pattern": "pop_front_vs_deque",
        "description": "consommation d'une file en tête de liste — stœchiométrie et chimie "
        "analytique",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "manual_sort_vs_builtin",
        "pattern": "manual_sort_vs_builtin",
        "description": "tri par insertion en boucle — stœchiométrie et chimie analytique",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "linear_scan_vs_bisect",
        "pattern": "linear_scan_vs_bisect",
        "description": "balayage linéaire par requête contre tri et recherche binaire — "
        "stœchiométrie et chimie analytique",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_sort_topk",
        "pattern": "optimal_sort_topk",
        "description": "tri unique puis somme du top-k déjà optimal — stœchiométrie et "
        "chimie analytique",
        "asymptotic_classes": {"suboptimal": "O(n log n)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1083 * 1000003 + int(seed) * 1009 + n)
    atomic_masses = [1 + rng.randrange(400 - 1) for _ in range(n)]
    stoich_coeffs = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["H2O", "CO2", "NaCl", "CH4", "NH3", "H2SO4", "C6H6", "O2"]
    formulas = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    sample_sizes = [
        rng.choice(atomic_masses) if index % 3 else rng.randrange(1 - 5, 400 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (400 - 1) // 3)
    high_cut = max(2, 2 * (400 - 1) // 3) + 1
    mass_cut = 1 + rng.randrange(low_cut, high_cut)
    reaction_width = 3 + rng.randrange(5)
    top_species = 4 + rng.randrange(5)
    chain_length = 18 + rng.randrange(3)
    yield_rate = 5 + rng.randrange(15)
    molar_factor = 2 + rng.randrange(7)
    sorted_masses = sorted(atomic_masses)
    valence_mod = 3 + rng.randrange(7)
    return {
        "atomic_masses": atomic_masses,
        "stoich_coeffs": stoich_coeffs,
        "formulas": formulas,
        "sample_sizes": sample_sizes,
        "mass_cut": mass_cut,
        "reaction_width": reaction_width,
        "top_species": top_species,
        "chain_length": chain_length,
        "yield_rate": yield_rate,
        "molar_factor": molar_factor,
        "sorted_masses": sorted_masses,
        "valence_mod": valence_mod,
    }


def solve_weighted_yield(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : masse stœchiométrique pondérée par les coefficients."""

    values = [int(value) for value in data["atomic_masses"]]
    weights = [int(value) for value in data["stoich_coeffs"]]
    cut = int(data["mass_cut"])
    unit = max(1, int(data["molar_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_formula_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des formules au-dessus du seuil de masse."""

    labels = [str(value) for value in data["formulas"]]
    values = [int(value) for value in data["atomic_masses"]]
    cut = int(data["mass_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_reaction_windows(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de réaction sur les masses atomiques."""

    values = [int(value) for value in data["atomic_masses"]]
    width = int(data["reaction_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_species_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : recherche de rang des espèces et masse totale."""

    values = [int(value) for value in data["atomic_masses"]]
    queries = [int(value) for value in data["sample_sizes"]]
    cut = int(data["mass_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_yield,
    DUP_FAMILIES[1]: solve_formula_tally,
    DUP_FAMILIES[2]: solve_reaction_windows,
    DUP_FAMILIES[3]: solve_species_rank_lookup,
}
