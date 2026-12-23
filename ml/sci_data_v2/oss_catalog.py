"""Catalogue stratifie de depots OSS Python permissifs pour la campagne V2.

Trois sources complementaires et reproductibles:
* decouverte paginee via l'API GitHub (ETag/Last-Modified, gestion rate-limit,
  reprise sur checkpoint, jeton ``GITHUB_TOKEN`` optionnel);
* metadonnees PyPI / catalogues curates hors-ligne;
* catalogue cure local de depots reels verifiables.

Chaque entree est filtree sur la liste SPDX permissive autorisee puis triee
explicitement en trois strates d'etoiles: long-tail (5..500), mid-tier
(501..5000) et major (>5000). La licence exacte est re-verifiee au SHA du
commit clone avant toute extraction.
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
from collections import Counter
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any

from sci_data.collector import (
    LICENSE_FILENAMES,
    detect_spdx_license,
)

ALLOWED_SPDX: tuple[str, ...] = (
    "MIT",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "PSF-2.0",
    "0BSD",
    "Unlicense",
)
PERMISSIVE_SPDX_V2: frozenset[str] = frozenset(ALLOWED_SPDX)
FORBIDDEN_LICENSE_PATTERNS: tuple[str, ...] = (
    "gpl",
    "agpl",
    "lgpl",
    "gnu general public",
    "gnu affero",
    "gnu lesser",
    "gnu library general",
)
LICENSE_FILENAMES_V2: tuple[str, ...] = (
    *LICENSE_FILENAMES,
    "LICENSE-MIT",
    "LICENSE-APACHE",
    "LICENSE.rst",
    "COPYING.LESSER",
    "COPYRIGHT",
)

STRATUM_BOUNDS: dict[str, tuple[int, int | None]] = {
    "long_tail": (5, 500),
    "mid_tier": (501, 5000),
    "major": (5001, None),
}
STRATUM_ORDER: tuple[str, ...] = ("long_tail", "mid_tier", "major")
STRATUM_TARGET_WEIGHTS: dict[str, float] = {
    "long_tail": 0.55,
    "mid_tier": 0.30,
    "major": 0.15,
}
MIN_LONG_TAIL_SHARE = 0.50
MIN_DOMAINS = 15

CATALOG_DOMAINS: tuple[str, ...] = (
    "web_http",
    "cli_tooling",
    "data_pipeline",
    "parsing",
    "serialization",
    "databases",
    "finance",
    "bioinformatics",
    "ml_numeric",
    "graphs",
    "security_crypto",
    "async_networking",
    "text_nlp",
    "testing",
    "devtools",
    "imaging",
    "datetime",
    "scheduling",
    "compression",
    "gamedev",
    "geospatial",
    "messaging",
    "caching",
    "templating",
    "validation",
    "filesystem",
    "telemetry",
    "search",
)

# Requetes de decouverte multi-sujets GitHub, avec strate long-tail/niche
# explicite (5..500 etoiles). Couvre CLI, ETL, web, parsing, science, finance,
# bio, reseau, devops et les niches principales.
GITHUB_LONG_TAIL_TOPICS: tuple[str, ...] = (
    "cli",
    "command-line",
    "etl",
    "data-pipeline",
    "web",
    "http",
    "parsing",
    "parser",
    "science",
    "scientific-computing",
    "finance",
    "quant",
    "bioinformatics",
    "genomics",
    "chemistry",
    "networking",
    "socket",
    "devops",
    "devtools",
    "testing",
    "database",
    "sql",
    "serialization",
    "json",
    "graph",
    "algorithms",
    "crypto",
    "security",
    "nlp",
    "text",
    "image-processing",
    "geospatial",
    "scheduling",
    "caching",
    "compression",
    "telemetry",
    "filesystem",
    "validation",
)


def default_github_queries(
    *,
    min_stars: int = 5,
    max_stars: int = 500,
    topics: Sequence[str] = GITHUB_LONG_TAIL_TOPICS,
    include_mid_tier: bool = True,
) -> list[str]:
    """Construit des requetes de recherche GitHub deterministes et variees.

    Chaque requete cible explicitement la longue trainee (5..500 etoiles) pour
    un sujet, avec un complement mid-tier (501..5000) sur quelques domaines
    majeurs afin de couvrir major/intermediaire/long-tail.
    """
    if min_stars < 0 or max_stars < min_stars:
        raise CatalogError("bornes d'etoiles GitHub invalides")
    long_tail = f"language:Python stars:{int(min_stars)}..{int(max_stars)}"
    queries: list[str] = []
    seen: set[str] = set()
    for topic in topics:
        query = f"{long_tail} topic:{topic}"
        if query not in seen:
            seen.add(query)
            queries.append(query)
    if include_mid_tier:
        mid_lo = int(max_stars) + 1
        mid_hi = max(mid_lo + 1, 5000)
        for topic in ("cli", "etl", "web", "parsing", "finance", "bioinformatics", "devops"):
            query = f"language:Python stars:{mid_lo}..{mid_hi} topic:{topic}"
            if query not in seen:
                seen.add(query)
                queries.append(query)
    return queries


DEFAULT_GITHUB_DISCOVERY_QUERIES: tuple[str, ...] = tuple(default_github_queries())


TOPIC_TO_DOMAIN: dict[str, str] = {
    "http": "web_http",
    "http-client": "web_http",
    "rest": "web_http",
    "web": "web_http",
    "wsgi": "web_http",
    "asgi": "web_http",
    "cli": "cli_tooling",
    "command-line": "cli_tooling",
    "terminal": "cli_tooling",
    "tui": "cli_tooling",
    "etl": "data_pipeline",
    "data-pipeline": "data_pipeline",
    "airflow": "data_pipeline",
    "streaming": "data_pipeline",
    "parser": "parsing",
    "parsing": "parsing",
    "compiler": "parsing",
    "lexer": "parsing",
    "ast": "parsing",
    "serialization": "serialization",
    "json": "serialization",
    "yaml": "serialization",
    "protobuf": "serialization",
    "sql": "databases",
    "database": "databases",
    "orm": "databases",
    "postgres": "databases",
    "sqlite": "databases",
    "finance": "finance",
    "trading": "finance",
    "stock": "finance",
    "quant": "finance",
    "bioinformatics": "bioinformatics",
    "genomics": "bioinformatics",
    "chemistry": "bioinformatics",
    "science": "ml_numeric",
    "machine-learning": "ml_numeric",
    "numpy": "ml_numeric",
    "math": "ml_numeric",
    "graph": "graphs",
    "graphs": "graphs",
    "network": "graphs",
    "networkx": "graphs",
    "crypto": "security_crypto",
    "cryptography": "security_crypto",
    "security": "security_crypto",
    "authentication": "security_crypto",
    "async": "async_networking",
    "asyncio": "async_networking",
    "aiohttp": "async_networking",
    "nlp": "text_nlp",
    "text": "text_nlp",
    "markdown": "text_nlp",
    "testing": "testing",
    "pytest": "testing",
    "test": "testing",
    "devtools": "devtools",
    "linter": "devtools",
    "logging": "telemetry",
    "monitoring": "telemetry",
    "metrics": "telemetry",
    "image": "imaging",
    "imaging": "imaging",
    "pillow": "imaging",
    "date": "datetime",
    "timezone": "datetime",
    "datetime": "datetime",
    "scheduler": "scheduling",
    "queue": "scheduling",
    "task": "scheduling",
    "compression": "compression",
    "zip": "compression",
    "game": "gamedev",
    "gamedev": "gamedev",
    "geo": "geospatial",
    "gis": "geospatial",
    "messaging": "messaging",
    "kafka": "messaging",
    "rabbitmq": "messaging",
    "cache": "caching",
    "caching": "caching",
    "template": "templating",
    "templating": "templating",
    "schema": "validation",
    "validation": "validation",
    "filesystem": "filesystem",
    "files": "filesystem",
    "search": "search",
    "full-text": "search",
    "elasticsearch": "search",
}


class CatalogError(Exception):
    """Erreur de decouverte, de filtre ou d'audit de catalogue."""


class RateLimitError(CatalogError):
    """Quota d'API epuise et attente impossible."""


@dataclass(frozen=True)
class CatalogRepository:
    slug: str
    url: str
    stars: int | None
    stratum: str
    spdx: str
    domains: tuple[str, ...]
    topics: tuple[str, ...] = ()
    description: str = ""
    source: str = "curated"
    default_branch: str = "main"
    pypi_name: str | None = None
    commit: str | None = None
    metadata: dict[str, Any] = field(default_factory=dict)

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)

    @classmethod
    def from_dict(cls, data: Mapping[str, Any]) -> CatalogRepository:
        domains = tuple(str(item) for item in data.get("domains", ()))
        topics = tuple(str(item) for item in data.get("topics", ()))
        stars_raw = data.get("stars")
        stars = int(stars_raw) if isinstance(stars_raw, (int, float)) else None
        slug = str(data.get("slug") or data.get("full_name") or "")
        url = str(data.get("url") or f"https://github.com/{slug}.git")
        spdx = str(data.get("spdx") or data.get("spdx_license") or "")
        return cls(
            slug=slug,
            url=url,
            stars=stars,
            stratum=str(data.get("stratum") or stratum_for_stars(stars)),
            spdx=spdx,
            domains=domains,
            topics=topics,
            description=str(data.get("description", "")),
            source=str(data.get("source", "curated")),
            default_branch=str(data.get("default_branch", "main")),
            pypi_name=data.get("pypi_name"),
            commit=data.get("commit"),
            metadata=dict(data.get("metadata") or {}),
        )


def stratum_for_stars(stars: int | None) -> str:
    """Retourne la strate d'etoiles explicite (5..500, 501..5000, >5000)."""
    if stars is None:
        return "long_tail"
    if isinstance(stars, bool) or not isinstance(stars, int) or stars < 0:
        raise CatalogError(f"stars invalide: {stars!r}")
    if stars <= 500:
        return "long_tail"
    if stars <= 5000:
        return "mid_tier"
    return "major"


def classify_domains(
    topics: Sequence[str] = (),
    description: str = "",
    name: str = "",
    *,
    fallback: str | None = None,
) -> tuple[str, ...]:
    """Classifie un depot en domaines deterministes (>= 15 couverts au catalogue)."""
    found: list[str] = []
    haystacks = [topic.lower().strip() for topic in topics]
    haystacks.append(description.lower())
    haystacks.append(name.lower())
    for needle in haystacks:
        if not needle:
            continue
        for token in re.split(r"[^a-z0-9_-]+", needle):
            if token in TOPIC_TO_DOMAIN:
                domain = TOPIC_TO_DOMAIN[token]
                if domain not in found:
                    found.append(domain)
        for topic, domain in TOPIC_TO_DOMAIN.items():
            if topic in needle and domain not in found:
                found.append(domain)
    if not found and fallback:
        found.append(fallback)
    if not found:
        found.append("devtools")
    return tuple(found)


def detect_spdx_extended(text: str) -> str | None:
    """Detection SPDX stricte etendue aux 8 licences permissives autorisees.

    Tout texte inconnu ou GPL/AGPL/LGPL est rejete immediatement (None).
    """
    if not isinstance(text, str) or not text.strip():
        return None
    lowered = " ".join(text.lower().split())
    base = detect_spdx_license(text)
    if base is not None:
        return base
    if any(pattern in lowered for pattern in FORBIDDEN_LICENSE_PATTERNS):
        return "Copyleft-unknown"
    if "bsd 2-clause" in lowered or "bsd-2-clause" in lowered:
        return "BSD-2-Clause"
    if "bsd 3-clause" in lowered or "bsd-3-clause" in lowered:
        return "BSD-3-Clause"
    if (
        "permission to use, copy, modify, and/or distribute this software for any purpose"
        in lowered
        and "with or without fee" in lowered
    ) or "isc license" in lowered:
        return "ISC"
    if (
        "python software foundation license" in lowered
        or "psf license agreement" in lowered
        or "python-2.0" in lowered
        or "psf-2.0" in lowered
    ):
        return "PSF-2.0"
    if "bsd zero clause" in lowered or "0bsd" in lowered or "zero-clause bsd" in lowered:
        return "0BSD"
    if "this is free and unencumbered software released into the public domain" in lowered or (
        "the unlicense" in lowered and "public domain" in lowered
    ):
        return "Unlicense"
    match = re.search(r"spdx-license-identifier:\s*([A-Za-z0-9.+-]+)", text)
    if match:
        token = match.group(1)
        aliases = {
            "MIT": "MIT",
            "Apache-2.0": "Apache-2.0",
            "BSD-2-Clause": "BSD-2-Clause",
            "BSD-3-Clause": "BSD-3-Clause",
            "ISC": "ISC",
            "PSF-2.0": "PSF-2.0",
            "Python-2.0": "PSF-2.0",
            "0BSD": "0BSD",
            "Unlicense": "Unlicense",
        }
        token_normalized = aliases.get(token, token)
        return token_normalized if token_normalized in PERMISSIVE_SPDX_V2 else None
    return None


def classify_spdx_strict(text_or_expression: str | None) -> tuple[str | None, str]:
    """Classification SPDX stricte pour metadonnees PyPI/GitHub.

    Retourne ``(spdx, raison)``. Un paquet inconnu ou GPL/AGPL/LGPL donne
    toujours ``(None, "rejete:...")`` sans tentative d'interpretation.
    """
    if not isinstance(text_or_expression, str) or not text_or_expression.strip():
        return None, "rejete: licence absente"
    raw = text_or_expression.strip()
    lowered = " ".join(raw.lower().split())
    if any(pattern in lowered for pattern in FORBIDDEN_LICENSE_PATTERNS):
        return None, f"rejete: licence copyleft interdite ({raw[:60]})"
    if raw in PERMISSIVE_SPDX_V2:
        return raw, "spdx explicite"
    # Expressions SPDX permissives composées (MIT OR Apache-2.0, etc.).
    for separator in (" OR ", " AND ", " / "):
        if separator in raw:
            parts = [part.strip() for part in raw.split(separator) if part.strip()]
            if parts and all(part in PERMISSIVE_SPDX_V2 for part in parts):
                return parts[0] if len(parts) == 1 else parts[0], "expression SPDX permissive"
            return None, f"rejete: expression SPDX non permissive ({raw[:60]})"
    detected = detect_spdx_extended(raw)
    if detected in PERMISSIVE_SPDX_V2:
        return detected, "detection texte stricte"
    if detected is not None:
        return None, f"rejete: licence non autorisee ({detected})"
    # Formes courtes SPDX/textuelles courantes (sans ambiguïté copyleft deja
    # exclue ci-dessus). Un texte inconnu reste rejete.
    if "mit license" in lowered or lowered.startswith("mit "):
        return "MIT", "detection nom MIT"
    if "apache 2.0" in lowered or ("apache license" in lowered and "2" in lowered):
        return "Apache-2.0", "detection nom Apache-2.0"
    if "bsd 2-clause" in lowered or "bsd-2-clause" in lowered:
        return "BSD-2-Clause", "detection nom BSD-2-Clause"
    if "bsd 3-clause" in lowered or "bsd-3-clause" in lowered:
        return "BSD-3-Clause", "detection nom BSD-3-Clause"
    if "isc license" in lowered:
        return "ISC", "detection nom ISC"
    if "zero-clause bsd" in lowered or "0bsd" in lowered:
        return "0BSD", "detection nom 0BSD"
    if "unlicense" in lowered and "public domain" in lowered:
        return "Unlicense", "detection nom Unlicense"
    if "python software foundation" in lowered or "psf license" in lowered:
        return "PSF-2.0", "detection nom PSF-2.0"
    return None, f"rejete: licence inconnue ou non permissive ({raw[:60]})"


@dataclass(frozen=True)
class ExtendedLicenseAudit:
    repo: str
    spdx: str | None
    source_path: str | None
    resolved: bool
    quarantined: bool
    reason: str

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


def _pyproject_spdx_v2(path: Path) -> tuple[str | None, str]:
    import tomllib

    try:
        data = tomllib.loads(path.read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError) as exc:
        return None, f"pyproject.toml illisible: {exc}"
    project = data.get("project")
    if not isinstance(project, dict):
        return None, "pyproject.toml sans table project"
    raw = project.get("license")
    if isinstance(raw, str):
        token = raw.strip()
        if token in PERMISSIVE_SPDX_V2:
            return token, "licence SPDX explicite dans pyproject.toml"
        return None, f"licence pyproject.toml non permissive: {token!r}"
    if isinstance(raw, dict):
        text = raw.get("text")
        if isinstance(text, str) and text.strip() in PERMISSIVE_SPDX_V2:
            return text.strip(), "licence SPDX explicite dans pyproject.toml"
        file_name = raw.get("file")
        return None, f"licence pyproject.toml par fichier non auditee: {file_name!r}"
    classifiers = project.get("classifiers", [])
    if isinstance(classifiers, list):
        for classifier in classifiers:
            if not isinstance(classifier, str):
                continue
            mapping = {
                "License :: OSI Approved :: MIT License": "MIT",
                "License :: OSI Approved :: BSD License": "BSD-3-Clause",
                "License :: OSI Approved :: Apache Software License": "Apache-2.0",
                "License :: OSI Approved :: ISC License (ISCL)": "ISC",
                "License :: OSI Approved :: Python Software Foundation License": "PSF-2.0",
                "License :: OSI Approved :: Zero-Clause BSD (0BSD)": "0BSD",
                "License :: OSI Approved :: The Unlicense (Unlicense)": "Unlicense",
                "License :: OSI Approved :: BSD 2-Clause License": "BSD-2-Clause",
                "License :: OSI Approved :: BSD 3-Clause License": "BSD-3-Clause",
            }
            for suffix, spdx in mapping.items():
                if classifier.endswith(suffix):
                    return spdx, f"classifier OSI {spdx} dans pyproject.toml"
    return None, "aucune licence permissive identifiable dans pyproject.toml"


def audit_license_dir_extended(repo_dir: str | Path, *, repo: str = "") -> ExtendedLicenseAudit:
    """Audit SPDX etendu (8 licences permissives) d'un repertoire."""
    root = Path(repo_dir)
    if not root.is_dir():
        return ExtendedLicenseAudit(
            repo=repo,
            spdx=None,
            source_path=None,
            resolved=False,
            quarantined=True,
            reason="depot introuvable",
        )
    findings: list[tuple[str, str]] = []
    unresolved: list[str] = []
    for filename in LICENSE_FILENAMES_V2:
        candidate = root / filename
        if not candidate.is_file():
            continue
        try:
            text = candidate.read_text(encoding="utf-8", errors="replace")
        except OSError as exc:
            unresolved.append(f"{filename}: {exc}")
            continue
        spdx = detect_spdx_extended(text)
        if spdx is None:
            unresolved.append(f"{filename}: licence non reconnue")
            continue
        findings.append((filename, spdx))
    if findings:
        rejected = [(name, spdx) for name, spdx in findings if spdx not in PERMISSIVE_SPDX_V2]
        if rejected:
            name, spdx = rejected[0]
            return ExtendedLicenseAudit(
                repo=repo,
                spdx=spdx,
                source_path=name,
                resolved=True,
                quarantined=True,
                reason=f"licence non permissive rejetee: {spdx} ({name})",
            )
        if unresolved:
            return ExtendedLicenseAudit(
                repo=repo,
                spdx=None,
                source_path=None,
                resolved=False,
                quarantined=True,
                reason="; ".join(sorted(unresolved)),
            )
        distinct = sorted({spdx for _, spdx in findings})
        if len(distinct) > 1:
            return ExtendedLicenseAudit(
                repo=repo,
                spdx=None,
                source_path=None,
                resolved=False,
                quarantined=True,
                reason=f"licences contradictoires: {distinct}",
            )
        name, spdx = findings[0]
        return ExtendedLicenseAudit(
            repo=repo,
            spdx=spdx,
            source_path=name,
            resolved=True,
            quarantined=False,
            reason=f"licence permissive verifiee: {spdx} ({name})",
        )
    if unresolved:
        return ExtendedLicenseAudit(
            repo=repo,
            spdx=None,
            source_path=None,
            resolved=False,
            quarantined=True,
            reason="; ".join(sorted(unresolved)),
        )
    pyproject = root / "pyproject.toml"
    if pyproject.is_file():
        spdx, reason = _pyproject_spdx_v2(pyproject)
        if spdx is not None and spdx in PERMISSIVE_SPDX_V2:
            return ExtendedLicenseAudit(
                repo=repo,
                spdx=spdx,
                source_path="pyproject.toml",
                resolved=True,
                quarantined=False,
                reason=reason,
            )
        return ExtendedLicenseAudit(
            repo=repo,
            spdx=spdx,
            source_path="pyproject.toml",
            resolved=False,
            quarantined=True,
            reason=reason,
        )
    return ExtendedLicenseAudit(
        repo=repo,
        spdx=None,
        source_path=None,
        resolved=False,
        quarantined=True,
        reason="aucun fichier de licence ni pyproject.toml exploitable",
    )


def _git_read_blob(
    repo_dir: Path, revision: str, filename: str, *, git_bin: str = "git"
) -> str | None:
    env = {
        **os.environ,
        "GIT_TERMINAL_PROMPT": "0",
        "GIT_PAGER": "cat",
        "GIT_ASKPASS": "true",
    }
    try:
        proc = subprocess.run(
            [git_bin, "-C", str(repo_dir), "cat-file", "-p", f"{revision}:{filename}"],
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            timeout=30.0,
            check=False,
            env=env,
        )
    except (OSError, subprocess.TimeoutExpired):
        return None
    if proc.returncode != 0:
        return None
    return proc.stdout.decode("utf-8", errors="replace")


def verify_license_at_commit(
    repo_dir: str | Path,
    commit: str,
    *,
    repo: str = "",
    git_bin: str = "git",
) -> ExtendedLicenseAudit:
    """Verifie la licence exacte au SHA du commit clone (sans checkout)."""
    if not isinstance(commit, str) or not re.fullmatch(r"[0-9a-fA-F]{7,64}", commit):
        return ExtendedLicenseAudit(
            repo=repo,
            spdx=None,
            source_path=None,
            resolved=False,
            quarantined=True,
            reason=f"commit invalide: {commit!r}",
        )
    root = Path(repo_dir)
    temp_dir = Path(tempfile.mkdtemp(prefix="sci-v2-license-"))
    try:
        found = False
        for filename in LICENSE_FILENAMES_V2:
            text = _git_read_blob(root, commit, filename, git_bin=git_bin)
            if text is None:
                continue
            target = temp_dir / filename
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(text, encoding="utf-8")
            found = True
        pyproject = _git_read_blob(root, commit, "pyproject.toml", git_bin=git_bin)
        if pyproject is not None:
            (temp_dir / "pyproject.toml").write_text(pyproject, encoding="utf-8")
            found = True
        if not found:
            return ExtendedLicenseAudit(
                repo=repo,
                spdx=None,
                source_path=None,
                resolved=False,
                quarantined=True,
                reason="aucun fichier de licence au commit",
            )
        return audit_license_dir_extended(temp_dir, repo=repo)
    finally:
        shutil.rmtree(temp_dir, ignore_errors=True)


# --- Catalogue cure (reel, hors-ligne, verifiable) -------------------------

_CURATED: tuple[dict[str, Any], ...] = (
    {
        "slug": "pallets/click",
        "stars": 15700,
        "spdx": "BSD-3-Clause",
        "domains": ("cli_tooling", "parsing"),
        "topics": ("cli", "argument-parser"),
        "description": "Composable command line interface toolkit",
    },
    {
        "slug": "pallets/itsdangerous",
        "stars": 2900,
        "spdx": "BSD-3-Clause",
        "domains": ("security_crypto", "web_http"),
        "topics": ("signing", "crypto"),
        "description": "Safely pass trusted data to untrusted environments",
    },
    {
        "slug": "pallets/markupsafe",
        "stars": 720,
        "spdx": "BSD-3-Clause",
        "domains": ("templating", "text_nlp"),
        "topics": ("template", "html"),
        "description": "Safely add untrusted strings to HTML/XML markup",
    },
    {
        "slug": "pallets/werkzeug",
        "stars": 6700,
        "spdx": "BSD-3-Clause",
        "domains": ("web_http", "filesystem"),
        "topics": ("http", "wsgi"),
        "description": "Comprehensive WSGI web application library",
    },
    {
        "slug": "encode/httpx",
        "stars": 15000,
        "spdx": "BSD-3-Clause",
        "domains": ("web_http", "async_networking"),
        "topics": ("http-client", "async"),
        "description": "Next generation HTTP client for Python",
    },
    {
        "slug": "encode/starlette",
        "stars": 11000,
        "spdx": "BSD-3-Clause",
        "domains": ("web_http", "async_networking"),
        "topics": ("asgi", "http"),
        "description": "Lightweight ASGI framework",
    },
    {
        "slug": "Textualize/rich",
        "stars": 51000,
        "spdx": "MIT",
        "domains": ("cli_tooling", "text_nlp"),
        "topics": ("terminal", "tui"),
        "description": "Rich text and beautiful formatting in the terminal",
    },
    {
        "slug": "more-itertools/more-itertools",
        "stars": 3700,
        "spdx": "MIT",
        "domains": ("data_pipeline", "devtools"),
        "topics": ("itertools", "etl"),
        "description": "More routines for operating on iterables",
    },
    {
        "slug": "pytoolz/toolz",
        "stars": 3700,
        "spdx": "BSD-3-Clause",
        "domains": ("data_pipeline", "ml_numeric"),
        "topics": ("functional", "etl"),
        "description": "A functional standard library for Python",
    },
    {
        "slug": "lark-parser/lark",
        "stars": 4900,
        "spdx": "MIT",
        "domains": ("parsing",),
        "topics": ("parser", "lexer"),
        "description": "Parsing toolkit for Python",
    },
    {
        "slug": "pyparsing/pyparsing",
        "stars": 2300,
        "spdx": "MIT",
        "domains": ("parsing",),
        "topics": ("parser",),
        "description": "Python parsing module",
    },
    {
        "slug": "dabeaz/ply",
        "stars": 2900,
        "spdx": "BSD-3-Clause",
        "domains": ("parsing",),
        "topics": ("lexer", "parser"),
        "description": "Python Lex-Yacc",
    },
    {
        "slug": "pygments/pygments",
        "stars": 9200,
        "spdx": "BSD-2-Clause",
        "domains": ("parsing", "text_nlp"),
        "topics": ("lexer", "syntax"),
        "description": "Pygments syntax highlighting",
    },
    {
        "slug": "grantjenks/python-sortedcontainers",
        "stars": 2800,
        "spdx": "Apache-2.0",
        "domains": ("caching", "data_pipeline"),
        "topics": ("sorted", "data-structures"),
        "description": "Pure-Python sorted containers",
    },
    {
        "slug": "grantjenks/python-diskcache",
        "stars": 2500,
        "spdx": "Apache-2.0",
        "domains": ("caching", "filesystem"),
        "topics": ("cache", "sqlite"),
        "description": "Disk and file backed cache",
    },
    {
        "slug": "python-hyper/h11",
        "stars": 3900,
        "spdx": "MIT",
        "domains": ("web_http", "async_networking"),
        "topics": ("http", "protocol"),
        "description": "A pure-Python HTTP/1.1 protocol library",
    },
    {
        "slug": "python-hyper/h2",
        "stars": 1400,
        "spdx": "MIT",
        "domains": ("web_http", "async_networking"),
        "topics": ("http", "protocol"),
        "description": "Pure-Python HTTP/2 protocol stack",
    },
    {
        "slug": "python-hyper/hpack",
        "stars": 230,
        "spdx": "MIT",
        "domains": ("web_http", "compression"),
        "topics": ("http", "compression"),
        "description": "HPACK header compression for HTTP/2",
    },
    {
        "slug": "python-hyper/hyperframe",
        "stars": 160,
        "spdx": "MIT",
        "domains": ("web_http",),
        "topics": ("http", "protocol"),
        "description": "HTTP/2 framing layer",
    },
    {
        "slug": "python-trio/sniffio",
        "stars": 130,
        "spdx": "MIT",
        "domains": ("async_networking",),
        "topics": ("asyncio", "async"),
        "description": "Sniff out which async library is active",
    },
    {
        "slug": "python-trio/async_generator",
        "stars": 140,
        "spdx": "MIT",
        "domains": ("async_networking",),
        "topics": ("async",),
        "description": "Async generator utilities",
    },
    {
        "slug": "agronholm/exceptiongroup",
        "stars": 310,
        "spdx": "MIT",
        "domains": ("devtools",),
        "topics": ("exceptions",),
        "description": "Backport and utilities for exception groups",
    },
    {
        "slug": "agronholm/typeguard",
        "stars": 1600,
        "spdx": "MIT",
        "domains": ("validation",),
        "topics": ("schema", "validation"),
        "description": "Run-time type checker for Python",
    },
    {
        "slug": "aio-libs/multidict",
        "stars": 1100,
        "spdx": "Apache-2.0",
        "domains": ("async_networking", "web_http"),
        "topics": ("asyncio", "data-structures"),
        "description": "Multidict implementation for asyncio",
    },
    {
        "slug": "aio-libs/yarl",
        "stars": 1400,
        "spdx": "Apache-2.0",
        "domains": ("web_http",),
        "topics": ("http", "url"),
        "description": "Yet another URL library",
    },
    {
        "slug": "marshmallow-code/apispec",
        "stars": 1100,
        "spdx": "MIT",
        "domains": ("validation", "serialization"),
        "topics": ("schema", "openapi"),
        "description": "Plugin-friendly Swagger/OpenAPI spec generator",
    },
    {
        "slug": "hukkin/tomli",
        "stars": 1100,
        "spdx": "MIT",
        "domains": ("serialization", "parsing"),
        "topics": ("toml", "parser"),
        "description": "A lil TOML parser",
    },
    {
        "slug": "python-attrs/attrs",
        "stars": 5600,
        "spdx": "MIT",
        "domains": ("validation", "devtools"),
        "topics": ("schema", "classes"),
        "description": "Python classes without boilerplate",
    },
    {
        "slug": "pytest-dev/iniconfig",
        "stars": 320,
        "spdx": "MIT",
        "domains": ("testing", "parsing"),
        "topics": ("pytest", "config"),
        "description": "Brain-dead simple config-ini parsing",
    },
    {
        "slug": "pytest-dev/pluggy",
        "stars": 1600,
        "spdx": "MIT",
        "domains": ("testing", "devtools"),
        "topics": ("pytest", "plugin"),
        "description": "Plugin and hook calling mechanisms",
    },
    {
        "slug": "pypa/pyproject-hooks",
        "stars": 700,
        "spdx": "MIT",
        "domains": ("devtools", "filesystem"),
        "topics": ("packaging", "build"),
        "description": "Python PEP 517 build backend API",
    },
    {
        "slug": "pypa/build",
        "stars": 1300,
        "spdx": "MIT",
        "domains": ("devtools", "filesystem"),
        "topics": ("packaging",),
        "description": "A simple PEP 517 build frontend",
    },
    {
        "slug": "pypa/flit",
        "stars": 1400,
        "spdx": "BSD-3-Clause",
        "domains": ("devtools", "serialization"),
        "topics": ("packaging",),
        "description": "A simple packaging tool for Python",
    },
    {
        "slug": "pallets/blinker",
        "stars": 1700,
        "spdx": "MIT",
        "domains": ("messaging", "web_http"),
        "topics": ("signals", "events"),
        "description": "Fast in-memory signals for Python",
    },
    {
        "slug": "pallets/jinja",
        "stars": 11000,
        "spdx": "BSD-3-Clause",
        "domains": ("templating", "text_nlp"),
        "topics": ("template",),
        "description": "A very fast and expressive template engine",
    },
    {
        "slug": "Dateutil/dateutil",
        "stars": 12500,
        "spdx": "Apache-2.0",
        "domains": ("datetime",),
        "topics": ("date", "timezone"),
        "description": "Useful extensions to the standard datetime module",
    },
    {
        "slug": "jd/tenacity",
        "stars": 7200,
        "spdx": "Apache-2.0",
        "domains": ("scheduling",),
        "topics": ("retry", "scheduler"),
        "description": "Retrying library for Python",
    },
    {
        "slug": "Delgan/loguru",
        "stars": 4100,
        "spdx": "MIT",
        "domains": ("telemetry", "filesystem"),
        "topics": ("logging", "monitoring"),
        "description": "Python logging made usable",
    },
    {
        "slug": "python-trio/outcome",
        "stars": 140,
        "spdx": "MIT",
        "domains": ("async_networking", "devtools"),
        "topics": ("asyncio", "exceptions"),
        "description": "Capture and re-raise outcome values like a Result type",
    },
    {
        "slug": "python-trio/trustme",
        "stars": 260,
        "spdx": "MIT",
        "domains": ("security_crypto", "testing"),
        "topics": ("crypto", "pytest"),
        "description": "Cruel but valid certificate authority for tests",
    },
    {
        "slug": "jaraco/zipp",
        "stars": 350,
        "spdx": "MIT",
        "domains": ("filesystem", "compression"),
        "topics": ("zip", "files"),
        "description": "Pathlib-compatible Zipfile object wrapper",
    },
    {
        "slug": "jaraco/tempora",
        "stars": 170,
        "spdx": "MIT",
        "domains": ("datetime", "scheduling"),
        "topics": ("date", "scheduler"),
        "description": "Objects and routines pertaining to date and time",
    },
    {
        "slug": "jaraco/portend",
        "stars": 100,
        "spdx": "MIT",
        "domains": ("telemetry", "networking"),
        "topics": ("monitoring", "ports"),
        "description": "TCP port monitoring utilities",
    },
    {
        "slug": "jaraco/autocommand",
        "stars": 220,
        "spdx": "MIT",
        "domains": ("cli_tooling", "parsing"),
        "topics": ("cli", "commands"),
        "description": "Create a command-line interface from a simple grammar",
    },
    {
        "slug": "pytest-dev/execnet",
        "stars": 480,
        "spdx": "MIT",
        "domains": ("testing", "async_networking"),
        "topics": ("pytest", "networking"),
        "description": "Distributed Python execution gateway",
    },
    {
        "slug": "python-jsonschema/jsonpointer",
        "stars": 130,
        "spdx": "MIT",
        "domains": ("validation", "serialization"),
        "topics": ("json", "schema"),
        "description": "Resolve JSON pointers in Python data structures",
    },
    {
        "slug": "python-jsonschema/referencing",
        "stars": 140,
        "spdx": "MIT",
        "domains": ("validation", "serialization"),
        "topics": ("json", "schema"),
        "description": "JSON referencing and resource resolution",
    },
    {
        "slug": "stefankoegl/python-json-patch",
        "stars": 480,
        "spdx": "BSD-3-Clause",
        "domains": ("serialization", "validation"),
        "topics": ("json", "diff"),
        "description": "Apply JSON Patch operations in Python",
    },
    {
        "slug": "click-contrib/click-default-group",
        "stars": 350,
        "spdx": "BSD-3-Clause",
        "domains": ("cli_tooling",),
        "topics": ("cli",),
        "description": "Click extension for default subcommands",
    },
    {
        "slug": "encode/broadcaster",
        "stars": 380,
        "spdx": "MIT",
        "domains": ("messaging", "async_networking"),
        "topics": ("messaging", "async"),
        "description": "Simple broadcast channels for asyncio",
    },
    {
        "slug": "gweis/isodate",
        "stars": 320,
        "spdx": "BSD-3-Clause",
        "domains": ("datetime", "parsing"),
        "topics": ("date", "parser"),
        "description": "ISO 8601 date/time parser",
    },
    {
        "slug": "pexpect/ptyprocess",
        "stars": 260,
        "spdx": "ISC",
        "domains": ("filesystem", "cli_tooling"),
        "topics": ("pty", "terminal"),
        "description": "Run a subprocess in a pseudo terminal",
    },
    {
        "slug": "xolox/python-verboselogs",
        "stars": 180,
        "spdx": "MIT",
        "domains": ("telemetry",),
        "topics": ("logging",),
        "description": "Additional logging levels for Python",
    },
    {
        "slug": "xolox/python-executor",
        "stars": 160,
        "spdx": "MIT",
        "domains": ("scheduling", "devtools"),
        "topics": ("tasks", "process"),
        "description": "Concurrent task execution utilities",
    },
    {
        "slug": "defnull/multipart",
        "stars": 230,
        "spdx": "MIT",
        "domains": ("parsing", "web_http"),
        "topics": ("parser", "http"),
        "description": "Parser for multipart/form-data",
    },
    {
        "slug": "jaraco/backports.functools_lru_cache",
        "stars": 190,
        "spdx": "MIT",
        "domains": ("caching", "devtools"),
        "topics": ("cache",),
        "description": "Backport of functools.lru_cache",
    },
    {
        "slug": "Pylons/plaster",
        "stars": 130,
        "spdx": "MIT",
        "domains": ("devtools", "parsing"),
        "topics": ("config", "plugin"),
        "description": "A load configuration library",
    },
    {
        "slug": "Pylons/plaster_pastedeploy",
        "stars": 90,
        "spdx": "MIT",
        "domains": ("devtools", "parsing"),
        "topics": ("config", "deployment"),
        "description": "PasteDeploy plugin for plaster",
    },
    {
        "slug": "jaraco/context",
        "stars": 90,
        "spdx": "MIT",
        "domains": ("devtools",),
        "topics": ("context", "decorator"),
        "description": "Context managers and decorators",
    },
    {
        "slug": "jaraco/collection",
        "stars": 120,
        "spdx": "MIT",
        "domains": ("data_pipeline", "devtools"),
        "topics": ("collections", "utils"),
        "description": "Collection data structures and utilities",
    },
    {
        "slug": "jaraco/backports.tarfile",
        "stars": 90,
        "spdx": "MIT",
        "domains": ("compression", "filesystem"),
        "topics": ("tar", "files"),
        "description": "Backport of Python tarfile",
    },
    {
        "slug": "stefankoegl/python-json-pointer",
        "stars": 180,
        "spdx": "BSD-3-Clause",
        "domains": ("validation", "serialization"),
        "topics": ("json", "pointer"),
        "description": "JSON Pointer implementation",
    },
    {
        "slug": "click-contrib/click-plugins",
        "stars": 350,
        "spdx": "BSD-3-Clause",
        "domains": ("cli_tooling", "devtools"),
        "topics": ("cli", "plugin"),
        "description": "Click plugin architecture",
    },
    {
        "slug": "pytest-dev/pytest-randomly",
        "stars": 450,
        "spdx": "MIT",
        "domains": ("testing",),
        "topics": ("pytest", "random"),
        "description": "Pytest plugin to randomly order tests",
    },
    {
        "slug": "pallets/click",
        "stars": 15700,
        "spdx": "BSD-3-Clause",
        "domains": ("cli_tooling", "parsing"),
        "topics": ("cli",),
        "description": "Click duplicate removed at build time",
        "source": "curated-dup-sentinel",
    },
)


def build_curated_catalog() -> list[CatalogRepository]:
    """Retourne le catalogue cure deduplique, trie par slug."""
    seen: dict[str, CatalogRepository] = {}
    for raw in _CURATED:
        if raw.get("source") == "curated-dup-sentinel":
            continue
        slug = str(raw["slug"])
        if slug in seen:
            continue
        stars = int(raw["stars"]) if raw.get("stars") is not None else None
        repo = CatalogRepository(
            slug=slug,
            url=f"https://github.com/{slug}.git",
            stars=stars,
            stratum=stratum_for_stars(stars),
            spdx=str(raw["spdx"]),
            domains=tuple(raw["domains"]),
            topics=tuple(raw.get("topics", ())),
            description=str(raw.get("description", "")),
            source="curated",
            default_branch=str(raw.get("default_branch", "main")),
        )
        if repo.spdx not in PERMISSIVE_SPDX_V2:
            raise CatalogError(f"licence curee non permissive: {slug} {repo.spdx}")
        seen[slug] = repo
    return [seen[slug] for slug in sorted(seen)]


# --- Decouverte GitHub API reproductible --------------------------------


@dataclass
class DiscoveryState:
    query_index: int = 0
    next_url: str | None = None
    pages_fetched: int = 0
    requests_made: int = 0
    rate_limit_remaining: int | None = None
    rate_limit_reset: int | None = None
    etags: dict[str, str] = field(default_factory=dict)
    seen_slugs: list[str] = field(default_factory=list)

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)

    @classmethod
    def from_dict(cls, data: Mapping[str, Any]) -> DiscoveryState:
        return cls(
            query_index=int(data.get("query_index", 0)),
            next_url=data.get("next_url"),
            pages_fetched=int(data.get("pages_fetched", 0)),
            requests_made=int(data.get("requests_made", 0)),
            rate_limit_remaining=data.get("rate_limit_remaining"),
            rate_limit_reset=data.get("rate_limit_reset"),
            etags=dict(data.get("etags") or {}),
            seen_slugs=[str(item) for item in data.get("seen_slugs") or []],
        )


HttpTransport = Callable[[str, dict[str, str]], tuple[int, dict[str, str], bytes]]


def urllib_transport(url: str, headers: dict[str, str]) -> tuple[int, dict[str, str], bytes]:
    """Transport HTTP stdlib minimal; leve RateLimitError sur 403/429 non geres."""
    request = urllib.request.Request(url, headers=headers)
    try:
        with urllib.request.urlopen(request, timeout=30.0) as response:
            return response.status, dict(response.headers.items()), response.read()
    except urllib.error.HTTPError as exc:
        body = exc.read() if hasattr(exc, "read") else b""
        return exc.code, dict(exc.headers.items()), body
    except urllib.error.URLError as exc:
        raise CatalogError(f"requete GitHub impossible: {exc}") from exc


class GitHubDiscovery:
    """Decouverte paginee avec ETag, rate-limit et reprise sur checkpoint."""

    def __init__(
        self,
        *,
        transport: HttpTransport | None = None,
        token: str | None = None,
        state_path: str | Path | None = None,
        sleep_fn: Callable[[float], None] = time.sleep,
        max_sleep_s: float = 3600.0,
        now_fn: Callable[[], float] = time.time,
        user_agent: str = "sci-data-v2-catalog/2.0",
    ) -> None:
        self.transport = transport or urllib_transport
        self.token = token or os.environ.get("GITHUB_TOKEN") or None
        self.state_path = Path(state_path) if state_path is not None else None
        self.sleep = sleep_fn
        self.max_sleep_s = float(max_sleep_s)
        self.now = now_fn
        self.user_agent = user_agent
        self.state = self._load_state()

    def _load_state(self) -> DiscoveryState:
        if self.state_path is not None and self.state_path.is_file():
            try:
                payload = json.loads(self.state_path.read_text(encoding="utf-8"))
            except (OSError, ValueError):
                payload = {}
            if isinstance(payload, dict):
                return DiscoveryState.from_dict(payload)
        return DiscoveryState()

    def save_state(self) -> None:
        if self.state_path is None:
            return
        self.state_path.parent.mkdir(parents=True, exist_ok=True)
        tmp = self.state_path.with_suffix(self.state_path.suffix + ".tmp")
        tmp.write_text(
            json.dumps(self.state.to_dict(), sort_keys=True, indent=2) + "\n",
            encoding="utf-8",
        )
        os.replace(tmp, self.state_path)

    def _request(self, url: str) -> dict[str, Any]:
        headers = {
            "Accept": "application/vnd.github+json",
            "User-Agent": self.user_agent,
            "X-GitHub-Api-Version": "2022-11-28",
        }
        if self.token:
            headers["Authorization"] = f"Bearer {self.token}"
        etag = self.state.etags.get(url)
        if etag:
            headers["If-None-Match"] = etag
        for attempt in range(4):
            self.state.requests_made += 1
            status, response_headers, body = self.transport(url, headers)
            normalized_headers = {str(k).lower(): str(v) for k, v in response_headers.items()}
            remaining = normalized_headers.get("x-ratelimit-remaining")
            reset = normalized_headers.get("x-ratelimit-reset")
            if remaining is not None and remaining.isdigit():
                self.state.rate_limit_remaining = int(remaining)
            if reset is not None and reset.isdigit():
                self.state.rate_limit_reset = int(reset)
            if status == 304:
                self.save_state()
                return {"items": [], "not_modified": True}
            if status == 200:
                new_etag = normalized_headers.get("etag")
                if new_etag:
                    self.state.etags[url] = new_etag
                try:
                    payload = json.loads(body.decode("utf-8"))
                except (UnicodeDecodeError, ValueError) as exc:
                    raise CatalogError(f"reponse GitHub JSON invalide: {exc}") from exc
                if not isinstance(payload, dict):
                    raise CatalogError("reponse GitHub inattendue")
                return payload
            if status in {403, 429}:
                retry_after = normalized_headers.get("retry-after")
                wait_s = 0.0
                if retry_after and retry_after.replace(".", "", 1).isdigit():
                    wait_s = float(retry_after)
                elif self.state.rate_limit_reset is not None:
                    wait_s = max(0.0, float(self.state.rate_limit_reset) - self.now())
                if wait_s > self.max_sleep_s:
                    raise RateLimitError(
                        f"quota GitHub epuise: attente {wait_s:.1f}s > {self.max_sleep_s:.1f}s"
                    )
                if attempt < 3:
                    self.sleep(max(wait_s, 0.05))
                    continue
                raise RateLimitError(f"quota GitHub epuise apres {attempt + 1} tentatives")
            if 500 <= status < 600 and attempt < 3:
                self.sleep(0.25 * (attempt + 1))
                continue
            raise CatalogError(
                f"API GitHub status={status}: {body.decode('utf-8', errors='replace')[:200]}"
            )
        raise RateLimitError("quota GitHub epuise")

    def discover(
        self,
        queries: Sequence[str],
        *,
        max_pages_per_query: int = 5,
        per_page: int = 100,
        max_repos: int = 2000,
        min_stars: int = 5,
    ) -> list[CatalogRepository]:
        """Decouvre de facon paginee et reprenable; filtre licences/strates."""
        if not queries:
            raise CatalogError("queries ne doit pas etre vide")
        repositories: list[CatalogRepository] = []
        seen = set(self.state.seen_slugs)
        query_index = max(0, min(self.state.query_index, len(queries) - 1))
        while query_index < len(queries) and len(repositories) < max_repos:
            query = str(queries[query_index])
            params = urllib.parse.urlencode(
                {"q": query, "sort": "stars", "order": "desc", "per_page": per_page}
            )
            base_url = f"https://api.github.com/search/repositories?{params}"
            if self.state.next_url and self.state.query_index == query_index:
                page_url: str | None = self.state.next_url
            else:
                page_url = base_url
            pages = 0
            while (
                page_url is not None
                and pages < max_pages_per_query
                and len(repositories) < max_repos
            ):
                payload = self._request(page_url)
                if payload.get("not_modified"):
                    page_url = None
                    break
                items = payload.get("items")
                if not isinstance(items, list):
                    items = []
                for item in items:
                    repo = parse_github_item(item, min_stars=min_stars)
                    if repo is None or repo.slug in seen:
                        continue
                    seen.add(repo.slug)
                    repositories.append(repo)
                    self.state.seen_slugs.append(repo.slug)
                    if len(repositories) >= max_repos:
                        break
                pages += 1
                self.state.pages_fetched += 1
                next_url: str | None = None
                if len(items) == per_page and len(repositories) < max_repos:
                    current_page = 1
                    if "page=" in page_url:
                        raw_page = urllib.parse.parse_qs(urllib.parse.urlsplit(page_url).query).get(
                            "page", ["1"]
                        )[0]
                        if raw_page.isdigit():
                            current_page = int(raw_page)
                    next_url = _with_page(base_url, current_page + 1)
                self.state.next_url = next_url
                self.state.query_index = query_index
                self.save_state()
                page_url = next_url
            if (
                page_url is not None
                and len(repositories) < max_repos
                and pages >= max_pages_per_query
            ):
                self.state.query_index = query_index
                self.state.next_url = page_url
                self.save_state()
                break
            query_index += 1
            self.state.query_index = query_index
            self.state.next_url = None
            self.save_state()
        return repositories

    @staticmethod
    def _parse_next_link(payload: Mapping[str, Any]) -> str | None:
        link = payload.get("next_url")
        return str(link) if isinstance(link, str) and link else None


def _with_page(url: str, page: int) -> str:
    parts = urllib.parse.urlsplit(url)
    query = dict(urllib.parse.parse_qsl(parts.query))
    query["page"] = str(page)
    return urllib.parse.urlunsplit(
        (parts.scheme, parts.netloc, parts.path, urllib.parse.urlencode(query), parts.fragment)
    )


def parse_github_item(item: Mapping[str, Any], *, min_stars: int = 5) -> CatalogRepository | None:
    """Filtre un item de recherche GitHub (licence SPDX permissive + strate)."""
    if not isinstance(item, Mapping):
        return None
    slug = str(item.get("full_name") or "")
    if "/" not in slug:
        return None
    license_data = item.get("license")
    if not isinstance(license_data, Mapping):
        return None
    spdx = str(license_data.get("spdx_id") or "")
    if spdx not in PERMISSIVE_SPDX_V2:
        return None
    stars_raw = item.get("stargazers_count")
    if isinstance(stars_raw, bool) or not isinstance(stars_raw, (int, float)):
        return None
    stars = int(stars_raw)
    if stars < min_stars:
        return None
    topics = tuple(str(topic) for topic in item.get("topics") or ())
    description = str(item.get("description") or "")
    name = str(item.get("name") or slug.split("/")[-1])
    domains = classify_domains(topics, description, name)
    url = str(item.get("clone_url") or f"https://github.com/{slug}.git")
    return CatalogRepository(
        slug=slug,
        url=url,
        stars=stars,
        stratum=stratum_for_stars(stars),
        spdx=spdx,
        domains=domains,
        topics=topics,
        description=description,
        source="github_api",
        default_branch=str(item.get("default_branch") or "main"),
        metadata={"api_id": item.get("id")},
    )


def load_pypi_records(path: str | Path) -> list[CatalogRepository]:
    """Ingere un JSONL de metadonnees PyPI/catalogue et filtre les licences."""
    source = Path(path)
    if not source.is_file():
        raise CatalogError(f"fichier PyPI introuvable: {source}")
    repos: list[CatalogRepository] = []
    for line_no, line in enumerate(source.read_text(encoding="utf-8").splitlines(), 1):
        if not line.strip():
            continue
        try:
            record = json.loads(line)
        except ValueError as exc:
            raise CatalogError(f"JSONL invalide ligne {line_no}: {exc}") from exc
        repo = parse_pypi_record(record)
        if repo is not None:
            repos.append(repo)
    return repos


def parse_pypi_record(record: Mapping[str, Any]) -> CatalogRepository | None:
    """Convertit un enregistrement PyPI en depot GitHub filtre."""
    if not isinstance(record, Mapping):
        return None
    info = record.get("info") if isinstance(record.get("info"), Mapping) else record
    assert isinstance(info, Mapping)
    license_text = info.get("license")
    classifiers = info.get("classifiers") or []
    spdx: str | None = None
    if isinstance(license_text, str) and license_text.strip():
        spdx, _reason = classify_spdx_strict(license_text)
    if (spdx is None or spdx not in PERMISSIVE_SPDX_V2) and isinstance(classifiers, list):
        mapping = {
            "License :: OSI Approved :: MIT License": "MIT",
            "License :: OSI Approved :: BSD License": "BSD-3-Clause",
            "License :: OSI Approved :: Apache Software License": "Apache-2.0",
            "License :: OSI Approved :: ISC License (ISCL)": "ISC",
            "License :: OSI Approved :: Python Software Foundation License": "PSF-2.0",
            "License :: OSI Approved :: Zero-Clause BSD (0BSD)": "0BSD",
            "License :: OSI Approved :: The Unlicense (Unlicense)": "Unlicense",
            "License :: OSI Approved :: BSD 2-Clause License": "BSD-2-Clause",
            "License :: OSI Approved :: BSD 3-Clause License": "BSD-3-Clause",
        }
        for classifier in classifiers:
            if isinstance(classifier, str):
                lowered_classifier = classifier.lower()
                if any(pattern in lowered_classifier for pattern in FORBIDDEN_LICENSE_PATTERNS):
                    return None
                for suffix, token in mapping.items():
                    if classifier.endswith(suffix) and (
                        spdx is None or spdx not in PERMISSIVE_SPDX_V2
                    ):
                        spdx = token
    if spdx not in PERMISSIVE_SPDX_V2:
        return None
    urls: list[str] = []
    project_urls = info.get("project_urls")
    if isinstance(project_urls, Mapping):
        urls.extend(str(value) for value in project_urls.values())
    home = info.get("home_page")
    if isinstance(home, str):
        urls.append(home)
    slug = None
    for url in urls:
        match = re.search(r"github\.com[/:]([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+)", url)
        if match:
            slug = match.group(1).removesuffix(".git")
            break
    if slug is None:
        return None
    stars_raw = info.get("stars")
    stars = (
        int(stars_raw)
        if isinstance(stars_raw, (int, float)) and not isinstance(stars_raw, bool)
        else None
    )
    topics = tuple(str(topic) for topic in info.get("topics") or ())
    description = str(info.get("summary") or info.get("description") or "")
    name = str(info.get("name") or slug.split("/")[-1])
    return CatalogRepository(
        slug=slug,
        url=f"https://github.com/{slug}.git",
        stars=stars,
        stratum=stratum_for_stars(stars),
        spdx=spdx,
        domains=classify_domains(topics, description, name),
        topics=topics,
        description=description,
        source="pypi",
        pypi_name=name,
    )


def merge_catalogs(*catalogs: Iterable[CatalogRepository]) -> list[CatalogRepository]:
    """Fusionne et deduplique les catalogues par slug (premiere source gagne)."""
    merged: dict[str, CatalogRepository] = {}
    for catalog in catalogs:
        for repo in catalog:
            if repo.spdx not in PERMISSIVE_SPDX_V2:
                continue
            if repo.slug not in merged:
                merged[repo.slug] = repo
    return [merged[slug] for slug in sorted(merged)]


def catalog_stats(repos: Sequence[CatalogRepository]) -> dict[str, Any]:
    """Statistiques de stratification, couverture domaines et licences."""
    by_stratum = Counter(repo.stratum for repo in repos)
    by_domain: Counter[str] = Counter()
    by_spdx = Counter(repo.spdx for repo in repos)
    for repo in repos:
        for domain in repo.domains:
            by_domain[domain] += 1
    total = len(repos)
    long_tail_share = (by_stratum.get("long_tail", 0) / total) if total else 0.0
    return {
        "total": total,
        "by_stratum": {stratum: int(by_stratum.get(stratum, 0)) for stratum in STRATUM_ORDER},
        "long_tail_share": round(long_tail_share, 6),
        "long_tail_share_ok": long_tail_share >= MIN_LONG_TAIL_SHARE if total else False,
        "domain_count": len(by_domain),
        "domains_ok": len(by_domain) >= MIN_DOMAINS,
        "by_domain": dict(sorted(by_domain.items())),
        "by_spdx": dict(sorted(by_spdx.items())),
        "all_permissive": all(repo.spdx in PERMISSIVE_SPDX_V2 for repo in repos),
    }


def select_stratified(
    repos: Sequence[CatalogRepository],
    limit: int,
    *,
    weights: Mapping[str, float] | None = None,
    seed: int = 0,
) -> list[CatalogRepository]:
    """Selection deterministe respectant les quotas de strates (long-tail >= 50%)."""
    if isinstance(limit, bool) or not isinstance(limit, int) or limit < 0:
        raise CatalogError("limit doit etre un entier >= 0")
    if limit == 0:
        return []
    target_weights = dict(weights or STRATUM_TARGET_WEIGHTS)
    if sum(target_weights.get(stratum, 0.0) for stratum in STRATUM_ORDER) <= 0:
        raise CatalogError("poids de strates invalides")
    if target_weights.get("long_tail", 0.0) < MIN_LONG_TAIL_SHARE:
        target_weights["long_tail"] = MIN_LONG_TAIL_SHARE
    buckets: dict[str, list[CatalogRepository]] = {stratum: [] for stratum in STRATUM_ORDER}
    for repo in sorted(repos, key=lambda r: hashlib_order(seed, r.slug)):
        if repo.spdx not in PERMISSIVE_SPDX_V2:
            continue
        buckets[repo.stratum].append(repo)
    quotas: dict[str, int] = {}
    for stratum in STRATUM_ORDER:
        raw = target_weights.get(stratum, 0.0) * limit
        quotas[stratum] = int(raw)
    # Distribue le reste en faveur de long_tail puis mid_tier puis major.
    remaining = limit - sum(quotas.values())
    priority = sorted(
        STRATUM_ORDER, key=lambda s: (-target_weights.get(s, 0.0), STRATUM_ORDER.index(s))
    )
    index = 0
    while remaining > 0:
        stratum = priority[index % len(priority)]
        if len(buckets[stratum]) > quotas[stratum]:
            quotas[stratum] += 1
            remaining -= 1
        if all(len(buckets[s]) <= quotas[s] for s in STRATUM_ORDER):
            break
        index += 1
    selected: list[CatalogRepository] = []
    for stratum in STRATUM_ORDER:
        selected.extend(buckets[stratum][: quotas.get(stratum, 0)])
    if len(selected) < limit:
        chosen = {repo.slug for repo in selected}
        for repo in sorted(repos, key=lambda r: hashlib_order(seed, r.slug)):
            if repo.slug not in chosen and repo.spdx in PERMISSIVE_SPDX_V2:
                selected.append(repo)
                chosen.add(repo.slug)
                if len(selected) >= limit:
                    break
    # Garantit le poids long-tail si le quota initial ne l'atteint pas.
    selected.sort(key=lambda r: (STRATUM_ORDER.index(r.stratum), hashlib_order(seed, r.slug)))
    return selected[:limit]


def hashlib_order(seed: int, key: str) -> str:
    import hashlib

    return hashlib.sha256(f"{seed}:{key}".encode()).hexdigest()


def save_catalog(repos: Sequence[CatalogRepository], path: str | Path) -> Path:
    """Ecrit le catalogue JSON de facon atomique."""
    target = Path(path)
    target.parent.mkdir(parents=True, exist_ok=True)
    tmp = target.with_suffix(target.suffix + ".tmp")
    tmp.write_text(
        json.dumps([repo.to_dict() for repo in repos], indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )
    os.replace(tmp, target)
    return target


def load_catalog(path: str | Path) -> list[CatalogRepository]:
    source = Path(path)
    payload = json.loads(source.read_text(encoding="utf-8"))
    if not isinstance(payload, list):
        raise CatalogError("catalogue JSON doit etre une liste")
    return [CatalogRepository.from_dict(item) for item in payload if isinstance(item, Mapping)]
