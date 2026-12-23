"""Domaine synthétique ``ecommerce`` : e-commerce, taxes et tarification."""

from __future__ import annotations

import random

DOMAIN = "ecommerce"
FIELDS = {
    "values": "unit_prices",
    "weights": "quantities",
    "labels": "sku_codes",
    "queries": "cart_ids",
    "threshold": "price_cut",
    "width": "promo_width",
    "top_k": "top_skus",
    "term": "tax_periods",
    "rate": "tax_rate",
    "scale": "bundle_factor",
    "ranked": "sorted_prices",
    "modulus": "price_mod",
}
KEY_WIDTH = 4
DUP_FAMILIES = ("weighted_basket", "sku_tally", "promo_window_scan", "price_rank_lookup")
PERF_FAMILIES = (
    "nested_pair_vs_hash",
    "triple_nested_vs_residue_pairs",
    "window_scan_vs_prefix",
    "optimal_sort_topk",
)
DUP_SPECS = (
    {
        "template_id": "weighted_basket",
        "kind": "weighted_sum",
        "description": "panier pondéré par les quantités",
    },
    {
        "template_id": "sku_tally",
        "kind": "grouped_tally",
        "description": "agrégation des SKU au-dessus du seuil de prix",
    },
    {
        "template_id": "promo_window_scan",
        "kind": "window_scan",
        "description": "fenêtres promotionnelles sur les prix unitaires",
    },
    {
        "template_id": "price_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de paniers et valeur totale",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "nested_pair_vs_hash",
        "pattern": "nested_pair_vs_hash",
        "description": "appariement quadratique sur paires — e-commerce, taxes et tarification",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "triple_nested_vs_residue_pairs",
        "pattern": "triple_nested_vs_residue_pairs",
        "description": "comptage de triplets par triple boucle — e-commerce, taxes et tarification",
        "asymptotic_classes": {"suboptimal": "O(n^3)", "optimal": "O(n^2)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "window_scan_vs_prefix",
        "pattern": "window_scan_vs_prefix",
        "description": "fenêtres glissantes recalculées contre sommes préfixes — "
        "e-commerce, taxes et tarification",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_sort_topk",
        "pattern": "optimal_sort_topk",
        "description": "tri unique puis somme du top-k déjà optimal — e-commerce, taxes et "
        "tarification",
        "asymptotic_classes": {"suboptimal": "O(n log n)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1527 * 1000003 + int(seed) * 1009 + n)
    unit_prices = [5 + rng.randrange(400 - 5) for _ in range(n)]
    quantities = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["SKU-A", "SKU-B", "SKU-C", "SKU-D", "SKU-E", "SKU-F", "SKU-G", "SKU-H"]
    sku_codes = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    cart_ids = [
        rng.choice(unit_prices) if index % 3 else rng.randrange(5 - 5, 400 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (400 - 5) // 3)
    high_cut = max(2, 2 * (400 - 5) // 3) + 1
    price_cut = 5 + rng.randrange(low_cut, high_cut)
    promo_width = 3 + rng.randrange(5)
    top_skus = 4 + rng.randrange(5)
    tax_periods = 18 + rng.randrange(3)
    tax_rate = 5 + rng.randrange(15)
    bundle_factor = 2 + rng.randrange(7)
    sorted_prices = sorted(unit_prices)
    price_mod = 3 + rng.randrange(7)
    return {
        "unit_prices": unit_prices,
        "quantities": quantities,
        "sku_codes": sku_codes,
        "cart_ids": cart_ids,
        "price_cut": price_cut,
        "promo_width": promo_width,
        "top_skus": top_skus,
        "tax_periods": tax_periods,
        "tax_rate": tax_rate,
        "bundle_factor": bundle_factor,
        "sorted_prices": sorted_prices,
        "price_mod": price_mod,
    }


def solve_weighted_basket(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : panier pondéré par les quantités."""

    values = [int(value) for value in data["unit_prices"]]
    weights = [int(value) for value in data["quantities"]]
    cut = int(data["price_cut"])
    unit = max(1, int(data["bundle_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_sku_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des SKU au-dessus du seuil de prix."""

    labels = [str(value) for value in data["sku_codes"]]
    values = [int(value) for value in data["unit_prices"]]
    cut = int(data["price_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_promo_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres promotionnelles sur les prix unitaires."""

    values = [int(value) for value in data["unit_prices"]]
    width = int(data["promo_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_price_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de paniers et valeur totale."""

    values = [int(value) for value in data["unit_prices"]]
    queries = [int(value) for value in data["cart_ids"]]
    cut = int(data["price_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_basket,
    DUP_FAMILIES[1]: solve_sku_tally,
    DUP_FAMILIES[2]: solve_promo_window_scan,
    DUP_FAMILIES[3]: solve_price_rank_lookup,
}
