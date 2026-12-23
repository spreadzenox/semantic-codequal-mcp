"""Strates par partition (v2.1) et seuils bloquants de production.

Un seul point de verite pour :

* le comptage des strates ``dup_v2`` (labels A..F, Type-1..4, taches
  function/fragment/retrieval, factorable, boilerplate, hard_negative, pools de
  retrieval) et ``perf_v2`` (classes CPU/pic 0..6, optimal, actionable,
  opaque, incertain) ;
* les seuils exiges par la correction v2.1, verifies par ``verify_v2`` quand le
  manifeste racine porte ``data_version == "v2.1"``.
"""

from __future__ import annotations

import math
from collections import Counter, defaultdict
from collections.abc import Mapping
from typing import Any

from .schema import DATASET_DUP, DATASET_PERF, SPLITS

DATA_VERSION_V21 = "v2.1"
DATA_VERSION_V22 = "v2.2"
DATA_VERSION_V23 = "v2.3"
DATA_VERSION_CURRENT = DATA_VERSION_V23
EVAL_SPLITS: tuple[str, ...] = tuple(split for split in SPLITS if split != "train")
CLASS_CODES_RANGE: tuple[int, ...] = tuple(range(7))

DUP_MIN_A_TRAIN = 1500
DUP_MIN_A_EVAL = 180
DUP_MIN_D_EVAL = 180
DUP_MIN_F_TRAIN = 120
DUP_MIN_F_EVAL = 40
DUP_MIN_RETRIEVAL_QUERIES = 30
DUP_RETRIEVAL_POOL_MIN = 40
DUP_RETRIEVAL_POOL_MAX = 60
DUP_RETRIEVAL_RELEVANT_MAX = 3
DUP_RETRIEVAL_QUERY_SPLITS: tuple[str, ...] = ("tune", "audit", "test")
PERF_MIN_OPAQUE_TOTAL = 400
PERF_MIN_OPAQUE_SPLIT = 50
PERF_OPAQUE_SPLITS: tuple[str, ...] = ("tune", "audit", "test")
PERF_MIN_OPTIMAL_AUDIT_TEST = 250

# Seuils bloquants v2.3 : cibles appariées g_cpu/g_ram, Pareto conservateur.
V23_TARGET35_COVERAGE_MIN = 0.90
V23_CPU_GAIN_THRESHOLD = math.log(2.0)
V23_RAM_GAIN_THRESHOLD = -math.log(0.70)
V23_ACTIONABLE_MIN: dict[str, int] = {
    "train": 1_000,
    "tune": 150,
    "audit": 200,
    "test": 200,
}
V23_MAX_DISK_BYTES = 20 * 1024**3
V23_MIN_LOGICAL_BYTES = 10_000_000_000


def dup_row_keys(row: Mapping[str, Any]) -> list[str]:
    keys = [
        f"label:{row.get('label')}",
        f"task:{row.get('task')}",
        f"relation:{row.get('relation')}",
    ]
    if row.get("clone_type") in (1, 2, 3, 4):
        keys.append(f"type:{row['clone_type']}")
    if row.get("factorable") is True:
        keys.append("factorable")
    if row.get("boilerplate") is True:
        keys.append("boilerplate")
    if row.get("hard_negative") is True:
        keys.append("hard_negative")
    if row.get("label") == "F" and all(
        row.get(key) is None for key in ("duplicate", "factorable", "relevant")
    ):
        keys.append("F_three_nulls")
    if (
        row.get("task") == "fragment"
        and row.get("relation") == "intra_fn"
        and row.get("clone_type") == 3
        and row.get("label") in {"A", "B", "C"}
        and _gold_pairs_exact(row)
    ):
        keys.append("type3_intra_gold_pairs")
    return keys


def _gold_pairs_exact(row: Mapping[str, Any]) -> bool:
    pairs = row.get("gold_pairs") or []
    if not pairs:
        return False
    for left, right in pairs:
        for span, side in ((left, row.get("left") or {}), (right, row.get("right") or {})):
            region = side.get("region") or {}
            if not (
                int(region.get("start_byte", -1))
                <= int(span["start_byte"])
                <= int(span["end_byte"])
                <= int(region.get("end_byte", -1))
            ):
                return False
    return True


def perf_row_keys(row: Mapping[str, Any]) -> list[str]:
    keys: list[str] = []
    classes = row.get("classes") or [None, None]
    if classes[0] is not None:
        keys.append(f"cpu:{classes[0]}")
    if len(classes) > 1 and classes[1] is not None:
        keys.append(f"peak_ram:{classes[1]}")
    if row.get("optimal") is True:
        keys.append("optimal")
    if row.get("actionable") is True:
        keys.append("actionable")
    if row.get("uncertain") is True:
        keys.append("uncertain")
    if any(row.get("opaque") or []):
        keys.append("opaque")
        if (
            row.get("uncertain") is True
            and row.get("optimal") is None
            and row.get("actionable") is None
            and list(classes) == [None, None]
        ):
            keys.append("opaque_well_formed")
    return keys


class StrataCounter:
    """Accumulateur en flux des strates par partition."""

    def __init__(self, dataset: str) -> None:
        self.dataset = dataset
        self.by_split: dict[str, Counter[str]] = defaultdict(Counter)
        self.optimal_repos: dict[str, set[str]] = defaultdict(set)
        self.queries: dict[str, dict[str, list[bool]]] = defaultdict(dict)
        self.query_splits: dict[str, set[str]] = defaultdict(set)

    def add(self, row: Mapping[str, Any]) -> None:
        split = str(row.get("split"))
        counter = self.by_split[split]
        counter["rows"] += 1
        if self.dataset == DATASET_DUP:
            counter.update(dup_row_keys(row))
            query_id = row.get("query_id")
            if row.get("task") == "retrieval" and isinstance(query_id, str):
                info = self.queries[split].setdefault(query_id, [False, False, 0, 0])
                if row.get("relevant") is True:
                    info[0] = True
                    info[2] += 1
                elif row.get("relevant") is False:
                    info[1] = True
                    info[3] += 1
                self.query_splits[query_id].add(split)
        else:
            counter.update(perf_row_keys(row))
            if row.get("optimal") is True:
                self.optimal_repos[split].add(str(row.get("repo")))

    def matrix(self) -> dict[str, dict[str, int]]:
        out: dict[str, dict[str, int]] = {}
        for split in SPLITS:
            counter = Counter(self.by_split.get(split, Counter()))
            if self.dataset == DATASET_DUP:
                pools = self.queries.get(split, {})
                counter["retrieval_queries"] = len(pools)
                counter["retrieval_queries_with_relevant"] = sum(1 for v in pools.values() if v[0])
                counter["retrieval_queries_with_distractor"] = sum(
                    1 for v in pools.values() if v[1]
                )
                sizes = [int(v[2]) + int(v[3]) for v in pools.values() if len(v) >= 4]
                rels = [int(v[2]) for v in pools.values() if len(v) >= 4]
                counter["retrieval_pool_min"] = min(sizes, default=0)
                counter["retrieval_pool_max"] = max(sizes, default=0)
                counter["retrieval_relevant_min"] = min(rels, default=0)
                counter["retrieval_relevant_max"] = max(rels, default=0)
            else:
                counter["optimal_distinct_repos"] = len(self.optimal_repos.get(split, set()))
            out[split] = dict(sorted(counter.items()))
        return out

    def leaked_queries(self) -> list[str]:
        return sorted(q for q, splits in self.query_splits.items() if len(splits) > 1)


def check_dup_strata(
    matrix: Mapping[str, Mapping[str, int]], leaked_queries: list[str]
) -> list[str]:
    failures: list[str] = []

    def need(split: str, key: str, minimum: int) -> None:
        value = int(matrix.get(split, {}).get(key, 0))
        if value < minimum:
            failures.append(f"dup_v2/{split}: {key}={value} < {minimum}")

    need("train", "label:A", DUP_MIN_A_TRAIN)
    need("train", "F_three_nulls", DUP_MIN_F_TRAIN)
    for split in SPLITS:
        for clone_type in (1, 2, 3, 4):
            need(split, f"type:{clone_type}", 1)
        for task in ("function", "fragment", "retrieval"):
            need(split, f"task:{task}", 1)
        need(split, "type3_intra_gold_pairs", 1)
        need(split, "label:B", 1)
        need(split, "hard_negative", 1)
        need(split, "boilerplate", 1)
        need(split, "factorable", 1)
        if int(matrix.get(split, {}).get("label:F", 0)) != int(
            matrix.get(split, {}).get("F_three_nulls", 0)
        ):
            failures.append(f"dup_v2/{split}: F sans trois nulls")
        queries = int(matrix.get(split, {}).get("retrieval_queries", 0))
        with_relevant = int(matrix.get(split, {}).get("retrieval_queries_with_relevant", 0))
        if with_relevant != queries:
            failures.append(f"dup_v2/{split}: requete retrieval sans document pertinent")
        if queries:
            pool_min = int(matrix.get(split, {}).get("retrieval_pool_min", 0))
            pool_max = int(matrix.get(split, {}).get("retrieval_pool_max", 0))
            if pool_min < DUP_RETRIEVAL_POOL_MIN:
                failures.append(
                    f"dup_v2/{split}: retrieval_pool_min={pool_min} "
                    f"< {DUP_RETRIEVAL_POOL_MIN}"
                )
            if pool_max > DUP_RETRIEVAL_POOL_MAX:
                failures.append(
                    f"dup_v2/{split}: retrieval_pool_max={pool_max} "
                    f"> {DUP_RETRIEVAL_POOL_MAX}"
                )
            rel_max = int(matrix.get(split, {}).get("retrieval_relevant_max", 0))
            if rel_max > DUP_RETRIEVAL_RELEVANT_MAX:
                failures.append(
                    f"dup_v2/{split}: retrieval_relevant_max={rel_max} "
                    f"> {DUP_RETRIEVAL_RELEVANT_MAX}"
                )
    for split in EVAL_SPLITS:
        need(split, "label:A", DUP_MIN_A_EVAL)
        need(split, "label:D", DUP_MIN_D_EVAL)
        need(split, "F_three_nulls", DUP_MIN_F_EVAL)
    for split in DUP_RETRIEVAL_QUERY_SPLITS:
        need(split, "retrieval_queries", DUP_MIN_RETRIEVAL_QUERIES)
    if leaked_queries:
        failures.append(f"dup_v2: query_id partages entre splits: {len(leaked_queries)}")
    return failures


def check_perf_strata(matrix: Mapping[str, Mapping[str, int]]) -> list[str]:
    failures: list[str] = []

    def need(split: str, key: str, minimum: int) -> None:
        value = int(matrix.get(split, {}).get(key, 0))
        if value < minimum:
            failures.append(f"perf_v2/{split}: {key}={value} < {minimum}")

    for split in SPLITS:
        for code in CLASS_CODES_RANGE:
            need(split, f"cpu:{code}", 1)
            need(split, f"peak_ram:{code}", 1)
        opaque = int(matrix.get(split, {}).get("opaque", 0))
        if int(matrix.get(split, {}).get("opaque_well_formed", 0)) != opaque:
            failures.append(f"perf_v2/{split}: ligne opaque mal formee")
    for split in PERF_OPAQUE_SPLITS:
        need(split, "opaque", PERF_MIN_OPAQUE_SPLIT)
    total_opaque = sum(int(matrix.get(split, {}).get("opaque", 0)) for split in SPLITS)
    if total_opaque < PERF_MIN_OPAQUE_TOTAL:
        failures.append(f"perf_v2: opaque total {total_opaque} < {PERF_MIN_OPAQUE_TOTAL}")
    for split in ("audit", "test"):
        need(split, "optimal", PERF_MIN_OPTIMAL_AUDIT_TEST)
        need(split, "optimal_distinct_repos", PERF_MIN_OPTIMAL_AUDIT_TEST)
    return failures


def check_strata(dataset: str, counter: StrataCounter) -> list[str]:
    if dataset == DATASET_DUP:
        return check_dup_strata(counter.matrix(), counter.leaked_queries())
    if dataset == DATASET_PERF:
        return check_perf_strata(counter.matrix())
    return [f"dataset inconnu: {dataset}"]


__all__ = [
    "DATA_VERSION_CURRENT",
    "DATA_VERSION_V21",
    "DATA_VERSION_V22",
    "DATA_VERSION_V23",
    "V23_ACTIONABLE_MIN",
    "V23_CPU_GAIN_THRESHOLD",
    "V23_MAX_DISK_BYTES",
    "V23_MIN_LOGICAL_BYTES",
    "V23_RAM_GAIN_THRESHOLD",
    "V23_TARGET35_COVERAGE_MIN",
    "StrataCounter",
    "check_dup_strata",
    "check_perf_strata",
    "check_strata",
    "dup_row_keys",
    "perf_row_keys",
]
