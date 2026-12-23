"""Extracteur deterministe d'historique Git reel (refactor & perf) sans execution.

Clone shallow sans checkout, audite la licence SPDX aux deux revisions via
``collector.audit_license``, lit uniquement les blobs Python parent/enfant via
``git diff-tree --raw`` + ``git cat-file --batch`` puis apparie:

* fonctions renommees/refactorisees (nom qualifie ou meilleur voisin 5-grammes
  AST >= 0.65),
* blocs intra-fonction extraits vers une nouvelle fonction helper,
* paires avant/apres de commits ``perf|optim|vectoriz``.

Aucune cible n'est importee ni executee sur l'hote. Le clone brut ``.git`` est
supprime immediatement apres l'extraction du manifeste JSONL.
"""

from __future__ import annotations

import ast
import builtins
import hashlib
import io
import json
import keyword
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import tokenize
from collections.abc import Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from sci_data.collector import (
    LICENSE_FILENAMES,
    PERMISSIVE_SPDX,
    LicenseAudit,
    audit_license,
    exclusion_reason,
)

GIT_COMMIT_GREP = r"refactor|dedup|extract|perf|optim|vectoriz|cleanup"
PERF_GREP = re.compile(r"perf|optim|vectoriz", re.IGNORECASE)
NGRAM_SIZE = 5
SIMILARITY_THRESHOLD = 0.65
AMBIGUITY_MARGIN = 0.05
DEFAULT_DEPTH = 200
_GIT_ENV = {
    **os.environ,
    "GIT_TERMINAL_PROMPT": "0",
    "GIT_PAGER": "cat",
    "GIT_ASKPASS": "true",
    "GIT_CONFIG_NOSYSTEM": "1",
}
_FORBIDDEN_FEATURES = (ast.Global, ast.Nonlocal, ast.AsyncFunctionDef)


class GitMinerError(Exception):
    """Erreur de clonage, lecture Git ou extraction AST."""


@dataclass(frozen=True)
class FunctionInfo:
    name: str
    qualname: str
    source: str
    start_line: int
    end_line: int
    prelude: str
    resolved: bool
    arity: int
    ngrams: frozenset[tuple[str, ...]]

    def to_dict(self) -> dict[str, Any]:
        return {
            "name": self.name,
            "qualname": self.qualname,
            "source": self.source,
            "start_line": self.start_line,
            "end_line": self.end_line,
            "prelude": self.prelude,
            "resolved": self.resolved,
            "arity": self.arity,
        }


@dataclass
class GitMinerStats:
    repo: str
    clone_depth: int = DEFAULT_DEPTH
    commits_scanned: int = 0
    matching_commits: int = 0
    commits_used: int = 0
    licenses_checked: int = 0
    license_rejections: int = 0
    pairs_emitted: int = 0
    refactor_pairs: int = 0
    extract_pairs: int = 0
    rename_pairs: int = 0
    perf_pairs: int = 0
    duration_s: float = 0.0
    notes: list[str] = field(default_factory=list)

    def to_dict(self) -> dict[str, Any]:
        return {
            "repo": self.repo,
            "clone_depth": self.clone_depth,
            "commits_scanned": self.commits_scanned,
            "matching_commits": self.matching_commits,
            "commits_used": self.commits_used,
            "licenses_checked": self.licenses_checked,
            "license_rejections": self.license_rejections,
            "pairs_emitted": self.pairs_emitted,
            "refactor_pairs": self.refactor_pairs,
            "extract_pairs": self.extract_pairs,
            "rename_pairs": self.rename_pairs,
            "perf_pairs": self.perf_pairs,
            "duration_s": round(self.duration_s, 3),
            "notes": list(self.notes),
        }


def _run_git(
    args: Sequence[str],
    *,
    git_bin: str = "git",
    input_bytes: bytes | None = None,
    timeout_s: float = 120.0,
) -> subprocess.CompletedProcess[bytes]:
    try:
        return subprocess.run(
            [git_bin, *args],
            input=input_bytes,
            capture_output=True,
            env=_GIT_ENV,
            timeout=timeout_s,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise GitMinerError(f"git {args[:3]} impossible: {exc}") from exc


def _resolve_remote_head(url: str, *, git_bin: str = "git") -> str:
    proc = _run_git(["ls-remote", url, "HEAD"], git_bin=git_bin, timeout_s=60.0)
    if proc.returncode != 0:
        raise GitMinerError(
            f"ls-remote {url} impossible: {proc.stderr.decode('utf-8', errors='replace')[:300]}"
        )
    line = proc.stdout.decode("utf-8", errors="replace").strip().splitlines()
    if not line:
        raise GitMinerError(f"ls-remote {url} vide")
    return line[0].split()[0]


def resolve_repository_head(url: str, *, git_bin: str = "git") -> str:
    """Resout et renvoie le SHA HEAD distant pour epingler un depot."""
    return _resolve_remote_head(url, git_bin=git_bin)


def _clone_shallow_no_checkout(
    url: str,
    destination: Path,
    *,
    depth: int = DEFAULT_DEPTH,
    git_bin: str = "git",
    expected_commit: str | None = None,
) -> str:
    if destination.exists():
        shutil.rmtree(destination)
    destination.parent.mkdir(parents=True, exist_ok=True)
    is_local = Path(url).exists()
    command = ["clone", "--no-checkout", "--no-tags", "--depth", str(depth)]
    if not is_local:
        command.insert(1, "--filter=blob:none")
    command.extend([url, str(destination)])
    proc = _run_git(command, git_bin=git_bin, timeout_s=180.0)
    if proc.returncode != 0:
        raise GitMinerError(
            "git clone impossible: " + proc.stderr.decode("utf-8", errors="replace")[:400]
        )
    if expected_commit:
        head = _run_git(
            ["-C", str(destination), "rev-parse", "HEAD"], git_bin=git_bin
        ).stdout.decode().strip()
        if head != expected_commit:
            _run_git(
                [
                    "-C",
                    str(destination),
                    "fetch",
                    "--depth",
                    str(depth),
                    "origin",
                    expected_commit,
                ],
                git_bin=git_bin,
                timeout_s=180.0,
            )
            checkout = _run_git(
                ["-C", str(destination), "checkout", "--detach", "FETCH_HEAD"],
                git_bin=git_bin,
            )
            if checkout.returncode != 0:
                raise GitMinerError("checkout du commit epingle impossible")
    return _run_git(
        ["-C", str(destination), "rev-parse", "HEAD"], git_bin=git_bin
    ).stdout.decode().strip()


def _read_blob_from_revision(
    repo_dir: Path, revision: str, filename: str, *, git_bin: str = "git"
) -> str | None:
    proc = _run_git(
        ["-C", str(repo_dir), "cat-file", "-p", f"{revision}:{filename}"],
        git_bin=git_bin,
        timeout_s=30.0,
    )
    if proc.returncode != 0:
        return None
    return proc.stdout.decode("utf-8", errors="replace")


def _license_audit_at_revision(
    repo_dir: Path,
    revision: str,
    repo_name: str,
    cache: dict[str, LicenseAudit],
    *,
    git_bin: str = "git",
    tmp_root: Path,
) -> LicenseAudit:
    if revision in cache:
        return cache[revision]
    temp_dir = Path(tempfile.mkdtemp(prefix="git-miner-license-", dir=tmp_root))
    try:
        found = False
        for filename in LICENSE_FILENAMES:
            text = _read_blob_from_revision(repo_dir, revision, filename, git_bin=git_bin)
            if text is None:
                continue
            target = temp_dir / filename
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(text, encoding="utf-8")
            found = True
        pyproject = _read_blob_from_revision(
            repo_dir, revision, "pyproject.toml", git_bin=git_bin
        )
        if pyproject is not None:
            (temp_dir / "pyproject.toml").write_text(pyproject, encoding="utf-8")
            found = True
        if not found:
            audit = LicenseAudit(
                repo=repo_name,
                spdx=None,
                source_path=None,
                resolved=False,
                quarantined=True,
                reason="aucun fichier de licence a la revision",
            )
        else:
            audit = audit_license(temp_dir, repo=repo_name)
        cache[revision] = audit
        return audit
    finally:
        shutil.rmtree(temp_dir, ignore_errors=True)


def _tokens_for_ngrams(source: str) -> tuple[str, ...]:
    tokens: list[str] = []
    try:
        stream = tokenize.generate_tokens(io.StringIO(source).readline)
        for tok in stream:
            if tok.type in {
                tokenize.NAME,
                tokenize.OP,
                tokenize.NUMBER,
                tokenize.STRING,
            }:
                text = tok.string
                if tok.type == tokenize.NAME:
                    if keyword.iskeyword(text) or text in dir(builtins):
                        tokens.append(text)
                    else:
                        tokens.append("NAME")
                elif tok.type == tokenize.NUMBER:
                    tokens.append("NUMBER")
                elif tok.type == tokenize.STRING:
                    tokens.append("STRING")
                else:
                    tokens.append(text)
    except (tokenize.TokenError, IndentationError):
        tokens = re.findall(r"[A-Za-z_]+|[0-9]+|[^\sA-Za-z_0-9]", source)
    return tuple(tokens)


def _ngrams(source: str, n: int = NGRAM_SIZE) -> frozenset[tuple[str, ...]]:
    tokens = _tokens_for_ngrams(source)
    if not tokens:
        return frozenset()
    if len(tokens) < n:
        return frozenset({tuple(tokens)})
    return frozenset(tuple(tokens[index : index + n]) for index in range(len(tokens) - n + 1))


def ngram_jaccard(left: str, right: str, *, n: int = NGRAM_SIZE) -> float:
    left_grams = _ngrams(left, n)
    right_grams = _ngrams(right, n)
    if not left_grams and not right_grams:
        return 0.0
    union = left_grams | right_grams
    if not union:
        return 0.0
    return len(left_grams & right_grams) / len(union)


def _meaningful_statements(body: Sequence[ast.stmt]) -> list[ast.stmt]:
    result: list[ast.stmt] = []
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
        result.append(stmt)
    return result


def _literal_assignment(node: ast.Assign | ast.AnnAssign) -> bool:
    value = node.value
    if value is None:
        return False

    def _ok(expr: ast.AST) -> bool:
        if isinstance(expr, ast.Constant):
            return True
        if isinstance(expr, ast.UnaryOp) and isinstance(expr.op, (ast.USub, ast.UAdd)):
            return isinstance(expr.operand, ast.Constant)
        if isinstance(expr, (ast.List, ast.Tuple, ast.Set)):
            return all(_ok(item) for item in expr.elts)
        if isinstance(expr, ast.Dict):
            return all(
                key is not None and _ok(key) and _ok(item)
                for key, item in zip(expr.keys, expr.values, strict=True)
            )
        return isinstance(expr, ast.Name) and expr.id in {"None", "True", "False"}

    return _ok(value)


def _loads_of(node: ast.AST) -> set[str]:
    return {
        child.id
        for child in ast.walk(node)
        if isinstance(child, ast.Name) and isinstance(child.ctx, ast.Load)
    }


def _locals_of(node: ast.AST) -> set[str]:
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
        elif (
            isinstance(child, ast.ExceptHandler) and child.name
        ) or (
            isinstance(child, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef))
            and child is not node
        ):
            names.add(child.name)
    return names


class _ModuleEnv:
    def __init__(self, source: str) -> None:
        self.imports: dict[str, str] = {}
        self.constants: dict[str, tuple[str, int, set[str]]] = {}
        self.functions: dict[str, tuple[str, int, set[str]]] = {}
        self.valid = False
        try:
            tree = ast.parse(source)
        except SyntaxError:
            return
        self.valid = True
        stdlib = set(sys.stdlib_module_names)
        for stmt in tree.body:
            lineno = int(getattr(stmt, "lineno", 0))
            if isinstance(stmt, ast.Import):
                for alias in stmt.names:
                    root = alias.name.split(".")[0]
                    if root not in stdlib:
                        continue
                    binding = alias.asname or root
                    text = (
                        f"import {alias.name} as {alias.asname}"
                        if alias.asname
                        else f"import {alias.name}"
                    )
                    self.imports[binding] = text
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
                    self.imports[binding] = (
                        f"from {stmt.module} import {alias.name}{suffix}"
                    )
            elif isinstance(stmt, (ast.Assign, ast.AnnAssign)):
                targets = (
                    list(stmt.targets) if isinstance(stmt, ast.Assign) else [stmt.target]
                )
                if not all(isinstance(target, ast.Name) for target in targets):
                    continue
                if not _literal_assignment(stmt):
                    continue
                deps = _loads_of(stmt.value) - {
                    target.id for target in targets if isinstance(target, ast.Name)
                }
                text = ast.unparse(stmt)
                for target in targets:
                    assert isinstance(target, ast.Name)
                    self.constants[target.id] = (text, lineno, deps)
            elif isinstance(stmt, ast.FunctionDef):
                if stmt.decorator_list:
                    continue
                deps = _loads_of(stmt) - _locals_of(stmt)
                self.functions[stmt.name] = (ast.unparse(stmt), lineno, deps)

    def prelude_for(self, node: ast.FunctionDef, name: str) -> tuple[str, bool]:
        if not self.valid:
            return "", False
        builtin_names = set(dir(builtins)) | {"__name__", "__file__"}
        unresolved = _loads_of(node) - _locals_of(node) - builtin_names
        queue = sorted(unresolved)
        seen: set[str] = set()
        used_imports: set[str] = set()
        used_constants: set[str] = set()
        used_helpers: set[str] = set()
        while queue:
            symbol = queue.pop(0)
            if symbol in seen:
                continue
            seen.add(symbol)
            if symbol in self.imports:
                used_imports.add(symbol)
                continue
            if symbol in self.constants:
                text, _, deps = self.constants[symbol]
                used_constants.add(symbol)
                queue.extend(sorted(deps - builtin_names - seen))
                continue
            if symbol in self.functions and symbol != name:
                text, _, deps = self.functions[symbol]
                used_helpers.add(symbol)
                if len(used_helpers) > 6:
                    return "", False
                queue.extend(sorted(deps - builtin_names - seen))
                continue
            return "", False
        lines: list[str] = []
        for import_text in sorted({self.imports[item] for item in used_imports}):
            lines.append(import_text)
        definitions: list[tuple[int, int, str]] = []
        for symbol in used_constants:
            text, lineno, _ = self.constants[symbol]
            definitions.append((lineno, 0, text))
        for symbol in used_helpers:
            text, lineno, _ = self.functions[symbol]
            definitions.append((lineno, 1, text))
        definitions.sort()
        lines.extend(text for _, _, text in definitions)
        prelude = "\n".join(lines).strip()
        if len(prelude.splitlines()) > 260:
            return "", False
        return prelude, True


def _iter_functions(tree: ast.Module) -> list[tuple[ast.FunctionDef | ast.AsyncFunctionDef, str]]:
    found: list[tuple[ast.FunctionDef | ast.AsyncFunctionDef, str]] = []

    def visit(body: Sequence[ast.stmt], prefix: str) -> None:
        for stmt in body:
            if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef)):
                qualname = f"{prefix}{stmt.name}"
                found.append((stmt, qualname))
                visit(stmt.body, f"{qualname}.<locals>.")
            elif isinstance(stmt, ast.ClassDef):
                qualname = f"{prefix}{stmt.name}"
                visit(stmt.body, f"{qualname}.")
            elif isinstance(
                stmt,
                (ast.If, ast.For, ast.AsyncFor, ast.While, ast.With, ast.AsyncWith, ast.Try),
            ):
                visit(list(stmt.body), prefix)
                if hasattr(stmt, "orelse"):
                    visit(list(stmt.orelse), prefix)
                if hasattr(stmt, "finalbody"):
                    visit(list(stmt.finalbody), prefix)
                for handler in getattr(stmt, "handlers", []):
                    visit(list(handler.body), prefix)

    visit(tree.body, "")
    return found


def extract_blob_functions(source: str, *, file_path: str = "") -> list[FunctionInfo]:
    """Extrait les fonctions AST d'un blob sans l'executer."""
    if not source.strip():
        return []
    if exclusion_reason(file_path) is not None:
        return []
    try:
        tree = ast.parse(source, filename=file_path or "<blob>")
    except SyntaxError:
        return []
    lines = source.splitlines()
    env = _ModuleEnv(source)
    result: list[FunctionInfo] = []
    for node, qualname in _iter_functions(tree):
        if isinstance(node, ast.AsyncFunctionDef):
            continue
        if node.decorator_list:
            continue
        start = int(getattr(node, "lineno", 0))
        end = int(getattr(node, "end_lineno", start))
        if start <= 0 or end < start or end - start + 1 > 150:
            continue
        if not _meaningful_statements(list(node.body)):
            continue
        import textwrap

        function_source = textwrap.dedent("\n".join(lines[start - 1 : end])).rstrip()
        if not function_source.strip():
            continue
        prelude, resolved = env.prelude_for(node, qualname.split(".")[-1])
        arity = len(node.args.posonlyargs) + len(node.args.args) + len(node.args.kwonlyargs)
        result.append(
            FunctionInfo(
                name=node.name,
                qualname=qualname,
                source=function_source,
                start_line=start,
                end_line=end,
                prelude=prelude,
                resolved=resolved,
                arity=arity,
                ngrams=_ngrams(function_source),
            )
        )
    return result


def _parse_diff_raw(raw: bytes) -> list[dict[str, str]]:
    entries: list[dict[str, str]] = []
    for line in raw.decode("utf-8", errors="replace").splitlines():
        if not line.startswith(":"):
            continue
        parts = line.split("\t")
        if len(parts) < 2:
            continue
        header = parts[0].split()
        if len(header) < 5:
            continue
        old_sha = header[2]
        new_sha = header[3]
        status = header[4]
        if status.startswith("R") or status.startswith("C"):
            if len(parts) < 3:
                continue
            old_path, new_path = parts[1], parts[2]
        else:
            old_path = parts[1]
            new_path = parts[1]
        if not (old_path.endswith(".py") or new_path.endswith(".py")):
            continue
        entries.append(
            {
                "old_sha": old_sha,
                "new_sha": new_sha,
                "status": status,
                "old_path": old_path,
                "new_path": new_path,
            }
        )
    return entries


def _read_blobs_batch(
    repo_dir: Path, shas: Iterable[str], *, git_bin: str = "git"
) -> dict[str, str]:
    wanted = sorted({sha for sha in shas if sha and not set(sha) <= {"0"}})
    if not wanted:
        return {}
    payload = ("\n".join(wanted) + "\n").encode("utf-8")
    proc = _run_git(
        ["-C", str(repo_dir), "cat-file", "--batch"],
        git_bin=git_bin,
        input_bytes=payload,
        timeout_s=120.0,
    )
    if proc.returncode != 0:
        raise GitMinerError(
            "git cat-file --batch: "
            + proc.stderr.decode("utf-8", errors="replace")[:300]
        )
    data = proc.stdout
    offset = 0
    blobs: dict[str, str] = {}
    for sha in wanted:
        newline = data.find(b"\n", offset)
        if newline < 0:
            break
        header = data[offset:newline].decode("utf-8", errors="replace").split()
        offset = newline + 1
        if len(header) < 3 or header[1] != "blob":
            continue
        try:
            size = int(header[2])
        except ValueError:
            continue
        content = data[offset : offset + size]
        offset += size
        if offset < len(data) and data[offset : offset + 1] == b"\n":
            offset += 1
        blobs[sha] = content.decode("utf-8", errors="replace")
    return blobs


def _pair_functions(
    old_functions: Sequence[FunctionInfo],
    new_functions: Sequence[FunctionInfo],
) -> list[tuple[FunctionInfo, FunctionInfo, str, float]]:
    """Apparie fonctions par qualname puis meilleur voisin 5-grammes."""
    pairs: list[tuple[FunctionInfo, FunctionInfo, str, float]] = []
    new_by_qual = {item.qualname: index for index, item in enumerate(new_functions)}
    used_old: set[int] = set()
    used_new: set[int] = set()
    for old_index, old in enumerate(old_functions):
        new_index = new_by_qual.get(old.qualname)
        if new_index is None:
            continue
        candidate = new_functions[new_index]
        if candidate.source.strip() == old.source.strip():
            used_old.add(old_index)
            used_new.add(new_index)
            continue
        similarity = ngram_jaccard(old.source, candidate.source)
        pairs.append((old, candidate, "refactor_same_name", similarity))
        used_old.add(old_index)
        used_new.add(new_index)
    remaining_old = [
        (index, item) for index, item in enumerate(old_functions) if index not in used_old
    ]
    remaining_new = [
        (index, item) for index, item in enumerate(new_functions) if index not in used_new
    ]
    scored: list[tuple[float, int, int]] = []
    for old_index, old in remaining_old:
        for new_index, new in remaining_new:
            similarity = len(old.ngrams & new.ngrams) / max(
                1, len(old.ngrams | new.ngrams)
            )
            if similarity >= SIMILARITY_THRESHOLD:
                scored.append((similarity, old_index, new_index))
    scored.sort(key=lambda item: (-item[0], item[1], item[2]))
    taken_old: set[int] = set()
    taken_new: set[int] = set()
    for similarity, old_index, new_index in scored:
        if old_index in taken_old or new_index in taken_new:
            continue
        # Ecarte les correspondances ambigues (second meilleur trop proche).
        old_second = max(
            (
                len(old_functions[old_index].ngrams & other.ngrams)
                / max(1, len(old_functions[old_index].ngrams | other.ngrams))
                for idx, other in remaining_new
                if idx != new_index
            ),
            default=0.0,
        )
        new_second = max(
            (
                len(new_functions[new_index].ngrams & other.ngrams)
                / max(1, len(new_functions[new_index].ngrams | other.ngrams))
                for idx, other in remaining_old
                if idx != old_index
            ),
            default=0.0,
        )
        if similarity - max(old_second, new_second) < AMBIGUITY_MARGIN:
            continue
        taken_old.add(old_index)
        taken_new.add(new_index)
        pairs.append(
            (
                old_functions[old_index],
                new_functions[new_index],
                "rename_refactor",
                similarity,
            )
        )
    return pairs


def _detect_extraction(
    old: FunctionInfo, new: FunctionInfo, added_helpers: Sequence[FunctionInfo]
) -> dict[str, Any] | None:
    if not added_helpers:
        return None
    try:
        old_node = ast.parse(old.source).body[0]
        new_node = ast.parse(new.source).body[0]
    except (SyntaxError, IndexError):
        return None
    if not isinstance(old_node, ast.FunctionDef) or not isinstance(new_node, ast.FunctionDef):
        return None
    old_statements = [
        ast.unparse(stmt) for stmt in _meaningful_statements(list(old_node.body))
    ]
    new_text = " ".join(ast.unparse(stmt) for stmt in new_node.body)
    removed = [stmt for stmt in old_statements if stmt not in new_text]
    if not removed:
        return None
    removed_tokens = set(_ngrams("\n".join(removed)))
    if not removed_tokens:
        return None
    best_helper: FunctionInfo | None = None
    best_overlap = 0.0
    for helper in added_helpers:
        overlap = len(removed_tokens & helper.ngrams) / max(1, len(removed_tokens))
        referenced = bool(
            re.search(rf"\b{re.escape(helper.name)}\s*\(", new.source)
        )
        if referenced:
            overlap = max(overlap, 0.5)
        if overlap > best_overlap:
            best_overlap = overlap
            best_helper = helper
    if best_helper is None or best_overlap < 0.5:
        return None
    return {
        "helper_name": best_helper.name,
        "helper_qualname": best_helper.qualname,
        "helper_source": best_helper.source,
        "extracted_block_source": "\n".join(removed),
        "removed_statement_count": len(removed),
        "overlap": round(best_overlap, 6),
    }


def _candidate_id(payload: Mapping[str, Any]) -> str:
    text = json.dumps(payload, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    return "git-" + hashlib.sha256(text.encode("utf-8")).hexdigest()[:20]


def _commit_pairs(
    repo_name: str,
    slug: str,
    child_commit: str,
    parent_commit: str,
    commit_message: str,
    commit_category: str,
    old_audit: LicenseAudit,
    new_audit: LicenseAudit,
    entries: Sequence[Mapping[str, str]],
    blobs: Mapping[str, str],
    max_pairs: int,
) -> list[dict[str, Any]]:
    candidates: list[dict[str, Any]] = []
    grouped: dict[tuple[str, str], dict[str, Any]] = {}
    for entry in entries:
        old_path = entry["old_path"]
        new_path = entry["new_path"]
        old_source = blobs.get(entry["old_sha"], "") if entry["old_sha"].strip("0") else ""
        new_source = blobs.get(entry["new_sha"], "") if entry["new_sha"].strip("0") else ""
        old_functions = extract_blob_functions(old_source, file_path=old_path)
        new_functions = extract_blob_functions(new_source, file_path=new_path)
        old_names = {item.qualname for item in old_functions}
        added_helpers = [
            item
            for item in new_functions
            if item.qualname not in old_names and item.arity > 0
        ]
        pairs = _pair_functions(old_functions, new_functions)
        for old_item, new_item, pair_strategy, similarity in pairs:
            strategy = "perf_optimize" if commit_category == "perf" else pair_strategy
            extraction = None
            if commit_category != "perf" and pair_strategy == "refactor_same_name":
                extraction = _detect_extraction(old_item, new_item, added_helpers)
                if extraction is not None:
                    strategy = "extract_helper"
            left_prelude = old_item.prelude
            right_prelude = new_item.prelude
            if extraction is not None and extraction["helper_source"] not in right_prelude:
                helper_source = extraction["helper_source"]
                right_prelude = (
                    f"{right_prelude}\n{helper_source}".strip()
                    if right_prelude
                    else helper_source
                )
            metadata = {
                "commit_message": commit_message[:300],
                "commit_category": commit_category,
                "old_path": old_path,
                "new_path": new_path,
                "old_lines": [old_item.start_line, old_item.end_line],
                "new_lines": [new_item.start_line, new_item.end_line],
                "old_resolved": old_item.resolved,
                "new_resolved": new_item.resolved,
                "similarity": round(float(similarity), 6),
            }
            if extraction is not None:
                metadata["extraction"] = extraction
            pair_payload = {
                "repo": repo_name,
                "commit": child_commit,
                "parent_commit": parent_commit,
                "file_path": new_path,
                "strategy": strategy,
                "old_name": old_item.name,
                "new_name": new_item.name,
                "left_source": old_item.source,
                "right_source": new_item.source,
            }
            candidate_id = _candidate_id(pair_payload)
            pair_id = f"gitpair:{repo_name}:{child_commit[:12]}:{candidate_id}"
            candidate = {
                "candidate_id": candidate_id,
                "pair_id": pair_id,
                "repo": repo_name,
                "slug": slug,
                "commit": child_commit,
                "parent_commit": parent_commit,
                "file_path": new_path,
                "strategy": strategy,
                "category": commit_category,
                "left_source": old_item.source,
                "right_source": new_item.source,
                "left_name": old_item.name,
                "right_name": new_item.name,
                "left_qualname": old_item.qualname,
                "right_qualname": new_item.qualname,
                "left_prelude": left_prelude,
                "right_prelude": right_prelude,
                "left_arity": old_item.arity,
                "right_arity": new_item.arity,
                "left_function_id": (
                    f"{repo_name}:{parent_commit[:12]}:{old_path}:{old_item.qualname}"
                    f"#{hashlib.sha256(old_item.source.encode()).hexdigest()[:12]}"
                ),
                "right_function_id": (
                    f"{repo_name}:{child_commit[:12]}:{new_path}:{new_item.qualname}"
                    f"#{hashlib.sha256(new_item.source.encode()).hexdigest()[:12]}"
                ),
                "spdx_parent": old_audit.spdx,
                "spdx_child": new_audit.spdx,
                "license_parent": old_audit.to_dict(),
                "license_child": new_audit.to_dict(),
                "metadata": metadata,
            }
            grouped[candidate_id] = candidate
    candidates.extend(grouped.values())
    candidates.sort(key=lambda item: item["candidate_id"])
    return candidates[:max_pairs]


def mine_repository_history(
    repo_url: str,
    work_dir: str | Path,
    *,
    repo_name: str,
    slug: str = "",
    expected_commit: str | None = None,
    depth: int = DEFAULT_DEPTH,
    max_pairs: int = 400,
    git_bin: str = "git",
    keep_clone: bool = False,
) -> dict[str, Any]:
    """Clone shallow sans checkout, extrait les paires refactor/perf, nettoie ``.git``."""
    started = time.perf_counter()
    work = Path(work_dir)
    tmp_root = Path(os.environ.get("SCI_ORACLE_TMP", "/tmp/opencode"))
    tmp_root.mkdir(parents=True, exist_ok=True)
    work.mkdir(parents=True, exist_ok=True)
    clone_dir = work / f"clone-{repo_name}"
    stats = GitMinerStats(repo=repo_name, clone_depth=depth)
    candidates: list[dict[str, Any]] = []
    license_cache: dict[str, LicenseAudit] = {}
    try:
        head = _clone_shallow_no_checkout(
            repo_url,
            clone_dir,
            depth=depth,
            git_bin=git_bin,
            expected_commit=expected_commit,
        )
        log_proc = _run_git(
            [
                "-C",
                str(clone_dir),
                "log",
                "--no-merges",
                "-i",
                "-E",
                f"--grep={GIT_COMMIT_GREP}",
                "--format=%H%x00%P%x00%s%x01",
                "-n",
                str(depth),
            ],
            git_bin=git_bin,
            timeout_s=60.0,
        )
        if log_proc.returncode != 0:
            raise GitMinerError(
                "git log: " + log_proc.stderr.decode("utf-8", errors="replace")[:300]
            )
        records = [
            record
            for record in log_proc.stdout.decode("utf-8", errors="replace").split("\x01")
            if record.strip()
        ]
        stats.matching_commits = len(records)
        all_count = _run_git(
            ["-C", str(clone_dir), "rev-list", "--count", "HEAD"],
            git_bin=git_bin,
        ).stdout.decode().strip()
        stats.commits_scanned = int(all_count) if all_count.isdigit() else len(records)
        for record in records:
            fields = record.strip("\n").split("\x00")
            if len(fields) < 3:
                continue
            child_commit, parents_text, message = fields[0], fields[1], fields[2]
            parents = parents_text.split()
            if len(parents) != 1:
                continue
            parent_commit = parents[0]
            old_audit = _license_audit_at_revision(
                clone_dir,
                parent_commit,
                repo_name,
                license_cache,
                git_bin=git_bin,
                tmp_root=tmp_root,
            )
            new_audit = _license_audit_at_revision(
                clone_dir,
                child_commit,
                repo_name,
                license_cache,
                git_bin=git_bin,
                tmp_root=tmp_root,
            )
            stats.licenses_checked += 1
            if (
                old_audit.quarantined
                or new_audit.quarantined
                or old_audit.spdx not in PERMISSIVE_SPDX
                or new_audit.spdx not in PERMISSIVE_SPDX
            ):
                stats.license_rejections += 1
                stats.notes.append(
                    f"licence rejetee {parent_commit[:8]}->{child_commit[:8]}: "
                    f"{old_audit.reason} | {new_audit.reason}"
                )
                continue
            diff_proc = _run_git(
                [
                    "-C",
                    str(clone_dir),
                    "diff-tree",
                    "-r",
                    "-M",
                    "-C",
                    "--no-commit-id",
                    "--raw",
                    parent_commit,
                    child_commit,
                    "--",
                    "*.py",
                ],
                git_bin=git_bin,
                timeout_s=60.0,
            )
            if diff_proc.returncode != 0:
                continue
            entries = _parse_diff_raw(diff_proc.stdout)
            if not entries:
                continue
            shas = []
            for entry in entries:
                shas.extend([entry["old_sha"], entry["new_sha"]])
            blobs = _read_blobs_batch(clone_dir, shas, git_bin=git_bin)
            category = "perf" if PERF_GREP.search(message) else "refactor"
            commit_pairs = _commit_pairs(
                repo_name,
                slug or repo_name,
                child_commit,
                parent_commit,
                message,
                category,
                old_audit,
                new_audit,
                entries,
                blobs,
                max_pairs=max(0, max_pairs - len(candidates)),
            )
            if commit_pairs:
                stats.commits_used += 1
                candidates.extend(commit_pairs)
                if len(candidates) >= max_pairs:
                    break
        if len(candidates) > max_pairs:
            candidates = candidates[:max_pairs]
        stats.pairs_emitted = len(candidates)
        stats.refactor_pairs = sum(
            1 for item in candidates if item["strategy"] == "refactor_same_name"
        )
        stats.extract_pairs = sum(
            1 for item in candidates if item["strategy"] == "extract_helper"
        )
        stats.rename_pairs = sum(
            1 for item in candidates if item["strategy"] == "rename_refactor"
        )
        stats.perf_pairs = sum(
            1 for item in candidates if item["strategy"] == "perf_optimize"
        )
        stats.duration_s = time.perf_counter() - started
        return {
            "repo": repo_name,
            "slug": slug or repo_name,
            "url": repo_url,
            "commit": head,
            "stats": stats.to_dict(),
            "candidates": candidates,
        }
    finally:
        if not keep_clone:
            shutil.rmtree(clone_dir, ignore_errors=True)
            # Securise le nettoyage de tout .git temporaire restant.
            git_dir = clone_dir / ".git"
            if git_dir.exists():
                shutil.rmtree(git_dir, ignore_errors=True)
            if clone_dir.exists():
                shutil.rmtree(clone_dir, ignore_errors=True)


def mine_repositories(
    specs: Sequence[Mapping[str, Any]],
    *,
    work_dir: str | Path,
    output_jsonl: str | Path | None = None,
    max_pairs_per_repo: int = 400,
    allow_network: bool = True,
) -> dict[str, Any]:
    """Mine plusieurs depots et ecrit immediatement le manifeste JSONL."""
    started = time.perf_counter()
    work = Path(work_dir)
    work.mkdir(parents=True, exist_ok=True)
    output = Path(output_jsonl) if output_jsonl is not None else work / "git_candidates.jsonl"
    all_candidates: list[dict[str, Any]] = []
    repo_stats: dict[str, Any] = {}
    for spec in specs:
        name = str(spec["name"])
        url = str(spec["url"])
        expected = spec.get("commit") or spec.get("expected_commit")
        if not allow_network and not Path(url).exists():
            repo_stats[name] = {"skipped": "reseau interdit"}
            continue
        try:
            mined = mine_repository_history(
                url,
                work,
                repo_name=name,
                slug=str(spec.get("slug", name)),
                expected_commit=expected,
                depth=int(spec.get("depth", DEFAULT_DEPTH)),
                max_pairs=max_pairs_per_repo,
            )
        except GitMinerError as exc:
            repo_stats[name] = {"error": str(exc)}
            continue
        repo_stats[name] = {
            "slug": mined["slug"],
            "commit": mined["commit"],
            "url": url,
            "stats": mined["stats"],
        }
        all_candidates.extend(mined["candidates"])
    lines = [
        json.dumps(candidate, sort_keys=True, ensure_ascii=False, allow_nan=False)
        for candidate in all_candidates
    ]
    fd, tmp_name = tempfile.mkstemp(prefix=".tmp-", suffix=".jsonl", dir=output.parent)
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as handle:
            handle.write("\n".join(lines) + ("\n" if lines else ""))
        os.replace(tmp_name, output)
    except Exception:
        Path(tmp_name).unlink(missing_ok=True)
        raise
    summary = {
        "repos": repo_stats,
        "candidates": len(all_candidates),
        "candidate_file": str(output),
        "duration_s": round(time.perf_counter() - started, 3),
    }
    summary_path = output.with_suffix(".summary.json")
    summary_path.write_text(
        json.dumps(summary, indent=2, sort_keys=True, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    return summary
