"""Collecteur deterministe de code Python OSS permissif.

Le collecteur episode des depots sur un commit SHA explicite, audite leur
licence selon un mapping SPDX strict (MIT, BSD-3-Clause, Apache-2.0), ignore
les fichiers generes/tests triviaux selon des regles deterministes et extrait
par AST les fonctions completes ainsi que des chunks intra-fonction
(blocs de controle significatifs et sequences >= 4 instructions).
"""

from __future__ import annotations

import ast
import hashlib
import os
import re
import shutil
import subprocess
import tomllib
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any

ALLOWED_SPDX: tuple[str, ...] = ("MIT", "BSD-3-Clause", "Apache-2.0")
PERMISSIVE_SPDX: frozenset[str] = frozenset(ALLOWED_SPDX)
LICENSE_FILENAMES: tuple[str, ...] = (
    "LICENSE",
    "LICENSE.txt",
    "LICENSE.rst",
    "LICENSE.md",
    "COPYING",
    "COPYING.txt",
)
EXCLUDED_DIR_PARTS: frozenset[str] = frozenset(
    {
        "tests",
        "test",
        "docs",
        "doc",
        "examples",
        "example",
        "benchmarks",
        "benchmark",
        "scripts",
        "generated",
        "vendor",
        "fixtures",
        "build",
        "dist",
        "__pycache__",
        ".git",
    }
)
GENERATED_HEADER_RE = re.compile(
    r"(?im)^#.*(?:code generated|automatically generated|auto-generated|do not edit)"
)
DEFAULT_REPOS: tuple[dict[str, str], ...] = (
    {
        "name": "click",
        "slug": "pallets/click",
        "url": "https://github.com/pallets/click.git",
        "commit": "656c391b60c93f2cb052967f7e9c66a8d678900d",
    },
    {
        "name": "itsdangerous",
        "slug": "pallets/itsdangerous",
        "url": "https://github.com/pallets/itsdangerous.git",
        "commit": "672971d66a2ef9f85151e53283113f33d642dabd",
    },
    {
        "name": "markupsafe",
        "slug": "pallets/markupsafe",
        "url": "https://github.com/pallets/markupsafe.git",
        "commit": "4e111271b1494995708a9e878a10829b5e10c7ba",
    },
    {
        "name": "rich",
        "slug": "Textualize/rich",
        "url": "https://github.com/Textualize/rich.git",
        "commit": "7d1483398facc2a90e7dd247cf5a355980fb2d97",
    },
    {
        "name": "httpx",
        "slug": "encode/httpx",
        "url": "https://github.com/encode/httpx.git",
        "commit": "e347fb5e93b91f7cf63a575f595f33db8d90fe20",
    },
)

MAX_FUNCTION_LINES = 100
MAX_FUNCTION_PARAMS = 10
MAX_CHUNKS_PER_FUNCTION = 4
MAX_CHUNK_LINES = 60
MIN_SEQUENCE_STATEMENTS = 4


class CollectorError(Exception):
    """Erreur de collecte ou de licence."""


@dataclass(frozen=True)
class LicenseAudit:
    """Resultat d'audit SPDX d'un depot."""

    repo: str
    spdx: str | None
    source_path: str | None
    resolved: bool
    quarantined: bool
    reason: str

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


@dataclass(frozen=True)
class CodeUnit:
    """Fonction complete ou chunk intra-fonction extrait d'un fichier OSS."""

    repo: str
    commit: str
    spdx: str
    file_path: str
    function_id: str
    chunk_id: str
    parent_function_id: str | None
    name: str
    qualname: str
    kind: str
    source: str
    start_line: int
    end_line: int
    stratum: str
    is_business_code: bool = True
    is_async: bool = False
    chunk_kind: str | None = None
    module_file: str | None = None

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


@dataclass
class RepositoryCollection:
    """Resultat de collecte d'un depot (licence, unites, exclusions)."""

    repo: str
    slug: str
    commit: str
    spdx: str | None
    license_audit: LicenseAudit
    units: list[CodeUnit] = field(default_factory=list)
    excluded_files: dict[str, str] = field(default_factory=dict)
    failed_files: dict[str, str] = field(default_factory=dict)
    stats: dict[str, int] = field(default_factory=dict)

    def to_dict(self) -> dict[str, Any]:
        return {
            "repo": self.repo,
            "slug": self.slug,
            "commit": self.commit,
            "spdx": self.spdx,
            "license_audit": self.license_audit.to_dict(),
            "units": [unit.to_dict() for unit in self.units],
            "excluded_files": dict(sorted(self.excluded_files.items())),
            "failed_files": dict(sorted(self.failed_files.items())),
            "stats": dict(self.stats),
        }


def detect_spdx_license(text: str) -> str | None:
    """Detecte un SPDX strict depuis un texte de licence (sans deviner)."""
    if not isinstance(text, str) or not text.strip():
        return None
    lowered = " ".join(text.lower().split())
    if "gnu affero general public license" in lowered:
        return "AGPL-3.0-only"
    if "gnu lesser general public license" in lowered:
        return "LGPL-3.0-only"
    if "gnu general public license" in lowered:
        if "version 3" in lowered:
            return "GPL-3.0-only"
        if "version 2" in lowered:
            return "GPL-2.0-only"
        return "GPL-unknown"
    if "apache license" in lowered and (
        "version 2.0" in lowered or "apache-2.0" in lowered
    ):
        return "Apache-2.0"
    if "redistribution and use in source and binary forms" in lowered:
        if "neither the name" in lowered and "may be used to endorse" in lowered:
            return "BSD-3-Clause"
        return "BSD-2-Clause"
    if (
        "mit license" in lowered
        or "permission is hereby granted, free of charge" in lowered
    ) and "the software is provided" in lowered:
        return "MIT"
    spdx_match = re.search(r"spdx-license-identifier:\s*([A-Za-z0-9.+-]+)", text)
    if spdx_match:
        token = spdx_match.group(1)
        aliases = {"MIT": "MIT", "BSD-3-Clause": "BSD-3-Clause", "Apache-2.0": "Apache-2.0"}
        if token in aliases:
            return aliases[token]
        return token
    return None


def _pyproject_license(path: Path) -> tuple[str | None, str]:
    try:
        data = tomllib.loads(path.read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError) as exc:
        return None, f"pyproject.toml illisible: {exc}"
    project = data.get("project")
    if not isinstance(project, dict):
        return None, "pyproject.toml sans table project"
    raw = project.get("license")
    if isinstance(raw, str):
        expression = raw.strip()
        if expression in PERMISSIVE_SPDX:
            return expression, "licence SPDX explicite dans pyproject.toml"
        return None, f"licence pyproject.toml non permissive: {expression!r}"
    if isinstance(raw, dict):
        text = raw.get("text")
        if isinstance(text, str) and text.strip() in PERMISSIVE_SPDX:
            return text.strip(), "licence SPDX explicite dans pyproject.toml"
        file_name = raw.get("file")
        if isinstance(file_name, str) and file_name.strip():
            return None, f"licence pyproject.toml par fichier non auditee: {file_name!r}"
        return None, "champ license pyproject.toml non reconnu"
    # Ancienne convention classifiers (seulement si aucun fichier LICENSE).
    classifiers = project.get("classifiers", [])
    if isinstance(classifiers, list):
        for classifier in classifiers:
            if not isinstance(classifier, str):
                continue
            if classifier.endswith("License :: OSI Approved :: MIT License"):
                return "MIT", "classifier OSI MIT dans pyproject.toml"
            if classifier.endswith("License :: OSI Approved :: BSD License"):
                return "BSD-3-Clause", "classifier OSI BSD dans pyproject.toml"
            if classifier.endswith("License :: OSI Approved :: Apache Software License"):
                return "Apache-2.0", "classifier OSI Apache dans pyproject.toml"
    return None, "aucune licence permissive identifiable dans pyproject.toml"


def audit_license(repo_dir: str | Path, *, repo: str = "") -> LicenseAudit:
    """Audite la licence d'un depot et applique le mapping SPDX strict.

    Tout depot sans licence permissive claire (MIT, BSD-3-Clause, Apache-2.0)
    est rejete/mis en quarantaine avec un motif deterministe.
    """
    root = Path(repo_dir)
    if not root.is_dir():
        return LicenseAudit(
            repo=repo,
            spdx=None,
            source_path=None,
            resolved=False,
            quarantined=True,
            reason="depot introuvable",
        )
    findings: list[tuple[str, str, str]] = []
    unresolved_files: list[str] = []
    for filename in LICENSE_FILENAMES:
        candidate = root / filename
        if not candidate.is_file():
            continue
        try:
            text = candidate.read_text(encoding="utf-8", errors="replace")
        except OSError as exc:
            unresolved_files.append(f"{filename}: {exc}")
            continue
        spdx = detect_spdx_license(text)
        if spdx is None:
            unresolved_files.append(f"{filename}: licence non reconnue")
            continue
        findings.append((filename, spdx, text))
    if findings:
        rejected = [
            (filename, spdx)
            for filename, spdx, _ in findings
            if spdx not in PERMISSIVE_SPDX
        ]
        if rejected:
            filename, spdx = rejected[0]
            return LicenseAudit(
                repo=repo,
                spdx=spdx,
                source_path=filename,
                resolved=True,
                quarantined=True,
                reason=f"licence non permissive rejetee: {spdx} ({filename})",
            )
        if unresolved_files:
            return LicenseAudit(
                repo=repo,
                spdx=None,
                source_path=None,
                resolved=False,
                quarantined=True,
                reason="; ".join(sorted(unresolved_files)),
            )
        distinct = sorted({spdx for _, spdx, _ in findings})
        if len(distinct) > 1:
            return LicenseAudit(
                repo=repo,
                spdx=None,
                source_path=None,
                resolved=False,
                quarantined=True,
                reason=f"licences contradictoires: {distinct}",
            )
        filename, spdx, _ = findings[0]
        return LicenseAudit(
            repo=repo,
            spdx=spdx,
            source_path=filename,
            resolved=True,
            quarantined=False,
            reason=f"licence permissive verifiee: {spdx} ({filename})",
        )
    if unresolved_files:
        return LicenseAudit(
            repo=repo,
            spdx=None,
            source_path=None,
            resolved=False,
            quarantined=True,
            reason="; ".join(sorted(unresolved_files)),
        )
    pyproject = root / "pyproject.toml"
    if pyproject.is_file():
        spdx, reason = _pyproject_license(pyproject)
        if spdx is not None and spdx in PERMISSIVE_SPDX:
            return LicenseAudit(
                repo=repo,
                spdx=spdx,
                source_path="pyproject.toml",
                resolved=True,
                quarantined=False,
                reason=reason,
            )
        return LicenseAudit(
            repo=repo,
            spdx=spdx,
            source_path="pyproject.toml",
            resolved=False,
            quarantined=True,
            reason=reason,
        )
    return LicenseAudit(
        repo=repo,
        spdx=None,
        source_path=None,
        resolved=False,
        quarantined=True,
        reason="aucun fichier de licence ni pyproject.toml exploitable",
    )


def exclusion_reason(relative_path: str | Path, text: str | None = None) -> str | None:
    """Regle deterministe d'exclusion des fichiers generes/tests triviaux."""
    path = Path(relative_path)
    lowered_parts = {part.lower() for part in path.parts}
    for part in sorted(lowered_parts & EXCLUDED_DIR_PARTS):
        return f"excluded_dir:{part}"
    name = path.name.lower()
    if name.startswith("test_") or name.endswith("_test.py") or name == "conftest.py":
        return "test_file"
    if name in {"noxfile.py", "setup.py"}:
        return "build_script"
    if name.endswith("_pb2.py") or name.endswith("_pb2_grpc.py"):
        return "generated_protobuf"
    if text is not None and GENERATED_HEADER_RE.search(text[:2000]):
        return "generated_header"
    return None


def _sha256(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def _make_function_id(
    repo: str, commit: str, file_path: str, qualname: str, start_line: int
) -> str:
    payload = f"{repo}|{commit}|{file_path}|{qualname}|{start_line}"
    digest = _sha256(payload)[:12]
    return f"{repo}:{commit[:12]}:{file_path}:{qualname}#{digest}"


def _meaningful_statements(body: list[ast.stmt]) -> list[ast.stmt]:
    meaningful: list[ast.stmt] = []
    for index, stmt in enumerate(body):
        if (
            index == 0
            and isinstance(stmt, ast.Expr)
            and isinstance(stmt.value, ast.Constant)
            and isinstance(stmt.value.value, str)
        ):
            continue
        if isinstance(stmt, ast.Pass):
            continue
        meaningful.append(stmt)
    return meaningful


def _source_slice(lines: list[str], start_line: int, end_line: int) -> str:
    import textwrap

    return textwrap.dedent("\n".join(lines[start_line - 1 : end_line])).rstrip()


def _line_span(node: ast.AST) -> int:
    start = getattr(node, "lineno", 0)
    end = getattr(node, "end_lineno", start)
    return max(0, int(end) - int(start) + 1)


def _iter_functions(tree: ast.Module) -> list[tuple[ast.FunctionDef | ast.AsyncFunctionDef, str]]:
    found: list[tuple[ast.FunctionDef | ast.AsyncFunctionDef, str]] = []

    def visit_body(body: list[ast.stmt], prefix: str) -> None:
        for stmt in body:
            if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef)):
                qualname = f"{prefix}{stmt.name}"
                found.append((stmt, qualname))
                visit_body(stmt.body, f"{qualname}.<locals>.")
            elif isinstance(stmt, ast.ClassDef):
                qualname = f"{prefix}{stmt.name}"
                visit_body(stmt.body, f"{qualname}.")
            elif isinstance(
                stmt,
                (
                    ast.If,
                    ast.For,
                    ast.AsyncFor,
                    ast.While,
                    ast.With,
                    ast.AsyncWith,
                    ast.Try,
                ),
            ):
                visit_body(list(stmt.body), prefix)
                if hasattr(stmt, "orelse"):
                    visit_body(list(stmt.orelse), prefix)
                if hasattr(stmt, "finalbody"):
                    visit_body(list(stmt.finalbody), prefix)
                for handler in getattr(stmt, "handlers", []):
                    visit_body(list(handler.body), prefix)

    visit_body(tree.body, "")
    return found


def _extract_chunks(
    function: ast.FunctionDef | ast.AsyncFunctionDef,
    lines: list[str],
    *,
    repo: str,
    commit: str,
    spdx: str,
    file_path: str,
    function_id: str,
    qualname: str,
) -> list[CodeUnit]:
    raw_chunks: list[tuple[int, int, str, str]] = []
    seen_sources: set[str] = set()
    function_source = _source_slice(lines, function.lineno, function.end_lineno or function.lineno)
    seen_sources.add(function_source)

    def add_chunk(node: ast.AST, kind: str) -> None:
        start = int(getattr(node, "lineno", 0))
        end = int(getattr(node, "end_lineno", start))
        if start <= 0 or end < start:
            return
        span = end - start + 1
        if span < 2 or span > MAX_CHUNK_LINES:
            return
        source = _source_slice(lines, start, end)
        if not source or source in seen_sources:
            return
        normalized = " ".join(source.split())
        for _, _, existing_norm, _ in raw_chunks:
            if existing_norm == normalized:
                return
        seen_sources.add(source)
        raw_chunks.append((start, end, normalized, kind))

    def scan_statements(statements: list[ast.stmt]) -> None:
        if len(statements) >= MIN_SEQUENCE_STATEMENTS:
            for offset in range(0, len(statements) - MIN_SEQUENCE_STATEMENTS + 1):
                window = statements[offset : offset + MIN_SEQUENCE_STATEMENTS]
                nested_def = (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)
                if any(isinstance(stmt, nested_def) for stmt in window):
                    continue
                start = int(window[0].lineno)
                end = int(window[-1].end_lineno or window[-1].lineno)
                synthetic = ast.Module(body=[], type_ignores=[])
                synthetic.lineno = start
                synthetic.end_lineno = end
                add_chunk(synthetic, "sequence_4")
        for stmt in statements:
            if isinstance(
                stmt,
                (
                    ast.If,
                    ast.For,
                    ast.AsyncFor,
                    ast.While,
                    ast.With,
                    ast.AsyncWith,
                    ast.Try,
                ),
            ):
                meaningful = _meaningful_statements(list(stmt.body))
                if meaningful:
                    add_chunk(stmt, f"control_{type(stmt).__name__.lower()}")
                for attr in ("body", "orelse", "finalbody"):
                    nested = getattr(stmt, attr, None)
                    if isinstance(nested, list):
                        scan_statements(nested)
                for handler in getattr(stmt, "handlers", []):
                    scan_statements(list(handler.body))

    scan_statements(list(function.body))
    raw_chunks.sort(key=lambda item: (item[0], item[1], item[3], item[2]))
    chunks: list[CodeUnit] = []
    for index, (start, end, _, kind) in enumerate(raw_chunks[:MAX_CHUNKS_PER_FUNCTION]):
        source = _source_slice(lines, start, end)
        chunks.append(
            CodeUnit(
                repo=repo,
                commit=commit,
                spdx=spdx,
                file_path=file_path,
                function_id=function_id,
                chunk_id=f"{function_id}:chunk:{index:02d}",
                parent_function_id=function_id,
                name=f"{qualname}:chunk:{index:02d}",
                qualname=qualname,
                kind="chunk",
                source=source,
                start_line=start,
                end_line=end,
                stratum="oss_chunk",
                is_business_code=True,
                is_async=isinstance(function, ast.AsyncFunctionDef),
                chunk_kind=kind,
                module_file=file_path,
            )
        )
    return chunks


def extract_units_from_source(
    source: str,
    *,
    repo: str,
    commit: str,
    spdx: str,
    file_path: str,
    include_chunks: bool = True,
) -> list[CodeUnit]:
    """Extrait AST les fonctions completes et les chunks intra-fonction."""
    if spdx not in PERMISSIVE_SPDX:
        raise CollectorError(f"Licence non permissive pour extraction: {spdx!r}")
    try:
        tree = ast.parse(source, filename=file_path)
    except SyntaxError as exc:
        raise CollectorError(f"Syntaxe invalide dans {file_path}: {exc}") from exc
    lines = source.splitlines()
    units: list[CodeUnit] = []
    for function, qualname in _iter_functions(tree):
        meaningful = _meaningful_statements(list(function.body))
        if not meaningful:
            continue
        if len(meaningful) == 1 and isinstance(meaningful[0], ast.Pass):
            continue
        if len(meaningful) == 1 and isinstance(meaningful[0], ast.Expr) and isinstance(
            meaningful[0].value, ast.Constant
        ):
            continue
        start = int(function.lineno)
        end = int(function.end_lineno or start)
        span = end - start + 1
        if span > MAX_FUNCTION_LINES:
            continue
        if len(function.args.args) + len(function.args.kwonlyargs) > MAX_FUNCTION_PARAMS:
            continue
        function_source = _source_slice(lines, start, end)
        if not function_source.strip():
            continue
        function_id = _make_function_id(repo, commit, file_path, qualname, start)
        units.append(
            CodeUnit(
                repo=repo,
                commit=commit,
                spdx=spdx,
                file_path=file_path,
                function_id=function_id,
                chunk_id=f"{function_id}:full",
                parent_function_id=None,
                name=function.name,
                qualname=qualname,
                kind="function",
                source=function_source,
                start_line=start,
                end_line=end,
                stratum="oss_function",
                is_business_code=True,
                is_async=isinstance(function, ast.AsyncFunctionDef),
                chunk_kind=None,
                module_file=file_path,
            )
        )
        if include_chunks:
            units.extend(
                _extract_chunks(
                    function,
                    lines,
                    repo=repo,
                    commit=commit,
                    spdx=spdx,
                    file_path=file_path,
                    function_id=function_id,
                    qualname=qualname,
                )
            )
    return units


def collect_repository(
    repo_dir: str | Path,
    *,
    repo: str,
    slug: str = "",
    commit: str,
    license_audit: LicenseAudit | None = None,
    include_chunks: bool = True,
) -> RepositoryCollection:
    """Collecte un depot local apres audit de licence strict."""
    root = Path(repo_dir)
    audit = license_audit if license_audit is not None else audit_license(root, repo=repo)
    collection = RepositoryCollection(
        repo=repo,
        slug=slug or repo,
        commit=commit,
        spdx=audit.spdx if audit.resolved and not audit.quarantined else None,
        license_audit=audit,
        stats={
            "files_scanned": 0,
            "files_excluded": 0,
            "files_failed": 0,
            "functions": 0,
            "chunks": 0,
        },
    )
    if audit.quarantined or audit.spdx not in PERMISSIVE_SPDX:
        collection.stats["quarantined_repo"] = 1
        return collection
    for path in sorted(root.rglob("*.py")):
        if not path.is_file():
            continue
        rel = path.relative_to(root).as_posix()
        collection.stats["files_scanned"] += 1
        try:
            text = path.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError) as exc:
            collection.failed_files[rel] = f"lecture: {exc}"
            collection.stats["files_failed"] += 1
            continue
        reason = exclusion_reason(rel, text)
        if reason is not None:
            collection.excluded_files[rel] = reason
            collection.stats["files_excluded"] += 1
            continue
        try:
            units = extract_units_from_source(
                text,
                repo=repo,
                commit=commit,
                spdx=audit.spdx,
                file_path=rel,
                include_chunks=include_chunks,
            )
        except CollectorError as exc:
            collection.failed_files[rel] = str(exc)
            collection.stats["files_failed"] += 1
            continue
        for unit in units:
            if unit.kind == "function":
                collection.stats["functions"] += 1
            elif unit.kind == "chunk":
                collection.stats["chunks"] += 1
        collection.units.extend(units)
    return collection


def clone_pinned_repository(
    url: str,
    destination: str | Path,
    *,
    expected_commit: str | None = None,
    git_bin: str = "git",
) -> str:
    """Clone shallow (--depth 1) et verifie/epingle un commit SHA explicite."""
    dest = Path(destination)
    if dest.exists():
        shutil.rmtree(dest)
    dest.parent.mkdir(parents=True, exist_ok=True)
    base = [git_bin, "clone", "--depth", "1", "--single-branch", url, str(dest)]
    proc = subprocess.run(base, capture_output=True, text=True, check=False)
    if proc.returncode != 0:
        raise CollectorError(f"git clone impossible pour {url}: {proc.stderr.strip()}")
    head = _git_head(dest, git_bin=git_bin)
    if expected_commit and head != expected_commit:
        fetch = subprocess.run(
            [git_bin, "-C", str(dest), "fetch", "--depth", "1", "origin", expected_commit],
            capture_output=True,
            text=True,
            check=False,
        )
        if fetch.returncode != 0:
            raise CollectorError(
                f"fetch du commit epingle {expected_commit} impossible: {fetch.stderr.strip()}"
            )
        checkout = subprocess.run(
            [git_bin, "-C", str(dest), "checkout", "--detach", "FETCH_HEAD"],
            capture_output=True,
            text=True,
            check=False,
        )
        if checkout.returncode != 0:
            raise CollectorError(
                f"checkout du commit epingle impossible: {checkout.stderr.strip()}"
            )
        head = _git_head(dest, git_bin=git_bin)
        if head != expected_commit:
            raise CollectorError(
                f"commit resolutoire divergent: {head} != {expected_commit}"
            )
    return head


def _git_head(repo_dir: Path, *, git_bin: str = "git") -> str:
    proc = subprocess.run(
        [git_bin, "-C", str(repo_dir), "rev-parse", "HEAD"],
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        raise CollectorError(f"rev-parse HEAD impossible: {proc.stderr.strip()}")
    return proc.stdout.strip()


def _copy_pruned_sources(
    repo_dir: Path,
    destination: Path,
) -> tuple[dict[str, int], dict[str, str]]:
    """Copie uniquement les fichiers Python non exclus (pas de .git brut)."""
    stats = {"files_copied": 0, "files_excluded": 0}
    excluded: dict[str, str] = {}
    if destination.exists():
        shutil.rmtree(destination)
    destination.mkdir(parents=True, exist_ok=True)
    for path in sorted(repo_dir.rglob("*.py")):
        if not path.is_file():
            continue
        rel = path.relative_to(repo_dir)
        rel_posix = rel.as_posix()
        try:
            text = path.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError):
            excluded[rel_posix] = "lecture"
            stats["files_excluded"] += 1
            continue
        reason = exclusion_reason(rel, text)
        if reason is not None:
            excluded[rel_posix] = reason
            stats["files_excluded"] += 1
            continue
        target = destination / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text, encoding="utf-8")
        stats["files_copied"] += 1
    return stats, excluded


def prepare_pinned_repositories(
    work_dir: str | Path,
    *,
    repos: tuple[dict[str, str], ...] | list[dict[str, str]] = DEFAULT_REPOS,
    allow_clone: bool = True,
) -> dict[str, Any]:
    """Prepare des sources Python pruned sous ``work_dir`` avec commits/baux.

    Un manifeste ``work_dir/repos_manifest.json`` rend l'operation idempotente:
    si les sources existent deja pour le meme commit, aucun reseau n'est utilise.
    Les depots bruts (.git, tests, docs) ne sont pas conserves.
    """
    work = Path(work_dir)
    work.mkdir(parents=True, exist_ok=True)
    sources_root = work / "sources"
    sources_root.mkdir(parents=True, exist_ok=True)
    manifest_path = work / "repos_manifest.json"
    existing: dict[str, Any] = {}
    if manifest_path.is_file():
        import json

        try:
            loaded = json.loads(manifest_path.read_text(encoding="utf-8"))
            if isinstance(loaded, dict) and isinstance(loaded.get("repos"), dict):
                existing = loaded["repos"]
        except (OSError, ValueError):
            existing = {}
    entries: dict[str, Any] = {}
    temporary_root = work / "tmp_clone"
    if temporary_root.exists():
        shutil.rmtree(temporary_root)
    for spec in repos:
        name = spec["name"]
        slug = spec["slug"]
        url = spec["url"]
        expected_commit = spec.get("commit") or None
        existing_entry = existing.get(name)
        source_dir = sources_root / name
        if (
            isinstance(existing_entry, dict)
            and existing_entry.get("commit") == expected_commit
            and existing_entry.get("source_dir") == f"sources/{name}"
            and source_dir.is_dir()
            and existing_entry.get("spdx") in PERMISSIVE_SPDX
        ):
            entries[name] = existing_entry
            continue
        if not allow_clone:
            if source_dir.is_dir():
                audit = audit_license(source_dir, repo=name)
                if audit.quarantined or audit.spdx not in PERMISSIVE_SPDX:
                    entries[name] = {
                        "slug": slug,
                        "url": url,
                        "commit": expected_commit or "unknown",
                        "spdx": audit.spdx,
                        "license_audit": audit.to_dict(),
                        "source_dir": None,
                        "quarantined": True,
                        "stats": {"files_copied": 0, "files_excluded": 0},
                        "excluded_files": {},
                    }
                    continue
                # Audit SPDX d'un repertoire deja pruned via pyproject non copie:
                # on se fie au manifeste existant s'il est coherent.
                if not isinstance(existing_entry, dict):
                    raise CollectorError(
                        f"sources {name} presentes sans manifeste exploitable"
                    )
                entries[name] = existing_entry
                continue
            raise CollectorError(f"depot {name} absent et allow_clone=False")
        clone_dir = temporary_root / name
        commit = clone_pinned_repository(url, clone_dir, expected_commit=expected_commit)
        audit_repo = audit_license(clone_dir, repo=name)
        if audit_repo.quarantined or audit_repo.spdx not in PERMISSIVE_SPDX:
            entries[name] = {
                "slug": slug,
                "url": url,
                "commit": commit,
                "spdx": audit_repo.spdx,
                "license_audit": audit_repo.to_dict(),
                "source_dir": None,
                "quarantined": True,
                "stats": {"files_copied": 0, "files_excluded": 0},
                "excluded_files": {},
            }
            shutil.rmtree(clone_dir, ignore_errors=True)
            continue
        copy_stats, excluded = _copy_pruned_sources(clone_dir, source_dir)
        # Copie les fichiers de licence pour tracabilite/audit hors ligne.
        for filename in LICENSE_FILENAMES:
            candidate = clone_dir / filename
            if candidate.is_file():
                shutil.copy2(candidate, source_dir / filename)
        shutil.rmtree(clone_dir, ignore_errors=True)
        entries[name] = {
            "slug": slug,
            "url": url,
            "commit": commit,
            "requested_commit": expected_commit,
            "commit_verified": bool(expected_commit is None or commit == expected_commit),
            "spdx": audit_repo.spdx,
            "license_audit": audit_repo.to_dict(),
            "source_dir": f"sources/{name}",
            "quarantined": False,
            "stats": copy_stats,
            "excluded_files": excluded,
        }
    shutil.rmtree(temporary_root, ignore_errors=True)
    for unused_name in sorted(set(entries) - {spec["name"] for spec in repos}):
        entries.pop(unused_name, None)
    manifest = {
        "repos": entries,
        "allowed_spdx": list(ALLOWED_SPDX),
        "repos_count": len(entries),
        "admitted_repos": sorted(
            name for name, entry in entries.items() if not entry.get("quarantined")
        ),
        "quarantined_repos": sorted(
            name for name, entry in entries.items() if entry.get("quarantined")
        ),
    }
    _write_json_atomic(manifest_path, manifest)
    return manifest


def collect_prepared_repositories(
    work_dir: str | Path,
    manifest: dict[str, Any] | None = None,
    *,
    include_chunks: bool = True,
) -> tuple[list[RepositoryCollection], dict[str, Any]]:
    """Collecte les sources pruned preparees et retourne collections + manifeste."""
    work = Path(work_dir)
    import json

    if manifest is None:
        manifest_path = work / "repos_manifest.json"
        if not manifest_path.is_file():
            raise CollectorError(f"Manifeste de depots introuvable: {manifest_path}")
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    entries = manifest.get("repos", {})
    collections: list[RepositoryCollection] = []
    for name in sorted(entries):
        entry = entries[name]
        commit = str(entry.get("commit", "unknown"))
        audit = LicenseAudit(
            repo=name,
            spdx=entry.get("spdx"),
            source_path=(entry.get("license_audit") or {}).get("source_path"),
            resolved=bool((entry.get("license_audit") or {}).get("resolved", False)),
            quarantined=bool(entry.get("quarantined", True)),
            reason=str((entry.get("license_audit") or {}).get("reason", "")),
        )
        if entry.get("quarantined") or entry.get("source_dir") is None:
            collections.append(
                RepositoryCollection(
                    repo=name,
                    slug=str(entry.get("slug", name)),
                    commit=commit,
                    spdx=None,
                    license_audit=audit,
                    stats={"quarantined_repo": 1},
                )
            )
            continue
        source_dir = work / str(entry["source_dir"])
        collection = collect_repository(
            source_dir,
            repo=name,
            slug=str(entry.get("slug", name)),
            commit=commit,
            license_audit=audit,
            include_chunks=include_chunks,
        )
        collections.append(collection)
    return collections, manifest


PINNED_REPOS = DEFAULT_REPOS
audit_repository = audit_license
extract_units = extract_units_from_source
prepare_repositories = prepare_pinned_repositories


def _write_json_atomic(path: Path, payload: Any) -> None:
    import json
    import tempfile

    path.parent.mkdir(parents=True, exist_ok=True)
    text = json.dumps(payload, indent=2, sort_keys=True, ensure_ascii=False) + "\n"
    fd, tmp = tempfile.mkstemp(prefix=".tmp-", suffix=".json", dir=path.parent)
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as handle:
            handle.write(text)
        os.replace(tmp, path)
    except Exception:
        Path(tmp).unlink(missing_ok=True)
        raise
