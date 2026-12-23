"""Collecteur OSS streaming resilient V2 (SQLite WAL, purge immediate).

Pipeline:
* file de taches SQLite WAL avec leases, reprise sur crash et requeue ;
* au plus 2 workers lourds simultanes, memoire bornee par flux (fichier par
  fichier, ecriture JSONL immediate) ;
* garde disque stricte ``max_data_gb <= 30`` ;
* clone shallow ``--filter=blob:none --no-checkout --depth 100`` puis audit SPDX
  etendu au SHA, lecture des blobs sans checkout, extraction fonctions +
  fragments intra-fonction, paires Git refactor/perf avec double audit SPDX
  ``(parent, child)``, puis suppression immediate et verifiee du clone.
"""

from __future__ import annotations

import ast
import json
import os
import re
import shutil
import sqlite3
import subprocess
import threading
import time
import uuid
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from sci_data.collector import exclusion_reason
from sci_data.mutators import (
    degrade_source,
    generate_negative_mutations,
    rename_alpha,
)

from .fragment_extractor import (
    FunctionRecord,
    LineByteIndex,
    _iter_functions,
    _statement_span,
    canonical_opcodes,
    extract_functions,
    extract_source,
    opcode_distance,
)
from .oss_catalog import (
    PERMISSIVE_SPDX_V2,
    ExtendedLicenseAudit,
    verify_license_at_commit,
)
from .schema import (
    DATASET_DUP,
    DATASET_PERF,
    RESOLUTION_LABELS,
    canonical_json,
    sha256_text,
    stable_example_id,
)

REFACTOR_GREP = r"refactor|dedup|extract|helper|common"
OPTIM_GREP = r"perf|optim|speedup|memory|vectorize|cache|o\(n\)|complexity"
COMBINED_GREP = f"{REFACTOR_GREP}|{OPTIM_GREP}"
PERF_MSG_RE = re.compile(OPTIM_GREP, re.IGNORECASE)
DEFAULT_DEPTH = 100
MAX_DATA_GB_LIMIT = 30.0
_GIT_ENV = {
    **os.environ,
    "GIT_TERMINAL_PROMPT": "0",
    "GIT_PAGER": "cat",
    "GIT_ASKPASS": "true",
    "GIT_CONFIG_NOSYSTEM": "1",
}


class MinerError(Exception):
    """Erreur de clonage, file SQLite ou extraction OSS."""


class DiskBudgetExceeded(MinerError):
    """Le quota disque strict est atteint."""


def _run_git(
    args: Sequence[str],
    *,
    timeout_s: float = 120.0,
    git_bin: str = "git",
) -> subprocess.CompletedProcess[bytes]:
    try:
        return subprocess.run(
            [git_bin, *args],
            capture_output=True,
            timeout=timeout_s,
            check=False,
            env=_GIT_ENV,
        )
    except FileNotFoundError as exc:
        raise MinerError(f"git introuvable: {git_bin!r}") from exc
    except subprocess.TimeoutExpired as exc:
        raise MinerError(f"git timeout: {' '.join(args[:4])}") from exc


def clone_shallow_no_checkout(
    url: str,
    destination: str | Path,
    *,
    depth: int = DEFAULT_DEPTH,
    git_bin: str = "git",
    expected_commit: str | None = None,
) -> str:
    """Clone shallow exact: --filter=blob:none --no-checkout --depth 100."""
    dest = Path(destination)
    if dest.exists():
        purge_clone(dest)
    dest.parent.mkdir(parents=True, exist_ok=True)
    if isinstance(depth, bool) or not isinstance(depth, int) or depth < 1:
        raise MinerError(f"depth invalide: {depth!r}")
    proc = _run_git(
        [
            "clone",
            "--filter=blob:none",
            "--no-checkout",
            "--no-tags",
            "--depth",
            str(depth),
            "--",
            url,
            str(dest),
        ],
        timeout_s=180.0,
        git_bin=git_bin,
    )
    if proc.returncode != 0:
        raise MinerError(
            "git clone impossible: " + proc.stderr.decode("utf-8", errors="replace")[:400]
        )
    head_proc = _run_git(["-C", str(dest), "rev-parse", "HEAD"], git_bin=git_bin)
    if head_proc.returncode != 0:
        raise MinerError("rev-parse HEAD impossible apres clone")
    head = head_proc.stdout.decode().strip()
    if expected_commit and expected_commit != head:
        fetch = _run_git(
            [
                "-C",
                str(dest),
                "fetch",
                "--filter=blob:none",
                "--depth",
                str(depth),
                "origin",
                expected_commit,
            ],
            timeout_s=180.0,
            git_bin=git_bin,
        )
        if fetch.returncode != 0:
            raise MinerError("fetch du commit epingle impossible")
        rev = _run_git(["-C", str(dest), "rev-parse", "FETCH_HEAD"], git_bin=git_bin)
        if rev.returncode != 0:
            raise MinerError("resolution FETCH_HEAD impossible")
        return rev.stdout.decode().strip()
    return head


def purge_clone(path: str | Path) -> None:
    """Supprime immediatement un clone et verifie l'absence de ``.git``."""
    target = Path(path)
    if not target.exists():
        return

    def _onerror(func: Callable[..., Any], raw_path: str, _exc_info: Any) -> None:
        try:
            os.chmod(raw_path, 0o700)
            func(raw_path)
        except OSError:
            pass

    shutil.rmtree(target, onerror=_onerror)
    if target.exists():
        shutil.rmtree(target, ignore_errors=True)
    if (target / ".git").exists():
        raise MinerError(f"purge .git impossible: {target}")


def purge_stale_clones(work_dir: str | Path) -> int:
    """Nettoie les repertoires clone-* orphelins (crash precedent)."""
    root = Path(work_dir)
    if not root.exists():
        return 0
    removed = 0
    for item in root.iterdir():
        if item.is_dir() and item.name.startswith("clone-"):
            purge_clone(item)
            removed += 1
    return removed


class DiskGuard:
    """Controle strict de l'espace disque sous un repertoire donne."""

    def __init__(self, root: str | Path, *, max_data_gb: float = 30.0) -> None:
        if isinstance(max_data_gb, bool) or not isinstance(max_data_gb, (int, float)):
            raise MinerError("max_data_gb doit etre un nombre")
        value = float(max_data_gb)
        if value <= 0 or value > MAX_DATA_GB_LIMIT:
            raise MinerError(f"max_data_gb doit etre dans (0, {MAX_DATA_GB_LIMIT}]")
        self.root = Path(root)
        self.max_data_gb = value
        self.limit_bytes = int(value * 1024**3)

    def used_bytes(self) -> int:
        total = 0
        if not self.root.exists():
            return 0
        for dirpath, _dirnames, filenames in os.walk(self.root):
            for filename in filenames:
                path = Path(dirpath) / filename
                try:
                    if path.is_symlink():
                        continue
                    total += path.stat().st_size
                except OSError:
                    continue
        return total

    def used_gb(self) -> float:
        return self.used_bytes() / (1024**3)

    def ensure_capacity(self, extra_bytes: int = 0) -> None:
        used = self.used_bytes()
        if used + max(0, int(extra_bytes)) >= self.limit_bytes:
            raise DiskBudgetExceeded(
                f"quota disque atteint: {used / 1024**3:.3f} Go >= {self.max_data_gb:.3f} Go"
            )


class MinerQueue:
    """File SQLite WAL de depots OSS avec leases, reprise et idempotence."""

    def __init__(
        self,
        path: str | Path,
        *,
        max_attempts: int = 3,
        default_lease_s: float = 600.0,
    ) -> None:
        self.path = Path(path)
        self.path.parent.mkdir(parents=True, exist_ok=True)
        self.max_attempts = int(max_attempts)
        self.default_lease_s = float(default_lease_s)
        self._lock = threading.RLock()
        self._conn = sqlite3.connect(
            self.path, timeout=30.0, check_same_thread=False, isolation_level=None
        )
        self._conn.row_factory = sqlite3.Row
        with self._lock:
            self._conn.execute("PRAGMA journal_mode=WAL")
            self._conn.execute("PRAGMA synchronous=NORMAL")
            self._conn.execute("PRAGMA busy_timeout=30000")
            self._conn.execute(
                """
                CREATE TABLE IF NOT EXISTS repo_jobs (
                    slug TEXT PRIMARY KEY,
                    payload TEXT NOT NULL,
                    priority INTEGER NOT NULL DEFAULT 0,
                    status TEXT NOT NULL DEFAULT 'queued',
                    attempts INTEGER NOT NULL DEFAULT 0,
                    max_attempts INTEGER NOT NULL DEFAULT 3,
                    worker_id TEXT,
                    lease_until REAL,
                    result TEXT,
                    error TEXT,
                    updated_at REAL NOT NULL
                )
                """
            )
            self._conn.execute(
                "CREATE INDEX IF NOT EXISTS idx_repo_jobs_status ON repo_jobs(status, priority)"
            )

    def close(self) -> None:
        with self._lock:
            self._conn.close()

    def __enter__(self) -> MinerQueue:
        return self

    def __exit__(self, *exc: Any) -> None:
        self.close()

    def enqueue(self, repo: Mapping[str, Any], *, priority: int = 0) -> bool:
        slug = str(repo.get("slug") or "")
        if "/" not in slug:
            raise MinerError(f"slug invalide: {slug!r}")
        now = time.time()
        payload = canonical_json(dict(repo))
        with self._lock:
            cur = self._conn.execute(
                """
                INSERT OR IGNORE INTO repo_jobs
                    (slug, payload, priority, status, attempts, max_attempts, updated_at)
                VALUES (?, ?, ?, 'queued', 0, ?, ?)
                """,
                (slug, payload, int(priority), self.max_attempts, now),
            )
            return cur.rowcount > 0

    def enqueue_many(self, repos: Iterable[Mapping[str, Any]]) -> int:
        added = 0
        for repo in repos:
            if self.enqueue(repo):
                added += 1
        return added

    def reset_running(self) -> int:
        """Requeue tous les jobs 'running' (reprise apres crash process)."""
        with self._lock:
            cur = self._conn.execute(
                """
                UPDATE repo_jobs
                SET status='queued', worker_id=NULL, lease_until=NULL, updated_at=?
                WHERE status='running'
                """,
                (time.time(),),
            )
            return cur.rowcount

    def recover_expired(self, now: float | None = None) -> int:
        moment = time.time() if now is None else float(now)
        with self._lock:
            cur = self._conn.execute(
                """
                UPDATE repo_jobs
                SET status='queued', worker_id=NULL, lease_until=NULL, updated_at=?
                WHERE status='running' AND lease_until IS NOT NULL AND lease_until < ?
                """,
                (moment, moment),
            )
            return cur.rowcount

    def claim(
        self,
        worker_id: str,
        *,
        lease_seconds: float | None = None,
        now: float | None = None,
    ) -> dict[str, Any] | None:
        moment = time.time() if now is None else float(now)
        lease = self.default_lease_s if lease_seconds is None else float(lease_seconds)
        with self._lock:
            self._conn.execute("BEGIN IMMEDIATE")
            try:
                self._conn.execute(
                    """
                    UPDATE repo_jobs
                    SET status='queued', worker_id=NULL, lease_until=NULL, updated_at=?
                    WHERE status='running' AND lease_until IS NOT NULL AND lease_until < ?
                    """,
                    (moment, moment),
                )
                row = self._conn.execute(
                    """
                    SELECT slug, payload, priority, attempts, max_attempts
                    FROM repo_jobs
                    WHERE status='queued'
                    ORDER BY priority DESC, rowid ASC
                    LIMIT 1
                    """
                ).fetchone()
                if row is None:
                    self._conn.execute("COMMIT")
                    return None
                attempts = int(row["attempts"]) + 1
                if attempts > int(row["max_attempts"]):
                    self._conn.execute(
                        """
                        UPDATE repo_jobs
                        SET status='failed', attempts=?, error='max_attempts', updated_at=?
                        WHERE slug=?
                        """,
                        (attempts, moment, row["slug"]),
                    )
                    self._conn.execute("COMMIT")
                    return None
                self._conn.execute(
                    """
                    UPDATE repo_jobs
                    SET status='running', attempts=?, worker_id=?, lease_until=?, updated_at=?
                    WHERE slug=?
                    """,
                    (attempts, worker_id, moment + lease, moment, row["slug"]),
                )
                self._conn.execute("COMMIT")
                payload = json.loads(row["payload"])
                return {
                    "slug": str(row["slug"]),
                    "payload": payload,
                    "attempt": attempts,
                    "max_attempts": int(row["max_attempts"]),
                    "worker_id": worker_id,
                }
            except Exception:
                self._conn.execute("ROLLBACK")
                raise

    def complete(self, slug: str, result: Mapping[str, Any]) -> None:
        now = time.time()
        with self._lock:
            self._conn.execute(
                """
                UPDATE repo_jobs
                SET status='done', result=?, error=NULL, worker_id=NULL,
                    lease_until=NULL, updated_at=?
                WHERE slug=?
                """,
                (canonical_json(dict(result)), now, slug),
            )

    def fail(self, slug: str, error: str, *, retry: bool = True) -> str:
        now = time.time()
        with self._lock:
            row = self._conn.execute(
                "SELECT attempts, max_attempts FROM repo_jobs WHERE slug=?", (slug,)
            ).fetchone()
            if row is None:
                raise MinerError(f"job inconnu: {slug}")
            attempts = int(row["attempts"])
            status = "queued" if retry and attempts < int(row["max_attempts"]) else "failed"
            self._conn.execute(
                """
                UPDATE repo_jobs
                SET status=?, error=?, worker_id=NULL, lease_until=NULL, updated_at=?
                WHERE slug=?
                """,
                (status, str(error)[:1000], now, slug),
            )
            return status

    def counts(self) -> dict[str, int]:
        with self._lock:
            rows = self._conn.execute(
                "SELECT status, COUNT(*) AS n FROM repo_jobs GROUP BY status"
            ).fetchall()
        return {str(row["status"]): int(row["n"]) for row in rows}

    def get_result(self, slug: str) -> dict[str, Any] | None:
        with self._lock:
            row = self._conn.execute(
                "SELECT result, status, error FROM repo_jobs WHERE slug=?", (slug,)
            ).fetchone()
        if row is None:
            return None
        payload: dict[str, Any] = {"status": row["status"], "error": row["error"]}
        if row["result"]:
            payload["result"] = json.loads(row["result"])
        return payload


class JsonlSink:
    """Ecriture JSONL thread-safe, immediate et bornee (pas de buffer geant)."""

    def __init__(self, path: str | Path, *, flush_every: int = 16) -> None:
        self.path = Path(path)
        self.path.parent.mkdir(parents=True, exist_ok=True)
        self._handle = self.path.open("a", encoding="utf-8", newline="\n")
        self._lock = threading.Lock()
        self._counter = 0
        self._flush_every = max(1, int(flush_every))
        self._closed = False

    def write(self, record: Mapping[str, Any]) -> None:
        line = json.dumps(record, sort_keys=True, ensure_ascii=False, allow_nan=False)
        with self._lock:
            if self._closed:
                raise MinerError("sink ferme")
            self._handle.write(line + "\n")
            self._counter += 1
            if self._counter % self._flush_every == 0:
                self._handle.flush()

    def close(self) -> None:
        with self._lock:
            if not self._closed:
                self._handle.flush()
                self._handle.close()
                self._closed = True

    def __enter__(self) -> JsonlSink:
        return self

    def __exit__(self, *exc: Any) -> None:
        self.close()


class MinerSink:
    """Quatre flux JSONL separes: fonctions, fragments, dup, perf."""

    def __init__(self, output_dir: str | Path) -> None:
        self.output_dir = Path(output_dir)
        self.output_dir.mkdir(parents=True, exist_ok=True)
        self.functions = JsonlSink(self.output_dir / "oss_functions.jsonl")
        self.fragments = JsonlSink(self.output_dir / "oss_fragments.jsonl")
        self.dup = JsonlSink(self.output_dir / "dup_candidates.jsonl")
        self.perf = JsonlSink(self.output_dir / "perf_candidates.jsonl")
        self._lock = threading.Lock()

    def close(self) -> None:
        for sink in (self.functions, self.fragments, self.dup, self.perf):
            sink.close()

    def __enter__(self) -> MinerSink:
        return self

    def __exit__(self, *exc: Any) -> None:
        self.close()


def _read_blob(repo_dir: Path, revision: str, path: str, *, git_bin: str = "git") -> str | None:
    proc = _run_git(
        ["-C", str(repo_dir), "cat-file", "-p", f"{revision}:{path}"],
        timeout_s=30.0,
        git_bin=git_bin,
    )
    if proc.returncode != 0:
        return None
    try:
        return proc.stdout.decode("utf-8")
    except UnicodeDecodeError:
        return None


def list_python_files(
    repo_dir: Path,
    revision: str,
    *,
    git_bin: str = "git",
    limit: int = 400,
) -> list[str]:
    proc = _run_git(
        ["-C", str(repo_dir), "ls-tree", "-r", "--name-only", revision],
        timeout_s=60.0,
        git_bin=git_bin,
    )
    if proc.returncode != 0:
        return []
    paths = [
        line.strip()
        for line in proc.stdout.decode("utf-8", errors="replace").splitlines()
        if line.strip().endswith(".py")
    ]
    kept: list[str] = []
    for path in sorted(paths):
        if exclusion_reason(path) is not None:
            continue
        kept.append(path)
        if len(kept) >= limit:
            break
    return kept


def classify_clone_type(left_source: str, right_source: str) -> str:
    """Classe une paire en Type-1/2/3/4 a partir des opcodes canoniques."""
    if left_source.strip() == right_source.strip():
        return "Type-1"
    try:
        left_node = ast.parse(left_source)
        right_node = ast.parse(right_source)
    except SyntaxError:
        return "Type-4"
    left_tokens = canonical_opcodes(left_node)
    right_tokens = canonical_opcodes(right_node)
    if left_tokens == right_tokens:
        return "Type-2"
    distance = opcode_distance(left_tokens, right_tokens)
    if distance <= 0.2:
        return "Type-3"
    return "Type-4"


def _make_dup_candidate(
    *,
    left_source: str,
    right_source: str,
    left_name: str | None,
    right_name: str | None,
    slug: str,
    family: str,
    template: str,
    transform_origin: str,
    polarity: str,
    clone_type: str,
    metadata: Mapping[str, Any],
    source: str = "oss",
    source_id: str | None = None,
    stratum: str = "oss_function",
) -> dict[str, Any]:
    left_tokens = ""
    try:
        parsed_left = ast.parse(left_source)
    except SyntaxError:
        parsed_left = None
    if parsed_left is not None:
        left_tokens = "|".join(canonical_opcodes(parsed_left))
    payload = {
        "kind": "dup",
        "slug": slug,
        "family": family,
        "left": left_source,
        "right": right_source,
        "polarity": polarity,
        "template": template,
    }
    example_id = stable_example_id("dup", payload)
    return {
        "example_id": example_id,
        "dataset": DATASET_DUP,
        "axis": "dup",
        "source": source,
        "provenance": transform_origin,
        "source_id": source_id or f"{source}:{slug}:{family}",
        "canonical_repo": slug,
        "problem_family": family,
        "transform_origin": transform_origin,
        "template": template,
        "code_hash": sha256_text(left_source),
        "ir_hash": sha256_text(left_tokens or left_source),
        "near_dup_group": f"{slug}:{family}",
        "left_source": left_source,
        "right_source": right_source,
        "left_name": left_name,
        "right_name": right_name,
        "left_function_id": sha256_text(f"{slug}:{family}:left:{left_source}")[:24],
        "right_function_id": sha256_text(f"{slug}:{family}:right:{right_source}")[:24],
        "polarity": polarity,
        "label": "PENDING",
        "clone_type": clone_type,
        "stratum": stratum,
        "metadata": dict(metadata),
    }


def _make_perf_candidate(
    *,
    reference_source: str,
    candidate_source: str,
    reference_name: str | None,
    candidate_name: str | None,
    slug: str,
    family: str,
    template: str,
    transform_origin: str,
    metadata: Mapping[str, Any],
    source: str = "oss",
    source_id: str | None = None,
) -> dict[str, Any]:
    payload = {
        "kind": "perf",
        "slug": slug,
        "family": family,
        "ref": reference_source,
        "cand": candidate_source,
        "template": template,
    }
    example_id = stable_example_id("perf", payload)
    return {
        "example_id": example_id,
        "dataset": DATASET_PERF,
        "axis": "perf",
        "source": source,
        "provenance": transform_origin,
        "source_id": source_id or f"{source}:{slug}:{family}",
        "canonical_repo": slug,
        "problem_family": family,
        "transform_origin": transform_origin,
        "template": template,
        "code_hash": sha256_text(reference_source),
        "ir_hash": sha256_text(candidate_source),
        "near_dup_group": f"{slug}:{family}",
        "reference_source": reference_source,
        "candidate_source": candidate_source,
        "reference_name": reference_name,
        "candidate_name": candidate_name,
        "reference_function_id": sha256_text(f"{slug}:{family}:ref:{reference_source}")[:24],
        "candidate_function_id": sha256_text(f"{slug}:{family}:cand:{candidate_source}")[:24],
        "polarity": "positive",
        "label": "PENDING",
        "target": "optimized",
        "stratum": "oss_function",
        "metadata": dict(metadata),
    }


_ALLOWED_OSS_ROOTS = frozenset(
    {
        "abs",
        "all",
        "any",
        "bool",
        "bytes",
        "chr",
        "dict",
        "divmod",
        "enumerate",
        "filter",
        "float",
        "frozenset",
        "hash",
        "hex",
        "int",
        "isinstance",
        "iter",
        "len",
        "list",
        "map",
        "max",
        "min",
        "next",
        "oct",
        "ord",
        "pow",
        "range",
        "repr",
        "reversed",
        "round",
        "set",
        "slice",
        "sorted",
        "str",
        "sum",
        "tuple",
        "zip",
        "re",
        "math",
        "collections",
        "itertools",
        "functools",
        "heapq",
        "bisect",
        "operator",
        "string",
        "statistics",
        "decimal",
        "fractions",
        "random",
        "time",
        "datetime",
        "calendar",
        "json",
        "base64",
        "hashlib",
        "unicodedata",
        "textwrap",
        "fnmatch",
        "glob",
        "pathlib",
        "os",
        "io",
    }
)
_ALLOWED_OSS_METHODS = frozenset(
    {
        "append",
        "extend",
        "insert",
        "pop",
        "remove",
        "clear",
        "copy",
        "get",
        "setdefault",
        "items",
        "keys",
        "values",
        "update",
        "add",
        "discard",
        "union",
        "intersection",
        "difference",
        "issubset",
        "join",
        "split",
        "rsplit",
        "strip",
        "lstrip",
        "rstrip",
        "startswith",
        "endswith",
        "lower",
        "upper",
        "title",
        "replace",
        "format",
        "encode",
        "decode",
        "find",
        "rfind",
        "count",
        "index",
        "sort",
        "reverse",
        "isalpha",
        "isdigit",
        "isalnum",
        "bit_length",
        "to_bytes",
        "from_bytes",
        "match",
        "search",
        "sub",
        "findall",
        "splitlines",
        "partition",
        "rpartition",
        "zfill",
        "ljust",
        "rjust",
        "center",
    }
)


def _free_names(node: ast.AST) -> set[str]:
    bound: set[str] = set()
    for child in ast.walk(node):
        if isinstance(child, (ast.FunctionDef, ast.AsyncFunctionDef, ast.Lambda)):
            args = child.args
            for arg in list(args.posonlyargs) + list(args.args) + list(args.kwonlyargs):
                bound.add(arg.arg)
            if args.vararg:
                bound.add(args.vararg.arg)
            if args.kwarg:
                bound.add(args.kwarg.arg)
            if not isinstance(child, ast.Lambda):
                bound.add(child.name)
        elif isinstance(child, ast.Name) and isinstance(child.ctx, (ast.Store, ast.Del)):
            bound.add(child.id)
        elif isinstance(child, (ast.Import, ast.ImportFrom)):
            for alias in child.names:
                bound.add((alias.asname or alias.name).split(".")[0])
        elif isinstance(child, ast.ExceptHandler) and child.name or isinstance(child, ast.ClassDef):
            bound.add(child.name)
    loaded = {
        child.id
        for child in ast.walk(node)
        if isinstance(child, ast.Name) and isinstance(child.ctx, ast.Load)
    }
    return loaded - bound


def _is_structural_oss_function(record: FunctionRecord) -> bool:
    if record.is_async or record.name.startswith("__") or "." in record.qualname:
        return False
    if record.line_count > 55 or len(record.source) > 3200:
        return False
    try:
        tree = ast.parse(record.source)
    except SyntaxError:
        return False
    top = [node for node in tree.body if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))]
    if len(top) != 1 or top[0].decorator_list:
        return False
    args = top[0].args.args
    return not (args and args[0].arg in {"self", "cls"})


def _is_oss_function_eligible(record: FunctionRecord) -> bool:
    """Eligibilite structurelle de base (le contexte module est ajoute ensuite)."""
    return _is_structural_oss_function(record)


def _module_support_prefix(
    record: FunctionRecord,
    module_tree: ast.Module,
    module_source: str,
    *,
    max_helpers: int = 4,
    max_prefix_lines: int = 120,
) -> str | None:
    """Construit un prefixe autonome (imports/constantes/helpers) ou None."""
    if not _is_structural_oss_function(record):
        return None
    try:
        fn_tree = ast.parse(record.source)
    except SyntaxError:
        return None
    fn_top = [
        node for node in fn_tree.body if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
    ]
    if len(fn_top) != 1:
        return None
    consts: dict[str, str] = {}
    funcs: dict[str, ast.FunctionDef | ast.AsyncFunctionDef] = {}
    imports: dict[str, str] = {}
    for node in module_tree.body:
        if isinstance(node, (ast.Assign, ast.AnnAssign)):
            targets = node.targets if isinstance(node, ast.Assign) else [node.target]
            if len(targets) != 1 or not isinstance(targets[0], ast.Name):
                continue
            value = node.value
            if value is None:
                continue
            try:
                ast.literal_eval(value)
            except (ValueError, SyntaxError, TypeError):
                continue
            consts[targets[0].id] = ast.unparse(node)
        elif isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            if node.decorator_list or isinstance(node, ast.AsyncFunctionDef):
                continue
            funcs[node.name] = node
        elif isinstance(node, (ast.Import, ast.ImportFrom)):
            if isinstance(node, ast.ImportFrom):
                if node.level or node.module is None:
                    continue
                module_root = node.module.split(".")[0]
                if module_root not in _ALLOWED_OSS_ROOTS:
                    continue
                for alias in node.names:
                    if alias.name == "*":
                        continue
                    binding = alias.asname or alias.name
                    imports[binding] = ast.unparse(
                        ast.ImportFrom(
                            module=node.module,
                            names=[ast.alias(name=alias.name, asname=alias.asname)],
                            level=0,
                        )
                    )
            else:
                for alias in node.names:
                    module_root = alias.name.split(".")[0]
                    if module_root not in _ALLOWED_OSS_ROOTS:
                        continue
                    binding = alias.asname or module_root
                    imports[binding] = ast.unparse(
                        ast.Import(
                            names=[
                                ast.alias(
                                    name=alias.name,
                                    asname=alias.asname,
                                )
                            ]
                        )
                    )
    import_lines: dict[str, str] = {}
    const_lines: dict[str, str] = {}
    helper_sources: list[str] = []
    added_helpers: set[str] = set()
    resolving: set[str] = set()

    def resolve_node(node: ast.AST, owner_name: str) -> bool:
        free = _free_names(node) - {owner_name}
        for name in sorted(free):
            if name in _ALLOWED_OSS_ROOTS or name in {"True", "False", "None"}:
                continue
            if name in import_lines:
                continue
            if name in imports:
                import_lines[name] = imports[name]
                continue
            if name in const_lines:
                continue
            if name in consts:
                const_lines[name] = consts[name]
                continue
            if name in funcs:
                if name in added_helpers:
                    continue
                if name in resolving or len(added_helpers) >= max_helpers:
                    return False
                helper_node = funcs[name]
                helper_source = ast.get_source_segment(module_source, helper_node)
                if helper_source is None:
                    helper_source = ast.unparse(helper_node)
                if len(helper_source) > 2500 or helper_source.count("\n") > 45:
                    return False
                resolving.add(name)
                added_helpers.add(name)
                if not resolve_node(helper_node, name):
                    return False
                helper_sources.append(helper_source)
                resolving.discard(name)
                continue
            return False
        return True

    if not resolve_node(fn_top[0], record.name):
        return None
    prefix_parts = [
        *[import_lines[name] for name in sorted(import_lines)],
        *[const_lines[name] for name in sorted(const_lines)],
        *helper_sources,
    ]
    prefix = "\n".join(partial.strip("\n") for partial in prefix_parts if partial.strip())
    if not prefix:
        return ""
    if prefix.count("\n") + prefix.count("\n") > max_prefix_lines:
        return None
    combined = prefix + "\n" + record.source
    try:
        ast.parse(combined)
    except SyntaxError:
        return None
    return prefix + "\n"


def _iter_stmt_lists(node: ast.AST) -> Iterable[list[ast.stmt]]:
    for _field, value in ast.iter_fields(node):
        if isinstance(value, list) and value and all(isinstance(item, ast.stmt) for item in value):
            yield value  # type: ignore[misc]
        if isinstance(value, ast.AST):
            yield from _iter_stmt_lists(value)
        elif isinstance(value, list):
            for item in value:
                if isinstance(item, ast.AST):
                    yield from _iter_stmt_lists(item)


def build_intra_fragment_helper_pair(
    source: str,
    fragment: Mapping[str, Any],
) -> tuple[str, str, str, str] | None:
    """Transforme un fragment factorisable en helper imbrique (Type-4).

    Retourne ``(left_source, right_source, left_name, right_name)`` ou None.
    La semantique est preservee: variables ``live_in`` passees en arguments,
    variables modifiees retournees par le helper puis reaffectees.
    """
    if not fragment.get("factorizable"):
        return None
    raw = source.encode("utf-8")
    index = LineByteIndex(raw)
    try:
        tree = ast.parse(source)
    except SyntaxError:
        return None
    funcs = _iter_functions(tree)
    if len(funcs) != 1:
        return None
    function, _qualname = funcs[0]
    start_target = int(fragment["start_byte"])
    end_target = int(fragment["end_byte"])
    live_in = [str(name) for name in fragment.get("live_in", ())]
    modified = [str(name) for name in fragment.get("modified", ())]
    if any(not name.isidentifier() for name in live_in + modified):
        return None
    if any(isinstance(node, ast.Del) for node in ast.walk(function)):
        return None
    root_span = index.span(function)
    if not (root_span[0] <= start_target < end_target <= root_span[1]):
        return None
    target_list: list[ast.stmt] | None = None
    for stmts in _iter_stmt_lists(function):
        if len(stmts) < fragment.get("statement_count", 1):
            continue
        for offset in range(len(stmts) - int(fragment.get("statement_count", 1)) + 1):
            block = stmts[offset : offset + int(fragment.get("statement_count", 1))]
            span = _statement_span(index, block)
            if span == (start_target, end_target):
                target_list = block
                break
        if target_list is not None:
            break
    if target_list is None:
        return None
    helper_name = "_sci_frag_helper"
    used = {node.id for node in ast.walk(function) if isinstance(node, ast.Name)}
    suffix = 1
    while helper_name in used:
        helper_name = f"_sci_frag_helper_{suffix}"
        suffix += 1
    helper_body = [ast.fix_missing_locations(stmt) for stmt in target_list]
    if modified:
        if len(modified) == 1:
            return_expr: ast.expr = ast.Name(id=modified[0], ctx=ast.Load())
        else:
            return_expr = ast.Tuple(
                elts=[ast.Name(id=name, ctx=ast.Load()) for name in modified],
                ctx=ast.Load(),
            )
        helper_body.append(ast.Return(value=return_expr))
    helper_def = ast.FunctionDef(
        name=helper_name,
        args=ast.arguments(
            posonlyargs=[],
            args=[ast.arg(arg=name) for name in live_in],
            kwonlyargs=[],
            kw_defaults=[],
            defaults=[],
        ),
        body=helper_body,
        decorator_list=[],
        returns=None,
        type_params=[],
    )
    call = ast.Call(
        func=ast.Name(id=helper_name, ctx=ast.Load()),
        args=[ast.Name(id=name, ctx=ast.Load()) for name in live_in],
        keywords=[],
    )
    if not modified:
        replacement: list[ast.stmt] = [ast.Expr(value=call)]
    elif len(modified) == 1:
        replacement = [ast.Assign(targets=[ast.Name(id=modified[0], ctx=ast.Store())], value=call)]
    else:
        replacement = [
            ast.Assign(
                targets=[
                    ast.Tuple(
                        elts=[ast.Name(id=name, ctx=ast.Store()) for name in modified],
                        ctx=ast.Store(),
                    )
                ],
                value=call,
            )
        ]
    # Remplace le bloc dans son parent (recherche par identite de statements).
    replaced = False
    for parent in ast.walk(function):
        for field_name in ("body", "orelse", "finalbody"):
            items = getattr(parent, field_name, None)
            if not isinstance(items, list) or not items:
                continue
            for offset in range(len(items) - len(target_list) + 1):
                if all(items[offset + idx] is stmt for idx, stmt in enumerate(target_list)):
                    items[offset : offset + len(target_list)] = replacement
                    replaced = True
                    break
            if replaced:
                break
        if replaced:
            break
    if not replaced:
        return None
    body = list(function.body)
    insert_at = 0
    if (
        body
        and isinstance(body[0], ast.Expr)
        and isinstance(body[0].value, ast.Constant)
        and isinstance(body[0].value.value, str)
    ):
        insert_at = 1
    body.insert(insert_at, helper_def)
    function.body = body
    ast.fix_missing_locations(function)
    try:
        right_source = ast.unparse(function)
        ast.parse(right_source)
    except (SyntaxError, ValueError):
        return None
    left_source = raw[root_span[0] : root_span[1]].decode("utf-8", errors="replace")
    return left_source, right_source, function.name, function.name


@dataclass
class RepoMiningStats:
    slug: str = ""
    status: str = "pending"
    commit: str = ""
    spdx: str | None = None
    files_scanned: int = 0
    files_excluded: int = 0
    functions: int = 0
    fragments: int = 0
    dup_candidates: int = 0
    perf_candidates: int = 0
    git_commits_matched: int = 0
    git_commits_audited: int = 0
    git_commits_rejected_license: int = 0
    git_refactor_pairs: int = 0
    git_perf_pairs: int = 0
    clone_purged: bool = False
    disk_gb: float = 0.0
    error: str | None = None
    license_reason: str = ""

    def to_dict(self) -> dict[str, Any]:
        return dict(vars(self))


def _emit_dup(
    sink: MinerSink | None,
    collector: list[dict[str, Any]] | None,
    record: dict[str, Any],
    stats: RepoMiningStats,
    limit: int,
) -> bool:
    if stats.dup_candidates >= limit:
        return False
    if sink is not None:
        sink.dup.write(record)
    if collector is not None:
        collector.append(record)
    stats.dup_candidates += 1
    return True


def _emit_perf(
    sink: MinerSink | None,
    collector: list[dict[str, Any]] | None,
    record: dict[str, Any],
    stats: RepoMiningStats,
    limit: int,
) -> bool:
    if stats.perf_candidates >= limit:
        return False
    if sink is not None:
        sink.perf.write(record)
    if collector is not None:
        collector.append(record)
    stats.perf_candidates += 1
    return True


def _git_history_candidates(
    clone_dir: Path,
    *,
    slug: str,
    head: str,
    license_audit: ExtendedLicenseAudit,
    stats: RepoMiningStats,
    sink: MinerSink | None,
    collected_dup: list[dict[str, Any]] | None,
    collected_perf: list[dict[str, Any]] | None,
    max_commits: int,
    max_pairs: int,
    git_bin: str,
) -> None:
    if max_commits <= 0 or max_pairs <= 0:
        return
    log = _run_git(
        [
            "-C",
            str(clone_dir),
            "log",
            "--no-merges",
            "-i",
            "-E",
            f"--grep={COMBINED_GREP}",
            "--format=%H%x00%P%x00%s%x01",
            "-n",
            str(max_commits),
        ],
        timeout_s=60.0,
        git_bin=git_bin,
    )
    if log.returncode != 0:
        return
    records = [r for r in log.stdout.decode("utf-8", errors="replace").split("\x01") if r.strip()]
    stats.git_commits_matched = len(records)
    license_cache: dict[str, ExtendedLicenseAudit] = {head: license_audit}
    emitted = 0
    for record in records:
        if emitted >= max_pairs:
            break
        fields = record.strip("\n").split("\x00")
        if len(fields) < 3:
            continue
        child_commit, parents_text, message = fields[0], fields[1], fields[2]
        parents = parents_text.split()
        if len(parents) != 1:
            continue
        parent_commit = parents[0]
        for rev in (parent_commit, child_commit):
            if rev in license_cache:
                continue
            license_cache[rev] = verify_license_at_commit(
                clone_dir, rev, repo=slug, git_bin=git_bin
            )
        old_audit = license_cache[parent_commit]
        new_audit = license_cache[child_commit]
        stats.git_commits_audited += 1
        if (
            old_audit.quarantined
            or new_audit.quarantined
            or old_audit.spdx not in PERMISSIVE_SPDX_V2
            or new_audit.spdx not in PERMISSIVE_SPDX_V2
        ):
            stats.git_commits_rejected_license += 1
            continue
        diff = _run_git(
            [
                "-C",
                str(clone_dir),
                "diff-tree",
                "-r",
                "--no-commit-id",
                "--name-status",
                parent_commit,
                child_commit,
                "--",
                "*.py",
            ],
            timeout_s=60.0,
            git_bin=git_bin,
        )
        if diff.returncode != 0:
            continue
        is_perf = bool(PERF_MSG_RE.search(message))
        for line in diff.stdout.decode("utf-8", errors="replace").splitlines():
            if emitted >= max_pairs:
                break
            parts = line.split("\t")
            if len(parts) < 2:
                continue
            status = parts[0]
            old_path = parts[1]
            new_path = parts[2] if len(parts) >= 3 else parts[1]
            if not status.startswith("M"):
                continue
            old_text = _read_blob(clone_dir, parent_commit, old_path, git_bin=git_bin)
            new_text = _read_blob(clone_dir, child_commit, new_path, git_bin=git_bin)
            if not old_text or not new_text or old_text == new_text:
                continue
            old_fns = {
                fn.qualname: fn
                for fn in extract_functions(old_text, file_path=old_path, include_fragments=False)
            }
            new_fns = {
                fn.qualname: fn
                for fn in extract_functions(new_text, file_path=new_path, include_fragments=False)
            }
            common = sorted(set(old_fns) & set(new_fns))
            for qualname in common:
                if emitted >= max_pairs:
                    break
                left = old_fns[qualname]
                right = new_fns[qualname]
                if left.source.strip() == right.source.strip():
                    continue
                if len(left.source) > 6000 or len(right.source) > 6000:
                    continue
                if is_perf:
                    record_perf = _make_perf_candidate(
                        reference_source=left.source,
                        candidate_source=right.source,
                        reference_name=left.name,
                        candidate_name=right.name,
                        slug=slug,
                        family=f"oss_git_perf:{qualname}",
                        template="oss_git_perf",
                        transform_origin=(
                            f"git:perf:{parent_commit[:8]}->{child_commit[:8]}:{qualname}"
                        ),
                        metadata={
                            "commit_parent": parent_commit,
                            "commit_child": child_commit,
                            "message": message,
                            "spdx_parent": old_audit.spdx,
                            "spdx_child": new_audit.spdx,
                            "file_path": new_path,
                            "source_kind": "git_perf",
                        },
                        source_id=f"oss:{slug}:git:{child_commit[:12]}",
                    )
                    if _emit_perf(sink, collected_perf, record_perf, stats, max_pairs):
                        stats.git_perf_pairs += 1
                        emitted += 1
                else:
                    clone_type = classify_clone_type(left.source, right.source)
                    record_dup = _make_dup_candidate(
                        left_source=left.source,
                        right_source=right.source,
                        left_name=left.name,
                        right_name=right.name,
                        slug=slug,
                        family=f"oss_git_refactor:{qualname}",
                        template="oss_git_refactor",
                        transform_origin=(
                            f"git:refactor:{parent_commit[:8]}->{child_commit[:8]}:{qualname}"
                        ),
                        polarity="positive",
                        clone_type=clone_type,
                        metadata={
                            "commit_parent": parent_commit,
                            "commit_child": child_commit,
                            "message": message,
                            "spdx_parent": old_audit.spdx,
                            "spdx_child": new_audit.spdx,
                            "file_path": new_path,
                            "source_kind": "git_refactor",
                        },
                        source_id=f"oss:{slug}:git:{child_commit[:12]}",
                    )
                    if _emit_dup(sink, collected_dup, record_dup, stats, max_pairs):
                        stats.git_refactor_pairs += 1
                        emitted += 1


def mine_repository(
    spec: Mapping[str, Any],
    *,
    work_dir: str | Path,
    sink: MinerSink | None = None,
    max_files: int = 200,
    max_functions: int = 300,
    max_fragments: int = 300,
    max_dup_pairs: int = 120,
    max_perf_pairs: int = 80,
    max_fragments_per_function: int = 48,
    max_git_commits: int = 12,
    depth: int = DEFAULT_DEPTH,
    git_bin: str = "git",
    collect_candidates: bool = False,
    disk_guard: DiskGuard | None = None,
) -> dict[str, Any]:
    """Mine un depot (clone, audit, extraction, paires Git, purge immediate)."""
    slug = str(spec.get("slug") or "")
    url = str(spec.get("url") or f"https://github.com/{slug}.git")
    if not slug or "/" not in slug:
        raise MinerError(f"spec slug invalide: {slug!r}")
    work = Path(work_dir)
    work.mkdir(parents=True, exist_ok=True)
    if disk_guard is not None:
        disk_guard.ensure_capacity()
    safe_slug = slug.replace("/", "__")
    clone_dir = work / f"clone-{safe_slug}"
    stats = RepoMiningStats(slug=slug)
    collected_dup: list[dict[str, Any]] | None = [] if collect_candidates else None
    collected_perf: list[dict[str, Any]] | None = [] if collect_candidates else None
    declared_spdx = spec.get("spdx")
    started = time.perf_counter()
    result_payload: dict[str, Any] | None = None
    try:
        head = clone_shallow_no_checkout(
            url,
            clone_dir,
            depth=depth,
            git_bin=git_bin,
            expected_commit=spec.get("commit"),
        )
        stats.commit = head
        audit = verify_license_at_commit(clone_dir, head, repo=slug, git_bin=git_bin)
        stats.spdx = audit.spdx
        stats.license_reason = audit.reason
        if (
            audit.quarantined
            or audit.spdx is None
            or audit.spdx not in PERMISSIVE_SPDX_V2
            or (declared_spdx and declared_spdx != audit.spdx)
        ):
            stats.status = "license_rejected"
            if declared_spdx and audit.spdx and declared_spdx != audit.spdx:
                stats.error = f"licence declaree {declared_spdx} != audit {audit.spdx}"
            result_payload = {
                "stats": stats.to_dict(),
                "dup_candidates": collected_dup or [],
                "perf_candidates": collected_perf or [],
                "duration_s": round(time.perf_counter() - started, 4),
            }
            return result_payload
        stats.status = "mining"
        files = list_python_files(clone_dir, head, git_bin=git_bin, limit=max_files)
        emitted_functions = 0
        emitted_fragments = 0
        for rel_path in files:
            if emitted_functions >= max_functions and emitted_fragments >= max_fragments:
                break
            if disk_guard is not None:
                disk_guard.ensure_capacity()
            text = _read_blob(clone_dir, head, rel_path, git_bin=git_bin)
            if text is None:
                continue
            reason = exclusion_reason(rel_path, text)
            if reason is not None:
                stats.files_excluded += 1
                continue
            stats.files_scanned += 1
            try:
                module_tree = ast.parse(text)
            except SyntaxError:
                continue
            extracted = extract_source(
                text,
                file_path=rel_path,
                repo=slug,
                commit=head,
                include_fragments=emitted_fragments < max_fragments,
                max_fragments_per_function=max_fragments_per_function,
            )
            functions = extracted["functions"]
            fragments = extracted["fragments"]
            fragments_by_parent: dict[str, list[dict[str, Any]]] = {}
            for frag in fragments:
                fragments_by_parent.setdefault(str(frag["parent_function_id"]), []).append(frag)
            for fn_data in functions:
                if emitted_functions >= max_functions:
                    break
                fn_record = FunctionRecord(
                    **{
                        **{k: (tuple(v) if isinstance(v, list) else v) for k, v in fn_data.items()},
                    }
                )
                fn_dict = fn_data
                if sink is not None:
                    sink.functions.write(
                        {
                            "repo": slug,
                            "commit": head,
                            "spdx": audit.spdx,
                            "file_path": rel_path,
                            **fn_dict,
                        }
                    )
                stats.functions += 1
                emitted_functions += 1
                support_prefix = None
                if _is_oss_function_eligible(fn_record):
                    support_prefix = _module_support_prefix(fn_record, module_tree, text)
                eligible = support_prefix is not None
                bundled_left = (
                    (support_prefix + fn_record.source)
                    if support_prefix is not None
                    else fn_record.source
                )
                # Paires alpha-renommees (Type-2) sur fonctions reelles.
                try:
                    renamed = rename_alpha(fn_record.source)
                except Exception:
                    renamed = None
                if (
                    eligible
                    and renamed
                    and renamed.strip() != fn_record.source.strip()
                    and stats.dup_candidates < max_dup_pairs
                ):
                    pair = _make_dup_candidate(
                        left_source=bundled_left,
                        right_source=(support_prefix + renamed),
                        left_name=fn_record.name,
                        right_name=fn_record.name,
                        slug=slug,
                        family=f"oss_alpha:{rel_path}:{fn_record.qualname}",
                        template="oss_alpha_rename",
                        transform_origin=f"oss:alpha_rename:{fn_record.function_id[:12]}",
                        polarity="positive",
                        clone_type="Type-2",
                        metadata={
                            "file_path": rel_path,
                            "start_line": fn_record.start_line,
                            "end_line": fn_record.end_line,
                            "source_kind": "oss_function",
                        },
                    )
                    _emit_dup(sink, collected_dup, pair, stats, max_dup_pairs)
                # Chaine R3->R2->R1->R0 sur fonctions annotees.
                if eligible and fn_record.has_annotations and stats.dup_candidates < max_dup_pairs:
                    for level in (2, 1, 0):
                        if stats.dup_candidates >= max_dup_pairs:
                            break
                        try:
                            degraded = degrade_source(fn_record.source, level)
                        except Exception:
                            continue
                        if degraded.strip() == fn_record.source.strip():
                            continue
                        pair = _make_dup_candidate(
                            left_source=bundled_left,
                            right_source=(support_prefix + degraded),
                            left_name=fn_record.name,
                            right_name=fn_record.name,
                            slug=slug,
                            family=f"oss_resolution:{rel_path}:{fn_record.qualname}",
                            template="oss_resolution_chain",
                            transform_origin=(
                                f"oss:degrade:R3->{RESOLUTION_LABELS[level]}:"
                                f"{fn_record.function_id[:12]}"
                            ),
                            polarity="positive",
                            clone_type=classify_clone_type(fn_record.source, degraded),
                            metadata={
                                "resolution_left": "R3",
                                "resolution_right": RESOLUTION_LABELS[level],
                                "file_path": rel_path,
                                "source_kind": "oss_function",
                            },
                        )
                        _emit_dup(sink, collected_dup, pair, stats, max_dup_pairs)
                # Negatifs difficiles via mutateurs deterministes.
                try:
                    negatives = generate_negative_mutations(fn_record.source) if eligible else []
                except Exception:
                    negatives = []
                for strategy, mutated in negatives[:2]:
                    if stats.dup_candidates >= max_dup_pairs:
                        break
                    pair = _make_dup_candidate(
                        left_source=bundled_left,
                        right_source=(support_prefix + mutated),
                        left_name=fn_record.name,
                        right_name=fn_record.name,
                        slug=slug,
                        family=f"oss_negative:{rel_path}:{fn_record.qualname}:{strategy}",
                        template=f"oss_negative_{strategy}",
                        transform_origin=f"oss:negative:{strategy}:{fn_record.function_id[:12]}",
                        polarity="negative",
                        clone_type=classify_clone_type(fn_record.source, mutated),
                        metadata={
                            "negative_kind": strategy,
                            "file_path": rel_path,
                            "source_kind": "oss_function",
                        },
                        stratum="oss_hard_negative",
                    )
                    _emit_dup(sink, collected_dup, pair, stats, max_dup_pairs)
                # Paires intra-fonction: fragment extrait en helper imbrique.
                if eligible and fn_record.function_id in fragments_by_parent:
                    made_frag_pairs = 0
                    for frag in fragments_by_parent[fn_record.function_id]:
                        if made_frag_pairs >= 2 or stats.dup_candidates >= max_dup_pairs:
                            break
                        if frag["statement_count"] < 2:
                            continue
                        frag_relative = {
                            **frag,
                            "start_byte": int(frag["start_byte"]) - int(fn_record.start_byte),
                            "end_byte": int(frag["end_byte"]) - int(fn_record.start_byte),
                        }
                        built = build_intra_fragment_helper_pair(fn_record.source, frag_relative)
                        if built is None:
                            continue
                        left_src, right_src, left_name, right_name = built
                        pair = _make_dup_candidate(
                            left_source=(support_prefix + left_src),
                            right_source=(support_prefix + right_src),
                            left_name=left_name,
                            right_name=right_name,
                            slug=slug,
                            family=(
                                f"oss_intra_fragment:{rel_path}:{fn_record.qualname}:"
                                f"{frag['fragment_id'][:8]}"
                            ),
                            template="oss_intra_fragment_helper",
                            transform_origin=(
                                f"oss:intra_fragment:{frag['start_byte']}-{frag['end_byte']}"
                            ),
                            polarity="positive",
                            clone_type="Type-4",
                            metadata={
                                "file_path": rel_path,
                                "fragment_id": frag["fragment_id"],
                                "fragment_kind": frag["kind"],
                                "fragment_start_byte": frag["start_byte"],
                                "fragment_end_byte": frag["end_byte"],
                                "fragment_start_line": frag["start_line"],
                                "fragment_end_line": frag["end_line"],
                                "fragment_statement_count": frag["statement_count"],
                                "fragment_live_in": frag["live_in"],
                                "fragment_live_out": frag["live_out"],
                                "fragment_modified": frag["modified"],
                                "source_kind": "oss_intra_fragment",
                            },
                        )
                        if _emit_dup(sink, collected_dup, pair, stats, max_dup_pairs):
                            made_frag_pairs += 1
            if emitted_fragments < max_fragments:
                for frag in fragments:
                    if emitted_fragments >= max_fragments:
                        break
                    if sink is not None:
                        sink.fragments.write(
                            {"repo": slug, "commit": head, "spdx": audit.spdx, **frag}
                        )
                    stats.fragments += 1
                    emitted_fragments += 1
        _git_history_candidates(
            clone_dir,
            slug=slug,
            head=head,
            license_audit=audit,
            stats=stats,
            sink=sink,
            collected_dup=collected_dup,
            collected_perf=collected_perf,
            max_commits=max_git_commits,
            max_pairs=max_perf_pairs,
            git_bin=git_bin,
        )
        stats.status = "done"
        result_payload = {
            "stats": stats.to_dict(),
            "dup_candidates": collected_dup or [],
            "perf_candidates": collected_perf or [],
            "duration_s": round(time.perf_counter() - started, 4),
        }
        return result_payload
    except DiskBudgetExceeded:
        stats.status = "disk_quota"
        stats.error = "quota disque atteint"
        raise
    except Exception as exc:
        stats.status = "error"
        stats.error = f"{type(exc).__name__}: {exc}"
        result_payload = {
            "stats": stats.to_dict(),
            "dup_candidates": collected_dup or [],
            "perf_candidates": collected_perf or [],
            "duration_s": round(time.perf_counter() - started, 4),
        }
        return result_payload
    finally:
        purge_clone(clone_dir)
        stats.clone_purged = not clone_dir.exists() and not (clone_dir / ".git").exists()
        if disk_guard is not None:
            stats.disk_gb = round(disk_guard.used_gb(), 4)
        if result_payload is not None:
            result_payload["stats"] = stats.to_dict()


def mine_catalog_parallel(
    repos: Sequence[Mapping[str, Any]],
    *,
    output_dir: str | Path,
    queue_path: str | Path | None = None,
    work_dir: str | Path | None = None,
    max_workers: int = 2,
    max_data_gb: float = 30.0,
    reset_running_on_start: bool = True,
    **repo_kwargs: Any,
) -> dict[str, Any]:
    """Pipeline borne (<= 2 workers lourds) avec file SQLite WAL et purge."""
    if (
        isinstance(max_workers, bool)
        or not isinstance(max_workers, int)
        or not 1 <= max_workers <= 2
    ):
        raise MinerError("max_workers doit etre dans [1, 2]")
    out = Path(output_dir)
    out.mkdir(parents=True, exist_ok=True)
    work = Path(work_dir) if work_dir is not None else out / "work"
    work.mkdir(parents=True, exist_ok=True)
    queue_file = Path(queue_path) if queue_path is not None else out / "miner_queue.sqlite3"
    guard = DiskGuard(out, max_data_gb=max_data_gb)
    started = time.perf_counter()
    results: dict[str, Any] = {}
    errors: dict[str, str] = {}
    sink = MinerSink(out)
    queue = MinerQueue(queue_file)
    try:
        purge_stale_clones(work)
        queue.enqueue_many(repos)
        if reset_running_on_start:
            queue.reset_running()
        else:
            queue.recover_expired()

        def worker(worker_index: int) -> None:
            worker_id = f"w{worker_index}-{uuid.uuid4().hex[:8]}"
            while True:
                job = queue.claim(worker_id)
                if job is None:
                    return
                slug = job["slug"]
                try:
                    guard.ensure_capacity()
                    outcome = mine_repository(
                        job["payload"],
                        work_dir=work,
                        sink=sink,
                        disk_guard=guard,
                        **repo_kwargs,
                    )
                    stats = outcome["stats"]
                    if stats.get("status") in {"error", "disk_quota"}:
                        queue.fail(slug, str(stats.get("error") or "erreur"))
                    else:
                        queue.complete(slug, stats)
                    with _RESULTS_LOCK:
                        results[slug] = {
                            "status": stats.get("status"),
                            "stats": stats,
                            "duration_s": outcome.get("duration_s"),
                        }
                except DiskBudgetExceeded as exc:
                    queue.fail(slug, str(exc), retry=False)
                    errors[slug] = str(exc)
                except Exception as exc:
                    queue.fail(slug, f"{type(exc).__name__}: {exc}")
                    errors[slug] = f"{type(exc).__name__}: {exc}"

        threads = [
            threading.Thread(target=worker, args=(index,), name=f"sci-miner-{index}", daemon=True)
            for index in range(max_workers)
        ]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        counts = queue.counts()
    finally:
        sink.close()
        queue.close()
    return {
        "output_dir": str(out),
        "queue_path": str(queue_file),
        "counts": counts,
        "repos": results,
        "errors": errors,
        "disk_gb": round(guard.used_gb(), 4),
        "max_data_gb": guard.max_data_gb,
        "duration_s": round(time.perf_counter() - started, 4),
    }


_RESULTS_LOCK = threading.Lock()
