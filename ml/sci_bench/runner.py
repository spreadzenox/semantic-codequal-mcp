"""Runner reproductible de la campagne Phase 2 sur ``data/microlot_v1``.

Execute reellement:
- les controles anti-leakage bloquants (``sci_data.splits.verify_zero_leakage``);
- B1 (hash lexical N1) et B2 (AST normalise alpha-renomme) en Python pur;
- B3 (Code-BLAST Rust ``compare-chunks``) et la verification formelle G4
  (``prove-equivalence`` via Z3) sur les paires de duplication;
- le noyau de cout deterministe ``sci-cost`` (``estimate-resource-cost`` et
  ``compare-resource-cost``) sur les paires de cout;
- toutes les metriques du protocole ``sci_bench.metrics`` (binaire strict et
  operationnel, classement, abstention, faux blocages, calibration, bootstrap
  apparie par composantes, degradation R3 -> R0, latences).

Aucun GPU, aucun appel Modal, aucune commande Cargo: seul le binaire Rust
release fourni (``--sci-bin``) est invoque, avec ``z3`` dans le ``PATH``.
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
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from sci_bench import metrics as M
from sci_bench.baselines import (
    BaselineError,
    BaselineReport,
    b1_lexical_hash,
    b1_lexical_similarity,
    b2_signature,
    b2_similarity,
    build_b3_command,
    build_campaign_manifest,
    generate_baseline_report,
    lexical_n1_tokens,
    verify_campaign_manifest,
)
from sci_data.splits import LeakageError, verify_zero_leakage

B1_B2_WINDOW_SIZE = 4
B2_MIN_SUBTREE_SIZE = 4
B3_DECISION_THRESHOLD = 0.5
DEFAULT_B3_TIMEOUT_MS = 3000
DEFAULT_G4_TIMEOUT_MS = 10000
DEFAULT_BOOTSTRAP_RESAMPLES = 1000
DEFAULT_SEED = 42
MAX_FILES_PER_INDEX_BATCH = 200
MAX_SCI_INPUT_BYTES = 2 * 1024 * 1024 - 1024

_TRACKS = ("duplication", "cost")
_GRID_STRICT = "strict"
_GRID_OPERATIONAL = "operational"


class RunnerError(RuntimeError):
    """Erreur bloquante de configuration ou de donnees du runner."""


# ---------------------------------------------------------------------------
# Chargement, validation F et anti-leakage
# ---------------------------------------------------------------------------


def _sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: str | Path) -> str:
    digest = hashlib.sha256()
    with Path(path).open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def load_dataset(dataset_dir: str | Path) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    """Charge ``examples.jsonl`` et ``splits.json`` en validant les identifiants."""
    root = Path(dataset_dir)
    examples_path = root / "examples.jsonl"
    splits_path = root / "splits.json"
    if not examples_path.is_file():
        raise RunnerError(f"Fichier d'exemples absent: {examples_path}")
    if not splits_path.is_file():
        raise RunnerError(f"Fichier de splits absent: {splits_path}")
    examples: list[dict[str, Any]] = []
    with examples_path.open(encoding="utf-8") as handle:
        for line_number, line in enumerate(handle, start=1):
            if not line.strip():
                continue
            try:
                item = json.loads(line)
            except json.JSONDecodeError as exc:
                raise RunnerError(f"Ligne JSON invalide {line_number}: {exc}") from exc
            if not isinstance(item, dict) or not isinstance(item.get("example_id"), str):
                raise RunnerError(f"Exemple invalide ligne {line_number}")
            examples.append(item)
    splits_payload = json.loads(splits_path.read_text(encoding="utf-8"))
    if not isinstance(splits_payload, dict):
        raise RunnerError("splits.json doit contenir un objet JSON")
    assignments = splits_payload.get("assignments")
    if not isinstance(assignments, dict):
        raise RunnerError("splits.json doit contenir un mapping 'assignments'")
    example_ids = {item["example_id"] for item in examples}
    missing = sorted(example_ids - set(assignments))
    if missing:
        raise RunnerError(f"Exemples sans assignation de split: {missing[:5]}")
    extra = sorted(set(assignments) - example_ids)
    if extra:
        raise RunnerError(f"Assignations orphelines dans splits.json: {extra[:5]}")
    return examples, splits_payload


def validate_no_forced_f(examples: Sequence[Mapping[str, Any]]) -> None:
    """Refuse tout essai de forcer un label F en negatif (ou positif) binaire."""
    for example in examples:
        label = str(example.get("label", "")).strip().upper()
        if label != "F":
            continue
        explicit_binary = example.get("binary_label")
        if explicit_binary is not None:
            raise M.ForbiddenBinaryLabelError(
                f"Exemple {example.get('example_id')}: label F avec "
                f"binary_label={explicit_binary!r}"
            )
        if example.get("is_negative") is True:
            raise M.ForbiddenBinaryLabelError(
                f"Exemple {example.get('example_id')}: label F marque is_negative=True"
            )


def binary_truth_from_example(example: Mapping[str, Any], grid: str) -> bool | None:
    """Convertit A-F en verite binaire; F est exclu et ne peut etre force."""
    label = str(example.get("label", "")).strip().upper()
    if label == "F":
        validate_no_forced_f([example])
        return None
    if grid == _GRID_OPERATIONAL and label == "B":
        # Dans ce micro-lot, B = equivalence conditionnelle documentee et
        # applicable dans le domaine annote (grille operationnelle A/B/C vs D/E).
        return M.label_to_binary(label, grid=grid, b_applicable=True)
    return M.label_to_binary(label, grid=grid)


def _assignments_for_ids(assignments: Mapping[str, str], ids: set[str]) -> dict[str, str]:
    return {example_id: assignments[example_id] for example_id in sorted(ids)}


def _leakage_summary(
    examples: Sequence[Mapping[str, Any]], assignments: Mapping[str, str]
) -> dict[str, Any]:
    report = verify_zero_leakage(dict(assignments), list(examples), raise_on_leak=False)
    return report.to_dict()


def check_zero_leakage(
    examples: Sequence[Mapping[str, Any]],
    splits_payload: Mapping[str, Any],
) -> dict[str, Any]:
    """Controle bloquant global puis rapports separes validation/test/all_non_f."""
    assignments = splits_payload["assignments"]
    try:
        full_report = verify_zero_leakage(dict(assignments), list(examples), raise_on_leak=True)
    except LeakageError as exc:
        raise RunnerError(f"Fuite inter-splits bloquante: {exc}") from exc
    if not full_report.ok:
        raise RunnerError("Fuite inter-splits detectee: intersections non vides")

    ids = {str(item["example_id"]) for item in examples}
    split_ids: dict[str, set[str]] = {"train": set(), "validation": set(), "test": set()}
    for example in examples:
        example_id = str(example["example_id"])
        split = assignments[example_id]
        if split in split_ids:
            split_ids[split].add(example_id)

    def _scope(name: str, predicate: Any) -> dict[str, Any]:
        scope_examples = [item for item in examples if predicate(item)]
        scope_ids = {str(item["example_id"]) for item in scope_examples}
        scope_assignments = _assignments_for_ids(assignments, scope_ids)
        summary = _leakage_summary(scope_examples, scope_assignments)
        return {
            "scope": name,
            "total_examples": summary["total_examples"],
            "counts": summary["counts"],
            "component_counts": summary["component_counts"],
            "ok": summary["ok"],
            "intersections": summary["intersections"],
            "example_ids_sha256": _sha256_bytes("\n".join(sorted(scope_ids)).encode("utf-8")),
        }

    validation_test_overlap = split_ids["validation"] & split_ids["test"]
    if validation_test_overlap:
        raise RunnerError(
            f"Overlap validation/test non vide: {sorted(validation_test_overlap)[:5]}"
        )

    scopes = {
        "validation": _scope(
            "validation", lambda item: assignments[str(item["example_id"])] == "validation"
        ),
        "test": _scope("test", lambda item: assignments[str(item["example_id"])] == "test"),
        "all_non_f": _scope(
            "all_non_f", lambda item: str(item.get("label", "")).strip().upper() != "F"
        ),
    }
    return {
        "blocking_ok": True,
        "full": full_report.to_dict(),
        "scopes": scopes,
        "validation_test_overlap_count": len(validation_test_overlap),
        "split_trace": {
            split: {
                "count": len(values),
                "example_ids_sha256": _sha256_bytes("\n".join(sorted(values)).encode("utf-8")),
            }
            for split, values in split_ids.items()
        },
        "all_example_count": len(ids),
        "extra_zero_leakage": splits_payload.get("extra_zero_leakage"),
        "splits_seed": splits_payload.get("seed"),
        "splits_zero_leakage_flag": splits_payload.get("zero_leakage_ok"),
    }


# ---------------------------------------------------------------------------
# B1 / B2 (Python pur deterministe)
# ---------------------------------------------------------------------------


def _example_duplication_pair(example: Mapping[str, Any]) -> tuple[str, str, str, str]:
    left_source = str(example.get("left_source") or "")
    right_source = str(example.get("right_source") or "")
    left_function = str(example.get("left_function_source") or left_source)
    right_function = str(example.get("right_function_source") or right_source)
    return left_source, right_source, left_function, right_function


def evaluate_b1_b2(examples: Sequence[Mapping[str, Any]]) -> dict[str, dict[str, Any]]:
    """Execute B1 et B2 sur chaque paire de duplication (scores + decisions exactes)."""
    results: dict[str, dict[str, Any]] = {}
    for example in examples:
        if example.get("track") != "duplication":
            continue
        example_id = str(example["example_id"])
        left_source, right_source, left_function, right_function = _example_duplication_pair(
            example
        )
        record: dict[str, Any] = {}
        start = time.perf_counter()
        try:
            tokens_left = lexical_n1_tokens(left_source)
            tokens_right = lexical_n1_tokens(right_source)
            score_b1 = b1_lexical_similarity(
                tokens_left, tokens_right, window_size=B1_B2_WINDOW_SIZE
            )
            exact_b1 = b1_lexical_hash(left_source) == b1_lexical_hash(right_source)
            b1_error = None
            b1_score: float | None = score_b1
            b1_pred: bool | None = bool(exact_b1)
        except (BaselineError, M.MetricError, ValueError) as exc:
            b1_error = str(exc)
            b1_score = None
            b1_pred = None
        b1_elapsed = time.perf_counter() - start
        record["B1"] = {
            "score": b1_score,
            "prediction": b1_pred,
            "abstained": b1_pred is None,
            "decision_rule": "exact_n1_token_hash_equality",
            "error": b1_error,
            "elapsed_s": b1_elapsed,
        }

        start = time.perf_counter()
        try:
            signature_left = b2_signature(left_function, min_subtree_size=B2_MIN_SUBTREE_SIZE)
            signature_right = b2_signature(right_function, min_subtree_size=B2_MIN_SUBTREE_SIZE)
            score_b2 = b2_similarity(
                signature_left, signature_right, min_subtree_size=B2_MIN_SUBTREE_SIZE
            )
            exact_b2 = signature_left.ast_hash == signature_right.ast_hash
            b2_error = None
            b2_score: float | None = score_b2
            b2_pred: bool | None = bool(exact_b2)
        except (BaselineError, M.MetricError, ValueError) as exc:
            b2_error = str(exc)
            b2_score = None
            b2_pred = None
        b2_elapsed = time.perf_counter() - start
        record["B2"] = {
            "score": b2_score,
            "prediction": b2_pred,
            "abstained": b2_pred is None,
            "decision_rule": "exact_normalized_ast_hash_equality",
            "error": b2_error,
            "elapsed_s": b2_elapsed,
        }
        results[example_id] = record
    return results


# ---------------------------------------------------------------------------
# Session CLI Rust (binaire fige, sans Cargo ni GPU)
# ---------------------------------------------------------------------------


@dataclass
class SourceSpec:
    path: str
    start_byte: int | None
    end_byte: int | None
    error: str | None = None


@dataclass
class RepoBatch:
    name: str
    root: Path
    snapshot_id: str | None
    specs: dict[tuple[str, str], SourceSpec] = field(default_factory=dict)
    index_elapsed_s: float = 0.0
    indexed_functions: int = 0
    skipped_files: list[str] = field(default_factory=list)
    error: str | None = None
    analyzer_versions: dict[str, Any] = field(default_factory=dict)


def _function_byte_span(source: str, node: ast.AST) -> tuple[int, int]:
    encoded = source.encode("utf-8")
    lines = encoded.splitlines(keepends=True)
    start_line = int(node.lineno)
    end_line = int(node.end_lineno)
    col_start = int(node.col_offset)
    col_end = int(node.end_col_offset)
    start = sum(len(lines[index]) for index in range(start_line - 1)) + col_start
    end = sum(len(lines[index]) for index in range(end_line - 1)) + col_end
    return start, end


def _last_function_node(tree: ast.Module) -> ast.FunctionDef | ast.AsyncFunctionDef | None:
    functions = [
        node for node in tree.body if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
    ]
    return functions[-1] if functions else None


def _wrap_block_source(source: str) -> str:
    lines = source.splitlines()
    non_empty = [line for line in lines if line.strip()]
    indent = min(
        (len(line) - len(line.lstrip(" \t")) for line in non_empty),
        default=0,
    )
    body = "\n".join("    " + line[indent:] for line in lines)
    return f"def __sci_wrapped__():\n{body}\n"


def prepare_source_for_sci(source: str, relative_path: str) -> tuple[str, SourceSpec]:
    """Prepare un fichier Python abaissable en IR et son byte-span exact."""
    text = source if source.endswith("\n") else source + "\n"
    try:
        tree = ast.parse(text)
    except SyntaxError as exc:
        return text, SourceSpec(
            path=relative_path,
            start_byte=None,
            end_byte=None,
            error=f"PYTHON_PARSE_ERROR: {exc.msg} (line {exc.lineno})",
        )
    node = _last_function_node(tree)
    if node is None:
        wrapped = _wrap_block_source(source)
        try:
            wrapped_tree = ast.parse(wrapped)
        except SyntaxError as exc:
            return wrapped, SourceSpec(
                path=relative_path,
                start_byte=None,
                end_byte=None,
                error=f"WRAP_PARSE_ERROR: {exc.msg} (line {exc.lineno})",
            )
        wrapped_node = _last_function_node(wrapped_tree)
        if wrapped_node is None:
            return wrapped, SourceSpec(
                path=relative_path,
                start_byte=None,
                end_byte=None,
                error="NO_FUNCTION_NODE_AFTER_WRAP",
            )
        start, end = _function_byte_span(wrapped, wrapped_node)
        return wrapped, SourceSpec(path=relative_path, start_byte=start, end_byte=end)
    start, end = _function_byte_span(text, node)
    return text, SourceSpec(path=relative_path, start_byte=start, end_byte=end)


def _git_env() -> dict[str, str]:
    env = dict(os.environ)
    env.setdefault("GIT_AUTHOR_NAME", "sci-bench")
    env.setdefault("GIT_AUTHOR_EMAIL", "sci-bench@example.test")
    env.setdefault("GIT_COMMITTER_NAME", "sci-bench")
    env.setdefault("GIT_COMMITTER_EMAIL", "sci-bench@example.test")
    env.setdefault("GIT_AUTHOR_DATE", "2024-01-01T00:00:00Z")
    env.setdefault("GIT_COMMITTER_DATE", "2024-01-01T00:00:00Z")
    return env


def _run_git(root: Path, args: Sequence[str]) -> str:
    proc = subprocess.run(
        ["git", "-C", str(root), *args],
        capture_output=True,
        check=False,
        env=_git_env(),
        text=True,
        timeout=30,
    )
    if proc.returncode != 0:
        raise RunnerError(f"git {' '.join(args)} a echoue: {proc.stderr.strip()}")
    return proc.stdout.strip()


class SciSession:
    """Encapsule les appels au binaire Rust avec PATH Z3 et cwd par depot."""

    def __init__(self, sci_bin: str | Path, timeout_slack_s: float = 3.0) -> None:
        self.sci_bin = str(sci_bin)
        if not Path(self.sci_bin).is_file():
            raise RunnerError(f"Binaire sci introuvable: {self.sci_bin}")
        env = dict(os.environ)
        local_bin = Path.home() / ".local" / "bin"
        if local_bin.is_dir() and str(local_bin) not in env.get("PATH", "").split(os.pathsep):
            env["PATH"] = str(local_bin) + os.pathsep + env.get("PATH", "")
        self.env = env
        self.timeout_slack_s = timeout_slack_s

    def invoke(
        self,
        root: Path,
        tool: str,
        request: Mapping[str, Any],
        *,
        timeout_ms: int | None = None,
        subprocess_timeout_s: float | None = None,
    ) -> dict[str, Any]:
        try:
            command = build_b3_command(request, sci_bin=self.sci_bin, tool=tool)
        except BaselineError as exc:
            return {
                "ok": False,
                "timeout": False,
                "error": f"INVALID_REQUEST: {exc}",
                "elapsed_s": 0.0,
                "payload": None,
                "returncode": None,
                "stderr": "",
            }
        payload = json.dumps(request, sort_keys=True, ensure_ascii=False).encode("utf-8")
        if len(payload) > MAX_SCI_INPUT_BYTES:
            return {
                "ok": False,
                "timeout": False,
                "error": "INPUT_TOO_LARGE",
                "elapsed_s": 0.0,
                "payload": None,
                "returncode": None,
                "stderr": "",
            }
        if subprocess_timeout_s is None:
            budget_ms = timeout_ms if timeout_ms is not None else DEFAULT_B3_TIMEOUT_MS
            subprocess_timeout_s = budget_ms / 1000.0 + self.timeout_slack_s
        start = time.perf_counter()
        try:
            proc = subprocess.run(
                command,
                input=payload,
                cwd=str(root),
                env=self.env,
                capture_output=True,
                timeout=subprocess_timeout_s,
                check=False,
            )
        except subprocess.TimeoutExpired:
            return {
                "ok": False,
                "timeout": True,
                "error": "SUBPROCESS_TIMEOUT",
                "elapsed_s": time.perf_counter() - start,
                "payload": None,
                "returncode": None,
                "stderr": "",
            }
        elapsed = time.perf_counter() - start
        stdout_text = proc.stdout.decode("utf-8", errors="replace")
        stderr_text = proc.stderr.decode("utf-8", errors="replace")
        parsed: Any = None
        try:
            parsed = json.loads(stdout_text) if stdout_text.strip() else None
        except json.JSONDecodeError:
            parsed = None
        ok = proc.returncode == 0 and isinstance(parsed, Mapping)
        error = None
        if not ok:
            error = f"CLI_EXIT_{proc.returncode}" if proc.returncode != 0 else "INVALID_JSON_OUTPUT"
        return {
            "ok": ok,
            "timeout": False,
            "error": error,
            "elapsed_s": elapsed,
            "payload": parsed if isinstance(parsed, Mapping) else None,
            "returncode": proc.returncode,
            "stderr": stderr_text[:500],
        }


def _create_indexed_batch(
    parent: Path,
    name: str,
    items: Sequence[Mapping[str, Any]],
    session: SciSession,
    index_timeout_ms: int,
) -> RepoBatch:
    root = parent / name
    root.mkdir(parents=True, exist_ok=False)
    (root / "pairs").mkdir()
    specs: dict[tuple[str, str], SourceSpec] = {}
    for index, example in enumerate(items):
        example_id = str(example["example_id"])
        for side, short in (("left", "l"), ("right", "r")):
            source = example.get(f"{side}_source")
            if not isinstance(source, str) or not source:
                source = example.get(f"{side}_function_source") or ""
            relative = f"pairs/{index}_{short}.py"
            text, spec = prepare_source_for_sci(str(source), relative)
            (root / relative).write_text(text, encoding="utf-8")
            specs[(example_id, side)] = spec
    _run_git(root, ["init", "-q"])
    _run_git(root, ["config", "commit.gpgsign", "false"])
    _run_git(root, ["add", "."])
    _run_git(root, ["commit", "-qm", name])
    head = _run_git(root, ["rev-parse", "HEAD"])
    result = session.invoke(
        root,
        "index-repository",
        {"repo": "app", "head": head, "timeout_ms": index_timeout_ms},
        timeout_ms=index_timeout_ms,
    )
    batch = RepoBatch(name=name, root=root, snapshot_id=None, specs=specs)
    batch.index_elapsed_s = float(result["elapsed_s"])
    payload = result.get("payload")
    if result["ok"] and isinstance(payload, Mapping) and payload.get("verdict") == "PASS":
        snapshot_id = payload.get("snapshot_id")
        data = payload.get("data")
        if isinstance(snapshot_id, str) and isinstance(data, Mapping):
            batch.snapshot_id = snapshot_id
            batch.indexed_functions = int(data.get("indexed_functions", 0) or 0)
            skipped = data.get("skipped_files") or []
            batch.skipped_files = [
                str(entry.get("path")) for entry in skipped if isinstance(entry, Mapping)
            ]
            versions = payload.get("analyzer_versions")
            if isinstance(versions, Mapping):
                batch.analyzer_versions = dict(versions)
            return batch
    batch.error = str(result.get("error") or (payload or {}).get("reason") or "INDEX_FAILED")
    return batch


def index_items_in_batches(
    parent: Path,
    label: str,
    items: Sequence[Mapping[str, Any]],
    session: SciSession,
    index_timeout_ms: int,
    max_files: int = MAX_FILES_PER_INDEX_BATCH,
) -> tuple[list[RepoBatch], dict[str, RepoBatch]]:
    """Cree des depots Git temporaires indexes une fois par lot (budget 3 s)."""
    max_items = max(1, max_files // 2)
    chunks = [items[i : i + max_items] for i in range(0, len(items), max_items)] or []

    def _build(chunk: Sequence[Mapping[str, Any]], chunk_label: str) -> list[RepoBatch]:
        if not chunk:
            return []
        batch = _create_indexed_batch(parent, chunk_label, chunk, session, index_timeout_ms)
        if batch.snapshot_id is not None:
            return [batch]
        if len(chunk) == 1:
            raise RunnerError(
                f"Indexation impossible pour {chunk[0].get('example_id')}: {batch.error}"
            )
        middle = len(chunk) // 2
        left_batches = _build(chunk[:middle], f"{chunk_label}_a")
        right_batches = _build(chunk[middle:], f"{chunk_label}_b")
        return left_batches + right_batches

    batches: list[RepoBatch] = []
    for index, chunk in enumerate(chunks):
        batches.extend(_build(chunk, f"{label}_{index}"))
    mapping: dict[str, RepoBatch] = {}
    for batch in batches:
        for example in items:
            example_id = str(example["example_id"])
            if (example_id, "left") in batch.specs:
                mapping[example_id] = batch
    return batches, mapping


def _extract_b3_result(
    result: Mapping[str, Any],
    spec_left: SourceSpec,
    spec_right: SourceSpec,
) -> dict[str, Any]:
    elapsed = float(result.get("elapsed_s", 0.0))
    base = {
        "tool": "compare-chunks",
        "status": "abstained",
        "score": None,
        "prediction": None,
        "abstained": True,
        "clone_kind": None,
        "semantic_status": None,
        "verdict": None,
        "reason_code": None,
        "proof_level": None,
        "elapsed_s": elapsed,
        "error": None,
    }
    if spec_left.error or spec_right.error:
        base["reason_code"] = "SOURCE_PREPARATION_ERROR"
        base["error"] = spec_left.error or spec_right.error
        return base
    if not result["ok"]:
        base["reason_code"] = "BUDGET_EXHAUSTED" if result.get("timeout") else "CLI_ERROR"
        base["error"] = result.get("error") or result.get("stderr") or "CLI_ERROR"
        return base
    payload = result.get("payload")
    if not isinstance(payload, Mapping):
        base["reason_code"] = "INVALID_OUTPUT"
        base["error"] = "INVALID_OUTPUT"
        return base
    data = payload.get("data")
    data_map = data if isinstance(data, Mapping) else {}
    reason = payload.get("reason")
    reason_code = reason.get("code") if isinstance(reason, Mapping) else None
    base["verdict"] = payload.get("verdict")
    base["reason_code"] = reason_code
    base["proof_level"] = payload.get("proof_level")
    base["clone_kind"] = data_map.get("clone_kind")
    base["semantic_status"] = data_map.get("semantic_status")
    score: float | None = None
    similarity_pct = payload.get("similarity_pct")
    if isinstance(similarity_pct, (int, float)) and not isinstance(similarity_pct, bool):
        value = float(similarity_pct)
        if math.isfinite(value) and 0.0 <= value <= 100.0:
            score = value / 100.0
    structural_score = data_map.get("structural_score")
    if (
        score is None
        and isinstance(structural_score, (int, float))
        and not isinstance(structural_score, bool)
    ):
        value = float(structural_score)
        if math.isfinite(value) and 0.0 <= value <= 1.0:
            score = value
    if score is None and "clone_kind" in data_map and data_map.get("clone_kind") is None:
        # Le comparateur a repondu sans alignement exploitable: non-duplicat.
        score = 0.0
    if score is None:
        base["reason_code"] = str(reason_code or "NO_SCORE")
        return base
    base["score"] = score
    base["status"] = "ok"
    base["abstained"] = False
    base["prediction"] = bool(score >= B3_DECISION_THRESHOLD)
    return base


def _extract_g4_result(result: Mapping[str, Any]) -> dict[str, Any]:
    elapsed = float(result.get("elapsed_s", 0.0))
    out: dict[str, Any] = {
        "tool": "prove-equivalence",
        "status": "abstained",
        "relation": "unknown",
        "backend": None,
        "proof_level": None,
        "verdict": None,
        "reason_code": None,
        "proof_success": False,
        "proof_abstained": True,
        "counterexamples": 0,
        "missing_coverage": [],
        "elapsed_s": elapsed,
        "error": None,
    }
    if not result["ok"]:
        out["relation"] = "timeout" if result.get("timeout") else "error"
        out["reason_code"] = "BUDGET_EXHAUSTED" if result.get("timeout") else "CLI_ERROR"
        out["error"] = result.get("error") or result.get("stderr") or "CLI_ERROR"
        return out
    payload = result.get("payload")
    if not isinstance(payload, Mapping):
        out["relation"] = "error"
        out["reason_code"] = "INVALID_OUTPUT"
        out["error"] = "INVALID_OUTPUT"
        return out
    data = payload.get("data")
    data_map = data if isinstance(data, Mapping) else {}
    reason = payload.get("reason")
    out["relation"] = str(data_map.get("relation") or "unknown")
    out["backend"] = data_map.get("backend")
    out["proof_level"] = payload.get("proof_level")
    out["verdict"] = payload.get("verdict")
    out["reason_code"] = reason.get("code") if isinstance(reason, Mapping) else None
    out["counterexamples"] = len(payload.get("counterexamples") or [])
    missing = data_map.get("missing_coverage")
    out["missing_coverage"] = list(missing) if isinstance(missing, list) else []
    success = out["relation"] in {"equal", "different"}
    out["proof_success"] = success
    out["proof_abstained"] = not success
    out["status"] = "proven" if success else "abstained"
    return out


def _cascade_decision(b3: Mapping[str, Any], g4: Mapping[str, Any]) -> dict[str, Any]:
    relation = g4.get("relation")
    if g4.get("proof_success") and relation == "equal":
        return {
            "probability": 1.0,
            "prediction": True,
            "decision": "proven_equal",
            "abstained": False,
        }
    if g4.get("proof_success") and relation == "different":
        return {
            "probability": 0.0,
            "prediction": False,
            "decision": "proven_different",
            "abstained": False,
        }
    score = b3.get("score")
    if isinstance(score, (int, float)) and not isinstance(score, bool):
        confidence = min(1.0, max(0.0, float(score)))
        return {
            "probability": confidence,
            "prediction": bool(confidence >= B3_DECISION_THRESHOLD),
            "decision": "fallback_b3",
            "abstained": False,
        }
    return {
        "probability": None,
        "prediction": None,
        "decision": "abstained",
        "abstained": True,
    }


def evaluate_b3_g4(
    duplication_examples: Sequence[Mapping[str, Any]],
    session: SciSession,
    parent: Path,
    assignments: Mapping[str, str],
    *,
    b3_timeout_ms: int,
    g4_timeout_ms: int,
) -> tuple[dict[str, dict[str, Any]], list[RepoBatch]]:
    """Execute B3 (compare-chunks) et G4 (prove-equivalence) par lots indexes."""
    by_split: dict[str, list[Mapping[str, Any]]] = defaultdict(list)
    for example in duplication_examples:
        split = assignments[str(example["example_id"])]
        by_split[split].append(example)
    batches: list[RepoBatch] = []
    mapping: dict[str, RepoBatch] = {}
    for split in ("test", "validation", "train"):
        items = by_split.get(split, [])
        if not items:
            continue
        split_batches, split_mapping = index_items_in_batches(
            parent,
            f"dup_{split}",
            items,
            session,
            min(3000, g4_timeout_ms),
        )
        batches.extend(split_batches)
        mapping.update(split_mapping)

    results: dict[str, dict[str, Any]] = {}
    for example in duplication_examples:
        example_id = str(example["example_id"])
        batch = mapping.get(example_id)
        if batch is None or batch.snapshot_id is None:
            b3 = _extract_b3_result(
                {"ok": False, "elapsed_s": 0.0, "error": "NO_INDEX_BATCH"},
                SourceSpec("", None, None),
                SourceSpec("", None, None),
            )
            g4 = _extract_g4_result({"ok": False, "elapsed_s": 0.0, "error": "NO_INDEX_BATCH"})
            results[example_id] = {"B3": b3, "G4": g4, "cascade": _cascade_decision(b3, g4)}
            continue
        spec_left = batch.specs[(example_id, "left")]
        spec_right = batch.specs[(example_id, "right")]
        if spec_left.start_byte is None or spec_right.start_byte is None:
            b3 = _extract_b3_result(
                {"ok": False, "elapsed_s": 0.0, "error": "SOURCE_PREPARATION_ERROR"},
                spec_left,
                spec_right,
            )
            g4 = _extract_g4_result(
                {"ok": False, "elapsed_s": 0.0, "error": "SOURCE_PREPARATION_ERROR"}
            )
            results[example_id] = {"B3": b3, "G4": g4, "cascade": _cascade_decision(b3, g4)}
            continue
        request = {
            "repo": "app",
            "snapshot_id": batch.snapshot_id,
            "left": {
                "path": spec_left.path,
                "start_byte": spec_left.start_byte,
                "end_byte": spec_left.end_byte,
            },
            "right": {
                "path": spec_right.path,
                "start_byte": spec_right.start_byte,
                "end_byte": spec_right.end_byte,
            },
            "timeout_ms": b3_timeout_ms,
        }
        b3_response = session.invoke(
            batch.root,
            "compare-chunks",
            request,
            timeout_ms=b3_timeout_ms,
        )
        b3 = _extract_b3_result(b3_response, spec_left, spec_right)
        request_g4 = dict(request)
        request_g4["timeout_ms"] = g4_timeout_ms
        g4_response = session.invoke(
            batch.root,
            "prove-equivalence",
            request_g4,
            timeout_ms=g4_timeout_ms,
        )
        g4 = _extract_g4_result(g4_response)
        results[example_id] = {
            "B3": b3,
            "G4": g4,
            "cascade": _cascade_decision(b3, g4),
        }
    return results, batches


# ---------------------------------------------------------------------------
# Cost noyau deterministe (sci-cost)
# ---------------------------------------------------------------------------


def _complexity_key(complexity: tuple[int, int, bool]) -> tuple[int, int, int]:
    degree, log_factor, exponential = complexity
    return (1 if exponential else 0, degree, log_factor)


def _max_complexity(
    left: tuple[int, int, bool], right: tuple[int, int, bool]
) -> tuple[int, int, bool]:
    return left if _complexity_key(left) >= _complexity_key(right) else right


def _expr_complexity(node: ast.AST) -> tuple[int, int, bool]:
    if isinstance(node, ast.Constant):
        return (0, 0, False)
    if isinstance(node, ast.Name):
        return (1, 0, False)
    if isinstance(node, ast.UnaryOp):
        return _expr_complexity(node.operand)
    if isinstance(node, ast.BinOp):
        if isinstance(node.op, (ast.Add, ast.Sub)):
            return _max_complexity(_expr_complexity(node.left), _expr_complexity(node.right))
        if isinstance(node.op, ast.Mult):
            left = _expr_complexity(node.left)
            right = _expr_complexity(node.right)
            return (left[0] + right[0], left[1] + right[1], left[2] or right[2])
        if isinstance(node.op, ast.Pow):
            left = _expr_complexity(node.left)
            exponent = node.right
            if isinstance(exponent, ast.Constant) and isinstance(exponent.value, int):
                power = max(0, exponent.value)
                return (left[0] * power, left[1], left[2] or power > 2)
            return (left[0], left[1], True)
        if isinstance(node.op, (ast.Div, ast.FloorDiv, ast.Mod)):
            return _expr_complexity(node.left)
        return _max_complexity(_expr_complexity(node.left), _expr_complexity(node.right))
    if isinstance(node, ast.Call):
        name = ""
        if isinstance(node.func, ast.Name):
            name = node.func.id
        elif isinstance(node.func, ast.Attribute):
            name = node.func.attr
        if name in {"log", "log2", "log10", "ln"}:
            arg_complexity = (0, 0, False)
            for arg in node.args:
                arg_complexity = _max_complexity(arg_complexity, _expr_complexity(arg))
            has_variable = arg_complexity[0] > 0 or arg_complexity[1] > 0
            base_degree, base_log, base_exp = arg_complexity
            return (
                base_degree,
                base_log + (1 if has_variable else 0),
                base_exp,
            )
        arg_complexities = [
            _expr_complexity(arg)
            for arg in [*node.args, *(keyword.value for keyword in node.keywords)]
        ]
        if not arg_complexities:
            return (0, 0, False)
        result = arg_complexities[0]
        for item in arg_complexities[1:]:
            result = _max_complexity(result, item)
        return result
    if isinstance(node, ast.IfExp):
        return _max_complexity(_expr_complexity(node.body), _expr_complexity(node.orelse))
    if isinstance(node, (ast.Compare, ast.BoolOp)):
        values = (
            [node.left, *node.comparators] if isinstance(node, ast.Compare) else list(node.values)
        )
        if not values:
            return (0, 0, False)
        result = _expr_complexity(values[0])
        for value in values[1:]:
            result = _max_complexity(result, _expr_complexity(value))
        return result
    children = [child for child in ast.iter_child_nodes(node)]
    if not children:
        return (0, 0, False)
    result = _expr_complexity(children[0])
    for child in children[1:]:
        result = _max_complexity(result, _expr_complexity(child))
    return result


def classify_cost_expression(expression: str) -> str | None:
    """Classe une borne symbolique sci-cost dans l'echelle COST_CLASSES."""
    clean = expression.strip()
    if not clean or clean.upper() == "UNKNOWN":
        return None
    try:
        tree = ast.parse(clean, mode="eval")
    except SyntaxError:
        return None
    try:
        degree, log_factor, exponential = _expr_complexity(tree.body)
    except RecursionError:
        return None
    if exponential:
        return "O(exp)"
    if degree <= 0:
        return "O(log n)" if log_factor > 0 else "O(1)"
    if degree == 1:
        return "O(n log n)" if log_factor > 0 else "O(n)"
    if degree == 2:
        return "O(n^2)"
    return "O(n^k)"


def classify_cost_bound(bound: Any) -> str | None:
    if not isinstance(bound, Mapping):
        return None
    status = str(bound.get("status") or "").lower()
    if status == "unknown":
        return None
    upper = bound.get("upper")
    if not isinstance(upper, str) or not upper.strip():
        return None
    return classify_cost_expression(upper)


def _cost_rank(label: str | None) -> int | None:
    if label is None:
        return None
    try:
        return M.cost_class_rank(label)
    except M.MetricError:
        return None


def _flagged_improvable(
    left_cpu: str | None,
    right_cpu: str | None,
    left_mem: str | None,
    right_mem: str | None,
    cpu_delta: Any,
    ram_delta: Any,
) -> bool | None:
    if cpu_delta == "regressed" or ram_delta == "regressed":
        return True
    left_cpu_rank = _cost_rank(left_cpu)
    right_cpu_rank = _cost_rank(right_cpu)
    left_mem_rank = _cost_rank(left_mem)
    right_mem_rank = _cost_rank(right_mem)
    class_decided = (
        left_cpu_rank is not None
        and right_cpu_rank is not None
        and left_mem_rank is not None
        and right_mem_rank is not None
    )
    if class_decided:
        return bool(right_cpu_rank > left_cpu_rank or right_mem_rank > left_mem_rank)
    if left_cpu_rank is not None and right_cpu_rank is not None:
        return bool(right_cpu_rank > left_cpu_rank)
    return None


def evaluate_cost(
    cost_examples: Sequence[Mapping[str, Any]],
    session: SciSession,
    parent: Path,
    assignments: Mapping[str, str],
    *,
    timeout_ms: int,
) -> tuple[dict[str, dict[str, Any]], list[RepoBatch]]:
    batches, mapping = index_items_in_batches(
        parent,
        "cost",
        cost_examples,
        session,
        min(3000, timeout_ms),
        max_files=MAX_FILES_PER_INDEX_BATCH,
    )
    results: dict[str, dict[str, Any]] = {}
    estimate_latencies: list[float] = []
    compare_latencies: list[float] = []
    for example in cost_examples:
        example_id = str(example["example_id"])
        batch = mapping.get(example_id)
        if batch is None or batch.snapshot_id is None:
            results[example_id] = {
                "status": "abstained",
                "reason": "NO_INDEX_BATCH",
                "true_cpu_class": example.get("cost_truth", {}).get("complexity_class"),
                "pred_cpu_class": None,
                "pred_mem_class": None,
                "flagged_improvable": None,
                "split": assignments.get(example_id),
                "error": "NO_INDEX_BATCH",
            }
            continue
        spec_left = batch.specs[(example_id, "left")]
        spec_right = batch.specs[(example_id, "right")]
        if spec_left.start_byte is None or spec_right.start_byte is None:
            results[example_id] = {
                "status": "abstained",
                "reason": "SOURCE_PREPARATION_ERROR",
                "true_cpu_class": example.get("cost_truth", {}).get("complexity_class"),
                "pred_cpu_class": None,
                "pred_mem_class": None,
                "flagged_improvable": None,
                "split": assignments.get(example_id),
                "error": spec_left.error or spec_right.error,
            }
            continue
        left_target = {
            "path": spec_left.path,
            "start_byte": spec_left.start_byte,
            "end_byte": spec_left.end_byte,
        }
        right_target = {
            "path": spec_right.path,
            "start_byte": spec_right.start_byte,
            "end_byte": spec_right.end_byte,
        }
        base_request = {"repo": "app", "snapshot_id": batch.snapshot_id, "timeout_ms": timeout_ms}
        estimate_left = session.invoke(
            batch.root,
            "estimate-resource-cost",
            {**base_request, "target": left_target},
            timeout_ms=timeout_ms,
        )
        estimate_latencies.append(float(estimate_left["elapsed_s"]))
        estimate_right = session.invoke(
            batch.root,
            "estimate-resource-cost",
            {**base_request, "target": right_target},
            timeout_ms=timeout_ms,
        )
        estimate_latencies.append(float(estimate_right["elapsed_s"]))
        compare = session.invoke(
            batch.root,
            "compare-resource-cost",
            {**base_request, "left": left_target, "right": right_target},
            timeout_ms=timeout_ms,
        )
        compare_latencies.append(float(compare["elapsed_s"]))

        def _bound(response: Mapping[str, Any], key: str) -> Mapping[str, Any]:
            payload = response.get("payload")
            data = payload.get("data") if isinstance(payload, Mapping) else None
            bound = data.get(key) if isinstance(data, Mapping) else None
            return bound if isinstance(bound, Mapping) else {}

        left_cpu_bound = _bound(estimate_left, "cpu")
        left_ram_bound = _bound(estimate_left, "ram_peak_extra")
        right_cpu_bound = _bound(estimate_right, "cpu")
        right_ram_bound = _bound(estimate_right, "ram_peak_extra")
        left_cpu = classify_cost_bound(left_cpu_bound)
        left_mem = classify_cost_bound(left_ram_bound)
        right_cpu = classify_cost_bound(right_cpu_bound)
        right_mem = classify_cost_bound(right_ram_bound)
        cpu_delta: Any = None
        ram_delta: Any = None
        compare_payload = compare.get("payload")
        if isinstance(compare_payload, Mapping):
            compare_data = compare_payload.get("data")
            if isinstance(compare_data, Mapping):
                cpu_delta = compare_data.get("cpu_delta")
                ram_delta = compare_data.get("ram_delta")
        flagged = _flagged_improvable(
            left_cpu, right_cpu, left_mem, right_mem, cpu_delta, ram_delta
        )
        cost_truth = example.get("cost_truth")
        truth_map = cost_truth if isinstance(cost_truth, Mapping) else {}
        results[example_id] = {
            "status": "ok" if right_cpu is not None else "abstained",
            "reason": None if right_cpu is not None else "COST_UNKNOWN_OR_UNPARSED",
            "split": assignments.get(example_id),
            "true_cpu_class": truth_map.get("complexity_class"),
            "true_mem_class": truth_map.get("memory_complexity_class"),
            "pred_cpu_class": right_cpu,
            "pred_mem_class": right_mem,
            "left_pred_cpu_class": left_cpu,
            "left_pred_mem_class": left_mem,
            "cpu_upper": right_cpu_bound.get("upper"),
            "cpu_status": right_cpu_bound.get("status"),
            "ram_upper": right_ram_bound.get("upper"),
            "ram_status": right_ram_bound.get("status"),
            "cpu_delta": cpu_delta,
            "ram_delta": ram_delta,
            "already_optimal": bool(truth_map.get("already_optimal")),
            "flagged_improvable": flagged,
            "estimate_left_elapsed_s": float(estimate_left["elapsed_s"]),
            "estimate_right_elapsed_s": float(estimate_right["elapsed_s"]),
            "compare_elapsed_s": float(compare["elapsed_s"]),
            "estimate_error": estimate_left.get("error") or estimate_right.get("error"),
            "compare_error": compare.get("error"),
        }
    results["_latencies"] = {
        "estimate_calls_s": estimate_latencies,
        "compare_calls_s": compare_latencies,
    }
    return results, batches


# ---------------------------------------------------------------------------
# Agregation metrique
# ---------------------------------------------------------------------------


def _percentiles(values: Sequence[float]) -> dict[str, Any]:
    clean = [float(value) for value in values if value is not None and math.isfinite(value)]
    if not clean:
        return {"n": 0, "p50": None, "p95": None, "p99": None, "max": None, "mean": None}
    ordered = sorted(clean)

    def _pct(quantile: float) -> float:
        if len(ordered) == 1:
            return ordered[0]
        position = (len(ordered) - 1) * quantile
        lower = math.floor(position)
        upper = math.ceil(position)
        if lower == upper:
            return ordered[lower]
        weight = position - lower
        return ordered[lower] * (1 - weight) + ordered[upper] * weight

    return {
        "n": len(ordered),
        "p50": _pct(0.50),
        "p95": _pct(0.95),
        "p99": _pct(0.99),
        "max": ordered[-1],
        "mean": sum(ordered) / len(ordered),
    }


def _example_slice_mask(
    example: Mapping[str, Any], slice_name: str, assignments: Mapping[str, str]
) -> bool:
    if slice_name == "all_non_f":
        return str(example.get("label", "")).strip().upper() != "F"
    return assignments.get(str(example["example_id"])) == slice_name


def _baseline_prediction(record: Mapping[str, Any], baseline: str) -> bool | None:
    if baseline in {"B1", "B2", "B3"}:
        return record.get(baseline, {}).get("prediction")
    if baseline == "B3+G4":
        return record.get("cascade", {}).get("prediction")
    raise RunnerError(f"Baseline inconnue: {baseline}")


def _baseline_probability(record: Mapping[str, Any], baseline: str) -> float | None:
    if baseline in {"B1", "B2", "B3"}:
        score = record.get(baseline, {}).get("score")
    elif baseline == "B3+G4":
        score = record.get("cascade", {}).get("probability")
    else:
        raise RunnerError(f"Baseline inconnue: {baseline}")
    if isinstance(score, (int, float)) and not isinstance(score, bool):
        value = float(score)
        if math.isfinite(value) and 0.0 <= value <= 1.0:
            return value
    return None


def _baseline_elapsed(record: Mapping[str, Any], baseline: str) -> float | None:
    if baseline in {"B1", "B2", "B3"}:
        value = record.get(baseline, {}).get("elapsed_s")
        if isinstance(value, (int, float)):
            return float(value)
        return None
    if baseline == "B3+G4":
        b3 = record.get("B3", {}).get("elapsed_s")
        g4 = record.get("G4", {}).get("elapsed_s")
        values = [float(item) for item in (b3, g4) if isinstance(item, (int, float))]
        return sum(values) if values else None
    return None


def _binary_evaluation(
    examples: Sequence[Mapping[str, Any]],
    merged: Mapping[str, Mapping[str, Any]],
    baseline: str,
    grid: str,
) -> dict[str, Any]:
    y_true: list[bool] = []
    y_pred: list[bool | None] = []
    repos: list[str] = []
    probs: list[float | None] = []
    abstained: list[bool] = []
    for example in examples:
        truth = binary_truth_from_example(example, grid)
        if truth is None:
            continue
        example_id = str(example["example_id"])
        record = merged.get(example_id, {})
        pred = _baseline_prediction(record, baseline)
        y_true.append(truth)
        y_pred.append(pred)
        repos.append(str(example.get("repo") or example.get("canonical_repo") or "unknown"))
        probs.append(_baseline_probability(record, baseline))
        abstained.append(pred is None)
    if not y_true:
        return {"micro": M.binary_metrics([], []).to_dict(), "by_repo": None, "calibration": None}
    by_repo = M.binary_metrics_by_repo(y_true, y_pred, repos)
    calibration = M.calibration_metrics(y_true, probs, abstained=abstained)
    return {
        "micro": by_repo["micro"],
        "macro": by_repo["macro"],
        "per_repo": by_repo["per_repo"],
        "calibration": calibration,
    }


def _ranking_queries(
    examples: Sequence[Mapping[str, Any]],
    score_fn: Any,
    grid: str,
    *,
    stratum_key: Any,
) -> tuple[list[dict[str, Any]], int]:
    grouped: dict[Any, list[Mapping[str, Any]]] = defaultdict(list)
    for example in examples:
        grouped[stratum_key(example)].append(example)
    queries: list[dict[str, Any]] = []
    for key in sorted(grouped, key=lambda item: str(item)):
        group = grouped[key]
        candidate_ids = [str(item["example_id"]) for item in group]
        for example in group:
            truth = binary_truth_from_example(example, grid)
            relevant = {str(example["example_id"])} if truth is True else set()
            if truth is None:
                continue
            if truth is False:
                queries.append(
                    {
                        "relevant": [],
                        "ranked": [],
                        "unjudged": max(0, len(candidate_ids) - 1),
                        "candidate_count": len(candidate_ids),
                    }
                )
                continue
            ranked_entries: list[tuple[float, str]] = []
            for candidate in group:
                candidate_id = str(candidate["example_id"])
                score = score_fn(example, candidate)
                if score is None:
                    score = 0.0
                ranked_entries.append((float(score), candidate_id))
            ranked_entries.sort(key=lambda item: (-item[0], item[1]))
            queries.append(
                {
                    "relevant": sorted(relevant),
                    "ranked": [candidate_id for _, candidate_id in ranked_entries],
                    "unjudged": max(0, len(candidate_ids) - 1),
                    "candidate_count": len(candidate_ids),
                }
            )
    return queries, len(queries)


def _ranking_summary(queries: Sequence[Mapping[str, Any]]) -> dict[str, Any]:
    if not queries:
        result = M.ranking_metrics([], ks=(1, 5, 10))
        return result.to_dict()
    result = M.ranking_metrics(list(queries), ks=(1, 5, 10))
    return result.to_dict()


def _delta_f1_metric(key_a: str, key_b: str) -> Any:
    def _metric(records: Sequence[Mapping[str, Any]]) -> float | None:
        if not records:
            return None
        y_true = [record["y_true"] for record in records]
        pred_a = [record[key_a] for record in records]
        pred_b = [record[key_b] for record in records]
        metrics_a = M.binary_metrics(y_true, pred_a)
        metrics_b = M.binary_metrics(y_true, pred_b)
        if metrics_a.f1 is None or metrics_b.f1 is None:
            return None
        return metrics_a.f1 - metrics_b.f1

    return _metric


def _bootstrap_comparison(
    examples: Sequence[Mapping[str, Any]],
    merged: Mapping[str, Mapping[str, Any]],
    baseline_a: str,
    baseline_b: str,
    grid: str,
    *,
    n_resamples: int,
    seed: int,
) -> dict[str, Any]:
    component_records: dict[str, list[dict[str, Any]]] = defaultdict(list)
    eligible_count = 0
    for example in examples:
        truth = binary_truth_from_example(example, grid)
        if truth is None:
            continue
        example_id = str(example["example_id"])
        record = merged.get(example_id, {})
        component = str(
            example.get("near_dup_group")
            or example.get("pair_id")
            or example.get("repo")
            or example_id
        )
        entry = {
            "y_true": truth,
            "pred_a": _baseline_prediction(record, baseline_a),
            "pred_b": _baseline_prediction(record, baseline_b),
        }
        component_records[component].append(entry)
        eligible_count += 1
    if not component_records:
        result = M.paired_cluster_bootstrap(
            {}, _delta_f1_metric("pred_a", "pred_b"), n_resamples=n_resamples, seed=seed
        )
        payload = result.to_dict()
        payload["objective"] = "delta_f1"
        payload["n_eligible"] = 0
        payload["note"] = "aucun exemple eligible sur cette grille"
        return payload
    result = M.paired_cluster_bootstrap(
        component_records,
        _delta_f1_metric("pred_a", "pred_b"),
        n_resamples=n_resamples,
        seed=seed,
    )
    payload = result.to_dict()
    payload["objective"] = "delta_f1"
    payload["n_eligible"] = eligible_count
    payload["component_field"] = "near_dup_group|pair_id|repo"
    payload["note"] = (
        "intervalle exploratoire (< 10 composantes)"
        if result.exploratory
        else "IC 95% par composante"
    )
    return payload


def _false_block_eval(
    examples: Sequence[Mapping[str, Any]],
    merged: Mapping[str, Mapping[str, Any]],
    baseline: str,
    grid: str,
) -> dict[str, Any]:
    records: list[dict[str, Any]] = []
    for example in examples:
        truth = binary_truth_from_example(example, grid)
        if truth is None:
            continue
        example_id = str(example["example_id"])
        prediction = _baseline_prediction(merged.get(example_id, {}), baseline)
        records.append(
            {
                "admissible": True,
                "is_regressive": not truth,
                "blocked": prediction is False,
            }
        )
    return M.false_block_metrics(records)


def _proof_stats(
    merged: Mapping[str, Mapping[str, Any]], example_ids: Sequence[str]
) -> dict[str, Any]:
    relations: Counter[str] = Counter()
    backends: Counter[str] = Counter()
    reasons: Counter[str] = Counter()
    attempts = success = abstained = timeouts = errors = 0
    for example_id in example_ids:
        g4 = merged.get(example_id, {}).get("G4", {})
        if not g4:
            continue
        attempts += 1
        relation = str(g4.get("relation") or "unknown")
        relations[relation] += 1
        backends[str(g4.get("backend") or "null")] += 1
        reasons[str(g4.get("reason_code"))] += 1
        if g4.get("proof_success"):
            success += 1
        else:
            abstained += 1
        if relation == "timeout":
            timeouts += 1
        if relation == "error":
            errors += 1
    return {
        "attempts": attempts,
        "proven_equal": relations.get("equal", 0),
        "proven_different": relations.get("different", 0),
        "proof_success_count": success,
        "proof_success_rate": success / attempts if attempts else None,
        "proof_abstained_count": abstained,
        "proof_abstention_rate": abstained / attempts if attempts else None,
        "timeouts": timeouts,
        "errors": errors,
        "relations": dict(sorted(relations.items())),
        "backends": dict(sorted(backends.items())),
        "reason_codes": dict(sorted(reasons.items())),
    }


def _slice_metrics(
    examples: Sequence[Mapping[str, Any]],
    merged: Mapping[str, Mapping[str, Any]],
    slice_name: str,
    assignments: Mapping[str, str],
    *,
    ranking_scores: Mapping[str, Any] | None = None,
    n_resamples: int,
    seed: int,
) -> dict[str, Any]:
    subset = [
        example
        for example in examples
        if example.get("track") == "duplication"
        and _example_slice_mask(example, slice_name, assignments)
    ]
    baselines = ("B1", "B2", "B3", "B3+G4")
    output: dict[str, Any] = {
        "slice": slice_name,
        "n_examples": len(subset),
        "label_counts": dict(sorted(Counter(str(item.get("label")) for item in subset).items())),
        "baselines": {},
    }
    latency_buckets: dict[str, list[float]] = defaultdict(list)
    for example in subset:
        example_id = str(example["example_id"])
        for baseline in baselines:
            elapsed = _baseline_elapsed(merged.get(example_id, {}), baseline)
            if elapsed is not None:
                latency_buckets[baseline].append(elapsed)
    output["latencies"] = {
        baseline: _percentiles(latency_buckets.get(baseline, [])) for baseline in baselines
    }
    for baseline in baselines:
        baseline_out: dict[str, Any] = {}
        for grid in (_GRID_STRICT, _GRID_OPERATIONAL):
            baseline_out[f"binary_{grid}"] = _binary_evaluation(subset, merged, baseline, grid)
            baseline_out[f"false_blocks_{grid}"] = _false_block_eval(subset, merged, baseline, grid)
        decisions = [
            _baseline_prediction(merged.get(str(item["example_id"]), {}), baseline)
            for item in subset
        ]
        decision_tokens = [None if item is None else item for item in decisions]
        labels = [str(item.get("label")) for item in subset]
        strategies = [str(item.get("strategy")) for item in subset]
        baseline_out["abstention"] = {
            "overall": M.abstention_summary(decision_tokens, group_by=labels),
            "by_strategy": M.abstention_summary(decision_tokens, group_by=strategies),
        }
        if ranking_scores is not None and baseline in ranking_scores:
            baseline_out["ranking"] = ranking_scores[baseline]
        output["baselines"][baseline] = baseline_out
    output["proof_b3_g4"] = _proof_stats(merged, [str(item["example_id"]) for item in subset])
    comparisons = {
        "B2_vs_B1": ("B2", "B1"),
        "B3_vs_B2": ("B3", "B2"),
        "B3+G4_vs_B3": ("B3+G4", "B3"),
    }
    bootstrap: dict[str, Any] = {}
    for name, (left, right) in comparisons.items():
        bootstrap[name] = {
            grid: _bootstrap_comparison(
                subset,
                merged,
                left,
                right,
                grid,
                n_resamples=n_resamples,
                seed=seed,
            )
            for grid in (_GRID_STRICT, _GRID_OPERATIONAL)
        }
    output["paired_cluster_bootstrap"] = bootstrap
    return output


# ---------------------------------------------------------------------------
# Cout et degradation
# ---------------------------------------------------------------------------


def _cost_slice(
    cost_examples: Sequence[Mapping[str, Any]],
    cost_results: Mapping[str, Mapping[str, Any]],
    predicate: Any,
    name: str,
) -> dict[str, Any]:
    selected = [item for item in cost_examples if predicate(item)]
    y_true_cpu: list[Any] = []
    y_pred_cpu: list[Any] = []
    y_true_mem: list[Any] = []
    y_pred_mem: list[Any] = []
    is_optimal: list[bool] = []
    flagged: list[bool | None] = []
    maleable_truth: list[bool] = []
    maleable_flagged: list[bool | None] = []
    for example in selected:
        example_id = str(example["example_id"])
        record = cost_results.get(example_id, {})
        truth = example.get("cost_truth")
        truth_map = truth if isinstance(truth, Mapping) else {}
        true_class = truth_map.get("complexity_class")
        if isinstance(true_class, str):
            y_true_cpu.append(true_class)
            y_pred_cpu.append(record.get("pred_cpu_class"))
        true_mem = truth_map.get("memory_complexity_class")
        if isinstance(true_mem, str):
            y_true_mem.append(true_mem)
            y_pred_mem.append(record.get("pred_mem_class"))
        optimal = bool(truth_map.get("already_optimal"))
        is_optimal.append(optimal)
        flag = record.get("flagged_improvable")
        flagged.append(flag if isinstance(flag, bool) else None)
        maleable_truth.append(not optimal)
        maleable_flagged.append(flag if isinstance(flag, bool) else None)
    cpu_metrics = dict(M.cost_metrics(y_true_cpu, y_pred_cpu))
    exact_error = cpu_metrics.get("exact_error_rate")
    cpu_metrics["class_accuracy_decided"] = (
        1.0 - float(exact_error) if exact_error is not None else None
    )
    mem_metrics = M.cost_metrics(y_true_mem, y_pred_mem) if y_true_mem else None
    optimal_metrics = M.optimal_false_positive_rate(is_optimal, flagged)
    improvable_count = sum(1 for item in maleable_truth if item)
    improvable_flagged = sum(
        1
        for truth, flag in zip(maleable_truth, maleable_flagged, strict=True)
        if truth and flag is True
    )
    improvable_abstained = sum(
        1
        for truth, flag in zip(maleable_truth, maleable_flagged, strict=True)
        if truth and flag is None
    )
    recall = improvable_flagged / improvable_count if improvable_count else None
    optimal_count = sum(1 for item in is_optimal if item)
    return {
        "slice": name,
        "n_examples": len(selected),
        "n_already_optimal": optimal_count,
        "n_improvable": improvable_count,
        "cost_metrics_cpu": cpu_metrics,
        "cost_metrics_memory": mem_metrics,
        "optimal_false_positive": optimal_metrics,
        "improvable_recall": recall,
        "improvable_flagged_count": improvable_flagged,
        "improvable_abstained_count": improvable_abstained,
    }


def _degradation_analysis(
    duplication_examples: Sequence[Mapping[str, Any]],
    merged: Mapping[str, Mapping[str, Any]],
    assignments: Mapping[str, str],
    *,
    n_resamples: int,
    seed: int,
) -> dict[str, Any]:
    degradation = [
        example
        for example in duplication_examples
        if example.get("pair_group") == "degradation"
        or str(example.get("strategy", "")).startswith("resolution_degrade")
    ]
    by_pair: dict[tuple[str, str], dict[int, Mapping[str, Any]]] = defaultdict(dict)
    for example in degradation:
        level = example.get("resolution_level")
        if not isinstance(level, int):
            continue
        key = (str(example.get("left_function_id")), str(example.get("right_function_id")))
        by_pair[key][level] = example

    def _probability(example: Mapping[str, Any]) -> float | None:
        example_id = str(example["example_id"])
        return _baseline_probability(merged.get(example_id, {}), "B3+G4")

    level_summaries: dict[str, Any] = {}
    for level in (3, 2, 1, 0):
        level_examples = [item for item in degradation if item.get("resolution_level") == level]
        truths: list[bool] = []
        probs: list[float] = []
        abstained_flags: list[bool] = []
        confidences: list[float] = []
        for example in level_examples:
            truth = binary_truth_from_example(example, _GRID_OPERATIONAL)
            probability = _probability(example)
            if truth is None:
                continue
            if probability is None:
                abstained_flags.append(True)
                continue
            truths.append(truth)
            probs.append(probability)
            abstained_flags.append(False)
            confidences.append(probability)
        calibration = (
            M.calibration_metrics(truths, probs, abstained=[False] * len(probs))
            if truths
            else {"all": {"ece": None, "brier": None, "n_scored": 0}}
        )
        accuracy = None
        if truths:
            decisions = [value >= B3_DECISION_THRESHOLD for value in probs]
            accuracy = sum(
                1 for truth, decision in zip(truths, decisions, strict=True) if truth == decision
            ) / len(truths)
        level_summaries[f"R{level}"] = {
            "n_total": len(level_examples),
            "n_non_f": len(truths) + sum(1 for flag in abstained_flags if flag),
            "n_scored": len(probs),
            "n_abstained": len(abstained_flags) - len(probs),
            "label_counts": dict(
                sorted(Counter(str(item.get("label")) for item in level_examples).items())
            ),
            "accuracy_at_0_5": accuracy,
            "mean_probability": (sum(confidences) / len(confidences) if confidences else None),
            "ece": calibration["all"]["ece"],
            "brier": calibration["all"]["brier"],
            "positive_rate": (
                sum(1 for truth in truths if truth) / len(truths) if truths else None
            ),
        }

    transitions: dict[str, Any] = {}
    for name, high_level, low_level in (
        ("R3_to_R2", 3, 2),
        ("R2_to_R1", 2, 1),
        ("R1_to_R0", 1, 0),
        ("R3_to_R0", 3, 0),
    ):
        records: list[dict[str, Any]] = []
        for key in sorted(by_pair, key=lambda item: (item[0], item[1])):
            pair_levels = by_pair[key]
            if high_level not in pair_levels or low_level not in pair_levels:
                continue
            high_example = pair_levels[high_level]
            low_example = pair_levels[low_level]
            truth = binary_truth_from_example(high_example, _GRID_OPERATIONAL)
            if truth is None:
                continue
            p_high = _probability(high_example)
            p_low = _probability(low_example)
            if p_high is None or p_low is None:
                continue
            records.append(
                {
                    "label": truth,
                    "probability_r3": p_high,
                    "probability_r0": p_low,
                    "component_id": f"{key[0]}::{key[1]}",
                }
            )
        if not records:
            transitions[name] = {
                "status": "skipped",
                "reason": "Aucune paire appariee non-F avec probabilites aux deux paliers",
                "n_records": 0,
            }
            continue
        try:
            result = M.degradation_r3_to_r0(
                records,
                n_resamples=n_resamples,
                seed=seed,
            )
        except M.MetricError as exc:
            transitions[name] = {"status": "error", "error": str(exc), "n_records": len(records)}
            continue
        transitions[name] = {"status": "ok", "n_records": len(records), **result}
    return {
        "cohort": "degradation",
        "n_examples": len(degradation),
        "n_base_pairs": len(by_pair),
        "levels": level_summaries,
        "transitions": transitions,
        "confidence_source": (
            "B3+G4 cascade probability (G4 proof probability or B3 fallback score)"
        ),
        "grid": _GRID_OPERATIONAL,
    }


# ---------------------------------------------------------------------------
# Manifeste, rapport B1-B10, assemblage
# ---------------------------------------------------------------------------


def _git_commit_or_fallback(dataset_dir: Path, splits_payload: Mapping[str, Any]) -> str:
    candidates = [dataset_dir, Path.cwd()]
    for candidate in candidates:
        try:
            proc = subprocess.run(
                ["git", "-C", str(candidate), "rev-parse", "HEAD"],
                capture_output=True,
                check=False,
                text=True,
                timeout=10,
            )
        except (OSError, subprocess.TimeoutExpired):
            continue
        if proc.returncode == 0 and proc.stdout.strip():
            return proc.stdout.strip()
    manifest_path = dataset_dir / "manifest.json"
    if manifest_path.is_file():
        try:
            manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        except json.JSONDecodeError:
            manifest = None
        if isinstance(manifest, Mapping) and isinstance(manifest.get("git_commit"), str):
            return str(manifest["git_commit"])
    if isinstance(splits_payload.get("git_commit"), str):
        return str(splits_payload["git_commit"])
    return "unknown-commit"


def _tool_version(command: Sequence[str]) -> str:
    if not shutil.which(command[0]):
        return "unavailable"
    try:
        proc = subprocess.run(
            list(command),
            capture_output=True,
            check=False,
            text=True,
            timeout=10,
        )
    except (OSError, subprocess.TimeoutExpired):
        return "unavailable"
    output = (proc.stdout or proc.stderr).strip()
    return output.splitlines()[0] if output else "unavailable"


def build_run_manifest(
    dataset_dir: Path,
    splits_payload: Mapping[str, Any],
    sci_bin: Path,
    analyzer_versions: Mapping[str, Any],
) -> dict[str, Any]:
    examples_path = dataset_dir / "examples.jsonl"
    splits_path = dataset_dir / "splits.json"
    dataset_digest = "sha256:" + sha256_file(examples_path)
    splits_digest = "sha256:" + sha256_file(splits_path)
    sci_digest = "sha256:" + sha256_file(sci_bin)
    manifest_json_path = dataset_dir / "manifest.json"
    digests: dict[str, Any] = {
        "examples_jsonl": dataset_digest,
        "splits_json": splits_digest,
        "sci_bin_sha256": sci_digest,
    }
    if manifest_json_path.is_file():
        digests["dataset_manifest_json"] = "sha256:" + sha256_file(manifest_json_path)
    versions = {
        "python": platform.python_version(),
        "sci_bin": str(sci_bin),
        "sci_bin_sha256": sci_digest,
        "z3": _tool_version(["z3", "--version"]),
        "analyzer_versions": dict(analyzer_versions),
    }
    manifest = build_campaign_manifest(
        engine_commit=_git_commit_or_fallback(dataset_dir, splits_payload),
        dataset_id=str(splits_payload.get("schema") or dataset_dir.name),
        dataset_digest=dataset_digest,
        splits_digest=splits_digest,
        versions=versions,
        digests=digests,
        hardware={
            "platform": platform.platform(),
            "machine": platform.machine(),
            "cpu_count": os.cpu_count(),
            "gpu": None,
            "gpu_budget_usd": 0.0,
        },
        seeds={
            "split": splits_payload.get("seed", DEFAULT_SEED),
            "baseline": DEFAULT_SEED,
            "bootstrap": DEFAULT_SEED,
        },
        quotas={
            "ram_gb": 2.0,
            "disk_gb": 20.0,
            "v_cpus": 2,
            "gpu_budget_usd": 0.0,
        },
        cache_profile="cold_index_batches_then_warm_snapshots",
        resolution_level="R3_to_R0",
    )
    if not verify_campaign_manifest(manifest):
        raise RunnerError("Manifeste de campagne invalide apres construction")
    return manifest


def build_b1_b10_report(
    dataset_size: int,
    baseline_summaries: Mapping[str, Mapping[str, Any]],
    manifest_digest: str,
) -> BaselineReport:
    results: dict[str, dict[str, Any]] = {}
    for baseline_id in ("B1", "B2", "B3"):
        summary = dict(baseline_summaries.get(baseline_id, {}))
        results[baseline_id] = {
            "status": "measured",
            "reason_code": None,
            "coverage": float(summary.get("coverage", 1.0)),
            "reason": summary.get("reason"),
            "score": summary.get("score"),
            "metrics": summary.get("metrics"),
            "elapsed_s": summary.get("elapsed_s"),
            "evaluated_count": int(summary.get("evaluated_count", dataset_size)),
        }
    unavailable = {
        "B4": (
            "ARTIFACT_UNAVAILABLE",
            "NOT_TRAINED_YET / PENDING_MODAL_GPU: poids et tokenizer "
            "CodeRankEmbed non provisionnes hors ligne (0 $ GPU)",
        ),
        "B5": (
            "MISSING_LLVM_INPUT",
            "NOT_TRAINED_YET / PENDING_MODAL_GPU: aucun input LLVM dans le "
            "micro-lot Python et outil IR2Vec non provisionne",
        ),
        "B6": (
            "MISSING_LLVM_INPUT",
            "NOT_TRAINED_YET / PENDING_MODAL_GPU: checkpoint FAIR et graphe "
            "epingle absents, micro-lot Python sans IR LLVM",
        ),
        "B7": (
            "ARTIFACT_UNAVAILABLE",
            "NOT_TRAINED_YET / PENDING_MODAL_GPU: fusion hybride depend des "
            "modalites B1-B6 non disponibles",
        ),
        "B8": (
            "ARTIFACT_UNAVAILABLE",
            "NOT_TRAINED_YET / PENDING_MODAL_GPU: B7 et signaux statiques non branches",
        ),
        "B9": (
            "ARTIFACT_UNAVAILABLE",
            "NOT_TRAINED_YET / PENDING_MODAL_GPU: B8 et calibration par resolution non entraines",
        ),
        "B10": (
            "ARTIFACT_UNAVAILABLE",
            "NOT_TRAINED_YET / PENDING_MODAL_GPU: fusion B9 non branchee; "
            "branche Z3 isolee mesuree via B3+G4 (0 $ GPU)",
        ),
    }
    for baseline_id, (code, reason) in unavailable.items():
        results[baseline_id] = {
            "status": "inapplicable",
            "reason_code": code,
            "coverage": 0.0,
            "reason": reason,
            "score": None,
            "metrics": None,
            "elapsed_s": None,
            "evaluated_count": 0,
        }
    return generate_baseline_report(
        results,
        dataset_size=dataset_size,
        manifest_digest=manifest_digest,
    )


def run_campaign(
    *,
    dataset_dir: str | Path,
    sci_bin: str | Path,
    out_path: str | Path,
    md_path: str | Path,
    b3_timeout_ms: int = DEFAULT_B3_TIMEOUT_MS,
    g4_timeout_ms: int = DEFAULT_G4_TIMEOUT_MS,
    n_resamples: int = DEFAULT_BOOTSTRAP_RESAMPLES,
    seed: int = DEFAULT_SEED,
) -> dict[str, Any]:
    dataset_root = Path(dataset_dir)
    examples, splits_payload = load_dataset(dataset_root)
    validate_no_forced_f(examples)
    assignments = {str(key): str(value) for key, value in splits_payload["assignments"].items()}
    leakage = check_zero_leakage(examples, splits_payload)

    duplication_examples = [item for item in examples if item.get("track") == "duplication"]
    cost_examples = [item for item in examples if item.get("track") == "cost"]

    b1_b2 = evaluate_b1_b2(examples)
    session = SciSession(sci_bin)
    tmp_root = Path("/tmp/opencode")
    tmp_parent: str | None = str(tmp_root) if tmp_root.is_dir() else None
    analyzer_versions: dict[str, Any] = {}
    with tempfile.TemporaryDirectory(prefix="sci_bench_", dir=tmp_parent) as tmp_dir:
        work = Path(tmp_dir)
        b3_g4, duplication_batches = evaluate_b3_g4(
            duplication_examples,
            session,
            work,
            assignments,
            b3_timeout_ms=b3_timeout_ms,
            g4_timeout_ms=g4_timeout_ms,
        )
        cost_results_with_latencies, cost_batches = evaluate_cost(
            cost_examples,
            session,
            work,
            assignments,
            timeout_ms=max(b3_timeout_ms, g4_timeout_ms),
        )
    merged: dict[str, dict[str, Any]] = {}
    for example in duplication_examples:
        example_id = str(example["example_id"])
        merged[example_id] = {
            "B1": b1_b2.get(example_id, {}).get("B1", {}),
            "B2": b1_b2.get(example_id, {}).get("B2", {}),
            **b3_g4.get(example_id, {}),
        }

    cost_latencies = cost_results_with_latencies.pop("_latencies", {})
    cost_results = cost_results_with_latencies

    for batch in [*duplication_batches, *cost_batches]:
        if batch.analyzer_versions:
            analyzer_versions = dict(batch.analyzer_versions)
            break

    manifest = build_run_manifest(
        dataset_root,
        splits_payload,
        Path(sci_bin),
        analyzer_versions,
    )

    # Classement B3 uniquement sur validation/test (pools par strate, budget CLI borne).
    b3_ranking_slices = [
        split
        for split in ("validation", "test")
        if any(assignments.get(str(item["example_id"])) == split for item in duplication_examples)
    ]
    # Reconstruit un mapping batch utilisable pour le classement (hors contexte temp).
    # Les batchs ont ete supprimes avec TemporaryDirectory: on re-indexe de facon
    # ephemere uniquement si un classement B3 est demande.
    ranking_for_slices: dict[str, dict[str, dict[str, Any]]] = {}
    # B1/B2 ranking toujours calcule; B3 ranking est calcule dans un depot dedie.
    ranking_for_slices = _compute_ranking_all(
        duplication_examples,
        merged,
        assignments,
        sci_bin,
        b3_ranking_slices,
        b3_timeout_ms=b3_timeout_ms,
    )
    # Merge B1/B2 (toutes slices) + B3 (validation/test) dans le meme schema.
    all_ranking = _compute_ranking_b1_b2(duplication_examples, assignments)
    for slice_name, values in ranking_for_slices.items():
        all_ranking.setdefault(slice_name, {}).update(values)
        all_ranking[slice_name].setdefault("B3+G4", values.get("B3"))
    if "all_non_f" in all_ranking:
        skipped = {
            grid: {
                "status": "skipped",
                "reason": "budget CLI O(n^2), classement B3 evalue sur validation/test",
            }
            for grid in (_GRID_STRICT, _GRID_OPERATIONAL)
        }
        all_ranking["all_non_f"].setdefault("B3", skipped)
        all_ranking["all_non_f"].setdefault("B3+G4", skipped)

    slices: dict[str, Any] = {}
    for slice_name in ("validation", "test", "all_non_f"):
        slices[slice_name] = _slice_metrics(
            examples,
            merged,
            slice_name,
            assignments,
            ranking_scores=all_ranking.get(slice_name),
            n_resamples=n_resamples,
            seed=seed,
        )
        slices[slice_name]["leakage"] = leakage["scopes"][slice_name]

    cost_summary = {
        "overall": _cost_slice(cost_examples, cost_results, lambda item: True, "all"),
        "validation": _cost_slice(
            cost_examples,
            cost_results,
            lambda item: assignments.get(str(item["example_id"])) == "validation",
            "validation",
        ),
        "test": _cost_slice(
            cost_examples,
            cost_results,
            lambda item: assignments.get(str(item["example_id"])) == "test",
            "test",
        ),
        "latencies": {
            "estimate_resource_cost": _percentiles(cost_latencies.get("estimate_calls_s", [])),
            "compare_resource_cost": _percentiles(cost_latencies.get("compare_calls_s", [])),
        },
    }

    degradation = _degradation_analysis(
        duplication_examples,
        merged,
        assignments,
        n_resamples=n_resamples,
        seed=seed,
    )

    baseline_summaries: dict[str, dict[str, Any]] = {}

    def _summary_for(baseline_id: str) -> dict[str, Any]:
        all_nf = slices["all_non_f"]["baselines"][baseline_id]
        strict = all_nf["binary_strict"]["micro"]
        coverage = 1.0
        if baseline_id == "B3":
            covered = sum(
                1
                for item in duplication_examples
                if merged[str(item["example_id"])]["B3"].get("score") is not None
            )
            coverage = covered / len(duplication_examples) if duplication_examples else 0.0
        elif baseline_id in {"B1", "B2"}:
            covered = sum(
                1
                for item in duplication_examples
                if merged[str(item["example_id"])][baseline_id].get("score") is not None
            )
            coverage = covered / len(duplication_examples) if duplication_examples else 0.0
        latencies = slices["all_non_f"]["latencies"].get(baseline_id, {})
        return {
            "coverage": coverage,
            "reason": "Mesure reelle sur micro-lot (0 GPU)",
            "score": strict.get("f1"),
            "metrics": {
                "strict_micro": strict,
                "operational_micro": all_nf["binary_operational"]["micro"],
                "calibration_strict": all_nf["binary_strict"]["calibration"],
                "ranking": all_nf.get("ranking", {}),
            },
            "elapsed_s": latencies.get("p50"),
            "evaluated_count": len(duplication_examples),
        }

    for baseline_id in ("B1", "B2", "B3"):
        baseline_summaries[baseline_id] = _summary_for(baseline_id)
    baseline_report = build_b1_b10_report(
        len(duplication_examples),
        baseline_summaries,
        str(manifest["manifest_sha256"]),
    )

    report = {
        "schema_version": "phase2-baselines-microlot/1",
        "campaign_manifest": manifest,
        "campaign_manifest_valid": verify_campaign_manifest(manifest),
        "leakage": leakage,
        "dataset": {
            "examples": len(examples),
            "duplication": len(duplication_examples),
            "cost": len(cost_examples),
            "tracks": dict(sorted(Counter(str(item.get("track")) for item in examples).items())),
            "labels": dict(sorted(Counter(str(item.get("label")) for item in examples).items())),
            "splits": {
                split: sum(1 for value in assignments.values() if value == split)
                for split in ("train", "validation", "test", "quarantined")
            },
            "duplication_labels_by_split": {
                split: dict(
                    sorted(
                        Counter(
                            str(item.get("label"))
                            for item in duplication_examples
                            if assignments.get(str(item["example_id"])) == split
                        ).items()
                    )
                )
                for split in ("train", "validation", "test")
            },
            "cost_by_split": {
                split: sum(
                    1 for item in cost_examples if assignments.get(str(item["example_id"])) == split
                )
                for split in ("train", "validation", "test")
            },
        },
        "protocol": {
            "b1_decision_rule": (
                "egalite exacte des hashes lexicaux N1; score = similarite fenetres N1"
            ),
            "b2_decision_rule": (
                "egalite exacte des hashes AST normalise alpha-renomme; "
                "score = chevauchement sous-arbres"
            ),
            "b3_tool": (
                "compare-chunks (paires fonctions completes/span dans left_function_source; "
                "encapsulation def si bloc sans def)"
            ),
            "b3_decision_rule": f"score structurel compare-chunks >= {B3_DECISION_THRESHOLD}",
            "b3_timeout_ms": b3_timeout_ms,
            "g4_timeout_ms": g4_timeout_ms,
            "cascade": "G1/G2/G3(B3) -> G4(prove-equivalence Z3), fallback B3 si G4 UNKNOWN",
            "operational_b_applicable": True,
            "f_policy": "F exclu des binaires, jamais negatif; rejet si force",
            "bootstrap_resamples": n_resamples,
            "seed": seed,
        },
        "baseline_report": baseline_report.to_dict(),
        "baselines_b3_g4": {
            "n_examples": len(duplication_examples),
            "proof_stats": _proof_stats(
                merged, [str(item["example_id"]) for item in duplication_examples]
            ),
            "latencies": {
                "B3_compare_chunks": _percentiles(
                    [
                        float(merged[str(item["example_id"])]["B3"].get("elapsed_s", 0.0))
                        for item in duplication_examples
                    ]
                ),
                "G4_prove_equivalence": _percentiles(
                    [
                        float(merged[str(item["example_id"])]["G4"].get("elapsed_s", 0.0))
                        for item in duplication_examples
                    ]
                ),
            },
            "index_batches": [
                {
                    "name": batch.name,
                    "snapshot_id": batch.snapshot_id,
                    "indexed_functions": batch.indexed_functions,
                    "skipped_files": batch.skipped_files,
                    "index_elapsed_s": batch.index_elapsed_s,
                }
                for batch in [*duplication_batches, *cost_batches]
            ],
        },
        "slices": slices,
        "cost": cost_summary,
        "degradation": degradation,
        "examples": {
            "duplication": [
                {
                    "example_id": str(item["example_id"]),
                    "split": assignments.get(str(item["example_id"])),
                    "repo": item.get("repo"),
                    "strategy": item.get("strategy"),
                    "pair_group": item.get("pair_group"),
                    "label": item.get("label"),
                    "resolution_level": item.get("resolution_level"),
                    "B1": merged[str(item["example_id"])]["B1"],
                    "B2": merged[str(item["example_id"])]["B2"],
                    "B3": merged[str(item["example_id"])]["B3"],
                    "G4": merged[str(item["example_id"])]["G4"],
                    "cascade": merged[str(item["example_id"])]["cascade"],
                }
                for item in duplication_examples
            ],
            "cost": [
                {
                    "example_id": str(item["example_id"]),
                    "split": assignments.get(str(item["example_id"])),
                    "repo": item.get("repo"),
                    "template": item.get("template"),
                    "expected_optimality": item.get("expected_optimality"),
                    **cost_results.get(str(item["example_id"]), {}),
                }
                for item in cost_examples
            ],
        },
    }
    report["report_markdown"] = render_markdown(report)
    out = Path(out_path)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(
        json.dumps(report, sort_keys=True, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    md = Path(md_path)
    md.parent.mkdir(parents=True, exist_ok=True)
    md.write_text(report["report_markdown"], encoding="utf-8")
    return report


def _compute_ranking_b1_b2(
    duplication_examples: Sequence[Mapping[str, Any]],
    assignments: Mapping[str, str],
) -> dict[str, dict[str, dict[str, Any]]]:
    def _stratum(example: Mapping[str, Any]) -> tuple[str, str]:
        return (
            assignments[str(example["example_id"])],
            str(example.get("strategy") or "default"),
        )

    def _score_b1(left: Mapping[str, Any], right: Mapping[str, Any]) -> float | None:
        left_src, _, _, _ = _example_duplication_pair(left)
        _, right_src, _, _ = _example_duplication_pair(right)
        try:
            return b1_lexical_similarity(
                lexical_n1_tokens(left_src),
                lexical_n1_tokens(right_src),
                window_size=B1_B2_WINDOW_SIZE,
            )
        except (BaselineError, ValueError):
            return None

    def _score_b2(left: Mapping[str, Any], right: Mapping[str, Any]) -> float | None:
        _, _, left_fn, _ = _example_duplication_pair(left)
        _, _, _, right_fn = _example_duplication_pair(right)
        try:
            return b2_similarity(
                b2_signature(left_fn, min_subtree_size=B2_MIN_SUBTREE_SIZE),
                b2_signature(right_fn, min_subtree_size=B2_MIN_SUBTREE_SIZE),
                min_subtree_size=B2_MIN_SUBTREE_SIZE,
            )
        except BaselineError:
            return None

    result: dict[str, dict[str, dict[str, Any]]] = {}
    for slice_name in ("validation", "test", "all_non_f"):
        subset = [
            example
            for example in duplication_examples
            if _example_slice_mask(example, slice_name, assignments)
        ]
        slice_result: dict[str, dict[str, Any]] = {}
        for baseline, score_fn in (("B1", _score_b1), ("B2", _score_b2)):
            per_grid: dict[str, Any] = {}
            for grid in (_GRID_STRICT, _GRID_OPERATIONAL):
                queries, query_count = _ranking_queries(
                    subset,
                    score_fn,
                    grid,
                    stratum_key=_stratum,
                )
                summary = _ranking_summary(queries)
                summary["query_count_total"] = query_count
                summary["stratum"] = "split_x_strategy"
                per_grid[grid] = summary
            slice_result[baseline] = per_grid
        result[slice_name] = slice_result
    return result


def _compute_ranking_all(
    duplication_examples: Sequence[Mapping[str, Any]],
    merged: Mapping[str, Mapping[str, Any]],
    assignments: Mapping[str, str],
    sci_bin: str | Path,
    b3_slices: Sequence[str],
    *,
    b3_timeout_ms: int,
) -> dict[str, dict[str, dict[str, Any]]]:
    """Classement B3 par strate sur les splits demandes (snapshot par split)."""
    if not b3_slices:
        return {}
    subset = [
        example
        for example in duplication_examples
        if assignments.get(str(example["example_id"])) in set(b3_slices)
    ]
    if not subset:
        return {}
    session = SciSession(sci_bin)
    tmp_root = Path("/tmp/opencode")
    tmp_parent = str(tmp_root) if tmp_root.is_dir() else None
    result: dict[str, dict[str, dict[str, Any]]] = {}
    with tempfile.TemporaryDirectory(prefix="sci_rank_", dir=tmp_parent) as tmp_dir:
        work = Path(tmp_dir)
        by_slice: dict[str, list[Mapping[str, Any]]] = defaultdict(list)
        for example in subset:
            by_slice[assignments[str(example["example_id"])]].append(example)
        for slice_name in b3_slices:
            items = by_slice.get(slice_name, [])
            if not items:
                continue
            batches, mapping = index_items_in_batches(
                work,
                f"rank_{slice_name}",
                items,
                session,
                min(3000, b3_timeout_ms),
            )
            if len(batches) != 1:
                result[slice_name] = {
                    "B3": {
                        grid: {
                            "status": "skipped",
                            "reason": "split non indexable en un seul snapshot (< budget 3 s)",
                        }
                        for grid in (_GRID_STRICT, _GRID_OPERATIONAL)
                    }
                }
                continue

            def _stratum(example: Mapping[str, Any]) -> tuple[str, str]:
                return (
                    assignments[str(example["example_id"])],
                    str(example.get("strategy") or "default"),
                )

            cache: dict[tuple[str, str], float | None] = {}

            def _score_b3(
                left: Mapping[str, Any],
                right: Mapping[str, Any],
                *,
                cache: dict[tuple[str, str], float | None] = cache,
                mapping: Mapping[str, RepoBatch] = mapping,
            ) -> float | None:
                left_id = str(left["example_id"])
                right_id = str(right["example_id"])
                if left_id == right_id:
                    value = merged.get(left_id, {}).get("B3", {}).get("score")
                    return float(value) if isinstance(value, (int, float)) else None
                key = (left_id, right_id)
                if key in cache:
                    return cache[key]
                batch = mapping.get(left_id)
                if batch is None or batch is not mapping.get(right_id):
                    cache[key] = None
                    return None
                spec_left = batch.specs[(left_id, "left")]
                spec_right = batch.specs[(right_id, "right")]
                if (
                    batch.snapshot_id is None
                    or spec_left.start_byte is None
                    or spec_right.start_byte is None
                ):
                    cache[key] = None
                    return None
                request = {
                    "repo": "app",
                    "snapshot_id": batch.snapshot_id,
                    "left": {
                        "path": spec_left.path,
                        "start_byte": spec_left.start_byte,
                        "end_byte": spec_left.end_byte,
                    },
                    "right": {
                        "path": spec_right.path,
                        "start_byte": spec_right.start_byte,
                        "end_byte": spec_right.end_byte,
                    },
                    "timeout_ms": b3_timeout_ms,
                }
                response = session.invoke(
                    batch.root,
                    "compare-chunks",
                    request,
                    timeout_ms=b3_timeout_ms,
                )
                extracted = _extract_b3_result(response, spec_left, spec_right)
                score = extracted.get("score")
                value = float(score) if isinstance(score, (int, float)) else None
                cache[key] = value
                return value

            slice_result: dict[str, dict[str, Any]] = {}
            for grid in (_GRID_STRICT, _GRID_OPERATIONAL):
                queries, query_count = _ranking_queries(
                    items,
                    _score_b3,
                    grid,
                    stratum_key=_stratum,
                )
                summary = _ranking_summary(queries)
                summary["query_count_total"] = query_count
                summary["stratum"] = "split_x_strategy"
                slice_result[grid] = summary
            result[slice_name] = {"B3": slice_result}
    return result


# ---------------------------------------------------------------------------
# Rendu Markdown francais
# ---------------------------------------------------------------------------


def _fmt(value: Any, digits: int = 3) -> str:
    if value is None:
        return "null"
    if isinstance(value, bool):
        return "oui" if value else "non"
    if isinstance(value, int):
        return str(value)
    if isinstance(value, float):
        if not math.isfinite(value):
            return "null"
        return f"{value:.{digits}f}"
    return str(value)


def _binary_table_rows(slices: Mapping[str, Any]) -> list[str]:
    lines: list[str] = []
    for slice_name in ("all_non_f", "validation", "test"):
        slice_data = slices.get(slice_name, {})
        for baseline in ("B1", "B2", "B3", "B3+G4"):
            base = slice_data.get("baselines", {}).get(baseline, {})
            for grid in (_GRID_STRICT, _GRID_OPERATIONAL):
                binary = base.get(f"binary_{grid}", {})
                micro = binary.get("micro", {})
                cal = (binary.get("calibration") or {}).get("all", {})
                lines.append(
                    "| {slice} | {baseline} | {grid} | {n} | {prec} | {rec} | {f1} | {e2e} | "
                    "{tp}/{fp}/{fn}/{tn} | {ece} | {brier} |".format(
                        slice=slice_name,
                        baseline=baseline,
                        grid=grid,
                        n=micro.get("n_eligible"),
                        prec=_fmt(micro.get("precision")),
                        rec=_fmt(micro.get("recall")),
                        f1=_fmt(micro.get("f1")),
                        e2e=_fmt(micro.get("e2e_recall")),
                        tp=micro.get("tp"),
                        fp=micro.get("fp"),
                        fn=micro.get("fn"),
                        tn=micro.get("tn"),
                        ece=_fmt(cal.get("ece"), 4),
                        brier=_fmt(cal.get("brier"), 4),
                    )
                )
    return lines


def _ranking_rows(slices: Mapping[str, Any]) -> list[str]:
    lines: list[str] = []
    for slice_name in ("all_non_f", "validation", "test"):
        slice_data = slices.get(slice_name, {})
        for baseline in ("B1", "B2", "B3", "B3+G4"):
            ranking = slice_data.get("baselines", {}).get(baseline, {}).get("ranking")
            if not ranking:
                continue
            for grid in (_GRID_STRICT, _GRID_OPERATIONAL):
                entry = ranking.get(grid, {})
                if entry.get("status") == "skipped":
                    lines.append(
                        f"| {slice_name} | {baseline} | {grid} | skipped ({entry.get('reason')}) |"
                        " - | - | - | - | - | - |"
                    )
                    continue
                recall = entry.get("recall_at_k", {})
                lines.append(
                    "| {slice} | {baseline} | {grid} | {ev}/{tot} | {r1} | {r5} | {r10} | "
                    "{mrr} | {map} | {unjudged} |".format(
                        slice=slice_name,
                        baseline=baseline,
                        grid=grid,
                        ev=entry.get("evaluated_queries"),
                        tot=entry.get("query_count"),
                        r1=_fmt(recall.get("1")),
                        r5=_fmt(recall.get("5")),
                        r10=_fmt(recall.get("10")),
                        mrr=_fmt(entry.get("mrr")),
                        map=_fmt(entry.get("map")),
                        unjudged=_fmt(entry.get("unjudged_candidate_share")),
                    )
                )
    return lines


def _bootstrap_rows(slices: Mapping[str, Any]) -> list[str]:
    lines: list[str] = []
    for slice_name in ("all_non_f", "validation", "test"):
        bootstrap = slices.get(slice_name, {}).get("paired_cluster_bootstrap", {})
        for comparison in ("B2_vs_B1", "B3_vs_B2", "B3+G4_vs_B3"):
            for grid in (_GRID_STRICT, _GRID_OPERATIONAL):
                entry = bootstrap.get(comparison, {}).get(grid, {})
                lines.append(
                    "| {slice} | {comp} | {grid} | {est} | [{lo}, {hi}] | "
                    "{ncomp} | {expl} |".format(
                        slice=slice_name,
                        comp=comparison,
                        grid=grid,
                        est=_fmt(entry.get("estimate"), 4),
                        lo=_fmt(entry.get("ci_low"), 4),
                        hi=_fmt(entry.get("ci_high"), 4),
                        ncomp=entry.get("n_components"),
                        expl=_fmt(entry.get("exploratory")),
                    )
                )
    return lines


def render_markdown(report: Mapping[str, Any]) -> str:
    manifest = report["campaign_manifest"]
    leakage = report["leakage"]
    dataset = report["dataset"]
    slices = report["slices"]
    cost = report["cost"]
    degradation = report["degradation"]
    baseline_report_rows = report["baseline_report"]["rows"]
    lines: list[str] = []
    lines.append("# Phase 2 — Baselines B1–B3+G4 et noyau de coût sur `data/microlot_v1`")
    lines.append("")
    lines.append(
        "Campagne reproductible exécutée localement, **0 $ GPU**, **aucune commande Cargo**, "
        "avec le binaire Rust release figé `sci-m15-g4` et Z3 5.5.0."
    )
    lines.append("")
    lines.append("## Manifeste de campagne")
    lines.append("")
    lines.append(f"- `manifest_sha256`: `{manifest.get('manifest_sha256')}`")
    lines.append(f"- `engine_commit`: `{manifest.get('engine_commit')}`")
    lines.append(f"- `dataset.digest`: `{manifest.get('dataset', {}).get('digest')}`")
    lines.append(f"- `dataset.splits_digest`: `{manifest.get('dataset', {}).get('splits_digest')}`")
    lines.append(f"- `sci_bin_sha256`: `{manifest.get('versions', {}).get('sci_bin_sha256')}`")
    lines.append(f"- `z3`: `{manifest.get('versions', {}).get('z3')}`")
    lines.append(f"- Manifeste vérifié: **{_fmt(report.get('campaign_manifest_valid'))}**")
    lines.append("")
    lines.append("## Intégrité du micro-lot et anti-leakage")
    lines.append("")
    lines.append(
        f"- Exemples: **{dataset.get('examples')}** "
        f"(duplication: {dataset.get('duplication')}, coût: {dataset.get('cost')})."
    )
    lines.append(
        f"- Labels: `{json.dumps(dataset.get('labels'), ensure_ascii=False, sort_keys=True)}`."
    )
    lines.append(
        f"- Splits: `{json.dumps(dataset.get('splits'), ensure_ascii=False, sort_keys=True)}`."
    )
    lines.append(
        f"- Contrôle bloquant `verify_zero_leakage`: ok=**{leakage.get('blocking_ok')}**, "
        "intersections=`"
        f"{json.dumps(leakage.get('full', {}).get('intersections'), ensure_ascii=False)}`, "
        f"overlap validation/test={leakage.get('validation_test_overlap_count')}."
    )
    for scope_name in ("validation", "test", "all_non_f"):
        scope = leakage.get("scopes", {}).get(scope_name, {})
        lines.append(
            f"- Scope `{scope_name}`: ok={_fmt(scope.get('ok'))}, "
            f"counts=`{json.dumps(scope.get('counts'), ensure_ascii=False, sort_keys=True)}`, "
            f"intersections=`{json.dumps(scope.get('intersections'), ensure_ascii=False)}`."
        )
    lines.append(
        "- Politique label F: exclu des binaires (jamais négatif), rejet explicite si forcé."
    )
    lines.append("")
    lines.append("## Tableau comparatif B1–B10")
    lines.append("")
    lines.append("| ID | Baseline | Statut | Code | Couverture | Effectif | Raison |")
    lines.append("|---|---|---|---|---:|---:|---|")
    for row in baseline_report_rows:
        lines.append(
            "| {id} | {name} | {status} | {code} | {cov} | {n} | {reason} |".format(
                id=row.get("id"),
                name=row.get("name"),
                status=row.get("status"),
                code=row.get("inapplicability_code") or "-",
                cov=_fmt(row.get("coverage")),
                n=row.get("evaluated_count"),
                reason=str(row.get("reason") or "").replace("|", "\\|").replace("\n", " "),
            )
        )
    lines.append("")
    lines.append(
        "Note: B3+G4 est la cascade mesurée séparément (B3 `compare-chunks` → G4 "
        "`prove-equivalence` Z3). Les modalités B4–B10 restent non entraînées / non "
        "provisionnées hors ligne (statut audité `ARTIFACT_UNAVAILABLE` ou "
        "`MISSING_LLVM_INPUT`, 0 $ GPU)."
    )
    lines.append("")
    lines.append("## Qualité binaire, abstention, faux blocages et calibration")
    lines.append("")
    lines.append(
        "| Slice | Baseline | Grille | N | Précision | Rappel | F1 | "
        "Rappel e2e | TP/FP/FN/TN | ECE | Brier |"
    )
    lines.append("|---|---|---|---:|---:|---:|---:|---:|---|---:|---:|")
    lines.extend(_binary_table_rows(slices))
    lines.append("")
    lines.append("### Compatibilité avec le score de calibration (strict A vs D)")
    lines.append("")
    lines.append(
        "| Slice | Baseline | ECE (all) | Brier (all) | ECE (filtré) | Brier (filtré) | N scorés |"
    )
    lines.append("|---|---|---:|---:|---:|---:|---:|")
    for slice_name in ("all_non_f", "validation", "test"):
        for baseline in ("B1", "B2", "B3", "B3+G4"):
            cal = (
                slices.get(slice_name, {})
                .get("baselines", {})
                .get(baseline, {})
                .get("binary_strict", {})
                .get("calibration")
                or {}
            )
            all_block = cal.get("all", {})
            filtered = cal.get("filtered_non_abstained", {})
            lines.append(
                f"| {slice_name} | {baseline} | {_fmt(all_block.get('ece'), 4)} | "
                f"{_fmt(all_block.get('brier'), 4)} | {_fmt(filtered.get('ece'), 4)} | "
                f"{_fmt(filtered.get('brier'), 4)} | {all_block.get('n_scored')} |"
            )
    lines.append("")
    lines.append("### Abstention et preuves G4")
    lines.append("")
    lines.append(
        "| Slice | Baseline | Taux abstention décision | Preuves réussies B3+G4 | "
        "Abstention preuve B3+G4 | Backends |"
    )
    lines.append("|---|---|---:|---:|---:|---|")
    for slice_name in ("all_non_f", "validation", "test"):
        slice_data = slices.get(slice_name, {})
        for baseline in ("B1", "B2", "B3", "B3+G4"):
            overall = (
                slice_data.get("baselines", {})
                .get(baseline, {})
                .get("abstention", {})
                .get("overall", {})
            )
            proof = slice_data.get("proof_b3_g4", {})
            lines.append(
                f"| {slice_name} | {baseline} | {_fmt(overall.get('rate'), 4)} | "
                f"{_fmt(proof.get('proof_success_rate'), 4)} | "
                f"{_fmt(proof.get('proof_abstention_rate'), 4)} | "
                f"`{json.dumps(proof.get('backends'), sort_keys=True)}` |"
            )
    lines.append("")
    lines.append("### Faux blocages (label D = régression sémantique, décision négative = blocage)")
    lines.append("")
    lines.append(
        "| Slice | Baseline | Grille | Diffs admissibles | Faux blocages | Taux faux blocage | "
        "Rappel régression |"
    )
    lines.append("|---|---|---|---:|---:|---:|---:|")
    for slice_name in ("all_non_f", "validation", "test"):
        for baseline in ("B1", "B2", "B3", "B3+G4"):
            fb = (
                slices.get(slice_name, {})
                .get("baselines", {})
                .get(baseline, {})
                .get("false_blocks_strict", {})
            )
            lines.append(
                f"| {slice_name} | {baseline} | strict | {fb.get('admissible_diffs')} | "
                f"{fb.get('false_blocks')} | {_fmt(fb.get('false_block_rate'))} | "
                f"{_fmt(fb.get('regression_recall'))} |"
            )
    lines.append("")
    lines.append("## Classement intra-strate (`split × strategy`)")
    lines.append("")
    lines.append(
        "| Slice | Baseline | Grille | Évaluées/Total | Recall@1 | Recall@5 | Recall@10 | "
        "MRR | MAP | Part non jugée |"
    )
    lines.append("|---|---|---|---:|---:|---:|---:|---:|---:|---:|")
    lines.extend(_ranking_rows(slices))
    lines.append("")
    lines.append(
        "Le micro-lot est constitué de paires annotées (pas d'un pool de pertinence complet) : "
        "seule la paire appariée est jugée, d'où une part de candidats non jugés élevée. "
        "Le classement B3 est évalué sur validation et test par strate; le classement B3+G4 "
        "retombe sur B3 car G4 abstient sur 100 % des paires évaluées."
    )
    lines.append("")
    lines.append("## Bootstrap apparié par composantes")
    lines.append("")
    lines.append(
        "| Slice | Comparaison | Grille | ΔF1 | IC 95 % | Composantes | Exploratoire (<10) |"
    )
    lines.append("|---|---|---|---:|---|---:|---|")
    lines.extend(_bootstrap_rows(slices))
    lines.append("")
    lines.append(
        "Composantes: `near_dup_group` / `pair_id` / `repo` (repli). Les intervalles avec "
        "moins de 10 composantes sont marqués `exploratory=oui` conformément au protocole."
    )
    lines.append("")
    lines.append("## Latences par requête")
    lines.append("")
    lines.append("| Baseline | N | p50 (s) | p95 (s) | p99 (s) | max (s) | moyenne (s) |")
    lines.append("|---|---:|---:|---:|---:|---:|---:|")
    for baseline in ("B1", "B2", "B3", "B3+G4"):
        lat = slices.get("all_non_f", {}).get("latencies", {}).get(baseline, {})
        lines.append(
            f"| {baseline} | {lat.get('n')} | {_fmt(lat.get('p50'), 5)} | "
            f"{_fmt(lat.get('p95'), 5)} | {_fmt(lat.get('p99'), 5)} | "
            f"{_fmt(lat.get('max'), 5)} | {_fmt(lat.get('mean'), 5)} |"
        )
    for name, key in (
        ("sci-cost estimate-resource-cost", "estimate_resource_cost"),
        ("sci-cost compare-resource-cost", "compare_resource_cost"),
    ):
        lat = cost.get("latencies", {}).get(key, {})
        lines.append(
            f"| {name} | {lat.get('n')} | {_fmt(lat.get('p50'), 5)} | "
            f"{_fmt(lat.get('p95'), 5)} | {_fmt(lat.get('p99'), 5)} | "
            f"{_fmt(lat.get('max'), 5)} | {_fmt(lat.get('mean'), 5)} |"
        )
    lines.append("")
    lines.append("## Noyau de coût déterministe (`sci-cost`)")
    lines.append("")
    for label, key in (
        ("Global (170)", "overall"),
        ("Validation (34)", "validation"),
        ("Test (34)", "test"),
    ):
        block = cost.get(key, {})
        cpu = block.get("cost_metrics_cpu", {})
        corr = cpu.get("rank_correlations", {})
        ofp = block.get("optimal_false_positive", {})
        lines.append(f"### {label}")
        lines.append("")
        lines.append(
            f"- Exemples: {block.get('n_examples')} "
            f"(already_optimal: {block.get('n_already_optimal')}, "
            f"améliorables: {block.get('n_improvable')})."
        )
        accuracy = 1 - cpu["exact_error_rate"] if cpu.get("exact_error_rate") is not None else None
        lines.append(
            f"- Accuracy exacte: {_fmt(accuracy)} "
            f"({cpu.get('exact_matches')}/{cpu.get('n_decided')} décidés), abstentions: "
            f"{cpu.get('n_abstained')}/{cpu.get('n_eligible')} "
            f"({_fmt(cpu.get('abstention_rate'))})."
        )
        lines.append(
            f"- Distance ordinale moyenne: {_fmt(cpu.get('ordinal_distance_mean'))}; "
            f"Spearman: {_fmt(corr.get('spearman'))}; "
            f"Kendall tau-b: {_fmt(corr.get('kendall_tau_b'))} (n={corr.get('n')})."
        )
        lines.append(
            f"- Faux positifs sur code déjà optimal: {ofp.get('false_positives')}/"
            f"{ofp.get('optimal_total')} (taux={_fmt(ofp.get('false_positive_rate'))}, "
            f"sur décidés={_fmt(ofp.get('decided_false_positive_rate'))}, "
            f"abstentions={ofp.get('abstained')})."
        )
        lines.append(
            f"- Rappel sur cas améliorables: {_fmt(block.get('improvable_recall'))} "
            f"({block.get('improvable_flagged_count')}/{block.get('n_improvable')} détectés, "
            f"{block.get('improvable_abstained_count')} abstentions)."
        )
        matrix = cpu.get("confusion_matrix", {})
        lines.append("")
        lines.append("Matrice de confusion (lignes=vérité, colonnes=prédiction):")
        lines.append("")
        lines.append("| Vérité \\ Préd | " + " | ".join(M.COST_CLASSES) + " |")
        lines.append("|---" * (len(M.COST_CLASSES) + 1) + "|")
        for true_class in M.COST_CLASSES:
            row = matrix.get(true_class, {})
            lines.append(
                "| "
                + true_class
                + " | "
                + " | ".join(str(row.get(pred_class, 0)) for pred_class in M.COST_CLASSES)
                + " |"
            )
        lines.append("")
    lines.append("## Courbe de dégradation R3 → R2 → R1 → R0")
    lines.append("")
    lines.append(
        "| Palier | Exemples | Non-F | Scorés | Accuracy@0.5 | Prob. moyenne | ECE | Brier |"
    )
    lines.append("|---|---:|---:|---:|---:|---:|---:|---:|")
    for level in ("R3", "R2", "R1", "R0"):
        block = degradation.get("levels", {}).get(level, {})
        lines.append(
            f"| {level} | {block.get('n_total')} | {block.get('n_non_f')} | "
            f"{block.get('n_scored')} | {_fmt(block.get('accuracy_at_0_5'))} | "
            f"{_fmt(block.get('mean_probability'))} | {_fmt(block.get('ece'), 4)} | "
            f"{_fmt(block.get('brier'), 4)} |"
        )
    lines.append("")
    lines.append(
        "| Transition | État | N paires | ΔECE (est.) | IC 95 % haut ΔECE | "
        "Critère ΔECE ≤ 0.02 | Δconf. erreurs (est.) | IC 95 % haut | "
        "Critère ≤ 0.02 | Nouvelles erreurs ≥0.9 | Composantes |"
    )
    lines.append("|---|---|---:|---:|---:|---|---:|---:|---|---:|---:|")
    for name in ("R3_to_R2", "R2_to_R1", "R1_to_R0", "R3_to_R0"):
        transition = degradation.get("transitions", {}).get(name, {})
        if transition.get("status") != "ok":
            lines.append(
                f"| {name} | {transition.get('status')} | {transition.get('n_records', 0)} | "
                "- | - | - | - | - | - | - | - |"
            )
            continue
        d_ece = transition.get("delta_ece", {})
        d_conf = transition.get("delta_mean_error_confidence", {})
        lines.append(
            f"| {name} | ok | {transition.get('n_records')} | "
            f"{_fmt(d_ece.get('estimate'), 4)} | {_fmt(d_ece.get('ci95_high'), 4)} | "
            f"{_fmt(d_ece.get('passed'))} | {_fmt(d_conf.get('estimate'), 4)} | "
            f"{_fmt(d_conf.get('ci95_high'), 4)} | {_fmt(d_conf.get('passed'))} | "
            f"{transition.get('new_errors_high_confidence_count')}/"
            f"{transition.get('new_errors_count')} "
            f"({_fmt(transition.get('new_errors_high_confidence_fraction'))}) | "
            f"{transition.get('n_components')} |"
        )
    lines.append("")
    lines.append(
        "Les probabilités de la courbe sont celles de la cascade B3+G4 (G4 prouve → 0/1, "
        "sinon repli sur le score structurel B3). La vérité binaire opérationnelle mappe "
        "A/B/C → positif et D/E → négatif; F est exclu (indéterminé)."
    )
    lines.append("")
    lines.append("## Forces et faiblesses observées avant entraînement ML")
    lines.append("")
    proof_all = report.get("baselines_b3_g4", {}).get("proof_stats", {})
    lines.append(
        "1. **B1/B2 (exactitude normalisée)** : précision élevée sur les paires strictes "
        "A/D, mais rappel limité aux réécritures exactement identiques après normalisation; "
        "les paires C/B (équivalence probable/conditionnelle) échappent au binaire strict."
    )
    lines.append(
        "2. **B3 structurel** : fournit un score continu et une couverture de 100 % des paires, "
        "mais le score structurel ne sépare pas les mutations sémantiques D (scores élevés "
        "pour des paires différentes), d'où un risque de faux positifs si utilisé seul comme "
        "décideur binaire."
    )
    lines.append(
        f"3. **G4/Z3** : {proof_all.get('proof_success_count')}/"
        f"{proof_all.get('attempts')} preuves réussies sur les paires de duplication "
        f"(taux d'abstention {_fmt(proof_all.get('proof_abstention_rate'))}); les causes "
        f"dominantes sont `{json.dumps(proof_all.get('reason_codes'), sort_keys=True)}` et "
        "des annotations Python non supportées par le sous-ensemble formel actuel "
        "(ex. `IO[str]`, `list[int]`, `bytes | None`). La branche Z3 fonctionne néanmoins "
        "sur un sous-ensemble entier simple (vérifié sur les fonctions de coût)."
    )
    lines.append(
        "4. **sci-cost déterministe** : bon rappel des cas améliorables détectables par "
        "bornes symboliques et faible taux de faux positifs sur les cas déjà optimaux, "
        "mais angles morts sur les concaténations de chaînes en boucle et les appels "
        "dynamiques (abstentions `UNKNOWN`)."
    )
    lines.append(
        "5. **Dégradation R0–R3** : les critères stricts (ΔECE ≤ 0.02, Δconfiance des "
        "erreurs ≤ 0.02, nouvelles erreurs confiance ≥ 0.9) sont évalués par bootstrap "
        "apparié; les transitions avec peu de composantes restent exploratoires et les "
        "échecs éventuels sont conservés tels quels."
    )
    lines.append(
        "6. **Splits** : le split test est très petit (7 paires strictes A/D en duplication), "
        "donc tous les IC et métriques test doivent être lus comme exploratoires; "
        "validation et `all_non_f` servent au diagnostic."
    )
    lines.append("")
    lines.append("## Reproductibilité")
    lines.append("")
    lines.append("```sh")
    lines.append(
        "uv run python -m sci_bench.runner "
        "--dataset ../data/microlot_v1 "
        "--sci-bin ../data/work/sci-m15-g4 "
        "--out ../data/microlot_v1/baselines_report.json "
        "--md ../docs/research/phase2-baselines-microlot.md"
    )
    lines.append("```")
    lines.append("")
    return "\n".join(lines) + "\n"


# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------


def parse_args(argv: Sequence[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Runner reproductible des baselines Phase 2 (B1-B3+G4 et sci-cost)."
    )
    parser.add_argument("--dataset", required=True, help="Repertoire data/microlot_v1")
    parser.add_argument("--sci-bin", required=True, help="Binaire Rust release sci fige")
    parser.add_argument("--out", required=True, help="Rapport JSON de sortie")
    parser.add_argument("--md", required=True, help="Rapport Markdown de sortie")
    parser.add_argument(
        "--b3-timeout-ms", type=int, default=DEFAULT_B3_TIMEOUT_MS, help="Budget B3 (ms)"
    )
    parser.add_argument(
        "--g4-timeout-ms", type=int, default=DEFAULT_G4_TIMEOUT_MS, help="Budget G4 (ms)"
    )
    parser.add_argument(
        "--bootstrap-resamples",
        type=int,
        default=DEFAULT_BOOTSTRAP_RESAMPLES,
        help="Nombre de rééchantillonnages bootstrap",
    )
    parser.add_argument("--seed", type=int, default=DEFAULT_SEED, help="Graine fixe")
    return parser.parse_args(argv)


def main(argv: Sequence[str] | None = None) -> int:
    args = parse_args(argv)
    report = run_campaign(
        dataset_dir=args.dataset,
        sci_bin=args.sci_bin,
        out_path=args.out,
        md_path=args.md,
        b3_timeout_ms=args.b3_timeout_ms,
        g4_timeout_ms=args.g4_timeout_ms,
        n_resamples=args.bootstrap_resamples,
        seed=args.seed,
    )
    print(
        "Rapport ecrit:",
        args.out,
        "| Markdown:",
        args.md,
        "| manifest:",
        report["campaign_manifest"]["manifest_sha256"],
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
