"""Domaine synthétique ``billing_ledger`` : facturation et grand livre comptable."""

from __future__ import annotations

import random

DOMAIN = "billing_ledger"
FIELDS = {
    "values": "ledger_amounts",
    "weights": "exchange_weights",
    "labels": "account_codes",
    "queries": "invoice_ids",
    "threshold": "amount_cut",
    "width": "period_width",
    "top_k": "top_accounts",
    "term": "close_periods",
    "rate": "tax_rate",
    "scale": "cent_factor",
    "ranked": "sorted_amounts",
    "modulus": "ledger_mod",
}
KEY_WIDTH = 2
DUP_FAMILIES = ("weighted_ledger", "account_tally", "period_window_scan", "invoice_rank_lookup")
PERF_FAMILIES = (
    "manual_sort_vs_builtin",
    "materialize_any_vs_shortcircuit",
    "string_concat_vs_join",
    "optimal_bisect_index",
)
DUP_SPECS = (
    {
        "template_id": "weighted_ledger",
        "kind": "weighted_sum",
        "description": "grand livre pondéré par les taux de change",
    },
    {
        "template_id": "account_tally",
        "kind": "grouped_tally",
        "description": "agrégation des comptes au-dessus du seuil",
    },
    {
        "template_id": "period_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de période sur les écritures",
    },
    {
        "template_id": "invoice_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de factures et montant total",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "manual_sort_vs_builtin",
        "pattern": "manual_sort_vs_builtin",
        "description": "tri par insertion en boucle — facturation et grand livre comptable",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n log n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "materialize_any_vs_shortcircuit",
        "pattern": "materialize_any_vs_shortcircuit",
        "description": "matérialisation avant any et court-circuit — facturation et grand "
        "livre comptable",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "ram",
    },
    {
        "scenario_id": "string_concat_vs_join",
        "pattern": "string_concat_vs_join",
        "description": "concaténation incrémentale de chaînes — facturation et grand livre "
        "comptable",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_bisect_index",
        "pattern": "optimal_bisect_index",
        "description": "recherche binaire sur index trié déjà optimale — facturation et "
        "grand livre comptable",
        "asymptotic_classes": {"suboptimal": "O(log n)", "optimal": "O(log n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(2008 * 1000003 + int(seed) * 1009 + n)
    ledger_amounts = [0 + rng.randrange(5000 - 0) for _ in range(n)]
    exchange_weights = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["4000", "4010", "4100", "4200", "5000", "5100", "6000", "6100"]
    account_codes = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    invoice_ids = [
        rng.choice(ledger_amounts) if index % 3 else rng.randrange(0 - 5, 5000 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (5000 - 0) // 3)
    high_cut = max(2, 2 * (5000 - 0) // 3) + 1
    amount_cut = 0 + rng.randrange(low_cut, high_cut)
    period_width = 3 + rng.randrange(5)
    top_accounts = 4 + rng.randrange(5)
    close_periods = 18 + rng.randrange(3)
    tax_rate = 5 + rng.randrange(15)
    cent_factor = 2 + rng.randrange(7)
    sorted_amounts = sorted(ledger_amounts)
    ledger_mod = 3 + rng.randrange(7)
    return {
        "ledger_amounts": ledger_amounts,
        "exchange_weights": exchange_weights,
        "account_codes": account_codes,
        "invoice_ids": invoice_ids,
        "amount_cut": amount_cut,
        "period_width": period_width,
        "top_accounts": top_accounts,
        "close_periods": close_periods,
        "tax_rate": tax_rate,
        "cent_factor": cent_factor,
        "sorted_amounts": sorted_amounts,
        "ledger_mod": ledger_mod,
    }


def solve_weighted_ledger(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : grand livre pondéré par les taux de change."""

    values = [int(value) for value in data["ledger_amounts"]]
    weights = [int(value) for value in data["exchange_weights"]]
    cut = int(data["amount_cut"])
    unit = max(1, int(data["cent_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_account_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : agrégation des comptes au-dessus du seuil."""

    labels = [str(value) for value in data["account_codes"]]
    values = [int(value) for value in data["ledger_amounts"]]
    cut = int(data["amount_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_period_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de période sur les écritures."""

    values = [int(value) for value in data["ledger_amounts"]]
    width = int(data["period_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_invoice_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de factures et montant total."""

    values = [int(value) for value in data["ledger_amounts"]]
    queries = [int(value) for value in data["invoice_ids"]]
    cut = int(data["amount_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_ledger,
    DUP_FAMILIES[1]: solve_account_tally,
    DUP_FAMILIES[2]: solve_period_window_scan,
    DUP_FAMILIES[3]: solve_invoice_rank_lookup,
}
