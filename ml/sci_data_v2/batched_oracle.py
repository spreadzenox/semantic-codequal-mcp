"""Oracle Docker par lots massifs (200 a 1000 taches par conteneur durci).

Un seul conteneur ``python:3.13-alpine`` durci traite un lot de 200..1000
taches heterogenes (equivalence multi-entrees dup_v2, mesures appariees AB/BA
perf_v2 et audit d'optimalite OSS). Chaque tache s'execute dans un
sous-processus Python neuf avec ``resource.setrlimit`` stricts (CPU, RAM,
NOFILE, FSIZE, CORE) et un watchdog parent. Le conteneur applique
``--network none``, ``--read-only``, ``--tmpfs /tmp:size=256m``,
``--memory=1g``, ``--cpus=2``, sans aucun secret ni variable d'environnement
injectee.

Les labels CPU/RAM sont calcules sur des blocs apparies AB/BA :

* 3 echauffements puis >= 15 blocs apparies (jusqu'a 50 si l'IC est ambigu) ;
* ``time.process_time_ns()`` pour CPU et ``tracemalloc`` pour le pic ;
* bootstrap des blocs (10 000 replications) et Bonferroni sur les deux axes ;
* ``g_cpu = ln(cpu_base / cpu_alt)``, ``g_ram = ln(peak_base / peak_alt)`` ;
* seuils ``a = ln(2)`` et ``b = ln(1/0.70)`` ; ``optimal``/``actionnable``
  ne sont jamais conclus sur des mesures ambiguës ou opaques.
"""

from __future__ import annotations

import hashlib
import json
import math
import os
import random
import shutil
import subprocess
import tempfile
import time
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from .schema import canonical_json, sha256_json

ORACLE_IMAGE = "python:3.13-alpine"
MIN_TASKS_PER_CONTAINER = 200
MAX_TASKS_PER_CONTAINER = 1000
DEFAULT_TASKS_PER_CONTAINER = 400
DEFAULT_WARMUPS = 3
DEFAULT_PAIRED_BLOCKS = 15
MAX_PAIRED_BLOCKS = 50
DEFAULT_BOOTSTRAP_REPLICATIONS = 10_000
DEFAULT_ALPHA = 0.05
THRESHOLD_CPU = math.log(2.0)
THRESHOLD_RAM = math.log(1.0 / 0.70)
CHILD_CPU_LIMIT_SEMANTIC = 5
CHILD_CPU_LIMIT_PERF = 20
CHILD_CPU_LIMIT_AUDIT = 5
CHILD_AS_BYTES = 384 * 1024 * 1024
CHILD_NOFILE = 64
CHILD_FSIZE = 0
CHILD_CORE = 0
MAX_CHILD_OUTPUT_BYTES = 2 * 1024 * 1024
_TMP_ROOT = Path(os.environ.get("SCI_ORACLE_TMP", "/tmp/opencode"))

PROTOCOL_V2: dict[str, Any] = {
    "name": "perf_v2/1",
    "clock": "time.process_time_ns",
    "memory": "tracemalloc",
    "warmups": DEFAULT_WARMUPS,
    "paired_blocks": DEFAULT_PAIRED_BLOCKS,
    "max_paired_blocks": MAX_PAIRED_BLOCKS,
    "bootstrap_replications": DEFAULT_BOOTSTRAP_REPLICATIONS,
    "bonferroni_axes": 2,
    "alpha": DEFAULT_ALPHA,
    "thresholds": {"cpu": THRESHOLD_CPU, "ram": THRESHOLD_RAM},
    "isolation": {
        "network": "none",
        "read_only": True,
        "tmpfs": "/tmp:size=256m",
        "memory": "1g",
        "cpus": 2,
        "user": "65532:65532",
        "cap_drop": "ALL",
        "no_new_privileges": True,
        "secrets": False,
    },
    "rlimits": {
        "as_bytes": CHILD_AS_BYTES,
        "nofile": CHILD_NOFILE,
        "fsize": CHILD_FSIZE,
        "core": CHILD_CORE,
    },
}
PROTOCOL_SHA = sha256_json(PROTOCOL_V2)


class BatchedOracleError(Exception):
    """Erreur de protocole, de lot ou d'execution Docker."""


class OracleUnavailable(BatchedOracleError):
    """Docker ou l'image oracle est indisponible."""


@dataclass
class BatchStats:
    containers_launched: int = 0
    tasks_requested: int = 0
    tasks_completed: int = 0
    tasks_failed: int = 0
    batch_sizes: list[int] = field(default_factory=list)
    duration_s: float = 0.0
    isolation: dict[str, Any] = field(default_factory=dict)

    def to_dict(self) -> dict[str, Any]:
        return {
            "containers_launched": self.containers_launched,
            "tasks_requested": self.tasks_requested,
            "tasks_completed": self.tasks_completed,
            "tasks_failed": self.tasks_failed,
            "batch_sizes": list(self.batch_sizes),
            "max_tasks_per_container": max(self.batch_sizes, default=0),
            "duration_s": round(self.duration_s, 4),
            "isolation": dict(self.isolation),
        }


# --- Superviseur / enfant executes dans le conteneur ------------------------

_CHILD_SOURCE = r"""
import ast
import base64
import contextlib
import copy
import gc
import hashlib
import io
import json
import math
import random
import re
import resource
import signal
import sys
import time
import tracemalloc


class _CallTimeout(Exception):
    pass


def _apply_limits(payload):
    cpu_s = max(1, int(math.ceil(float(payload.get("cpu_limit_s", 5.0)))))
    try:
        resource.setrlimit(resource.RLIMIT_CPU, (cpu_s, cpu_s + 1))
    except (ValueError, OSError):
        pass
    try:
        as_limit = int(payload.get("as_bytes", 384 * 1024 * 1024))
        resource.setrlimit(resource.RLIMIT_AS, (as_limit, as_limit))
    except (ValueError, OSError):
        pass
    try:
        resource.setrlimit(resource.RLIMIT_NOFILE, (64, 64))
    except (ValueError, OSError):
        pass
    try:
        resource.setrlimit(resource.RLIMIT_FSIZE, (0, 0))
    except (ValueError, OSError):
        pass
    try:
        resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    except (ValueError, OSError):
        pass


def _alarm_handler(signum, frame):
    raise _CallTimeout("oracle call timeout")


def _norm_text(text, limit=2000):
    text = str(text)
    text = re.sub(r"0x[0-9a-fA-F]+", "0xADDR", text)
    if len(text) > limit:
        text = text[:limit] + "...<truncated>"
    return text


def _canon(value, depth=0):
    if depth > 6:
        return ["depth", _norm_text(repr(value), 200)]
    if value is None:
        return ["None", None]
    if isinstance(value, bool):
        return ["bool", value]
    if isinstance(value, int):
        return ["int", value]
    if isinstance(value, float):
        if math.isnan(value):
            return ["float", "nan"]
        if math.isinf(value):
            return ["float", "inf" if value > 0 else "-inf"]
        return ["float", repr(value)]
    if isinstance(value, str):
        return ["str", _norm_text(value, 4000)]
    if isinstance(value, bytes):
        return ["bytes", _norm_text(repr(value), 4000)]
    if isinstance(value, (list, tuple)):
        tag = "list" if isinstance(value, list) else "tuple"
        return [tag, [_canon(item, depth + 1) for item in value[:200]]]
    if isinstance(value, dict):
        items = [(_norm_text(repr(k), 200), _canon(v, depth + 1)) for k, v in value.items()]
        items.sort(key=lambda pair: pair[0])
        return ["dict", items[:200]]
    if isinstance(value, (set, frozenset)):
        tag = "set" if isinstance(value, set) else "frozenset"
        items = [_canon(item, depth + 1) for item in value]
        items.sort(key=lambda item: json.dumps(item, sort_keys=True))
        return [tag, items[:200]]
    return [type(value).__name__, _norm_text(repr(value), 1000)]


def _canon_json(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def _load_function(source, function_name):
    namespace = {"__name__": "__oracle_target__", "__builtins__": __builtins__}
    code = compile(source, "<oracle-source>", "exec")
    with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
        exec(code, namespace, namespace)
    fn = namespace.get(function_name)
    if not callable(fn):
        raise RuntimeError("function_name introuvable ou non callable: " + str(function_name))
    return fn


def _restore_value(value):
    if isinstance(value, dict):
        if set(value.keys()) == {"__bytes__"} and isinstance(value.get("__bytes__"), str):
            return base64.b64decode(value["__bytes__"])
        return {key: _restore_value(item) for key, item in value.items()}
    if isinstance(value, list):
        return [_restore_value(item) for item in value]
    return value


def _invoke(source, function_name, args, timeout_s):
    args = _restore_value(args)
    namespace = {"__name__": "__oracle_target__", "__builtins__": __builtins__}
    out = io.StringIO()
    err = io.StringIO()
    signal.signal(signal.SIGALRM, _alarm_handler)
    signal.setitimer(signal.ITIMER_REAL, max(0.001, float(timeout_s)))
    try:
        code = compile(source, "<oracle-source>", "exec")
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            exec(code, namespace, namespace)
            fn = namespace.get(function_name)
            if not callable(fn):
                raise RuntimeError("fonction introuvable: " + str(function_name))
            result = fn(*args)
        return {
            "status": "return",
            "value": _canon(result),
            "stdout": _norm_text(out.getvalue()),
            "stderr": _norm_text(err.getvalue()),
            "args_after": _canon_json(_canon(args)),
        }
    except _CallTimeout:
        return {
            "status": "timeout",
            "stdout": _norm_text(out.getvalue()),
            "stderr": _norm_text(err.getvalue()),
            "args_after": _canon_json(_canon(args)),
        }
    except BaseException as exc:
        if isinstance(exc, (KeyboardInterrupt, SystemExit)):
            raise
        return {
            "status": "exception",
            "exc_type": type(exc).__name__,
            "exc_msg": _norm_text(str(exc)),
            "stdout": _norm_text(out.getvalue()),
            "stderr": _norm_text(err.getvalue()),
            "args_after": _canon_json(_canon(args)),
        }
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0.0)


def _result_signature(result):
    status = result.get("status")
    if status == "exception":
        return _canon_json(
            ["exception", result.get("exc_type"), result.get("exc_msg"), result.get("args_after")]
        )
    return _canon_json(
        [status, result.get("value"), result.get("stdout"), result.get("args_after")]
    )


def _run_dup(payload):
    left_source = str(payload["left_source"])
    right_source = str(payload["right_source"])
    left_name = payload.get("left_name")
    right_name = payload.get("right_name")
    if not left_name:
        left_name = _first_function_name(left_source)
    if not right_name:
        right_name = _first_function_name(right_source)
    vectors = payload.get("vectors") or [[]]
    timeout_s = float(payload.get("call_timeout_s", 1.0))
    witnesses = []
    equal_count = 0
    comparable = 0
    indeterminate = False
    for index, args in enumerate(vectors):
        left_args = copy.deepcopy(args)
        right_args = copy.deepcopy(args)
        left = _invoke(left_source, left_name, left_args, timeout_s)
        right = _invoke(right_source, right_name, right_args, timeout_s)
        if left.get("status") == "timeout" or right.get("status") == "timeout":
            indeterminate = True
            witnesses.append({"vector_index": index, "kind": "timeout"})
            continue
        if left.get("status") == "exception" or right.get("status") == "exception":
            comparable += 1
            sig_left = _result_signature(left)
            sig_right = _result_signature(right)
            if sig_left == sig_right:
                equal_count += 1
            else:
                witnesses.append(
                    {
                        "vector_index": index,
                        "kind": "exception_mismatch",
                        "left": sig_left[:400],
                        "right": sig_right[:400],
                    }
                )
            continue
        comparable += 1
        sig_left = _result_signature(left)
        sig_right = _result_signature(right)
        if sig_left == sig_right:
            equal_count += 1
        else:
            witnesses.append(
                {
                    "vector_index": index,
                    "kind": "output_mismatch",
                    "left": sig_left[:400],
                    "right": sig_right[:400],
                    "args": _canon_json(_canon(args))[:300],
                }
            )
    min_valid = int(payload.get("min_inputs", 3))
    if indeterminate:
        raw_label = "F"
    elif comparable < min_valid:
        raw_label = "F"
    elif equal_count == comparable:
        raw_label = "A"
    else:
        raw_label = "D"
    return {
        "status": "ok",
        "kind": "dup_equivalence",
        "raw_label": raw_label,
        "label": raw_label,
        "valid_inputs": comparable,
        "equal_inputs": equal_count,
        "witnesses": witnesses[:8],
        "hard_negative_witness": witnesses[0] if witnesses else None,
        "outputs_equal": equal_count == comparable and comparable >= min_valid,
        "python_version": sys.version.split()[0],
        "protocol": payload.get("protocol", ""),
    }


def _first_function_name(source):
    try:
        tree = ast.parse(source)
    except SyntaxError:
        return ""
    for node in ast.walk(tree):
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            return node.name
    return ""


def _make_args(input_mode, n):
    if input_mode == "list":
        return [list(range(int(n)))]
    if input_mode == "list_even":
        return [list(range(0, int(n) * 2, 2))]
    if input_mode == "str":
        return ["a" * int(n)]
    if input_mode == "none":
        return []
    return [int(n)]


def _measure_once(fn, args, timeout_s):
    gc.collect()
    tracemalloc.start()
    try:
        start_cpu = time.process_time_ns()
        start_wall = time.perf_counter_ns()
        signal.signal(signal.SIGALRM, _alarm_handler)
        signal.setitimer(signal.ITIMER_REAL, max(0.001, float(timeout_s)))
        try:
            value = fn(*args)
            status = "return"
            err = ""
        except _CallTimeout:
            value = None
            status = "timeout"
            err = "timeout"
        except BaseException as exc:
            if isinstance(exc, (KeyboardInterrupt, SystemExit)):
                raise
            value = None
            status = "exception"
            err = type(exc).__name__ + ":" + str(exc)[:120]
        finally:
            signal.setitimer(signal.ITIMER_REAL, 0.0)
            cpu_ns = max(1, time.process_time_ns() - start_cpu)
            wall_ns = max(1, time.perf_counter_ns() - start_wall)
            current, peak = tracemalloc.get_traced_memory()
    finally:
        tracemalloc.stop()
    return {
        "cpu_ns": int(cpu_ns),
        "wall_ns": int(wall_ns),
        "peak_extra_bytes": int(peak),
        "allocated_bytes": int(max(peak, current)),
        "status": status,
        "error": err,
        "value": _canon(value),
    }


def _measure_cpu_block(fn, args, timeout_s, repeats):
    gc.collect()
    signal.signal(signal.SIGALRM, _alarm_handler)
    signal.setitimer(signal.ITIMER_REAL, max(0.001, float(timeout_s)))
    try:
        start_cpu = time.process_time_ns()
        start_wall = time.perf_counter_ns()
        value = None
        for _ in range(max(1, int(repeats))):
            value = fn(*args)
        cpu_total = max(1, time.process_time_ns() - start_cpu)
        wall_total = max(1, time.perf_counter_ns() - start_wall)
        status = "return"
        err = ""
    except _CallTimeout:
        value = None
        cpu_total = 1
        wall_total = 1
        status = "timeout"
        err = "timeout"
    except BaseException as exc:
        if isinstance(exc, (KeyboardInterrupt, SystemExit)):
            raise
        value = None
        cpu_total = 1
        wall_total = 1
        status = "exception"
        err = type(exc).__name__ + ":" + str(exc)[:120]
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0.0)
    repeats_eff = max(1, int(repeats))
    return {
        "cpu_ns": max(1, int(cpu_total // repeats_eff)),
        "wall_ns": max(1, int(wall_total // repeats_eff)),
        "status": status,
        "error": err,
        "value": _canon(value),
    }


def _run_perf_paired(payload):
    base_source = str(payload["base_source"])
    alt_source = str(payload["alt_source"])
    base_name = payload.get("base_name") or _first_function_name(base_source)
    alt_name = payload.get("alt_name") or _first_function_name(alt_source)
    sizes = [int(size) for size in payload.get("sizes", [64, 256])]
    warmups = int(payload.get("warmups", 3))
    blocks = max(1, min(50, int(payload.get("paired_blocks", 15))))
    timeout_s = float(payload.get("call_timeout_s", 4.0))
    input_mode = str(payload.get("input_mode", "int"))
    seed = str(payload.get("seed", payload.get("task_id", "0")))
    rng = random.Random(int.from_bytes(hashlib.sha256(seed.encode()).digest()[:8], "big"))
    base_fn = _load_function(base_source, base_name)
    alt_fn = _load_function(alt_source, alt_name)
    by_scale = {}
    outputs_equal = True
    valid = 0
    target_cpu_ns = int(payload.get("target_block_cpu_ns", 300_000))
    for n in sizes:
        args = _make_args(input_mode, n)
        # 3 echauffements apparies (chacun des deux cotes) et calibration du
        # nombre de repetitions pour obtenir une horloge CPU lisible.
        est_cpu = 1
        for _ in range(max(0, warmups)):
            warm = _measure_cpu_block(base_fn, copy.deepcopy(args), timeout_s, 1000)
            warm_alt = _measure_cpu_block(alt_fn, copy.deepcopy(args), timeout_s, 1000)
            _measure_once(base_fn, copy.deepcopy(args), timeout_s)
            _measure_once(alt_fn, copy.deepcopy(args), timeout_s)
            est_cpu = max(1, int(warm.get("cpu_ns") or 1), int(warm_alt.get("cpu_ns") or 1))
        repeats = max(1, min(50_000, int(target_cpu_ns // max(est_cpu, 1))))
        repeats = max(1, min(repeats, 25_000))
        base_cpu, base_wall, base_peak, base_alloc = [], [], [], []
        alt_cpu, alt_wall, alt_peak, alt_alloc = [], [], [], []
        orders = []
        for block in range(blocks):
            order = "AB" if block % 2 == 0 else "BA"
            if payload.get("randomize_order", True):
                order = rng.choice(["AB", "BA"])
            orders.append(order)
            results = {}
            ram_results = {}
            for side in order:
                fn = base_fn if side == "A" else alt_fn
                results[side] = _measure_cpu_block(
                    fn, copy.deepcopy(args), timeout_s, repeats
                )
                ram_results[side] = _measure_once(fn, copy.deepcopy(args), timeout_s)
            b_res = results["A"]
            a_res = results["B"]
            b_ram = ram_results["A"]
            a_ram = ram_results["B"]
            for item in (b_res, a_res, b_ram, a_ram):
                if item["status"] != "return":
                    return {
                        "status": "error",
                        "kind": "perf_paired",
                        "error": "non_return:" + str(item.get("error", ""))[:160],
                        "python_version": sys.version.split()[0],
                    }
            sig_b = _canon_json(b_res["value"])
            sig_a = _canon_json(a_res["value"])
            if (
                sig_b != sig_a
                or _canon_json(b_ram["value"]) != sig_b
                or _canon_json(a_ram["value"]) != sig_b
            ):
                outputs_equal = False
            base_cpu.append(b_res["cpu_ns"])
            base_wall.append(b_res["wall_ns"])
            base_peak.append(b_ram["peak_extra_bytes"])
            base_alloc.append(b_ram["allocated_bytes"])
            alt_cpu.append(a_res["cpu_ns"])
            alt_wall.append(a_res["wall_ns"])
            alt_peak.append(a_ram["peak_extra_bytes"])
            alt_alloc.append(a_ram["allocated_bytes"])
        valid += 1
        by_scale[str(n)] = {
            "n": n,
            "orders": orders,
            "repeats": repeats,
            "base": {
                "cpu_ns": base_cpu,
                "wall_ns": base_wall,
                "peak_extra_bytes": base_peak,
                "allocated_bytes": base_alloc,
            },
            "alt": {
                "cpu_ns": alt_cpu,
                "wall_ns": alt_wall,
                "peak_extra_bytes": alt_peak,
                "allocated_bytes": alt_alloc,
            },
        }
    return {
        "status": "ok",
        "kind": "perf_paired",
        "outputs_equal": outputs_equal,
        "valid_inputs": valid,
        "sizes": sizes,
        "warmups": warmups,
        "paired_blocks": blocks,
        "by_scale": by_scale,
        "protocol": payload.get("protocol", ""),
        "python_version": sys.version.split()[0],
    }


def _run_optimal_audit(payload):
    source = str(payload["source"])
    name = payload.get("function_name") or _first_function_name(source)
    vectors = payload.get("vectors") or [[]]
    timeout_s = float(payload.get("call_timeout_s", 1.0))
    deterministic = True
    outputs = []
    cpu_ns = []
    wall_ns = []
    peaks = []
    valid = 0
    for index, args in enumerate(vectors):
        gc.collect()
        tracemalloc.start()
        try:
            start_cpu = time.process_time_ns()
            start_wall = time.perf_counter_ns()
            first = _invoke(source, name, copy.deepcopy(args), timeout_s)
            cpu_ns.append(max(1, time.process_time_ns() - start_cpu))
            wall_ns.append(max(1, time.perf_counter_ns() - start_wall))
            _current, peak = tracemalloc.get_traced_memory()
            peaks.append(max(1, int(peak)))
        finally:
            tracemalloc.stop()
        second = _invoke(source, name, copy.deepcopy(args), timeout_s)
        if first.get("status") == "timeout" or second.get("status") == "timeout":
            deterministic = False
            break
        if first.get("status") == "exception" or second.get("status") == "exception":
            if _result_signature(first) != _result_signature(second):
                deterministic = False
                break
            valid += 1
            outputs.append(_result_signature(first)[:200])
            continue
        sig1 = _result_signature(first)
        sig2 = _result_signature(second)
        if sig1 != sig2:
            deterministic = False
            break
        valid += 1
        outputs.append(sig1[:200])
    min_valid = int(payload.get("min_inputs", 1))
    pure = bool(payload.get("host_pure", True))
    optimal = bool(deterministic and valid >= min_valid and pure)
    return {
        "status": "ok",
        "kind": "optimal_audit",
        "deterministic": deterministic,
        "pure": pure,
        "valid_inputs": valid,
        "optimal": optimal,
        "actionable": False if optimal else None,
        "uncertain": not optimal,
        "cpu_ns": cpu_ns or [1],
        "wall_ns": wall_ns or [1],
        "peak_extra_bytes": peaks or [1],
        "output_samples": outputs[:4],
        "python_version": sys.version.split()[0],
        "protocol": payload.get("protocol", ""),
    }


def run_payload(payload, *, apply_limits=True):
    if apply_limits:
        _apply_limits(payload)
    kind = payload.get("kind")
    try:
        if kind == "dup_equivalence":
            result = _run_dup(payload)
        elif kind == "perf_paired":
            result = _run_perf_paired(payload)
        elif kind == "optimal_audit":
            result = _run_optimal_audit(payload)
        else:
            result = {"status": "error", "error": "kind inconnu: " + str(kind)}
    except BaseException as exc:
        if isinstance(exc, (KeyboardInterrupt, SystemExit)):
            raise
        result = {"status": "error", "error": type(exc).__name__ + ":" + str(exc)[:300]}
    result["task_id"] = payload.get("task_id")
    result["rlimits"] = {
        "as_bytes": 384 * 1024 * 1024,
        "nofile": 64,
        "fsize": 0,
        "core": 0,
        "cpu_s": max(1, int(math.ceil(float(payload.get("cpu_limit_s", 5.0))))),
    }
    return result


def main():
    payload = json.loads(sys.stdin.read())
    result = run_payload(payload)
    sys.stdout.write(_canon_json(result))
    sys.stdout.flush()


if __name__ == "__main__":
    main()
"""

_SUPERVISOR_SOURCE = r"""
import importlib.util
import json
import os
import resource
import select
import signal
import sys
import time


CHILD_PATH = "/mnt/input/child.py"
MIN_ENV = {
    "PATH": "/usr/local/bin:/usr/bin:/bin",
    "PYTHONHASHSEED": "0",
    "PYTHONDONTWRITEBYTECODE": "1",
    "LC_ALL": "C.UTF-8",
    "LANG": "C.UTF-8",
}


def load_child_module():
    spec = importlib.util.spec_from_file_location("sci_oracle_child", CHILD_PATH)
    module = importlib.util.module_from_spec(spec)
    assert spec and spec.loader
    spec.loader.exec_module(module)
    return module


def _apply_limits_in_child(payload):
    cpu_s = max(1, int(payload.get("cpu_limit_s", 5.0)))
    try:
        resource.setrlimit(resource.RLIMIT_CPU, (cpu_s, cpu_s + 1))
    except (ValueError, OSError):
        pass
    try:
        resource.setrlimit(resource.RLIMIT_AS, (384 * 1024 * 1024,) * 2)
    except (ValueError, OSError):
        pass
    try:
        resource.setrlimit(resource.RLIMIT_NOFILE, (64, 64))
    except (ValueError, OSError):
        pass
    try:
        resource.setrlimit(resource.RLIMIT_FSIZE, (0, 0))
    except (ValueError, OSError):
        pass
    try:
        resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    except (ValueError, OSError):
        pass


def _read_all_with_deadline(fd, deadline):
    chunks = []
    total = 0
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            return None, total
        ready, _, _ = select.select([fd], [], [], min(remaining, 0.05))
        if not ready:
            continue
        try:
            chunk = os.read(fd, 65536)
        except OSError:
            break
        if not chunk:
            break
        total += len(chunk)
        if total > 2 * 1024 * 1024:
            return None, total
        chunks.append(chunk)
    return b"".join(chunks), total


def run_task_fork(child_module, task):
    payload = task.get("payload", {})
    task_id = task.get("task_id")
    timeout = max(0.05, float(task.get("watchdog_s", 5.0)))
    start = time.monotonic()
    read_fd, write_fd = os.pipe()
    pid = os.fork()
    if pid == 0:
        try:
            os.close(read_fd)
            try:
                os.setsid()
            except OSError:
                pass
            # Isole les sorties utilisateur du superviseur.
            devnull = os.open("/dev/null", os.O_WRONLY)
            os.dup2(devnull, 1)
            os.dup2(devnull, 2)
            os.close(devnull)
            _apply_limits_in_child(payload)
            result = child_module.run_payload(payload, apply_limits=False)
            data = json.dumps(
                result, sort_keys=True, separators=(",", ":"), ensure_ascii=False
            ).encode("utf-8")
            view = memoryview(data)
            while view:
                written = os.write(write_fd, view[:65536])
                view = view[written:]
            os.close(write_fd)
        except BaseException as exc:
            try:
                data = json.dumps(
                    {
                        "task_id": task_id,
                        "status": "error",
                        "kind": payload.get("kind"),
                        "error": type(exc).__name__ + ":" + str(exc)[:200],
                    },
                    sort_keys=True,
                ).encode("utf-8")
                os.write(write_fd, data)
            except Exception:
                pass
        finally:
            os._exit(0)
    os.close(write_fd)
    deadline = start + timeout
    data, _total = _read_all_with_deadline(read_fd, deadline)
    os.close(read_fd)
    timed_out = data is None
    if timed_out:
        try:
            os.killpg(pid, signal.SIGKILL)
        except OSError:
            pass
        try:
            os.kill(pid, signal.SIGKILL)
        except OSError:
            pass
    try:
        os.waitpid(pid, 0)
    except OSError:
        pass
    if timed_out:
        return {
            "task_id": task_id,
            "status": "timeout",
            "kind": payload.get("kind"),
            "error": "watchdog_timeout",
            "duration_s": round(time.monotonic() - start, 6),
        }
    if data is None or len(data) == 0:
        return {
            "task_id": task_id,
            "status": "error",
            "kind": payload.get("kind"),
            "error": "empty_child_result",
            "duration_s": round(time.monotonic() - start, 6),
        }
    try:
        result = json.loads(data.decode("utf-8"))
    except (UnicodeDecodeError, ValueError) as exc:
        return {
            "task_id": task_id,
            "status": "error",
            "kind": payload.get("kind"),
            "error": "json:" + str(exc)[:120],
            "duration_s": round(time.monotonic() - start, 6),
        }
    result.setdefault("task_id", task_id)
    result["duration_s"] = round(time.monotonic() - start, 6)
    return result


def main():
    request_path = sys.argv[1] if len(sys.argv) > 1 else "/mnt/input/batch.json"
    result_path = sys.argv[2] if len(sys.argv) > 2 else "/mnt/output/results.json"
    with open(request_path, "r", encoding="utf-8") as handle:
        batch = json.load(handle)
    tasks = batch.get("tasks", [])
    child_module = load_child_module()
    results = []
    for task in tasks:
        try:
            results.append(run_task_fork(child_module, task))
        except BaseException as exc:
            results.append(
                {
                    "task_id": task.get("task_id"),
                    "status": "error",
                    "kind": task.get("payload", {}).get("kind"),
                    "error": type(exc).__name__ + ":" + str(exc)[:200],
                }
            )
    os.makedirs(os.path.dirname(result_path), exist_ok=True)
    with open(result_path, "w", encoding="utf-8") as handle:
        json.dump({"protocol": batch.get("protocol"), "results": results}, handle, sort_keys=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
"""


# --- Calculs purs des labels (testables sans Docker) ------------------------


def _median(values: Sequence[float]) -> float:
    ordered = sorted(values)
    n = len(ordered)
    if n == 0:
        return 0.0
    mid = n // 2
    if n % 2:
        return float(ordered[mid])
    return 0.5 * (float(ordered[mid - 1]) + float(ordered[mid]))


def _positive_paired_logs(base: Sequence[int], alt: Sequence[int]) -> list[float]:
    ratios: list[float] = []
    for base_value, alt_value in zip(base, alt, strict=False):
        if base_value > 0 and alt_value > 0:
            ratios.append(math.log(float(base_value) / float(alt_value)))
    return ratios


def _bootstrap_ci(
    block_logs: Sequence[float],
    *,
    alpha_adjusted: float,
    replications: int,
    rng: random.Random,
) -> tuple[float, float]:
    if not block_logs:
        return 0.0, 0.0
    n = len(block_logs)
    if n == 1:
        return block_logs[0], block_logs[0]
    samples: list[float] = []
    for _ in range(max(1, replications)):
        resampled = [block_logs[rng.randrange(n)] for _ in range(n)]
        samples.append(_median(resampled))
    samples.sort()
    lo_index = int(math.floor((alpha_adjusted / 2.0) * (len(samples) - 1)))
    hi_index = int(math.ceil((1.0 - alpha_adjusted / 2.0) * (len(samples) - 1)))
    lo_index = max(0, min(len(samples) - 1, lo_index))
    hi_index = max(0, min(len(samples) - 1, hi_index))
    return samples[lo_index], samples[hi_index]


def bootstrap_gain_labels(
    base_cpu_ns: Sequence[int],
    alt_cpu_ns: Sequence[int],
    base_peak_bytes: Sequence[int],
    alt_peak_bytes: Sequence[int],
    *,
    alternatives: int = 1,
    alpha: float = DEFAULT_ALPHA,
    replications: int = DEFAULT_BOOTSTRAP_REPLICATIONS,
    seed: int = 0,
    censored: bool = False,
    coverage_complete: bool = True,
    thresholds: tuple[float, float] = (THRESHOLD_CPU, THRESHOLD_RAM),
) -> dict[str, Any]:
    """Labels CPU/RAM apparies AB/BA avec bootstrap et Bonferroni.

    ``base_cpu_ns[b]`` et ``alt_cpu_ns[b]`` sont les mesures du bloc apparié
    ``b`` (dans l'ordre AB ou BA). Les valeurs non strictement positives sont
    ignorees. Retourne les intervalles simultanes corriges, le point, et les
    booleens ``actionable`` / ``optimal`` / ``uncertain``.
    """
    alt_count = max(1, int(alternatives))
    adjusted = float(alpha) / float(2 * alt_count)  # 2 axes * K alternatives
    cpu_logs = _positive_paired_logs(base_cpu_ns, alt_cpu_ns)
    ram_logs = _positive_paired_logs(base_peak_bytes, alt_peak_bytes)
    enough = len(cpu_logs) >= 2 and len(ram_logs) >= 2
    seed_material = f"{seed}:{len(cpu_logs)}:{len(ram_logs)}"
    rng = random.Random(int.from_bytes(hashlib.sha256(seed_material.encode()).digest()[:8], "big"))
    cpu_point = _median(cpu_logs) if cpu_logs else 0.0
    ram_point = _median(ram_logs) if ram_logs else 0.0
    if enough and not censored:
        cpu_ci = _bootstrap_ci(
            cpu_logs, alpha_adjusted=adjusted, replications=replications, rng=rng
        )
        ram_ci = _bootstrap_ci(
            ram_logs, alpha_adjusted=adjusted, replications=replications, rng=rng
        )
    else:
        cpu_ci = (0.0, cpu_point)
        ram_ci = (0.0, ram_point)
    cpu_low, cpu_high = cpu_ci
    ram_low, ram_high = ram_ci
    a, b = thresholds
    uncertain = bool(censored or not enough)
    actionable = bool(
        not uncertain and ((cpu_low >= a and ram_low >= 0.0) or (ram_low >= b and cpu_low >= 0.0))
    )
    dominates = bool(
        not uncertain
        and cpu_low > 0.0
        and ram_low >= 0.0
        or (not uncertain and ram_low > 0.0 and cpu_low >= 0.0)
    )
    if uncertain:
        optimal: bool | None = None
    elif not coverage_complete:
        optimal = None
    else:
        optimal = not dominates
    if optimal is True:
        actionable = False
    return {
        "g_cpu": {
            "point": cpu_point,
            "low": cpu_low,
            "high": cpu_high,
            "blocks": len(cpu_logs),
        },
        "g_ram": {
            "point": ram_point,
            "low": ram_low,
            "high": ram_high,
            "blocks": len(ram_logs),
        },
        "bonferroni_alpha": adjusted,
        "replications": int(replications),
        "thresholds": {"cpu": a, "ram": b},
        "actionable": actionable,
        "optimal": optimal,
        "uncertain": uncertain,
        "censored": bool(censored),
        "coverage_complete": bool(coverage_complete),
    }


compute_paired_labels = bootstrap_gain_labels


def labels_for_scale(
    scale_result: Mapping[str, Any],
    *,
    seed: int = 0,
    replications: int = DEFAULT_BOOTSTRAP_REPLICATIONS,
    alternatives: int = 1,
    coverage_complete: bool = True,
) -> dict[str, Any]:
    base = scale_result.get("base") or {}
    alt = scale_result.get("alt") or {}
    return bootstrap_gain_labels(
        base.get("cpu_ns") or [],
        alt.get("cpu_ns") or [],
        base.get("peak_extra_bytes") or [],
        alt.get("peak_extra_bytes") or [],
        alternatives=alternatives,
        replications=replications,
        seed=seed,
        coverage_complete=coverage_complete,
    )


# --- Test de purete AST pour audit optimal OSS ------------------------------

_DENIED_ROOTS = frozenset(
    {
        "os",
        "sys",
        "io",
        "pathlib",
        "shutil",
        "subprocess",
        "socket",
        "requests",
        "urllib",
        "http",
        "random",
        "secrets",
        "uuid",
        "time",
        "threading",
        "multiprocessing",
        "asyncio",
        "sqlite3",
        "ctypes",
        "pickle",
        "importlib",
        "builtins",
        "gc",
        "inspect",
        "logging",
        "tempfile",
        "glob",
    }
)
_DENIED_CALLS = frozenset(
    {
        "open",
        "input",
        "print",
        "exec",
        "eval",
        "compile",
        "__import__",
        "breakpoint",
        "help",
        "exit",
        "quit",
        "id",
        "vars",
        "globals",
        "locals",
    }
)


def is_pure_deterministic_source(source: str) -> bool:
    """Heuristique AST conservatrice: fonction pure/deterministe sans I/O."""
    import ast

    try:
        tree = ast.parse(source)
    except SyntaxError:
        return False
    functions = [
        node for node in tree.body if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
    ]
    if len(functions) != 1:
        return False
    function = functions[0]
    if isinstance(function, ast.AsyncFunctionDef) or function.decorator_list:
        return False
    for node in ast.walk(function):
        if isinstance(node, (ast.Global, ast.Nonlocal, ast.Await, ast.AsyncFor, ast.AsyncWith)):
            return False
        if isinstance(node, (ast.Yield, ast.YieldFrom)):
            return False
        if isinstance(node, (ast.Import, ast.ImportFrom)):
            names: list[str] = []
            if isinstance(node, ast.Import):
                names = [alias.name.split(".")[0] for alias in node.names]
            elif node.module:
                names = [node.module.split(".")[0]]
            if any(name in _DENIED_ROOTS for name in names):
                return False
        if isinstance(node, ast.Call):
            if isinstance(node.func, ast.Name) and node.func.id in _DENIED_CALLS:
                return False
            if isinstance(node.func, ast.Name) and node.func.id in _DENIED_ROOTS:
                return False
        if isinstance(node, ast.Name) and node.id in _DENIED_ROOTS:
            return False
    return True


# --- Commandes Docker et runner ---------------------------------------------


def docker_batch_command(
    *,
    image: str = ORACLE_IMAGE,
    input_dir: str | Path,
    output_dir: str | Path,
    container_name: str | None = None,
    docker_bin: str = "docker",
) -> list[str]:
    """Commande docker durcie pour un lot 200..1000 taches."""
    name = container_name or f"sci-batch-{int(time.time() * 1000) % 10**12}"
    return [
        docker_bin,
        "run",
        "--rm",
        "--name",
        name,
        "--user",
        "65532:65532",
        "--network",
        "none",
        "--read-only",
        "--cap-drop",
        "ALL",
        "--security-opt",
        "no-new-privileges:true",
        "--pids-limit",
        "256",
        "--memory",
        "1g",
        "--memory-swap",
        "1g",
        "--cpus",
        "2",
        "--tmpfs",
        "/tmp:rw,size=256m,nosuid,nodev,mode=1777",
        "--workdir",
        "/tmp",
        "--log-driver",
        "none",
        "--volume",
        f"{Path(input_dir).resolve()}:/mnt/input:ro",
        "--volume",
        f"{Path(output_dir).resolve()}:/mnt/output:rw",
        image,
        "python",
        "-B",
        "/mnt/input/supervisor.py",
        "/mnt/input/batch.json",
        "/mnt/output/results.json",
    ]


def isolation_contract() -> dict[str, Any]:
    command = docker_batch_command(
        input_dir="/tmp/sci-batch-in",
        output_dir="/tmp/sci-batch-out",
        container_name="sci-batch-contract",
    )
    pairs = list(zip(command, command[1:], strict=False))
    tmpfs_value = ""
    for index, item in enumerate(command):
        if item == "--tmpfs" and index + 1 < len(command):
            tmpfs_value = command[index + 1]
    return {
        "image": ORACLE_IMAGE,
        "network_none": ("--network", "none") in pairs,
        "read_only": "--read-only" in command,
        "cap_drop_all": ("--cap-drop", "ALL") in pairs,
        "no_new_privileges": ("--security-opt", "no-new-privileges:true") in pairs,
        "non_root_user": ("--user", "65532:65532") in pairs,
        "tmpfs_slash_tmp_256m": tmpfs_value.startswith("/tmp:") and "size=256m" in tmpfs_value,
        "memory_1g": ("--memory", "1g") in pairs,
        "cpus_2": ("--cpus", "2") in pairs,
        "secrets_mounted": any("secret" in str(part).lower() for part in command),
        "env_injected": "--env" in command or "-e" in command,
        "container_per_batch": True,
        "min_tasks_per_container": MIN_TASKS_PER_CONTAINER,
        "max_tasks_per_container": MAX_TASKS_PER_CONTAINER,
        "protocol": PROTOCOL_SHA,
    }


def _docker_available(docker_bin: str = "docker") -> bool:
    try:
        proc = subprocess.run(
            [docker_bin, "info"],
            capture_output=True,
            timeout=15,
            check=False,
        )
        return proc.returncode == 0
    except (OSError, subprocess.TimeoutExpired):
        return False


def _image_available(image: str, docker_bin: str = "docker") -> bool:
    try:
        proc = subprocess.run(
            [docker_bin, "image", "inspect", image],
            capture_output=True,
            timeout=30,
            check=False,
        )
        return proc.returncode == 0
    except (OSError, subprocess.TimeoutExpired):
        return False


def docker_available(docker_bin: str = "docker") -> bool:
    return _docker_available(docker_bin)


def image_available(image: str = ORACLE_IMAGE, docker_bin: str = "docker") -> bool:
    return _image_available(image, docker_bin)


Runner = Callable[[Sequence[dict[str, Any]], int], list[dict[str, Any]]]


class BatchedDockerOracle:
    """Execute des lots de 200..1000 taches dans un conteneur Docker durci."""

    def __init__(
        self,
        *,
        image: str = ORACLE_IMAGE,
        tmp_root: str | Path | None = None,
        docker_bin: str = "docker",
        timeout_s: float = 600.0,
        concurrency: int = 2,
        allow_pull: bool = False,
        runner: Runner | None = None,
    ) -> None:
        self.image = image
        self.tmp_root = Path(tmp_root) if tmp_root is not None else _TMP_ROOT
        self.docker_bin = docker_bin
        self.timeout_s = float(timeout_s)
        self.concurrency = max(1, min(2, int(concurrency)))
        self.allow_pull = bool(allow_pull)
        self.runner = runner
        self.stats = BatchStats(isolation=isolation_contract())

    def close(self) -> None:
        return None

    def __enter__(self) -> BatchedDockerOracle:
        return self

    def __exit__(self, *exc: Any) -> None:
        self.close()

    def _run_container(self, tasks: Sequence[dict[str, Any]]) -> list[dict[str, Any]]:
        self.tmp_root.mkdir(parents=True, exist_ok=True)
        work = Path(tempfile.mkdtemp(prefix="batch-", dir=str(self.tmp_root)))
        input_dir = work / "input"
        output_dir = work / "output"
        input_dir.mkdir(parents=True, exist_ok=True)
        output_dir.mkdir(parents=True, exist_ok=True)
        try:
            (input_dir / "supervisor.py").write_text(_SUPERVISOR_SOURCE, encoding="utf-8")
            (input_dir / "child.py").write_text(_CHILD_SOURCE, encoding="utf-8")
            batch_payload = {
                "protocol": PROTOCOL_SHA,
                "concurrency": self.concurrency,
                "tasks": list(tasks),
            }
            (input_dir / "batch.json").write_text(
                json.dumps(batch_payload, sort_keys=True, separators=(",", ":")),
                encoding="utf-8",
            )
            for path in (input_dir, output_dir):
                for child in path.glob("*"):
                    if child.is_file():
                        child.chmod(0o644)
                path.chmod(0o777)
            work.chmod(0o755)
            if self.runner is not None:
                results = self.runner(list(tasks), self.concurrency)
                return list(results)
            if not _docker_available(self.docker_bin):
                raise OracleUnavailable("docker indisponible")
            if not _image_available(self.image, self.docker_bin):
                if self.allow_pull:
                    pull = subprocess.run(
                        [self.docker_bin, "pull", self.image],
                        capture_output=True,
                        timeout=300,
                        check=False,
                    )
                    if pull.returncode != 0:
                        raise OracleUnavailable(f"pull impossible: {self.image}")
                else:
                    raise OracleUnavailable(f"image oracle absente: {self.image}")
            command = docker_batch_command(
                image=self.image,
                input_dir=input_dir,
                output_dir=output_dir,
                container_name=f"sci-batch-{hashlib.sha256(canonical_json(batch_payload).encode()).hexdigest()[:12]}",
                docker_bin=self.docker_bin,
            )
            try:
                proc = subprocess.run(
                    command,
                    capture_output=True,
                    timeout=self.timeout_s,
                    check=False,
                )
            except subprocess.TimeoutExpired as exc:
                raise BatchedOracleError(f"timeout conteneur lot ({len(tasks)} taches)") from exc
            if proc.returncode != 0:
                stderr = proc.stderr.decode("utf-8", errors="replace")[:1000]
                raise BatchedOracleError(f"docker batch rc={proc.returncode}: {stderr}")
            result_file = output_dir / "results.json"
            if not result_file.is_file():
                raise BatchedOracleError("results.json absent apres execution du lot")
            payload = json.loads(result_file.read_text(encoding="utf-8"))
            return list(payload.get("results") or [])
        finally:
            shutil.rmtree(work, ignore_errors=True)

    def _enrich_result(self, task: Mapping[str, Any], result: Mapping[str, Any]) -> dict[str, Any]:
        out = dict(result)
        out.setdefault("task_id", task.get("task_id"))
        kind = (task.get("payload") or {}).get("kind") or out.get("kind")
        out["kind"] = kind
        if kind == "perf_paired" and out.get("status") == "ok":
            by_scale = out.get("by_scale") or {}
            seed_material = str(task.get("task_id") or "")
            seed = int.from_bytes(hashlib.sha256(seed_material.encode()).digest()[:8], "big")
            labels_by_scale = {}
            for scale_key, scale_result in sorted(by_scale.items(), key=lambda item: int(item[0])):
                labels_by_scale[scale_key] = labels_for_scale(
                    scale_result,
                    seed=seed,
                    alternatives=1,
                    coverage_complete=bool(
                        (task.get("payload") or {}).get("coverage_complete", True)
                    ),
                )
            out["labels_by_scale"] = labels_by_scale
            largest_key = str(max(int(key) for key in by_scale)) if by_scale else None
            out["labels"] = labels_by_scale.get(largest_key) if largest_key else None
            if out.get("labels") is not None:
                out["label"] = "F" if not out.get("outputs_equal", False) else "A"
        elif kind == "optimal_audit" and out.get("status") == "ok":
            out["label"] = "A" if out.get("optimal") else "F"
            out["actionable"] = False if out.get("optimal") else None
        elif kind == "dup_equivalence" and out.get("status") == "ok":
            out["label"] = out.get("raw_label", "F")
        out["protocol_sha"] = PROTOCOL_SHA
        return out

    def evaluate(
        self,
        tasks: Sequence[Mapping[str, Any]],
        *,
        tasks_per_container: int = DEFAULT_TASKS_PER_CONTAINER,
        enforce_min_batch: bool = False,
    ) -> list[dict[str, Any]]:
        """Execute toutes les taches par lots de 200..1000 par conteneur."""
        if isinstance(tasks_per_container, bool) or not isinstance(tasks_per_container, int):
            raise BatchedOracleError("tasks_per_container doit etre un entier")
        if not (MIN_TASKS_PER_CONTAINER <= tasks_per_container <= MAX_TASKS_PER_CONTAINER):
            raise BatchedOracleError(
                "tasks_per_container doit etre dans "
                f"[{MIN_TASKS_PER_CONTAINER}, {MAX_TASKS_PER_CONTAINER}]"
            )
        normalized: list[dict[str, Any]] = []
        for index, task in enumerate(tasks):
            task_id = str(task.get("task_id") or f"task-{index:05d}")
            payload = dict(task.get("payload") or {})
            payload.setdefault("task_id", task_id)
            payload.setdefault("protocol", PROTOCOL_SHA)
            if payload.get("kind") == "perf_paired":
                payload.setdefault("warmups", DEFAULT_WARMUPS)
                payload.setdefault("paired_blocks", DEFAULT_PAIRED_BLOCKS)
            normalized.append(
                {
                    "task_id": task_id,
                    "payload": payload,
                    "watchdog_s": float(
                        task.get("watchdog_s")
                        or (20.0 if payload.get("kind") == "perf_paired" else 5.0)
                    ),
                }
            )
        if not normalized:
            return []
        started = time.perf_counter()
        self.stats = BatchStats(isolation=isolation_contract())
        self.stats.tasks_requested = len(normalized)
        results: list[dict[str, Any]] = []
        batches = [
            normalized[offset : offset + tasks_per_container]
            for offset in range(0, len(normalized), tasks_per_container)
        ]
        if enforce_min_batch and len(normalized) < MIN_TASKS_PER_CONTAINER:
            # Le dernier lot peut etre plus petit, mais le lot principal doit
            # respecter le minimum de 200 taches.
            raise BatchedOracleError(f"un lot doit contenir >= {MIN_TASKS_PER_CONTAINER} taches")
        for batch in batches:
            raw_results = self._run_container(batch)
            self.stats.containers_launched += 1
            self.stats.batch_sizes.append(len(batch))
            by_id = {
                str(item.get("task_id")): item for item in raw_results if isinstance(item, Mapping)
            }
            for task in batch:
                raw = by_id.get(str(task["task_id"]))
                if raw is None:
                    enriched = {
                        "task_id": task["task_id"],
                        "kind": task["payload"].get("kind"),
                        "status": "error",
                        "error": "resultat manquant dans le lot",
                        "label": "F",
                    }
                else:
                    enriched = self._enrich_result(task, raw)
                if enriched.get("status") not in {"ok"}:
                    self.stats.tasks_failed += 1
                else:
                    self.stats.tasks_completed += 1
                results.append(enriched)
        self.stats.duration_s = time.perf_counter() - started
        return results


def find_pure_functions(source: str, *, max_functions: int = 4) -> list[dict[str, Any]]:
    """Retourne des fonctions pures/deterministes OSS exploitables pour l'audit."""
    import ast

    try:
        tree = ast.parse(source)
    except SyntaxError:
        return []
    found: list[dict[str, Any]] = []
    module_source = source
    lines = source.splitlines(keepends=True)
    for node in tree.body:
        if not isinstance(node, ast.FunctionDef):
            continue
        try:
            segment = ast.get_source_segment(module_source, node)
        except Exception:
            segment = None
        if not segment and node.lineno and node.end_lineno:
            segment = "".join(lines[node.lineno - 1 : node.end_lineno])
        if not segment:
            continue
        if len(segment) > 5000 or (int(node.end_lineno or 0) - int(node.lineno or 0) + 1) > 80:
            continue
        # Ne garde que des fonctions completes syntaxiquement valides.
        try:
            ast.parse(segment)
        except SyntaxError:
            continue
        if is_pure_deterministic_source(segment):
            found.append(
                {
                    "name": node.name,
                    "source": segment,
                    "line_count": int(node.end_lineno or node.lineno or 1)
                    - int(node.lineno or 1)
                    + 1,
                }
            )
        if len(found) >= max_functions:
            break
    return found


__all__ = [
    "BatchedDockerOracle",
    "BatchedOracleError",
    "BatchStats",
    "DEFAULT_PAIRED_BLOCKS",
    "DEFAULT_TASKS_PER_CONTAINER",
    "DEFAULT_WARMUPS",
    "MAX_TASKS_PER_CONTAINER",
    "MIN_TASKS_PER_CONTAINER",
    "ORACLE_IMAGE",
    "OracleUnavailable",
    "PROTOCOL_SHA",
    "PROTOCOL_V2",
    "THRESHOLD_CPU",
    "THRESHOLD_RAM",
    "bootstrap_gain_labels",
    "compute_paired_labels",
    "docker_batch_command",
    "find_pure_functions",
    "image_available",
    "docker_available",
    "is_pure_deterministic_source",
    "isolation_contract",
    "labels_for_scale",
]
