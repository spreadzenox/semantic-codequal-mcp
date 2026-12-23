"""Domaine synthétique ``finance`` : portefeuille et exposition de marché."""

from __future__ import annotations

import random

DOMAIN = "finance"
FIELDS = {
    "values": "prices",
    "weights": "volumes",
    "labels": "tickers",
    "queries": "order_sizes",
    "threshold": "spread_cut",
    "width": "window_days",
    "top_k": "rank_limit",
    "term": "maturity_days",
    "rate": "fee_rate",
    "scale": "lot_size",
    "ranked": "ordered_prices",
    "modulus": "settlement_mod",
}
KEY_WIDTH = 3
DUP_FAMILIES = ("weighted_pnl", "desk_tally", "rolling_return_windows", "price_rank_lookup")
PERF_FAMILIES = (
    "membership_list_vs_set",
    "nested_pair_vs_hash",
    "materialize_sum_vs_stream",
    "optimal_constant_formula",
)
DUP_SPECS = (
    {
        "template_id": "weighted_pnl",
        "kind": "weighted_sum",
        "description": "somme pondérée des positions par prix et volume",
    },
    {
        "template_id": "desk_tally",
        "kind": "grouped_tally",
        "description": "agrégation par groupe de ticker au-dessus du seuil",
    },
    {
        "template_id": "rolling_return_windows",
        "kind": "window_scan",
        "description": "fenêtres glissantes de rendement sur les prix",
    },
    {
        "template_id": "price_rank_lookup",
        "kind": "lookup_rank",
        "description": "recherche de rang et total au-dessus du seuil",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "membership_list_vs_set",
        "pattern": "membership_list_vs_set",
        "description": "recherche d'appartenance répétée dans une liste — portefeuille et "
        "exposition de marché",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "nested_pair_vs_hash",
        "pattern": "nested_pair_vs_hash",
        "description": "appariement quadratique sur paires — portefeuille et exposition de marché",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "materialize_sum_vs_stream",
        "pattern": "materialize_sum_vs_stream",
        "description": "matérialisation de liste intermédiaire pour une somme — "
        "portefeuille et exposition de marché",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "ram",
    },
    {
        "scenario_id": "optimal_constant_formula",
        "pattern": "optimal_constant_formula",
        "description": "formule fermée déjà optimale en temps constant — portefeuille et "
        "exposition de marché",
        "asymptotic_classes": {"suboptimal": "O(1)", "optimal": "O(1)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1009 * 1000003 + int(seed) * 1009 + n)
    prices = [20 + rng.randrange(500 - 20) for _ in range(n)]
    volumes = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["AAPL", "MSFT", "GOOG", "AMZN", "META", "NVDA", "TSLA", "JPM"]
    tickers = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    order_sizes = [
        rng.choice(prices) if index % 3 else rng.randrange(20 - 5, 500 + 5) for index in range(qn)
    ]
    low_cut = max(1, (500 - 20) // 3)
    high_cut = max(2, 2 * (500 - 20) // 3) + 1
    spread_cut = 20 + rng.randrange(low_cut, high_cut)
    window_days = 3 + rng.randrange(5)
    rank_limit = 4 + rng.randrange(5)
    maturity_days = 18 + rng.randrange(3)
    fee_rate = 5 + rng.randrange(15)
    lot_size = 2 + rng.randrange(7)
    ordered_prices = sorted(prices)
    settlement_mod = 3 + rng.randrange(7)
    return {
        "prices": prices,
        "volumes": volumes,
        "tickers": tickers,
        "order_sizes": order_sizes,
        "spread_cut": spread_cut,
        "window_days": window_days,
        "rank_limit": rank_limit,
        "maturity_days": maturity_days,
        "fee_rate": fee_rate,
        "lot_size": lot_size,
        "ordered_prices": ordered_prices,
        "settlement_mod": settlement_mod,
    }


def solve_weighted_pnl(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : somme pondérée des positions par prix et volume."""

    values = [int(value) for value in data["prices"]]
    weights = [int(value) for value in data["volumes"]]
    cut = int(data["spread_cut"])
    unit = max(1, int(data["lot_size"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_desk_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation par groupe de ticker au-dessus du seuil."""

    labels = [str(value) for value in data["tickers"]]
    values = [int(value) for value in data["prices"]]
    cut = int(data["spread_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_rolling_return_windows(data: dict[str, object]) -> int:
    """Référence pure : fenêtres glissantes de rendement sur les prix."""

    values = [int(value) for value in data["prices"]]
    width = int(data["window_days"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_price_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : recherche de rang et total au-dessus du seuil."""

    values = [int(value) for value in data["prices"]]
    queries = [int(value) for value in data["order_sizes"]]
    cut = int(data["spread_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_pnl,
    DUP_FAMILIES[1]: solve_desk_tally,
    DUP_FAMILIES[2]: solve_rolling_return_windows,
    DUP_FAMILIES[3]: solve_price_rank_lookup,
}
