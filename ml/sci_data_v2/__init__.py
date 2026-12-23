"""Usine de donnees massive v2 (dup_v2 / perf_v2) pour la campagne 2 x >= 10 Go."""

from .oss_catalog import ALLOWED_SPDX, CatalogRepository, build_curated_catalog, catalog_stats
from .schema import (
    DATASET_DUP,
    DATASET_PERF,
    DATASETS,
    LOGICAL_TARGET_BYTES_PER_DATASET,
    SPLITS,
    VALIDATION_SUBSPLITS,
)

__all__ = [
    "ALLOWED_SPDX",
    "CatalogRepository",
    "DATASETS",
    "DATASET_DUP",
    "DATASET_PERF",
    "LOGICAL_TARGET_BYTES_PER_DATASET",
    "SPLITS",
    "VALIDATION_SUBSPLITS",
    "build_curated_catalog",
    "catalog_stats",
]
