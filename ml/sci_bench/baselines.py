"""Harnais des 10 baselines (B1-B10) et manifeste de campagne reproductible.

B1 (hash lexical N1 avant alpha-renommage) et B2 (AST Python normalise
alpha-renomme + chevauchement de sous-arbres) sont implementes en Python pur et
deterministes. B3 fournit un adaptateur pret pour la CLI Rust ``sci`` (sans
reseau ni GPU). Les baselines non branchees B4-B10 sont publiees avec un code
d'inapplicabilite audite et une couverture explicite.
"""

from __future__ import annotations

import ast
import hashlib
import io
import json
import os
import re
import shutil
import subprocess
import time
import tokenize
from collections import Counter
from collections.abc import Callable, Mapping, Sequence
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any

AUDITED_INAPPLICABILITY_CODES: frozenset[str] = frozenset(
    {
        "MISSING_LLVM_INPUT",
        "FRONTEND_INCOMPATIBLE",
        "ARTIFACT_UNAVAILABLE",
        "LICENSE_NOT_VALIDATED",
    }
)
BASELINE_IDS: tuple[str, ...] = tuple(f"B{i}" for i in range(1, 11))


class BaselineError(ValueError):
    """Erreur de baseline ou de manifeste."""


# ---------------------------------------------------------------------------
# B1 - Hash lexical N1 (sans alpha-renommage)
# ---------------------------------------------------------------------------


def lexical_n1_tokens(source: str) -> tuple[str, ...]:
    """Tokens N1: trivia (espaces/commentaires) retirees, litteraux conserves."""
    if not isinstance(source, str):
        raise BaselineError("source Python doit etre une chaine")
    tokens: list[str] = []
    try:
        for token in tokenize.generate_tokens(io.StringIO(source).readline):
            if token.type in {
                tokenize.ENCODING,
                tokenize.NL,
                tokenize.NEWLINE,
                tokenize.COMMENT,
                tokenize.ENDMARKER,
            }:
                continue
            if token.type == tokenize.INDENT:
                tokens.append("<INDENT>")
            elif token.type == tokenize.DEDENT:
                tokens.append("<DEDENT>")
            elif token.type == tokenize.ERRORTOKEN and token.string.isspace():
                continue
            else:
                tokens.append(token.string)
    except (tokenize.TokenError, IndentationError) as exc:
        raise BaselineError(f"Tokenisation N1 impossible: {exc}") from exc
    return tuple(tokens)


def b1_lexical_hash(source: str) -> str:
    tokens = lexical_n1_tokens(source)
    return hashlib.sha256("\x00".join(tokens).encode("utf-8")).hexdigest()


def _window_hashes(tokens: Sequence[str], window_size: int) -> Counter[str]:
    if window_size < 1:
        raise BaselineError("window_size doit etre >= 1")
    if len(tokens) < window_size:
        return Counter()
    counts: Counter[str] = Counter()
    for index in range(len(tokens) - window_size + 1):
        chunk = "\x00".join(tokens[index : index + window_size])
        counts[hashlib.sha256(chunk.encode("utf-8")).hexdigest()] += 1
    return counts


def b1_lexical_similarity(
    tokens_a: Sequence[str],
    tokens_b: Sequence[str],
    *,
    window_size: int = 4,
) -> float:
    """Score de classement B1 par freq de hash commun sur fenetres de meme taille."""
    if tuple(tokens_a) == tuple(tokens_b):
        return 1.0
    windows_a = _window_hashes(tokens_a, window_size)
    windows_b = _window_hashes(tokens_b, window_size)
    if not windows_a or not windows_b:
        return 0.0
    common = sum(min(count, windows_b.get(digest, 0)) for digest, count in windows_a.items())
    return min(1.0, common / sum(windows_a.values()))


def b1_similarity_sources(
    source_a: str,
    source_b: str,
    *,
    window_size: int = 4,
) -> float:
    return b1_lexical_similarity(
        lexical_n1_tokens(source_a),
        lexical_n1_tokens(source_b),
        window_size=window_size,
    )


def b1_rank(
    query: str | Sequence[str],
    candidates: Mapping[str, str | Sequence[str]],
    *,
    window_size: int = 4,
    exclude: Sequence[str] = (),
) -> list[dict[str, Any]]:
    query_tokens = (
        lexical_n1_tokens(query) if isinstance(query, str) else tuple(query)
    )
    excluded = set(exclude)
    matches: list[tuple[float, str]] = []
    for candidate_id in sorted(candidates):
        if candidate_id in excluded:
            continue
        candidate_value = candidates[candidate_id]
        candidate_tokens = (
            lexical_n1_tokens(candidate_value)
            if isinstance(candidate_value, str)
            else tuple(candidate_value)
        )
        score = b1_lexical_similarity(
            query_tokens, candidate_tokens, window_size=window_size
        )
        matches.append((score, candidate_id))
    matches.sort(key=lambda item: (-item[0], item[1]))
    return [
        {"id": candidate_id, "score": score, "rank": rank}
        for rank, (score, candidate_id) in enumerate(matches, start=1)
    ]


# ---------------------------------------------------------------------------
# B2 - AST Python normalise alpha-renomme + chevauchement de sous-arbres
# ---------------------------------------------------------------------------


class _BindingCollector(ast.NodeVisitor):
    def __init__(self) -> None:
        self.ordered: list[str] = []
        self._seen: set[str] = set()
        self.preserved: set[str] = set()

    def _add(self, name: str) -> None:
        if name not in self._seen:
            self._seen.add(name)
            self.ordered.append(name)

    def visit_Global(self, node: ast.Global) -> None:
        self.preserved.update(node.names)

    def visit_Nonlocal(self, node: ast.Nonlocal) -> None:
        self.preserved.update(node.names)

    def visit_arg(self, node: ast.arg) -> None:
        self._add(node.arg)
        self.generic_visit(node)

    def visit_Name(self, node: ast.Name) -> None:
        if isinstance(node.ctx, (ast.Store, ast.Del)):
            self._add(node.id)
        self.generic_visit(node)

    def visit_ExceptHandler(self, node: ast.ExceptHandler) -> None:
        if node.name:
            self._add(node.name)
        self.generic_visit(node)


class _AlphaRenamer(ast.NodeTransformer):
    def __init__(self, mapping: Mapping[str, str]) -> None:
        self.mapping = dict(mapping)

    def visit_Name(self, node: ast.Name) -> ast.AST:
        if node.id in self.mapping:
            node.id = self.mapping[node.id]
        return node

    def visit_arg(self, node: ast.arg) -> ast.AST:
        if node.arg in self.mapping:
            node.arg = self.mapping[node.arg]
        self.generic_visit(node)
        return node

    def visit_ExceptHandler(self, node: ast.ExceptHandler) -> ast.AST:
        if node.name and node.name in self.mapping:
            node.name = self.mapping[node.name]
        self.generic_visit(node)
        return node


def normalize_python_ast(source: str) -> ast.AST:
    """Parse et alpha-renomme les locaux lies (noms publics/free preserves)."""
    if not isinstance(source, str):
        raise BaselineError("source Python doit etre une chaine")
    try:
        tree = ast.parse(source)
    except SyntaxError as exc:
        raise BaselineError(f"Parse Python impossible: {exc}") from exc
    collector = _BindingCollector()
    collector.visit(tree)
    mapping: dict[str, str] = {}
    counter = 0
    for name in collector.ordered:
        if name in collector.preserved:
            continue
        mapping[name] = f"_v{counter}"
        counter += 1
    renamed = _AlphaRenamer(mapping).visit(tree)
    ast.fix_missing_locations(renamed)
    return renamed


def canonical_ast_dump(source: str) -> str:
    tree = normalize_python_ast(source)
    return ast.dump(tree, annotate_fields=True, include_attributes=False)


def b2_ast_hash(source: str) -> str:
    return hashlib.sha256(canonical_ast_dump(source).encode("utf-8")).hexdigest()


@dataclass(frozen=True)
class B2Signature:
    ast_hash: str
    node_count: int
    min_subtree_size: int
    subtree_counts: tuple[tuple[str, int], ...]

    def counts(self) -> dict[str, int]:
        return dict(self.subtree_counts)


def _node_sizes(node: ast.AST, sizes: dict[int, int]) -> int:
    size = 1
    for child in ast.iter_child_nodes(node):
        size += _node_sizes(child, sizes)
    sizes[id(node)] = size
    return size


def b2_signature(source: str, *, min_subtree_size: int = 4) -> B2Signature:
    if isinstance(min_subtree_size, bool) or not isinstance(min_subtree_size, int):
        raise BaselineError("min_subtree_size doit etre un entier")
    if min_subtree_size < 1:
        raise BaselineError("min_subtree_size doit etre >= 1")
    tree = normalize_python_ast(source)
    sizes: dict[int, int] = {}
    total_nodes = _node_sizes(tree, sizes)
    counts: Counter[str] = Counter()
    for node in ast.walk(tree):
        if sizes.get(id(node), 0) < min_subtree_size:
            continue
        dumped = ast.dump(node, annotate_fields=True, include_attributes=False)
        counts[hashlib.sha256(dumped.encode("utf-8")).hexdigest()] += 1
    return B2Signature(
        ast_hash=hashlib.sha256(
            ast.dump(tree, annotate_fields=True, include_attributes=False).encode("utf-8")
        ).hexdigest(),
        node_count=total_nodes,
        min_subtree_size=min_subtree_size,
        subtree_counts=tuple(sorted(counts.items())),
    )


def b2_similarity(
    left: B2Signature | str,
    right: B2Signature | str,
    *,
    min_subtree_size: int = 4,
) -> float:
    """Egalite AST alpha-renomme puis chevauchement de sous-arbres min fixe."""
    signature_a = (
        b2_signature(left, min_subtree_size=min_subtree_size)
        if isinstance(left, str)
        else left
    )
    signature_b = (
        b2_signature(right, min_subtree_size=min_subtree_size)
        if isinstance(right, str)
        else right
    )
    if signature_a.ast_hash == signature_b.ast_hash:
        return 1.0
    count_a = Counter(dict(signature_a.subtree_counts))
    count_b = Counter(dict(signature_b.subtree_counts))
    if not count_a or not count_b:
        return 0.0
    common = sum(min(count, count_b.get(digest, 0)) for digest, count in count_a.items())
    return min(1.0, common / sum(count_a.values()))


def b2_rank(
    query: str | B2Signature,
    candidates: Mapping[str, str | B2Signature],
    *,
    min_subtree_size: int = 4,
    exclude: Sequence[str] = (),
) -> list[dict[str, Any]]:
    query_signature = (
        b2_signature(query, min_subtree_size=min_subtree_size)
        if isinstance(query, str)
        else query
    )
    excluded = set(exclude)
    matches: list[tuple[float, str]] = []
    for candidate_id in sorted(candidates):
        if candidate_id in excluded:
            continue
        value = candidates[candidate_id]
        candidate_signature = (
            b2_signature(value, min_subtree_size=min_subtree_size)
            if isinstance(value, str)
            else value
        )
        score = b2_similarity(
            query_signature,
            candidate_signature,
            min_subtree_size=min_subtree_size,
        )
        matches.append((score, candidate_id))
    matches.sort(key=lambda item: (-item[0], item[1]))
    return [
        {"id": candidate_id, "score": score, "rank": rank}
        for rank, (score, candidate_id) in enumerate(matches, start=1)
    ]


# ---------------------------------------------------------------------------
# B3 - Adaptateur CLI Rust sci (deterministe, sans reseau)
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class BaselineResult:
    baseline_id: str
    status: str
    score: float | None = None
    reason_code: str | None = None
    message: str | None = None
    coverage: float | None = None
    elapsed_s: float | None = None
    raw: dict[str, Any] | None = None

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


def build_b3_command(
    request: Mapping[str, Any],
    *,
    sci_bin: str = "sci",
    tool: str = "compare-chunks",
) -> list[str]:
    if not isinstance(sci_bin, str) or not sci_bin.strip():
        raise BaselineError("sci_bin doit etre non vide")
    if not isinstance(tool, str) or not re.match(r"^[a-z][a-z0-9-]*$", tool):
        raise BaselineError(f"Outil CLI invalide: {tool!r}")
    if not isinstance(request, Mapping):
        raise BaselineError("request doit etre un objet JSON")
    try:
        json.dumps(request, sort_keys=True, ensure_ascii=False, allow_nan=False)
    except (TypeError, ValueError) as exc:
        raise BaselineError(f"request non serialisable JSON: {exc}") from exc
    return [sci_bin, tool, "--input", "-", "--json"]


def _extract_b3_score(payload: Any) -> float | None:
    if not isinstance(payload, Mapping):
        return None
    candidates: list[Mapping[str, Any]] = [payload]
    data = payload.get("data")
    if isinstance(data, Mapping):
        candidates.append(data)
    for container in candidates:
        if "similarity_pct" in container and container["similarity_pct"] is not None:
            value = container["similarity_pct"]
            if isinstance(value, (int, float)) and not isinstance(value, bool):
                number = float(value)
                if 0.0 <= number <= 100.0:
                    return number / 100.0
        if "score" in container and container["score"] is not None:
            value = container["score"]
            if isinstance(value, (int, float)) and not isinstance(value, bool):
                number = float(value)
                if 0.0 <= number <= 1.0:
                    return number
    return None


def run_b3(
    request: Mapping[str, Any],
    *,
    sci_bin: str = "sci",
    tool: str = "compare-chunks",
    timeout_s: float = 10.0,
    runner: Callable[..., Any] | None = None,
    clock: Callable[[], float] = time.monotonic,
) -> BaselineResult:
    """Prepare/call la CLI Rust sci; timeout = abstention, absence = inapplicable."""
    if isinstance(timeout_s, bool) or not isinstance(timeout_s, (int, float)):
        raise BaselineError("timeout_s doit etre un nombre")
    timeout = float(timeout_s)
    if not (timeout > 0.0 and timeout == timeout and timeout != float("inf")):
        raise BaselineError("timeout_s doit etre fini et > 0")
    command = build_b3_command(request, sci_bin=sci_bin, tool=tool)
    if runner is None:
        executable = sci_bin
        found = (
            executable
            if os.path.sep in executable and Path(executable).is_file()
            else shutil.which(executable)
        )
        if not found:
            return BaselineResult(
                baseline_id="B3",
                status="inapplicable",
                reason_code="ARTIFACT_UNAVAILABLE",
                message=f"Binaire CLI Rust absent: {sci_bin!r} (adaptateur pret)",
                coverage=0.0,
            )
        runner = subprocess.run
    payload = json.dumps(request, sort_keys=True, ensure_ascii=False).encode("utf-8")
    start = clock()
    try:
        proc = runner(
            command,
            input=payload,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=timeout,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return BaselineResult(
            baseline_id="B3",
            status="abstained",
            reason_code="BUDGET_EXHAUSTED",
            message=f"CLI sci timeout apres {timeout}s",
            elapsed_s=clock() - start,
        )
    except FileNotFoundError:
        return BaselineResult(
            baseline_id="B3",
            status="inapplicable",
            reason_code="ARTIFACT_UNAVAILABLE",
            message=f"Binaire CLI Rust absent: {sci_bin!r}",
            coverage=0.0,
            elapsed_s=clock() - start,
        )
    except OSError as exc:
        return BaselineResult(
            baseline_id="B3",
            status="inapplicable",
            reason_code="ARTIFACT_UNAVAILABLE",
            message=f"Execution CLI sci impossible: {exc}",
            coverage=0.0,
            elapsed_s=clock() - start,
        )
    elapsed = clock() - start
    stdout = proc.stdout
    if isinstance(stdout, bytes):
        stdout_text = stdout.decode("utf-8", errors="replace")
    else:
        stdout_text = str(stdout or "")
    parsed: Any = None
    try:
        parsed = json.loads(stdout_text) if stdout_text.strip() else None
    except json.JSONDecodeError:
        parsed = None
    if proc.returncode != 0:
        if isinstance(parsed, Mapping):
            reason = parsed.get("reason")
            reason_code = (
                reason.get("code") if isinstance(reason, Mapping) else "CLI_NONZERO_EXIT"
            )
            return BaselineResult(
                baseline_id="B3",
                status="abstained",
                reason_code=str(reason_code),
                message=f"CLI sci code de sortie {proc.returncode}",
                elapsed_s=elapsed,
                raw=dict(parsed),
            )
        return BaselineResult(
            baseline_id="B3",
            status="abstained",
            reason_code="CLI_NONZERO_EXIT",
            message=f"CLI sci code de sortie {proc.returncode}",
            elapsed_s=elapsed,
        )
    if not isinstance(parsed, Mapping):
        return BaselineResult(
            baseline_id="B3",
            status="abstained",
            reason_code="INVALID_OUTPUT",
            message="Sortie JSON de la CLI sci invalide",
            elapsed_s=elapsed,
        )
    verdict = parsed.get("verdict")
    if verdict == "UNKNOWN":
        reason = parsed.get("reason")
        reason_code = (
            reason.get("code") if isinstance(reason, Mapping) else "UNKNOWN"
        )
        return BaselineResult(
            baseline_id="B3",
            status="abstained",
            reason_code=str(reason_code),
            message=str(reason.get("message") if isinstance(reason, Mapping) else ""),
            elapsed_s=elapsed,
            raw=dict(parsed),
        )
    score = _extract_b3_score(parsed)
    if score is None:
        return BaselineResult(
            baseline_id="B3",
            status="abstained",
            reason_code="INVALID_OUTPUT",
            message="Sortie CLI sci sans similarite exploitable",
            elapsed_s=elapsed,
            raw=dict(parsed),
        )
    return BaselineResult(
        baseline_id="B3",
        status="ok",
        score=score,
        elapsed_s=elapsed,
        raw=dict(parsed),
    )


@dataclass(frozen=True)
class B3CodeBlastAdapter:
    sci_bin: str = "sci"
    tool: str = "compare-chunks"
    timeout_s: float = 10.0

    def available(self) -> bool:
        return shutil.which(self.sci_bin) is not None or Path(self.sci_bin).is_file()

    def compare(
        self,
        request: Mapping[str, Any],
        *,
        runner: Callable[..., Any] | None = None,
    ) -> BaselineResult:
        return run_b3(
            request,
            sci_bin=self.sci_bin,
            tool=self.tool,
            timeout_s=self.timeout_s,
            runner=runner,
        )


# ---------------------------------------------------------------------------
# Manifeste de campagne reproductible
# ---------------------------------------------------------------------------


def _require_non_empty_string(value: Any, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise BaselineError(f"{name} doit etre une chaine non vide")
    return value.strip()


def _require_mapping(value: Any, name: str) -> dict[str, Any]:
    if not isinstance(value, Mapping) or not value:
        raise BaselineError(f"{name} doit etre un mapping non vide")
    try:
        normalized = json.loads(
            json.dumps(value, sort_keys=True, allow_nan=False, ensure_ascii=False)
        )
    except (TypeError, ValueError) as exc:
        raise BaselineError(f"{name} non serialisable JSON: {exc}") from exc
    if not isinstance(normalized, dict):
        raise BaselineError(f"{name} doit etre un objet JSON")
    return normalized


def canonical_manifest_json(manifest: Mapping[str, Any]) -> str:
    return json.dumps(
        manifest, sort_keys=True, separators=(",", ":"), ensure_ascii=False, allow_nan=False
    )


def build_campaign_manifest(
    *,
    engine_commit: str,
    dataset_id: str,
    dataset_digest: str,
    splits_digest: str,
    versions: Mapping[str, Any],
    digests: Mapping[str, Any],
    hardware: Mapping[str, Any],
    seeds: Mapping[str, Any],
    quotas: Mapping[str, Any] | None = None,
    cache_profile: str = "cold",
    resolution_level: str = "R3",
    created_at_utc: str | None = None,
) -> dict[str, Any]:
    """Manifeste reproductible epingle commit moteur, donnees, versions, graines."""
    payload: dict[str, Any] = {
        "schema_version": "campaign-manifest/1",
        "engine_commit": _require_non_empty_string(engine_commit, "engine_commit"),
        "dataset": {
            "id": _require_non_empty_string(dataset_id, "dataset_id"),
            "digest": _require_non_empty_string(dataset_digest, "dataset_digest"),
            "splits_digest": _require_non_empty_string(splits_digest, "splits_digest"),
        },
        "versions": _require_mapping(versions, "versions"),
        "digests": _require_mapping(digests, "digests"),
        "hardware": _require_mapping(hardware, "hardware"),
        "seeds": _require_mapping(seeds, "seeds"),
        "quotas": _require_mapping(
            quotas
            if quotas is not None
            else {"ram_gb": 2.0, "disk_gb": 20.0, "v_cpus": 2},
            "quotas",
        ),
        "cache_profile": _require_non_empty_string(cache_profile, "cache_profile"),
        "resolution_level": _require_non_empty_string(
            resolution_level, "resolution_level"
        ),
    }
    if created_at_utc is not None:
        payload["created_at_utc"] = _require_non_empty_string(
            created_at_utc, "created_at_utc"
        )
    digest = hashlib.sha256(canonical_manifest_json(payload).encode("utf-8")).hexdigest()
    payload["manifest_sha256"] = digest
    return payload


def verify_campaign_manifest(manifest: Mapping[str, Any]) -> bool:
    if not isinstance(manifest, Mapping):
        return False
    digest = manifest.get("manifest_sha256")
    if not isinstance(digest, str):
        return False
    body = {key: value for key, value in manifest.items() if key != "manifest_sha256"}
    try:
        expected = hashlib.sha256(
            canonical_manifest_json(body).encode("utf-8")
        ).hexdigest()
    except (TypeError, ValueError):
        return False
    return expected == digest


def write_campaign_manifest(manifest: Mapping[str, Any], path: str | Path) -> Path:
    target = Path(path)
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(
        json.dumps(manifest, sort_keys=True, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
    )
    return target


# ---------------------------------------------------------------------------
# Tableau comparatif complet 10 lignes B1-B10
# ---------------------------------------------------------------------------

_BASELINE_DEFINITIONS: tuple[dict[str, Any], ...] = (
    {
        "id": "B1",
        "name": "Hash lexical N1",
        "method": "Egalite tokens N1 avant alpha-renommage + freq hash commun fenetres",
        "default_status": "implemented",
        "default_code": None,
        "default_coverage": 1.0,
        "default_reason": "Implemente Python pur (sci_bench.baselines.b1_rank)",
    },
    {
        "id": "B2",
        "name": "AST normalise",
        "method": "Egalite AST alpha-renomme N1 + chevauchement sous-arbres min fixe",
        "default_status": "implemented",
        "default_code": None,
        "default_coverage": 1.0,
        "default_reason": "Implemente Python pur (sci_bench.baselines.b2_rank)",
    },
    {
        "id": "B3",
        "name": "Structure / Code-BLAST deterministe",
        "method": "IR N2/N3, minimizers, filtre boilerplate, extension locale, M1.3",
        "default_status": "adapter_ready",
        "default_code": "ARTIFACT_UNAVAILABLE",
        "default_coverage": 0.0,
        "default_reason": (
            "Adaptateur CLI sci pret; binaire Rust sci absent ou non branche "
            "(Phase 2 hors build, 0 GPU)"
        ),
    },
    {
        "id": "B4",
        "name": "CodeRankEmbed seul",
        "method": "Poids/tokenizer figes, cosinus embeddings code, troncature publiee",
        "default_status": "not_wired",
        "default_code": "ARTIFACT_UNAVAILABLE",
        "default_coverage": 0.0,
        "default_reason": (
            "Poids et tokenizer preentrainees non provisionnes hors ligne (0 reseau/0 GPU)"
        ),
    },
    {
        "id": "B5",
        "name": "IR2Vec seul",
        "method": "LLVM IR, meme compilateur/opt, vocabulaire epingle, cosinus flow-aware",
        "default_status": "not_wired",
        "default_code": "ARTIFACT_UNAVAILABLE",
        "default_coverage": 0.0,
        "default_reason": (
            "Outil LLVM IR2Vec et vocabulaire epingle non provisionnes"
        ),
    },
    {
        "id": "B6",
        "name": "FAIR seul",
        "method": "Representation flot IR compatible checkpoint, graphe/agregation epingles",
        "default_status": "not_wired",
        "default_code": "ARTIFACT_UNAVAILABLE",
        "default_coverage": 0.0,
        "default_reason": "Checkpoint FAIR et graphe epingle non provisionnes",
    },
    {
        "id": "B7",
        "name": "Fusion hybride",
        "method": "Fusion rangs/scores normalises B1-B6, ponderations gelees",
        "default_status": "not_wired",
        "default_code": "ARTIFACT_UNAVAILABLE",
        "default_coverage": 0.0,
        "default_reason": (
            "Depend des modalites B1-B6 non toutes disponibles (masque non archive)"
        ),
    },
    {
        "id": "B8",
        "name": "Fusion hybride + statique",
        "method": "B7 + signature, CFG, def-use, types, alias et effets",
        "default_status": "not_wired",
        "default_code": "ARTIFACT_UNAVAILABLE",
        "default_coverage": 0.0,
        "default_reason": "Depend de B7 et des signaux statiques non branches",
    },
    {
        "id": "B9",
        "name": "Fusion hybride + inconnues explicites",
        "method": "B8 avec masque de disponibilite, contraintes, abstention, calibration",
        "default_status": "not_wired",
        "default_code": "ARTIFACT_UNAVAILABLE",
        "default_coverage": 0.0,
        "default_reason": "Depend de B8 et de la calibration par resolution non branchee",
    },
    {
        "id": "B10",
        "name": "Fusion hybride + verification formelle",
        "method": "B9 + validation bornee Z3 (Python) / Alive2 (LLVM)",
        "default_status": "not_wired",
        "default_code": "ARTIFACT_UNAVAILABLE",
        "default_coverage": 0.0,
        "default_reason": (
            "Verificateurs Z3/Alive2 non provisionnes; portee et statut non branches"
        ),
    },
)


@dataclass(frozen=True)
class BaselineReport:
    rows: tuple[dict[str, Any], ...]
    dataset_size: int
    manifest_digest: str | None = None

    def to_dict(self) -> dict[str, Any]:
        return {
            "dataset_size": self.dataset_size,
            "manifest_digest": self.manifest_digest,
            "rows": [dict(row) for row in self.rows],
        }

    def to_json(self) -> str:
        return json.dumps(self.to_dict(), sort_keys=True, indent=2, ensure_ascii=False)

    def to_markdown(self) -> str:
        lines = [
            "| ID | Baseline | Statut | Code | Couverture | Effectif | Raison |",
            "|---|---|---|---|---:|---:|---|",
        ]
        for row in self.rows:
            code = row["inapplicability_code"] or "-"
            coverage = row["coverage"]
            coverage_text = f"{coverage:.3f}" if coverage is not None else "null"
            evaluated = row["evaluated_count"]
            evaluated_text = str(evaluated) if evaluated is not None else "null"
            reason = str(row["reason"] or "").replace("|", "\\|").replace("\n", " ")
            lines.append(
                f"| {row['id']} | {row['name']} | {row['status']} | {code} | "
                f"{coverage_text} | {evaluated_text} | {reason} |"
            )
        return "\n".join(lines) + "\n"

    def row(self, baseline_id: str) -> dict[str, Any]:
        for row in self.rows:
            if row["id"] == baseline_id:
                return dict(row)
        raise KeyError(baseline_id)


def _normalize_result_entry(entry: BaselineResult | Mapping[str, Any]) -> dict[str, Any]:
    if isinstance(entry, BaselineResult):
        status_map = {
            "ok": "measured",
            "abstained": "abstained",
            "inapplicable": "inapplicable",
        }
        status = status_map.get(entry.status, entry.status)
        return {
            "status": status,
            "code": entry.reason_code,
            "coverage": entry.coverage,
            "reason": entry.message,
            "score": entry.score,
            "metrics": entry.raw,
            "elapsed_s": entry.elapsed_s,
            "evaluated_count": None,
        }
    if not isinstance(entry, Mapping):
        raise BaselineError("Resultat de baseline invalide")
    return {
        "status": entry.get("status"),
        "code": entry.get("reason_code", entry.get("inapplicability_code")),
        "coverage": entry.get("coverage", entry.get("native_coverage")),
        "reason": entry.get("reason", entry.get("message")),
        "score": entry.get("score"),
        "metrics": entry.get("metrics", entry.get("raw")),
        "elapsed_s": entry.get("elapsed_s"),
        "evaluated_count": entry.get("evaluated_count", entry.get("evaluated")),
    }


def generate_baseline_report(
    results: Mapping[str, BaselineResult | Mapping[str, Any]] | None = None,
    *,
    dataset_size: int = 0,
    coverage: Mapping[str, float] | None = None,
    manifest_digest: str | None = None,
    native_coverage: bool = False,
) -> BaselineReport:
    """Genere exactement 10 lignes B1-B10 avec codes d'inapplicabilite audites."""
    if isinstance(dataset_size, bool) or not isinstance(dataset_size, int) or dataset_size < 0:
        raise BaselineError("dataset_size doit etre un entier >= 0")
    supplied_results = dict(results or {})
    unknown_ids = sorted(set(supplied_results) - set(BASELINE_IDS))
    if unknown_ids:
        raise BaselineError(f"Identifiants de baseline inconnus: {unknown_ids}")
    coverage_map = dict(coverage or {})
    unknown_cov = sorted(set(coverage_map) - set(BASELINE_IDS))
    if unknown_cov:
        raise BaselineError(f"Couverture pour baseline inconnue: {unknown_cov}")
    rows: list[dict[str, Any]] = []
    for definition in _BASELINE_DEFINITIONS:
        baseline_id = definition["id"]
        entry = (
            _normalize_result_entry(supplied_results[baseline_id])
            if baseline_id in supplied_results
            else None
        )
        if entry is not None:
            status = str(entry["status"] or definition["default_status"])
            code = entry["code"]
            reason = entry["reason"] or definition["default_reason"]
            row_coverage = entry["coverage"]
            score = entry["score"]
            metrics = entry["metrics"]
            elapsed_s = entry["elapsed_s"]
            evaluated_explicit = entry["evaluated_count"]
        else:
            status = definition["default_status"]
            code = definition["default_code"]
            reason = definition["default_reason"]
            row_coverage = definition["default_coverage"]
            score = None
            metrics = None
            elapsed_s = None
            evaluated_explicit = None
        if baseline_id in coverage_map:
            row_coverage = coverage_map[baseline_id]
        if row_coverage is not None:
            if isinstance(row_coverage, bool) or not isinstance(row_coverage, (int, float)):
                raise BaselineError(f"Couverture invalide pour {baseline_id}")
            row_coverage = float(row_coverage)
            if not 0.0 <= row_coverage <= 1.0:
                raise BaselineError(f"Couverture hors [0, 1] pour {baseline_id}")
        is_available = status in {"implemented", "measured", "ok"}
        if code is not None and code not in AUDITED_INAPPLICABILITY_CODES:
            raise BaselineError(
                f"Code d'inapplicabilite non audite pour {baseline_id}: {code!r}"
            )
        if status in {"not_wired", "inapplicable", "adapter_ready"} and code is None:
            raise BaselineError(
                f"Baseline non branchee {baseline_id} sans code d'inapplicabilite audite"
            )
        applicable = bool(is_available)
        if evaluated_explicit is not None:
            if isinstance(evaluated_explicit, bool) or not isinstance(
                evaluated_explicit, int
            ) or evaluated_explicit < 0:
                raise BaselineError(f"evaluated_count invalide pour {baseline_id}")
            evaluated_count = evaluated_explicit
        elif row_coverage is not None and dataset_size > 0:
            evaluated_count = int(round(row_coverage * dataset_size))
        else:
            evaluated_count = 0
        row: dict[str, Any] = {
            "id": baseline_id,
            "name": definition["name"],
            "method": definition["method"],
            "status": status,
            "applicable": applicable,
            "inapplicability_code": code,
            "reason": reason,
            "coverage": row_coverage,
            "native_coverage": row_coverage,
            "evaluated_count": evaluated_count,
            "dataset_size": dataset_size,
            "score": score,
            "metrics": metrics,
            "elapsed_s": elapsed_s,
        }
        if native_coverage:
            row["coverage_scope"] = "native"
        else:
            row["coverage_scope"] = "common_subset"
        rows.append(row)
    return BaselineReport(
        rows=tuple(rows),
        dataset_size=dataset_size,
        manifest_digest=manifest_digest,
    )
