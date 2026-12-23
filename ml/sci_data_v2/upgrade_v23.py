"""Mise a niveau atomique v2.3 : mesures appariees AB/BA CPU/RAM et Pareto.

Pour chaque ligne non opaque de ``perf_v2`` portant une alternative applicable
avec source SHA-256 valide, un sous-processus isole dans un conteneur Docker
durci execute les sources ``base`` et ``alt`` sur des copies identiques des
memes entrees deterministes (construites depuis ``row["id"]`` avec les regles
de ``ops_measure.py``) :

* 1 echauffement de chaque cote sur copies ``copy.deepcopy(data)`` avec
  verification d'equivalence exacte ``res_base == res_alt`` ;
* 7 paires AB/BA alternees de mesure CPU ``time.process_time_ns()`` (boucle
  interne ``k`` identique pour A et B quand un appel est court), plus le temps
  mural par paire ;
* comptage bytecode ``sys.monitoring`` ``ops_base`` / ``ops_alt`` ;
* pic memoire ``tracemalloc`` et octets alloues nets par paires sur copies
  fraiches.

Les gains continus sont ``g_cpu = median(log(cpu_base / cpu_alt))`` avec borne
basse conservative par bootstrap apparie des 7 paires, et
``g_ram = median(log(peak_base / peak_alt))`` avec
``g_ram_lo = min(log(peak_base / peak_alt))``. Les lignes sont reconciliees
strictement selon la regle Pareto conservatrice (pas de regression sur l'autre
axe) ; en cas d'echec d'execution, d'equivalence ou de timeout, ``targets[3:5]``
restent ``None`` (aucune imputation). Les lignes opaques et les lignes OSS
``optimal == True`` ne sont jamais modifiees. La publication est
transactionnelle (sauvegarde, staging, permutation atomique, retour arriere
complet).
"""

from __future__ import annotations

import contextlib
import hashlib
import json
import math
import os
import random
import re
import shutil
import sqlite3
import statistics
import subprocess
import sys
import tempfile
import time
from collections import Counter, defaultdict
from collections.abc import Mapping, Sequence
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any

from . import repair_v21 as repair
from .components import row_identity_tokens
from .ops_measure import build_perf_job, perf_row_category
from .schema import (
    DATASET_DUP,
    DATASET_PERF,
    SPLITS,
    canonical_json,
    example_content_hash,
    sha256_text,
)
from .shard_writer import (
    DISK_EXCLUDED_ROOT_FILES,
    _manifest_digest,
    _row_repo,
    production_audit_gate,
    validate_example_for_write,
)
from .upgrade_v22 import _write_dataset_shards_v22

DATA_VERSION = "v2.3"
V23_SEED = 2303
DOCKER_IMAGE = "python:3.13-alpine"
PAIRED_TIMEOUT_S = 2.0
PAIRED_REPEATS = 7
RAM_PAIRED_REPEATS = 3
MAX_CONTAINER_WORKERS = 2
DEFAULT_BATCH_SIZE = 100
DEFAULT_CACHE_DIR = "/tmp/sci_v23_cache"
BOOTSTRAP_REPLICATES = 2_000
MIN_INNER_NS = 50_000
TARGET_INNER_NS = 1_000_000
MAX_INNER_TOTAL_NS = 8_000_000
MAX_INNER_K = 1_000
CPU_GAIN_THRESHOLD = math.log(2.0)
RAM_GAIN_THRESHOLD = -math.log(0.70)
CACHE_BACKUP_FILES = (
    "manifest.json",
    "component_registry.sqlite",
    "index.sqlite",
)
_SHA_RE = re.compile(r"^[0-9a-f]{64}$")
_PERF_PROTOCOL = "perf_v2/1:ab-ba:process_time_ns:tracemalloc"
_PROTOCOL_SHA = sha256_text(_PERF_PROTOCOL)


class UpgradeV23Error(Exception):
    """Echec de la mise a niveau v2.3 (rien n'est publie)."""


def _log(message: str) -> None:
    print(f"[upgrade-v23 {time.strftime('%H:%M:%S')}] {message}", flush=True)


# --- Fonctions pures de mesure et de reconciliation ----------------------------


def choose_inner_k(
    single_call_ns: float,
    max_call_ns: float | None = None,
) -> int:
    """Choisit la boucle interne ``k`` pour dominer le bruit de mesure.

    Sous 50 us un appel est repete pour viser ``TARGET_INNER_NS`` ; la meme
    valeur ``k`` est utilisee pour A et B. Le cout total d'une mesure est borne
    par ``MAX_INNER_TOTAL_NS`` pour rester sous le timeout de 2 s.
    """
    single = float(single_call_ns)
    if single <= 0.0:
        return 1
    if single < MIN_INNER_NS or single < TARGET_INNER_NS:
        k = max(1, math.ceil(TARGET_INNER_NS / single))
    else:
        k = 1
    slowest = single if max_call_ns is None else float(max_call_ns)
    if slowest <= 0.0:
        slowest = single
    max_k = max(1, int(MAX_INNER_TOTAL_NS // max(1.0, slowest)))
    k = min(k, max_k, MAX_INNER_K)
    return max(1, int(k))


def bootstrap_median_lower(
    ratios: Sequence[float],
    *,
    seed: int = 0,
    replicates: int = BOOTSTRAP_REPLICATES,
    quantile: float = 0.05,
) -> float:
    """Borne basse conservative par bootstrap apparie de la mediane."""
    values = [float(value) for value in ratios]
    if not values:
        raise ValueError("ratios vides")
    if len(values) == 1:
        return values[0]
    rng = random.Random(int(seed))
    n = len(values)
    reps = max(1, int(replicates))
    medians: list[float] = [0.0] * reps
    for index in range(reps):
        sample = sorted(values[rng.randrange(n)] for _ in range(n))
        mid = n // 2
        medians[index] = (
            sample[mid] if n % 2 else 0.5 * (sample[mid - 1] + sample[mid])
        )
    medians.sort()
    position = int(math.floor(float(quantile) * (reps - 1)))
    position = max(0, min(reps - 1, position))
    return float(medians[position])


def _log_ratio_pairs(pairs: Sequence[Sequence[float]]) -> list[float]:
    ratios: list[float] = []
    for pair in pairs:
        base, alt = float(pair[0]), float(pair[1])
        ratios.append(math.log(max(1.0, base) / max(1.0, alt)))
    return ratios


def compute_cpu_gain(
    cpu_pairs: Sequence[Sequence[float]],
    *,
    seed: int = 0,
    bootstrap_replicates: int = BOOTSTRAP_REPLICATES,
) -> dict[str, Any]:
    if not cpu_pairs:
        raise ValueError("cpu_pairs vides")
    ratios = _log_ratio_pairs(cpu_pairs)
    median = float(statistics.median(ratios))
    lower = bootstrap_median_lower(
        ratios, seed=seed, replicates=bootstrap_replicates
    )
    return {
        "log_ratios": ratios,
        "g_cpu": median,
        "g_cpu_lo": float(min(median, lower)),
    }


def compute_ram_gain(
    ram_pairs: Sequence[Sequence[float]],
    *,
    paired_count: int = RAM_PAIRED_REPEATS,
) -> dict[str, Any]:
    if not ram_pairs:
        raise ValueError("ram_pairs vides")
    used = list(ram_pairs[: max(1, int(paired_count))])
    if not used:
        used = list(ram_pairs)
    ratios = _log_ratio_pairs(used)
    median = float(statistics.median(ratios))
    lower = float(min(ratios))
    return {
        "log_ratios": ratios,
        "g_ram": median,
        "g_ram_lo": float(min(median, lower)),
    }


def compute_paired_gains(
    cpu_pairs: Sequence[Sequence[float]],
    ram_pairs: Sequence[Sequence[float]],
    *,
    seed: int = 0,
    bootstrap_replicates: int = BOOTSTRAP_REPLICATES,
) -> dict[str, Any]:
    cpu = compute_cpu_gain(cpu_pairs, seed=seed, bootstrap_replicates=bootstrap_replicates)
    ram = compute_ram_gain(ram_pairs)
    return {
        "cpu_log_ratios": cpu["log_ratios"],
        "ram_log_ratios": ram["log_ratios"],
        "g_cpu": cpu["g_cpu"],
        "g_cpu_lo": cpu["g_cpu_lo"],
        "g_ram": ram["g_ram"],
        "g_ram_lo": ram["g_ram_lo"],
    }


def reconcile_pareto(
    *,
    eq: bool,
    g_cpu: float,
    g_cpu_lo: float,
    g_ram: float,
    g_ram_lo: float,
) -> dict[str, Any]:
    """Decision conservatrice : gain significatif et aucune regression."""
    threshold_ok = (
        float(g_cpu_lo) >= CPU_GAIN_THRESHOLD or float(g_ram_lo) >= RAM_GAIN_THRESHOLD
    )
    non_regression = min(float(g_cpu_lo), float(g_ram_lo)) >= 0.0
    actionable = bool(eq) and threshold_ok and non_regression
    if actionable:
        reason = "pareto_win"
    elif not eq:
        reason = "equivalence_failure"
    elif not non_regression:
        reason = "regression_other_axis"
    else:
        reason = "below_threshold"
    del g_cpu, g_ram
    return {
        "actionable": actionable,
        "optimal": False,
        "uncertain": False,
        "reason": reason,
    }


def perf_pattern_key(row: Mapping[str, Any]) -> str:
    repo = str(row.get("repo") or "")
    if repo.startswith("synthetic/seeds/"):
        parts = repo.split(":")
        if len(parts) > 2 and parts[2]:
            return parts[2]
    if repo.startswith("synthetic/v21/"):
        return "v21"
    if repo.startswith("synthetic/"):
        hotspots = row.get("hotspot_ids") or []
        if hotspots:
            return f"seeds_old:{str(hotspots[0]).split(':')[0]}"
        return "seeds_old"
    return "oss"


def select_paired_rows(
    perf_rows: Sequence[Mapping[str, Any]],
    *,
    available_sources: set[str] | None = None,
) -> tuple[list[Mapping[str, Any]], dict[str, int]]:
    """Selectionne toutes les lignes non opaques a alternative applicable."""
    selected: list[Mapping[str, Any]] = []
    skipped: Counter[str] = Counter()
    for row in perf_rows:
        if any(row.get("opaque") or []):
            skipped["opaque"] += 1
            continue
        category = perf_row_category(row)
        if row.get("optimal") is True and category == "oss":
            skipped["protected_optimal_oss"] += 1
            continue
        alternatives = row.get("alternatives") or []
        first = alternatives[0] if alternatives else None
        if not isinstance(first, Mapping) or first.get("applicable") is not True:
            skipped["no_applicable_alternative"] += 1
            continue
        source = first.get("source")
        if not isinstance(source, str) or not _SHA_RE.fullmatch(source):
            skipped["invalid_source_sha"] += 1
            continue
        row_blob = row.get("blob")
        if not isinstance(row_blob, str) or not _SHA_RE.fullmatch(row_blob):
            skipped["invalid_blob_sha"] += 1
            continue
        if available_sources is not None and (
            source not in available_sources or row_blob not in available_sources
        ):
            skipped["missing_blob"] += 1
            continue
        selected.append(row)
    return selected, dict(sorted(skipped.items()))


def build_paired_job(
    row: Mapping[str, Any],
    base_source: str,
    alt_source: str,
) -> dict[str, Any] | None:
    """Construit le job apparie deterministe depuis ``row['id']``."""
    base_job = build_perf_job(row, base_source)
    if base_job is None:
        return None
    candidates = base_job.get("candidates") or []
    if not candidates or not isinstance(candidates[0], Mapping):
        return None
    return {
        "id": str(row.get("id") or ""),
        "base_source": base_source,
        "alt_source": alt_source,
        "entry": str(base_job.get("entry") or ""),
        "n": base_job.get("n"),
        "category": base_job.get("category"),
        "timeout": float(PAIRED_TIMEOUT_S),
        "candidate": dict(candidates[0]),
    }


# --- Runner embarque dans le conteneur durci ------------------------------------


PAIRED_RUNNER_SOURCE = r'''
import contextlib
import copy
import gc
import inspect
import json
import math
import os
import subprocess
import sys
import time
import tracemalloc
from pathlib import Path

PAIRED_REPEATS = 7
RAM_PAIRED_REPEATS = 3
MIN_INNER_NS = 50_000
TARGET_INNER_NS = 1_000_000
MAX_INNER_TOTAL_NS = 8_000_000
MAX_INNER_K = 1_000


def _collect_codes(root):
    out = []
    seen = set()

    def rec(code):
        if id(code) in seen:
            return
        seen.add(id(code))
        out.append(code)
        for const in code.co_consts:
            if hasattr(const, "co_code"):
                rec(const)

    rec(root)
    return out


def _choose_inner_k(single_call_ns, max_call_ns=None):
    single = float(single_call_ns)
    if single <= 0.0:
        return 1
    if single < MIN_INNER_NS or single < TARGET_INNER_NS:
        k = max(1, math.ceil(TARGET_INNER_NS / single))
    else:
        k = 1
    slowest = single if max_call_ns is None else float(max_call_ns)
    if slowest <= 0.0:
        slowest = single
    max_k = max(1, int(MAX_INNER_TOTAL_NS // max(1.0, slowest)))
    return max(1, int(min(k, max_k, MAX_INNER_K)))


def _call_spec(candidate):
    kind = str(candidate.get("call") or "")
    if kind == "data":
        return kind, candidate.get("data")
    if kind == "args":
        return kind, (candidate.get("args") or [], candidate.get("kwargs") or {})
    raise ValueError("unsupported_call:" + kind)


def _copy_arg(kind, raw):
    if kind == "data":
        return copy.deepcopy(raw)
    return (copy.deepcopy(raw[0]), copy.deepcopy(raw[1]))


def _invoke(fn, kind, arg):
    if kind == "data":
        return fn(arg)
    return fn(*arg[0], **arg[1])


def _count_ops_pair(fn_b, codes_b, fn_a, codes_a, kind, raw):
    mon = sys.monitoring
    tool_id = None
    for candidate_id in range(6):
        if mon.get_tool(candidate_id) is None:
            tool_id = candidate_id
            break
    if tool_id is None:
        raise RuntimeError("no_monitoring_tool")
    mon.use_tool_id(tool_id, "sci-ops-v23")
    count = [0]

    def callback(code, offset):
        count[0] += 1

    mon.register_callback(tool_id, mon.events.INSTRUCTION, callback)
    try:
        results = []
        for fn, codes in ((fn_b, codes_b), (fn_a, codes_a)):
            for code in codes:
                mon.set_local_events(tool_id, code, mon.events.INSTRUCTION)
            count[0] = 0
            try:
                arg = _copy_arg(kind, raw)
                _invoke(fn, kind, arg)
            finally:
                for code in codes:
                    mon.set_local_events(tool_id, code, mon.events.NO_EVENTS)
            results.append(int(count[0]))
        return results[0], results[1]
    finally:
        with contextlib.suppress(Exception):
            mon.register_callback(tool_id, mon.events.INSTRUCTION, None)
        with contextlib.suppress(Exception):
            mon.free_tool_id(tool_id)


def _measure_one(job):
    base_result = {
        "id": job.get("id"),
        "n": job.get("n"),
        "category": job.get("category"),
    }
    try:
        source_b = "from __future__ import annotations\n" + str(job.get("base_source") or "")
        source_a = "from __future__ import annotations\n" + str(job.get("alt_source") or "")
        try:
            compiled_b = compile(source_b, "<perf_base>", "exec")
        except BaseException as exc:
            return {
                **base_result,
                "status": "compile_error",
                "error": "base:" + type(exc).__name__ + ":" + str(exc)[:140],
            }
        try:
            compiled_a = compile(source_a, "<perf_alt>", "exec")
        except BaseException as exc:
            return {
                **base_result,
                "status": "compile_error",
                "error": "alt:" + type(exc).__name__ + ":" + str(exc)[:140],
            }
        ns_b = {"__name__": "perf_base", "__package__": None}
        ns_a = {"__name__": "perf_alt", "__package__": None}
        try:
            exec(compiled_b, ns_b)
        except BaseException as exc:
            return {
                **base_result,
                "status": "exec_error",
                "error": "base:" + type(exc).__name__ + ":" + str(exc)[:140],
            }
        try:
            exec(compiled_a, ns_a)
        except BaseException as exc:
            return {
                **base_result,
                "status": "exec_error",
                "error": "alt:" + type(exc).__name__ + ":" + str(exc)[:140],
            }
        entry = str(job.get("entry") or "")
        fn_b = ns_b.get(entry)
        fn_a = ns_a.get(entry)
        if not callable(fn_b) or not callable(fn_a):
            return {**base_result, "status": "missing_entry", "error": "entry:" + entry}
        if inspect.iscoroutinefunction(fn_b) or inspect.iscoroutinefunction(fn_a):
            return {**base_result, "status": "async_unsupported"}
        candidates = job.get("candidates") or []
        if not candidates and isinstance(job.get("candidate"), dict):
            candidates = [job["candidate"]]
        if not candidates:
            return {**base_result, "status": "no_candidate"}
        candidate = candidates[0]
        kind, raw = _call_spec(candidate)
        codes_b = _collect_codes(compiled_b)
        codes_a = _collect_codes(compiled_a)
        # 1) Echauffement + equivalence exacte sur copies identiques.
        try:
            res_b = _invoke(fn_b, kind, _copy_arg(kind, raw))
        except BaseException as exc:
            return {
                **base_result,
                "status": "function_error",
                "error": "base:" + type(exc).__name__ + ":" + str(exc)[:140],
            }
        try:
            res_a = _invoke(fn_a, kind, _copy_arg(kind, raw))
        except BaseException as exc:
            return {
                **base_result,
                "status": "function_error",
                "error": "alt:" + type(exc).__name__ + ":" + str(exc)[:140],
            }
        if not bool(res_b == res_a):
            return {
                **base_result,
                "status": "equivalence_mismatch",
                "error": "res_base != res_alt",
            }
        # 2) Comptage des instructions bytecode de chaque cote.
        try:
            ops_b, ops_a = _count_ops_pair(fn_b, codes_b, fn_a, codes_a, kind, raw)
        except BaseException as exc:
            return {
                **base_result,
                "status": "function_error",
                "error": "ops:" + type(exc).__name__ + ":" + str(exc)[:140],
            }
        if ops_b <= 0 or ops_a <= 0:
            return {**base_result, "status": "function_error", "error": "ops_zero"}
        # 3) Calibration d'un appel propre (copie hors minuterie) pour k.
        try:
            arg = _copy_arg(kind, raw)
            t0 = time.process_time_ns()
            _invoke(fn_b, kind, arg)
            tb = time.process_time_ns() - t0
            arg = _copy_arg(kind, raw)
            t0 = time.process_time_ns()
            _invoke(fn_a, kind, arg)
            ta = time.process_time_ns() - t0
        except BaseException as exc:
            return {
                **base_result,
                "status": "function_error",
                "error": "calib:" + type(exc).__name__ + ":" + str(exc)[:140],
            }
        k = _choose_inner_k(min(max(1, tb), max(1, ta)), max(max(1, tb), max(1, ta)))
        # 4) 7 paires AB/BA alternees CPU + mural.
        cpu_pairs = []
        wall_pairs = []
        gc.collect()
        gc.disable()
        try:
            for index in range(PAIRED_REPEATS):
                base_args = [_copy_arg(kind, raw) for _ in range(k)]
                alt_args = [_copy_arg(kind, raw) for _ in range(k)]

                def _run(fn, args):
                    w0 = time.perf_counter_ns()
                    c0 = time.process_time_ns()
                    for arg_item in args:
                        _invoke(fn, kind, arg_item)
                    c1 = time.process_time_ns()
                    w1 = time.perf_counter_ns()
                    return int(c1 - c0), int(w1 - w0)

                if index % 2 == 0:
                    cb, wb = _run(fn_b, base_args)
                    ca, wa = _run(fn_a, alt_args)
                else:
                    ca, wa = _run(fn_a, alt_args)
                    cb, wb = _run(fn_b, base_args)
                cpu_pairs.append([max(0, cb), max(0, ca)])
                wall_pairs.append([max(0, wb), max(0, wa)])
        finally:
            gc.enable()
        # 5) Pic memoire et allocations nettes par paires (copies fraiches).
        peak_pairs = []
        alloc_pairs = []

        def _measure_peak(fn):
            arg = _copy_arg(kind, raw)
            gc.collect()
            tracemalloc.start()
            try:
                base_mem = int(tracemalloc.get_traced_memory()[0])
                tracemalloc.reset_peak()
                _invoke(fn, kind, arg)
                current, peak_abs = tracemalloc.get_traced_memory()
            finally:
                tracemalloc.stop()
            peak = max(0, int(peak_abs) - base_mem)
            alloc = max(0, int(current) - base_mem)
            return peak, alloc

        for index in range(RAM_PAIRED_REPEATS):
            if index % 2 == 0:
                pb, ab = _measure_peak(fn_b)
                pa, aa = _measure_peak(fn_a)
            else:
                pa, aa = _measure_peak(fn_a)
                pb, ab = _measure_peak(fn_b)
            peak_pairs.append([int(pb), int(pa)])
            alloc_pairs.append([int(ab), int(aa)])
        return {
            **base_result,
            "status": "ok",
            "k": int(k),
            "ops_base": int(ops_b),
            "ops_alt": int(ops_a),
            "cpu_pairs": cpu_pairs,
            "wall_pairs": wall_pairs,
            "peak_pairs": peak_pairs,
            "alloc_pairs": alloc_pairs,
        }
    except BaseException as exc:
        return {
            **base_result,
            "status": "function_error",
            "error": type(exc).__name__ + ":" + str(exc)[:160],
        }


def _run_one(job, result_path):
    result = _measure_one(job)
    Path(result_path).write_text(json.dumps(result, sort_keys=True), encoding="utf-8")


def _run_batch(jobs_path):
    import multiprocessing

    raw = json.loads(Path(jobs_path).read_text(encoding="utf-8"))
    jobs = raw.get("jobs") if isinstance(raw, dict) else raw
    ctx = multiprocessing.get_context("fork")
    for index, job in enumerate(jobs):
        result_path = f"/tmp/sci_v23_result_{index}.json"
        timeout = min(2.0, float(job.get("timeout", 2.0)))
        result = None
        try:
            with contextlib.suppress(OSError):
                os.unlink(result_path)
            proc = ctx.Process(target=_run_one, args=(job, result_path))
            proc.start()
            proc.join(timeout)
            if proc.is_alive():
                proc.kill()
                proc.join(1.0)
                result = {
                    "id": job.get("id"),
                    "status": "timeout",
                    "n": job.get("n"),
                    "category": job.get("category"),
                }
            elif Path(result_path).is_file():
                with contextlib.suppress(Exception):
                    result = json.loads(Path(result_path).read_text(encoding="utf-8"))
            if result is None:
                result = {
                    "id": job.get("id"),
                    "status": "error",
                    "error": "missing_child_result",
                    "n": job.get("n"),
                    "category": job.get("category"),
                }
        finally:
            with contextlib.suppress(OSError):
                os.unlink(result_path)
        print(json.dumps(result, sort_keys=True), flush=True)


if __name__ == "__main__":
    if len(sys.argv) >= 2 and sys.argv[1] == "--one":
        job = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))
        _run_one(job, sys.argv[3])
    elif len(sys.argv) >= 2 and sys.argv[1] == "--batch":
        _run_batch(sys.argv[2])
    else:
        raise SystemExit("usage: runner.py --one job.json result.json | --batch jobs.json")
'''


def _container_command(work: Path, container_name: str, image: str) -> list[str]:
    return [
        "docker",
        "run",
        "--rm",
        "--name",
        container_name,
        "--network",
        "none",
        "--read-only",
        "--tmpfs",
        "/tmp:size=256m",
        "--memory",
        "1g",
        "--cpus",
        "2",
        "--pids-limit",
        "128",
        "--cap-drop",
        "ALL",
        "--security-opt",
        "no-new-privileges",
        "--user",
        "65534:65534",
        "-e",
        "PYTHONDONTWRITEBYTECODE=1",
        "-v",
        f"{work}:/job:ro",
        image,
        "python",
        "-I",
        "/job/runner.py",
        "--batch",
        "/job/jobs.json",
    ]


def run_paired_docker_batch(
    jobs: Sequence[Mapping[str, Any]],
    *,
    tmp_root: str | Path | None = None,
    image: str = DOCKER_IMAGE,
    docker_bin: str = "docker",
) -> dict[str, dict[str, Any]]:
    """Execute un lot de paires dans un conteneur Docker durci."""
    if not jobs:
        return {}
    tmp_base = None if tmp_root is None else str(tmp_root)
    if tmp_base is not None:
        Path(tmp_base).mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="sci-v23-", dir=tmp_base))
    payload = {"jobs": [dict(job) for job in jobs]}
    container_name = "sci-v23-" + sha256_text(
        "|".join(str(job.get("id")) for job in jobs)
    )[:12]
    try:
        (work / "runner.py").write_text(PAIRED_RUNNER_SOURCE, encoding="utf-8")
        (work / "jobs.json").write_text(json.dumps(payload), encoding="utf-8")
        os.chmod(work, 0o755)
        for name in ("runner.py", "jobs.json"):
            os.chmod(work / name, 0o644)
        budget = sum(float(job.get("timeout", PAIRED_TIMEOUT_S)) for job in jobs) + 120.0
        cmd = _container_command(work, container_name, image)
        if docker_bin != "docker":
            cmd[0] = docker_bin
        try:
            proc = subprocess.run(cmd, capture_output=True, text=True, timeout=budget, check=False)
        except subprocess.TimeoutExpired as exc:
            subprocess.run(
                [docker_bin, "rm", "-f", container_name],
                capture_output=True,
                timeout=30,
                check=False,
            )
            raise UpgradeV23Error(f"timeout conteneur lot ({len(jobs)} paires)") from exc
        if proc.returncode != 0:
            raise UpgradeV23Error(
                f"docker rc={proc.returncode}: {proc.stderr.strip()[-600:]}"
            )
        results: dict[str, dict[str, Any]] = {}
        for line in proc.stdout.splitlines():
            try:
                item = json.loads(line)
            except ValueError:
                continue
            if isinstance(item, dict) and item.get("id"):
                results[str(item["id"])] = item
        for job in jobs:
            job_id = str(job.get("id"))
            if job_id not in results:
                results[job_id] = {
                    "id": job_id,
                    "status": "error",
                    "error": "missing_container_result",
                    "n": job.get("n"),
                    "category": job.get("category"),
                }
            results[job_id].setdefault("n", job.get("n"))
            results[job_id].setdefault("category", job.get("category"))
        return results
    finally:
        shutil.rmtree(work, ignore_errors=True)


def run_paired_runner_local(
    jobs: Sequence[Mapping[str, Any]],
    *,
    tmp_root: str | Path | None = None,
) -> dict[str, dict[str, Any]]:
    """Execute le meme runner sur l'hote (tests unitaires, sans Docker)."""
    if not jobs:
        return {}
    tmp_base = None if tmp_root is None else str(tmp_root)
    if tmp_base is not None:
        Path(tmp_base).mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="sci-v23-local-", dir=tmp_base))
    try:
        (work / "runner.py").write_text(PAIRED_RUNNER_SOURCE, encoding="utf-8")
        (work / "jobs.json").write_text(json.dumps({"jobs": list(jobs)}), encoding="utf-8")
        proc = subprocess.run(
            [str(sys.executable), str(work / "runner.py"), "--batch", str(work / "jobs.json")],
            capture_output=True,
            text=True,
            timeout=sum(float(job.get("timeout", PAIRED_TIMEOUT_S)) for job in jobs) + 60,
            check=False,
        )
        if proc.returncode != 0:
            raise UpgradeV23Error(f"runner local rc={proc.returncode}: {proc.stderr[-600:]}")
        results: dict[str, dict[str, Any]] = {}
        for line in proc.stdout.splitlines():
            try:
                item = json.loads(line)
            except ValueError:
                continue
            if isinstance(item, dict) and item.get("id"):
                results[str(item["id"])] = item
        return results
    finally:
        shutil.rmtree(work, ignore_errors=True)


def _init_cache(cache_dir: Path) -> sqlite3.Connection:
    cache_dir.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(cache_dir / "paired_results.sqlite", timeout=120)
    conn.execute(
        "CREATE TABLE IF NOT EXISTS results (id TEXT PRIMARY KEY, payload TEXT NOT NULL)"
    )
    conn.commit()
    return conn


def measure_paired_rows(
    jobs: Sequence[Mapping[str, Any]],
    *,
    cache_dir: str | Path = DEFAULT_CACHE_DIR,
    parallel: int = MAX_CONTAINER_WORKERS,
    batch_size: int = DEFAULT_BATCH_SIZE,
    tmp_root: str | Path | None = None,
    runner: Any | None = None,
    progress_every: int = 10,
) -> dict[str, dict[str, Any]]:
    """Execute les jobs apparies par lots Docker, cache SQLite repris."""
    parallel = max(1, min(MAX_CONTAINER_WORKERS, int(parallel)))
    batch_size = max(1, int(batch_size))
    cache_dir_path = Path(cache_dir)
    cache_conn = _init_cache(cache_dir_path)
    cached: dict[str, dict[str, Any]] = {}
    try:
        job_ids = [str(job["id"]) for job in jobs]
        for start in range(0, len(job_ids), 500):
            chunk = job_ids[start : start + 500]
            marks = ",".join("?" * len(chunk))
            for row_id, payload in cache_conn.execute(
                f"SELECT id, payload FROM results WHERE id IN ({marks})", chunk
            ):
                with contextlib.suppress(ValueError):
                    item = json.loads(payload)
                    if isinstance(item, dict):
                        cached[str(row_id)] = item
        pending = [job for job in jobs if str(job["id"]) not in cached]
        chunks = [pending[i : i + batch_size] for i in range(0, len(pending), batch_size)]
        started = time.time()
        _log(
            f"mesures appariees: {len(jobs)} paires, cache={len(cached)}, "
            f"a_mesurer={len(pending)}, lots={len(chunks)}, parallel={parallel}"
        )

        def process_chunk(chunk: Sequence[Mapping[str, Any]]) -> dict[str, dict[str, Any]]:
            if runner is not None:
                return runner(chunk, tmp_root=tmp_root)
            return run_paired_docker_batch(chunk, tmp_root=tmp_root)

        completed = 0
        with ThreadPoolExecutor(max_workers=parallel) as pool:
            for chunk_result in pool.map(process_chunk, chunks):
                if isinstance(chunk_result, dict):
                    for row_id, item in chunk_result.items():
                        if not isinstance(item, dict):
                            continue
                        cached[str(row_id)] = item
                    cache_conn.executemany(
                        "INSERT OR REPLACE INTO results(id, payload) VALUES (?, ?)",
                        [
                            (str(row_id), json.dumps(item, sort_keys=True))
                            for row_id, item in chunk_result.items()
                            if isinstance(item, dict)
                        ],
                    )
                    cache_conn.commit()
                completed += 1
                if progress_every and completed % progress_every == 0:
                    _log(
                        f"lots {completed}/{len(chunks)} mesures={len(cached)} "
                        f"ecoule={time.time() - started:.0f}s"
                    )
        results: dict[str, dict[str, Any]] = {}
        for job in jobs:
            job_id = str(job["id"])
            item = cached.get(job_id)
            if item is None:
                item = {
                    "id": job_id,
                    "status": "error",
                    "error": "missing_result",
                    "n": job.get("n"),
                    "category": job.get("category"),
                }
            results[job_id] = item
        return results
    finally:
        cache_conn.close()


# --- Application des mesures et reconciliation ----------------------------------


def _valid_pairs(raw: Any) -> list[tuple[float, float]] | None:
    if not isinstance(raw, (list, tuple)) or not raw:
        return None
    out: list[tuple[float, float]] = []
    for item in raw:
        if not isinstance(item, (list, tuple)) or len(item) != 2:
            return None
        left, right = item
        for value in (left, right):
            if (
                isinstance(value, bool)
                or not isinstance(value, (int, float))
                or not math.isfinite(float(value))
                or float(value) < 0.0
            ):
                return None
        out.append((float(left), float(right)))
    return out


def _fit_sequence(values: Sequence[int], length: int) -> list[int]:
    values_list = [int(value) for value in values]
    if not values_list:
        return [0] * length
    if len(values_list) == length:
        return values_list
    if len(values_list) > length:
        return values_list[:length]
    return [values_list[index % len(values_list)] for index in range(length)]


def _update_measure(
    measure: Mapping[str, Any] | None,
    *,
    cpu_ns: Sequence[int],
    wall_ns: Sequence[int],
    peaks: Sequence[int],
    allocs: Sequence[int],
    ops: int,
    protocol: str,
) -> dict[str, Any]:
    out = dict(measure) if isinstance(measure, Mapping) else {}
    out["cpu_ns"] = [int(max(0, value)) for value in cpu_ns]
    out["wall_ns"] = [int(max(0, value)) for value in wall_ns]
    out["peak_extra_bytes"] = [int(max(0, value)) for value in peaks]
    out["allocated_bytes"] = [int(max(0, value)) for value in allocs]
    out["ops"] = int(max(0, ops))
    out["censored"] = False
    out["protocol"] = (
        protocol
        if isinstance(protocol, str) and _SHA_RE.fullmatch(protocol)
        else _PROTOCOL_SHA
    )
    return out


def apply_v23_measurements(
    perf_rows: Sequence[dict[str, Any]],
    results: Mapping[str, Mapping[str, Any]],
    *,
    bootstrap_replicates: int = BOOTSTRAP_REPLICATES,
) -> dict[str, Any]:
    """Met a jour les lignes mesurees et reconcilie les labels Pareto."""
    stats: Counter[str] = Counter()
    failures: list[dict[str, Any]] = []
    by_split = {
        split: Counter()
        for split in SPLITS
    }
    pattern_gains: dict[str, list[tuple[float, float]]] = defaultdict(list)
    for row in perf_rows:
        row_id = str(row.get("id"))
        split = str(row.get("split"))
        category = perf_row_category(row)
        if category == "opaque":
            stats["opaque_kept"] += 1
            continue
        if row.get("optimal") is True and category == "oss":
            stats["protected_optimal_oss"] += 1
            continue
        alternatives = row.get("alternatives") or []
        first_alt = alternatives[0] if alternatives else None
        if not isinstance(first_alt, Mapping) or first_alt.get("applicable") is not True:
            stats["non_applicable_kept"] += 1
            continue
        source = first_alt.get("source")
        if not isinstance(source, str) or not _SHA_RE.fullmatch(source):
            stats["invalid_source_sha"] += 1
            continue
        item = results.get(row_id)
        targets = row.get("targets")
        if not isinstance(targets, list):
            targets = [None] * 5
        targets = list(targets)
        while len(targets) < 5:
            targets.append(None)
        status = str(item.get("status")) if isinstance(item, Mapping) else "missing"
        ok_cpu = _valid_pairs(item.get("cpu_pairs")) if isinstance(item, Mapping) else None
        ok_wall = _valid_pairs(item.get("wall_pairs")) if isinstance(item, Mapping) else None
        ok_peak = _valid_pairs(item.get("peak_pairs")) if isinstance(item, Mapping) else None
        ok_alloc = _valid_pairs(item.get("alloc_pairs")) if isinstance(item, Mapping) else None
        ops_b = item.get("ops_base") if isinstance(item, Mapping) else None
        ops_a = item.get("ops_alt") if isinstance(item, Mapping) else None
        n_ok = isinstance(item, Mapping) and isinstance(item.get("n"), int)
        valid = bool(
            status == "ok"
            and ok_cpu is not None
            and ok_wall is not None
            and ok_peak is not None
            and ok_alloc is not None
            and len(ok_cpu) == len(ok_wall)
            and isinstance(ops_b, int)
            and not isinstance(ops_b, bool)
            and isinstance(ops_a, int)
            and not isinstance(ops_a, bool)
            and ops_b > 0
            and ops_a > 0
        )
        if not valid:
            failure_status = status if not valid and status != "ok" else "invalid_result"
            if status == "ok" and not valid:
                failure_status = "invalid_result"
            reason = item.get("error") if isinstance(item, Mapping) else None
            if reason is None and status == "ok":
                reason = "invalid_result_payload"
            targets[3] = None
            targets[4] = None
            row["targets"] = targets
            stats["failed"] += 1
            stats[f"failed:{failure_status}"] += 1
            by_split[split]["failed"] += 1
            if failure_status == "equivalence_mismatch":
                stats["equivalence_failure"] += 1
            failures.append(
                {
                    "id": row_id,
                    "split": split,
                    "pattern": perf_pattern_key(row),
                    "status": failure_status,
                    "reason": None if reason is None else str(reason)[:200],
                }
            )
            continue
        assert ok_cpu is not None and ok_wall is not None and ok_peak is not None
        assert ok_alloc is not None and isinstance(ops_b, int) and isinstance(ops_a, int)
        seed = int(hashlib.sha256(row_id.encode("ascii", "ignore")).hexdigest()[:8], 16)
        gains = compute_paired_gains(
            ok_cpu,
            ok_peak,
            seed=seed,
            bootstrap_replicates=bootstrap_replicates,
        )
        decision = reconcile_pareto(
            eq=True,
            g_cpu=gains["g_cpu"],
            g_cpu_lo=gains["g_cpu_lo"],
            g_ram=gains["g_ram"],
            g_ram_lo=gains["g_ram_lo"],
        )
        base_peaks = [max(0, int(round(pair[0]))) for pair in ok_peak]
        alt_peaks = [max(0, int(round(pair[1]))) for pair in ok_peak]
        base_allocs = [max(0, int(round(pair[0]))) for pair in ok_alloc]
        alt_allocs = [max(0, int(round(pair[1]))) for pair in ok_alloc]
        peak_base = float(statistics.median(base_peaks))
        alloc_base = float(statistics.median(base_allocs))
        targets[0] = float(math.log1p(float(ops_b)))
        targets[1] = float(math.log1p(max(0.0, peak_base)))
        targets[2] = float(math.log1p(max(0.0, alloc_base)))
        targets[3] = float(gains["g_cpu"])
        targets[4] = float(gains["g_ram"])
        row["targets"] = targets
        if n_ok and isinstance(item.get("n"), int):
            row["n"] = int(item["n"])
        k_value = item.get("k") if isinstance(item, Mapping) else None
        k_int = (
            int(k_value)
            if isinstance(k_value, int) and not isinstance(k_value, bool) and k_value > 0
            else 1
        )
        base_cpu_scaled = [int(round(pair[0] / k_int)) for pair in ok_cpu]
        alt_cpu_scaled = [int(round(pair[1] / k_int)) for pair in ok_cpu]
        base_wall_scaled = [int(round(pair[0] / k_int)) for pair in ok_wall]
        alt_wall_scaled = [int(round(pair[1] / k_int)) for pair in ok_wall]
        length = len(ok_cpu)
        protocol = str(
            (row.get("baseline") or {}).get("protocol")
            if isinstance(row.get("baseline"), Mapping)
            else ""
        )
        row["baseline"] = _update_measure(
            row.get("baseline") if isinstance(row.get("baseline"), Mapping) else None,
            cpu_ns=base_cpu_scaled,
            wall_ns=base_wall_scaled,
            peaks=_fit_sequence(base_peaks, length),
            allocs=_fit_sequence(base_allocs, length),
            ops=int(ops_b),
            protocol=protocol,
        )
        alt_measure = first_alt.get("measure")
        first_alt["measure"] = _update_measure(
            alt_measure if isinstance(alt_measure, Mapping) else None,
            cpu_ns=alt_cpu_scaled,
            wall_ns=alt_wall_scaled,
            peaks=_fit_sequence(alt_peaks, length),
            allocs=_fit_sequence(alt_allocs, length),
            ops=int(ops_a),
            protocol=protocol,
        )
        row["actionable"] = bool(decision["actionable"])
        row["optimal"] = False
        row["uncertain"] = False
        stats["measured"] += 1
        stats["actionable_true" if row["actionable"] else "actionable_false"] += 1
        if row["actionable"]:
            by_split[split]["actionable"] += 1
        else:
            by_split[split]["tradeoff"] += 1
            if gains["g_ram"] < 0.0 or gains["g_ram_lo"] < 0.0:
                stats["tradeoff_ram_negative"] += 1
                by_split[split]["ram_regressing_tradeoff"] += 1
            else:
                stats["below_threshold"] += 1
        pattern_gains[perf_pattern_key(row)].append(
            (float(gains["g_cpu"]), float(gains["g_ram"]))
        )
    pattern_summary: dict[str, dict[str, Any]] = {}
    for pattern, gains_list in sorted(pattern_gains.items()):
        g_cpus = [item[0] for item in gains_list]
        g_rams = [item[1] for item in gains_list]
        pattern_summary[pattern] = {
            "rows": len(gains_list),
            "median_g_cpu": float(statistics.median(g_cpus)),
            "median_g_ram": float(statistics.median(g_rams)),
        }
    return {
        "stats": dict(sorted(stats.items())),
        "failures": failures,
        "pattern_summary": pattern_summary,
        "by_split": {
            split: dict(sorted(counter.items())) for split, counter in by_split.items()
        },
    }


def summarize_v23_dataset(
    perf_rows: Sequence[Mapping[str, Any]],
    *,
    apply_report: Mapping[str, Any],
    selected_count: int,
    skipped: Mapping[str, int],
    duration_s: float,
    disk_bytes: int,
    cache_dir: str | Path,
) -> dict[str, Any]:
    """Construit la matrice par split, les motifs et le bilan des echecs."""
    matrix: dict[str, dict[str, Any]] = {}
    for split in SPLITS:
        split_rows = [row for row in perf_rows if row.get("split") == split]
        actionable_rows = [row for row in split_rows if row.get("actionable") is True]
        measured_actionable = 0
        for row in actionable_rows:
            targets = row.get("targets")
            if isinstance(targets, list) and len(targets) >= 5:
                t3, t4 = targets[3], targets[4]
                if (
                    isinstance(t3, (int, float))
                    and not isinstance(t3, bool)
                    and math.isfinite(float(t3))
                    and isinstance(t4, (int, float))
                    and not isinstance(t4, bool)
                    and math.isfinite(float(t4))
                ):
                    measured_actionable += 1
        measured_rows = 0
        tradeoff_rows = 0
        ram_tradeoff_rows = 0
        for row in split_rows:
            targets = row.get("targets")
            if not (isinstance(targets, list) and len(targets) >= 5):
                continue
            t3, t4 = targets[3], targets[4]
            finite = (
                isinstance(t3, (int, float))
                and not isinstance(t3, bool)
                and math.isfinite(float(t3))
                and isinstance(t4, (int, float))
                and not isinstance(t4, bool)
                and math.isfinite(float(t4))
            )
            if not finite:
                continue
            measured_rows += 1
            if row.get("actionable") is not True and not any(row.get("opaque") or []):
                tradeoff_rows += 1
                if float(t4) < 0.0:
                    ram_tradeoff_rows += 1
        coverage = (measured_actionable / len(actionable_rows)) if actionable_rows else 0.0
        matrix[split] = {
            "rows": len(split_rows),
            "actionable": len(actionable_rows),
            "tradeoff": tradeoff_rows,
            "ram_regressing_tradeoff": ram_tradeoff_rows,
            "optimal": sum(1 for row in split_rows if row.get("optimal") is True),
            "opaque": sum(1 for row in split_rows if any(row.get("opaque") or [])),
            "measured_applicable": measured_rows,
            "targets35_actionable_measured": measured_actionable,
            "targets35_actionable_coverage": round(coverage, 6),
        }
    failures = list(apply_report.get("failures") or [])
    failure_statuses = Counter(str(item.get("status")) for item in failures)
    return {
        "data_version": DATA_VERSION,
        "seed": V23_SEED,
        "protocol": _PERF_PROTOCOL,
        "protocol_sha256": _PROTOCOL_SHA,
        "selected_pairs": int(selected_count),
        "measured_pairs": int(apply_report["stats"].get("measured", 0)),
        "actionable_total": sum(entry["actionable"] for entry in matrix.values()),
        "matrix": matrix,
        "patterns": apply_report.get("pattern_summary") or {},
        "apply_stats": apply_report.get("stats") or {},
        "by_split_apply": apply_report.get("by_split") or {},
        "skipped": dict(sorted(skipped.items())),
        "failures": failures,
        "failure_count": len(failures),
        "failure_statuses": dict(sorted(failure_statuses.items())),
        "duration_s": round(float(duration_s), 1),
        "disk_bytes": int(disk_bytes),
        "cache_dir": str(cache_dir),
    }


def validate_v23_rows(perf_rows: Sequence[Mapping[str, Any]]) -> dict[str, Any]:
    """Verifie avant publication les seuils v2.3 sur les lignes en memoire."""
    from .strata import (
        V23_ACTIONABLE_MIN,
        V23_CPU_GAIN_THRESHOLD,
        V23_RAM_GAIN_THRESHOLD,
        V23_TARGET35_COVERAGE_MIN,
    )

    failures: list[str] = []
    by_split: dict[str, dict[str, Any]] = {}
    violation_examples: list[str] = []
    for split in SPLITS:
        split_rows = [row for row in perf_rows if row.get("split") == split]
        actionable_rows = [row for row in split_rows if row.get("actionable") is True]
        measured = 0
        violations = 0
        for row in actionable_rows:
            targets = row.get("targets")
            t3 = targets[3] if isinstance(targets, list) and len(targets) >= 5 else None
            t4 = targets[4] if isinstance(targets, list) and len(targets) >= 5 else None
            finite = (
                isinstance(t3, (int, float))
                and not isinstance(t3, bool)
                and math.isfinite(float(t3))
                and isinstance(t4, (int, float))
                and not isinstance(t4, bool)
                and math.isfinite(float(t4))
            )
            if not finite:
                continue
            measured += 1
            g_cpu = float(t3)
            g_ram = float(t4)
            if not (
                (g_cpu >= V23_CPU_GAIN_THRESHOLD or g_ram >= V23_RAM_GAIN_THRESHOLD)
                and min(g_cpu, g_ram) >= 0.0
            ):
                violations += 1
                violation_examples.append(
                    f"{row.get('id')}: g_cpu={g_cpu:.6f} g_ram={g_ram:.6f}"
                )
        total = len(actionable_rows)
        coverage = (measured / total) if total else 0.0
        by_split[split] = {
            "actionable": total,
            "measured": measured,
            "coverage": round(coverage, 6),
            "violations": violations,
        }
        if total <= 0 or coverage < float(V23_TARGET35_COVERAGE_MIN):
            failures.append(
                f"perf_v2/{split}: targets[3:5] coverage {measured}/{total}={coverage:.4f} "
                f"< {V23_TARGET35_COVERAGE_MIN}"
            )
        if violations:
            failures.append(f"perf_v2/{split}: {violations} violations Pareto")
    for split, minimum in sorted(V23_ACTIONABLE_MIN.items()):
        value = int(by_split[split]["actionable"])
        if value < int(minimum):
            failures.append(f"perf_v2/{split}: actionable={value} < {int(minimum)}")
    return {
        "ok": not failures,
        "failures": failures,
        "by_split": by_split,
        "violation_examples": violation_examples[:20],
    }


# --- Manifestes et publication transactionnelle ---------------------------------


def _dataset_manifest_v23(
    conn: sqlite3.Connection,
    dataset: str,
    rows: Sequence[Mapping[str, Any]],
    shards: list[dict[str, Any]],
    by_split: Counter[str],
    by_label: Counter[str],
    previous: Mapping[str, Any],
    extra: Mapping[str, Any],
) -> dict[str, Any]:
    logical, blob_count = conn.execute(
        "SELECT COALESCE(SUM(b.logical_bytes), 0), COUNT(*) FROM dataset_blobs d "
        "JOIN blobs b ON b.sha = d.sha WHERE d.dataset = ?",
        (dataset,),
    ).fetchone()
    digest = hashlib.sha256()
    first = True
    for (sha,) in conn.execute(
        "SELECT sha FROM dataset_blobs WHERE dataset=? ORDER BY sha", (dataset,)
    ):
        digest.update((sha if first else "\n" + sha).encode("ascii"))
        first = False
    unique_functions = conn.execute(
        "SELECT COUNT(*) FROM functions WHERE dataset=?", (dataset,)
    ).fetchone()[0]
    total_raw = sum(int(shard["raw_bytes"]) for shard in shards)
    total_disk = sum(int(shard["disk_bytes"]) for shard in shards)
    manifest = {key: value for key, value in previous.items() if key != "manifest_sha256"}
    counts = dict(manifest.get("counts") or {})
    counts.update(
        {
            "by_split": {split: int(by_split.get(split, 0)) for split in SPLITS},
            "by_label": dict(sorted(by_label.items())),
            "unique_functions": int(unique_functions),
        }
    )
    if "distinct_repos" in counts:
        counts["distinct_repos"] = len({_row_repo(row, dataset) for row in rows})
    manifest.update(
        {
            "data_version": DATA_VERSION,
            "max_shard_raw_bytes": max(int(shard["raw_bytes"]) for shard in shards),
            "max_shard_disk_bytes": max(int(shard["disk_bytes"]) for shard in shards),
            "total_examples": len(rows),
            "logical_dedup_bytes": int(logical),
            "total_raw_bytes": total_raw,
            "total_shard_disk_bytes": total_disk,
            "total_disk_bytes": total_disk,
            "shards": shards,
            "blob_count": int(blob_count),
            "logical_blobs_digest": digest.hexdigest(),
            "counts": counts,
            "dedup": {
                "kept_examples": len(rows),
                "dropped_duplicate_id": 0,
                "dropped_duplicate_content": 0,
                "input_examples": len(rows),
            },
            "leakage": {"ok": True, "quarantined": 0, "shared_component_registry": True},
            "v23_upgrade": dict(extra),
            "created_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        }
    )
    manifest["manifest_sha256"] = _manifest_digest(manifest)
    return manifest


def _disk_bytes(root: Path) -> int:
    excluded = {root / name for name in DISK_EXCLUDED_ROOT_FILES}
    total = 0
    for dirpath, dirs, files in os.walk(root):
        if Path(dirpath) == root:
            dirs[:] = [
                name
                for name in dirs
                if name not in {".v23_backup", ".v23_staging", ".v22_backup", ".v22_staging"}
            ]
        for name in files:
            path = Path(dirpath) / name
            if path in excluded or path.is_symlink():
                continue
            with contextlib.suppress(OSError):
                total += path.stat().st_size
    return total


def _leakage_precheck(
    dup_rows: Sequence[Mapping[str, Any]], perf_rows: Sequence[Mapping[str, Any]]
) -> list[str]:
    token_splits: dict[str, set[str]] = defaultdict(set)
    repo_splits: dict[str, set[str]] = defaultdict(set)
    for dataset, rows in ((DATASET_DUP, dup_rows), (DATASET_PERF, perf_rows)):
        for row in rows:
            split = str(row.get("split"))
            for token in row_identity_tokens(row, dataset):
                token_splits[token].add(split)
            repo_splits[_row_repo(row, dataset)].add(split)
    bad = [token for token, splits in token_splits.items() if len(splits) > 1]
    bad += [f"repo:{repo}" for repo, splits in repo_splits.items() if len(splits) > 1]
    return bad


def run_upgrade(
    data_dir: str | Path,
    *,
    report_path: str | Path | None = None,
    cache_dir: str | Path = DEFAULT_CACHE_DIR,
    tmp_root: str | Path | None = None,
    parallel: int = MAX_CONTAINER_WORKERS,
    batch_size: int = DEFAULT_BATCH_SIZE,
    runner: Any | None = None,
    bootstrap_replicates: int = BOOTSTRAP_REPLICATES,
    purge_cache_on_success: bool = True,
) -> dict[str, Any]:
    """Execute la reconstruction v2.3 complete et atomique de ``data/``."""
    root = Path(data_dir)
    started = time.time()
    top_manifest = json.loads((root / "manifest.json").read_text(encoding="utf-8"))
    if top_manifest.get("data_version") == DATA_VERSION:
        raise UpgradeV23Error("donnees deja en v2.3")
    _log("chargement des lignes v2.2")
    dup_rows = repair.load_rows(root, DATASET_DUP)
    perf_rows = repair.load_rows(root, DATASET_PERF)
    _log(f"lignes chargees dup={len(dup_rows)} perf={len(perf_rows)}")
    selected, skipped = select_paired_rows(perf_rows)
    wanted_shas: set[str] = set()
    for row in selected:
        wanted_shas.add(str(row["blob"]))
        alternatives = row.get("alternatives") or []
        wanted_shas.add(str(alternatives[0]["source"]))
    _log(f"lecture blobs paires: {len(wanted_shas)} sources pour {len(selected)} paires")
    blobs = repair.read_blobs(root, wanted_shas)
    selected, skipped_missing = select_paired_rows(perf_rows, available_sources=set(blobs))
    if skipped_missing.get("missing_blob"):
        skipped["missing_blob"] = skipped_missing.get("missing_blob", 0)
    jobs: list[dict[str, Any]] = []
    build_failures: dict[str, dict[str, Any]] = {}
    selected_ids = {str(row["id"]) for row in selected}
    for row in selected:
        row_id = str(row["id"])
        alternatives = row.get("alternatives") or []
        base_blob = blobs.get(str(row.get("blob")))
        alt_blob = blobs.get(str(alternatives[0].get("source")))
        if base_blob is None or alt_blob is None:
            build_failures[row_id] = {
                "id": row_id,
                "status": "missing_blob",
                "error": "blob introuvable",
                "n": row.get("n"),
                "category": perf_row_category(row),
            }
            continue
        try:
            job = build_paired_job(
                row,
                base_blob.decode("utf-8", "replace"),
                alt_blob.decode("utf-8", "replace"),
            )
        except Exception as exc:
            job = None
            build_failures[row_id] = {
                "id": row_id,
                "status": "build_error",
                "error": type(exc).__name__ + ":" + str(exc)[:160],
                "n": row.get("n"),
                "category": perf_row_category(row),
            }
        if job is None:
            build_failures.setdefault(
                row_id,
                {
                    "id": row_id,
                    "status": "build_error",
                    "error": "job indisponible",
                    "n": row.get("n"),
                    "category": perf_row_category(row),
                },
            )
            continue
        jobs.append(job)
    del blobs
    _log(
        f"mesure Docker durcie de {len(jobs)} paires appariees "
        f"({len(build_failures)} erreurs de construction, parallel={parallel})"
    )
    measured_results = measure_paired_rows(
        jobs,
        cache_dir=cache_dir,
        parallel=parallel,
        batch_size=batch_size,
        tmp_root=tmp_root,
        runner=runner,
    )
    results_all: dict[str, Mapping[str, Any]] = {
        **{str(key): value for key, value in build_failures.items()},
        **{str(key): value for key, value in measured_results.items()},
    }
    # Les lignes selectionnees sans resultat doivent etre vues comme echecs.
    for row_id in selected_ids:
        results_all.setdefault(
            row_id,
            {"id": row_id, "status": "missing_result", "error": "resultat absent", "n": None},
        )
    apply_report = apply_v23_measurements(
        perf_rows,
        results_all,
        bootstrap_replicates=bootstrap_replicates,
    )
    precheck = validate_v23_rows(perf_rows)
    _log(
        "application: "
        f"measured={apply_report['stats'].get('measured', 0)} "
        f"failures={apply_report['stats'].get('failed', 0)} "
        f"support={precheck['by_split']} failures={precheck['failures']}"
    )
    if not precheck["ok"]:
        raise UpgradeV23Error(
            f"seuils v2.3 non atteints avant publication: {precheck['failures']}"
        )

    # Pre-verifications schema / dedup / fuites avant publication.
    seen_ids_p = Counter(str(row["id"]) for row in perf_rows)
    seen_content_p = Counter(example_content_hash(row) for row in perf_rows)
    if max(seen_ids_p.values(), default=0) > 1 or max(seen_content_p.values(), default=0) > 1:
        raise UpgradeV23Error("doublons id/contenu perf_v2 apres mesure v2.3")
    invalid: list[tuple[str, list[str]]] = []
    for row in perf_rows:
        errors = validate_example_for_write(row, DATASET_PERF)
        if errors:
            invalid.append((str(row["id"]), errors))
    if invalid:
        raise UpgradeV23Error(f"lignes invalides apres v2.3: {invalid[:3]}")
    leaks = _leakage_precheck(dup_rows, perf_rows)
    if leaks:
        raise UpgradeV23Error(f"fuites inter-splits: {leaks[:5]}")
    _log("validation schema + fuites OK")

    with contextlib.closing(sqlite3.connect(root / "index.sqlite")) as pre_checkpoint:
        pre_checkpoint.execute("PRAGMA wal_checkpoint(TRUNCATE)")
    backup = root / ".v23_backup"
    if backup.exists():
        shutil.rmtree(backup)
    backup.mkdir()
    shutil.copytree(root / DATASET_PERF, backup / DATASET_PERF)
    for name in CACHE_BACKUP_FILES:
        source_file = root / name
        if source_file.exists():
            shutil.copy2(source_file, backup / name)
    staging = root / ".v23_staging"
    if staging.exists():
        shutil.rmtree(staging)
    previous_perf_manifest = json.loads(
        (root / DATASET_PERF / "manifest.json").read_text(encoding="utf-8")
    )
    dup_manifest = json.loads(
        (root / DATASET_DUP / "manifest.json").read_text(encoding="utf-8")
    )
    extra_perf = {
        "measurement": {
            "protocol": _PERF_PROTOCOL,
            "protocol_sha256": _PROTOCOL_SHA,
            "paired_repeats": PAIRED_REPEATS,
            "ram_paired_repeats": RAM_PAIRED_REPEATS,
            "bootstrap_replicates": int(bootstrap_replicates),
            "selected_pairs": len(selected),
            "measured_pairs": int(apply_report["stats"].get("measured", 0)),
            "failure_statuses": dict(
                sorted(
                    Counter(
                        str(item.get("status")) for item in apply_report["failures"]
                    ).items()
                )
            ),
            "apply_stats": apply_report["stats"],
            "patterns": apply_report["pattern_summary"],
        },
        "precheck": precheck,
        "seed": V23_SEED,
    }
    manifests: dict[str, dict[str, Any]] = {}
    try:
        conn = sqlite3.connect(root / "index.sqlite", timeout=120)
        try:
            conn.execute("BEGIN")
            shards, by_split, by_label = _write_dataset_shards_v22(
                root, DATASET_PERF, perf_rows, conn, staging
            )
            manifests[DATASET_PERF] = _dataset_manifest_v23(
                conn,
                DATASET_PERF,
                perf_rows,
                shards,
                by_split,
                by_label,
                previous_perf_manifest,
                extra_perf,
            )
            conn.execute(
                "INSERT OR REPLACE INTO dataset_meta (dataset, manifest_json) VALUES (?, ?)",
                (DATASET_PERF, canonical_json(manifests[DATASET_PERF])),
            )
            gate = production_audit_gate(conn)
            conn.commit()
        except BaseException:
            conn.rollback()
            raise
        finally:
            conn.close()
        with contextlib.closing(sqlite3.connect(root / "index.sqlite")) as checkpoint:
            checkpoint.execute("PRAGMA wal_checkpoint(TRUNCATE)")
        # Permutation atomique des seuls shards perf_v2 (dup_v2 intact).
        for split in SPLITS:
            src = staging / DATASET_PERF / split / "shard-00000.parquet"
            dst = root / DATASET_PERF / split / "shard-00000.parquet"
            if src.exists():
                dst.parent.mkdir(parents=True, exist_ok=True)
                os.replace(src, dst)
        path = root / DATASET_PERF / "manifest.json"
        tmp = path.with_suffix(".json.tmp")
        tmp.write_text(
            json.dumps(
                manifests[DATASET_PERF],
                sort_keys=True,
                indent=2,
                ensure_ascii=False,
            )
            + "\n",
            encoding="utf-8",
        )
        os.replace(tmp, path)
        shutil.rmtree(staging, ignore_errors=True)
        logical_map = {
            DATASET_DUP: int(dup_manifest["logical_dedup_bytes"]),
            DATASET_PERF: int(manifests[DATASET_PERF]["logical_dedup_bytes"]),
        }
        gate["logical_dedup_bytes"] = logical_map
        gate["required_logical_bytes"] = top_manifest.get("production_audit_gate", {}).get(
            "required_logical_bytes", 10_000_000_000
        )
        gate["logical_bytes_ok"] = all(
            value >= gate["required_logical_bytes"] for value in logical_map.values()
        )
        gate["ok"] = bool(gate["ok"] and gate["logical_bytes_ok"])
        if not gate["ok"]:
            raise UpgradeV23Error(f"production_audit_gate en echec: {gate}")
        top = dict(top_manifest)
        top.pop("manifest_sha256", None)
        prior_datasets = dict(top.get("datasets") or {})
        prior_datasets[DATASET_PERF] = {
            "manifest_sha256": manifests[DATASET_PERF]["manifest_sha256"],
            "schema": manifests[DATASET_PERF]["schema"],
            "total_examples": manifests[DATASET_PERF]["total_examples"],
            "logical_dedup_bytes": manifests[DATASET_PERF]["logical_dedup_bytes"],
            "total_raw_bytes": manifests[DATASET_PERF]["total_raw_bytes"],
            "total_disk_bytes": manifests[DATASET_PERF]["total_disk_bytes"],
        }
        total_examples = sum(
            int(entry.get("total_examples", 0)) for entry in prior_datasets.values()
        )
        total_raw = sum(
            int(entry.get("total_raw_bytes", 0)) for entry in prior_datasets.values()
        )
        shutil.rmtree(backup, ignore_errors=True)
        disk = _disk_bytes(root)
        summary = summarize_v23_dataset(
            perf_rows,
            apply_report=apply_report,
            selected_count=len(selected),
            skipped=skipped,
            duration_s=time.time() - started,
            disk_bytes=disk,
            cache_dir=cache_dir,
        )
        top.update(
            {
                "data_version": DATA_VERSION,
                "datasets": prior_datasets,
                "logical_dedup_bytes": logical_map,
                "logical_dedup_bytes_total": sum(logical_map.values()),
                "production_audit_gate": gate,
                "production_ready": bool(gate["ok"]),
                "total_examples": total_examples,
                "total_raw_bytes": total_raw,
                "disk_bytes": disk,
                "total_disk_bytes": disk,
                "disk_to_logical_ratio": round(disk / sum(logical_map.values()), 6),
                "v23_upgrade": summary,
                "created_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            }
        )
        top["manifest_sha256"] = _manifest_digest(top)
        tmp = root / "manifest.json.tmp"
        tmp.write_text(
            json.dumps(top, sort_keys=True, indent=2, ensure_ascii=False) + "\n",
            encoding="utf-8",
        )
        os.replace(tmp, root / "manifest.json")
    except BaseException:
        _log("echec: retour arriere complet (shards, manifestes, index, registre)")
        if backup.exists():
            if (backup / DATASET_PERF).exists():
                shutil.rmtree(root / DATASET_PERF, ignore_errors=True)
                shutil.copytree(backup / DATASET_PERF, root / DATASET_PERF)
            for name in CACHE_BACKUP_FILES:
                if (backup / name).exists():
                    shutil.copy2(backup / name, root / name)
            for name in (
                "component_registry.sqlite-wal",
                "component_registry.sqlite-shm",
                "index.sqlite-wal",
                "index.sqlite-shm",
            ):
                with contextlib.suppress(OSError):
                    (root / name).unlink()
            shutil.rmtree(backup, ignore_errors=True)
        shutil.rmtree(staging, ignore_errors=True)
        raise
    if report_path is not None:
        report_file = Path(report_path)
        report_file.parent.mkdir(parents=True, exist_ok=True)
        report_file.write_text(
            json.dumps(summary, indent=2, sort_keys=True, default=str) + "\n",
            encoding="utf-8",
        )
        excluded_reports = {root / name for name in DISK_EXCLUDED_ROOT_FILES}
        try:
            resolved_report = report_file.resolve()
            resolved_root = root.resolve()
            resolved_report.relative_to(resolved_root)
            inside_root = True
        except ValueError:
            inside_root = False
        if inside_root and resolved_report not in {path.resolve() for path in excluded_reports}:
            for _ in range(4):
                after_disk = _disk_bytes(root)
                if after_disk == disk:
                    break
                disk = after_disk
                top["disk_bytes"] = disk
                top["total_disk_bytes"] = disk
                top["disk_to_logical_ratio"] = round(
                    disk / sum(logical_map.values()), 6
                )
                top["v23_upgrade"]["disk_bytes"] = disk
                top["manifest_sha256"] = _manifest_digest(top)
                tmp = root / "manifest.json.tmp"
                tmp.write_text(
                    json.dumps(top, sort_keys=True, indent=2, ensure_ascii=False) + "\n",
                    encoding="utf-8",
                )
                os.replace(tmp, root / "manifest.json")
                summary["disk_bytes"] = disk
                report_file.write_text(
                    json.dumps(summary, indent=2, sort_keys=True, default=str) + "\n",
                    encoding="utf-8",
                )
    if purge_cache_on_success:
        shutil.rmtree(Path(cache_dir), ignore_errors=True)
    return summary


__all__ = [
    "DATA_VERSION",
    "DEFAULT_BATCH_SIZE",
    "DEFAULT_CACHE_DIR",
    "DOCKER_IMAGE",
    "MAX_CONTAINER_WORKERS",
    "PAIRED_REPEATS",
    "PAIRED_RUNNER_SOURCE",
    "PAIRED_TIMEOUT_S",
    "RAM_PAIRED_REPEATS",
    "UpgradeV23Error",
    "apply_v23_measurements",
    "bootstrap_median_lower",
    "build_paired_job",
    "choose_inner_k",
    "compute_cpu_gain",
    "compute_paired_gains",
    "compute_ram_gain",
    "measure_paired_rows",
    "perf_pattern_key",
    "reconcile_pareto",
    "run_paired_docker_batch",
    "run_paired_runner_local",
    "run_upgrade",
    "select_paired_rows",
    "summarize_v23_dataset",
    "validate_v23_rows",
]
