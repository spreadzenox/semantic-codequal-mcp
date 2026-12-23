"""Composition paramétrique des records de duplication et de performance."""

from __future__ import annotations

from collections.abc import Iterator
from typing import Any

from .dup_renderer import render_dup_record
from .perf_renderer import render_perf_record
from .registry import DOMAIN_MODULES, DOMAINS


def _check_count(count_per_domain: int) -> int:
    if isinstance(count_per_domain, bool) or not isinstance(count_per_domain, int):
        raise TypeError("count_per_domain doit être un entier")
    if count_per_domain < 0:
        raise ValueError("count_per_domain doit être >= 0")
    return count_per_domain


def iter_dup_records(seed: int = 42, count_per_domain: int = 10) -> Iterator[dict[str, Any]]:
    """Itère les records de duplication de façon déterministe et sans collision."""

    count = _check_count(count_per_domain)
    for domain in DOMAINS:
        mod = DOMAIN_MODULES[domain]
        specs = tuple(mod.DUP_SPECS)
        for index in range(count):
            spec = specs[index % len(specs)]
            occurrence = index // len(specs)
            yield render_dup_record(
                mod,
                spec,
                seed=int(seed),
                index=index,
                occurrence=occurrence,
                slot=index,
            )


def iter_perf_records(seed: int = 42, count_per_domain: int = 10) -> Iterator[dict[str, Any]]:
    """Itère les records de performance CPU/RAM de façon déterministe."""

    count = _check_count(count_per_domain)
    for domain in DOMAINS:
        mod = DOMAIN_MODULES[domain]
        specs = tuple(mod.PERF_SPECS)
        for index in range(count):
            spec = specs[index % len(specs)]
            occurrence = index // len(specs)
            yield render_perf_record(
                mod,
                spec,
                seed=int(seed),
                index=index,
                occurrence=occurrence,
            )


def make_inputs(domain: str, size: int, seed: int) -> dict[str, Any]:
    """Construit les entrées déterministes d'un domaine pour une taille donnée."""

    if domain not in DOMAIN_MODULES:
        raise ValueError(f"domaine inconnu: {domain!r}")
    return DOMAIN_MODULES[domain].make_inputs(int(size), int(seed))


def get_domain_module(domain: str) -> Any:
    if domain not in DOMAIN_MODULES:
        raise ValueError(f"domaine inconnu: {domain!r}")
    return DOMAIN_MODULES[domain]
