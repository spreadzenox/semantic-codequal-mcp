"""Mesure reelle des instructions bytecode ``ops`` et du pic memoire ``perf_v2`` (v2.2).

Chaque fonction non opaque de ``perf_v2`` est executee dans un sous-processus
isole d'un conteneur Docker durci (``python:3.13-alpine``, ``--network none``,
``--read-only``, ``--tmpfs /tmp:size=256m``, ``--memory 1g``, ``--cpus 2``,
aucun secret). Le nombre d'instructions bytecode executees est compte via
``sys.monitoring`` (evenement ``INSTRUCTION`` sur Python 3.13) uniquement pour
les objets de code compiles depuis la source mesuree ; le pic d'octets
supplementaires est mesure par ``tracemalloc`` sur un appel ulterieur. Chaque
sous-processus est borne a ``<= 1,5 s`` ; tout depassement de budget, toute
erreur ou toute fonction non resolue reste honnete a ``null``.

Une echelle deterministe ``n`` est declaree par classe de complexite, avec des
plafonds stricts pour les classes polynomiales/eexponentielles (``n <= 24``
pour ``O(n^3)`` et ``n <= 16`` pour ``O(2^n)``). Les entrees sont construites
de facon deterministe a partir de l'identifiant de l'exemple.
"""

from __future__ import annotations

import ast
import hashlib
import json
import os
import random
import re
import shutil
import statistics
import subprocess
import tempfile
import time
import warnings
from collections import Counter
from collections.abc import Mapping, Sequence
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any

from .perf_classes import TEMPLATES_BY_KEY
from .schema import canonical_json, sha256_text

DOCKER_IMAGE = "python:3.13-alpine"
PER_JOB_TIMEOUT_S = 1.5
BATCH_SIZE = 60
MAX_CONTAINER_WORKERS = 2
DATA_KEYS_RE = re.compile(r"data\[['\"]([^'\"]+)['\"]\]")
FUNC_RE = re.compile(r"(?m)^(\s*)(def|class)\s+([A-Za-z_]\w*)")

# Echelles deterministes par classe de complexite. Les bornes hautes sont
# choisies pour que l'appel instrumente + le pic restent sous 1,5 s.
V21_SCALE_RANGES: dict[str, tuple[int, int]] = {
    "const_formula": (256, 1024),
    "pow_by_squaring": (512, 8192),
    "halving_levels": (512, 4096),
    "digit_expansion": (512, 8192),
    "bisect_lookup": (512, 4096),
    "linear_threshold_sum": (512, 1024),
    "prefix_sums": (512, 1024),
    "frequency_table": (512, 1024),
    "sorted_topk": (1024, 2048),
    "sparse_table": (512, 1024),
    "merge_levels": (512, 1024),
    "insertion_sort_copy": (256, 384),
    "pair_residue_count": (256, 384),
    "product_grid": (224, 384),
    "lcs_table": (128, 192),
    "floyd_closure": (16, 24),
    "triple_residue_count": (16, 24),
    "dp_cube": (16, 24),
    "triple_tensor": (16, 24),
    "bitmask_scan": (12, 15),
    "powerset_materialize": (12, 15),
    "bitstrings_materialize": (12, 15),
}

SEEDS_NEW_SCALE_RANGES: dict[str, tuple[int, int]] = {
    "optimal_constant_formula": (256, 1024),
    "optimal_bisect_index": (1024, 4096),
    "optimal_linear_scan": (768, 1024),
    "optimal_sort_topk": (1024, 2048),
    "materialize_sum_vs_stream": (512, 1024),
    "materialize_any_vs_shortcircuit": (512, 1024),
    "naive_recurrence_vs_iterative": (12, 16),
    "triple_nested_vs_residue_pairs": (16, 24),
    "membership_list_vs_set": (1024, 2048),
    "manual_sort_vs_builtin": (256, 320),
    "nested_pair_vs_hash": (160, 320),
    "window_scan_vs_prefix": (160, 256),
    "linear_scan_vs_bisect": (128, 256),
    "pop_front_vs_deque": (1024, 2048),
    "string_concat_vs_join": (1024, 2048),
}

SEEDS_OLD_SCALE_RANGES: dict[str, tuple[int, int]] = {
    "regex_compile_in_loop": (512, 1024),
    "string_concat_loop": (768, 1024),
    "bytes_concat_loop": (768, 1024),
    "materialization_any_all_generator": (768, 1024),
    "materialization_sum_generator": (768, 1024),
    "sorted_in_loop": (192, 320),
    "n_plus_one_lookup": (160, 256),
    "repeated_slice_copy": (512, 1024),
    "membership_in_list": (768, 1024),
    "nested_loop_o_n2": (192, 256),
}

CLASS_CAP_N = {"cubic": 24, "exponential": 16}


class OpsMeasureError(Exception):
    """Erreur bloquante de mesure ou de contrat Docker/runner."""


def _hash_int(*parts: Any) -> int:
    digest = hashlib.sha256("|".join(str(p) for p in parts).encode("utf-8")).digest()
    return int.from_bytes(digest[:8], "big")


def _pick_scale(row_id: str, category: str, key: str, lo: int, hi: int) -> int:
    lo = max(1, int(lo))
    hi = max(lo, int(hi))
    span = hi - lo + 1
    return lo + (_hash_int("v22-scale", category, key, row_id) % span)


def perf_row_category(row: Mapping[str, Any]) -> str:
    repo = str(row.get("repo") or "")
    if any(row.get("opaque") or []):
        return "opaque"
    if repo.startswith("synthetic/v21/perf/"):
        return "v21"
    if repo.startswith("synthetic/seeds/"):
        return "seeds_new"
    if repo.startswith("synthetic/"):
        return "seeds_old"
    return "oss"


def _data_keys(source: str) -> list[str]:
    return sorted(dict.fromkeys(DATA_KEYS_RE.findall(source)))


def _function_defs(source: str) -> list[ast.AsyncFunctionDef | ast.FunctionDef]:
    with warnings.catch_warnings():
        warnings.simplefilter("ignore", SyntaxWarning)
        tree = ast.parse(source)
    return [
        node
        for node in tree.body
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
    ]


def _v21_input(template: str, source: str, n: int, seed: int) -> dict[str, Any]:
    spec = TEMPLATES_BY_KEY[template]
    keys = _data_keys(source)
    rng = random.Random(seed * 1000003 + n)
    data: dict[str, Any] = {}
    for key in keys:
        if spec.input_kind == "int":
            data[key] = int(n)
        else:
            values = [rng.randint(0, 997) for _ in range(int(n))]
            data[key] = sorted(values) if spec.input_kind == "sorted" else values
    return data


def _seeds_new_primitives(source: str, n: int) -> tuple[list[str], list[str]]:
    keys = _data_keys(source)
    return keys, keys


def build_perf_job(row: Mapping[str, Any], source: str) -> dict[str, Any] | None:
    """Construit un job deterministe et materialise ses entrees d'appel."""
    category = perf_row_category(row)
    if category == "opaque":
        return None
    row_id = str(row.get("id") or "")
    if not row_id:
        return None
    base: dict[str, Any] = {
        "id": row_id,
        "source": source,
        "category": category,
        "timeout": PER_JOB_TIMEOUT_S,
    }
    if category == "v21":
        template = Path(str(row.get("path") or "")).stem
        if template not in TEMPLATES_BY_KEY or template not in V21_SCALE_RANGES:
            return None
        lo, hi = V21_SCALE_RANGES[template]
        n = _pick_scale(row_id, category, template, lo, hi)
        seed = _hash_int("v22-v21-input", row_id) % 10_000_000
        data = _v21_input(template, source, n, seed)
        base.update(
            {
                "entry": "solve",
                "n": n,
                "candidates": [{"call": "data", "data": data}],
            }
        )
        return base
    if category == "seeds_new":
        repo = str(row.get("repo") or "")
        try:
            domain = repo.split("/")[2]
            pattern = repo.split(":")[2]
        except IndexError:
            return None
        lo, hi = SEEDS_NEW_SCALE_RANGES.get(pattern, (128, 256))
        n = _pick_scale(row_id, category, pattern, lo, hi)
        input_seed = _hash_int("v22-seed-input", row_id, n) % 1_000_000
        try:
            import sci_data_v2_seeds as seeds_api

            size = n if n >= 64 else 64
            data = dict(seeds_api.make_inputs(domain, size, input_seed))
        except Exception:
            return None
        used = _data_keys(source)
        if pattern == "triple_nested_vs_residue_pairs":
            rng = random.Random(_hash_int("v22-triple-data", row_id, n))
            for key in used:
                if isinstance(data.get(key), list):
                    data[key] = [rng.randint(0, 997) for _ in range(int(n))]
        elif pattern == "naive_recurrence_vs_iterative":
            for key in used:
                if isinstance(data.get(key), int) and not isinstance(data.get(key), bool):
                    data[key] = int(n)
        base.update(
            {
                "entry": "solve",
                "n": n,
                "candidates": [{"call": "data", "data": data}],
            }
        )
        return base
    if category == "seeds_old":
        defs = _function_defs(source)
        if not defs:
            return None
        fn = defs[-1]
        repo = str(row.get("repo") or "")
        try:
            domain = repo.split("/")[1]
        except IndexError:
            domain = ""
        rest = fn.name[len("perf_" + domain + "_") :] if domain else fn.name
        pattern = re.sub(r"_\d+$", "", rest)
        if pattern not in SEEDS_OLD_SCALE_RANGES:
            if "recurrence" in pattern or "fib" in pattern:
                range_pair = (12, 16)
            elif "nested_loop" in pattern or "n_plus_one" in pattern:
                range_pair = (160, 256)
            else:
                range_pair = (192, 384)
        else:
            range_pair = SEEDS_OLD_SCALE_RANGES[pattern]
        n = _pick_scale(row_id, category, pattern, *range_pair)
        base.update(
            {
                "entry": fn.name,
                "n": n,
                "candidates": [{"call": "args", "args": [int(n)], "kwargs": {}}],
            }
        )
        return base
    # OSS optimal_audit : fonction unique (eventuellement prefixe de module).
    defs = _function_defs(source)
    if not defs:
        return None
    fn = defs[-1]
    n = _pick_scale(row_id, "oss", fn.name, 8, 16)
    candidates = _oss_candidates(fn, _hash_int("v22-oss-args", row_id), n)
    if not candidates:
        return None
    base.update(
        {
            "entry": fn.name,
            "n": n,
            "candidates": candidates,
        }
    )
    return base


def _annotation_text(node: ast.expr | None) -> str:
    if node is None:
        return ""
    try:
        return ast.unparse(node).lower()
    except Exception:
        return ""


_STR_TOKENS = (
    "text",
    "string",
    "word",
    "name",
    "path",
    "key",
    "sep",
    "prefix",
    "suffix",
    "tag",
    "kind",
    "mode",
    "format",
    "token",
)
_LIST_TOKENS = ("xs", "values", "items", "seq", "list", "data", "rows", "nums")
_COUNT_TOKENS = (
    "n",
    "count",
    "size",
    "limit",
    "width",
    "length",
    "num",
    "k",
    "steps",
    "depth",
    "times",
    "repeat",
    "total",
)


def _oss_arg_value(
    name: str, annotation: str, variant: int, n: int, seed: int
) -> Any:
    ann = annotation.lower()
    lname = name.lower()
    rng = random.Random(seed)
    if any(token in ann for token in ("bool",)) or lname.startswith("is_") or lname in {
        "flag",
        "enabled",
        "verbose",
        "debug",
    }:
        return variant % 2 == 0
    is_seq = any(
        token in ann for token in ("list", "sequence", "iterable", "array", "tuple", "set")
    )
    is_seq = is_seq or any(token in lname for token in _LIST_TOKENS)
    if is_seq:
        if variant == 0:
            values = [rng.randint(-97, 997) for _ in range(int(n))]
        elif variant == 1:
            values = [1, -2, 3, 0, 2]
        else:
            values = [0, 1, 2]
        if "sorted" in lname or "ordered" in lname:
            values.sort()
        return values
    if "dict" in ann or "mapping" in ann or any(
        token in lname for token in ("map", "dict", "config", "mapping")
    ):
        if variant == 0:
            return {f"k{i}": rng.randint(0, 97) for i in range(max(1, min(int(n), 8)))}
        return {"a": 1, "b": 2} if variant == 1 else {}
    if "bytes" in ann or "bytearray" in ann:
        return "ab" if variant != 2 else ""
    if "float" in ann:
        return 1.5 if variant == 0 else 0.5
    if "str" in ann or any(token in lname for token in _STR_TOKENS):
        return "ab" if variant != 1 else "hello"
    if any(token in lname for token in _COUNT_TOKENS):
        return int(n) if variant == 0 else 3
    if "int" in ann or "number" in ann:
        return int(n) if variant == 0 else 3
    if variant == 0:
        return int(n)
    return 1 if variant == 1 else 0


def _oss_candidates(
    fn: ast.FunctionDef | ast.AsyncFunctionDef, seed: int, n: int
) -> list[dict[str, Any]]:
    args = fn.args
    pos = list(args.posonlyargs) + list(args.args)
    if pos and pos[0].arg in {"self", "cls"}:
        pos = pos[1:]
    defaults = [None] * (len(pos) - len(args.defaults)) + list(args.defaults)
    required_pos = [
        (arg, idx)
        for idx, (arg, default) in enumerate(zip(pos, defaults, strict=True))
        if default is None
    ]
    required_kw: list[tuple[ast.arg, int]] = [
        (arg, idx)
        for idx, (arg, default) in enumerate(
            zip(args.kwonlyargs, args.kw_defaults, strict=True)
        )
        if default is None
    ]
    candidates: list[dict[str, Any]] = []
    for variant in range(3):
        call_args = [
            _oss_arg_value(
                arg.arg,
                _annotation_text(getattr(arg, "annotation", None)),
                variant,
                int(n),
                seed + 13 * (idx + 1) + 101 * variant,
            )
            for arg, idx in required_pos
        ]
        kwargs = {
            arg.arg: _oss_arg_value(
                arg.arg,
                _annotation_text(getattr(arg, "annotation", None)),
                variant,
                int(n),
                seed + 29 * (idx + 1) + 211 * variant,
            )
            for arg, idx in required_kw
        }
        candidate = {"call": "args", "args": call_args, "kwargs": kwargs}
        if candidate not in candidates:
            candidates.append(candidate)
    return candidates


# --- Runner embarque dans le conteneur durci ------------------------------------

RUNNER_SOURCE = r'''
import contextlib
import copy
import gc
import inspect
import json
import os
import subprocess
import sys
import time
import tracemalloc
from pathlib import Path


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


def _make_call(fn, candidate):
    if candidate.get("call") == "data":
        payload = copy.deepcopy(candidate.get("data"))
        return lambda: fn(payload)
    args = copy.deepcopy(candidate.get("args") or [])
    kwargs = copy.deepcopy(candidate.get("kwargs") or {})
    return lambda: fn(*args, **kwargs)


def _measure_one(job):
    mon = sys.monitoring
    tool_id = None
    for candidate_id in range(6):
        if mon.get_tool(candidate_id) is None:
            tool_id = candidate_id
            break
    if tool_id is None:
        return {"id": job.get("id"), "status": "error", "error": "no_monitoring_tool"}
    mon.use_tool_id(tool_id, "sci-ops-v22")
    count = [0]

    def callback(code, offset):
        count[0] += 1

    mon.register_callback(tool_id, mon.events.INSTRUCTION, callback)
    source = "from __future__ import annotations\n" + str(job.get("source") or "")
    base_result = {
        "id": job.get("id"),
        "n": job.get("n"),
        "category": job.get("category"),
    }
    try:
        try:
            compiled = compile(source, "<perf_region>", "exec")
        except BaseException as exc:
            return {
                **base_result,
                "status": "compile_error",
                "error": type(exc).__name__ + ":" + str(exc)[:160],
            }
        ns = {"__name__": "perf_region", "__package__": None}
        try:
            exec(compiled, ns)
        except BaseException as exc:
            return {
                **base_result,
                "status": "exec_error",
                "error": type(exc).__name__ + ":" + str(exc)[:160],
            }
        fn = ns.get(str(job.get("entry") or ""))
        if not callable(fn):
            return {**base_result, "status": "missing_entry"}
        if inspect.iscoroutinefunction(fn):
            return {**base_result, "status": "async_unsupported"}
        codes = _collect_codes(compiled)
        candidates = list(job.get("candidates") or [])
        if not candidates:
            return {**base_result, "status": "no_candidate"}
        last_error = "failed"
        for ci, candidate in enumerate(candidates):
            # 1) comptage bytecode (sys.monitoring INSTRUCTION local aux codes source)
            ops = 0
            ops_ns = 0
            try:
                call = _make_call(fn, candidate)
                for code in codes:
                    mon.set_local_events(tool_id, code, mon.events.INSTRUCTION)
                count[0] = 0
                t0 = time.perf_counter_ns()
                try:
                    call()
                finally:
                    for code in codes:
                        mon.set_local_events(tool_id, code, mon.events.NO_EVENTS)
                    ops_ns = time.perf_counter_ns() - t0
                ops = int(count[0])
            except BaseException as exc:
                for code in codes:
                    mon.set_local_events(tool_id, code, mon.events.NO_EVENTS)
                last_error = type(exc).__name__ + ":" + str(exc)[:140]
                continue
            if ops <= 0:
                last_error = "ops_zero"
                continue
            # 2) pic memoire (tracemalloc) sans monitoring actif
            peak = None
            peak_ns = 0
            try:
                call2 = _make_call(fn, candidate)
                gc.collect()
                tracemalloc.start()
                base = tracemalloc.get_traced_memory()[0]
                tracemalloc.reset_peak()
                t1 = time.perf_counter_ns()
                try:
                    call2()
                finally:
                    peak_ns = time.perf_counter_ns() - t1
                    peak_abs = tracemalloc.get_traced_memory()[1]
                    tracemalloc.stop()
                peak = max(0, int(peak_abs - base))
            except BaseException as exc:
                with contextlib.suppress(Exception):
                    tracemalloc.stop()
                last_error = "peak:" + type(exc).__name__ + ":" + str(exc)[:120]
                continue
            return {
                **base_result,
                "status": "ok",
                "ops": int(ops),
                "peak": int(peak),
                "candidate_index": int(ci),
                "ops_ns": int(ops_ns),
                "peak_ns": int(peak_ns),
            }
        return {**base_result, "status": "function_error", "error": last_error[:200]}
    finally:
        with contextlib.suppress(Exception):
            mon.register_callback(tool_id, mon.events.INSTRUCTION, None)
        with contextlib.suppress(Exception):
            mon.free_tool_id(tool_id)


def _run_one(job, result_path):
    result = _measure_one(job)
    Path(result_path).write_text(json.dumps(result, sort_keys=True), encoding="utf-8")


def _run_batch(jobs_path):
    raw = json.loads(Path(jobs_path).read_text(encoding="utf-8"))
    jobs = raw.get("jobs") if isinstance(raw, dict) else raw
    for index, job in enumerate(jobs):
        job_path = f"/tmp/sci_ops_job_{index}.json"
        result_path = f"/tmp/sci_ops_result_{index}.json"
        timeout = min(1.5, float(job.get("timeout", 1.5)))
        result = None
        try:
            Path(job_path).write_text(json.dumps(job), encoding="utf-8")
            try:
                subprocess.run(
                    [sys.executable, "-I", __file__, "--one", job_path, result_path],
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                    timeout=timeout,
                    check=False,
                )
            except subprocess.TimeoutExpired:
                result = {
                    "id": job.get("id"),
                    "status": "timeout",
                    "n": job.get("n"),
                    "category": job.get("category"),
                }
            if result is None and Path(result_path).is_file():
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
            for path in (job_path, result_path):
                with contextlib.suppress(OSError):
                    os.unlink(path)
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


def run_docker_batch(
    jobs: Sequence[Mapping[str, Any]],
    *,
    tmp_root: str | Path | None = None,
    image: str = DOCKER_IMAGE,
    docker_bin: str = "docker",
) -> dict[str, dict[str, Any]]:
    """Execute un lot de jobs dans un conteneur durci ; renvoie {id: resultat}."""
    if not jobs:
        return {}
    tmp_base = None if tmp_root is None else str(tmp_root)
    if tmp_base is not None:
        Path(tmp_base).mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="sci-ops-v22-", dir=tmp_base))
    payload = {"jobs": [dict(job) for job in jobs]}
    container_name = "sci-ops-v22-" + sha256_text(canonical_json(payload))[:12]
    try:
        (work / "runner.py").write_text(RUNNER_SOURCE, encoding="utf-8")
        (work / "jobs.json").write_text(json.dumps(payload), encoding="utf-8")
        os.chmod(work, 0o755)
        for name in ("runner.py", "jobs.json"):
            os.chmod(work / name, 0o644)
        budget = sum(float(job.get("timeout", PER_JOB_TIMEOUT_S)) for job in jobs) + 120.0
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
            raise OpsMeasureError(f"timeout conteneur lot ({len(jobs)} jobs)") from exc
        if proc.returncode != 0:
            raise OpsMeasureError(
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


def run_runner_local(
    jobs: Sequence[Mapping[str, Any]],
    *,
    tmp_root: str | Path | None = None,
) -> dict[str, dict[str, Any]]:
    """Execute le meme runner sur l'hote (tests unitaires, sans Docker)."""
    if not jobs:
        return {}
    tmp_base = None if tmp_root is None else str(tmp_root)
    work = Path(tempfile.mkdtemp(prefix="sci-ops-local-", dir=tmp_base))
    try:
        (work / "runner.py").write_text(RUNNER_SOURCE, encoding="utf-8")
        (work / "jobs.json").write_text(json.dumps({"jobs": list(jobs)}), encoding="utf-8")
        proc = subprocess.run(
            [
                str(__import__("sys").executable),
                str(work / "runner.py"),
                "--batch",
                str(work / "jobs.json"),
            ],
            capture_output=True,
            text=True,
            timeout=sum(float(job.get("timeout", PER_JOB_TIMEOUT_S)) for job in jobs) + 30,
            check=False,
        )
        if proc.returncode != 0:
            raise OpsMeasureError(f"runner local rc={proc.returncode}: {proc.stderr[-600:]}")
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


def measure_perf_rows(
    rows: Sequence[Mapping[str, Any]],
    sources: Mapping[str, str],
    *,
    parallel: int = MAX_CONTAINER_WORKERS,
    batch_size: int = BATCH_SIZE,
    tmp_root: str | Path | None = None,
    cache_path: str | Path | None = None,
    progress_every: int = 20,
    runner: Any | None = None,
) -> dict[str, dict[str, Any]]:
    """Mesure toutes les lignes ``perf_v2`` non opaques par lots Docker durcis.

    Les entrees sont materialisees dans le worker de lot (memoire bornee) ; au
    plus ``parallel <= 2`` conteneurs tournent simultanement.
    """
    parallel = max(1, min(MAX_CONTAINER_WORKERS, int(parallel)))
    cache: dict[str, dict[str, Any]] = {}
    if cache_path is not None and Path(cache_path).is_file():
        try:
            loaded = json.loads(Path(cache_path).read_text(encoding="utf-8"))
            if isinstance(loaded, dict):
                cache = {str(k): v for k, v in loaded.items() if isinstance(v, dict)}
        except (OSError, ValueError):
            cache = {}
    pending = [
        row
        for row in rows
        if perf_row_category(row) != "opaque" and str(row.get("id")) not in cache
    ]
    chunks = [pending[i : i + batch_size] for i in range(0, len(pending), batch_size)]
    started = time.time()

    def save_cache() -> None:
        if cache_path is None:
            return
        target = Path(cache_path)
        target.parent.mkdir(parents=True, exist_ok=True)
        tmp = target.with_suffix(target.suffix + ".tmp")
        tmp.write_text(json.dumps(cache, sort_keys=True), encoding="utf-8")
        os.replace(tmp, target)

    def process_chunk(chunk: Sequence[Mapping[str, Any]]) -> dict[str, dict[str, Any]]:
        jobs: list[dict[str, Any]] = []
        for row in chunk:
            row_id = str(row.get("id"))
            source = sources.get(row_id)
            if source is None:
                continue
            try:
                job = build_perf_job(row, source)
            except Exception as exc:
                job = None
                cache[row_id] = {
                    "id": row_id,
                    "status": "build_error",
                    "error": type(exc).__name__ + ":" + str(exc)[:160],
                }
            if job is not None:
                jobs.append(job)
        if not jobs:
            return {}
        if runner is not None:
            result = runner(jobs, tmp_root=tmp_root)
        else:
            result = run_docker_batch(jobs, tmp_root=tmp_root)
        return result

    completed = 0
    with ThreadPoolExecutor(max_workers=parallel) as pool:
        for chunk_result in pool.map(process_chunk, chunks):
            if isinstance(chunk_result, dict):
                for row_id, item in chunk_result.items():
                    if isinstance(item, dict):
                        cache[str(row_id)] = item
            completed += 1
            if progress_every and completed % progress_every == 0:
                print(
                    f"[ops-v22 {time.strftime('%H:%M:%S')}] lots {completed}/{len(chunks)} "
                    f"mesures={len(cache)} ecoule={time.time() - started:.0f}s",
                    flush=True,
                )
                save_cache()
    save_cache()
    return cache


def summarize_measurements(
    rows: Sequence[Mapping[str, Any]],
    results: Mapping[str, Mapping[str, Any]],
) -> dict[str, Any]:
    """Statistiques compactes par split et par statut (pour rapport/logs)."""
    by_split: dict[str, dict[str, Any]] = {}
    statuses: Counter[str] = Counter()
    categories: Counter[str] = Counter()
    for row in rows:
        split = str(row.get("split"))
        info = by_split.setdefault(
            split,
            {
                "rows": 0,
                "non_opaque": 0,
                "measured": 0,
                "target0_values": [],
                "target1_values": [],
                "statuses": Counter(),
                "classes_cpu": Counter(),
                "classes_peak": Counter(),
                "opaque": 0,
            },
        )
        info["rows"] += 1
        category = perf_row_category(row)
        if category == "opaque":
            info["opaque"] += 1
            statuses["opaque"] += 1
            continue
        info["non_opaque"] += 1
        item = results.get(str(row.get("id")))
        status = str(item.get("status") if isinstance(item, Mapping) else "missing")
        info["statuses"][status] += 1
        statuses[status] += 1
        if item and status == "ok" and isinstance(item.get("ops"), int):
            info["measured"] += 1
            categories[str(item.get("category") or category)] += 1
            info["target0_values"].append(float(__import__("math").log1p(item["ops"])))
            info["target1_values"].append(
                float(__import__("math").log1p(max(0, int(item.get("peak", 0)))))
            )
        classes = row.get("classes") or [None, None]
        if classes and classes[0] is not None:
            info["classes_cpu"][str(classes[0])] += 1
        if len(classes or []) > 1 and classes[1] is not None:
            info["classes_peak"][str(classes[1])] += 1
    summary: dict[str, Any] = {}
    for split, info in sorted(by_split.items()):
        t0 = info["target0_values"]
        t1 = info["target1_values"]
        summary[split] = {
            "rows": info["rows"],
            "non_opaque": info["non_opaque"],
            "measured": info["measured"],
            "opaque": info["opaque"],
            "statuses": dict(sorted(info["statuses"].items())),
            "target0_distinct": len({round(v, 12) for v in t0}),
            "target0_min": min(t0) if t0 else None,
            "target0_median": statistics.median(t0) if t0 else None,
            "target0_max": max(t0) if t0 else None,
            "target0_pstdev": statistics.pstdev(t0) if len(t0) > 1 else 0.0,
            "target1_count": len(t1),
            "target1_min": min(t1) if t1 else None,
            "target1_median": statistics.median(t1) if t1 else None,
            "target1_max": max(t1) if t1 else None,
            "target1_pstdev": statistics.pstdev(t1) if len(t1) > 1 else 0.0,
            "classes_cpu": dict(sorted(info["classes_cpu"].items())),
            "classes_peak": dict(sorted(info["classes_peak"].items())),
        }
    return {
        "by_split": summary,
        "statuses": dict(sorted(statuses.items())),
        "categories": dict(sorted(categories.items())),
    }


__all__ = [
    "BATCH_SIZE",
    "DOCKER_IMAGE",
    "MAX_CONTAINER_WORKERS",
    "PER_JOB_TIMEOUT_S",
    "RUNNER_SOURCE",
    "SEEDS_NEW_SCALE_RANGES",
    "SEEDS_OLD_SCALE_RANGES",
    "V21_SCALE_RANGES",
    "OpsMeasureError",
    "build_perf_job",
    "measure_perf_rows",
    "perf_row_category",
    "run_docker_batch",
    "run_runner_local",
    "summarize_measurements",
]
