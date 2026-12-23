"""Registre des 30 domaines métiers et algorithmiques de la banque de seeds."""

from __future__ import annotations

import importlib
from typing import Any

DOMAINS: list[str] = [
    "finance",
    "bioinformatics",
    "chemistry",
    "parsing",
    "sql_etl",
    "nlp",
    "graphs",
    "networking",
    "crypto_encoding",
    "geometry",
    "scheduling",
    "caching",
    "timeseries",
    "signal_image",
    "ecommerce",
    "logistics",
    "gamedev",
    "auth_rbac",
    "observability",
    "database",
    "compression",
    "linalg",
    "statistics",
    "text_diff",
    "search_trie",
    "workflow_dag",
    "iot_streams",
    "billing_ledger",
    "ranking_recsys",
    "config_validation",
]


def _load_modules() -> dict[str, Any]:
    loaded: dict[str, Any] = {}
    for name in DOMAINS:
        loaded[name] = importlib.import_module(f".domains.{name}", __package__)
    return loaded


DOMAIN_MODULES: dict[str, Any] = _load_modules()

DUP_FAMILIES: dict[str, tuple[str, ...]] = {
    name: tuple(mod.DUP_FAMILIES) for name, mod in DOMAIN_MODULES.items()
}
PERF_FAMILIES: dict[str, tuple[str, ...]] = {
    name: tuple(mod.PERF_FAMILIES) for name, mod in DOMAIN_MODULES.items()
}
