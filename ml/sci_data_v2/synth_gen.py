"""Generateur synthetique multi-domaines et filtrage Docker strict V2.

Deux modes:
* generateur parametrique deterministe (>= 25 domaines, familles uniques,
  milleirs d'exemples sans cout API) ;
* hook batch JSONL hors-ligne pour lots LLM (sous-modeles) soumis au meme
  filtre Docker ``--network none``.

Le filtre reutilise/etend ``sci_data.batch_oracle.BatchOracle`` et
``sci_data.sandbox``: equivalence semantique multi-entrees pour ``dup_v2`` et
equivalence multi-tailles + gain CPU/tracemalloc + hotspot pour ``perf_v2``.
"""

from __future__ import annotations

import ast
import asyncio
import hashlib
import json
import re
import time
from collections.abc import Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from sci_data.batch_oracle import (
    BatchOracle,
    CostPairRequest,
    SemanticPairRequest,
)
from sci_data.oracle import ORACLE_IMAGE
from sci_data.sandbox import SandboxSpec, build_docker_command

from .fragment_extractor import degradation_chain
from .schema import (
    ALREADY_OPTIMAL_FAMILIES,
    DATASET_DUP,
    DATASET_PERF,
    DUP_VARIANT_FAMILIES,
    PERF_ANTIPATTERNS,
    RESOLUTION_LABELS,
    sha256_text,
    stable_example_id,
)

SYNTH_DOMAINS: tuple[str, ...] = (
    "finance_trading",
    "bioinformatics_chemistry",
    "parsing_compilers",
    "sql_etl",
    "nlp_text",
    "graphs_networks",
    "http_protocol",
    "crypto_encoding",
    "geometry_2d_3d",
    "scheduling_queues",
    "caches_lru_index",
    "time_series",
    "image_signal",
    "pricing_ecommerce_erp",
    "logistics_routing",
    "filesystem_logs",
    "statistics_ml",
    "physics_simulation",
    "calendar_dates",
    "matrices_algebra",
    "schema_validation",
    "compression_diff",
    "tax_payroll_rules",
    "telemetry_monitoring",
    "games_states",
    "audio_dsp",
    "energy_grid",
)
DOMAIN_MIN_COUNT = 25

DOMAIN_PROFILES: dict[str, dict[str, Any]] = {
    "finance_trading": {"tag": "returns and exposure", "a": 7, "b": -3, "th": 12, "mod": 11},
    "bioinformatics_chemistry": {
        "tag": "sequence windows and yields",
        "a": 5,
        "b": 2,
        "th": 9,
        "mod": 13,
    },
    "parsing_compilers": {
        "tag": "token positions and reductions",
        "a": 3,
        "b": 4,
        "th": 6,
        "mod": 7,
    },
    "sql_etl": {"tag": "batch aggregation and filters", "a": 9, "b": -5, "th": 15, "mod": 17},
    "nlp_text": {"tag": "token counts and thresholds", "a": 4, "b": 1, "th": 8, "mod": 19},
    "graphs_networks": {
        "tag": "edge weights and reachability",
        "a": 6,
        "b": -2,
        "th": 10,
        "mod": 23,
    },
    "http_protocol": {"tag": "header counts and retries", "a": 8, "b": 3, "th": 5, "mod": 29},
    "crypto_encoding": {"tag": "chunk mixing and checksums", "a": 11, "b": -7, "th": 13, "mod": 31},
    "geometry_2d_3d": {"tag": "coordinate deltas and bounds", "a": 2, "b": 5, "th": 7, "mod": 37},
    "scheduling_queues": {"tag": "job slots and deadlines", "a": 5, "b": 9, "th": 14, "mod": 41},
    "caches_lru_index": {"tag": "hit rates and evictions", "a": 3, "b": 6, "th": 4, "mod": 43},
    "time_series": {"tag": "rolling deltas and anomalies", "a": 7, "b": -4, "th": 11, "mod": 47},
    "image_signal": {"tag": "pixel windows and filters", "a": 6, "b": 2, "th": 18, "mod": 53},
    "pricing_ecommerce_erp": {
        "tag": "basket totals and discounts",
        "a": 8,
        "b": -6,
        "th": 16,
        "mod": 59,
    },
    "logistics_routing": {"tag": "depot distances and loads", "a": 4, "b": 7, "th": 20, "mod": 61},
    "filesystem_logs": {"tag": "path events and rotations", "a": 2, "b": 10, "th": 3, "mod": 67},
    "statistics_ml": {"tag": "sample moments and losses", "a": 9, "b": -1, "th": 17, "mod": 71},
    "physics_simulation": {"tag": "forces and timesteps", "a": 12, "b": -8, "th": 22, "mod": 73},
    "calendar_dates": {"tag": "business days and holidays", "a": 3, "b": 8, "th": 25, "mod": 79},
    "matrices_algebra": {"tag": "row products and norms", "a": 5, "b": -9, "th": 19, "mod": 83},
    "schema_validation": {"tag": "field checks and coercions", "a": 6, "b": 4, "th": 24, "mod": 89},
    "compression_diff": {"tag": "run lengths and deltas", "a": 4, "b": -3, "th": 21, "mod": 97},
    "tax_payroll_rules": {
        "tag": "brackets and contributions",
        "a": 10,
        "b": 5,
        "th": 23,
        "mod": 101,
    },
    "telemetry_monitoring": {
        "tag": "latency buckets and alerts",
        "a": 7,
        "b": 6,
        "th": 26,
        "mod": 103,
    },
    "games_states": {"tag": "moves and score deltas", "a": 3, "b": 9, "th": 27, "mod": 107},
    "audio_dsp": {"tag": "frame energy and clipping", "a": 5, "b": -7, "th": 28, "mod": 109},
    "energy_grid": {"tag": "load curves and reserves", "a": 8, "b": 1, "th": 29, "mod": 113},
}

OPTIMIZED_SLOTS = 12
ALREADY_OPTIMAL_SLOTS = 6
OPAQUE_SLOTS = 2
PERF_CYCLE_LEN = OPTIMIZED_SLOTS + ALREADY_OPTIMAL_SLOTS + OPAQUE_SLOTS
DEFAULT_PERF_SIZES: tuple[int, ...] = (48, 96, 192)
FIB_SIZES: tuple[int, ...] = (10, 14, 18)

STANDARD_VECTORS: tuple[list[Any], ...] = (
    [[]],
    [[1]],
    [[-3, 0, 4, 7, 12, -12]],
    [[10, -2, 5, 5, 1, 0]],
    [[12, 12, 12]],
    [[-5, 3, 9, 16]],
)


def _salt(domain: str, key: str) -> int:
    digest = hashlib.sha256(f"{domain}\x00{key}".encode()).digest()
    return int.from_bytes(digest[:8], "big")


def _profile(domain: str, variant: int) -> dict[str, int]:
    base = DOMAIN_PROFILES[domain]
    jitter = _salt(domain, f"variant:{variant}") % 5
    return {
        "a": int(base["a"]) + jitter,
        "b": int(base["b"]) - jitter,
        "th": int(base["th"]) - (variant % 7),
        "mod": int(base["mod"]) + jitter,
        "k": 1 + (variant % 9),
    }


def _function_name(prefix: str, domain: str, template: str, variant: int) -> str:
    clean = re.sub(r"[^a-zA-Z0-9_]", "_", f"{prefix}_{domain}_{template}_{variant:05d}")
    return clean[:90]


def _docline(domain: str, family: str) -> str:
    return f'    """Synthetic {domain} family {family}: {DOMAIN_PROFILES[domain]["tag"]}."""\n'


# --- Generation dup_v2 -----------------------------------------------------


@dataclass
class DupCandidate:
    record: dict[str, Any]
    vectors: list[list[Any]] = field(default_factory=lambda: [list(v) for v in STANDARD_VECTORS])
    expected_polarity: str = "positive"


def _dup_record(
    *,
    domain: str,
    family_id: str,
    variant_name: str,
    index: int,
    template_suffix: str,
    left_source: str,
    right_source: str,
    left_name: str,
    right_name: str,
    polarity: str,
    clone_type: str,
    metadata: Mapping[str, Any] | None = None,
    source: str = "synthetic",
) -> dict[str, Any]:
    template = f"synth/dup/{domain}/{template_suffix}"
    payload = {
        "domain": domain,
        "family_id": family_id,
        "variant": variant_name,
        "index": index,
        "left": left_source,
        "right": right_source,
        "polarity": polarity,
        "template_suffix": template_suffix,
        "metadata": dict(metadata or {}),
    }
    example_id = stable_example_id("dup", payload)
    left_meta = metadata or {}
    left_tokens = ""
    if ast is not None:
        try:
            parsed = ast.parse(left_source)
        except SyntaxError:
            parsed = None
        if parsed is not None:
            left_tokens = "|".join(ast.dump(parsed, include_attributes=False).split())
    return {
        "example_id": example_id,
        "dataset": DATASET_DUP,
        "axis": "dup",
        "source": source,
        "provenance": f"synth:{variant_name}",
        "source_id": family_id,
        "canonical_repo": f"synthetic/{domain}/{family_id}",
        "problem_family": family_id,
        "transform_origin": f"synth:{template_suffix}:{domain}:{index}",
        "template": template,
        "code_hash": sha256_text(left_source),
        "ir_hash": sha256_text(left_tokens or left_source),
        "near_dup_group": family_id,
        "left_source": left_source,
        "right_source": right_source,
        "left_name": left_name,
        "right_name": right_name,
        "left_function_id": sha256_text(f"{family_id}:left:{left_source}")[:24],
        "right_function_id": sha256_text(f"{family_id}:right:{right_source}")[:24],
        "polarity": polarity,
        "label": "PENDING",
        "clone_type": clone_type,
        "stratum": f"synthetic:{domain}",
        "domain": domain,
        "template_family": variant_name,
        "metadata": dict(left_meta),
    }


def render_dup_family(index: int, *, seed: int = 0) -> list[DupCandidate]:
    """Genere une famille deterministe (1..3 exemples lies par identite)."""
    domain = SYNTH_DOMAINS[index % len(SYNTH_DOMAINS)]
    variant = DUP_VARIANT_FAMILIES[
        ((index // len(SYNTH_DOMAINS)) + index + seed) % len(DUP_VARIANT_FAMILIES)
    ]
    profile = _profile(domain, index)
    a, b, th, mod, k = profile["a"], profile["b"], profile["th"], profile["mod"], profile["k"]
    family_id = f"synth-dup:{domain}:{index:06d}:{variant}"
    fn = _function_name("dup", domain, variant, index)
    doc = _docline(domain, family_id)
    family_vectors: list[list[Any]] = [list(v) for v in STANDARD_VECTORS] + [
        [[th]],
        [[th + 1]],
        [[th, th + 1, th - 1]],
        [[th - b]],
        [[0, 1, 2]],
    ]
    candidates: list[DupCandidate] = []

    def add(
        template_suffix: str,
        left: str,
        right: str,
        left_name: str,
        right_name: str,
        polarity: str,
        clone_type: str,
        meta: Mapping[str, Any] | None = None,
        vectors: list[list[Any]] | None = None,
        source: str = "synthetic",
    ) -> None:
        record = _dup_record(
            domain=domain,
            family_id=family_id,
            variant_name=variant,
            index=index,
            template_suffix=template_suffix,
            left_source=left,
            right_source=right,
            left_name=left_name,
            right_name=right_name,
            polarity=polarity,
            clone_type=clone_type,
            metadata={
                "pattern": variant,
                "domain_tag": DOMAIN_PROFILES[domain]["tag"],
                **(meta or {}),
            },
            source=source,
        )
        candidates.append(
            DupCandidate(
                record=record,
                vectors=[list(v) for v in (vectors or family_vectors)],
                expected_polarity=polarity,
            )
        )

    if variant == "type2_expression_rewrite":
        left = (
            f"def {fn}(xs: list[int]) -> int:\n"
            f"{doc}"
            f"    total = {k}\n"
            f"    for x in xs:\n"
            f"        if x > {th}:\n"
            f"            total += x * {a} + {b}\n"
            f"    return total\n"
        )
        right = (
            f"def {fn}(xs: list[int]) -> int:\n"
            f"{doc}"
            f"    acc = {k}\n"
            f"    for value in xs:\n"
            f"        acc += (value * {a} + {b}) if value > {th} else 0\n"
            f"    return acc\n"
        )
        add(
            "type2_expression_rewrite",
            left,
            right,
            fn,
            fn,
            "positive",
            "Type-2",
            {"rewrite": "conditional_expression"},
        )
    elif variant == "loop_comprehension":
        left = (
            f"def {fn}(xs: list[int]) -> int:\n"
            f"{doc}"
            f"    total = {k}\n"
            f"    for x in xs:\n"
            f"        if x > {th}:\n"
            f"            total += x * {a} + {b}\n"
            f"    return total\n"
        )
        right = (
            f"def {fn}(xs: list[int]) -> int:\n"
            f"{doc}"
            f"    return {k} + sum(x * {a} + {b} for x in xs if x > {th})\n"
        )
        add(
            "loop_comprehension",
            left,
            right,
            fn,
            fn,
            "positive",
            "Type-3",
            {"rewrite": "loop_to_generator"},
        )
    elif variant == "inline_helper":
        left = (
            f"def {fn}(xs: list[int]) -> int:\n"
            f"{doc}"
            f"    total = {k}\n"
            f"    for x in xs:\n"
            f"        if x > {th}:\n"
            f"            total += x * {a} + {b}\n"
            f"    return total\n"
        )
        right = (
            f"def {fn}(xs: list[int]) -> int:\n"
            f"{doc}"
            f"    def _scale(value: int) -> int:\n"
            f"        return value * {a} + {b}\n"
            f"    total = {k}\n"
            f"    for item in xs:\n"
            f"        if item > {th}:\n"
            f"            total += _scale(item)\n"
            f"    return total\n"
        )
        add(
            "inline_helper",
            left,
            right,
            fn,
            fn,
            "positive",
            "Type-4",
            {"rewrite": "inline_to_helper"},
        )
    elif variant == "algebraic_boolean":
        left = (
            f"def {fn}(xs: list[int]) -> int:\n"
            f"{doc}"
            f"    total = {k}\n"
            f"    for x in xs:\n"
            f"        if not (x <= {th}):\n"
            f"            total += (x * {a} + {b}) * 2\n"
            f"    return total\n"
        )
        right = (
            f"def {fn}(xs: list[int]) -> int:\n"
            f"{doc}"
            f"    kept = [x for x in xs if x > {th}]\n"
            f"    return {k} + (sum(kept) * {a} + len(kept) * {b}) * 2\n"
        )
        add(
            "algebraic_boolean",
            left,
            right,
            fn,
            fn,
            "positive",
            "Type-4",
            {"rewrite": "algebraic_distribution"},
        )
    elif variant == "fragment_host_binding":
        left_name = _function_name("host_left", domain, variant, index)
        right_name = _function_name("host_right", domain, variant, index)
        left = (
            f"def {left_name}(xs: list[int]) -> int:\n"
            f"{doc}"
            f"    total = {b}\n"
            f"    for x in xs:\n"
            f"        if x > {th}:\n"
            f"            total += x * {a}\n"
            f"    return total + {k}\n"
        )
        right = (
            f"def {right_name}(xs: list[int]) -> int:\n"
            f"{doc}"
            f"    acc = 0\n"
            f"    for item in xs:\n"
            f"        if item > {th}:\n"
            f"            acc += item * {a}\n"
            f"    return acc + {b} + {k}\n"
        )
        add(
            "fragment_host_binding",
            left,
            right,
            left_name,
            right_name,
            "positive",
            "Type-4",
            {"rewrite": "fragment_host_context", "fragment_hosts": [left_name, right_name]},
        )
    elif variant == "resolution_chain":
        base = (
            f"def {fn}(xs: list[int]) -> int:\n"
            f"{doc}"
            f"    total: int = {k}\n"
            f"    for x in xs:\n"
            f"        if x > {th}:\n"
            f"            total: int = total + x * {a} + {b}\n"
            f"    return total + len(xs) * 0\n"
        )
        chain = degradation_chain(base, levels=(2, 1, 0))
        for level in (2, 1, 0):
            degraded = chain[level]["source"]
            add(
                "resolution_chain",
                base,
                degraded,
                fn,
                fn,
                "positive",
                "Type-2" if level == 2 else "Type-4",
                {
                    "rewrite": "degradation",
                    "resolution_left": "R3",
                    "resolution_right": RESOLUTION_LABELS[level],
                    "levels": [3, level],
                },
            )
    elif variant == "hard_negative_off_by_one":
        left = (
            f"def {fn}(xs: list[int]) -> int:\n"
            f"{doc}"
            f"    total = {k}\n"
            f"    for x in xs:\n"
            f"        if x > {th}:\n"
            f"            total += x * {a} + {b}\n"
            f"    return total\n"
        )
        right = (
            f"def {fn}(xs: list[int]) -> int:\n"
            f"{doc}"
            f"    total = {k}\n"
            f"    for x in xs:\n"
            f"        if x >= {th}:\n"
            f"            total += x * {a} + {b}\n"
            f"    return total\n"
        )
        add(
            "hard_negative_off_by_one",
            left,
            right,
            fn,
            fn,
            "negative",
            "Type-1",
            {"negative_kind": "off_by_one", "boundary": th},
        )
    elif variant == "hard_negative_operator":
        left = (
            f"def {fn}(xs: list[int]) -> int:\n"
            f"{doc}"
            f"    total = {k}\n"
            f"    for x in xs:\n"
            f"        if x > {th}:\n"
            f"            total += x * {a} + {b}\n"
            f"    return total\n"
        )
        right = (
            f"def {fn}(xs: list[int]) -> int:\n"
            f"{doc}"
            f"    total = {k}\n"
            f"    for x in xs:\n"
            f"        if x > {th}:\n"
            f"            total += x * {a} - {b}\n"
            f"    return total\n"
        )
        add(
            "hard_negative_operator",
            left,
            right,
            fn,
            fn,
            "negative",
            "Type-1",
            {"negative_kind": "operator_inverted"},
        )
    elif variant == "hard_negative_side_effect":
        left = (
            f"def {fn}(xs: list[int]) -> int:\n"
            f"{doc}"
            f"    if xs:\n"
            f"        xs.append({k})\n"
            f"    return len(xs) + {b}\n"
        )
        right = (
            f"def {fn}(xs: list[int]) -> int:\n"
            f"{doc}"
            f"    if xs:\n"
            f"        xs.insert(0, {k})\n"
            f"    return len(xs) + {b}\n"
        )
        add(
            "hard_negative_side_effect",
            left,
            right,
            fn,
            fn,
            "negative",
            "Type-1",
            {"negative_kind": "side_effect_changed"},
        )
    elif variant == "hard_negative_short_circuit":
        left = (
            f"def {fn}(xs: list[int]) -> int:\n"
            f"{doc}"
            f"    return 1 if any((x + {b}) >= {th} for x in xs) else 0\n"
        )
        right = (
            f"def {fn}(xs: list[int]) -> int:\n"
            f"{doc}"
            f"    return 1 if any((x + {b}) > {th} for x in xs) else 0\n"
        )
        add(
            "hard_negative_short_circuit",
            left,
            right,
            fn,
            fn,
            "negative",
            "Type-1",
            {"negative_kind": "short_circuit_boundary"},
        )
    elif variant == "boilerplate_oo_negative":
        left_name = _function_name("oo_init_left", domain, variant, index)
        right_name = _function_name("oo_init_right", domain, variant, index)
        left = (
            f"def {left_name}(seed: int) -> int:\n"
            f"{doc}"
            f"    self = {{'scale': {a}, 'bias': {b}}}\n"
            f"    self['bias'] = seed + {k}\n"
            f"    return self['scale'] * self['bias'] + {mod}\n"
        )
        right = (
            f"def {right_name}(seed: int) -> int:\n"
            f"{doc}"
            f"    self = {{'scale': {a + 1}, 'bias': {b}}}\n"
            f"    self['bias'] = seed + {k}\n"
            f"    return self['scale'] * self['bias'] + {mod}\n"
        )
        int_vectors = [[0], [1], [2], [-3], [7], [11]]
        add(
            "boilerplate_oo_negative",
            left,
            right,
            left_name,
            right_name,
            "negative",
            "Type-4",
            {"negative_kind": "boilerplate_oo", "is_oo_boilerplate": True},
            vectors=int_vectors,
        )
    elif variant == "one_line_negative":
        left = f"def {fn}(xs: list[int]) -> int:\n{doc}    return len(xs) * {k}\n"
        right = f"def {fn}(xs: list[int]) -> int:\n{doc}    return sum(xs) * {k}\n"
        add(
            "one_line_negative",
            left,
            right,
            fn,
            fn,
            "negative",
            "Type-2",
            {"negative_kind": "one_line_expression"},
        )
    else:
        raise ValueError(f"variant dup inconnu: {variant}")
    return candidates


def iter_dup_candidates(
    *,
    seed: int = 0,
    start_family: int = 0,
    max_families: int | None = None,
) -> Iterable[DupCandidate]:
    """Flux infini (borne) de familles synthetiques uniques."""
    index = start_family
    produced = 0
    while max_families is None or produced < max_families:
        yield from render_dup_family(index, seed=seed)
        index += 1
        produced += 1


# --- Generation perf_v2 ----------------------------------------------------


@dataclass
class PerfCandidate:
    record: dict[str, Any]
    sizes: tuple[int, ...] = DEFAULT_PERF_SIZES
    expected_class: str = "O(n)"


def _perf_record(
    *,
    domain: str,
    family_id: str,
    index: int,
    template: str,
    ref_source: str,
    cand_source: str,
    fn_name: str,
    sizes: tuple[int, ...],
    target: str,
    polarity: str,
    opaque_dominant: bool,
    already_optimal: bool,
    expected_metric: str,
    metadata: Mapping[str, Any] | None = None,
    source: str = "synthetic",
) -> dict[str, Any]:
    template_id = f"synth/perf/{domain}/{template}"
    payload = {
        "domain": domain,
        "family_id": family_id,
        "index": index,
        "template": template,
        "ref": ref_source,
        "cand": cand_source,
    }
    return {
        "example_id": stable_example_id("perf", payload),
        "dataset": DATASET_PERF,
        "axis": "perf",
        "source": source,
        "provenance": f"synth:{template}",
        "source_id": family_id,
        "canonical_repo": f"synthetic/{domain}/{family_id}",
        "problem_family": family_id,
        "transform_origin": f"synth:perf:{domain}:{index}:{template}",
        "template": template_id,
        "template_family": template,
        "code_hash": sha256_text(ref_source),
        "ir_hash": sha256_text(cand_source),
        "near_dup_group": family_id,
        "reference_source": ref_source,
        "candidate_source": cand_source,
        "reference_name": fn_name,
        "candidate_name": fn_name,
        "reference_function_id": sha256_text(f"{family_id}:ref:{ref_source}")[:24],
        "candidate_function_id": sha256_text(f"{family_id}:cand:{cand_source}")[:24],
        "sizes": list(sizes),
        "polarity": polarity,
        "label": "PENDING",
        "target": target,
        "opaque_dominant": opaque_dominant,
        "already_optimal": already_optimal,
        "domain": domain,
        "stratum": f"synthetic:{domain}",
        "metadata": {
            "domain_tag": DOMAIN_PROFILES[domain]["tag"],
            "expected_metric": expected_metric,
            **(metadata or {}),
        },
    }


def _render_optimized_template(
    template: str,
    *,
    domain: str,
    fn: str,
    doc: str,
    p: dict[str, int],
    variant: int,
) -> tuple[str, str, tuple[int, ...], str, str]:
    """Retourne (baseline_slow, candidate_optimized, sizes, expected_metric, expected_class)."""
    a, b, k = p["a"], p["b"], p["k"]
    if template == "nested_loop_o_n2":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    if n <= 0:\n"
            f"        return 0\n"
            f"    total = {k}\n"
            f"    for i in range(n):\n"
            f"        subtotal = 0\n"
            f"        for j in range(n):\n"
            f"            if j == i:\n"
            f"                subtotal += i * {a} + {b}\n"
            f"        total += subtotal\n"
            f"    return total\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    if n <= 0:\n"
            f"        return 0\n"
            f"    total = {k}\n"
            f"    for i in range(n):\n"
            f"        total += i * {a} + {b}\n"
            f"    return total\n"
        )
        return ref, cand, DEFAULT_PERF_SIZES, "time", "O(n^2)"
    if template == "membership_in_list":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    if n <= 0:\n"
            f"        return 0\n"
            f"    members = list(range(0, n, 2))\n"
            f"    total = {k}\n"
            f"    for value in range(n):\n"
            f"        if (value + {a}) in members:\n"
            f"            total += 1\n"
            f"    return total\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    if n <= 0:\n"
            f"        return 0\n"
            f"    members = set(range(0, n, 2))\n"
            f"    total = {k}\n"
            f"    for value in range(n):\n"
            f"        if (value + {a}) in members:\n"
            f"            total += 1\n"
            f"    return total\n"
        )
        return ref, cand, DEFAULT_PERF_SIZES, "time", "O(n^2)"
    if template == "string_concat_loop":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    if n <= 0:\n"
            f"        return 0\n"
            f"    parts = ''\n"
            f"    chunk = 'x' * 24\n"
            f"    for i in range(n):\n"
            f"        parts = parts + chunk + str(i + {k})\n"
            f"    return len(parts)\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    if n <= 0:\n"
            f"        return 0\n"
            f"    chunk = 'x' * 24\n"
            f"    parts = [chunk + str(i + {k}) for i in range(n)]\n"
            f"    return len(''.join(parts))\n"
        )
        return ref, cand, DEFAULT_PERF_SIZES, "time", "O(n^2)"
    if template == "bytes_concat_loop":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    if n <= 0:\n"
            f"        return 0\n"
            f"    out = b''\n"
            f"    chunk = b'xy'\n"
            f"    for i in range(n):\n"
            f"        out = out + chunk + str(i + {k}).encode()\n"
            f"    return len(out)\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    if n <= 0:\n"
            f"        return 0\n"
            f"    chunk = b'xy'\n"
            f"    pieces = [chunk + str(i + {k}).encode() for i in range(n)]\n"
            f"    return len(b''.join(pieces))\n"
        )
        return ref, cand, DEFAULT_PERF_SIZES, "time", "O(n^2)"
    if template == "repeated_slice_copy":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    if n <= 0:\n"
            f"        return 0\n"
            f"    data = list(range(n))\n"
            f"    for _ in range(n):\n"
            f"        data = data[:]\n"
            f"    return data[0] + {k}\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    if n <= 0:\n"
            f"        return 0\n"
            f"    data = list(range(n))\n"
            f"    return data[0] + {k}\n"
        )
        return ref, cand, DEFAULT_PERF_SIZES, "time", "O(n^2)"
    if template == "regex_compile_in_loop":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    import re\n"
            f"    if n <= 0:\n"
            f"        return 0\n"
            f"    pattern = r'item-[0-9]+'\n"
            f"    count = 0\n"
            f"    for i in range(n):\n"
            f"        rx = re.compile(pattern)\n"
            f"        if rx.match(f'item-{{i + {k}}}'):\n"
            f"            count += 1\n"
            f"    return count\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    import re\n"
            f"    if n <= 0:\n"
            f"        return 0\n"
            f"    rx = re.compile(r'item-[0-9]+')\n"
            f"    count = 0\n"
            f"    for i in range(n):\n"
            f"        if rx.match(f'item-{{i + {k}}}'):\n"
            f"            count += 1\n"
            f"    return count\n"
        )
        return ref, cand, DEFAULT_PERF_SIZES, "time", "O(n)"
    if template == "naive_fibonacci_no_memo":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    if n <= 1:\n"
            f"        return n\n"
            f"    return {fn}(n - 1) + {fn}(n - 2)\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    if n <= 1:\n"
            f"        return n\n"
            f"    cache = {{0: 0, 1: 1}}\n"
            f"    for i in range(2, n + 1):\n"
            f"        cache[i] = cache[i - 1] + cache[i - 2]\n"
            f"    return cache[n]\n"
        )
        return ref, cand, FIB_SIZES, "time", "O(n^k)"
    if template == "materialization_sum_generator":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    if n <= 0:\n"
            f"        return 0\n"
            f"    values = [(i + {k}) * (i % 5 + 1) for i in range(n)]\n"
            f"    return sum(values)\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    if n <= 0:\n"
            f"        return 0\n"
            f"    return sum((i + {k}) * (i % 5 + 1) for i in range(n))\n"
        )
        return ref, cand, DEFAULT_PERF_SIZES, "memory_or_time", "O(n)"
    if template == "materialization_any_all_generator":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    if n <= 0:\n"
            f"        return 0\n"
            f"    values = [({a} * i + {k}) % 7 == 3 for i in range(n)]\n"
            f"    return 1 if any(values) else 0\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    if n <= 0:\n"
            f"        return 0\n"
            f"    return 1 if any(({a} * i + {k}) % 7 == 3 for i in range(n)) else 0\n"
        )
        return ref, cand, DEFAULT_PERF_SIZES, "time", "O(n)"
    if template == "sorted_in_loop":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    if n <= 0:\n"
            f"        return 0\n"
            f"    limit = {k} + 3\n"
            f"    items = list(range(n))\n"
            f"    ordered = list(items)\n"
            f"    for _ in range(n):\n"
            f"        ordered = sorted(items, reverse=True)\n"
            f"    return sum(ordered[:min(limit, len(ordered))])\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    if n <= 0:\n"
            f"        return 0\n"
            f"    limit = {k} + 3\n"
            f"    items = list(range(n))\n"
            f"    ordered = sorted(items, reverse=True)\n"
            f"    return sum(ordered[:min(limit, len(ordered))])\n"
        )
        return ref, cand, DEFAULT_PERF_SIZES, "time", "O(n log n)"
    if template == "n_plus_one_lookup":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    if n <= 0:\n"
            f"        return 0\n"
            f"    names = [f'user-{{i}}' for i in range(n)]\n"
            f"    keys = [f'user-{{(i * 3 + {k}) % n}}' for i in range(n)]\n"
            f"    total = 0\n"
            f"    for key in keys:\n"
            f"        for index, name in enumerate(names):\n"
            f"            if name == key:\n"
            f"                total += index\n"
            f"                break\n"
            f"    return total\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    if n <= 0:\n"
            f"        return 0\n"
            f"    names = [f'user-{{i}}' for i in range(n)]\n"
            f"    table = {{name: index for index, name in enumerate(names)}}\n"
            f"    keys = [f'user-{{(i * 3 + {k}) % n}}' for i in range(n)]\n"
            f"    total = 0\n"
            f"    for key in keys:\n"
            f"        total += table.get(key, -1)\n"
            f"    return total\n"
        )
        return ref, cand, DEFAULT_PERF_SIZES, "time", "O(n^2)"
    raise ValueError(f"template perf inconnu: {template}")


def _render_already_optimal(
    family: str,
    *,
    domain: str,
    fn: str,
    doc: str,
    p: dict[str, int],
    variant: int,
) -> tuple[str, str]:
    a, k, mod = p["a"], p["k"], p["mod"]
    if family == "optimal_constant_arith":
        ref = f"def {fn}(n: int) -> int:\n{doc}    return n * {a} + {k}\n"
        cand = f"def {fn}(n: int) -> int:\n{doc}    scaled = n * {a}\n    return scaled + {k}\n"
    elif family == "optimal_linear_scan":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    total = {k}\n"
            f"    for value in range(n):\n"
            f"        if value % 2 == 0:\n"
            f"            total += value\n"
            f"    return total\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    total = {k}\n"
            f"    for item in range(n):\n"
            f"        if not item % 2:\n"
            f"            total += item\n"
            f"    return total\n"
        )
    elif family == "optimal_set_membership":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    members = set(range(n))\n"
            f"    total = {k}\n"
            f"    for value in range(n):\n"
            f"        if value in members:\n"
            f"            total += 1\n"
            f"    return total\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    members = {{value for value in range(n)}}\n"
            f"    total = {k}\n"
            f"    for item in range(n):\n"
            f"        if item in members:\n"
            f"            total += 1\n"
            f"    return total\n"
        )
    elif family == "optimal_join_build":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    parts = [str(i + {k}) for i in range(n)]\n"
            f"    return len(''.join(parts))\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    return len(''.join(str(i + {k}) for i in range(n)))\n"
        )
    elif family == "optimal_dict_lookup":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    table = {{i: (i * {a}) % {mod} for i in range(n)}}\n"
            f"    total = {k}\n"
            f"    for i in range(n):\n"
            f"        total += table[i]\n"
            f"    return total\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    table = {{index: (index * {a}) % {mod} for index in range(n)}}\n"
            f"    return {k} + sum(table.values())\n"
        )
    elif family == "optimal_prefix_sum":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    total = {k}\n"
            f"    for value in range(1, n + 1):\n"
            f"        total += value\n"
            f"    return total\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    running = {k}\n"
            f"    for value in range(1, n + 1):\n"
            f"        running = running + value\n"
            f"    return running\n"
        )
    elif family == "optimal_bisect_search":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    import bisect\n"
            f"    data = list(range(0, n * 2, 2))\n"
            f"    total = {k}\n"
            f"    for query in range(0, n, 2):\n"
            f"        total += bisect.bisect_left(data, query)\n"
            f"    return total\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    import bisect\n"
            f"    data = list(range(0, n * 2, 2))\n"
            f"    total = {k}\n"
            f"    for query in range(0, n, 2):\n"
            f"        total += bisect.bisect_right(data, query) - 1\n"
            f"    return total\n"
        )
    elif family == "optimal_heap_topk":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    import heapq\n"
            f"    values = [((i * {a}) % {mod}) for i in range(n)]\n"
            f"    smallest = heapq.nsmallest(min(5, n), values)\n"
            f"    return sum(smallest) + {k}\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    import heapq\n"
            f"    heap = []\n"
            f"    for i in range(n):\n"
            f"        heapq.heappush(heap, (i * {a}) % {mod})\n"
            f"    total = {k}\n"
            f"    for _ in range(min(5, len(heap))):\n"
            f"        total += heapq.heappop(heap)\n"
            f"    return total\n"
        )
    elif family == "optimal_counter_frequency":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    from collections import Counter\n"
            f"    counts = Counter(i % 7 for i in range(n))\n"
            f"    return counts.most_common(1)[0][1] + {k} if counts else {k}\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    counts = {{}}\n"
            f"    for i in range(n):\n"
            f"        key = i % 7\n"
            f"        counts[key] = counts.get(key, 0) + 1\n"
            f"    return max(counts.values()) + {k} if counts else {k}\n"
        )
    elif family == "optimal_two_pointer":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    left = 0\n"
            f"    right = n - 1\n"
            f"    pairs = 0\n"
            f"    while left < right:\n"
            f"        pairs += 1\n"
            f"        left += 1\n"
            f"        right -= 1\n"
            f"    return pairs + {k}\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    pairs = 0\n"
            f"    for _ in range(max(0, n // 2)):\n"
            f"        pairs += 1\n"
            f"    return pairs + {k}\n"
        )
    elif family == "optimal_comprehension_sum":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    return sum(i * (i % 5 + 1) for i in range(n)) + {k}\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    total = {k}\n"
            f"    for i in range(n):\n"
            f"        total += i * (i % 5 + 1)\n"
            f"    return total\n"
        )
    elif family == "optimal_string_format_map":
        ref = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    parts = [f'{{i + {k}}}:{{i % 7}}' for i in range(n)]\n"
            f"    return len('|'.join(parts))\n"
        )
        cand = (
            f"def {fn}(n: int) -> int:\n"
            f"{doc}"
            f"    parts = [str(i + {k}) + ':' + str(i % 7) for i in range(n)]\n"
            f"    return len('|'.join(parts))\n"
        )
    else:
        raise ValueError(f"famille already_optimal inconnue: {family}")
    return ref, cand


def _render_opaque(
    domain: str,
    fn: str,
    doc: str,
    p: dict[str, int],
    variant: int,
) -> tuple[str, str]:
    a, k, mod = p["a"], p["k"], p["mod"]
    ref = (
        f"def {fn}(n: int) -> int:\n"
        f"{doc}"
        f"    import os\n"
        f"    size = 0\n"
        f"    try:\n"
        f"        with open('/dev/null', 'rb') as handle:\n"
        f"            size = len(handle.read())\n"
        f"    except OSError:\n"
        f"        size = -1\n"
        f"    total = {k}\n"
        f"    for i in range(n):\n"
        f"        total += (i * {a}) % {mod}\n"
        f"    return total + size + int(os.path.exists('/dev/null'))\n"
    )
    cand = (
        f"def {fn}(n: int) -> int:\n"
        f"{doc}"
        f"    import os\n"
        f"    total = {k}\n"
        f"    for i in range(n):\n"
        f"        total += (i * {a}) % {mod}\n"
        f"    path = '/dev/null'\n"
        f"    size = len(open(path, 'rb').read()) if os.path.exists(path) else -1\n"
        f"    return total + size + int(os.path.exists(path))\n"
    )
    return ref, cand


def render_perf_candidate(
    index: int,
    *,
    seed: int = 0,
    optimized_counter: int | None = None,
    optimal_counter: int | None = None,
    opaque_counter: int | None = None,
) -> PerfCandidate:
    """Genere un exemple perf_v2 parametrique deterministe et unique."""
    domain = SYNTH_DOMAINS[index % len(SYNTH_DOMAINS)]
    profile = _profile(domain, index)
    slot = (index + seed) % PERF_CYCLE_LEN
    family_id = f"synth-perf:{domain}:{index:06d}"
    doc = _docline(domain, family_id)
    if slot < OPTIMIZED_SLOTS:
        opt_idx = index if optimized_counter is None else optimized_counter
        template = PERF_ANTIPATTERNS[opt_idx % len(PERF_ANTIPATTERNS)]
        fn = _function_name("perf", domain, template, index)
        ref, cand, sizes, metric, expected_class = _render_optimized_template(
            template,
            domain=domain,
            fn=fn,
            doc=doc,
            p=profile,
            variant=index,
        )
        record = _perf_record(
            domain=domain,
            family_id=family_id,
            index=index,
            template=template,
            ref_source=ref,
            cand_source=cand,
            fn_name=fn,
            sizes=sizes,
            target="optimized",
            polarity="positive",
            opaque_dominant=False,
            already_optimal=False,
            expected_metric=metric,
            metadata={
                "anti_pattern": template,
                "expected_class": expected_class,
                "hotspot_expected": template,
            },
        )
        return PerfCandidate(record=record, sizes=sizes, expected_class=expected_class)
    if slot < OPTIMIZED_SLOTS + ALREADY_OPTIMAL_SLOTS:
        opt_idx = index if optimal_counter is None else optimal_counter
        family = ALREADY_OPTIMAL_FAMILIES[opt_idx % len(ALREADY_OPTIMAL_FAMILIES)]
        fn = _function_name("opt", domain, family, index)
        ref, cand = _render_already_optimal(
            family,
            domain=domain,
            fn=fn,
            doc=doc,
            p=profile,
            variant=index,
        )
        record = _perf_record(
            domain=domain,
            family_id=family_id,
            index=index,
            template=f"already_optimal/{family}",
            ref_source=ref,
            cand_source=cand,
            fn_name=fn,
            sizes=DEFAULT_PERF_SIZES,
            target="already_optimal",
            polarity="positive",
            opaque_dominant=False,
            already_optimal=True,
            expected_metric="none",
            metadata={
                "already_optimal_family": family,
                "expected_class": "O(n)",
                "hotspot_expected": "already_optimal",
            },
        )
        return PerfCandidate(record=record, sizes=DEFAULT_PERF_SIZES, expected_class="O(n)")
    op_idx = index if opaque_counter is None else opaque_counter
    fn = _function_name("opaque", domain, "io", index)
    ref, cand = _render_opaque(domain, fn, doc, profile, op_idx)
    record = _perf_record(
        domain=domain,
        family_id=family_id,
        index=index,
        template="opaque_dominant/io_read",
        ref_source=ref,
        cand_source=cand,
        fn_name=fn,
        sizes=DEFAULT_PERF_SIZES,
        target="opaque_abstain",
        polarity="abstain",
        opaque_dominant=True,
        already_optimal=False,
        expected_metric="none",
        metadata={
            "opaque_dominant": True,
            "expected_label": "UNKNOWN",
            "hotspot_expected": "opaque_io",
        },
    )
    return PerfCandidate(record=record, sizes=DEFAULT_PERF_SIZES, expected_class="UNKNOWN")


def generate_perf_candidates(
    count: int,
    *,
    seed: int = 0,
    start_index: int = 0,
) -> list[PerfCandidate]:
    """Genere ``count`` candidats perf_v2 deterministes couvrant domaines/classes."""
    if isinstance(count, bool) or not isinstance(count, int) or count < 0:
        raise ValueError("count doit etre un entier >= 0")
    candidates: list[PerfCandidate] = []
    optimized_counter = 0
    optimal_counter = 0
    opaque_counter = 0
    index = start_index
    while len(candidates) < count:
        slot = (index + seed) % PERF_CYCLE_LEN
        cand = render_perf_candidate(
            index,
            seed=seed,
            optimized_counter=optimized_counter,
            optimal_counter=optimal_counter,
            opaque_counter=opaque_counter,
        )
        if slot < OPTIMIZED_SLOTS:
            optimized_counter += 1
        elif slot < OPTIMIZED_SLOTS + ALREADY_OPTIMAL_SLOTS:
            optimal_counter += 1
        else:
            opaque_counter += 1
        candidates.append(cand)
        index += 1
    return candidates


# --- Annotation hotspot ----------------------------------------------------


def annotate_hotspot(
    source: str, function_name: str | None = None, pattern: str = ""
) -> dict[str, Any]:
    """Annote la ligne/boucle hotspot exacte dans une fonction candidate."""
    try:
        tree = ast.parse(source)
    except SyntaxError:
        return {"line": None, "kind": pattern or "unknown", "loop_depth": 0, "line_text": ""}
    functions = [
        node for node in ast.walk(tree) if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
    ]
    if not functions:
        return {"line": None, "kind": pattern or "unknown", "loop_depth": 0, "line_text": ""}
    function = next(
        (f for f in functions if function_name and f.name == function_name), functions[0]
    )
    lines = source.splitlines()
    target_kind = pattern or "loop"
    best_line: int | None = None
    best_depth = 0

    def loop_depth_of(node: ast.AST, depth: int = 0) -> None:
        nonlocal best_line, best_depth
        if isinstance(node, (ast.For, ast.AsyncFor, ast.While)):
            depth += 1
            if depth > best_depth or (depth == best_depth and best_line is None):
                best_depth = depth
                best_line = int(getattr(node, "lineno", 1))
        for child in ast.iter_child_nodes(node):
            loop_depth_of(child, depth)

    if any(
        token in target_kind
        for token in ("loop", "sorted", "membership", "lookup", "concat", "copy")
    ):
        loop_depth_of(function)
    if "membership" in target_kind:
        for node in ast.walk(function):
            if isinstance(node, ast.Compare) and any(isinstance(op, ast.In) for op in node.ops):
                best_line = int(node.lineno)
                break
    elif "regex" in target_kind:
        for node in ast.walk(function):
            if (
                isinstance(node, ast.Call)
                and isinstance(node.func, ast.Attribute)
                and node.func.attr == "compile"
            ):
                best_line = int(node.lineno)
                break
    elif "materialization" in target_kind:
        for node in ast.walk(function):
            if (
                isinstance(node, ast.Call)
                and isinstance(node.func, ast.Name)
                and node.func.id in {"sum", "any", "all"}
            ):
                best_line = int(node.lineno)
                break
    elif "sorted" in target_kind:
        for node in ast.walk(function):
            if (
                isinstance(node, ast.Call)
                and isinstance(node.func, ast.Name)
                and node.func.id == "sorted"
            ):
                best_line = int(node.lineno)
                break
    elif "fib" in target_kind:
        for node in ast.walk(function):
            if isinstance(node, ast.Return):
                best_line = int(node.lineno)
                break
    elif "opaque" in target_kind:
        for node in ast.walk(function):
            if (
                isinstance(node, ast.Call)
                and isinstance(node.func, ast.Name)
                and node.func.id == "open"
            ):
                best_line = int(node.lineno)
                break
    if best_line is None:
        best_line = int(function.lineno)
    line_text = lines[best_line - 1].strip() if 0 < best_line <= len(lines) else ""
    return {
        "line": best_line,
        "kind": target_kind,
        "loop_depth": best_depth,
        "line_text": line_text,
    }


# --- Filtre Docker strict --------------------------------------------------


@dataclass
class FilterReport:
    axis: str
    accepted: int = 0
    rejected: int = 0
    rejected_reasons: dict[str, int] = field(default_factory=dict)
    f_rejected_negatives: int = 0
    containers_launched: int = 0
    duration_s: float = 0.0
    isolation: dict[str, Any] = field(default_factory=dict)

    def to_dict(self) -> dict[str, Any]:
        return {
            "axis": self.axis,
            "accepted": self.accepted,
            "rejected": self.rejected,
            "rejected_reasons": dict(sorted(self.rejected_reasons.items())),
            "f_rejected_negatives": self.f_rejected_negatives,
            "containers_launched": self.containers_launched,
            "duration_s": round(self.duration_s, 4),
            "isolation": dict(self.isolation),
        }


def docker_isolation_contract() -> dict[str, Any]:
    """Contrat verifie de la sandbox Docker (commande durcie)."""
    spec = SandboxSpec(
        image=ORACLE_IMAGE,
        command=("python", "-B", "-c", "pass"),
        timeout_s=5.0,
        memory="256m",
        cpus=1.0,
        pids_limit=64,
        tmpfs_size_mb=32,
    )
    command = build_docker_command(spec)
    pairs = list(zip(command, command[1:], strict=False))
    return {
        "image": ORACLE_IMAGE,
        "network_none": ("--network", "none") in pairs,
        "read_only": "--read-only" in command,
        "cap_drop_all": ("--cap-drop", "ALL") in pairs,
        "no_new_privileges": ("--security-opt", "no-new-privileges:true") in pairs,
        "non_root_user": any(
            command[index] == "--user" and command[index + 1] not in {"root", "0", "0:0"}
            for index in range(len(command) - 1)
        ),
        "secrets_mounted": False,
        "env_injected": "--env" in command or "-e" in command,
    }


class StrictDockerFilter:
    """Filtre Docker deterministe pour dup_v2 et perf_v2 (--network none)."""

    def __init__(
        self,
        *,
        image: str = ORACLE_IMAGE,
        tmp_root: str | Path | None = None,
        cache_path: str | Path | None = None,
        workers: int = 2,
        allow_pull: bool = False,
    ) -> None:
        self.image = image
        self.workers = max(1, min(4, int(workers)))
        self.batch = BatchOracle(
            image=image,
            tmp_root=tmp_root,
            cache_path=cache_path,
            allow_pull=allow_pull,
        )
        self.isolation = docker_isolation_contract()

    def close(self) -> None:
        self.batch.close()

    def __enter__(self) -> StrictDockerFilter:
        return self

    def __exit__(self, *exc: Any) -> None:
        self.close()

    def filter_dup_candidates(
        self,
        candidates: Sequence[DupCandidate | Mapping[str, Any]],
        *,
        batch_size: int = 28,
        use_cache: bool = True,
        skip_docker: bool = False,
    ) -> tuple[list[dict[str, Any]], FilterReport]:
        started = time.perf_counter()
        batch_size = max(24, min(32, int(batch_size)))
        report = FilterReport(axis=DATASET_DUP, isolation=dict(self.isolation))
        prepared: list[tuple[dict[str, Any], list[list[Any]] | None]] = []
        for item in candidates:
            if isinstance(item, DupCandidate):
                record = dict(item.record)
                vectors: list[list[Any]] | None = [list(v) for v in item.vectors]
            else:
                record = dict(item)
                raw_vectors = record.get("vectors")
                vectors = (
                    [list(v) for v in raw_vectors]
                    if isinstance(raw_vectors, list) and raw_vectors
                    else None
                )
            record.pop("vectors", None)
            prepared.append((record, vectors))
        requests = [
            SemanticPairRequest(
                pair_id=str(record["example_id"]),
                left_source=str(record["left_source"]),
                right_source=str(record["right_source"]),
                left_name=record.get("left_name"),
                right_name=record.get("right_name"),
                vectors=vectors,
            )
            for record, vectors in prepared
        ]
        if skip_docker:
            accepted: list[dict[str, Any]] = []
            for record, _ in prepared:
                label = "B" if str(record.get("polarity")) == "positive" else "D"
                out = dict(record)
                out["label"] = label
                out["oracle_label_raw"] = "A" if label == "B" else "D"
                out["validation"] = {"engine": "skipped", "label": label}
                accepted.append(out)
                report.accepted += 1
            return accepted, report
        results = self.batch.evaluate_semantic_pairs(
            requests,
            workers=self.workers,
            batch_size=batch_size,
            replay_divergences=True,
            allow_ast_certification=True,
            use_cache=use_cache,
        )
        accepted = []
        for (record, _vectors), result in zip(prepared, results, strict=True):
            polarity = str(record.get("polarity", "positive"))
            raw_label = str(result.get("raw_label"))
            label = str(result.get("label"))
            if polarity == "positive":
                ok = (
                    raw_label == "A"
                    and label in {"A", "B", "C"}
                    and int(result.get("valid_inputs", 0)) >= 3
                )
                if not ok:
                    report.rejected += 1
                    reason = f"positive_rejected:{raw_label}/{label}"
                    report.rejected_reasons[reason] = report.rejected_reasons.get(reason, 0) + 1
                    continue
            else:
                ok = label in {"D", "E"} and raw_label in {"D", "E"}
                if not ok:
                    report.rejected += 1
                    if label == "F" or raw_label == "F":
                        report.f_rejected_negatives += 1
                    reason = f"negative_rejected:{raw_label}/{label}"
                    report.rejected_reasons[reason] = report.rejected_reasons.get(reason, 0) + 1
                    continue
            out = dict(record)
            out["label"] = label
            out["oracle_label_raw"] = raw_label
            out["oracle_reason"] = str(result.get("reason", ""))
            out["valid_inputs"] = int(result.get("valid_inputs", 0))
            trace = result.get("trace") or {}
            out["validation"] = {
                "engine": "batch_oracle_docker",
                "image": self.image,
                "network": "none",
                "label": label,
                "raw_label": raw_label,
                "valid_inputs": int(result.get("valid_inputs", 0)),
                "certified": bool(result.get("certified", False)),
                "sandbox": dict(trace.get("sandbox") or {}),
            }
            accepted.append(out)
            report.accepted += 1
        report.containers_launched = int(self.batch.stats.containers_launched)
        report.duration_s = time.perf_counter() - started
        return accepted, report

    def filter_perf_candidates(
        self,
        candidates: Sequence[PerfCandidate | Mapping[str, Any]],
        *,
        batch_size: int = 24,
        use_cache: bool = True,
        skip_docker: bool = False,
    ) -> tuple[list[dict[str, Any]], FilterReport]:
        started = time.perf_counter()
        batch_size = max(16, min(24, int(batch_size)))
        report = FilterReport(axis=DATASET_PERF, isolation=dict(self.isolation))
        prepared: list[dict[str, Any]] = []
        for item in candidates:
            if isinstance(item, PerfCandidate):
                record = dict(item.record)
                sizes = tuple(item.sizes)
            else:
                record = dict(item)
                sizes = tuple(int(s) for s in record.get("sizes", DEFAULT_PERF_SIZES))
            prepared.append({"record": record, "sizes": sizes})
        requests = [
            CostPairRequest(
                pair_id=str(item["record"]["example_id"]),
                reference_source=str(item["record"]["reference_source"]),
                candidate_source=str(item["record"]["candidate_source"]),
                reference_name=item["record"].get("reference_name"),
                candidate_name=item["record"].get("candidate_name"),
                sizes=item["sizes"],
            )
            for item in prepared
        ]
        if skip_docker:
            accepted: list[dict[str, Any]] = []
            for item in prepared:
                record = dict(item["record"])
                if record.get("opaque_dominant"):
                    record["label"] = "UNKNOWN"
                    record["polarity"] = "abstain"
                elif record.get("polarity") == "negative":
                    record["label"] = "D"
                else:
                    record["label"] = "A"
                record["validation"] = {"engine": "skipped"}
                accepted.append(record)
                report.accepted += 1
            return accepted, report
        results = self.batch.evaluate_cost_pairs(
            requests,
            workers=self.workers,
            batch_size=batch_size,
            replay_divergences=True,
            use_cache=use_cache,
        )
        accepted = []
        for item, result in zip(prepared, results, strict=True):
            record = dict(item["record"])
            sizes = item["sizes"]
            raw_label = str(result.get("raw_label"))
            label = str(result.get("label"))
            polarity = str(record.get("polarity", "positive"))
            if raw_label == "F" or label == "F":
                report.rejected += 1
                reason = f"perf_rejected_F:{result.get('reason', '')[:60]}"
                report.rejected_reasons[reason] = report.rejected_reasons.get(reason, 0) + 1
                if polarity == "negative":
                    report.f_rejected_negatives += 1
                continue
            if polarity == "negative":
                if label not in {"D", "E"}:
                    report.rejected += 1
                    continue
                out = dict(record)
                out["label"] = label
                out["oracle_label_raw"] = raw_label
                out["validation"] = {"engine": "batch_oracle_docker", "label": label}
                accepted.append(out)
                report.accepted += 1
                continue
            if label != "A" or raw_label != "A":
                report.rejected += 1
                reason = f"perf_outputs_diverge_intended_positive:{raw_label}/{label}"
                report.rejected_reasons[reason] = report.rejected_reasons.get(reason, 0) + 1
                continue
            cost_truth = result.get("cost_truth") or {}
            measurements = cost_truth.get("measurements") or {}
            ref_meas = measurements.get("reference") or {}
            cand_meas = measurements.get("candidate") or {}
            if not ref_meas or not cand_meas:
                report.rejected += 1
                report.rejected_reasons["missing_measurements"] = (
                    report.rejected_reasons.get("missing_measurements", 0) + 1
                )
                continue
            largest_key = str(max(sizes))
            ref_last = ref_meas[largest_key]
            cand_last = cand_meas[largest_key]
            ref_cpu = float(ref_last.get("cpu_s", 0.0))
            cand_cpu = float(cand_last.get("cpu_s", 0.0))
            ref_peak = float(ref_last.get("peak_bytes", 0.0))
            cand_peak = float(cand_last.get("peak_bytes", 0.0))
            time_speedup = ref_cpu / max(cand_cpu, 1e-12)
            memory_gain = ref_peak / max(cand_peak, 1.0)
            time_series = {
                "reference_cpu_s": [float(ref_meas[str(size)]["cpu_s"]) for size in sizes],
                "candidate_cpu_s": [float(cand_meas[str(size)]["cpu_s"]) for size in sizes],
                "reference_peak_bytes": [int(ref_meas[str(size)]["peak_bytes"]) for size in sizes],
                "candidate_peak_bytes": [int(cand_meas[str(size)]["peak_bytes"]) for size in sizes],
            }
            user_sizes = [int(size) for size in record.get("sizes", sizes)]
            if sizes != tuple(user_sizes):
                record["sizes"] = list(sizes)
            opaque = bool(record.get("opaque_dominant"))
            already_optimal = bool(record.get("already_optimal"))
            expected_metric = str((record.get("metadata") or {}).get("expected_metric", "time"))
            if opaque:
                out = dict(record)
                out["label"] = "UNKNOWN"
                out["polarity"] = "abstain"
                out["optimality"] = "abstain"
                out["already_optimal"] = False
                out["opaque_dominant"] = True
                out["validation"] = {
                    "engine": "batch_oracle_docker",
                    "image": self.image,
                    "network": "none",
                    "oracle_label": label,
                    "outputs_equal": True,
                    "reason": "opaque_dominant_abstention_attendue",
                    "sandbox": dict((result.get("trace") or {}).get("sandbox") or {}),
                }
                out["gain"] = {
                    "sizes": list(sizes),
                    "time_speedup_largest": round(time_speedup, 6),
                    "memory_gain_largest": round(memory_gain, 6),
                    **time_series,
                }
                out["hotspot"] = annotate_hotspot(
                    str(record.get("reference_source", "")),
                    record.get("reference_name"),
                    "opaque_io",
                )
                accepted.append(out)
                report.accepted += 1
                continue
            if already_optimal:
                time_ratio = cand_cpu / max(ref_cpu, 1e-12)
                if time_ratio > 5.0:
                    report.rejected += 1
                    report.rejected_reasons["already_optimal_too_slow"] = (
                        report.rejected_reasons.get("already_optimal_too_slow", 0) + 1
                    )
                    continue
                out = dict(record)
                out["label"] = "A"
                out["polarity"] = "positive"
                out["optimality"] = "already_optimal"
                out["already_optimal"] = True
                out["complexity_class"] = cost_truth.get("complexity_class")
                out["reference_complexity_class"] = cost_truth.get("reference_complexity_class")
                out["validation"] = {
                    "engine": "batch_oracle_docker",
                    "image": self.image,
                    "network": "none",
                    "outputs_equal": True,
                    "oracle_label": label,
                    "sandbox": dict((result.get("trace") or {}).get("sandbox") or {}),
                }
                out["gain"] = {
                    "sizes": list(sizes),
                    "time_speedup_largest": round(time_speedup, 6),
                    "memory_gain_largest": round(memory_gain, 6),
                    **time_series,
                }
                out["hotspot"] = annotate_hotspot(
                    str(record.get("reference_source", "")),
                    record.get("reference_name"),
                    "already_optimal",
                )
                accepted.append(out)
                report.accepted += 1
                continue
            # Paire avant/apres: gain mesure strict.
            gain_ok = time_speedup >= 1.3
            if expected_metric == "memory_or_time":
                gain_ok = gain_ok or memory_gain >= 1.5
            if not gain_ok or (expected_metric != "memory_or_time" and time_speedup < 1.05):
                report.rejected += 1
                reason = (
                    f"gain_insuffisant:{template_of(record)}:"
                    f"{time_speedup:.2f}x/{memory_gain:.2f}mem"
                )
                report.rejected_reasons[reason] = report.rejected_reasons.get(reason, 0) + 1
                continue
            out = dict(record)
            out["label"] = label
            out["polarity"] = "positive"
            out["optimality"] = "improvable"
            out["already_optimal"] = False
            out["opaque_dominant"] = False
            out["complexity_class"] = cost_truth.get("complexity_class")
            out["reference_complexity_class"] = cost_truth.get("reference_complexity_class")
            out["validation"] = {
                "engine": "batch_oracle_docker",
                "image": self.image,
                "network": "none",
                "outputs_equal": True,
                "oracle_label": label,
                "sandbox": dict((result.get("trace") or {}).get("sandbox") or {}),
            }
            out["gain"] = {
                "sizes": list(sizes),
                "time_speedup_largest": round(time_speedup, 6),
                "memory_gain_largest": round(memory_gain, 6),
                **time_series,
            }
            out["hotspot"] = annotate_hotspot(
                str(record.get("reference_source", "")),
                record.get("reference_name"),
                str((record.get("metadata") or {}).get("anti_pattern") or ""),
            )
            accepted.append(out)
            report.accepted += 1
        report.containers_launched = int(self.batch.stats.containers_launched)
        report.duration_s = time.perf_counter() - started
        return accepted, report


def template_of(record: Mapping[str, Any]) -> str:
    return str(record.get("template_family") or record.get("template") or "unknown")


def generate_filtered_dup(
    target: int,
    *,
    engine: StrictDockerFilter,
    seed: int = 0,
    batch_size: int = 28,
    max_candidates: int | None = None,
    start_family: int = 0,
    progress: Any | None = None,
) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    """Genere et filtre jusqu'a ``target`` exemples dup_v2 acceptes."""
    accepted: list[dict[str, Any]] = []
    candidates_buffer: list[DupCandidate] = []
    reports: list[dict[str, Any]] = []
    seen_ids: set[str] = set()
    produced = 0
    max_candidates = max_candidates or max(target * 2, target + 32)
    family_index = start_family
    while len(accepted) < target and produced < max_candidates:
        for cand in render_dup_family(family_index, seed=seed):
            if produced >= max_candidates or len(candidates_buffer) >= batch_size:
                break
            if cand.record["example_id"] in seen_ids:
                continue
            seen_ids.add(cand.record["example_id"])
            candidates_buffer.append(cand)
            produced += 1
        if len(candidates_buffer) >= batch_size or (
            produced >= max_candidates and candidates_buffer
        ):
            accepted_batch, report = engine.filter_dup_candidates(
                candidates_buffer, batch_size=batch_size
            )
            accepted.extend(accepted_batch)
            reports.append(report.to_dict())
            candidates_buffer = []
            if progress is not None:
                progress(len(accepted), produced, reports[-1])
        family_index += 1
        if family_index - start_family > max_candidates + 16:
            break
    return accepted[:target], {"reports": reports, "candidates_generated": produced}


def generate_filtered_perf(
    target: int,
    *,
    engine: StrictDockerFilter,
    seed: int = 0,
    batch_size: int = 24,
    max_candidates: int | None = None,
    start_index: int = 0,
    progress: Any | None = None,
    counts: dict[str, int] | None = None,
) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    """Genere et filtre jusqu'a ``target`` exemples perf_v2 acceptes."""
    accepted: list[dict[str, Any]] = []
    buffer: list[PerfCandidate] = []
    reports: list[dict[str, Any]] = []
    seen: set[str] = set()
    produced = 0
    max_candidates = max_candidates or max(int(target * 2.2), target + 48)
    index = start_index
    optimized_counter = 0
    optimal_counter = 0
    opaque_counter = 0
    counters = counts or {}
    if counters:
        optimized_counter = int(counters.get("optimized_counter", 0))
        optimal_counter = int(counters.get("optimal_counter", 0))
        opaque_counter = int(counters.get("opaque_counter", 0))
    while len(accepted) < target and produced < max_candidates:
        slot = (index + seed) % PERF_CYCLE_LEN
        cand = render_perf_candidate(
            index,
            seed=seed,
            optimized_counter=optimized_counter,
            optimal_counter=optimal_counter,
            opaque_counter=opaque_counter,
        )
        if slot < OPTIMIZED_SLOTS:
            optimized_counter += 1
        elif slot < OPTIMIZED_SLOTS + ALREADY_OPTIMAL_SLOTS:
            optimal_counter += 1
        else:
            opaque_counter += 1
        index += 1
        if cand.record["example_id"] in seen:
            continue
        seen.add(cand.record["example_id"])
        buffer.append(cand)
        produced += 1
        if len(buffer) < batch_size and produced < max_candidates:
            continue
        accepted_batch, report = engine.filter_perf_candidates(buffer, batch_size=batch_size)
        accepted.extend(accepted_batch)
        reports.append(report.to_dict())
        buffer = []
        if progress is not None:
            progress(len(accepted), produced, reports[-1])
    if buffer:
        accepted_batch, report = engine.filter_perf_candidates(buffer, batch_size=batch_size)
        accepted.extend(accepted_batch)
        reports.append(report.to_dict())
        if progress is not None:
            progress(len(accepted), produced, reports[-1])
    accepted = accepted[:target]
    counters_after = {
        "optimized_counter": optimized_counter,
        "optimal_counter": optimal_counter,
        "opaque_counter": opaque_counter,
        "next_index": index,
    }
    if counts is not None:
        counts.update(counters_after)
    return accepted, {
        "reports": reports,
        "candidates_generated": produced,
        "counters": counters_after,
    }


# --- Hook batch LLM hors-ligne ---------------------------------------------


def load_llm_batch_jsonl(path: str | Path) -> list[dict[str, Any]]:
    """Charge un lot JSONL genere par sous-modele (dup/perf) sans l'executer."""
    source = Path(path)
    if not source.is_file():
        raise FileNotFoundError(f"lot LLM introuvable: {source}")
    records: list[dict[str, Any]] = []
    for line_no, line in enumerate(source.read_text(encoding="utf-8").splitlines(), 1):
        if not line.strip():
            continue
        try:
            raw = json.loads(line)
        except ValueError as exc:
            raise ValueError(f"JSONL invalide ligne {line_no}: {exc}") from exc
        if not isinstance(raw, dict):
            continue
        records.append(raw)
    return records


def prepare_llm_candidates(
    records: Sequence[Mapping[str, Any]],
    *,
    default_kind: str = "dup",
    seed: int = 0,
) -> tuple[list[DupCandidate], list[PerfCandidate]]:
    """Normalise un lot LLM en candidats soumis au meme filtre strict."""
    dup_candidates: list[DupCandidate] = []
    perf_candidates: list[PerfCandidate] = []
    for index, raw in enumerate(records):
        kind = str(raw.get("kind") or raw.get("axis") or default_kind).lower()
        domain = str(raw.get("domain") or "unspecified_domain")
        template = str(raw.get("template") or ("llm_candidate" if kind != "perf" else "llm_perf"))
        record_id = str(raw.get("id") or raw.get("example_id") or f"llm-{index:05d}")
        source = str(raw.get("source") or "llm")
        provenance = str(raw.get("provenance") or f"llm_batch:{record_id}")
        if kind == "perf" or "reference_source" in raw:
            ref = raw.get("reference_source") or raw.get("before_source") or raw.get("left_source")
            cand = raw.get("candidate_source") or raw.get("after_source") or raw.get("right_source")
            if not isinstance(ref, str) or not isinstance(cand, str):
                continue
            try:
                ast.parse(ref)
                ast.parse(cand)
            except SyntaxError:
                continue
            target = str(
                raw.get("target")
                or ("already_optimal" if raw.get("already_optimal") else "optimized")
            )
            polarity = str(
                raw.get("polarity") or ("abstain" if raw.get("opaque_dominant") else "positive")
            )
            already = bool(raw.get("already_optimal", target == "already_optimal"))
            opaque = bool(raw.get("opaque_dominant", target == "opaque_abstain"))
            sizes = tuple(int(s) for s in raw.get("sizes", DEFAULT_PERF_SIZES))
            family_id = str(raw.get("problem_family") or f"llm-perf:{record_id}")
            record = _perf_record(
                domain=domain,
                family_id=family_id,
                index=index,
                template=template,
                ref_source=ref,
                cand_source=cand,
                fn_name=str(
                    raw.get("function_name") or raw.get("reference_name") or _guess_fn(ref)
                ),
                sizes=sizes,
                target=target,
                polarity=polarity,
                opaque_dominant=opaque,
                already_optimal=already,
                expected_metric=str(raw.get("expected_metric") or "time"),
                metadata={"llm": True, "record_id": record_id},
                source=source,
            )
            record["provenance"] = provenance
            if "template_family" in raw:
                record["template_family"] = str(raw["template_family"])
            perf_candidates.append(PerfCandidate(record=record, sizes=sizes))
        else:
            left = raw.get("left_source") or raw.get("source_a")
            right = raw.get("right_source") or raw.get("source_b")
            if not isinstance(left, str) or not isinstance(right, str):
                continue
            try:
                ast.parse(left)
                ast.parse(right)
            except SyntaxError:
                continue
            polarity = str(raw.get("polarity") or "positive")
            if polarity not in {"positive", "negative"}:
                continue
            left_name = raw.get("left_name") or _guess_fn(left)
            right_name = raw.get("right_name") or _guess_fn(right)
            family_id = str(raw.get("problem_family") or f"llm-dup:{record_id}")
            vectors = raw.get("vectors")
            record = _dup_record(
                domain=domain,
                family_id=family_id,
                variant_name=str(raw.get("variant_name") or template),
                index=index + seed,
                template_suffix=template,
                left_source=left,
                right_source=right,
                left_name=str(left_name),
                right_name=str(right_name),
                polarity=polarity,
                clone_type=str(raw.get("clone_type") or "Type-3"),
                metadata={
                    "llm": True,
                    "record_id": record_id,
                    "negative_kind": raw.get("negative_kind"),
                    "rewrite": raw.get("rewrite"),
                },
                source=source,
            )
            record["provenance"] = provenance
            if "template_family" in raw:
                record["template_family"] = str(raw["template_family"])
            candidate_vectors = (
                [list(v) for v in vectors]
                if isinstance(vectors, list) and vectors
                else [list(v) for v in STANDARD_VECTORS]
            )
            dup_candidates.append(
                DupCandidate(record=record, vectors=candidate_vectors, expected_polarity=polarity)
            )
    return dup_candidates, perf_candidates


def _guess_fn(source: str) -> str:
    try:
        tree = ast.parse(source)
    except SyntaxError:
        return ""
    for node in ast.walk(tree):
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            return node.name
    return ""


def process_llm_batch(
    path: str | Path,
    *,
    engine: StrictDockerFilter,
    default_kind: str = "dup",
    batch_size: int = 28,
) -> dict[str, Any]:
    """Ingere un lot LLM et le soumet au meme filtre Docker strict."""
    records = load_llm_batch_jsonl(path)
    dup_candidates, perf_candidates = prepare_llm_candidates(records, default_kind=default_kind)
    accepted_dup: list[dict[str, Any]] = []
    accepted_perf: list[dict[str, Any]] = []
    dup_report = None
    perf_report = None
    if dup_candidates:
        accepted_dup, rep = engine.filter_dup_candidates(dup_candidates, batch_size=batch_size)
        dup_report = rep.to_dict()
    if perf_candidates:
        accepted_perf, rep = engine.filter_perf_candidates(
            perf_candidates, batch_size=max(1, min(24, len(perf_candidates)))
        )
        perf_report = rep.to_dict()
    return {
        "input_records": len(records),
        "dup_candidates": len(dup_candidates),
        "perf_candidates": len(perf_candidates),
        "dup_accepted": accepted_dup,
        "perf_accepted": accepted_perf,
        "dup_report": dup_report,
        "perf_report": perf_report,
    }


async def process_llm_batch_async(
    path: str | Path,
    *,
    engine: StrictDockerFilter,
    default_kind: str = "dup",
    batch_size: int = 28,
) -> dict[str, Any]:
    """Variante asynchrone hors-ligne (thread worker borne)."""
    return await asyncio.to_thread(
        process_llm_batch,
        path,
        engine=engine,
        default_kind=default_kind,
        batch_size=batch_size,
    )
