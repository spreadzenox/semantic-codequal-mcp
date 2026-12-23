"""Contrats d'artefacts ML deterministes et verification SHA-256."""

from __future__ import annotations

import hashlib
import json
import os
import re
import tempfile
from collections.abc import Mapping, Sequence
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

ALLOWED_ARTIFACT_TYPES: frozenset[str] = frozenset(
    {"onnx", "tokenizer", "calibration", "code_blosum"}
)
REQUIRED_FIELDS: frozenset[str] = frozenset(
    {
        "model_name",
        "artifact_type",
        "ir_version",
        "git_commit",
        "created_at_utc",
        "files",
        "metrics",
    }
)
FILE_FIELDS: frozenset[str] = frozenset({"path", "sha256", "size_bytes"})
_SHA256_RE = re.compile(r"^[0-9a-f]{64}$")


class ManifestError(Exception):
    """Erreur de base liee aux manifestes d'artefacts."""


class ManifestValidationError(ManifestError):
    """Manifeste ou parametres de construction invalides."""


class ManifestVerificationError(ManifestError):
    """Echec d'integrite (fichier manquant, taille ou SHA-256 divergent)."""


def sha256_file(path: str | Path) -> str:
    digest = hashlib.sha256()
    with Path(path).open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _utc_now_iso() -> str:
    return datetime.now(UTC).strftime("%Y-%m-%dT%H:%M:%SZ")


def _normalize_relative_path(raw: str) -> str:
    if not isinstance(raw, str) or not raw.strip():
        raise ManifestValidationError("Chemin d'artefact vide ou invalide")
    if "\\" in raw:
        raise ManifestValidationError(f"Chemin non POSIX interdit: {raw!r}")
    path = Path(raw)
    if path.is_absolute() or ".." in path.parts or raw.startswith("~"):
        raise ManifestValidationError(f"Chemin relatif unsafe: {raw!r}")
    normalized = path.as_posix()
    if normalized in {"", "."} or normalized == "manifest.json":
        raise ManifestValidationError(f"Chemin d'artefact invalide: {raw!r}")
    return normalized


def _validate_non_empty_string(value: Any, field: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise ManifestValidationError(f"Champ {field} doit etre une chaine non vide")
    return value


def _normalize_metrics(metrics: Mapping[str, Any] | None) -> dict[str, Any]:
    if metrics is None:
        return {}
    if not isinstance(metrics, Mapping):
        raise ManifestValidationError("metrics doit etre un objet JSON")
    try:
        normalized = json.loads(
            json.dumps(metrics, sort_keys=True, allow_nan=False, ensure_ascii=False)
        )
    except (TypeError, ValueError) as exc:
        raise ManifestValidationError(f"metrics non serialisable en JSON: {exc}") from exc
    if not isinstance(normalized, dict):
        raise ManifestValidationError("metrics doit etre un objet JSON")
    return normalized


def build_manifest(
    root_dir: str | Path,
    *,
    model_name: str,
    artifact_type: str,
    ir_version: str,
    git_commit: str,
    metrics: Mapping[str, Any] | None = None,
    created_at_utc: str | None = None,
    files: Sequence[str] | None = None,
) -> dict[str, Any]:
    """Construit un manifeste deterministe a partir des fichiers de root_dir."""
    _validate_non_empty_string(model_name, "model_name")
    if artifact_type not in ALLOWED_ARTIFACT_TYPES:
        raise ManifestValidationError(
            f"artifact_type {artifact_type!r} invalide "
            f"(autorises: {', '.join(sorted(ALLOWED_ARTIFACT_TYPES))})"
        )
    _validate_non_empty_string(ir_version, "ir_version")
    _validate_non_empty_string(git_commit, "git_commit")
    if created_at_utc is None:
        created_at = _utc_now_iso()
    else:
        _validate_non_empty_string(created_at_utc, "created_at_utc")
        created_at = created_at_utc

    root = Path(root_dir)
    if not root.is_dir():
        raise ManifestValidationError(f"Repertoire d'artefacts introuvable: {root}")
    root_resolved = root.resolve()

    if files is not None:
        rel_paths = sorted({_normalize_relative_path(p) for p in files})
    else:
        rel_paths = []
        for candidate in root.rglob("*"):
            if not candidate.is_file():
                continue
            rel = candidate.relative_to(root).as_posix()
            if rel == "manifest.json":
                continue
            rel_paths.append(rel)
        rel_paths = sorted(set(rel_paths))

    if not rel_paths:
        raise ManifestValidationError(
            "Aucun fichier d'artefact a inclure dans le manifeste"
        )

    entries: list[dict[str, Any]] = []
    for rel in rel_paths:
        normalized = _normalize_relative_path(rel)
        candidate = root / normalized
        resolved = candidate.resolve()
        if not resolved.is_relative_to(root_resolved):
            raise ManifestValidationError(f"Chemin hors du repertoire racine: {rel!r}")
        if not candidate.is_file():
            raise ManifestValidationError(f"Fichier d'artefact introuvable: {rel!r}")
        entries.append(
            {
                "path": normalized,
                "sha256": sha256_file(candidate),
                "size_bytes": candidate.stat().st_size,
            }
        )
    entries.sort(key=lambda item: item["path"])

    return {
        "model_name": model_name,
        "artifact_type": artifact_type,
        "ir_version": ir_version,
        "git_commit": git_commit,
        "created_at_utc": created_at,
        "files": entries,
        "metrics": _normalize_metrics(metrics),
    }


def dumps_manifest(manifest: Mapping[str, Any]) -> str:
    """Serialisation JSON canonique et deterministe du manifeste."""
    return (
        json.dumps(manifest, indent=2, sort_keys=True, ensure_ascii=False, allow_nan=False)
        + "\n"
    )


def write_manifest(manifest: Mapping[str, Any], manifest_path: str | Path) -> Path:
    """Ecrit le manifeste de facon atomique (fichier temporaire + remplacement)."""
    target = Path(manifest_path)
    target.parent.mkdir(parents=True, exist_ok=True)
    payload = dumps_manifest(manifest)
    fd, tmp_name = tempfile.mkstemp(prefix=".manifest-", suffix=".tmp", dir=target.parent)
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as handle:
            handle.write(payload)
        os.replace(tmp_name, target)
    except Exception:
        Path(tmp_name).unlink(missing_ok=True)
        raise
    return target


def _validate_manifest_schema(manifest: Any) -> dict[str, Any]:
    if not isinstance(manifest, dict):
        raise ManifestValidationError("Le manifeste doit etre un objet JSON")
    missing = REQUIRED_FIELDS - manifest.keys()
    if missing:
        raise ManifestValidationError(
            f"Champs obligatoires manquants: {', '.join(sorted(missing))}"
        )
    extra = manifest.keys() - REQUIRED_FIELDS
    if extra:
        raise ManifestValidationError(
            f"Champs inconnus dans le manifeste: {', '.join(sorted(extra))}"
        )
    for field in ("model_name", "ir_version", "git_commit", "created_at_utc"):
        _validate_non_empty_string(manifest[field], field)
    if manifest["artifact_type"] not in ALLOWED_ARTIFACT_TYPES:
        raise ManifestValidationError(
            f"artifact_type invalide: {manifest['artifact_type']!r}"
        )
    if not isinstance(manifest["metrics"], dict):
        raise ManifestValidationError("metrics doit etre un objet JSON")
    try:
        json.dumps(manifest["metrics"], allow_nan=False)
    except (TypeError, ValueError) as exc:
        raise ManifestValidationError(f"metrics invalide: {exc}") from exc
    files = manifest["files"]
    if not isinstance(files, list) or not files:
        raise ManifestValidationError("files doit etre une liste non vide")
    seen: set[str] = set()
    for index, entry in enumerate(files):
        if not isinstance(entry, dict):
            raise ManifestValidationError(f"files[{index}] doit etre un objet")
        if set(entry.keys()) != FILE_FIELDS:
            raise ManifestValidationError(
                f"files[{index}] doit contenir exactement path, sha256, size_bytes"
            )
        rel = _normalize_relative_path(entry["path"])
        if rel in seen:
            raise ManifestValidationError(f"Chemin duplique dans files: {rel!r}")
        seen.add(rel)
        sha = entry["sha256"]
        if not isinstance(sha, str) or not _SHA256_RE.fullmatch(sha):
            raise ManifestValidationError(f"SHA-256 invalide pour {rel!r}")
        size = entry["size_bytes"]
        if isinstance(size, bool) or not isinstance(size, int) or size < 0:
            raise ManifestValidationError(f"size_bytes invalide pour {rel!r}")
    return manifest


def verify_manifest(manifest_path: str | Path, root_dir: str | Path) -> dict[str, Any]:
    """Verifie schema, presence, taille et SHA-256 de chaque fichier du manifeste."""
    path = Path(manifest_path)
    root = Path(root_dir)
    if not path.is_file():
        raise ManifestVerificationError(f"Manifeste introuvable: {path}")
    try:
        manifest = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        raise ManifestValidationError(f"Manifeste illisible ou JSON invalide: {exc}") from exc
    validated = _validate_manifest_schema(manifest)
    if not root.is_dir():
        raise ManifestVerificationError(f"Repertoire racine introuvable: {root}")
    root_resolved = root.resolve()

    for entry in validated["files"]:
        rel = entry["path"]
        candidate = root / rel
        if not candidate.exists() or not candidate.is_file():
            raise ManifestVerificationError(f"Fichier manquant: {rel}")
        resolved = candidate.resolve()
        if not resolved.is_relative_to(root_resolved):
            raise ManifestVerificationError(f"Fichier hors du repertoire racine: {rel}")
        actual_size = candidate.stat().st_size
        if actual_size != entry["size_bytes"]:
            raise ManifestVerificationError(
                f"Taille divergente pour {rel}: attendu {entry['size_bytes']}, "
                f"observe {actual_size}"
            )
        actual_sha = sha256_file(candidate)
        if actual_sha != entry["sha256"]:
            raise ManifestVerificationError(
                f"SHA-256 divergent pour {rel}: attendu {entry['sha256']}, "
                f"observe {actual_sha}"
            )
    return validated
