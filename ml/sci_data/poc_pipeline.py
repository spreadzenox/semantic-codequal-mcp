"""Orchestration complete Phase 3 POC -> ``data/poc_v1`` (0 $ GPU, 0 cargo).

Pipeline:

* collecte 5 depots epingles du micro-lot + 12-14 depots Python permissifs
  additionnels, audit SPDX strict a chaque revision, extraction AST et plafond
  de 15 % par depot (echantillonnage deterministe stratifie longueur/imbrication);
* minage Git reel (refactor/dedup/extract/perf) sans execution ni checkout;
* generation d'un POC de 12 000-20 000 exemples: duplication (OSS/OSS, chunks,
  Git, mutations positives/negatives), cout CPU/RAM/optimalite (dont
  concatenation de chaines en boucle et commits perf) et chaines R3->R0;
* evaluation par lots Docker via ``batch_oracle.BatchOracle`` (cache SHA-256),
  JobQueue + HostResourceGuard + ProjectQuota, checkpoints et reprise;
* splits anti-fuite 65/20/15 par composantes, sous-splits validation
  (tune/calib_temp/calib_conformal/audit), manifeste SHA-256 et rapport.
"""

from __future__ import annotations

import argparse
import ast
import hashlib
import json
import math
import os
import platform
import shutil
import subprocess
import sys
import tempfile
import time
from collections import Counter, defaultdict
from collections.abc import Callable, Mapping, Sequence
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from sci_bench.metrics import SEMANTIC_LABELS, normalize_cost_class
from sci_data import collector, git_miner, mutators
from sci_data.batch_oracle import (
    BatchOracle,
    CostPairRequest,
    SemanticPairRequest,
    verify_batch_parity,
)
from sci_data.collector import (
    PERMISSIVE_SPDX,
    CodeUnit,
    RepositoryCollection,
    collect_prepared_repositories,
    prepare_pinned_repositories,
)
from sci_data.microlot import extra_zero_leakage_check
from sci_data.oracle import (
    function_name_from_source,
    generate_input_vectors,
)
from sci_data.oracle import infer_parameters as mutators_oracle_infer_parameters
from sci_data.queue import (
    HostResourceGuard,
    JobQueue,
    LeaseExpiredError,
    ProjectQuota,
    QueueError,
)
from sci_data.splits import (
    SPLITS,
    assign_splits,
    verify_zero_leakage,
)
from sci_ml_jobs.manifest import (
    build_manifest,
    sha256_file,
    verify_manifest,
    write_manifest,
)

SCHEMA_VERSION = "poc_v1"
DEFAULT_SEED = 42
DEFAULT_OUTPUT = str(Path(__file__).resolve().parents[2] / "data" / "poc_v1")
DEFAULT_WORK = str(Path(__file__).resolve().parents[2] / "data" / "work" / "poc")
DEFAULT_WORKERS = 4
MIN_TOTAL_EXAMPLES = 12_000
MAX_TOTAL_EXAMPLES = 20_000
TARGET_TOTAL_EXAMPLES = 12_000
TARGET_COST_EXAMPLES = 1_300
TARGET_COST_ALREADY_OPTIMAL = 600
TARGET_DEGRADATION_CHAINS = 275
TARGET_SOURCE_UNITS = 6_000
MIN_UNIQUE_FUNCTIONS = 5_500
MIN_SOURCE_UNITS = 5_500
MAX_REPO_SHARE = 0.15
REAL_CODE_MIN_FRACTION = 0.65
DEGRADATION_MIN_CHAINS = 250
DEGRADATION_MIN_LINES = 1_000
COST_MIN_EXAMPLES = 1_200
COST_MIN_ALREADY_OPTIMAL = 450
DUPLICATION_MIN_EXAMPLES = 3_000
DUP_NON_F_NEGATIVE_MIN_FRACTION = 0.25
POSITIVE_MIN_EXAMPLES = 3_000
VALIDATION_SUBSPLITS: tuple[str, ...] = (
    "tune",
    "calib_temp",
    "calib_conformal",
    "audit",
)

EXTRA_REPO_CANDIDATES: tuple[dict[str, str], ...] = (
    {
        "name": "flask",
        "slug": "pallets/flask",
        "url": "https://github.com/pallets/flask.git",
    },
    {
        "name": "werkzeug",
        "slug": "pallets/werkzeug",
        "url": "https://github.com/pallets/werkzeug.git",
    },
    {
        "name": "starlette",
        "slug": "encode/starlette",
        "url": "https://github.com/encode/starlette.git",
    },
    {
        "name": "humanize",
        "slug": "python-humanize/humanize",
        "url": "https://github.com/python-humanize/humanize.git",
    },
    {
        "name": "jinja",
        "slug": "pallets/jinja",
        "url": "https://github.com/pallets/jinja.git",
    },
    {
        "name": "babel",
        "slug": "python-babel/babel",
        "url": "https://github.com/python-babel/babel.git",
    },
    {
        "name": "pydantic",
        "slug": "pydantic/pydantic",
        "url": "https://github.com/pydantic/pydantic.git",
    },
    {
        "name": "marshmallow",
        "slug": "marshmallow-code/marshmallow",
        "url": "https://github.com/marshmallow-code/marshmallow.git",
    },
    {
        "name": "more_itertools",
        "slug": "more-itertools/more-itertools",
        "url": "https://github.com/more-itertools/more-itertools.git",
    },
    {
        "name": "numpy_financial",
        "slug": "numpy/numpy-financial",
        "url": "https://github.com/numpy/numpy-financial.git",
    },
    {
        "name": "urllib3",
        "slug": "urllib3/urllib3",
        "url": "https://github.com/urllib3/urllib3.git",
    },
    {
        "name": "attrs",
        "slug": "python-attrs/attrs",
        "url": "https://github.com/python-attrs/attrs.git",
    },
    {
        "name": "yarl",
        "slug": "aio-libs/yarl",
        "url": "https://github.com/aio-libs/yarl.git",
    },
    {
        "name": "black",
        "slug": "psf/black",
        "url": "https://github.com/psf/black.git",
    },
)

POC_IMPROVABLE_TEMPLATES: tuple[str, ...] = (
    *mutators.IMPROVABLE_TEMPLATES,
    "string_concat_inplace",
)
POC_ALREADY_OPTIMAL_TEMPLATES: tuple[str, ...] = mutators.ALREADY_OPTIMAL_TEMPLATES


class PocPipelineError(Exception):
    """Erreur bloquante du pipeline POC."""


class _Tracker:
    active_workers = 0


def _sha256_text(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def _write_json_atomic(path: Path, payload: Any) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    text = json.dumps(payload, indent=2, sort_keys=True, ensure_ascii=False, allow_nan=False) + "\n"
    fd, tmp_name = tempfile.mkstemp(prefix=".tmp-", suffix=".json", dir=path.parent)
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as handle:
            handle.write(text)
        os.replace(tmp_name, path)
    except Exception:
        Path(tmp_name).unlink(missing_ok=True)
        raise
    return path


def _write_jsonl_atomic(path: Path, records: Sequence[Mapping[str, Any]]) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    lines = [
        json.dumps(_sanitize_json(record), sort_keys=True, ensure_ascii=False, allow_nan=False)
        for record in records
    ]
    fd, tmp_name = tempfile.mkstemp(prefix=".tmp-", suffix=".jsonl", dir=path.parent)
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as handle:
            handle.write("\n".join(lines) + ("\n" if lines else ""))
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(tmp_name, path)
    except Exception:
        Path(tmp_name).unlink(missing_ok=True)
        raise
    return path


def _read_jsonl(path: Path) -> list[dict[str, Any]]:
    if not path.is_file():
        return []
    records: list[dict[str, Any]] = []
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line.strip():
            continue
        item = json.loads(line)
        if isinstance(item, dict):
            records.append(item)
    return records


def combine_source(prelude: str, function_source: str) -> str:
    prelude_clean = prelude.strip()
    function_clean = function_source.rstrip()
    if prelude_clean:
        return f"{prelude_clean}\n\n{function_clean}\n"
    return function_clean + "\n"


def _disk_usage_bytes(path: Path) -> int:
    if not path.exists():
        return 0
    total = 0
    for candidate in path.rglob("*"):
        try:
            if candidate.is_file():
                total += candidate.stat().st_size
        except OSError:
            continue
    return total


def _human_size(num_bytes: int) -> str:
    value = float(num_bytes)
    for unit in ("B", "K", "M", "G", "T"):
        if value < 1024.0 or unit == "T":
            if unit == "B":
                return f"{int(value)}{unit}"
            return f"{value:.1f}{unit}"
        value /= 1024.0
    return f"{num_bytes}B"


def _disk_du_human(path: Path) -> str:
    try:
        proc = subprocess.run(
            ["du", "-sh", str(path)],
            capture_output=True,
            text=True,
            timeout=20.0,
            check=False,
        )
        if proc.returncode == 0 and proc.stdout.strip():
            return proc.stdout.split()[0]
    except (OSError, subprocess.TimeoutExpired):
        pass
    return _human_size(_disk_usage_bytes(path))


def _repo_git_commit(repo_root: Path) -> str:
    try:
        proc = subprocess.run(
            ["git", "-C", str(repo_root), "rev-parse", "HEAD"],
            capture_output=True,
            text=True,
            timeout=10.0,
            check=False,
        )
        if proc.returncode == 0 and proc.stdout.strip():
            return proc.stdout.strip()
    except (OSError, subprocess.TimeoutExpired):
        pass
    return "unknown"


def _repo_git_timestamp(repo_root: Path) -> str:
    try:
        proc = subprocess.run(
            ["git", "-C", str(repo_root), "show", "-s", "--format=%ct", "HEAD"],
            capture_output=True,
            text=True,
            timeout=10.0,
            check=False,
        )
        if proc.returncode == 0 and proc.stdout.strip().isdigit():
            return datetime.fromtimestamp(int(proc.stdout.strip()), tz=UTC).strftime(
                "%Y-%m-%dT%H:%M:%SZ"
            )
    except (OSError, subprocess.TimeoutExpired):
        pass
    return "2026-01-01T00:00:00Z"


def _tool_versions() -> dict[str, Any]:
    versions: dict[str, Any] = {
        "schema": SCHEMA_VERSION,
        "python": platform.python_version(),
        "platform": platform.platform(),
        "collector": "1.0",
        "mutators": "1.0",
        "oracle": "1.0",
        "batch_oracle": "1.0",
        "git_miner": "1.0",
        "metrics": "1.0",
        "image": "python:3.13-alpine",
    }
    try:
        proc = subprocess.run(
            ["docker", "--version"],
            capture_output=True,
            text=True,
            timeout=10.0,
            check=False,
        )
        versions["docker"] = proc.stdout.strip() if proc.returncode == 0 else "unknown"
    except (OSError, subprocess.TimeoutExpired):
        versions["docker"] = "unknown"
    return versions


# ---------------------------------------------------------------------------
# Selection des sources (plafond 15 % par depot, stratification)
# ---------------------------------------------------------------------------


def _nesting_depth(source: str) -> int:
    try:
        tree = ast.parse(source)
    except SyntaxError:
        return 0
    max_depth = 0
    control = (
        ast.If,
        ast.For,
        ast.AsyncFor,
        ast.While,
        ast.Try,
        ast.With,
        ast.AsyncWith,
        ast.FunctionDef,
        ast.AsyncFunctionDef,
        ast.ClassDef,
    )

    def visit(node: ast.AST, depth: int) -> None:
        nonlocal max_depth
        max_depth = max(max_depth, depth)
        for child in ast.iter_child_nodes(node):
            next_depth = depth + 1 if isinstance(child, control) else depth
            visit(child, next_depth)

    visit(tree, 0)
    return max_depth


def _unit_stratum(unit: CodeUnit) -> tuple[str, str]:
    lines = unit.end_line - unit.start_line + 1
    length_bucket = "short" if lines <= 12 else ("medium" if lines <= 35 else "long")
    depth = _nesting_depth(unit.source)
    nesting_bucket = "low" if depth <= 3 else "deep"
    return length_bucket, nesting_bucket


def select_balanced_units(
    units: Sequence[CodeUnit],
    *,
    target: int = TARGET_SOURCE_UNITS,
    max_share: float = MAX_REPO_SHARE,
    kind: str = "function",
) -> dict[str, Any]:
    """Selection deterministe stratifiee avec plafond ``max_share`` par depot.

    Deduplique par SHA-256 de source exacte, plafonne chaque depot a
    ``floor(max_share * target)`` puis echantillonne proportionnellement dans
    les strates (longueur x imbrication) pour equilibrer le corpus.
    """
    if target <= 0:
        raise PocPipelineError("target doit etre > 0")
    if not 0 < max_share < 1:
        raise PocPipelineError("max_share doit etre dans (0, 1)")
    filtered: list[CodeUnit] = []
    for unit in sorted(units, key=lambda item: (item.repo, item.function_id, item.chunk_id)):
        if kind is not None and unit.kind != kind:
            continue
        filtered.append(unit)
    unique: list[CodeUnit] = []
    seen_sources: set[str] = set()
    for unit in filtered:
        digest = _sha256_text(unit.source)
        if digest in seen_sources:
            continue
        seen_sources.add(digest)
        unique.append(unit)
    by_repo: dict[str, list[CodeUnit]] = defaultdict(list)
    for unit in unique:
        by_repo[unit.repo].append(unit)
    cap = max(1, int(math.floor(target * max_share)))
    capped = {repo: min(len(items), cap) for repo, items in by_repo.items()}
    capacity = sum(capped.values())
    effective_target = min(target, capacity)
    quotas: dict[str, int] = {}
    if capacity > 0:
        scale = effective_target / capacity
        remainders: list[tuple[float, str]] = []
        for repo in sorted(capped):
            exact = capped[repo] * scale
            base = min(capped[repo], int(math.floor(exact)))
            quotas[repo] = base
            remainders.append((exact - base, repo))
        missing = effective_target - sum(quotas.values())
        remainders.sort(key=lambda pair: (-pair[0], pair[1]))
        index = 0
        while missing > 0 and remainders:
            _, repo = remainders[index % len(remainders)]
            if quotas[repo] < capped[repo]:
                quotas[repo] += 1
                missing -= 1
            index += 1
            if index > len(remainders) * (effective_target + 1):
                break
    else:
        quotas = dict(capped)
    selected: list[CodeUnit] = []
    per_repo_selected: dict[str, int] = {}
    per_repo_available: dict[str, int] = {}
    for repo in sorted(by_repo):
        items = by_repo[repo]
        per_repo_available[repo] = len(items)
        quota = min(quotas.get(repo, 0), effective_target - len(selected))
        if quota <= 0:
            per_repo_selected[repo] = 0
            continue
        if len(items) <= quota:
            chosen = list(items)
        else:
            strata: dict[tuple[str, str], list[CodeUnit]] = defaultdict(list)
            for unit in items:
                strata[_unit_stratum(unit)].append(unit)
            for bucket in strata.values():
                bucket.sort(
                    key=lambda item: hashlib.sha256(
                        f"{DEFAULT_SEED}:{item.source}".encode()
                    ).hexdigest()
                )
            # Allocation proportionnelle par plus forts restes.
            total_items = len(items)
            allocations: dict[tuple[str, str], int] = {}
            remainders: list[tuple[float, tuple[str, str]]] = []
            for key in sorted(strata):
                exact = quota * len(strata[key]) / total_items
                base = int(math.floor(exact))
                allocations[key] = base
                remainders.append((exact - base, key))
            remaining = quota - sum(allocations.values())
            remainders.sort(key=lambda pair: (-pair[0], pair[1]))
            for _, key in remainders[:remaining]:
                allocations[key] += 1
            chosen = []
            for key in sorted(strata):
                chosen.extend(strata[key][: allocations[key]])
            chosen.sort(key=lambda item: (item.repo, item.function_id, item.chunk_id))
            if len(chosen) < quota:
                chosen_ids = {item.function_id + "|" + item.chunk_id for item in chosen}
                for item in items:
                    if item.function_id + "|" + item.chunk_id in chosen_ids:
                        continue
                    chosen.append(item)
                    if len(chosen) >= quota:
                        break
            chosen = chosen[:quota]
        selected.extend(chosen)
        per_repo_selected[repo] = len(chosen)
    total_selected = len(selected)
    shares = {
        repo: round(count / total_selected, 6) if total_selected else 0.0
        for repo, count in sorted(per_repo_selected.items())
    }
    max_observed = max(shares.values(), default=0.0)
    if total_selected and max_observed > max_share + 1e-9:
        # Trim depot le plus represente jusqu'au respect strict du plafond.
        while total_selected and max_observed > max_share + 1e-9:
            worst_repo = max(shares, key=lambda key: (shares[key], key))
            excess = int(math.ceil(max_observed * total_selected - max_share * total_selected))
            drop_ids = {id(item) for item in selected if item.repo == worst_repo}
            if excess <= 0:
                break
            kept: list[CodeUnit] = []
            dropped = 0
            for item in selected:
                if id(item) in drop_ids and dropped < excess:
                    dropped += 1
                    continue
                kept.append(item)
            if len(kept) == len(selected):
                break
            selected = kept
            total_selected = len(selected)
            per_repo_selected = dict(Counter(item.repo for item in selected))
            shares = {
                repo: round(count / total_selected, 6) if total_selected else 0.0
                for repo, count in sorted(per_repo_selected.items())
            }
            max_observed = max(shares.values(), default=0.0)
    strata_counts = Counter()
    for unit in selected:
        strata_counts["/".join(_unit_stratum(unit))] += 1
    return {
        "units": selected,
        "selected_count": len(selected),
        "available_count": len(unique),
        "effective_target": effective_target,
        "cap_per_repo": cap,
        "per_repo_selected": dict(sorted(per_repo_selected.items())),
        "per_repo_available": dict(sorted(per_repo_available.items())),
        "shares": shares,
        "max_repo_share": max_observed,
        "strata_counts": dict(sorted(strata_counts.items())),
    }


def _filtered_collection(
    collection: RepositoryCollection, units: Sequence[CodeUnit]
) -> RepositoryCollection:
    return RepositoryCollection(
        repo=collection.repo,
        slug=collection.slug,
        commit=collection.commit,
        spdx=collection.spdx,
        license_audit=collection.license_audit,
        units=list(units),
        excluded_files=collection.excluded_files,
        failed_files=collection.failed_files,
        stats=dict(collection.stats),
    )


def _poc_eligible_entries(
    collections: Sequence[RepositoryCollection],
    sources_root: Path,
) -> list[dict[str, Any]]:
    """Selection executable etendue: fonctions top-level et methodes sans self/cls."""
    module_cache: dict[tuple[str, str], git_miner._ModuleEnv] = {}
    entries: list[dict[str, Any]] = []
    seen_ids: set[str] = set()
    for collection in sorted(collections, key=lambda item: item.repo):
        if collection.license_audit.quarantined or collection.spdx not in PERMISSIVE_SPDX:
            continue
        for unit in collection.units:
            if unit.kind != "function" or unit.is_async:
                continue
            if unit.function_id in seen_ids:
                continue
            if unit.name.startswith("__") and unit.name.endswith("__"):
                continue
            try:
                node = ast.parse(unit.source).body[0]
            except (SyntaxError, IndexError):
                continue
            if not isinstance(node, ast.FunctionDef) or node.decorator_list:
                continue
            if any(
                isinstance(child, (ast.Global, ast.Nonlocal, ast.Yield, ast.YieldFrom))
                for child in ast.walk(node)
            ):
                continue
            args_all = list(node.args.posonlyargs) + list(node.args.args)
            used_self = any(
                isinstance(child, ast.Name)
                and child.id in {"self", "cls"}
                and isinstance(child.ctx, ast.Load)
                for child in ast.walk(node)
            )
            if used_self:
                continue
            if args_all and args_all[0].arg in {"self", "cls"}:
                if node.args.posonlyargs:
                    node.args.posonlyargs = node.args.posonlyargs[1:]
                else:
                    node.args.args = node.args.args[1:]
                if len(node.args.defaults) == len(args_all):
                    node.args.defaults = node.args.defaults[1:]
            try:
                ast.fix_missing_locations(node)
                adapted_source = ast.unparse(node).rstrip() + "\n"
            except Exception:
                continue
            arity = len(node.args.posonlyargs) + len(node.args.args) + len(node.args.kwonlyargs)
            if arity < 1 or arity > 6:
                continue
            if any(
                arg.arg in {"self", "cls", "module", "file", "stream", "fp", "obj"}
                for arg in list(node.args.posonlyargs)
                + list(node.args.args)
                + list(node.args.kwonlyargs)
            ):
                continue
            try:
                specs = mutators_oracle_infer_parameters(adapted_source, node.name)
            except Exception:
                continue
            if any(spec.kind in {"object"} for spec in specs):
                continue
            key = (unit.repo, unit.file_path)
            env = module_cache.get(key)
            if env is None:
                source_path = sources_root / unit.repo / unit.file_path
                try:
                    module_source = source_path.read_text(encoding="utf-8")
                except (OSError, UnicodeDecodeError):
                    module_source = ""
                env = git_miner._ModuleEnv(module_source)
                module_cache[key] = env
            prelude, resolved = env.prelude_for(node, node.name)
            if not resolved:
                continue
            seen_ids.add(unit.function_id)
            entries.append(
                {
                    "unit": unit,
                    "function_source": adapted_source,
                    "function_name": node.name,
                    "prelude": prelude,
                    "prelude_helpers": [],
                    "prelude_imports": [],
                    "parameters": [{"name": spec.name, "kind": spec.kind} for spec in specs],
                }
            )
    ordered = sorted(
        entries,
        key=lambda entry: (
            0 if entry["parameters"] else 1,
            entry["unit"].repo,
            entry["unit"].function_id,
        ),
    )
    buckets: dict[str, list[dict[str, Any]]] = defaultdict(list)
    for entry in ordered:
        buckets[entry["unit"].repo].append(entry)
    round_robin: list[dict[str, Any]] = []
    repos = sorted(buckets)
    max_len = max((len(bucket) for bucket in buckets.values()), default=0)
    for index in range(max_len):
        for repo in repos:
            if index < len(buckets[repo]):
                round_robin.append(buckets[repo][index])
    for index, entry in enumerate(round_robin):
        entry["unit_order"] = index
    return round_robin


def _entry_source(entry: Mapping[str, Any]) -> str:
    return str(entry.get("function_source", entry["unit"].source))


def _entry_name(entry: Mapping[str, Any]) -> str:
    unit: CodeUnit = entry["unit"]
    return str(entry.get("function_name", unit.name))


# ---------------------------------------------------------------------------
# Generation des candidats
# ---------------------------------------------------------------------------


def _render_poc_cost_pair(template: str, variant: int) -> dict[str, Any]:
    if template != "string_concat_inplace":
        spec = mutators.render_cost_pair(template, variant)
        return {
            "template": template,
            "variant": variant,
            "reference_source": spec.reference_source,
            "candidate_source": spec.candidate_source,
            "name": spec.function_name,
            "polarity": spec.polarity,
        }
    name = f"solve_string_concat_inplace_{variant:03d}"
    k = (variant % 7) + 1
    ref = (
        f"def {name}(n: int) -> int:\n"
        f"    offset = {k}\n"
        f"    chunk = 'x' * 96\n"
        f"    parts = [chunk + str(i + offset) for i in range(n)]\n"
        f"    return len(''.join(parts))\n"
    )
    cand = (
        f"def {name}(n: int) -> int:\n"
        f"    offset = {k}\n"
        f"    chunk = 'x' * 96\n"
        f"    out = ''\n"
        f"    for i in range(n):\n"
        f"        out += chunk + str(i + offset)\n"
        f"    return len(out)\n"
    )
    ast.parse(ref)
    ast.parse(cand)
    return {
        "template": template,
        "variant": variant,
        "reference_source": ref,
        "candidate_source": cand,
        "name": name,
        "polarity": "improvable",
    }


def build_poc_cost_candidates(
    collections: Sequence[RepositoryCollection],
    *,
    count: int = TARGET_COST_EXAMPLES,
    already_optimal: int = TARGET_COST_ALREADY_OPTIMAL,
    donor_units: Sequence[CodeUnit] | None = None,
) -> list[dict[str, Any]]:
    """Paires cout: ~46 % deja optimales, dont concat de chaines en boucle."""
    if donor_units is not None:
        donors = [
            unit for unit in donor_units if unit.kind == "function" and unit.spdx in PERMISSIVE_SPDX
        ]
        donor_order = sorted(donors, key=lambda unit: (unit.repo, unit.function_id))
    else:
        donors = [
            unit
            for collection in collections
            if collection.spdx in PERMISSIVE_SPDX
            for unit in collection.units
            if unit.kind == "function"
        ]
        donors.sort(key=lambda unit: (unit.repo, unit.function_id))
        buckets: dict[str, list[CodeUnit]] = defaultdict(list)
        for unit in donors:
            buckets[unit.repo].append(unit)
        repo_order = sorted(buckets)
        donor_order = []
        index = 0
        while repo_order:
            next_repos: list[str] = []
            for repo in repo_order:
                items = buckets[repo]
                if index < len(items):
                    donor_order.append(items[index])
                if index + 1 < len(items):
                    next_repos.append(repo)
            repo_order = next_repos
            index += 1
    if not donor_order:
        raise PocPipelineError("aucun depot admissible pour les paires de cout")
    plans: list[tuple[str, int]] = []
    for template_idx in range(already_optimal):
        template = POC_ALREADY_OPTIMAL_TEMPLATES[template_idx % len(POC_ALREADY_OPTIMAL_TEMPLATES)]
        plans.append((template, template_idx // len(POC_ALREADY_OPTIMAL_TEMPLATES)))
    improvable_needed = max(0, count - already_optimal)
    for template_idx in range(improvable_needed):
        template = POC_IMPROVABLE_TEMPLATES[template_idx % len(POC_IMPROVABLE_TEMPLATES)]
        plans.append((template, template_idx // len(POC_IMPROVABLE_TEMPLATES)))
    candidates: list[dict[str, Any]] = []
    for index, (template, variant) in enumerate(plans):
        spec = _render_poc_cost_pair(template, variant)
        donor = donor_order[index % len(donor_order)]
        pair_id = f"costpair:{template}:{variant:03d}"
        synthetic_fid = (
            f"{donor.repo}:{donor.commit[:12]}:cost:{template}:{variant:03d}:{index:04d}"
        )
        fingerprint = _sha256_text(
            f"cost|{pair_id}|{spec['reference_source']}|{spec['candidate_source']}|"
            f"{donor.function_id}"
        )[:20]
        polarity = spec["polarity"]
        candidates.append(
            {
                "candidate_id": f"cost-{fingerprint}",
                "pair_id": pair_id,
                "axis": "cost",
                "track": "cost",
                "strategy": template,
                "pair_group": "cost",
                "template": template,
                "template_variant": variant,
                "expected_polarity": polarity,
                "resolution_level": 3,
                "left_function_source": spec["reference_source"],
                "right_function_source": spec["candidate_source"],
                "left_prelude": "",
                "right_prelude": "",
                "left_source": spec["reference_source"],
                "right_source": spec["candidate_source"],
                "left_name": spec["name"],
                "right_name": spec["name"],
                "function_name": spec["name"],
                "repo": donor.repo,
                "commit": donor.commit,
                "spdx": donor.spdx,
                "file_path": donor.file_path,
                "function_id": synthetic_fid,
                "chunk_id": f"{synthetic_fid}:full",
                "parent_function_id": donor.function_id,
                "donor_function_id": donor.function_id,
                "donor_chunk_id": donor.chunk_id,
                "stratum": "python_oss",
                "source_stratum": (
                    "cost_already_optimal" if polarity == "already_optimal" else "cost_improvable"
                ),
                "is_business_code": True,
                "is_real_code": False,
                "code_origin": "synthetic_cost_pair",
                "ancestor_ids": [donor.function_id, pair_id, synthetic_fid],
                "ancestor_function_ids": [donor.function_id, pair_id, synthetic_fid],
                "problem_family": f"{donor.repo}:cost_optimality",
                "transform_origin": f"{donor.repo}:{template}:3",
                "near_dup_group": f"{donor.repo}:{pair_id}",
            }
        )
    return candidates


def _unit_entry_to_combined(entry: Mapping[str, Any], source_override: str | None = None) -> str:
    unit: CodeUnit = entry["unit"]
    source = source_override if source_override is not None else unit.source
    return combine_source(str(entry.get("prelude", "")), source)


def _candidate_from_unit(
    *,
    candidate_id: str,
    pair_id: str,
    axis: str,
    track: str,
    strategy: str,
    pair_group: str,
    entry: Mapping[str, Any],
    left_function: str,
    right_function: str,
    left_prelude: str | None = None,
    right_prelude: str | None = None,
    resolution_level: int = 3,
    source_stratum: str | None = None,
    code_origin: str = "oss_ast",
    is_real_code: bool = False,
    chunk_meta: Mapping[str, Any] | None = None,
    extra: Mapping[str, Any] | None = None,
) -> dict[str, Any]:
    unit: CodeUnit = entry["unit"]
    entry_name = _entry_name(entry)
    left_prelude_clean = str(entry.get("prelude", "")) if left_prelude is None else left_prelude
    right_prelude_clean = str(entry.get("prelude", "")) if right_prelude is None else right_prelude
    left_full = combine_source(left_prelude_clean, left_function)
    right_full = combine_source(right_prelude_clean, right_function)
    ancestor_base = [unit.function_id, pair_id]
    candidate = {
        "candidate_id": candidate_id,
        "pair_id": pair_id,
        "axis": axis,
        "track": track,
        "strategy": strategy,
        "pair_group": pair_group,
        "resolution_level": resolution_level,
        "left_function_source": left_function,
        "right_function_source": right_function,
        "left_prelude": left_prelude_clean,
        "right_prelude": right_prelude_clean,
        "prelude": left_prelude_clean,
        "prelude_helpers": list(entry.get("prelude_helpers", [])),
        "prelude_imports": list(entry.get("prelude_imports", [])),
        "left_source": left_full,
        "right_source": right_full,
        "left_name": entry_name,
        "right_name": entry_name,
        "function_name": entry_name,
        "repo": unit.repo,
        "commit": unit.commit,
        "spdx": unit.spdx,
        "file_path": unit.file_path,
        "function_id": unit.function_id,
        "chunk_id": unit.chunk_id,
        "parent_function_id": unit.parent_function_id,
        "stratum": "python_oss",
        "source_stratum": source_stratum or unit.stratum,
        "is_business_code": True,
        "is_real_code": bool(is_real_code),
        "code_origin": code_origin,
        "ancestor_ids": list(ancestor_base),
        "ancestor_function_ids": list(ancestor_base),
        "problem_family": f"{unit.repo}:{pair_group}",
        "transform_origin": f"{unit.repo}:{strategy}:{resolution_level}",
        "near_dup_group": f"{unit.repo}:{pair_id}",
        "unit_order": int(entry.get("unit_order", 0)),
        "parameters": entry.get("parameters", []),
    }
    if chunk_meta:
        candidate.update(dict(chunk_meta))
    if extra:
        candidate.update(dict(extra))
    return candidate


def _chunk_meta(
    chunks_by_parent: Mapping[str, Sequence[CodeUnit]], unit: CodeUnit
) -> dict[str, Any]:
    chunks = list(chunks_by_parent.get(unit.function_id, []))
    if not chunks:
        return {}
    chosen = chunks[0]
    return {
        "chunk_id": chosen.chunk_id,
        "parent_function_id": unit.function_id,
        "chunk_kind": chosen.chunk_kind,
        "chunk_start_line": chosen.start_line,
        "chunk_end_line": chosen.end_line,
        "chunk_source_sha256": _sha256_text(chosen.source),
    }


def _function_shape(source: str) -> str:
    try:
        tree = ast.parse(source)
        node = tree.body[0] if tree.body else tree
        counter = Counter(type(child).__name__ for child in ast.walk(node))
        shape = "|".join(f"{name}:{counter[name]}" for name in sorted(counter))
        return _sha256_text(shape)[:16]
    except (SyntaxError, IndexError):
        return "invalid"


def _param_kinds(entry: Mapping[str, Any]) -> tuple[str, ...]:
    params = entry.get("parameters") or []
    return tuple(str(item.get("kind", "int")) for item in params)


def _round_robin_buckets(
    entries: Sequence[dict[str, Any]],
) -> dict[str, list[dict[str, Any]]]:
    by_repo: dict[str, list[dict[str, Any]]] = defaultdict(list)
    for entry in entries:
        by_repo[entry["unit"].repo].append(entry)
    for items in by_repo.values():
        items.sort(key=lambda item: (item["unit"].function_id, item["unit"].chunk_id))
    return dict(sorted(by_repo.items()))


def _iter_real_oss_pairs(
    eligible: Sequence[dict[str, Any]],
    chunks_by_parent: Mapping[str, Sequence[CodeUnit]],
    *,
    limit: int,
    seed: int,
) -> list[dict[str, Any]]:
    """Genere des paires OSS/OSS reelles (near neighbors + chunks + hard)."""
    if limit <= 0:
        return []
    by_repo = _round_robin_buckets(eligible)
    for items in by_repo.values():
        for entry in items:
            unit: CodeUnit = entry["unit"]
            entry["_shape"] = _function_shape(_entry_source(entry))
            entry["_kinds"] = _param_kinds(entry)
            entry["_hash"] = hashlib.sha256(f"{seed}:{unit.function_id}".encode()).hexdigest()
    seen_pairs: set[tuple[str, str]] = set()
    candidates: list[dict[str, Any]] = []
    total_entries = max(1, sum(len(items) for items in by_repo.values()))
    repo_quotas: dict[str, int] = {}
    exact_values: list[tuple[float, str]] = []
    for repo, items in by_repo.items():
        exact = limit * len(items) / total_entries
        repo_quotas[repo] = int(math.floor(exact))
        exact_values.append((exact - repo_quotas[repo], repo))
    missing_quota = limit - sum(repo_quotas.values())
    exact_values.sort(key=lambda pair: (-pair[0], pair[1]))
    for index in range(max(0, missing_quota)):
        _, repo = exact_values[index % len(exact_values)]
        repo_quotas[repo] += 1
    per_repo_counts: dict[str, int] = defaultdict(int)

    def _pair_key(left_entry: Mapping[str, Any], right_entry: Mapping[str, Any]) -> tuple[str, str]:
        left_key = _sha256_text(_entry_source(left_entry))
        right_key = _sha256_text(_entry_source(right_entry))
        return (left_key, right_key) if left_key <= right_key else (right_key, left_key)

    def _emit(
        left_entry: dict[str, Any],
        right_entry: dict[str, Any],
        mode: str,
        *,
        force: bool = False,
    ) -> None:
        left: CodeUnit = left_entry["unit"]
        right: CodeUnit = right_entry["unit"]
        if left.repo != right.repo:
            return
        left_source = _entry_source(left_entry)
        right_source = _entry_source(right_entry)
        left_name = _entry_name(left_entry)
        right_name = _entry_name(right_entry)
        if not force and per_repo_counts[left.repo] >= repo_quotas.get(left.repo, 0):
            return
        if left.function_id == right.function_id:
            return
        key = _pair_key(left_entry, right_entry)
        if key in seen_pairs:
            return
        seen_pairs.add(key)
        mode_clean = mode
        is_chunk = mode_clean == "oss_chunk"
        left_chunk = _chunk_meta(chunks_by_parent, left) if is_chunk else {}
        if is_chunk and not left_chunk:
            right_chunk = _chunk_meta(chunks_by_parent, right)
            if not right_chunk:
                is_chunk = False
            else:
                left_chunk = right_chunk
        pair_id = (
            f"osspair:{left.repo}:{left.function_id}:{right.function_id}:"
            f"{mode_clean}:{len(candidates):05d}"
        )
        fingerprint = _sha256_text(f"{pair_id}|{left_source}|{right_source}|{mode_clean}")[:20]
        candidate = {
            "candidate_id": f"oss-{fingerprint}",
            "pair_id": pair_id,
            "axis": "duplication",
            "track": "duplication",
            "strategy": mode_clean,
            "pair_group": mode_clean,
            "resolution_level": 3,
            "left_function_source": left_source,
            "right_function_source": right_source,
            "left_prelude": str(left_entry.get("prelude", "")),
            "right_prelude": str(right_entry.get("prelude", "")),
            "prelude": str(left_entry.get("prelude", "")),
            "prelude_helpers": list(left_entry.get("prelude_helpers", [])),
            "prelude_imports": list(left_entry.get("prelude_imports", [])),
            "left_source": combine_source(str(left_entry.get("prelude", "")), left_source),
            "right_source": combine_source(str(right_entry.get("prelude", "")), right_source),
            "left_name": left_name,
            "right_name": right_name,
            "function_name": left_name,
            "repo": left.repo,
            "commit": left.commit,
            "spdx": left.spdx,
            "file_path": left.file_path,
            "function_id": left.function_id,
            "left_function_id": left.function_id,
            "right_function_id": right.function_id,
            "chunk_id": left.chunk_id,
            "parent_function_id": left.parent_function_id,
            "stratum": "python_oss",
            "source_stratum": "oss_chunk" if is_chunk else "oss_oss",
            "is_business_code": True,
            "is_real_code": True,
            "code_origin": "oss_chunk_extracted" if is_chunk else "oss_oss",
            "ancestor_ids": [left.function_id, right.function_id, pair_id],
            "ancestor_function_ids": [left.function_id, right.function_id, pair_id],
            "problem_family": f"{left.repo}:{mode_clean}",
            "transform_origin": f"{left.repo}:{mode_clean}:3",
            "near_dup_group": f"{left.repo}:{pair_id}",
            "unit_order": int(left_entry.get("unit_order", 0)),
            "parameters": left_entry.get("parameters", []),
            "left_arity": len(_param_kinds(left_entry)),
            "right_arity": len(_param_kinds(right_entry)),
            "right_file_path": right.file_path,
            "right_repo": right.repo,
        }
        if left_chunk:
            candidate.update(left_chunk)
            candidate["chunk_side"] = "left"
        candidates.append(candidate)
        per_repo_counts[left.repo] += 1

    # 1) Paires quasi-dupliquees / meme nom / meme forme AST (positives probables)
    for repo in sorted(by_repo):
        if per_repo_counts[repo] >= repo_quotas.get(repo, 0):
            continue
        items = by_repo[repo]
        same_shape: dict[tuple[Any, ...], list[dict[str, Any]]] = defaultdict(list)
        same_name: dict[tuple[Any, ...], list[dict[str, Any]]] = defaultdict(list)
        for entry in items:
            unit: CodeUnit = entry["unit"]
            same_shape[(entry["_kinds"], entry["_shape"])].append(entry)
            same_name[(unit.name, entry["_kinds"])].append(entry)
        for groups in (same_name, same_shape):
            for key in sorted(groups, key=str):
                group = sorted(groups[key], key=lambda item: item["_hash"])
                for offset in range(1, len(group)):
                    for index in range(0, len(group) - offset):
                        left_entry = group[index]
                        right_entry = group[index + offset]
                        mode = "oss_chunk" if len(candidates) % 3 == 0 else "oss_near"
                        _emit(left_entry, right_entry, mode)
                        if len(candidates) >= limit:
                            return candidates
    # 2) Paires signature proche / hard negatives OSS (meme arite et types)
    for repo in sorted(by_repo):
        if per_repo_counts[repo] >= repo_quotas.get(repo, 0):
            continue
        items = by_repo[repo]
        buckets: dict[tuple[str, ...], list[dict[str, Any]]] = defaultdict(list)
        for entry in items:
            buckets[entry["_kinds"]].append(entry)
        for kinds in sorted(buckets):
            group = sorted(buckets[kinds], key=lambda item: item["_hash"])
            count = len(group)
            if count < 2:
                continue
            strides = [1, 3, 5, 11, 17]
            for stride in strides:
                for index in range(count):
                    other = index + stride
                    if other >= count:
                        continue
                    left_entry = group[index]
                    right_entry = group[other]
                    if left_entry["_shape"] == right_entry["_shape"] and (
                        left_entry["unit"].name == right_entry["unit"].name
                    ):
                        continue
                    mode = "oss_chunk" if len(candidates) % 5 == 0 else "oss_hard_signature"
                    _emit(left_entry, right_entry, mode)
                    if len(candidates) >= limit:
                        return candidates
    # 3) Complement intra-depot uniquement (aucune paire inter-depots ne doit
    # relier deux composantes de split).
    if len(candidates) < limit:
        for repo in sorted(by_repo):
            ordered = sorted(
                by_repo[repo], key=lambda item: (item["_hash"], item["unit"].function_id)
            )
            for offset in range(1, len(ordered)):
                for index in range(len(ordered) - offset):
                    _emit(
                        ordered[index],
                        ordered[index + offset],
                        "oss_hard_signature",
                        force=True,
                    )
                    if len(candidates) >= limit:
                        return candidates
    return candidates


def _iter_unresolved_oss_pairs(
    collections: Sequence[RepositoryCollection],
    eligible_ids: set[str],
    *,
    limit: int,
    seed: int,
) -> list[dict[str, Any]]:
    """Paires OSS/OSS reelles intra-depot hors fonctions executables (F honnete)."""
    if limit <= 0:
        return []
    by_repo: dict[str, list[CodeUnit]] = defaultdict(list)
    for collection in collections:
        if collection.spdx not in PERMISSIVE_SPDX:
            continue
        for unit in collection.units:
            if unit.kind != "function" or unit.is_async:
                continue
            if unit.function_id in eligible_ids:
                continue
            try:
                node = ast.parse(unit.source).body[0]
            except (SyntaxError, IndexError):
                continue
            if not isinstance(node, ast.FunctionDef):
                continue
            args = [arg.arg for arg in node.args.posonlyargs + node.args.args]
            if any(name in {"self", "cls"} for name in args):
                continue
            if not 1 <= len(args) + len(node.args.kwonlyargs) <= 4:
                continue
            by_repo[unit.repo].append(unit)
    candidates: list[dict[str, Any]] = []
    seen: set[tuple[str, str]] = set()
    for repo in sorted(by_repo):
        items = sorted(
            by_repo[repo],
            key=lambda unit: hashlib.sha256(
                f"{seed}:unres:{unit.function_id}".encode()
            ).hexdigest(),
        )
        for offset in range(1, len(items)):
            for index in range(len(items) - offset):
                left = items[index]
                right = items[index + offset]
                if left.function_id == right.function_id:
                    continue
                key = tuple(sorted((left.function_id, right.function_id)))
                if key in seen:
                    continue
                seen.add(key)
                pair_id = (
                    f"ossunres:{left.repo}:{left.function_id}:{right.function_id}:"
                    f"{len(candidates):05d}"
                )
                fingerprint = _sha256_text(f"{pair_id}|{left.source}|{right.source}")[:20]
                candidates.append(
                    {
                        "candidate_id": f"oss-{fingerprint}",
                        "pair_id": pair_id,
                        "axis": "duplication",
                        "track": "duplication",
                        "strategy": "oss_unresolved_neighbor",
                        "pair_group": "oss_unresolved",
                        "resolution_level": 3,
                        "left_function_source": left.source,
                        "right_function_source": right.source,
                        "left_prelude": "",
                        "right_prelude": "",
                        "prelude": "",
                        "prelude_helpers": [],
                        "prelude_imports": [],
                        "left_source": combine_source("", left.source),
                        "right_source": combine_source("", right.source),
                        "left_name": left.name,
                        "right_name": right.name,
                        "function_name": left.name,
                        "repo": left.repo,
                        "commit": left.commit,
                        "spdx": left.spdx,
                        "file_path": left.file_path,
                        "function_id": left.function_id,
                        "left_function_id": left.function_id,
                        "right_function_id": right.function_id,
                        "chunk_id": left.chunk_id,
                        "parent_function_id": left.parent_function_id,
                        "stratum": "python_oss",
                        "source_stratum": "oss_unresolved",
                        "is_business_code": True,
                        "is_real_code": True,
                        "code_origin": "oss_unresolved_neighbor",
                        "ancestor_ids": [left.function_id, right.function_id, pair_id],
                        "ancestor_function_ids": [
                            left.function_id,
                            right.function_id,
                            pair_id,
                        ],
                        "problem_family": f"{left.repo}:oss_unresolved",
                        "transform_origin": f"{left.repo}:oss_unresolved_neighbor:3",
                        "near_dup_group": f"{left.repo}:{pair_id}",
                        "parameters": [],
                        "right_repo": right.repo,
                        "right_file_path": right.file_path,
                    }
                )
                if len(candidates) >= limit:
                    return candidates
    return candidates


def _iter_synthetic_mutations(
    eligible: Sequence[dict[str, Any]],
    *,
    positive_target: int,
    negative_target: int,
) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    positives: list[dict[str, Any]] = []
    negatives: list[dict[str, Any]] = []
    seen_pos: set[str] = set()
    seen_neg: set[str] = set()
    ordered = list(eligible)
    for _strategy_pass in range(6):
        for entry in ordered:
            unit: CodeUnit = entry["unit"]
            source = _entry_source(entry)
            for strategy, mutated in mutators.generate_positive_mutations(source):
                if len(positives) >= positive_target:
                    break
                fingerprint = _sha256_text(f"pos|{unit.function_id}|{strategy}|{mutated}")[:20]
                if fingerprint in seen_pos:
                    continue
                seen_pos.add(fingerprint)
                pair_id = f"mutpos:{unit.repo}:{unit.function_id}:{strategy}"
                positives.append(
                    _candidate_from_unit(
                        candidate_id=f"mut-{fingerprint}",
                        pair_id=pair_id,
                        axis="duplication",
                        track="duplication",
                        strategy=f"positive_{strategy}",
                        pair_group="mutation_positive",
                        entry=entry,
                        left_function=source,
                        right_function=mutated,
                        code_origin="synthetic_positive_mutation",
                        is_real_code=True,
                        extra={"expected_label": "positive"},
                    )
                )
            for strategy, mutated in mutators.generate_negative_mutations(source):
                if len(negatives) >= negative_target:
                    break
                fingerprint = _sha256_text(f"neg|{unit.function_id}|{strategy}|{mutated}")[:20]
                if fingerprint in seen_neg:
                    continue
                seen_neg.add(fingerprint)
                pair_id = f"mutneg:{unit.repo}:{unit.function_id}:{strategy}"
                negatives.append(
                    _candidate_from_unit(
                        candidate_id=f"mut-{fingerprint}",
                        pair_id=pair_id,
                        axis="duplication",
                        track="duplication",
                        strategy=f"negative_{strategy}",
                        pair_group="mutation_negative",
                        entry=entry,
                        left_function=source,
                        right_function=mutated,
                        code_origin="synthetic_negative_mutation",
                        is_real_code=True,
                        extra={"expected_label": "negative"},
                    )
                )
            if len(positives) >= positive_target and len(negatives) >= negative_target:
                return positives, negatives
        if len(positives) >= positive_target and len(negatives) >= negative_target:
            break
    return positives, negatives


def _iter_degradation_chains(
    eligible: Sequence[dict[str, Any]],
    chunks_by_parent: Mapping[str, Sequence[CodeUnit]],
    *,
    chains: int,
    seed: int,
) -> list[dict[str, Any]]:
    ordered = sorted(
        eligible,
        key=lambda entry: hashlib.sha256(
            f"degrade:{seed}:{entry['unit'].function_id}".encode()
        ).hexdigest(),
    )
    candidates: list[dict[str, Any]] = []
    used_chains = 0
    for entry in ordered:
        if used_chains >= chains:
            break
        unit: CodeUnit = entry["unit"]
        try:
            series = mutators.degradation_series(_entry_source(entry))
        except mutators.MutatorError:
            continue
        pair_id = f"degrade:{unit.repo}:{unit.function_id}"
        chunk_meta = _chunk_meta(chunks_by_parent, unit)
        valid = True
        chain: list[dict[str, Any]] = []
        for level in (3, 2, 1, 0):
            degraded = series.get(level)
            if not degraded:
                valid = False
                break
            fingerprint = _sha256_text(
                f"deg|{unit.function_id}|{level}|{degraded}|{entry.get('prelude', '')}"
            )[:20]
            chain.append(
                _candidate_from_unit(
                    candidate_id=f"deg-{fingerprint}",
                    pair_id=pair_id,
                    axis="degradation",
                    track="duplication",
                    strategy=f"resolution_degrade_r{level}",
                    pair_group="degradation",
                    entry=entry,
                    left_function=_entry_source(entry),
                    right_function=degraded,
                    resolution_level=level,
                    source_stratum="oss_degradation",
                    code_origin="oss_degradation",
                    is_real_code=True,
                    chunk_meta=chunk_meta,
                    extra={
                        "degradation_chain_id": pair_id,
                        "degradation_level": level,
                    },
                )
            )
        if not valid or len(chain) != 4:
            continue
        candidates.extend(chain)
        used_chains += 1
    return candidates


def _candidate_from_git(
    git_candidate: Mapping[str, Any],
    *,
    axis: str,
) -> dict[str, Any] | None:
    repo = str(git_candidate["repo"])
    left_name = str(git_candidate.get("left_name", "f"))
    right_name = str(git_candidate.get("right_name", left_name))
    left_source = combine_source(
        str(git_candidate.get("left_prelude", "")),
        str(git_candidate["left_source"]),
    )
    right_source = combine_source(
        str(git_candidate.get("right_prelude", "")),
        str(git_candidate["right_source"]),
    )
    strategy = str(git_candidate.get("strategy", "refactor"))
    if axis == "cost":
        if (
            int(git_candidate.get("left_arity", 1)) != 1
            or int(git_candidate.get("right_arity", 1)) != 1
        ):
            return None
        if (
            not str(git_candidate.get("left_source", "")).strip()
            or not str(git_candidate.get("right_source", "")).strip()
        ):
            return None
    pair_id = str(git_candidate["pair_id"])
    child_commit = str(git_candidate["commit"])
    parent_commit = str(git_candidate.get("parent_commit", child_commit))
    spdx_parent = git_candidate.get("spdx_parent")
    spdx_child = git_candidate.get("spdx_child")
    if (
        spdx_parent not in PERMISSIVE_SPDX
        or spdx_child not in PERMISSIVE_SPDX
        or spdx_parent != spdx_child
    ):
        return None
    metadata = dict(git_candidate.get("metadata") or {})
    if metadata.get("old_resolved") is not True or metadata.get("new_resolved") is not True:
        return None
    candidate = {
        "candidate_id": str(git_candidate["candidate_id"]),
        "pair_id": pair_id,
        "axis": axis,
        "track": "cost" if axis == "cost" else "duplication",
        "strategy": strategy,
        "pair_group": "git_perf" if axis == "cost" else f"git_{strategy}",
        "resolution_level": 3,
        "left_function_source": str(git_candidate["left_source"]),
        "right_function_source": str(git_candidate["right_source"]),
        "left_prelude": str(git_candidate.get("left_prelude", "")),
        "right_prelude": str(git_candidate.get("right_prelude", "")),
        "prelude": str(git_candidate.get("left_prelude", "")),
        "prelude_helpers": [],
        "prelude_imports": [],
        "left_source": left_source,
        "right_source": right_source,
        "left_name": left_name,
        "right_name": right_name,
        "function_name": left_name,
        "repo": repo,
        "commit": child_commit,
        "parent_commit": parent_commit,
        "spdx": spdx_child,
        "file_path": str(git_candidate.get("file_path", "")),
        "function_id": str(git_candidate.get("left_function_id", pair_id)),
        "left_function_id": str(git_candidate.get("left_function_id", pair_id)),
        "right_function_id": str(git_candidate.get("right_function_id", pair_id)),
        "chunk_id": f"{pair_id}:full",
        "parent_function_id": None,
        "stratum": "python_oss",
        "source_stratum": "git_perf" if axis == "cost" else "git_refactor",
        "is_business_code": True,
        "is_real_code": True,
        "code_origin": "git_perf" if axis == "cost" else "git_refactor",
        "ancestor_ids": [
            str(git_candidate.get("left_function_id", pair_id)),
            str(git_candidate.get("right_function_id", pair_id)),
            pair_id,
        ],
        "ancestor_function_ids": [
            str(git_candidate.get("left_function_id", pair_id)),
            str(git_candidate.get("right_function_id", pair_id)),
            pair_id,
        ],
        "problem_family": f"{repo}:{strategy}",
        "transform_origin": f"{repo}:{strategy}:3",
        "near_dup_group": f"{repo}:{pair_id}",
        "metadata": metadata,
        "license_parent": git_candidate.get("license_parent"),
        "license_child": git_candidate.get("license_child"),
    }
    if axis == "cost":
        candidate["template"] = "git_perf"
        candidate["template_variant"] = 0
        candidate["expected_polarity"] = "unknown"
        candidate["donor_function_id"] = candidate["left_function_id"]
        candidate["donor_chunk_id"] = None
    return candidate


# ---------------------------------------------------------------------------
# JobQueue / quota / evaluation
# ---------------------------------------------------------------------------


class _ProjectUsageProbe:
    def __init__(self, data_dir: Path, active_workers: Callable[[], int]) -> None:
        self.data_dir = data_dir
        self.active_workers = active_workers

    def _self_rss_gb(self) -> float:
        try:
            status = Path("/proc/self/status").read_text(encoding="utf-8")
            for line in status.splitlines():
                if line.startswith("VmRSS:"):
                    kib = float(line.split()[1])
                    return kib / (1024.0 * 1024.0)
        except (OSError, ValueError, IndexError):
            pass
        return 0.15

    def __call__(self) -> tuple[float, float]:
        ram_gb = self._self_rss_gb() + max(0, self.active_workers()) * 0.26
        disk_gb = _disk_usage_bytes(self.data_dir) / (1024.0**3)
        return ram_gb, disk_gb


def _make_queue(db_path: Path, artifacts_dir: Path, data_dir: Path) -> JobQueue:
    guard = HostResourceGuard(min_available_ram_gb=2.0, min_free_disk_gb=2.0)
    probe = _ProjectUsageProbe(data_dir, lambda: _Tracker.active_workers)
    quota = ProjectQuota(
        ram_limit_gb=2.0,
        disk_limit_gb=2.0,
        ram_pause_gb=1.7,
        disk_pause_gb=1.8,
        ram_resume_gb=1.5,
        disk_resume_gb=1.6,
        probe=probe,
    )
    return JobQueue(
        db_path,
        host_guard=guard,
        quota=quota,
        artifacts_dir=artifacts_dir,
        lease_seconds=900.0,
    )


def _job_key(step: str, seed: int, params: Mapping[str, Any], versions: Mapping[str, Any]) -> str:
    payload = {"step": step, "seed": seed, "params": params, "versions": versions}
    return hashlib.sha256(
        json.dumps(payload, sort_keys=True, separators=(",", ":")).encode()
    ).hexdigest()


def _read_latest_artifact(queue: JobQueue, job_id: int) -> dict[str, Any] | None:
    artifacts = queue.list_artifacts(job_id)
    if not artifacts:
        return None
    try:
        data = json.loads(Path(artifacts[-1].path).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    return data if isinstance(data, dict) else None


def _ensure_lease(queue: JobQueue, job_id: int, worker: str) -> Any:
    job = queue.get_job(job_id)
    if job is not None and job.status == "running":
        future = max((job.lease_until or 0.0) + 1.0, time.time() + 1.0)
        queue.recover_expired_leases(now=future)
    lease = queue.reserve_next(worker=worker, lease_seconds=queue.lease_seconds)
    if lease is None:
        raise PocPipelineError(f"JobQueue en pause: {queue.last_pause_reason}")
    if lease.job_id != job_id:
        raise PocPipelineError(f"Lease inattendue job {lease.job_id} != {job_id}")
    return lease


def _run_stage(
    queue: JobQueue,
    *,
    step: str,
    seed: int,
    params: Mapping[str, Any],
    versions: Mapping[str, Any],
    worker: str,
    fn: Callable[[Any], dict[str, Any]],
) -> dict[str, Any]:
    key = _job_key(step, seed, params, versions)
    job_id = queue.enqueue(
        step=step,
        canonical_inputs_hash=key,
        versions=versions,
        params=params,
        seed=seed,
        priority=1,
        max_attempts=3,
    )
    job = queue.get_job(job_id)
    if job is None:
        raise PocPipelineError(f"job {step} introuvable")
    if job.status == "done":
        cached = _read_latest_artifact(queue, job_id)
        if cached is None:
            raise PocPipelineError(f"job {step} done sans artefact")
        return cached
    lease = _ensure_lease(queue, job_id, worker)
    try:
        result = fn(lease)
    except Exception as exc:
        queue.fail_attempt(lease, f"{type(exc).__name__}: {exc}", retryable=False)
        raise
    payload = json.dumps(result, sort_keys=True, ensure_ascii=False, allow_nan=False)
    queue.publish_result(
        lease,
        payload,
        filename=f"{step}.json",
        kind=f"step_result:{step}",
        metrics={"payload_bytes": float(len(payload))},
    )
    return result


def _sanitize_json(value: Any) -> Any:
    if isinstance(value, dict):
        return {str(key): _sanitize_json(item) for key, item in value.items()}
    if isinstance(value, (set, frozenset)):
        items = [_sanitize_json(item) for item in value]
        items.sort(key=lambda item: json.dumps(item, sort_keys=True, separators=(",", ":")))
        return items
    if isinstance(value, tuple):
        return [_sanitize_json(item) for item in value]
    if isinstance(value, list):
        return [_sanitize_json(item) for item in value]
    return value


def _append_jsonl(path: Path, records: Sequence[Mapping[str, Any]]) -> None:
    if not records:
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a", encoding="utf-8", newline="\n") as handle:
        for record in records:
            handle.write(
                json.dumps(
                    _sanitize_json(record),
                    sort_keys=True,
                    ensure_ascii=False,
                    allow_nan=False,
                )
                + "\n"
            )
        handle.flush()
        os.fsync(handle.fileno())


def _load_eval_results(path: Path) -> dict[str, dict[str, Any]]:
    results: dict[str, dict[str, Any]] = {}
    for record in _read_jsonl(path):
        case_id = record.get("case_id")
        if isinstance(case_id, str):
            results[case_id] = record
    return results


def _evaluate_semantic_with_resume(
    batch: BatchOracle,
    candidates: Sequence[Mapping[str, Any]],
    eval_path: Path,
    *,
    workers: int,
    queue: JobQueue | None = None,
    lease: Any | None = None,
    chunk_size: int = 300,
    replay_divergences: bool = True,
) -> dict[str, dict[str, Any]]:
    existing = _load_eval_results(eval_path)
    pending = [
        candidate for candidate in candidates if str(candidate["candidate_id"]) not in existing
    ]
    completed = len(candidates) - len(pending)
    total = len(candidates)
    for start in range(0, len(pending), chunk_size):
        if queue is not None:
            reason = queue.pause_reason()
            if reason is not None:
                raise PocPipelineError(f"Quota/ressource en pause: {reason}")
        chunk = pending[start : start + chunk_size]
        requests = [
            SemanticPairRequest(
                pair_id=str(candidate["candidate_id"]),
                left_source=str(candidate["left_source"]),
                right_source=str(candidate["right_source"]),
                left_name=str(candidate.get("left_name") or "") or None,
                right_name=str(candidate.get("right_name") or "") or None,
            )
            for candidate in chunk
        ]
        _Tracker.active_workers = max(1, workers)
        try:
            results = batch.evaluate_semantic_pairs(
                requests,
                workers=workers,
                replay_divergences=replay_divergences,
            )
        finally:
            _Tracker.active_workers = 0
        by_id = {str(item["case_id"]): item for item in results}
        batch_records = []
        for candidate in chunk:
            cid = str(candidate["candidate_id"])
            result = by_id.get(cid)
            if result is None:
                result = {
                    "case_id": cid,
                    "axis": "semantic",
                    "raw_label": "F",
                    "label": "F",
                    "reason": "resultat oracle manquant",
                    "trace": {},
                }
            existing[cid] = result
            batch_records.append(result)
        _append_jsonl(eval_path, batch_records)
        completed += len(chunk)
        if queue is not None and lease is not None:
            queue.heartbeat(lease, extend_seconds=queue.lease_seconds)
            queue.checkpoint(
                lease,
                cursor=str(completed),
                state_hash=hashlib.sha256(f"semantic:{completed}:{total}".encode()).hexdigest(),
                payload={"done": completed, "total": total, "phase": "semantic"},
            )
    return existing


def _evaluate_cost_with_resume(
    batch: BatchOracle,
    candidates: Sequence[Mapping[str, Any]],
    eval_path: Path,
    *,
    workers: int,
    queue: JobQueue | None = None,
    lease: Any | None = None,
    chunk_size: int = 260,
    replay_divergences: bool = True,
) -> dict[str, dict[str, Any]]:
    existing = _load_eval_results(eval_path)
    pending = [
        candidate for candidate in candidates if str(candidate["candidate_id"]) not in existing
    ]
    completed = len(candidates) - len(pending)
    total = len(candidates)
    for start in range(0, len(pending), chunk_size):
        if queue is not None:
            reason = queue.pause_reason()
            if reason is not None:
                raise PocPipelineError(f"Quota/ressource en pause: {reason}")
        chunk = pending[start : start + chunk_size]
        requests = [
            CostPairRequest(
                pair_id=str(candidate["candidate_id"]),
                reference_source=str(candidate["left_source"]),
                candidate_source=str(candidate["right_source"]),
                reference_name=str(candidate.get("left_name") or "") or None,
                candidate_name=str(candidate.get("right_name") or "") or None,
            )
            for candidate in chunk
        ]
        _Tracker.active_workers = max(1, workers)
        try:
            results = batch.evaluate_cost_pairs(
                requests,
                workers=workers,
                replay_divergences=replay_divergences,
            )
        finally:
            _Tracker.active_workers = 0
        by_id = {str(item["case_id"]): item for item in results}
        batch_records = []
        for candidate in chunk:
            cid = str(candidate["candidate_id"])
            result = by_id.get(cid)
            if result is None:
                result = {
                    "case_id": cid,
                    "axis": "cost",
                    "raw_label": "F",
                    "label": "F",
                    "reason": "resultat oracle cout manquant",
                    "cost_truth": None,
                    "trace": {},
                }
            existing[cid] = result
            batch_records.append(result)
        _append_jsonl(eval_path, batch_records)
        completed += len(chunk)
        if queue is not None and lease is not None:
            queue.heartbeat(lease, extend_seconds=queue.lease_seconds)
            queue.checkpoint(
                lease,
                cursor=str(completed),
                state_hash=hashlib.sha256(f"cost:{completed}:{total}".encode()).hexdigest(),
                payload={"done": completed, "total": total, "phase": "cost"},
            )
    return existing


# ---------------------------------------------------------------------------
# Exemples, splits, rapport
# ---------------------------------------------------------------------------


def build_examples(
    candidates: Sequence[Mapping[str, Any]],
    eval_results: Mapping[str, Mapping[str, Any]],
    *,
    repo_entries: Mapping[str, Any],
    tool_versions: Mapping[str, Any],
) -> list[dict[str, Any]]:
    examples: list[dict[str, Any]] = []
    seen_ids: set[str] = set()
    for candidate in candidates:
        cid = str(candidate["candidate_id"])
        if cid in seen_ids:
            continue
        result = eval_results.get(cid)
        if result is None:
            result = {
                "axis": candidate["axis"],
                "raw_label": "F",
                "label": "F",
                "reason": "resultat absent",
                "trace": {},
                "cost_truth": None,
            }
        seen_ids.add(cid)
        track = str(candidate["track"])
        raw_label = str(result.get("raw_label", result.get("label", "F")))
        if raw_label not in SEMANTIC_LABELS:
            raw_label = "F"
        label = str(result.get("label", raw_label))
        if label not in SEMANTIC_LABELS:
            label = "F"
        if track == "cost" and raw_label in {"A", "D"} and label == raw_label:
            label = raw_label
        spdx = str(candidate.get("spdx", ""))
        if spdx not in PERMISSIVE_SPDX:
            raise PocPipelineError(f"exemple sans licence permissive: {spdx!r}")
        repo_entry = repo_entries.get(str(candidate["repo"]), {})
        license_audit = (
            repo_entry.get("license_audit", {}) if isinstance(repo_entry, Mapping) else {}
        )
        if repo_entry and (
            repo_entry.get("quarantined") or not license_audit.get("resolved", False)
        ):
            raise PocPipelineError(f"exemple issu d'un depot en quarantaine: {candidate['repo']}")
        cost_truth = result.get("cost_truth") if track == "cost" else None
        if track == "cost" and isinstance(cost_truth, dict):
            if cost_truth.get("complexity_class"):
                normalize_cost_class(cost_truth["complexity_class"])
            if cost_truth.get("reference_complexity_class"):
                normalize_cost_class(cost_truth["reference_complexity_class"])
        trace = dict(result.get("trace") or {})
        trace = json.loads(json.dumps(trace, sort_keys=True, allow_nan=False))
        trace.setdefault("infra_ok", True)
        is_negative = label in {"D", "E"}
        binary_label = True if label == "A" else (False if label == "D" else None)
        if label == "F":
            is_negative = False
            binary_label = None
        ancestors = list(candidate.get("ancestor_ids") or [])
        function_id = str(candidate["function_id"])
        pair_id = str(candidate["pair_id"])
        if function_id not in ancestors:
            ancestors.insert(0, function_id)
        if pair_id not in ancestors:
            ancestors.append(pair_id)
        resolution_level = int(candidate.get("resolution_level", 3))
        example: dict[str, Any] = {
            "example_id": cid,
            "repo": str(candidate["repo"]),
            "commit": str(candidate["commit"]),
            "spdx": spdx,
            "file_path": str(candidate.get("file_path", "")),
            "function_id": function_id,
            "chunk_id": str(candidate.get("chunk_id", f"{function_id}:full")),
            "parent_function_id": candidate.get("parent_function_id"),
            "pair_ids": [pair_id],
            "pair_id": pair_id,
            "problem_family": str(
                candidate.get("problem_family", f"{candidate['repo']}:{candidate['pair_group']}")
            ),
            "stratum": "python_oss",
            "source_stratum": str(candidate.get("source_stratum", "python_oss")),
            "is_business_code": True,
            "is_real_code": bool(candidate.get("is_real_code", False)),
            "code_origin": str(candidate.get("code_origin", "oss_ast")),
            "resolution_level": resolution_level,
            "track": track,
            "axis": str(candidate["axis"]),
            "label": label,
            "raw_label": raw_label,
            "cost_truth": cost_truth,
            "oracle_trace": trace,
            "tool_versions": dict(tool_versions),
            "strategy": str(candidate.get("strategy", "")),
            "pair_group": str(candidate.get("pair_group", "")),
            "oracle_reason": str(result.get("reason", "")),
            "oracle_infra_ok": bool(trace.get("infra_ok", True)),
            "binary_label": binary_label,
            "is_negative": is_negative,
            "left_source": str(candidate["left_source"]),
            "right_source": str(candidate["right_source"]),
            "left_function_source": str(candidate["left_function_source"]),
            "right_function_source": str(candidate["right_function_source"]),
            "prelude": str(candidate.get("prelude", "")),
            "prelude_helpers": list(candidate.get("prelude_helpers", [])),
            "prelude_imports": list(candidate.get("prelude_imports", [])),
            "left_prelude": str(candidate.get("left_prelude", "")),
            "right_prelude": str(candidate.get("right_prelude", "")),
            "left_name": str(candidate.get("left_name", "")),
            "right_name": str(candidate.get("right_name", "")),
            "canonical_repo": str(candidate["repo"]),
            "transform_origin": str(
                candidate.get(
                    "transform_origin",
                    f"{candidate['repo']}:{candidate.get('strategy', '')}:{resolution_level}",
                )
            ),
            "code_hash": _sha256_text(f"{candidate['left_source']}\x00{candidate['right_source']}"),
            "ir_hash": _sha256_text(str(candidate["right_source"])),
            "near_dup_group": str(
                candidate.get("near_dup_group", f"{candidate['repo']}:{pair_id}")
            ),
            "left_function_id": str(candidate.get("left_function_id", function_id)),
            "right_function_id": str(candidate.get("right_function_id", function_id)),
            "function_a_id": str(candidate.get("left_function_id", function_id)),
            "function_b_id": str(candidate.get("right_function_id", function_id)),
            "ancestor_ids": ancestors,
            "ancestor_function_ids": ancestors,
        }
        for optional in (
            "template",
            "template_variant",
            "expected_optimality",
            "expected_polarity",
            "donor_function_id",
            "donor_chunk_id",
            "chunk_kind",
            "chunk_start_line",
            "chunk_end_line",
            "chunk_source_sha256",
            "chunk_side",
            "degradation_chain_id",
            "degradation_level",
            "left_arity",
            "right_arity",
            "old_path",
            "new_path",
            "parent_commit",
            "metadata",
        ):
            if optional in candidate and candidate[optional] is not None:
                example[optional] = candidate[optional]
        if track == "cost" and cost_truth is None:
            example["expected_optimality"] = candidate.get("expected_polarity")
        examples.append(example)
    examples.sort(key=lambda item: item["example_id"])
    return examples


def _validation_subsplits(
    components_by_id: Mapping[str, Sequence[str]],
    assignments: Mapping[str, str],
    *,
    seed: int,
) -> dict[str, Any]:
    validation_components: list[tuple[str, ...]] = []
    seen: set[tuple[str, ...]] = set()
    for example_id, split in assignments.items():
        if split != "validation":
            continue
        component = tuple(sorted(components_by_id.get(example_id, (example_id,))))
        if component in seen:
            continue
        seen.add(component)
        validation_components.append(component)
    ordered = sorted(
        validation_components,
        key=lambda comp: (
            -len(comp),
            hashlib.sha256(f"{seed}:{comp[0]}".encode()).hexdigest(),
            comp[0],
        ),
    )
    component_split: dict[tuple[str, ...], str] = {}
    for index, component in enumerate(ordered):
        component_split[component] = VALIDATION_SUBSPLITS[index % len(VALIDATION_SUBSPLITS)]
    per_example: dict[str, str] = {}
    for example_id, split in assignments.items():
        if split != "validation":
            continue
        component = tuple(sorted(components_by_id.get(example_id, (example_id,))))
        per_example[example_id] = component_split[component]
    counts = {name: 0 for name in VALIDATION_SUBSPLITS}
    for name in per_example.values():
        counts[name] = counts.get(name, 0) + 1
    return {
        "schema": "poc_validation_subsplits_v1",
        "seed": seed,
        "subsplits": list(VALIDATION_SUBSPLITS),
        "assignments": dict(sorted(per_example.items())),
        "counts": counts,
        "components": len(validation_components),
    }


def build_splits_payload(
    examples: Sequence[Mapping[str, Any]],
    *,
    seed: int = DEFAULT_SEED,
    ratios: Mapping[str, float] | None = None,
) -> dict[str, Any]:
    effective_ratios = (
        dict(ratios) if ratios is not None else {"train": 0.65, "validation": 0.20, "test": 0.15}
    )
    assignment = assign_splits(examples, seed=seed, ratios=effective_ratios, verify=True)
    report = assignment.leakage_report
    if report is None:
        report = verify_zero_leakage(assignment, examples)
    if not report.ok:
        raise PocPipelineError(f"fuite inter-splits detectee: {report.intersections}")
    if report.quarantined_count != 0:
        raise PocPipelineError(f"quarantaine inattendue dans splits: {report.quarantined_count}")
    extra = extra_zero_leakage_check(examples, assignment.assignments)
    if not extra["ok"]:
        raise PocPipelineError(f"fuite supplementaire detectee: {extra['violations']}")
    subsplits = _validation_subsplits(assignment.components, assignment.assignments, seed=seed)
    return {
        "schema": "poc_splits_v1",
        "seed": seed,
        "ratios": dict(assignment.ratios),
        "assignments": dict(assignment.assignments),
        "splits": {
            split: sorted(
                example_id
                for example_id, assigned in assignment.assignments.items()
                if assigned == split
            )
            for split in SPLITS
        },
        "counts": report.counts,
        "quarantined_count": report.quarantined_count,
        "zero_leakage_ok": bool(report.ok and extra["ok"]),
        "leakage_report": report.to_dict(),
        "extra_zero_leakage": extra,
        "validation_subsplits": subsplits,
        "giant_component_fraction": assignment.giant_component_fraction,
    }


def _check_leakage_files(splits_payload: Mapping[str, Any]) -> dict[str, Any]:
    extra = splits_payload.get("extra_zero_leakage") or {}
    leakage = splits_payload.get("leakage_report") or {}
    ok = bool(
        splits_payload.get("zero_leakage_ok") is True
        and leakage.get("ok") is True
        and extra.get("ok") is True
        and int(splits_payload.get("quarantined_count", -1)) == 0
    )
    return {
        "ok": ok,
        "intersections": leakage.get("intersections", {}),
        "quarantined_count": splits_payload.get("quarantined_count"),
        "fields_checked": extra.get("fields_checked", []),
        "extra_violations": extra.get("violations", {}),
    }


def _metrics_from_examples(
    examples: Sequence[Mapping[str, Any]],
    splits_payload: Mapping[str, Any],
) -> dict[str, Any]:
    label_distribution = Counter(str(example["label"]) for example in examples)
    raw_label_distribution = Counter(
        str(example.get("raw_label", example["label"])) for example in examples
    )
    track_counts = Counter(str(example["track"]) for example in examples)
    axis_counts = Counter(str(example.get("axis", "duplication")) for example in examples)
    source_stratum_counts = Counter(
        str(example.get("source_stratum", example["stratum"])) for example in examples
    )
    resolution_distribution = Counter(str(example["resolution_level"]) for example in examples)
    assignments = splits_payload.get("assignments", {})
    split_sizes: dict[str, int] = {split: 0 for split in SPLITS}
    split_real: dict[str, int] = {split: 0 for split in SPLITS}
    split_business: dict[str, int] = {split: 0 for split in SPLITS}
    real_count = 0
    business_count = 0
    for example in examples:
        example_id = str(example["example_id"])
        split = assignments.get(example_id)
        is_real = bool(example.get("is_real_code"))
        is_business = bool(example.get("is_business_code"))
        if is_real:
            real_count += 1
        if is_business:
            business_count += 1
        if split in split_sizes:
            split_sizes[split] += 1
            if is_real:
                split_real[split] += 1
            if is_business:
                split_business[split] += 1
    total = len(examples)
    real_fraction_by_split = {
        split: (split_real[split] / split_sizes[split] if split_sizes[split] else None)
        for split in SPLITS
    }
    business_fraction_by_split = {
        split: (split_business[split] / split_sizes[split] if split_sizes[split] else None)
        for split in SPLITS
    }
    duplication = [
        example
        for example in examples
        if str(example["track"]) == "duplication" and str(example.get("axis")) == "duplication"
    ]
    duplication_non_f = [example for example in duplication if str(example["label"]) != "F"]
    raw_non_f = [
        example for example in duplication if str(example.get("raw_label", example["label"])) != "F"
    ]
    duplication_negatives = [
        example for example in duplication_non_f if str(example["label"]) in {"D", "E"}
    ]
    duplication_raw_negatives = [
        example for example in raw_non_f if str(example.get("raw_label")) in {"D", "E"}
    ]
    positive_count = sum(
        1
        for example in examples
        if str(example["track"]) == "duplication" and str(example["label"]) in {"A", "B", "C"}
    )
    raw_positive_count = sum(
        1
        for example in examples
        if str(example["track"]) == "duplication"
        and str(example.get("raw_label")) in {"A", "B", "C"}
    )
    cost_examples = [example for example in examples if str(example["track"]) == "cost"]
    cost_optimality: Counter[str] = Counter()
    cost_classes: Counter[str] = Counter()
    ref_classes: Counter[str] = Counter()
    cost_f_count = 0
    for example in cost_examples:
        if str(example["label"]) == "F":
            cost_f_count += 1
        truth = example.get("cost_truth")
        if isinstance(truth, dict):
            cost_optimality[str(truth.get("optimality"))] += 1
            cost_classes[str(truth.get("complexity_class"))] += 1
            ref_classes[str(truth.get("reference_complexity_class"))] += 1
        else:
            cost_optimality["missing"] += 1
    already_optimal = int(cost_optimality.get("already_optimal", 0))
    degradation_examples = [
        example
        for example in examples
        if str(example.get("axis")) == "degradation"
        or str(example.get("pair_group")) == "degradation"
    ]
    chains = defaultdict(set)
    for example in degradation_examples:
        chain_id = str(example.get("pair_id"))
        chains[chain_id].add(int(example.get("resolution_level", -1)))
    complete_chains = sum(1 for levels in chains.values() if set(levels) == {0, 1, 2, 3})
    chain_components: dict[str, set[str]] = defaultdict(set)
    chain_splits: dict[str, set[str]] = defaultdict(set)
    for example in degradation_examples:
        chain_id = str(example.get("pair_id"))
        chain_components[chain_id].add(str(example.get("function_id")))
        split = assignments.get(str(example["example_id"]))
        if split:
            chain_splits[chain_id].add(str(split))
    linked_chains = sum(
        1
        for chain_id, levels in chains.items()
        if set(levels) == {0, 1, 2, 3}
        and len(chain_components[chain_id]) == 1
        and len(chain_splits[chain_id]) == 1
    )
    f_labeled_negative_count = sum(
        1
        for example in examples
        if str(example["label"]) == "F"
        and (example.get("is_negative") is True or example.get("binary_label") is False)
    )
    unresolved_license_count = sum(
        1 for example in examples if example.get("spdx") not in PERMISSIVE_SPDX
    )
    raw_types = Counter(
        "real" if bool(example.get("is_real_code")) else "synthetic" for example in examples
    )
    unchanged_origins = {
        "oss_oss",
        "oss_chunk_extracted",
        "git_refactor",
        "oss_unresolved_neighbor",
        "git_perf",
    }
    unchanged_count = sum(
        1 for example in examples if example.get("code_origin") in unchanged_origins
    )
    unchanged_by_split: dict[str, float | None] = {}
    for split in SPLITS:
        split_ids = [
            str(example["example_id"])
            for example in examples
            if assignments.get(str(example["example_id"])) == split
        ]
        if not split_ids:
            unchanged_by_split[split] = None
            continue
        by_id = {str(example["example_id"]): example for example in examples}
        count = sum(
            1
            for example_id in split_ids
            if by_id[example_id].get("code_origin") in unchanged_origins
        )
        unchanged_by_split[split] = round(count / len(split_ids), 6)
    return {
        "total_examples": total,
        "label_distribution": {key: int(label_distribution.get(key, 0)) for key in SEMANTIC_LABELS},
        "raw_label_distribution": {
            key: int(raw_label_distribution.get(key, 0)) for key in SEMANTIC_LABELS
        },
        "track_counts": dict(sorted(track_counts.items())),
        "axis_counts": dict(sorted(axis_counts.items())),
        "source_stratum_counts": dict(sorted(source_stratum_counts.items())),
        "resolution_level_distribution": {
            str(level): int(resolution_distribution.get(str(level), 0)) for level in (0, 1, 2, 3)
        },
        "real_code_fraction": round(real_count / total, 6) if total else 0.0,
        "real_code_fraction_by_split": {
            key: round(value, 6) if value is not None else None
            for key, value in real_fraction_by_split.items()
        },
        "business_code_fraction": round(business_count / total, 6) if total else 0.0,
        "business_code_fraction_by_split": {
            key: round(value, 6) if value is not None else None
            for key, value in business_fraction_by_split.items()
        },
        "real_vs_synthetic_examples": dict(sorted(raw_types.items())),
        "unchanged_oss_fraction": (round(unchanged_count / total, 6) if total else 0.0),
        "unchanged_oss_fraction_by_split": unchanged_by_split,
        "duplication": {
            "total": len(duplication),
            "non_f": len(duplication_non_f),
            "raw_non_f": len(raw_non_f),
            "negatives_d_e": len(duplication_negatives),
            "negative_fraction_non_f": (
                round(len(duplication_negatives) / len(duplication_non_f), 6)
                if duplication_non_f
                else None
            ),
            "raw_negatives_d_e": len(duplication_raw_negatives),
            "raw_negative_fraction_non_f": (
                round(len(duplication_raw_negatives) / len(raw_non_f), 6) if raw_non_f else None
            ),
            "positives_a_b_c": positive_count,
            "raw_positives_a_b_c": raw_positive_count,
        },
        "cost": {
            "total": len(cost_examples),
            "non_f": len(cost_examples) - cost_f_count,
            "optimality": {
                "already_optimal": already_optimal,
                "improvable": int(cost_optimality.get("improvable", 0)),
            },
            "already_optimal_fraction": (
                round(already_optimal / len(cost_examples), 6) if cost_examples else 0.0
            ),
            "complexity_class": dict(sorted(cost_classes.items())),
            "reference_complexity_class": dict(sorted(ref_classes.items())),
        },
        "degradation": {
            "total_examples": len(degradation_examples),
            "chains": len(chains),
            "complete_chains": complete_chains,
            "linked_complete_chains": linked_chains,
            "lines": len(degradation_examples),
        },
        "f_labeled_negative_count": f_labeled_negative_count,
        "unresolved_license_count": unresolved_license_count,
        "split_counts": dict(splits_payload.get("counts", {})),
        "quartined_count": int(splits_payload.get("quarantined_count", -1)),
    }


def validate_dataset_report(
    report: Mapping[str, Any],
    *,
    require_full_thresholds: bool = True,
) -> list[str]:
    errors: list[str] = []
    total = int(report.get("total_examples", 0))
    if require_full_thresholds and not MIN_TOTAL_EXAMPLES <= total <= MAX_TOTAL_EXAMPLES:
        errors.append(f"total_examples={total} hors [{MIN_TOTAL_EXAMPLES}, {MAX_TOTAL_EXAMPLES}]")
    dataset = report.get("dataset", {})
    if require_full_thresholds:
        if int(dataset.get("unique_functions", 0)) < MIN_UNIQUE_FUNCTIONS:
            errors.append("unique_functions < 5000")
        if int(dataset.get("source_units", 0)) < MIN_SOURCE_UNITS:
            errors.append("source_units < 5500")
        if float(dataset.get("max_repo_share", 1.0)) > MAX_REPO_SHARE + 1e-9:
            errors.append("max_repo_share > 0.15")
        if float(report.get("real_code_fraction", 0.0)) < REAL_CODE_MIN_FRACTION:
            errors.append("real_code_fraction < 0.65")
        for split, value in (report.get("real_code_fraction_by_split") or {}).items():
            if value is not None and float(value) < REAL_CODE_MIN_FRACTION:
                errors.append(f"real_code_fraction[{split}] < 0.65")
        duplication = report.get("duplication", {})
        if int(duplication.get("total", 0)) < DUPLICATION_MIN_EXAMPLES:
            errors.append("duplication.total < 3000")
        frac = duplication.get("negative_fraction_non_f")
        if frac is None or float(frac) < DUP_NON_F_NEGATIVE_MIN_FRACTION:
            errors.append("duplication negative_fraction_non_f < 0.25")
        positives = duplication.get("positives_a_b_c", 0)
        if int(positives) < 0:
            errors.append("duplication positives_a_b_c invalide")
        cost = report.get("cost", {})
        if int(cost.get("total", 0)) < COST_MIN_EXAMPLES:
            errors.append("cost.total < 1200")
        already = int((cost.get("optimality") or {}).get("already_optimal", 0))
        if already < COST_MIN_ALREADY_OPTIMAL:
            errors.append("cost already_optimal < 450")
        degradation = report.get("degradation", {})
        if int(degradation.get("linked_complete_chains", 0)) < DEGRADATION_MIN_CHAINS:
            errors.append("degradation linked_complete_chains < 250")
        if int(degradation.get("lines", 0)) < DEGRADATION_MIN_LINES:
            errors.append("degradation lines < 1000")
    zero = report.get("zero_leakage")
    if not isinstance(zero, Mapping) or zero.get("ok") is not True:
        errors.append("zero_leakage not ok")
    if int(report.get("quarantined_count", -1)) != 0:
        errors.append("quarantined_count != 0")
    if int(report.get("unresolved_license_count", -1)) != 0:
        errors.append("unresolved_license_count != 0")
    if int(report.get("f_labeled_negative_count", -1)) != 0:
        errors.append("f_labeled_negative_count != 0")
    if report.get("manifest_verified") is not True:
        errors.append("manifest_verified != true")
    subsplits = report.get("validation_subsplits") or {}
    if set(subsplits.get("subsplits", [])) != set(VALIDATION_SUBSPLITS):
        errors.append("validation_subsplits incompletes")
    return errors


def _collect_repositories_stage(
    work: Path,
    *,
    seed: int,
    allow_clone: bool,
) -> dict[str, Any]:
    work.mkdir(parents=True, exist_ok=True)
    pins_path = work / "poc_repos.json"
    pinned: dict[str, str] = {}
    if pins_path.is_file():
        try:
            loaded = json.loads(pins_path.read_text(encoding="utf-8"))
            if isinstance(loaded, dict):
                pinned = {
                    str(name): str(commit)
                    for name, commit in loaded.items()
                    if isinstance(commit, str) and len(commit) >= 7
                }
        except (OSError, ValueError):
            pinned = {}
    repo_specs: list[dict[str, str]] = []
    for spec in collector.DEFAULT_REPOS:
        item = dict(spec)
        item["commit"] = str(spec["commit"])
        pinned[item["name"]] = item["commit"]
        repo_specs.append(item)
    for spec in EXTRA_REPO_CANDIDATES:
        item = dict(spec)
        if item["name"] not in pinned:
            if not allow_clone:
                continue
            try:
                pinned[item["name"]] = git_miner.resolve_repository_head(item["url"])
            except git_miner.GitMinerError:
                continue
        item["commit"] = pinned[item["name"]]
        repo_specs.append(item)
    _write_json_atomic(pins_path, pinned)
    manifest = prepare_pinned_repositories(work, repos=repo_specs, allow_clone=allow_clone)
    collections, manifest = collect_prepared_repositories(work, manifest)
    all_units: list[CodeUnit] = []
    admitted: list[RepositoryCollection] = []
    for collection in collections:
        if collection.spdx in PERMISSIVE_SPDX and not collection.license_audit.quarantined:
            admitted.append(collection)
            all_units.extend(collection.units)
    selection = select_balanced_units(
        all_units, target=TARGET_SOURCE_UNITS, max_share=MAX_REPO_SHARE, kind="function"
    )
    selected_units: list[CodeUnit] = selection["units"]
    if len(selected_units) < MIN_SOURCE_UNITS:
        chunk_selection = select_balanced_units(
            all_units, target=TARGET_SOURCE_UNITS, max_share=MAX_REPO_SHARE, kind="chunk"
        )
        selected_ids = {unit.function_id + "|" + unit.chunk_id for unit in selected_units}
        for unit in chunk_selection["units"]:
            key = unit.function_id + "|" + unit.chunk_id
            if key in selected_ids:
                continue
            selected_units.append(unit)
            selected_ids.add(key)
            if len(selected_units) >= TARGET_SOURCE_UNITS:
                break
    selected_by_repo: dict[str, list[CodeUnit]] = defaultdict(list)
    for unit in selected_units:
        selected_by_repo[unit.repo].append(unit)
    filtered_collections = [
        _filtered_collection(collection, selected_by_repo.get(collection.repo, []))
        for collection in admitted
    ]
    _write_json_atomic(
        work / "selected_units.json",
        {
            "selection": {
                "selected_count": len(selected_units),
                "available_count": selection["available_count"],
                "cap_per_repo": selection["cap_per_repo"],
                "per_repo_selected": selection["per_repo_selected"],
                "per_repo_available": selection["per_repo_available"],
                "shares": selection["shares"],
                "max_repo_share": selection["max_repo_share"],
                "strata_counts": selection["strata_counts"],
            },
            "units": [unit.to_dict() for unit in selected_units],
        },
    )
    _write_json_atomic(
        work / "selected_collections.json",
        {"collections": [collection.to_dict() for collection in filtered_collections]},
    )
    dedup_sources = {_sha256_text(unit.source) for unit in all_units if unit.kind == "function"}
    unique_functions = len(dedup_sources)
    licenses = {
        collection.repo: collection.spdx
        for collection in collections
        if collection.spdx in PERMISSIVE_SPDX
    }
    repository_entries = {
        name: entry
        for name, entry in sorted(manifest.get("repos", {}).items())
        if isinstance(entry, dict)
    }
    unresolved = sum(
        1
        for entry in repository_entries.values()
        if entry.get("quarantined")
        or (entry.get("license_audit") or {}).get("resolved") is not True
        or entry.get("spdx") not in PERMISSIVE_SPDX
    )
    added_candidates = sorted(
        spec["name"] for spec in EXTRA_REPO_CANDIDATES if spec["name"] in repository_entries
    )
    admitted_added = sorted(
        name
        for name in added_candidates
        if not repository_entries[name].get("quarantined")
        and repository_entries[name].get("spdx") in PERMISSIVE_SPDX
    )
    summary = {
        "selection": {
            "selected_count": len(selected_units),
            "unique_functions_available": unique_functions,
            "unique_functions_selected": sum(
                1 for unit in selected_units if unit.kind == "function"
            ),
            "chunks_selected": sum(1 for unit in selected_units if unit.kind == "chunk"),
            "available_count": selection["available_count"],
            "cap_per_repo": selection["cap_per_repo"],
            "per_repo_selected": selection["per_repo_selected"],
            "per_repo_available": selection["per_repo_available"],
            "shares": selection["shares"],
            "max_repo_share": selection["max_repo_share"],
            "strata_counts": selection["strata_counts"],
        },
        "repos_manifest": manifest,
        "licenses": licenses,
        "unresolved_license_count": unresolved,
        "repos_count": len(repository_entries),
        "admitted_repos_count": len(licenses),
        "extra_repos_count": len(admitted_added),
        "admitted_extra_repos": admitted_added,
        "all_units_count": len(all_units),
    }
    return summary


def _mine_git_stage(
    work: Path,
    *,
    collect_summary: Mapping[str, Any],
    max_pairs_per_repo: int = 400,
    allow_network: bool = True,
) -> dict[str, Any]:
    output_jsonl = work / "git_candidates.jsonl"
    summary_path = output_jsonl.with_suffix(".summary.json")
    if output_jsonl.is_file() and summary_path.is_file() and output_jsonl.stat().st_size > 0:
        try:
            cached = json.loads(summary_path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            cached = None
        if isinstance(cached, dict) and cached.get("candidates") is not None:
            cached = dict(cached)
            cached["reused_from_disk"] = True
            return cached
    entries = collect_summary["repos_manifest"]["repos"]
    specs = [
        {
            "name": name,
            "slug": entry.get("slug", name),
            "url": entry.get("url"),
            "commit": entry.get("commit"),
        }
        for name, entry in sorted(entries.items())
        if isinstance(entry, dict)
        and not entry.get("quarantined")
        and entry.get("spdx") in PERMISSIVE_SPDX
        and entry.get("url")
    ]
    summary = git_miner.mine_repositories(
        specs,
        work_dir=work,
        output_jsonl=work / "git_candidates.jsonl",
        max_pairs_per_repo=max_pairs_per_repo,
        allow_network=allow_network,
    )
    return summary


def _build_candidates_stage(
    work: Path,
    *,
    seed: int,
) -> dict[str, Any]:
    collections_payload = json.loads(
        (work / "selected_collections.json").read_text(encoding="utf-8")
    )
    collections: list[RepositoryCollection] = []
    for entry in collections_payload["collections"]:
        audit = entry.get("license_audit", {})
        license_audit = collector.LicenseAudit(
            repo=str(audit.get("repo", entry.get("repo", ""))),
            spdx=audit.get("spdx"),
            source_path=audit.get("source_path"),
            resolved=bool(audit.get("resolved", False)),
            quarantined=bool(audit.get("quarantined", True)),
            reason=str(audit.get("reason", "")),
        )
        units = [CodeUnit(**raw) for raw in entry.get("units", [])]
        collections.append(
            RepositoryCollection(
                repo=str(entry["repo"]),
                slug=str(entry.get("slug", entry["repo"])),
                commit=str(entry["commit"]),
                spdx=entry.get("spdx"),
                license_audit=license_audit,
                units=units,
                excluded_files=dict(entry.get("excluded_files", {})),
                failed_files=dict(entry.get("failed_files", {})),
                stats=dict(entry.get("stats", {})),
            )
        )
    eligible = _poc_eligible_entries(collections, work / "sources")
    chunks_by_parent: dict[str, list[CodeUnit]] = defaultdict(list)
    for collection in collections:
        for unit in collection.units:
            if unit.kind == "chunk" and unit.parent_function_id:
                chunks_by_parent[unit.parent_function_id].append(unit)
    for items in chunks_by_parent.values():
        items.sort(key=lambda item: item.chunk_id)
    if not eligible:
        raise PocPipelineError("aucune fonction OSS eligible resolue avec prelude")
    # Git candidates: refactor -> duplication, perf -> cost.
    git_candidates = _read_jsonl(work / "git_candidates.jsonl")
    git_dup_pool: list[dict[str, Any]] = []
    git_perf_pool: list[dict[str, Any]] = []
    seen_git_dup: set[str] = set()
    for item in git_candidates:
        if item.get("category") == "perf" or item.get("strategy") == "perf_optimize":
            converted = _candidate_from_git(item, axis="cost")
            if converted is not None:
                git_perf_pool.append(converted)
        else:
            converted = _candidate_from_git(item, axis="duplication")
            if converted is not None and converted["candidate_id"] not in seen_git_dup:
                seen_git_dup.add(converted["candidate_id"])
                git_dup_pool.append(converted)
    git_dup_pool.sort(key=lambda item: item["candidate_id"])
    git_perf_pool.sort(key=lambda item: item["candidate_id"])
    git_dup_limit = 800
    git_perf_limit = 120
    git_dup = git_dup_pool[:git_dup_limit]
    git_perf = git_perf_pool[:git_perf_limit]
    target_total = TARGET_TOTAL_EXAMPLES
    target_cost = TARGET_COST_EXAMPLES
    target_degradation = TARGET_DEGRADATION_CHAINS * 4
    target_duplication = max(
        DUPLICATION_MIN_EXAMPLES, target_total - target_cost - target_degradation
    )
    synthetic_positive_target = 1_200
    synthetic_negative_target = 900
    real_oss_target = max(
        0,
        target_duplication - len(git_dup) - synthetic_positive_target - synthetic_negative_target,
    )
    positives, negatives = _iter_synthetic_mutations(
        eligible,
        positive_target=synthetic_positive_target,
        negative_target=synthetic_negative_target,
    )
    real_oss = _iter_real_oss_pairs(eligible, chunks_by_parent, limit=real_oss_target, seed=seed)
    degradation = _iter_degradation_chains(
        eligible,
        chunks_by_parent,
        chains=TARGET_DEGRADATION_CHAINS,
        seed=seed,
    )
    cost_templates = build_poc_cost_candidates(
        collections,
        count=max(0, target_cost - len(git_perf)),
        already_optimal=TARGET_COST_ALREADY_OPTIMAL,
        donor_units=[entry["unit"] for entry in eligible],
    )
    cost = git_perf + cost_templates
    cost = cost[:target_cost]
    duplication = git_dup + positives + negatives + real_oss
    # Ajuste pour atteindre exactement la cible de duplication.
    deficit = target_duplication - len(duplication)
    if deficit > 0:
        eligible_ids = {entry["unit"].function_id for entry in eligible}
        unresolved = _iter_unresolved_oss_pairs(
            collections, eligible_ids, limit=deficit + 50, seed=seed
        )
        existing_ids = {item["candidate_id"] for item in duplication}
        for item in unresolved:
            if item["candidate_id"] in existing_ids:
                continue
            existing_ids.add(item["candidate_id"])
            duplication.append(item)
            if len(duplication) >= target_duplication:
                break
    if len(duplication) > target_duplication:
        keep_git = git_dup[: min(len(git_dup), target_duplication)]
        remaining = target_duplication - len(keep_git)
        keep_real = real_oss[: min(len(real_oss), remaining)]
        remaining -= len(keep_real)
        keep_pos = positives[: min(len(positives), max(0, remaining // 2))]
        remaining -= len(keep_pos)
        keep_neg = negatives[: min(len(negatives), max(0, remaining))]
        duplication = keep_git + keep_real + keep_pos + keep_neg
    dedup: dict[str, dict[str, Any]] = {}
    for candidate in duplication:
        dedup.setdefault(candidate["candidate_id"], candidate)
    for candidate in degradation:
        dedup.setdefault(candidate["candidate_id"], candidate)
    for candidate in cost:
        dedup.setdefault(candidate["candidate_id"], candidate)
    _write_jsonl_atomic(
        work / "candidates_duplication.jsonl",
        [
            item
            for item in dedup.values()
            if item["track"] == "duplication" and item["axis"] == "duplication"
        ],
    )
    _write_jsonl_atomic(
        work / "candidates_degradation.jsonl",
        [item for item in dedup.values() if item["axis"] == "degradation"],
    )
    _write_jsonl_atomic(
        work / "candidates_cost.jsonl",
        [item for item in dedup.values() if item["track"] == "cost"],
    )
    all_values = list(dedup.values())
    summary = {
        "candidate_counts": {
            "total": len(all_values),
            "duplication": sum(
                1
                for item in all_values
                if item["track"] == "duplication" and item["axis"] == "duplication"
            ),
            "cost": sum(1 for item in all_values if item["track"] == "cost"),
            "degradation": sum(1 for item in all_values if item["axis"] == "degradation"),
        },
        "generation_breakdown": {
            "git_refactor": len(git_dup),
            "git_perf": len(git_perf),
            "oss_near_or_chunk": sum(
                1 for item in real_oss if item["pair_group"] != "oss_hard_signature"
            ),
            "oss_hard_signature": sum(
                1 for item in real_oss if item["pair_group"] == "oss_hard_signature"
            ),
            "oss_unresolved": sum(
                1 for item in all_values if item["pair_group"] == "oss_unresolved"
            ),
            "oss_chunk": sum(1 for item in real_oss if item["pair_group"] == "oss_chunk"),
            "synthetic_positive": len(positives),
            "synthetic_negative": len(negatives),
            "degradation_chains": len(degradation) // 4,
            "degradation_lines": len(degradation),
            "cost_templates": len(cost_templates),
        },
        "eligible_functions": len(eligible),
        "git_raw_candidates": len(git_candidates),
        "git_dup_available": len(git_dup_pool),
        "git_perf_available": len(git_perf_pool),
    }
    return summary


def _sampling_repos_for_parity(
    candidates: Sequence[Mapping[str, Any]], count: int
) -> list[Mapping[str, Any]]:
    if count <= 0 or not candidates:
        return []
    strata: dict[str, list[Mapping[str, Any]]] = defaultdict(list)
    for candidate in candidates:
        if candidate["axis"] == "degradation":
            key = f"degradation_r{candidate.get('resolution_level')}"
        elif candidate["track"] == "cost":
            key = f"cost_{candidate.get('source_stratum')}"
        else:
            key = f"dup_{candidate.get('pair_group')}"
        strata[key].append(candidate)
    keys = sorted(strata)
    selected: list[Mapping[str, Any]] = []
    seen: set[str] = set()
    for start in range(len(keys)):
        for key in keys[start:]:
            bucket = strata[key]
            round_index = len(selected)
            if not bucket:
                continue
            item = bucket[round_index % len(bucket)]
            cid = str(item["candidate_id"])
            if cid in seen:
                continue
            seen.add(cid)
            selected.append(item)
            if len(selected) >= count:
                return selected
    for key in keys:
        for item in strata[key]:
            cid = str(item["candidate_id"])
            if cid in seen:
                continue
            seen.add(cid)
            selected.append(item)
            if len(selected) >= count:
                return selected
    return selected


def _run_parity_check(
    work: Path,
    *,
    all_candidates: Sequence[Mapping[str, Any]],
    workers: int,
    sample_size: int = 50,
) -> dict[str, Any]:
    pool: list[Mapping[str, Any]] = []
    cost_candidates = [item for item in all_candidates if item["track"] == "cost"]
    semantic_candidates = [item for item in all_candidates if item["track"] != "cost"]
    semantic_target = max(1, sample_size - min(10, len(cost_candidates)))
    pool.extend(_sampling_repos_for_parity(semantic_candidates, semantic_target))
    pool.extend(_sampling_repos_for_parity(cost_candidates, min(10, len(cost_candidates))))
    cases: list[dict[str, Any]] = []
    for candidate in pool:
        if len(cases) >= sample_size:
            break
        if candidate["track"] == "cost":
            cases.append(
                {
                    "case_id": "parity-" + str(candidate["candidate_id"]),
                    "axis": "cost",
                    "reference_source": str(candidate["left_source"]),
                    "candidate_source": str(candidate["right_source"]),
                    "reference_name": candidate.get("left_name"),
                    "candidate_name": candidate.get("right_name"),
                    "sizes": [64, 256, 1024],
                }
            )
        else:
            try:
                left_name = candidate.get("left_name") or None
                fn_name = function_name_from_source(str(candidate["left_source"]), left_name)
                vectors = generate_input_vectors(str(candidate["left_source"]), fn_name)
                json.dumps(vectors, sort_keys=True, default=str)
                if any(
                    isinstance(value, (set, frozenset)) for vector in vectors for value in vector
                ):
                    continue
            except Exception:
                continue
            cases.append(
                {
                    "case_id": "parity-" + str(candidate["candidate_id"]),
                    "axis": "semantic",
                    "left_source": str(candidate["left_source"]),
                    "right_source": str(candidate["right_source"]),
                    "left_name": candidate.get("left_name"),
                    "right_name": candidate.get("right_name"),
                }
            )
    if not cases:
        return {"parity_ok": False, "reason": "aucun cas pour la parite"}
    parity = verify_batch_parity(cases, workers=workers, replay_divergences=False)
    _write_json_atomic(work / "parity.json", parity)
    return parity


def _cleanup_work_after_freeze(work: Path) -> dict[str, Any]:
    removed: list[str] = []
    for name in (
        "sources",
        "tmp_clone",
        "selected_units.json",
        "selected_collections.json",
        "candidates_duplication.jsonl",
        "candidates_degradation.jsonl",
        "candidates_cost.jsonl",
        "eval_semantic.jsonl",
        "eval_cost.jsonl",
        "git_candidates.jsonl",
    ):
        target = work / name
        if target.is_dir():
            shutil.rmtree(target, ignore_errors=True)
            removed.append(name)
        elif target.is_file():
            target.unlink(missing_ok=True)
            removed.append(name)
    return {"removed": removed}


def run_pipeline(
    *,
    output_dir: str | Path = DEFAULT_OUTPUT,
    work_dir: str | Path | None = None,
    seed: int = DEFAULT_SEED,
    workers: int = DEFAULT_WORKERS,
    resume: bool = False,
    verify_only: bool = False,
    allow_clone: bool = True,
    allow_network: bool = True,
    skip_parity: bool = False,
    data_root: str | Path | None = None,
    repo_root: str | Path | None = None,
    batch_oracle: BatchOracle | None = None,
    parity_sample_size: int = 50,
    cleanup_work: bool = True,
) -> dict[str, Any]:
    started = time.perf_counter()
    output = Path(output_dir)
    work = Path(work_dir) if work_dir is not None else Path(DEFAULT_WORK)
    data_scope = Path(data_root) if data_root is not None else output.parent
    repo_scope = Path(repo_root) if repo_root is not None else Path(__file__).resolve().parents[2]
    if workers < 1 or workers > 4:
        raise PocPipelineError("workers doit etre dans [1, 4]")
    if verify_only:
        manifest = verify_manifest(output / "manifest.json", output)
        report_path = output / "report.json"
        if not report_path.is_file():
            raise PocPipelineError("report.json absent")
        report = json.loads(report_path.read_text(encoding="utf-8"))
        errors = validate_dataset_report(report)
        if errors:
            raise PocPipelineError(f"Verification invalide: {errors}")
        splits_path = output / "splits.json"
        if not splits_path.is_file():
            raise PocPipelineError("splits.json absent")
        splits_payload = json.loads(splits_path.read_text(encoding="utf-8"))
        leakage = _check_leakage_files(splits_payload)
        if not leakage["ok"]:
            raise PocPipelineError(f"Fuite detectee: {leakage}")
        report["_manifest_verified"] = bool(manifest)
        report["_leakage_verified"] = leakage
        return report
    output.mkdir(parents=True, exist_ok=True)
    work.mkdir(parents=True, exist_ok=True)
    if resume:
        try:
            manifest_path = output / "manifest.json"
            report_path = output / "report.json"
            if manifest_path.is_file() and report_path.is_file():
                verify_manifest(manifest_path, output)
                existing_report = json.loads(report_path.read_text(encoding="utf-8"))
                errors = validate_dataset_report(existing_report)
                if not errors:
                    existing_report = dict(existing_report)
                    existing_report["_resume_noop"] = True
                    return existing_report
        except Exception:
            pass
    versions = _tool_versions()
    queue = _make_queue(
        work / "poc_queue.sqlite3",
        work / "artifacts",
        data_scope,
    )
    worker_name = f"poc-worker-{os.getpid()}"
    common_params = {"seed": seed, "schema": SCHEMA_VERSION}
    oracle = (
        batch_oracle
        if batch_oracle is not None
        else BatchOracle(
            cache_path=work / "batch_oracle_cache.sqlite3",
            replay_modulus=8,
        )
    )
    try:
        collect_summary = _run_stage(
            queue,
            step="collect",
            seed=seed,
            params={**common_params, "repos_target": TARGET_SOURCE_UNITS},
            versions=versions,
            worker=worker_name,
            fn=lambda lease: _collect_repositories_stage(work, seed=seed, allow_clone=allow_clone),
        )
        git_summary = _run_stage(
            queue,
            step="mine_git",
            seed=seed,
            params={
                **common_params,
                "repos": sorted(collect_summary["licenses"]),
            },
            versions=versions,
            worker=worker_name,
            fn=lambda lease: _mine_git_stage(
                work,
                collect_summary=collect_summary,
                allow_network=allow_network,
            ),
        )
        candidate_summary = _run_stage(
            queue,
            step="build_candidates",
            seed=seed,
            params={**common_params, "target_total": TARGET_TOTAL_EXAMPLES},
            versions=versions,
            worker=worker_name,
            fn=lambda lease: _build_candidates_stage(work, seed=seed),
        )
        dup_candidates = _read_jsonl(work / "candidates_duplication.jsonl")
        deg_candidates = _read_jsonl(work / "candidates_degradation.jsonl")
        cost_candidates = _read_jsonl(work / "candidates_cost.jsonl")
        all_candidates = dup_candidates + deg_candidates + cost_candidates

        def _run_semantic(lease: Any) -> dict[str, Any]:
            before = oracle.stats.to_dict()
            results = _evaluate_semantic_with_resume(
                oracle,
                dup_candidates + deg_candidates,
                work / "eval_semantic.jsonl",
                workers=workers,
                queue=queue,
                lease=lease,
            )
            after = oracle.stats.to_dict()
            return {
                "evaluated": len(results),
                "stats_before": before,
                "stats_after": after,
            }

        semantic_summary = _run_stage(
            queue,
            step="evaluate_semantic",
            seed=seed,
            params={**common_params, "total": len(dup_candidates) + len(deg_candidates)},
            versions=versions,
            worker=worker_name,
            fn=_run_semantic,
        )

        def _run_cost(lease: Any) -> dict[str, Any]:
            before = oracle.stats.to_dict()
            results = _evaluate_cost_with_resume(
                oracle,
                cost_candidates,
                work / "eval_cost.jsonl",
                workers=workers,
                queue=queue,
                lease=lease,
            )
            after = oracle.stats.to_dict()
            return {
                "evaluated": len(results),
                "stats_before": before,
                "stats_after": after,
            }

        cost_summary = _run_stage(
            queue,
            step="evaluate_cost",
            seed=seed,
            params={**common_params, "total": len(cost_candidates)},
            versions=versions,
            worker=worker_name,
            fn=_run_cost,
        )
        semantic_results = _load_eval_results(work / "eval_semantic.jsonl")
        cost_results = _load_eval_results(work / "eval_cost.jsonl")
        eval_results = {**semantic_results, **cost_results}
        repo_entries = collect_summary["repos_manifest"]["repos"]
        examples = build_examples(
            all_candidates,
            eval_results,
            repo_entries=repo_entries,
            tool_versions=versions,
        )
        _write_jsonl_atomic(output / "examples.jsonl", examples)
        splits_payload = build_splits_payload(examples, seed=seed)
        _write_json_atomic(output / "splits.json", splits_payload)
        metrics = _metrics_from_examples(examples, splits_payload)
        parity: dict[str, Any]
        if skip_parity:
            parity = {"parity_ok": None, "skipped": True}
        else:
            parity = _run_parity_check(
                work,
                all_candidates=all_candidates,
                workers=workers,
                sample_size=parity_sample_size,
            )
        if oracle.stats.batches_run == 0:
            oracle_stats = {
                "containers_launched": 0,
                "sides_executed": 0,
                "cache_hits": 0,
                "note": "oracle injecte (mock) ou cache complet",
            }
        else:
            oracle_stats = oracle.stats.to_dict()
        if isinstance(semantic_summary, dict) and isinstance(cost_summary, dict):
            oracle_stats["semantic_stage"] = {
                "evaluated": semantic_summary.get("evaluated"),
                "stats_after": semantic_summary.get("stats_after"),
            }
            oracle_stats["cost_stage"] = {
                "evaluated": cost_summary.get("evaluated"),
                "stats_after": cost_summary.get("stats_after"),
            }
        selection_info = collect_summary["selection"]
        total_examples = len(examples)
        cost_examples = metrics["cost"]
        degradation = metrics["degradation"]
        raw_optimal = sum(
            1
            for example in examples
            if example["track"] == "cost"
            and isinstance(example.get("cost_truth"), dict)
            and example["cost_truth"].get("already_optimal")
        )
        report: dict[str, Any] = {
            "schema": SCHEMA_VERSION,
            "total_examples": total_examples,
            "label_distribution": metrics["label_distribution"],
            "raw_label_distribution": metrics["raw_label_distribution"],
            "track_counts": metrics["track_counts"],
            "axis_counts": metrics["axis_counts"],
            "source_stratum_counts": metrics["source_stratum_counts"],
            "resolution_level_distribution": metrics["resolution_level_distribution"],
            "real_code_fraction": metrics["real_code_fraction"],
            "real_code_fraction_by_split": metrics["real_code_fraction_by_split"],
            "business_code_fraction": metrics["business_code_fraction"],
            "business_code_fraction_by_split": metrics["business_code_fraction_by_split"],
            "real_vs_synthetic_examples": metrics["real_vs_synthetic_examples"],
            "unchanged_oss_fraction": metrics["unchanged_oss_fraction"],
            "unchanged_oss_fraction_by_split": metrics["unchanged_oss_fraction_by_split"],
            "duplication": metrics["duplication"],
            "cost": {
                **cost_examples,
                "real_optimal_count": raw_optimal,
            },
            "degradation": degradation,
            "split_counts": metrics["split_counts"],
            "validation_subsplits": splits_payload["validation_subsplits"],
            "zero_leakage": _check_leakage_files(splits_payload),
            "quarantined_count": metrics["quartined_count"],
            "unresolved_license_count": metrics["unresolved_license_count"],
            "f_labeled_negative_count": metrics["f_labeled_negative_count"],
            "dataset": {
                "unique_functions": selection_info["unique_functions_selected"],
                "unique_functions_available": selection_info["unique_functions_available"],
                "source_units": selection_info["selected_count"],
                "chunks_selected": selection_info["chunks_selected"],
                "cap_per_repo": selection_info["cap_per_repo"],
                "max_repo_share": selection_info["max_repo_share"],
                "per_repo_selected": selection_info["per_repo_selected"],
                "per_repo_available": selection_info["per_repo_available"],
                "shares": selection_info["shares"],
                "strata_counts": selection_info["strata_counts"],
            },
            "repos": {
                name: {
                    "slug": entry.get("slug"),
                    "commit": entry.get("commit"),
                    "spdx": entry.get("spdx"),
                    "license_source": (entry.get("license_audit") or {}).get("source_path"),
                    "license_resolved": (entry.get("license_audit") or {}).get("resolved"),
                    "quarantined": bool(entry.get("quarantined", False)),
                }
                for name, entry in sorted(repo_entries.items())
                if isinstance(entry, dict)
            },
            "pinned_commits": {
                name: entry.get("commit")
                for name, entry in sorted(repo_entries.items())
                if isinstance(entry, dict)
            },
            "licenses": collect_summary["licenses"],
            "extra_repos": {
                "admitted_count": collect_summary["extra_repos_count"],
                "admitted": collect_summary["admitted_extra_repos"],
            },
            "git_mining": git_summary,
            "candidate_generation": candidate_summary,
            "oracle": oracle_stats,
            "parity": parity,
            "seed": seed,
            "tool_versions": versions,
            "duration_s": round(time.perf_counter() - started, 3),
            "data_disk": {
                "path": str(data_scope),
                "bytes": _disk_usage_bytes(data_scope),
                "human": _disk_du_human(data_scope),
                "limit_bytes": 2 * 1024**3,
                "within_limit": _disk_usage_bytes(data_scope) <= 2 * 1024**3,
            },
        }
        manifest_metrics = {
            "schema": SCHEMA_VERSION,
            "seed": seed,
            "commits": report["pinned_commits"],
            "licenses": report["licenses"],
            "tool_versions": versions,
            "total_examples": total_examples,
            "label_distribution": report["label_distribution"],
            "raw_label_distribution": report["raw_label_distribution"],
            "cost_distribution": {
                "optimality": cost_examples["optimality"],
                "complexity_class": cost_examples["complexity_class"],
                "reference_complexity_class": cost_examples["reference_complexity_class"],
            },
            "real_code_fraction": report["real_code_fraction"],
            "zero_leakage_ok": report["zero_leakage"]["ok"],
            "unique_functions": selection_info["unique_functions_selected"],
        }
        manifest = build_manifest(
            output,
            model_name="poc_v1",
            artifact_type="code_blosum",
            ir_version="1",
            git_commit=_repo_git_commit(repo_scope),
            metrics=manifest_metrics,
            created_at_utc=_repo_git_timestamp(repo_scope),
            files=["examples.jsonl", "splits.json"],
        )
        write_manifest(manifest, output / "manifest.json")
        verified_manifest = verify_manifest(output / "manifest.json", output)
        report["manifest"] = {
            "path": "manifest.json",
            "sha256": sha256_file(output / "manifest.json"),
            "files": verified_manifest["files"],
        }
        report["manifest_verified"] = True
        errors = validate_dataset_report(report)
        report["validation_errors"] = errors
        _write_json_atomic(output / "report.json", report)
        if errors:
            raise PocPipelineError(f"Rapport final invalide: {errors}")
        if cleanup_work:
            cleanup = _cleanup_work_after_freeze(work)
            report["work_cleanup"] = cleanup
            report["data_disk"]["bytes"] = _disk_usage_bytes(data_scope)
            report["data_disk"]["human"] = _disk_du_human(data_scope)
            report["data_disk"]["within_limit"] = _disk_usage_bytes(data_scope) <= 2 * 1024**3
            _write_json_atomic(output / "report.json", report)
        return report
    finally:
        _Tracker.active_workers = 0
        if isinstance(oracle, BatchOracle):
            oracle.close()


def main(argv: Sequence[str] | None = None) -> int:
    repo_root = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(
        description="Pipeline POC Phase 3 (collecte, git mining, oracle par lots, splits)"
    )
    parser.add_argument("--out", default=str(repo_root / "data" / "poc_v1"))
    parser.add_argument("--work", default=str(repo_root / "data" / "work" / "poc"))
    parser.add_argument("--seed", type=int, default=DEFAULT_SEED)
    parser.add_argument("--workers", type=int, default=DEFAULT_WORKERS)
    parser.add_argument("--resume", action="store_true")
    parser.add_argument("--verify-only", action="store_true")
    parser.add_argument("--no-clone", action="store_true")
    parser.add_argument("--no-network", action="store_true")
    parser.add_argument("--skip-parity", action="store_true")
    parser.add_argument("--parity-sample-size", type=int, default=50)
    parser.add_argument("--keep-work", action="store_true")
    args = parser.parse_args(argv)
    try:
        report = run_pipeline(
            output_dir=args.out,
            work_dir=args.work,
            seed=args.seed,
            workers=args.workers,
            resume=args.resume,
            verify_only=args.verify_only,
            allow_clone=not args.no_clone,
            allow_network=not args.no_network,
            skip_parity=args.skip_parity,
            repo_root=repo_root,
            parity_sample_size=args.parity_sample_size,
            cleanup_work=not args.keep_work,
        )
    except (
        PocPipelineError,
        QueueError,
        LeaseExpiredError,
        collector.CollectorError,
        git_miner.GitMinerError,
    ) as exc:
        print(f"ERROR: {type(exc).__name__}: {exc}", file=sys.stderr)
        return 1
    print(
        json.dumps(
            {
                "schema": report.get("schema"),
                "total_examples": report.get("total_examples"),
                "validation_errors": report.get("validation_errors", []),
                "resume_noop": bool(report.get("_resume_noop", False)),
                "report": str(Path(args.out) / "report.json"),
                "data_disk": report.get("data_disk"),
            },
            sort_keys=True,
            indent=2,
            ensure_ascii=False,
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
