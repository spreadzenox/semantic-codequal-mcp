"""Banque paramétrique synthétique multi-domaines pour ``dup_v2`` et ``perf_v2``."""

from __future__ import annotations

from .engine import get_domain_module, iter_dup_records, iter_perf_records, make_inputs
from .registry import DOMAIN_MODULES, DOMAINS, DUP_FAMILIES, PERF_FAMILIES

__all__ = [
    "DOMAINS",
    "DOMAIN_MODULES",
    "DUP_FAMILIES",
    "PERF_FAMILIES",
    "get_domain_module",
    "iter_dup_records",
    "iter_perf_records",
    "make_inputs",
]
