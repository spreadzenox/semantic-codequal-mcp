"""Oracle formel ``sci prove-equivalence`` (e-graph ``sci-norm`` + Z3 ``sci-verify``).

Chaque paire (gauche, droite) est ecrite dans un depot Git jetable puis
soumise au vrai binaire ``target/release/sci`` (aucun ML : ``SCI_MODEL_DIR``
retire). Le mapping vers les labels formels ``dup_v2`` est strict :

* ``equal`` + ``P4_DEMONSTRATED`` sans hypothese -> ``A`` (preuve inconditionnelle) ;
* ``equal`` + ``P3_CONDITIONAL`` -> ``B`` applicable (preuve conditionnelle
  verifiee, hypotheses de domaine consignees) ;
* ``different`` (contre-exemple verifie) -> ``D`` ;
* ``unknown`` domine par reflexion/appels opaques ou dynamiques -> ``F``
  (indetermination, jamais un negatif) ;
* tout autre ``unknown`` -> ``None`` (aucun label formel).
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import tempfile
from collections.abc import Iterable, Mapping, Sequence
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any

from .schema import canonical_json, sha256_text

DYNAMIC_MARKERS = ("Reflection", "opaque or dynamic call")
PROOF_PROTOCOL = "sci prove-equivalence/egraph-n3+z3-smt-int-bool-v1"


def default_sci_binary() -> Path:
    env = os.environ.get("SCI_BINARY")
    if env:
        return Path(env)
    return Path(__file__).resolve().parents[2] / "target" / "release" / "sci"


def _clean_env() -> dict[str, str]:
    env = {k: v for k, v in os.environ.items() if k != "SCI_MODEL_DIR"}
    env.setdefault("GIT_AUTHOR_NAME", "sci-data")
    env.setdefault("GIT_AUTHOR_EMAIL", "sci-data@localhost")
    env.setdefault("GIT_COMMITTER_NAME", "sci-data")
    env.setdefault("GIT_COMMITTER_EMAIL", "sci-data@localhost")
    return env


def normalize_result(raw: Mapping[str, Any] | None) -> dict[str, Any]:
    """Resume stable d'une reponse ``prove_equivalence``."""
    if not isinstance(raw, Mapping):
        return {
            "relation": "error",
            "proof_level": "P0_UNKNOWN",
            "assumptions": [],
            "proof_artifact": None,
            "backend": None,
            "counterexamples": [],
            "missing_coverage": ["sci_error"],
            "reason": "ERROR",
            "verdict": "ERROR",
        }
    data = raw.get("data") if isinstance(raw.get("data"), Mapping) else {}
    return {
        "relation": str(data.get("relation") or "unknown"),
        "proof_level": str(raw.get("proof_level") or "P0_UNKNOWN"),
        "assumptions": [str(item) for item in raw.get("assumptions") or []],
        "proof_artifact": data.get("proof_artifact"),
        "backend": data.get("backend"),
        "counterexamples": list(raw.get("counterexamples") or []),
        "missing_coverage": [str(item) for item in data.get("missing_coverage") or []],
        "reason": str((raw.get("reason") or {}).get("code") or ""),
        "verdict": str(raw.get("verdict") or ""),
    }


def label_from_proof(result: Mapping[str, Any]) -> str | None:
    """Label formel A/B/D/F (ou None) d'un resultat normalise."""
    relation = result.get("relation")
    level = result.get("proof_level")
    if relation == "equal" and result.get("proof_artifact"):
        if level == "P4_DEMONSTRATED" and not result.get("assumptions"):
            return "A"
        if level in {"P3_CONDITIONAL", "P4_DEMONSTRATED"}:
            return "B"
    if relation == "different" and level in {"P3_CONDITIONAL", "P4_DEMONSTRATED"}:
        return "D"
    if relation == "unknown":
        missing = " ".join(result.get("missing_coverage") or [])
        if any(marker in missing for marker in DYNAMIC_MARKERS):
            return "F"
    return None


def oracle_record(
    result: Mapping[str, Any], *, left_source: str, right_source: str, extra: Mapping[str, Any]
) -> dict[str, Any]:
    """Document oracle (stocke en blob) : protocole, preuve ou temoin, sources."""
    return {
        "kind": "sci_data_v2/oracle/v21",
        "protocol": PROOF_PROTOCOL,
        "label": label_from_proof(result),
        "result": dict(result),
        "left_sha256": sha256_text(left_source),
        "right_sha256": sha256_text(right_source),
        **dict(extra),
    }


class SciProver:
    """Execute ``sci prove-equivalence`` sur des paires, en parallele borne."""

    def __init__(
        self,
        binary: str | Path | None = None,
        *,
        workers: int = 4,
        timeout_s: float = 60.0,
        tmp_root: str | Path | None = None,
    ) -> None:
        self.binary = Path(binary) if binary is not None else default_sci_binary()
        if not self.binary.is_file():
            raise FileNotFoundError(f"binaire sci introuvable: {self.binary}")
        self.workers = max(1, int(workers))
        self.timeout_s = float(timeout_s)
        self.tmp_root = None if tmp_root is None else str(tmp_root)
        self.calls = 0

    def _one(self, left: str, right: str) -> dict[str, Any]:
        env = _clean_env()
        tmp = tempfile.mkdtemp(prefix="sci-prove-", dir=self.tmp_root)
        try:
            Path(tmp, "left.py").write_text(left, encoding="utf-8")
            Path(tmp, "right.py").write_text(right, encoding="utf-8")
            subprocess.run(["git", "init", "-q"], cwd=tmp, check=True, env=env)
            subprocess.run(["git", "add", "-A"], cwd=tmp, check=True, env=env)
            query = {
                "repo": ".",
                "left": {"path": "left.py", "start_byte": 0, "end_byte": len(left.encode())},
                "right": {"path": "right.py", "start_byte": 0, "end_byte": len(right.encode())},
            }
            out = subprocess.run(
                [
                    str(self.binary),
                    "--repo-root",
                    tmp,
                    "prove-equivalence",
                    "--input",
                    "-",
                    "--json",
                ],
                input=json.dumps(query),
                capture_output=True,
                text=True,
                timeout=self.timeout_s,
                env=env,
                check=False,
            )
            try:
                raw = json.loads(out.stdout)
            except ValueError:
                raw = None
            return normalize_result(raw)
        except (OSError, subprocess.SubprocessError):
            return normalize_result(None)
        finally:
            shutil.rmtree(tmp, ignore_errors=True)

    def prove_many(self, pairs: Iterable[tuple[str, str, str]]) -> dict[str, dict[str, Any]]:
        """``pairs`` = (cle, gauche, droite) -> {cle: resultat normalise}."""
        items = list(pairs)
        results: dict[str, dict[str, Any]] = {}
        with ThreadPoolExecutor(self.workers) as pool:
            answers = pool.map(lambda item: self._one(item[1], item[2]), items)
            for (key, _left, _right), answer in zip(items, answers, strict=True):
                results[key] = answer
        self.calls += len(items)
        return results

    def _estimate_one(self, source: str) -> dict[str, Any]:
        env = _clean_env()
        tmp = tempfile.mkdtemp(prefix="sci-cost-", dir=self.tmp_root)
        try:
            Path(tmp, "target.py").write_text(source, encoding="utf-8")
            subprocess.run(["git", "init", "-q"], cwd=tmp, check=True, env=env)
            subprocess.run(["git", "add", "-A"], cwd=tmp, check=True, env=env)
            query = {
                "repo": ".",
                "target": {"path": "target.py", "start_byte": 0, "end_byte": len(source.encode())},
            }
            out = subprocess.run(
                [
                    str(self.binary),
                    "--repo-root",
                    tmp,
                    "estimate-resource-cost",
                    "--input",
                    "-",
                    "--json",
                ],
                input=json.dumps(query),
                capture_output=True,
                text=True,
                timeout=self.timeout_s,
                env=env,
                check=False,
            )
            raw = json.loads(out.stdout)
        except (OSError, subprocess.SubprocessError, ValueError):
            return {"error": True, "unknown_reasons": [], "cpu_status": None, "ram_status": None}
        finally:
            shutil.rmtree(tmp, ignore_errors=True)
        data = raw.get("data") or {} if isinstance(raw, Mapping) else {}
        return {
            "unknown_reasons": [str(r) for r in data.get("unknown_reasons") or []],
            "cpu_status": (data.get("cpu") or {}).get("status"),
            "ram_status": (data.get("ram_peak_extra") or {}).get("status"),
            "cpu_upper": (data.get("cpu") or {}).get("upper"),
            "ram_upper": (data.get("ram_peak_extra") or {}).get("upper"),
            "proof_level": raw.get("proof_level") if isinstance(raw, Mapping) else None,
        }

    def estimate_many(self, items: Iterable[tuple[str, str]]) -> dict[str, dict[str, Any]]:
        """``items`` = (cle, source) -> {cle: estimation statique de cout normalisee}."""
        items = list(items)
        with ThreadPoolExecutor(self.workers) as pool:
            answers = list(pool.map(lambda item: self._estimate_one(item[1]), items))
        self.calls += len(items)
        return {key: answer for (key, _src), answer in zip(items, answers, strict=True)}


def proof_cache_key(left: str, right: str) -> str:
    return sha256_text(canonical_json({"left": left, "right": right, "protocol": PROOF_PROTOCOL}))


def prove_with_cache(
    prover: SciProver,
    pairs: Sequence[tuple[str, str, str]],
    cache: dict[str, dict[str, Any]],
) -> dict[str, dict[str, Any]]:
    """Memoise par contenu : une meme paire n'est jamais prouvee deux fois."""
    by_key: dict[str, str] = {}
    unique: dict[str, tuple[str, str, str]] = {}
    for key, left, right in pairs:
        ck = proof_cache_key(left, right)
        by_key[key] = ck
        if ck not in cache:
            unique.setdefault(ck, (ck, left, right))
    if unique:
        cache.update(prover.prove_many(unique.values()))
    return {key: cache[ck] for key, ck in by_key.items()}


__all__ = [
    "DYNAMIC_MARKERS",
    "PROOF_PROTOCOL",
    "SciProver",
    "default_sci_binary",
    "label_from_proof",
    "normalize_result",
    "oracle_record",
    "proof_cache_key",
    "prove_with_cache",
]
