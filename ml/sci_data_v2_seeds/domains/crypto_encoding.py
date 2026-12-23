"""Domaine synthétique ``crypto_encoding`` : cryptographie et encodage binaire."""

from __future__ import annotations

import random

DOMAIN = "crypto_encoding"
FIELDS = {
    "values": "byte_values",
    "weights": "key_salts",
    "labels": "cipher_tags",
    "queries": "nonces",
    "threshold": "byte_cut",
    "width": "block_width",
    "top_k": "top_digests",
    "term": "rounds",
    "rate": "mix_rate",
    "scale": "lane_factor",
    "ranked": "sorted_bytes",
    "modulus": "field_mod",
}
KEY_WIDTH = 3
DUP_FAMILIES = ("weighted_mix", "tag_tally", "block_window_scan", "nonce_rank_lookup")
PERF_FAMILIES = (
    "materialize_any_vs_shortcircuit",
    "membership_list_vs_set",
    "naive_recurrence_vs_iterative",
    "optimal_constant_formula",
)
DUP_SPECS = (
    {
        "template_id": "weighted_mix",
        "kind": "weighted_sum",
        "description": "mélange pondéré des octets par les sels de clé",
    },
    {
        "template_id": "tag_tally",
        "kind": "grouped_tally",
        "description": "comptage des tags au-dessus du seuil d'octet",
    },
    {
        "template_id": "block_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de blocs sur les valeurs d'octets",
    },
    {
        "template_id": "nonce_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de nonces et total filtré",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "materialize_any_vs_shortcircuit",
        "pattern": "materialize_any_vs_shortcircuit",
        "description": "matérialisation avant any et court-circuit — cryptographie et "
        "encodage binaire",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "ram",
    },
    {
        "scenario_id": "membership_list_vs_set",
        "pattern": "membership_list_vs_set",
        "description": "recherche d'appartenance répétée dans une liste — cryptographie et "
        "encodage binaire",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "naive_recurrence_vs_iterative",
        "pattern": "naive_recurrence_vs_iterative",
        "description": "récurrence exponentielle sans mémoïsation — cryptographie et "
        "encodage binaire",
        "asymptotic_classes": {"suboptimal": "O(2^n)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "optimal_constant_formula",
        "pattern": "optimal_constant_formula",
        "description": "formule fermée déjà optimale en temps constant — cryptographie et "
        "encodage binaire",
        "asymptotic_classes": {"suboptimal": "O(1)", "optimal": "O(1)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1305 * 1000003 + int(seed) * 1009 + n)
    byte_values = [0 + rng.randrange(255 - 0) for _ in range(n)]
    key_salts = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["AES", "SHA", "RSA", "HMAC", "BLAKE", "CHACHA", "ECDSA", "CRC"]
    cipher_tags = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    nonces = [
        rng.choice(byte_values) if index % 3 else rng.randrange(0 - 5, 255 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (255 - 0) // 3)
    high_cut = max(2, 2 * (255 - 0) // 3) + 1
    byte_cut = 0 + rng.randrange(low_cut, high_cut)
    block_width = 3 + rng.randrange(5)
    top_digests = 4 + rng.randrange(5)
    rounds = 18 + rng.randrange(3)
    mix_rate = 5 + rng.randrange(15)
    lane_factor = 2 + rng.randrange(7)
    sorted_bytes = sorted(byte_values)
    field_mod = 3 + rng.randrange(7)
    return {
        "byte_values": byte_values,
        "key_salts": key_salts,
        "cipher_tags": cipher_tags,
        "nonces": nonces,
        "byte_cut": byte_cut,
        "block_width": block_width,
        "top_digests": top_digests,
        "rounds": rounds,
        "mix_rate": mix_rate,
        "lane_factor": lane_factor,
        "sorted_bytes": sorted_bytes,
        "field_mod": field_mod,
    }


def solve_weighted_mix(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : mélange pondéré des octets par les sels de clé."""

    values = [int(value) for value in data["byte_values"]]
    weights = [int(value) for value in data["key_salts"]]
    cut = int(data["byte_cut"])
    unit = max(1, int(data["lane_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_tag_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : comptage des tags au-dessus du seuil d'octet."""

    labels = [str(value) for value in data["cipher_tags"]]
    values = [int(value) for value in data["byte_values"]]
    cut = int(data["byte_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_block_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de blocs sur les valeurs d'octets."""

    values = [int(value) for value in data["byte_values"]]
    width = int(data["block_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_nonce_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de nonces et total filtré."""

    values = [int(value) for value in data["byte_values"]]
    queries = [int(value) for value in data["nonces"]]
    cut = int(data["byte_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_mix,
    DUP_FAMILIES[1]: solve_tag_tally,
    DUP_FAMILIES[2]: solve_block_window_scan,
    DUP_FAMILIES[3]: solve_nonce_rank_lookup,
}
