"""Domaine synthétique ``bioinformatics`` : séquençage et alignement génomique."""

from __future__ import annotations

import random

DOMAIN = "bioinformatics"
FIELDS = {
    "values": "phred_scores",
    "weights": "read_depths",
    "labels": "motifs",
    "queries": "sequence_positions",
    "threshold": "score_cut",
    "width": "kmer_width",
    "top_k": "top_hits",
    "term": "generations",
    "rate": "gc_rate",
    "scale": "depth_factor",
    "ranked": "sorted_scores",
    "modulus": "codon_mod",
}
KEY_WIDTH = 3
DUP_FAMILIES = ("weighted_quality", "motif_tally", "kmer_window_scan", "alignment_rank_lookup")
PERF_FAMILIES = (
    "string_concat_vs_join",
    "naive_recurrence_vs_iterative",
    "materialize_any_vs_shortcircuit",
    "optimal_linear_scan",
)
DUP_SPECS = (
    {
        "template_id": "weighted_quality",
        "kind": "weighted_sum",
        "description": "score de qualité pondéré par la profondeur de lecture",
    },
    {
        "template_id": "motif_tally",
        "kind": "grouped_tally",
        "description": "comptage des motifs au-dessus du seuil de qualité",
    },
    {
        "template_id": "kmer_window_scan",
        "kind": "window_scan",
        "description": "fenêtres de k-mers sur les scores Phred",
    },
    {
        "template_id": "alignment_rank_lookup",
        "kind": "lookup_rank",
        "description": "rangs de positions et total filtré par score",
    },
)
PERF_SPECS = (
    {
        "scenario_id": "string_concat_vs_join",
        "pattern": "string_concat_vs_join",
        "description": "concaténation incrémentale de chaînes — séquençage et alignement génomique",
        "asymptotic_classes": {"suboptimal": "O(n^2)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "naive_recurrence_vs_iterative",
        "pattern": "naive_recurrence_vs_iterative",
        "description": "récurrence exponentielle sans mémoïsation — séquençage et "
        "alignement génomique",
        "asymptotic_classes": {"suboptimal": "O(2^n)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
    {
        "scenario_id": "materialize_any_vs_shortcircuit",
        "pattern": "materialize_any_vs_shortcircuit",
        "description": "matérialisation avant any et court-circuit — séquençage et "
        "alignement génomique",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "ram",
    },
    {
        "scenario_id": "optimal_linear_scan",
        "pattern": "optimal_linear_scan",
        "description": "parcours linéaire unique déjà optimal — séquençage et alignement génomique",
        "asymptotic_classes": {"suboptimal": "O(n)", "optimal": "O(n)"},
        "cpu_or_ram": "cpu",
    },
)


def make_inputs(size: int, seed: int) -> dict[str, object]:
    """Génère des entrées déterministes pour ``size`` dans [64, 1024]."""

    n = max(64, int(size))
    rng = random.Random(1046 * 1000003 + int(seed) * 1009 + n)
    phred_scores = [0 + rng.randrange(80 - 0) for _ in range(n)]
    read_depths = [1 + rng.randrange(12) for _ in range(n)]
    vocab = ["ATG", "CGC", "TTA", "GGA", "CTC", "AAC", "TGC", "GAT"]
    motifs = [f"{vocab[index % len(vocab)]}-{index % 997:03d}" for index in range(n)]
    qn = max(8, n // 2)
    sequence_positions = [
        rng.choice(phred_scores) if index % 3 else rng.randrange(0 - 5, 80 + 5)
        for index in range(qn)
    ]
    low_cut = max(1, (80 - 0) // 3)
    high_cut = max(2, 2 * (80 - 0) // 3) + 1
    score_cut = 0 + rng.randrange(low_cut, high_cut)
    kmer_width = 3 + rng.randrange(5)
    top_hits = 4 + rng.randrange(5)
    generations = 18 + rng.randrange(3)
    gc_rate = 5 + rng.randrange(15)
    depth_factor = 2 + rng.randrange(7)
    sorted_scores = sorted(phred_scores)
    codon_mod = 3 + rng.randrange(7)
    return {
        "phred_scores": phred_scores,
        "read_depths": read_depths,
        "motifs": motifs,
        "sequence_positions": sequence_positions,
        "score_cut": score_cut,
        "kmer_width": kmer_width,
        "top_hits": top_hits,
        "generations": generations,
        "gc_rate": gc_rate,
        "depth_factor": depth_factor,
        "sorted_scores": sorted_scores,
        "codon_mod": codon_mod,
    }


def solve_weighted_quality(data: dict[str, object]) -> dict[str, int]:
    """Référence pure : score de qualité pondéré par la profondeur de lecture."""

    values = [int(value) for value in data["phred_scores"]]
    weights = [int(value) for value in data["read_depths"]]
    cut = int(data["score_cut"])
    unit = max(1, int(data["depth_factor"]))
    total = 0
    count = 0
    for xval, wval in zip(values, weights, strict=False):
        if xval >= cut:
            total += (xval * wval) // unit
            count += 1
    return {"total": total, "count": count}


def solve_motif_tally(data: dict[str, object]) -> dict[str, list[int]]:
    """Référence pure : comptage des motifs au-dessus du seuil de qualité."""

    labels = [str(value) for value in data["motifs"]]
    values = [int(value) for value in data["phred_scores"]]
    cut = int(data["score_cut"])
    buckets: dict[str, list[int]] = {}
    for label, value in zip(labels, values, strict=False):
        if value > cut:
            key = label[:KEY_WIDTH]
            if key not in buckets:
                buckets[key] = []
            buckets[key].append(value)
    return {key: [sum(entries), len(entries)] for key, entries in sorted(buckets.items())}


def solve_kmer_window_scan(data: dict[str, object]) -> int:
    """Référence pure : fenêtres de k-mers sur les scores Phred."""

    values = [int(value) for value in data["phred_scores"]]
    width = int(data["kmer_width"])
    total = 0
    if 0 < width <= len(values):
        for start in range(len(values) - width + 1):
            acc = 0
            for pos in range(start, start + width):
                acc += values[pos]
            total += acc
    return total


def solve_alignment_rank_lookup(data: dict[str, object]) -> dict[str, object]:
    """Référence pure : rangs de positions et total filtré par score."""

    values = [int(value) for value in data["phred_scores"]]
    queries = [int(value) for value in data["sequence_positions"]]
    cut = int(data["score_cut"])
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
    DUP_FAMILIES[0]: solve_weighted_quality,
    DUP_FAMILIES[1]: solve_motif_tally,
    DUP_FAMILIES[2]: solve_kmer_window_scan,
    DUP_FAMILIES[3]: solve_alignment_rank_lookup,
}
