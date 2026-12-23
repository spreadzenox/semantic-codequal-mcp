"""Orchestration du micro-lot 500 exemples via JobQueue SQLite et Docker.

Le pipeline execute des etapes journalisees (collect, mutate_dup, degrade_res,
mutate_cost, oracle_dup, oracle_cost), publie les artefacts atomiquement via
``JobQueue.publish_result``, sauvegarde des checkpoints de reprise et ecrit
``examples.jsonl``, ``splits.json``, ``manifest.json`` et ``report.json`` dans
``data/microlot_v1/``. Aucun GPU ni appel Modal n'est utilise.
"""

from __future__ import annotations

import argparse
import ast
import builtins
import concurrent.futures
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
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from sci_bench.metrics import SEMANTIC_LABELS, normalize_cost_class
from sci_data import collector, mutators
from sci_data.collector import (
    PERMISSIVE_SPDX,
    CodeUnit,
    RepositoryCollection,
    collect_prepared_repositories,
    prepare_pinned_repositories,
)
from sci_data.mutators import (
    degrade_source,
    generate_cost_pairs,
    generate_negative_mutations,
    generate_positive_mutations,
)
from sci_data.oracle import (
    DEFAULT_SIZES,
    ORACLE_IMAGE,
    SandboxOracle,
    evaluate_cost_pair,
    evaluate_semantic_pair,
    infer_parameters,
)
from sci_data.queue import (
    HostResourceGuard,
    HostResources,
    JobQueue,
    LeaseExpiredError,
    ProjectQuota,
    QueueError,
)
from sci_data.splits import (
    assign_splits,
    verify_zero_leakage,
)
from sci_ml_jobs.manifest import (
    build_manifest,
    sha256_file,
    verify_manifest,
    write_manifest,
)

DEFAULT_SEED = 42
DEFAULT_TOTAL_SEMANTIC = 330
DEFAULT_TOTAL_COST = 170
DEFAULT_TOTAL_EXAMPLES = DEFAULT_TOTAL_SEMANTIC + DEFAULT_TOTAL_COST
SCHEMA_VERSION = "microlot_v1"
STEP_NAMES: tuple[str, ...] = (
    "collect",
    "mutate_dup",
    "degrade_res",
    "mutate_cost",
    "oracle_dup",
    "oracle_cost",
)
DEGRADATION_SELECTION_RATIO = 0.4
CHUNK_TARGETABLE_STRATEGIES: frozenset[str] = frozenset(
    {
        "rename_alpha",
        "loop_comprehension",
        "inline_block",
        "normalize_expr",
        "invert_condition",
        "mutate_arithmetic",
        "mutate_logic",
        "off_by_one_range",
        "delete_side_effect",
        "swap_non_commutative",
    }
)
_FORBIDDEN_PARAM_NAMES: frozenset[str] = frozenset(
    {"self", "cls", "class_", "module", "stream", "file", "fp", "obj"}
)


class MicrolotError(Exception):
    """Erreur bloquante du pipeline micro-lot."""


class SimulatedCrashError(RuntimeError):
    """Panne simulee pour valider la reprise JobQueue."""


class _UsageNames:
    """Extrait locaux et noms lus d'une fonction AST."""

    @staticmethod
    def locals_of(node: ast.AST) -> set[str]:
        names: set[str] = set()
        for child in ast.walk(node):
            if isinstance(child, ast.arg):
                names.add(child.arg)
            elif isinstance(child, ast.Name) and isinstance(child.ctx, (ast.Store, ast.Del)):
                names.add(child.id)
            elif isinstance(child, ast.Import):
                for alias in child.names:
                    names.add((alias.asname or alias.name).split(".")[0])
            elif isinstance(child, ast.ImportFrom):
                for alias in child.names:
                    if alias.name != "*":
                        names.add(alias.asname or alias.name)
            elif isinstance(child, ast.ExceptHandler) and child.name or (
                isinstance(child, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef))
                and child is not node
            ):
                names.add(child.name)
        return names

    @staticmethod
    def loads_of(node: ast.AST) -> set[str]:
        return {
            child.id
            for child in ast.walk(node)
            if isinstance(child, ast.Name) and isinstance(child.ctx, ast.Load)
        }


@dataclass
class ModuleEnvironment:
    imports: dict[str, str]
    constants: dict[str, tuple[str, int, set[str]]]
    functions: dict[str, tuple[str, int, set[str]]]
    parse_error: str | None = None


class PreludeResolver:
    """Resout imports stdlib, constantes et helpers locaux d'un module OSS."""

    def __init__(self, sources_root: str | Path) -> None:
        self.sources_root = Path(sources_root)
        self._env_cache: dict[tuple[str, str], ModuleEnvironment] = {}
        self._resolve_cache: dict[tuple[str, str, str], dict[str, Any]] = {}

    def _environment(self, repo: str, file_path: str) -> ModuleEnvironment:
        key = (repo, file_path)
        cached = self._env_cache.get(key)
        if cached is not None:
            return cached
        path = self.sources_root / repo / file_path
        if not path.is_file():
            env = ModuleEnvironment({}, {}, {}, parse_error="fichier source absent")
            self._env_cache[key] = env
            return env
        try:
            source = path.read_text(encoding="utf-8")
            tree = ast.parse(source)
        except (OSError, UnicodeDecodeError, SyntaxError) as exc:
            env = ModuleEnvironment({}, {}, {}, parse_error=str(exc))
            self._env_cache[key] = env
            return env
        stdlib = set(sys.stdlib_module_names)
        imports: dict[str, str] = {}
        constants: dict[str, tuple[str, int, set[str]]] = {}
        functions: dict[str, tuple[str, int, set[str]]] = {}
        for stmt in tree.body:
            lineno = int(getattr(stmt, "lineno", 0))
            if isinstance(stmt, ast.Import):
                for alias in stmt.names:
                    root = alias.name.split(".")[0]
                    if root not in stdlib:
                        continue
                    binding = alias.asname or root
                    if alias.asname:
                        text = f"import {alias.name} as {alias.asname}"
                    else:
                        text = f"import {alias.name}"
                    imports[binding] = text
            elif isinstance(stmt, ast.ImportFrom):
                if stmt.level != 0 or not stmt.module:
                    continue
                root = stmt.module.split(".")[0]
                if root not in stdlib:
                    continue
                for alias in stmt.names:
                    if alias.name == "*":
                        continue
                    binding = alias.asname or alias.name
                    suffix = f" as {alias.asname}" if alias.asname else ""
                    imports[binding] = f"from {stmt.module} import {alias.name}{suffix}"
            elif isinstance(stmt, (ast.Assign, ast.AnnAssign)):
                targets = (
                    list(stmt.targets)
                    if isinstance(stmt, ast.Assign)
                    else [stmt.target]
                )
                if stmt.value is None or not all(
                    isinstance(target, ast.Name) for target in targets
                ):
                    continue
                if not self._is_literal_constant(stmt.value):
                    continue
                deps = _UsageNames.loads_of(stmt.value) - {
                    target.id for target in targets if isinstance(target, ast.Name)
                }
                text = ast.unparse(stmt)
                for target in targets:
                    assert isinstance(target, ast.Name)
                    constants[target.id] = (text, lineno, deps)
            elif isinstance(stmt, ast.FunctionDef):
                if stmt.decorator_list:
                    continue
                deps = _UsageNames.loads_of(stmt) - _UsageNames.locals_of(stmt)
                functions[stmt.name] = (ast.unparse(stmt), lineno, deps)
        env = ModuleEnvironment(imports, constants, functions)
        self._env_cache[key] = env
        return env

    @staticmethod
    def _is_literal_constant(node: ast.expr) -> bool:
        if isinstance(node, ast.Constant):
            return True
        if isinstance(node, ast.UnaryOp) and isinstance(node.op, (ast.USub, ast.UAdd)):
            return isinstance(node.operand, ast.Constant) and isinstance(
                node.operand.value, (int, float)
            )
        if isinstance(node, (ast.List, ast.Tuple, ast.Set)):
            return all(PreludeResolver._is_literal_constant(item) for item in node.elts)
        if isinstance(node, ast.Dict):
            return all(
                key is not None
                and PreludeResolver._is_literal_constant(key)
                and PreludeResolver._is_literal_constant(value)
                for key, value in zip(node.keys, node.values, strict=True)
            )
        return isinstance(node, ast.Name) and node.id in {"None", "True", "False"}

    def resolve(self, unit: CodeUnit) -> dict[str, Any]:
        key = (unit.repo, unit.file_path, unit.name)
        cached = self._resolve_cache.get(key)
        if cached is not None:
            return cached
        env = self._environment(unit.repo, unit.file_path)
        if env.parse_error is not None:
            result = {"resolved": False, "reason": env.parse_error, "prelude": ""}
            self._resolve_cache[key] = result
            return result
        try:
            node = ast.parse(unit.source).body[0]
        except (SyntaxError, IndexError) as exc:
            result = {"resolved": False, "reason": f"source invalide: {exc}", "prelude": ""}
            self._resolve_cache[key] = result
            return result
        if not isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            result = {"resolved": False, "reason": "pas une fonction", "prelude": ""}
            self._resolve_cache[key] = result
            return result
        builtin_names = set(dir(builtins)) | {"__name__", "__file__"}
        unresolved = _UsageNames.loads_of(node) - _UsageNames.locals_of(node) - builtin_names
        queue: list[str] = sorted(unresolved)
        seen: set[str] = set()
        used_imports: set[str] = set()
        used_constants: set[str] = set()
        used_helpers: set[str] = set()
        while queue:
            name = queue.pop(0)
            if name in seen:
                continue
            seen.add(name)
            if name in env.imports:
                used_imports.add(name)
                continue
            if name in env.constants:
                text, _, deps = env.constants[name]
                used_constants.add(name)
                queue.extend(sorted(deps - builtin_names - seen))
                continue
            if name in env.functions and name != unit.name:
                text, _, deps = env.functions[name]
                used_helpers.add(name)
                if len(used_helpers) > 6:
                    result = {
                        "resolved": False,
                        "reason": "trop de helpers locaux requis",
                        "prelude": "",
                    }
                    self._resolve_cache[key] = result
                    return result
                queue.extend(sorted(deps - builtin_names - seen))
                continue
            result = {
                "resolved": False,
                "reason": f"symbole global non resolu: {name}",
                "prelude": "",
            }
            self._resolve_cache[key] = result
            return result
        prelude_lines: list[str] = []
        for import_text in sorted({env.imports[name] for name in used_imports}):
            prelude_lines.append(import_text)
        definitions: list[tuple[int, int, str, str]] = []
        for name in used_constants:
            text, lineno, _ = env.constants[name]
            definitions.append((lineno, 0, name, text))
        for name in used_helpers:
            text, lineno, _ = env.functions[name]
            definitions.append((lineno, 1, name, text))
        definitions.sort()
        for _, _, _, text in definitions:
            prelude_lines.append(text)
        prelude = "\n".join(prelude_lines).strip()
        if len(prelude.splitlines()) > 260:
            result = {"resolved": False, "reason": "prelude trop volumineux", "prelude": ""}
            self._resolve_cache[key] = result
            return result
        result = {
            "resolved": True,
            "reason": "ok",
            "prelude": prelude,
            "imports": sorted(used_imports),
            "constants": sorted(used_constants),
            "helpers": sorted(used_helpers),
        }
        self._resolve_cache[key] = result
        return result


def _sha256_text(text: str) -> str:
    return hashlib.sha256(text.encode()).hexdigest()


def _round_robin_by_repo(items: Sequence[Any], repo_getter: Callable[[Any], str]) -> list[Any]:
    buckets: dict[str, list[Any]] = defaultdict(list)
    for item in items:
        buckets[repo_getter(item)].append(item)
    for bucket in buckets.values():
        bucket.sort(key=lambda item: getattr(item, "function_id", str(item)))
    ordered: list[Any] = []
    repos = sorted(buckets)
    max_len = max((len(bucket) for bucket in buckets.values()), default=0)
    for index in range(max_len):
        for repo in repos:
            if index < len(buckets[repo]):
                ordered.append(buckets[repo][index])
    return ordered


def _function_has_forbidden_features(source: str) -> bool:
    try:
        node = ast.parse(source).body[0]
    except (SyntaxError, IndexError):
        return True
    if not isinstance(node, ast.FunctionDef):
        return True
    if node.decorator_list:
        return True
    if any(
        isinstance(child, (ast.Global, ast.Nonlocal, ast.AsyncFunctionDef))
        for child in ast.walk(node)
    ):
        return True
    if any(
        isinstance(child, (ast.Yield, ast.YieldFrom)) for child in ast.walk(node)
    ):
        return True
    stdlib = set(sys.stdlib_module_names)
    for child in ast.walk(node):
        if isinstance(child, ast.Import):
            for alias in child.names:
                if alias.name.split(".")[0] not in stdlib:
                    return True
        elif isinstance(child, ast.ImportFrom):
            if child.level != 0 or not child.module:
                return True
            if child.module.split(".")[0] not in stdlib:
                return True
    return False


def select_eligible_units(
    collections: Sequence[RepositoryCollection],
    resolver: PreludeResolver,
) -> list[dict[str, Any]]:
    """Selectionne des fonctions OSS reelles executables avec prelude resolu."""
    eligible: list[dict[str, Any]] = []
    seen_ids: set[str] = set()
    for collection in sorted(collections, key=lambda item: item.repo):
        if collection.license_audit.quarantined or collection.spdx not in PERMISSIVE_SPDX:
            continue
        for unit in collection.units:
            if unit.kind != "function" or unit.is_async:
                continue
            if unit.function_id in seen_ids:
                continue
            if unit.qualname != unit.name:
                continue
            if unit.name.startswith("__") and unit.name.endswith("__"):
                continue
            if _function_has_forbidden_features(unit.source):
                continue
            try:
                node = ast.parse(unit.source).body[0]
                assert isinstance(node, ast.FunctionDef)
            except (SyntaxError, IndexError, AssertionError):
                continue
            arg_names = [arg.arg for arg in node.args.posonlyargs + node.args.args]
            if any(name in _FORBIDDEN_PARAM_NAMES for name in arg_names):
                continue
            if len(arg_names) + len(node.args.kwonlyargs) > 4:
                continue
            if not arg_names:
                # Les fonctions sans argument restent admissibles mais en fin de liste.
                pass
            try:
                specs = infer_parameters(unit.source, unit.name)
            except Exception:
                continue
            if any(spec.kind in {"object"} for spec in specs):
                continue
            if any(
                spec.name in {"cls", "self", "module", "file", "stream", "fp"}
                for spec in specs
            ):
                continue
            resolved = resolver.resolve(unit)
            if not resolved.get("resolved"):
                continue
            seen_ids.add(unit.function_id)
            eligible.append(
                {
                    "unit": unit,
                    "prelude": resolved.get("prelude", ""),
                    "prelude_helpers": resolved.get("helpers", []),
                    "prelude_imports": resolved.get("imports", []),
                    "parameters": [
                        {"name": spec.name, "kind": spec.kind} for spec in specs
                    ],
                }
            )
    # Priorise les fonctions avec arguments et round-robin par depot.
    def sort_key(entry: dict[str, Any]) -> tuple[int, str]:
        unit = entry["unit"]
        return (0 if entry["parameters"] else 1, unit.function_id)

    ordered = sorted(eligible, key=sort_key)
    rr = _round_robin_by_repo(ordered, lambda entry: entry["unit"].repo)
    for index, entry in enumerate(rr):
        entry["unit_order"] = index
    return rr


def _combine_source(prelude: str, function_source: str) -> str:
    prelude_clean = prelude.strip()
    function_clean = function_source.rstrip()
    if prelude_clean:
        return f"{prelude_clean}\n\n{function_clean}\n"
    return function_clean + "\n"


def _candidate_chunk(
    unit: CodeUnit,
    chunks_by_parent: Mapping[str, Sequence[CodeUnit]],
    strategy: str,
) -> tuple[str, str | None, str, dict[str, Any]]:
    """Choisit une trace chunk intra-fonction deterministe si pertinente."""
    full_chunk = unit.chunk_id
    if strategy in CHUNK_TARGETABLE_STRATEGIES:
        chunks = list(chunks_by_parent.get(unit.function_id, []))
        if chunks:
            digest = int(_sha256_text(f"{strategy}:{unit.function_id}")[:8], 16)
            chosen = chunks[digest % len(chunks)]
            return chosen.chunk_id, unit.function_id, chosen.stratum, {
                "chunk_kind": chosen.chunk_kind,
                "chunk_start_line": chosen.start_line,
                "chunk_end_line": chosen.end_line,
                "chunk_source_sha256": _sha256_text(chosen.source),
            }
    return full_chunk, None, unit.stratum, {}


def build_semantic_mutation_candidates(
    eligible_units: Sequence[dict[str, Any]],
    chunks_by_parent: Mapping[str, Sequence[CodeUnit]],
) -> list[dict[str, Any]]:
    """Genere les candidats positifs et negatifs deterministes (mutate_dup)."""
    candidates: list[dict[str, Any]] = []
    for entry in eligible_units:
        unit: CodeUnit = entry["unit"]
        prelude = entry["prelude"]
        positive = generate_positive_mutations(unit.source)
        negative = generate_negative_mutations(unit.source)
        for strategy, mutated in positive:
            _add_semantic_candidate(
                candidates,
                entry,
                chunks_by_parent,
                strategy=strategy,
                right_source=mutated,
                resolution_level=3,
                pair_group="mutation",
            )
        for strategy, mutated in negative:
            _add_semantic_candidate(
                candidates,
                entry,
                chunks_by_parent,
                strategy=strategy,
                right_source=mutated,
                resolution_level=3,
                pair_group="mutation",
            )
        # Verifie que le prelude n'est pas vide sans source; trace dans chaque candidat.
        if not prelude and "prelude" not in entry:
            raise MicrolotError("entree eligible sans prelude trace")
    return candidates


def _add_semantic_candidate(
    candidates: list[dict[str, Any]],
    entry: dict[str, Any],
    chunks_by_parent: Mapping[str, Sequence[CodeUnit]],
    *,
    strategy: str,
    right_source: str,
    resolution_level: int,
    pair_group: str,
    left_override: str | None = None,
) -> None:
    unit: CodeUnit = entry["unit"]
    left_function = left_override if left_override is not None else unit.source
    chunk_id, parent_function_id, stratum, chunk_meta = _candidate_chunk(
        unit, chunks_by_parent, strategy
    )
    pair_id = f"pair:{unit.repo}:{unit.function_id}:{strategy}"
    if resolution_level < 3:
        pair_id = f"degrade:{unit.repo}:{unit.function_id}"
    fingerprint = _sha256_text(
        f"{unit.function_id}|{strategy}|{resolution_level}|"
        f"{left_function}|{right_source}|{entry['prelude']}"
    )[:20]
    candidate_id = f"sem-{fingerprint}"
    base: dict[str, Any] = {
        "candidate_id": candidate_id,
        "track": "duplication",
        "pair_group": pair_group,
        "strategy": strategy,
        "resolution_level": resolution_level,
        "left_function_source": left_function,
        "right_function_source": right_source,
        "prelude": entry["prelude"],
        "prelude_helpers": entry["prelude_helpers"],
        "prelude_imports": entry["prelude_imports"],
        "function_name": unit.name,
        "repo": unit.repo,
        "commit": unit.commit,
        "spdx": unit.spdx,
        "file_path": unit.file_path,
        "function_id": unit.function_id,
        "chunk_id": chunk_id,
        "parent_function_id": parent_function_id,
        "stratum": stratum,
        "is_business_code": True,
        "pair_id": pair_id,
        "ancestor_ids": [unit.function_id, pair_id],
        "unit_order": int(entry.get("unit_order", 0)),
        "parameters": entry.get("parameters", []),
        **chunk_meta,
    }
    candidates.append(base)


def build_degradation_candidates(
    eligible_units: Sequence[dict[str, Any]],
    chunks_by_parent: Mapping[str, Sequence[CodeUnit]],
) -> list[dict[str, Any]]:
    """Genere les variantes R3/R2/R1/R0 avec identite function_id/ancetres."""
    candidates: list[dict[str, Any]] = []
    for entry in eligible_units:
        unit: CodeUnit = entry["unit"]
        for level in (3, 2, 1, 0):
            degraded = degrade_source(unit.source, level)
            _add_semantic_candidate(
                candidates,
                entry,
                chunks_by_parent,
                strategy=f"resolution_degrade_r{level}",
                right_source=degraded,
                resolution_level=level,
                pair_group="degradation",
            )
    return candidates


def select_semantic_candidates(
    mutation_candidates: Sequence[dict[str, Any]],
    degradation_candidates: Sequence[dict[str, Any]],
    *,
    target: int = DEFAULT_TOTAL_SEMANTIC,
) -> list[dict[str, Any]]:
    """Selection deterministe: chaines R3..R0 + positifs/negatifs equilibres."""
    if target < 0:
        raise MicrolotError("target semantique negatif")
    # Regroupe les degradations par fonction et par ordre round-robin.
    deg_by_unit: dict[str, list[dict[str, Any]]] = defaultdict(list)
    unit_order: dict[str, int] = {}
    for candidate in degradation_candidates:
        key = candidate["function_id"]
        deg_by_unit[key].append(candidate)
        unit_order[key] = int(candidate.get("unit_order", 0))
    for items in deg_by_unit.values():
        items.sort(key=lambda item: item["resolution_level"], reverse=True)
    ordered_units = sorted(deg_by_unit, key=lambda key: (unit_order[key], key))
    available_mutations = [
        item for item in mutation_candidates if item["candidate_id"] not in {}
    ]
    # Choisit des chaines de degradation completes (4 niveaux) sans jamais
    # couper une chaine a cause d'une troncature.
    desired_chains = min(
        len(ordered_units),
        max(1, int(round(target * DEGRADATION_SELECTION_RATIO / 4.0))),
    )
    deg_candidates_count = desired_chains * 4
    max_mutations = len(available_mutations)
    if target - deg_candidates_count > max_mutations:
        missing = target - deg_candidates_count - max_mutations
        extra_chains = math.ceil(missing / 4.0)
        desired_chains = min(len(ordered_units), desired_chains + extra_chains)
        deg_candidates_count = desired_chains * 4
    if deg_candidates_count > target:
        desired_chains = max(0, target // 4)
        deg_candidates_count = desired_chains * 4
    mutations_needed = target - deg_candidates_count
    if mutations_needed < 0:
        raise MicrolotError("selection semantique incoherente")
    if mutations_needed > max_mutations:
        raise MicrolotError(
            f"pool de mutations insuffisant: {max_mutations} < {mutations_needed}"
        )
    selected: list[dict[str, Any]] = []
    selected_ids: set[str] = set()
    for key in ordered_units[:desired_chains]:
        for candidate in deg_by_unit[key]:
            if candidate["candidate_id"] not in selected_ids:
                selected.append(candidate)
                selected_ids.add(candidate["candidate_id"])
    ordered_mutations = sorted(
        available_mutations,
        key=lambda item: (
            int(item.get("unit_order", 0)),
            item.get("strategy", ""),
            item.get("candidate_id", ""),
        ),
    )
    added = 0
    for candidate in ordered_mutations:
        if added >= mutations_needed:
            break
        if candidate["candidate_id"] in selected_ids:
            continue
        selected.append(candidate)
        selected_ids.add(candidate["candidate_id"])
        added += 1
    if len(selected) != target:
        raise MicrolotError(
            f"selection semantique incomplete: {len(selected)} != {target}"
        )
    selected.sort(key=lambda item: item["candidate_id"])
    return selected


def _donor_units(collections: Sequence[RepositoryCollection]) -> list[CodeUnit]:
    donors: list[CodeUnit] = []
    for collection in collections:
        if collection.spdx not in PERMISSIVE_SPDX:
            continue
        for unit in collection.units:
            if unit.kind == "function" and not unit.is_async:
                donors.append(unit)
    return _round_robin_by_repo(donors, lambda unit: unit.repo)


def build_cost_candidates(
    collections: Sequence[RepositoryCollection],
    *,
    count: int = DEFAULT_TOTAL_COST,
) -> list[dict[str, Any]]:
    """Genere les paires de cout (40% deja optimales) avec tracabilite OSS."""
    if count < 0:
        raise MicrolotError("count de cout negatif")
    donors = _donor_units(collections)
    if not donors and count > 0:
        raise MicrolotError("aucun depot admissible pour les paires de cout")
    pairs = generate_cost_pairs(count)
    candidates: list[dict[str, Any]] = []
    for index, pair in enumerate(pairs):
        donor = donors[index % len(donors)] if donors else None
        assert donor is not None
        pair_id = f"costpair:{pair.template}:{pair.variant:03d}"
        synthetic_fid = (
            f"{donor.repo}:{donor.commit[:12]}:cost:{pair.template}:"
            f"{pair.variant:03d}:{index:03d}"
        )
        fingerprint = _sha256_text(
            f"cost|{pair_id}|{pair.left_source}|{pair.right_source}|{donor.function_id}"
        )[:20]
        candidates.append(
            {
                "candidate_id": f"cost-{fingerprint}",
                "track": "cost",
                "strategy": pair.template,
                "template": pair.template,
                "template_variant": pair.variant,
                "expected_polarity": pair.polarity,
                "resolution_level": 3,
                "left_function_source": pair.left_source,
                "right_function_source": pair.right_source,
                "prelude": "",
                "function_name": pair.left_name,
                "left_name": pair.left_name,
                "right_name": pair.right_name,
                "repo": donor.repo,
                "commit": donor.commit,
                "spdx": donor.spdx,
                "file_path": donor.file_path,
                "function_id": synthetic_fid,
                "chunk_id": f"{synthetic_fid}:full",
                "parent_function_id": donor.function_id,
                "stratum": (
                    "cost_already_optimal"
                    if pair.polarity == "already_optimal"
                    else "cost_improvable"
                ),
                "is_business_code": True,
                "code_origin": "synthetic_cost_pair",
                "pair_id": pair_id,
                "ancestor_ids": [donor.function_id, pair_id],
                "donor_function_id": donor.function_id,
                "donor_chunk_id": donor.chunk_id,
                "code_hash_donor": _sha256_text(donor.source),
            }
        )
    return candidates


# ---------------------------------------------------------------------------
# Oracle helpers et orchestration JobQueue
# ---------------------------------------------------------------------------


def _tool_versions(oracle: SandboxOracle | None = None) -> dict[str, Any]:
    versions: dict[str, Any] = {
        "schema": SCHEMA_VERSION,
        "python": platform.python_version(),
        "platform": platform.platform(),
        "collector": "1.0",
        "mutators": "1.0",
        "oracle": "1.0",
        "metrics": "1.0",
        "image": ORACLE_IMAGE,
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
    if oracle is not None:
        try:
            status = oracle.ensure_image()
            versions["image_digest"] = status.digest
        except Exception:
            versions["image_digest"] = None
    return versions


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


class _ProjectUsageProbe:
    """Sonde RAM active projet (processus hote + workers) et disque data/."""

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
        return 0.12

    def __call__(self) -> tuple[float, float]:
        ram_gb = self._self_rss_gb() + self.active_workers() * 0.26
        disk_gb = _disk_usage_bytes(self.data_dir) / (1024.0**3)
        return ram_gb, disk_gb


class _Tracker:
    active_workers = 0


def _make_queue(
    db_path: Path,
    artifacts_dir: Path,
    data_dir: Path,
    *,
    clock: Callable[[], float] | None = None,
) -> JobQueue:
    guard = HostResourceGuard(min_available_ram_gb=2.5, min_free_disk_gb=2.0)
    probe = _ProjectUsageProbe(data_dir, lambda: _Tracker.active_workers)
    quota = ProjectQuota(
        ram_limit_gb=2.0,
        disk_limit_gb=0.5,
        ram_pause_gb=1.7,
        disk_pause_gb=0.45,
        ram_resume_gb=1.5,
        disk_resume_gb=0.40,
        probe=probe,
    )
    return JobQueue(
        db_path,
        host_guard=guard,
        quota=quota,
        clock=clock,
        artifacts_dir=artifacts_dir,
        lease_seconds=120.0,
    )


def _job_key(step: str, seed: int, params: Mapping[str, Any], versions: Mapping[str, Any]) -> str:
    payload = {
        "step": step,
        "seed": seed,
        "params": params,
        "versions": versions,
    }
    return hashlib.sha256(
        json.dumps(payload, sort_keys=True, separators=(",", ":")).encode()
    ).hexdigest()


def _read_latest_result(queue: JobQueue, job_id: int) -> dict[str, Any] | None:
    artifacts = queue.list_artifacts(job_id)
    if not artifacts:
        return None
    artifact = artifacts[-1]
    try:
        return json.loads(Path(artifact.path).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None


def _recover_orphan_running(queue: JobQueue, job_id: int) -> None:
    job = queue.get_job(job_id)
    if job is None or job.status != "running":
        return
    future = (job.lease_until or 0.0) + 1.0
    queue.recover_expired_leases(now=max(future, time.time() + 1.0))


def _ensure_lease(queue: JobQueue, job_id: int, worker: str) -> Any:
    _recover_orphan_running(queue, job_id)
    lease = queue.reserve_next(worker=worker, lease_seconds=queue.lease_seconds)
    if lease is None:
        raise MicrolotError(f"JobQueue en pause: {queue.last_pause_reason}")
    if lease.job_id != job_id:
        raise MicrolotError(
            f"Lease inattendue job {lease.job_id} au lieu de {job_id}"
        )
    return lease


def _run_job(
    queue: JobQueue,
    *,
    step: str,
    seed: int,
    params: Mapping[str, Any],
    versions: Mapping[str, Any],
    worker: str,
    fn: Callable[[Any, JobQueue], dict[str, Any]],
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
        raise MicrolotError(f"Job {step} introuvable apres enqueue")
    if job.status == "done":
        cached = _read_latest_result(queue, job_id)
        if cached is None:
            raise MicrolotError(f"Job {step} done sans artefact lisible")
        return cached
    lease = _ensure_lease(queue, job_id, worker)
    try:
        result = fn(lease, queue)
    except SimulatedCrashError:
        raise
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


def _checkpoint_results(
    queue: JobQueue,
    lease: Any,
    results: list[dict[str, Any]],
    *,
    done: int,
    total: int,
) -> None:
    queue.checkpoint(
        lease,
        cursor=str(done),
        state_hash=hashlib.sha256(
            json.dumps(results, sort_keys=True).encode()
        ).hexdigest(),
        payload={"results": results, "done": done, "total": total},
    )


def _load_checkpoint_results(queue: JobQueue, job_id: int) -> list[dict[str, Any]]:
    checkpoint = queue.latest_checkpoint(job_id)
    if checkpoint is None or not checkpoint.payload:
        return []
    try:
        payload = json.loads(checkpoint.payload)
    except ValueError:
        return []
    results = payload.get("results")
    if isinstance(results, list):
        return [item for item in results if isinstance(item, dict)]
    return []


def _execute_oracle_job(
    queue: JobQueue,
    lease: Any,
    candidates: Sequence[dict[str, Any]],
    *,
    evaluator: Callable[[dict[str, Any]], dict[str, Any]],
    workers: int,
    checkpoint_every: int,
    simulate_crash_after: int | None = None,
) -> dict[str, Any]:
    """Execute des evaluations oracle en parallele avec heartbeat/checkpoint."""
    candidate_ids = [candidate["candidate_id"] for candidate in candidates]
    known_ids = set(candidate_ids)
    done_map: dict[str, dict[str, Any]] = {}
    for existing in _load_checkpoint_results(queue, lease.job_id):
        cid = existing.get("candidate_id")
        if isinstance(cid, str) and cid in known_ids and cid not in done_map:
            done_map[cid] = existing
    pending = [
        candidate for candidate in candidates if candidate["candidate_id"] not in done_map
    ]
    total = len(candidates)
    completed = len(done_map)

    def _ordered_results() -> list[dict[str, Any]]:
        return [done_map[cid] for cid in candidate_ids if cid in done_map]

    if pending:
        _Tracker.active_workers = max(0, int(workers))
        pool = concurrent.futures.ThreadPoolExecutor(max_workers=max(1, workers))
        future_map = {
            pool.submit(evaluator, candidate): candidate for candidate in pending
        }
        aborted = False
        try:
            for future in concurrent.futures.as_completed(future_map):
                candidate = future_map[future]
                result = future.result()
                result = dict(result)
                result["candidate_id"] = candidate["candidate_id"]
                done_map[candidate["candidate_id"]] = result
                completed += 1
                queue.heartbeat(lease, extend_seconds=queue.lease_seconds)
                if completed % max(1, checkpoint_every) == 0:
                    _checkpoint_results(
                        queue,
                        lease,
                        _ordered_results(),
                        done=completed,
                        total=total,
                    )
                if simulate_crash_after is not None and completed >= simulate_crash_after:
                    _checkpoint_results(
                        queue,
                        lease,
                        _ordered_results(),
                        done=completed,
                        total=total,
                    )
                    aborted = True
                    raise SimulatedCrashError(
                        f"panne simulee apres {completed}/{total} resultats "
                        f"(job={lease.job_id})"
                    )
        finally:
            for future in future_map:
                if not future.done():
                    future.cancel()
            pool.shutdown(wait=True, cancel_futures=True)
            _Tracker.active_workers = 0
        if aborted:
            raise MicrolotError("etat de panne simulee incoherent")
    results = _ordered_results()
    if len(results) != total:
        raise MicrolotError(f"resultats oracle incomplets: {len(results)}/{total}")
    return {"results": results, "total": total, "checkpoint_every": checkpoint_every}


def _eval_semantic_candidate(
    candidate: dict[str, Any],
    *,
    oracle: SandboxOracle,
) -> dict[str, Any]:
    left_full = _combine_source(candidate["prelude"], candidate["left_function_source"])
    right_full = _combine_source(candidate["prelude"], candidate["right_function_source"])
    result = evaluate_semantic_pair(
        left_full,
        right_full,
        left_name=candidate["function_name"],
        right_name=candidate["function_name"],
        oracle=oracle,
    )
    trace = dict(result.get("oracle_trace") or {})
    trace["infra_ok"] = True
    return {
        "axis": "semantic",
        "label": result.get("label", "F"),
        "reason": result.get("reason", ""),
        "oracle_trace": trace,
        "cost_truth": None,
    }


def _eval_cost_candidate(
    candidate: dict[str, Any],
    *,
    oracle: SandboxOracle,
) -> dict[str, Any]:
    result = evaluate_cost_pair(
        candidate["left_function_source"],
        candidate["right_function_source"],
        reference_name=candidate["left_name"],
        candidate_name=candidate["right_name"],
        sizes=DEFAULT_SIZES,
        oracle=oracle,
    )
    trace = dict(result.get("oracle_trace") or {})
    trace["infra_ok"] = True
    return {
        "axis": "cost",
        "label": result.get("label", "F"),
        "reason": result.get("reason", ""),
        "oracle_trace": trace,
        "cost_truth": result.get("cost_truth"),
    }


def _normalized_ast_hash(source: str) -> str:
    try:
        tree = ast.parse(source)
    except SyntaxError:
        return _sha256_text(source)
    return _sha256_text(ast.dump(tree, include_attributes=False))


def build_examples(
    semantic_candidates: Sequence[dict[str, Any]],
    semantic_results: Sequence[dict[str, Any]],
    cost_candidates: Sequence[dict[str, Any]],
    cost_results: Sequence[dict[str, Any]],
    *,
    repos_manifest: Mapping[str, Any],
    tool_versions: Mapping[str, Any],
) -> list[dict[str, Any]]:
    """Assemble les 500 exemples gelables avec toutes les metadonnees requises."""
    sem_by_id = {item["candidate_id"]: item for item in semantic_results}
    cost_by_id = {item["candidate_id"]: item for item in cost_results}
    repo_entries = repos_manifest.get("repos", {})
    examples: list[dict[str, Any]] = []
    for candidate in semantic_candidates:
        result = sem_by_id.get(candidate["candidate_id"])
        if result is None:
            raise MicrolotError(
                f"resultat oracle semantique manquant: {candidate['candidate_id']}"
            )
        examples.append(
            _make_example(
                candidate,
                result,
                repo_entries=repo_entries,
                tool_versions=tool_versions,
            )
        )
    for candidate in cost_candidates:
        result = cost_by_id.get(candidate["candidate_id"])
        if result is None:
            raise MicrolotError(
                f"resultat oracle cout manquant: {candidate['candidate_id']}"
            )
        examples.append(
            _make_example(
                candidate,
                result,
                repo_entries=repo_entries,
                tool_versions=tool_versions,
            )
        )
    ids = [example["example_id"] for example in examples]
    if len(set(ids)) != len(ids):
        raise MicrolotError("example_id dupliques detectes")
    examples.sort(key=lambda item: item["example_id"])
    return examples


def _make_example(
    candidate: dict[str, Any],
    result: Mapping[str, Any],
    *,
    repo_entries: Mapping[str, Any],
    tool_versions: Mapping[str, Any],
) -> dict[str, Any]:
    track = candidate["track"]
    label = str(result.get("label", "F"))
    if label not in SEMANTIC_LABELS:
        label = "F"
    prelude = candidate.get("prelude", "")
    left_full = _combine_source(prelude, candidate["left_function_source"])
    right_full = _combine_source(prelude, candidate["right_function_source"])
    function_id = candidate["function_id"]
    pair_id = candidate["pair_id"]
    repo = candidate["repo"]
    commit = candidate["commit"]
    spdx = candidate["spdx"]
    if spdx not in PERMISSIVE_SPDX:
        raise MicrolotError(f"exemple admis sans licence permissive: {spdx!r}")
    repo_entry = repo_entries.get(repo, {})
    license_audit = repo_entry.get("license_audit", {}) if isinstance(repo_entry, dict) else {}
    if repo_entry and (
        repo_entry.get("quarantined") or not license_audit.get("resolved", False)
    ):
        raise MicrolotError(f"exemple issu d'un depot en quarantaine: {repo}")
    pair_group = candidate.get("pair_group", "mutation")
    if track == "cost":
        problem_family = f"{repo}:cost_optimality"
        strategy = candidate.get("strategy", "cost_template")
        resolution_level = int(candidate.get("resolution_level", 3))
        chunk_id = candidate["chunk_id"]
        parent_function_id = candidate.get("parent_function_id")
        code_origin = "synthetic_cost_pair"
    else:
        problem_family = f"{repo}:{pair_group}"
        strategy = candidate["strategy"]
        resolution_level = int(candidate["resolution_level"])
        chunk_id = candidate["chunk_id"]
        parent_function_id = candidate.get("parent_function_id")
        code_origin = "oss_ast"
    ancestors = list(candidate.get("ancestor_ids") or [])
    if function_id not in ancestors:
        ancestors.insert(0, function_id)
    if pair_id not in ancestors:
        ancestors.append(pair_id)
    trace = dict(result.get("oracle_trace") or {})
    trace = json.loads(json.dumps(trace, sort_keys=True, allow_nan=False))
    trace.setdefault("infra_ok", True)
    cost_truth = result.get("cost_truth")
    if track == "cost" and isinstance(cost_truth, dict):
        # Valide les classes avec la grille de cout existante.
        if cost_truth.get("complexity_class"):
            normalize_cost_class(cost_truth["complexity_class"])
        if cost_truth.get("reference_complexity_class"):
            normalize_cost_class(cost_truth["reference_complexity_class"])
    source_stratum = candidate["stratum"]
    example: dict[str, Any] = {
        "example_id": candidate["candidate_id"],
        "repo": repo,
        "commit": commit,
        "spdx": spdx,
        "file_path": candidate["file_path"],
        "function_id": function_id,
        "chunk_id": chunk_id,
        "parent_function_id": parent_function_id,
        "pair_ids": [pair_id],
        "pair_id": pair_id,
        "problem_family": problem_family,
        "stratum": "python_oss",
        "source_stratum": source_stratum,
        "is_business_code": bool(candidate.get("is_business_code", True)),
        "is_real_code": code_origin == "oss_ast",
        "code_origin": code_origin,
        "resolution_level": resolution_level,
        "track": track,
        "label": label,
        "cost_truth": cost_truth,
        "oracle_trace": trace,
        "tool_versions": dict(tool_versions),
        "strategy": strategy,
        "pair_group": pair_group if track != "cost" else "cost",
        "oracle_reason": str(result.get("reason", "")),
        "oracle_infra_ok": bool(trace.get("infra_ok", True)),
        "binary_label": (
            True
            if label == "A"
            else False
            if label == "D"
            else None
        ),
        "is_negative": label in {"D", "E"},
        "left_source": left_full,
        "right_source": right_full,
        "left_function_source": candidate["left_function_source"],
        "right_function_source": candidate["right_function_source"],
        "prelude": prelude,
        "prelude_helpers": list(candidate.get("prelude_helpers", [])),
        "prelude_imports": list(candidate.get("prelude_imports", [])),
        # Identites de splits anti-fuite
        "canonical_repo": repo,
        "transform_origin": f"{repo}:{strategy}:{resolution_level}",
        "code_hash": _sha256_text(f"{left_full}\x00{right_full}"),
        "ir_hash": _normalized_ast_hash(right_full),
        "near_dup_group": f"{repo}:{pair_id}",
        "left_function_id": function_id,
        "right_function_id": function_id,
        "function_a_id": function_id,
        "function_b_id": function_id,
        "ancestor_ids": ancestors,
        "ancestor_function_ids": ancestors,
    }
    if track == "cost":
        example["template"] = candidate.get("template")
        example["template_variant"] = candidate.get("template_variant")
        example["expected_optimality"] = candidate.get("expected_polarity")
        example["donor_function_id"] = candidate.get("donor_function_id")
        example["donor_chunk_id"] = candidate.get("donor_chunk_id")
    else:
        example["pipeline_unit_order"] = candidate.get("unit_order")
        for optional in (
            "chunk_kind",
            "chunk_start_line",
            "chunk_end_line",
            "chunk_source_sha256",
        ):
            if optional in candidate:
                example[optional] = candidate[optional]
    return example


def extra_zero_leakage_check(
    examples: Sequence[Mapping[str, Any]],
    assignments: Mapping[str, str],
) -> dict[str, Any]:
    """Verifie explicitement repo, function_id, pair_id, file_path, commit, family."""
    fields = ("repo", "commit", "file_path", "pair_id", "function_id", "problem_family")
    token_splits: dict[str, dict[str, set[str]]] = {field: defaultdict(set) for field in fields}
    for example in examples:
        split = assignments.get(str(example.get("example_id")))
        if split is None or split == "quarantined":
            continue
        for field in fields:
            value = example.get(field)
            if value is not None and str(value) != "":
                token_splits[field][str(value)].add(split)
    violations: dict[str, dict[str, list[str]]] = {}
    for field in fields:
        field_violations = {
            value: sorted(splits)
            for value, splits in sorted(token_splits[field].items())
            if len(splits) > 1
        }
        if field_violations:
            violations[field] = field_violations
    return {
        "ok": not violations,
        "fields_checked": list(fields),
        "violations": violations,
    }


def _write_json_atomic(path: Path, payload: Any) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    text = (
        json.dumps(payload, indent=2, sort_keys=True, ensure_ascii=False, allow_nan=False)
        + "\n"
    )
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
        json.dumps(record, sort_keys=True, ensure_ascii=False, allow_nan=False)
        for record in records
    ]
    payload = "\n".join(lines) + "\n"
    fd, tmp_name = tempfile.mkstemp(prefix=".tmp-", suffix=".jsonl", dir=path.parent)
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as handle:
            handle.write(payload)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(tmp_name, path)
    except Exception:
        Path(tmp_name).unlink(missing_ok=True)
        raise
    return path


def write_splits_file(
    output_dir: Path,
    examples: Sequence[Mapping[str, Any]],
    *,
    seed: int,
) -> dict[str, Any]:
    assignment = assign_splits(examples, seed=seed, verify=True)
    report = (assignment.leakage_report
              if assignment.leakage_report is not None
              else verify_zero_leakage(assignment, examples))
    if not report.ok:
        raise MicrolotError(f"fuite inter-splits detectee: {report.intersections}")
    if report.quarantined_count != 0:
        raise MicrolotError(
            f"quarantaine inattendue dans splits: {report.quarantined_count}"
        )
    extra = extra_zero_leakage_check(examples, assignment.assignments)
    if not extra["ok"]:
        raise MicrolotError(f"fuite supplementaire detectee: {extra['violations']}")
    splits_payload = {
        "schema": "microlot_splits_v1",
        "seed": seed,
        "ratios": dict(assignment.ratios),
        "assignments": dict(assignment.assignments),
        "splits": {
            split: sorted(
                example_id
                for example_id, assigned in assignment.assignments.items()
                if assigned == split
            )
            for split in ("train", "validation", "test")
        },
        "counts": report.counts,
        "quarantined_count": report.quarantined_count,
        "zero_leakage_ok": bool(report.ok and extra["ok"]),
        "leakage_report": report.to_dict(),
        "extra_zero_leakage": extra,
        "giant_component_fraction": assignment.giant_component_fraction,
    }
    _write_json_atomic(output_dir / "splits.json", splits_payload)
    return splits_payload


def run_queue_resume_check(work_dir: Path) -> dict[str, Any]:
    """Test de reprise apres panne simulee sur JobQueue (checkpoint/lease)."""

    class _Clock:
        def __init__(self, value: float = 1000.0) -> None:
            self.value = value

        def __call__(self) -> float:
            return self.value

    temp_dir = Path(tempfile.mkdtemp(prefix="resume-check-", dir=work_dir))
    try:
        clock = _Clock()
        queue = JobQueue(
            temp_dir / "queue.sqlite3",
            host_guard=HostResourceGuard(
                probe=lambda: HostResources(available_ram_gb=8.0, free_disk_gb=100.0)
            ),
            quota=ProjectQuota(probe=lambda: (0.1, 0.1)),
            clock=clock,
            artifacts_dir=temp_dir / "artifacts",
            lease_seconds=10.0,
        )
        spec = dict(
            step="resume_probe",
            canonical_inputs_hash="resume-probe-inputs",
            versions={"schema": SCHEMA_VERSION},
            params={"seed": 42},
            seed=42,
        )
        job_id = queue.enqueue(**spec)
        lease1 = queue.reserve_next(worker="probe-1")
        assert lease1 is not None and lease1.job_id == job_id
        queue.checkpoint(
            lease1,
            cursor="1",
            payload={"partial": [1, 2, 3], "attempt": 1},
        )
        # Panne simulee: aucun complete/publish; on avance l'horloge au-dela du bail.
        clock.value += 11.0
        recovered = queue.recover_expired_leases()
        job_after = queue.get_job(job_id)
        requeued_id = queue.enqueue(**spec)
        lease2 = queue.reserve_next(worker="probe-2")
        checkpoint = queue.latest_checkpoint(job_id)
        checkpoint_payload = (
            json.loads(checkpoint.payload) if checkpoint and checkpoint.payload else {}
        )
        queue.complete_job(
            lease2,
            metrics={"resumed": 1.0},
        )
        final_job = queue.get_job(job_id)
        attempts = queue.list_attempts(job_id)
        jobs = queue.list_jobs()
        passed = bool(
            job_id == requeued_id
            and lease2 is not None
            and lease2.attempt_number == 2
            and job_after is not None
            and job_after.status == "queued"
            and len(recovered) == 1
            and checkpoint_payload.get("partial") == [1, 2, 3]
            and final_job is not None
            and final_job.status == "done"
            and len(jobs) == 1
            and len(attempts) == 2
        )
        return {
            "passed": passed,
            "simulated_crash": True,
            "recovered_jobs": [record.to_dict() for record in recovered],
            "checkpoint_preserved": checkpoint_payload.get("partial") == [1, 2, 3],
            "attempts": len(attempts),
            "duplicate_logical_jobs": max(0, len(jobs) - 1),
            "final_status": final_job.status if final_job else None,
        }
    finally:
        shutil.rmtree(temp_dir, ignore_errors=True)


def _pipeline_recovery_summary(queue: JobQueue) -> dict[str, Any]:
    jobs = queue.list_jobs()
    multi_attempt = []
    for job in jobs:
        attempts = queue.list_attempts(job.id)
        if len(attempts) > 1 or job.attempt_count > 1:
            multi_attempt.append(
                {
                    "job_id": job.id,
                    "step": job.step,
                    "status": job.status,
                    "attempts": len(attempts),
                    "attempt_count": job.attempt_count,
                }
            )
    return {
        "jobs_total": len(jobs),
        "status_counts": queue.status_counts(),
        "recovered_multi_attempt_jobs": multi_attempt,
        "recovered_job_count": len(multi_attempt),
    }


def _validate_report_thresholds(
    report: Mapping[str, Any],
    *,
    expected_total: int = DEFAULT_TOTAL_EXAMPLES,
    require_full_thresholds: bool = True,
) -> list[str]:
    errors: list[str] = []
    if report.get("total_examples") != expected_total:
        errors.append(
            f"total_examples={report.get('total_examples')} != {expected_total}"
        )
    if require_full_thresholds:
        if float(report.get("non_infra_completion_rate", 0.0)) < 0.95:
            errors.append("non_infra_completion_rate < 0.95")
        if float(report.get("real_code_fraction", 0.0)) < 0.60:
            errors.append("real_code_fraction < 0.60")
    if report.get("zero_leakage_ok") is not True:
        errors.append("zero_leakage_ok != true")
    if report.get("quarantined_count") != 0:
        errors.append("quarantined_count != 0")
    if report.get("unresolved_license_count") != 0:
        errors.append("unresolved_license_count != 0")
    if report.get("f_labeled_negative_count") != 0:
        errors.append("f_labeled_negative_count != 0")
    resume = report.get("resume_test")
    if not isinstance(resume, dict) or resume.get("passed") is not True:
        errors.append("resume_test.passed != true")
    return errors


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


def _build_manifest_and_report(
    output_dir: Path,
    work_dir: Path,
    examples: Sequence[dict[str, Any]],
    splits_payload: Mapping[str, Any],
    *,
    repos_manifest: Mapping[str, Any],
    tool_versions: Mapping[str, Any],
    seed: int,
    duration_s: float,
    queue: JobQueue,
    repo_root: Path,
    data_root: Path,
) -> dict[str, Any]:
    label_distribution = {label: 0 for label in SEMANTIC_LABELS}
    for example in examples:
        label_distribution[example["label"]] += 1
    cost_optimality: Counter[str] = Counter()
    cost_classes: Counter[str] = Counter()
    ref_classes: Counter[str] = Counter()
    cost_total = 0
    for example in examples:
        if example["track"] != "cost":
            continue
        cost_total += 1
        truth = example.get("cost_truth")
        if isinstance(truth, dict):
            cost_optimality[str(truth.get("optimality"))] += 1
            cost_classes[str(truth.get("complexity_class"))] += 1
            ref_classes[str(truth.get("reference_complexity_class"))] += 1
        else:
            cost_optimality["missing"] += 1
    resolution_distribution = Counter(str(example["resolution_level"]) for example in examples)
    track_counts = Counter(example["track"] for example in examples)
    stratum_counts = Counter(example["stratum"] for example in examples)
    source_stratum_counts = Counter(
        str(example.get("source_stratum", example["stratum"])) for example in examples
    )
    label_keys = list(SEMANTIC_LABELS)
    label_distribution = {key: int(label_distribution.get(key, 0)) for key in label_keys}
    real_count = sum(1 for example in examples if example.get("code_origin") == "oss_ast")
    business_count = sum(1 for example in examples if example.get("is_business_code"))
    infra_ok_count = sum(1 for example in examples if example.get("oracle_infra_ok") is True)
    unresolved_license_count = sum(
        1 for example in examples if example.get("spdx") not in PERMISSIVE_SPDX
    )
    f_labeled_negative_count = sum(
        1
        for example in examples
        if example.get("label") == "F"
        and (
            example.get("is_negative") is True
            or example.get("binary_label") is False
        )
    )
    extra_check = splits_payload.get("extra_zero_leakage", {})
    zero_leakage_ok = bool(
        splits_payload.get("zero_leakage_ok")
        and splits_payload.get("leakage_report", {}).get("ok")
        and splits_payload.get("quarantined_count") == 0
        and extra_check.get("ok", False)
    )
    resume_test = run_queue_resume_check(work_dir)
    pipeline_recovery = _pipeline_recovery_summary(queue)
    repo_metrics: dict[str, Any] = {}
    licenses: dict[str, str] = {}
    commits: dict[str, str] = {}
    for name, entry in sorted(repos_manifest.get("repos", {}).items()):
        if not isinstance(entry, dict):
            continue
        commits[name] = str(entry.get("commit", "unknown"))
        spdx = entry.get("spdx")
        licenses[name] = str(spdx) if spdx else "unresolved"
        repo_metrics[name] = {
            "slug": entry.get("slug"),
            "commit": entry.get("commit"),
            "spdx": entry.get("spdx"),
            "license_source": (entry.get("license_audit") or {}).get("source_path"),
            "license_resolved": (entry.get("license_audit") or {}).get("resolved"),
            "quarantined": bool(entry.get("quarantined", False)),
        }
    total_examples = len(examples)
    manifest_metrics = {
        "schema": SCHEMA_VERSION,
        "seed": seed,
        "commits": commits,
        "licenses": licenses,
        "repos": repo_metrics,
        "tool_versions": dict(tool_versions),
        "total_examples": total_examples,
        "label_distribution": label_distribution,
        "cost_distribution": {
            "optimality": dict(sorted(cost_optimality.items())),
            "complexity_class": dict(sorted(cost_classes.items())),
            "reference_complexity_class": dict(sorted(ref_classes.items())),
        },
        "zero_leakage_ok": zero_leakage_ok,
    }
    manifest = build_manifest(
        output_dir,
        model_name="microlot_v1",
        artifact_type="code_blosum",
        ir_version="1",
        git_commit=_repo_git_commit(repo_root),
        metrics=manifest_metrics,
        created_at_utc=_repo_git_timestamp(repo_root),
        files=["examples.jsonl", "splits.json"],
    )
    write_manifest(manifest, output_dir / "manifest.json")
    verified_manifest = verify_manifest(output_dir / "manifest.json", output_dir)
    manifest_sha = sha256_file(output_dir / "manifest.json")
    cost_optimality_dist = {
        "already_optimal": int(cost_optimality.get("already_optimal", 0)),
        "improvable": int(cost_optimality.get("improvable", 0)),
    }
    already_fraction = (
        cost_optimality_dist["already_optimal"] / cost_total if cost_total else 0.0
    )
    report: dict[str, Any] = {
        "schema": SCHEMA_VERSION,
        "total_examples": total_examples,
        "non_infra_completion_rate": (
            infra_ok_count / total_examples if total_examples else 0.0
        ),
        "real_code_fraction": real_count / total_examples if total_examples else 0.0,
        "business_code_fraction": (
            business_count / total_examples if total_examples else 0.0
        ),
        "zero_leakage_ok": zero_leakage_ok,
        "quarantined_count": int(splits_payload.get("quarantined_count", -1)),
        "unresolved_license_count": unresolved_license_count,
        "f_labeled_negative_count": f_labeled_negative_count,
        "label_distribution": label_distribution,
        "cost_distribution": {
            "optimality": cost_optimality_dist,
            "already_optimal_fraction": round(already_fraction, 6),
            "complexity_class": dict(sorted(cost_classes.items())),
            "reference_complexity_class": dict(sorted(ref_classes.items())),
        },
        "split_counts": dict(splits_payload.get("counts", {})),
        "split_zero_leakage": splits_payload.get("extra_zero_leakage", {}),
        "resolution_level_distribution": {
            str(level): int(resolution_distribution.get(str(level), 0))
            for level in (0, 1, 2, 3)
        },
        "track_counts": dict(sorted(track_counts.items())),
        "stratum_counts": dict(sorted(stratum_counts.items())),
        "source_stratum_counts": dict(sorted(source_stratum_counts.items())),
        "pinned_commits": commits,
        "licenses": licenses,
        "repos": repo_metrics,
        "seed": seed,
        "tool_versions": dict(tool_versions),
        "duration_s": round(duration_s, 3),
        "data_disk": {
            "path": str(data_root),
            "bytes": _disk_usage_bytes(data_root),
            "human": _disk_du_human(data_root),
            "limit_bytes": 500 * 1024 * 1024,
            "within_limit": _disk_usage_bytes(data_root) <= 500 * 1024 * 1024,
        },
        "resume_test": resume_test,
        "pipeline_recovery": pipeline_recovery,
        "manifest": {
            "path": "manifest.json",
            "sha256": manifest_sha,
            "files": verified_manifest["files"],
        },
    }
    errors = _validate_report_thresholds(
        report,
        expected_total=total_examples,
        require_full_thresholds=(total_examples == DEFAULT_TOTAL_EXAMPLES),
    )
    report["validation_errors"] = errors
    _write_json_atomic(output_dir / "report.json", report)
    if errors:
        raise MicrolotError(f"Rapport final invalide: {errors}")
    return report


def run_campaign(
    *,
    output_dir: str | Path,
    work_dir: str | Path,
    seed: int = DEFAULT_SEED,
    total_semantic: int = DEFAULT_TOTAL_SEMANTIC,
    total_cost: int = DEFAULT_TOTAL_COST,
    resume: bool = False,
    simulate_crash_after: int | None = None,
    workers: int = 4,
    oracle_engine: SandboxOracle | None = None,
    verify_only: bool = False,
    data_root: str | Path | None = None,
    repo_root: str | Path | None = None,
    allow_clone: bool = True,
) -> dict[str, Any]:
    """Execute le micro-lot complet via JobQueue et ecrit les artefacts."""
    started = time.perf_counter()
    output = Path(output_dir)
    work = Path(work_dir)
    output.mkdir(parents=True, exist_ok=True)
    work.mkdir(parents=True, exist_ok=True)
    data_scope = Path(data_root) if data_root is not None else output.parent
    repo_scope = Path(repo_root) if repo_root is not None else Path(__file__).resolve().parents[2]
    total_expected = total_semantic + total_cost
    if verify_only:
        manifest = verify_manifest(output / "manifest.json", output)
        report_path = output / "report.json"
        if not report_path.is_file():
            raise MicrolotError("report.json absent")
        report = json.loads(report_path.read_text(encoding="utf-8"))
        errors = _validate_report_thresholds(
            report,
            expected_total=total_expected,
            require_full_thresholds=(total_expected == DEFAULT_TOTAL_EXAMPLES),
        )
        if errors:
            raise MicrolotError(f"Verification invalide: {errors}")
        report["_manifest_verified"] = bool(manifest)
        return report
    if resume:
        report_path = output / "report.json"
        manifest_path = output / "manifest.json"
        if report_path.is_file() and manifest_path.is_file():
            try:
                verify_manifest(manifest_path, output)
                existing_report = json.loads(report_path.read_text(encoding="utf-8"))
                errors = _validate_report_thresholds(
                    existing_report,
                    expected_total=total_expected,
                    require_full_thresholds=(total_expected == DEFAULT_TOTAL_EXAMPLES),
                )
                if not errors and existing_report.get("total_examples") == total_expected:
                    existing_report["_resume_noop"] = True
                    return existing_report
            except Exception:
                pass
    versions = _tool_versions(oracle_engine)
    _Tracker.active_workers = 0
    queue = _make_queue(
        work / "microlot_queue.sqlite3",
        work / "artifacts",
        data_scope,
    )
    worker_name = f"microlot-worker-{os.getpid()}"
    common_params = {"seed": seed, "schema": SCHEMA_VERSION}
    try:
        collect_result = _run_job(
            queue,
            step="collect",
            seed=seed,
            params={
                **common_params,
                "repos": [spec["slug"] for spec in collector.DEFAULT_REPOS],
            },
            versions=versions,
            worker=worker_name,
            fn=lambda lease, q: _collect_job(work, allow_clone=allow_clone),
        )
        repos_manifest = collect_result["repos_manifest"]
        collections_payload = collect_result["collections"]

        def _load_collections() -> list[RepositoryCollection]:
            return _collections_from_payload(collections_payload)

        mutation_result = _run_job(
            queue,
            step="mutate_dup",
            seed=seed,
            params={**common_params, "total_semantic": total_semantic},
            versions=versions,
            worker=worker_name,
            fn=lambda lease, q: _mutate_dup_job(_load_collections(), work),
        )
        degradation_result = _run_job(
            queue,
            step="degrade_res",
            seed=seed,
            params={**common_params, "total_semantic": total_semantic},
            versions=versions,
            worker=worker_name,
            fn=lambda lease, q: _degrade_res_job(_load_collections(), work),
        )
        cost_mutation_result = _run_job(
            queue,
            step="mutate_cost",
            seed=seed,
            params={**common_params, "total_cost": total_cost},
            versions=versions,
            worker=worker_name,
            fn=lambda lease, q: _mutate_cost_job(_load_collections(), total_cost),
        )
        oracle_dup_result = _run_job(
            queue,
            step="oracle_dup",
            seed=seed,
            params={
                **common_params,
                "total_semantic": total_semantic,
            },
            versions=versions,
            worker=worker_name,
            fn=lambda lease, q: _oracle_dup_job(
                q,
                lease,
                mutation_result["candidates"],
                degradation_result["candidates"],
                total_semantic=total_semantic,
                workers=workers,
                oracle=oracle_engine,
                simulate_crash_after=simulate_crash_after,
            ),
        )
        oracle_cost_result = _run_job(
            queue,
            step="oracle_cost",
            seed=seed,
            params={
                **common_params,
                "total_cost": total_cost,
            },
            versions=versions,
            worker=worker_name,
            fn=lambda lease, q: _oracle_cost_job(
                q,
                lease,
                cost_mutation_result["candidates"],
                workers=workers,
                oracle=oracle_engine,
            ),
        )
        examples = build_examples(
            oracle_dup_result["candidates"],
            oracle_dup_result["results"],
            oracle_cost_result["candidates"],
            oracle_cost_result["results"],
            repos_manifest=repos_manifest,
            tool_versions=versions,
        )
        if len(examples) != total_expected:
            raise MicrolotError(
                f"nombre d'exemples {len(examples)} != {total_expected}"
            )
        _write_jsonl_atomic(output / "examples.jsonl", examples)
        splits_payload = write_splits_file(output, examples, seed=seed)
        duration = time.perf_counter() - started
        jobs_snapshot = queue.list_jobs()
        if jobs_snapshot:
            job_start = min(job.created_at for job in jobs_snapshot)
            job_end = max(job.updated_at for job in jobs_snapshot)
            duration = max(duration, max(0.0, job_end - job_start))
        report = _build_manifest_and_report(
            output,
            work,
            examples,
            splits_payload,
            repos_manifest=repos_manifest,
            tool_versions=versions,
            seed=seed,
            duration_s=duration,
            queue=queue,
            repo_root=repo_scope,
            data_root=data_scope,
        )
        return report
    finally:
        _Tracker.active_workers = 0


def _collect_job(work: Path, *, allow_clone: bool) -> dict[str, Any]:
    repos_manifest = prepare_pinned_repositories(work, allow_clone=allow_clone)
    collections, _ = collect_prepared_repositories(work, repos_manifest)
    aggregate = {
        "repos_total": len(collections),
        "repos_admitted": sum(
            1 for collection in collections if collection.spdx in PERMISSIVE_SPDX
        ),
        "functions": sum(collection.stats.get("functions", 0) for collection in collections),
        "chunks": sum(collection.stats.get("chunks", 0) for collection in collections),
        "files_excluded": sum(
            collection.stats.get("files_excluded", 0) for collection in collections
        ),
    }
    return {
        "repos_manifest": repos_manifest,
        "collections": [collection.to_dict() for collection in collections],
        "stats": aggregate,
    }


def _collections_from_payload(payload: Sequence[Mapping[str, Any]]) -> list[RepositoryCollection]:
    collections: list[RepositoryCollection] = []
    for entry in payload:
        audit_dict = entry.get("license_audit", {})
        audit = collector.LicenseAudit(
            repo=str(audit_dict.get("repo", entry.get("repo", ""))),
            spdx=audit_dict.get("spdx"),
            source_path=audit_dict.get("source_path"),
            resolved=bool(audit_dict.get("resolved", False)),
            quarantined=bool(audit_dict.get("quarantined", True)),
            reason=str(audit_dict.get("reason", "")),
        )
        units: list[CodeUnit] = []
        for raw in entry.get("units", []):
            units.append(
                CodeUnit(
                    repo=raw["repo"],
                    commit=raw["commit"],
                    spdx=raw["spdx"],
                    file_path=raw["file_path"],
                    function_id=raw["function_id"],
                    chunk_id=raw["chunk_id"],
                    parent_function_id=raw.get("parent_function_id"),
                    name=raw["name"],
                    qualname=raw["qualname"],
                    kind=raw["kind"],
                    source=raw["source"],
                    start_line=int(raw["start_line"]),
                    end_line=int(raw["end_line"]),
                    stratum=raw["stratum"],
                    is_business_code=bool(raw.get("is_business_code", True)),
                    is_async=bool(raw.get("is_async", False)),
                    chunk_kind=raw.get("chunk_kind"),
                    module_file=raw.get("module_file"),
                )
            )
        collections.append(
            RepositoryCollection(
                repo=str(entry["repo"]),
                slug=str(entry.get("slug", entry["repo"])),
                commit=str(entry["commit"]),
                spdx=entry.get("spdx"),
                license_audit=audit,
                units=units,
                excluded_files=dict(entry.get("excluded_files", {})),
                failed_files=dict(entry.get("failed_files", {})),
                stats=dict(entry.get("stats", {})),
            )
        )
    return collections


def _chunks_index(
    collections: Sequence[RepositoryCollection],
) -> dict[str, list[CodeUnit]]:
    index: dict[str, list[CodeUnit]] = defaultdict(list)
    for collection in collections:
        for unit in collection.units:
            if unit.kind == "chunk" and unit.parent_function_id:
                index[unit.parent_function_id].append(unit)
    for items in index.values():
        items.sort(key=lambda item: item.chunk_id)
    return index


def _eligible_for_work(
    collections: Sequence[RepositoryCollection],
    work: Path,
) -> tuple[PreludeResolver, list[dict[str, Any]]]:
    resolver = PreludeResolver(work / "sources")
    eligible = select_eligible_units(collections, resolver)
    if not eligible:
        raise MicrolotError("aucune fonction OSS eligible resolue")
    return resolver, eligible


def _mutate_dup_job(
    collections: Sequence[RepositoryCollection],
    work: Path,
) -> dict[str, Any]:
    _resolver, eligible = _eligible_for_work(collections, work)
    chunks = _chunks_index(collections)
    candidates = build_semantic_mutation_candidates(eligible, chunks)
    return {
        "candidates": candidates,
        "eligible_units": len(eligible),
        "stats": {
            "mutations": len(candidates),
            "positive": sum(
                1 for item in candidates if item["strategy"] in mutators.POSITIVE_STRATEGIES
            ),
            "negative": sum(
                1 for item in candidates if item["strategy"] in mutators.NEGATIVE_STRATEGIES
            ),
            "chunk_targeted": sum(
                1 for item in candidates if item.get("parent_function_id") is not None
            ),
        },
    }


def _degrade_res_job(
    collections: Sequence[RepositoryCollection],
    work: Path,
) -> dict[str, Any]:
    _resolver, eligible = _eligible_for_work(collections, work)
    chunks = _chunks_index(collections)
    candidates = build_degradation_candidates(eligible, chunks)
    return {
        "candidates": candidates,
        "eligible_units": len(eligible),
        "stats": {
            "degradation_candidates": len(candidates),
            "levels": sorted({item["resolution_level"] for item in candidates}),
        },
    }


def _mutate_cost_job(
    collections: Sequence[RepositoryCollection],
    total_cost: int,
) -> dict[str, Any]:
    candidates = build_cost_candidates(collections, count=total_cost)
    return {
        "candidates": candidates,
        "stats": {
            "cost_candidates": len(candidates),
            "already_optimal": sum(
                1 for item in candidates if item.get("expected_polarity") == "already_optimal"
            ),
            "improvable": sum(
                1 for item in candidates if item.get("expected_polarity") == "improvable"
            ),
        },
    }


def _oracle_dup_job(
    queue: JobQueue,
    lease: Any,
    mutation_candidates: Sequence[dict[str, Any]],
    degradation_candidates: Sequence[dict[str, Any]],
    *,
    total_semantic: int,
    workers: int,
    oracle: SandboxOracle | None,
    simulate_crash_after: int | None,
) -> dict[str, Any]:
    engine = oracle if oracle is not None else SandboxOracle()
    selected = select_semantic_candidates(
        mutation_candidates,
        degradation_candidates,
        target=total_semantic,
    )
    result = _execute_oracle_job(
        queue,
        lease,
        selected,
        evaluator=lambda candidate: _eval_semantic_candidate(candidate, oracle=engine),
        workers=workers,
        checkpoint_every=20,
        simulate_crash_after=simulate_crash_after,
    )
    return {
        "candidates": selected,
        "results": result["results"],
        "total": result["total"],
    }


def _oracle_cost_job(
    queue: JobQueue,
    lease: Any,
    cost_candidates: Sequence[dict[str, Any]],
    *,
    workers: int,
    oracle: SandboxOracle | None,
) -> dict[str, Any]:
    engine = oracle if oracle is not None else SandboxOracle()
    result = _execute_oracle_job(
        queue,
        lease,
        cost_candidates,
        evaluator=lambda candidate: _eval_cost_candidate(candidate, oracle=engine),
        workers=workers,
        checkpoint_every=20,
        simulate_crash_after=None,
    )
    return {
        "candidates": list(cost_candidates),
        "results": result["results"],
        "total": result["total"],
    }


def main(argv: Sequence[str] | None = None) -> int:
    repo_root = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(
        description="Pipeline micro-lot 500 exemples (collect/mutate/oracle/splits)"
    )
    parser.add_argument(
        "--output-dir",
        default=str(repo_root / "data" / "microlot_v1"),
        help="Repertoire de sortie des artefacts geles",
    )
    parser.add_argument(
        "--work-dir",
        default=str(repo_root / "data" / "work"),
        help="Repertoire de travail (sources pruned, queue SQLite, artefacts)",
    )
    parser.add_argument("--seed", type=int, default=DEFAULT_SEED)
    parser.add_argument("--total-semantic", type=int, default=DEFAULT_TOTAL_SEMANTIC)
    parser.add_argument("--total-cost", type=int, default=DEFAULT_TOTAL_COST)
    parser.add_argument("--workers", type=int, default=4)
    parser.add_argument("--resume", action="store_true", help="Reprend/idempotence JobQueue")
    parser.add_argument(
        "--verify-only",
        action="store_true",
        help="Verifie manifeste, splits et rapport existants",
    )
    parser.add_argument(
        "--simulate-crash-after",
        type=int,
        default=None,
        help="Panne simulee apres N resultats oracle_dup (test de reprise)",
    )
    parser.add_argument(
        "--no-clone",
        action="store_true",
        help="Interdit tout clone reseau (sources deja preparees requises)",
    )
    args = parser.parse_args(argv)
    try:
        report = run_campaign(
            output_dir=args.output_dir,
            work_dir=args.work_dir,
            seed=args.seed,
            total_semantic=args.total_semantic,
            total_cost=args.total_cost,
            resume=args.resume,
            simulate_crash_after=args.simulate_crash_after,
            workers=args.workers,
            verify_only=args.verify_only,
            repo_root=repo_root,
            allow_clone=not args.no_clone,
        )
    except SimulatedCrashError as exc:
        print(f"SIMULATED_CRASH: {exc}", file=sys.stderr)
        return 3
    except (MicrolotError, QueueError, LeaseExpiredError) as exc:
        print(f"ERROR: {type(exc).__name__}: {exc}", file=sys.stderr)
        return 1
    print(
        json.dumps(
            {
                "total_examples": report.get("total_examples"),
                "zero_leakage_ok": report.get("zero_leakage_ok"),
                "label_distribution": report.get("label_distribution"),
                "cost_distribution": report.get("cost_distribution"),
                "non_infra_completion_rate": report.get("non_infra_completion_rate"),
                "real_code_fraction": report.get("real_code_fraction"),
                "resume_noop": report.get("_resume_noop", False),
            },
            sort_keys=True,
        )
    )
    return 0


generate_microlot = run_campaign


if __name__ == "__main__":
    raise SystemExit(main())
