"""Oracle Docker par lots (parite exacte avec ``oracle.py``, ~5-10x plus rapide).

Un conteneur ephemere durci traite un lot homogene de 24-32 cotes semantiques
ou 16-24 mesures de cout. A l'interieur, un superviseur lance pour CHAQUE cas
un sous-processus Python tout neuf avec environnement minimal, descripteurs
fermes et RLIMIT stricts (AS=192 Mio, CPU=5/20 s, NOFILE=32, CORE/FSIZE=0).
Aucune fuite memoire, RSS ni module global d'un cas ne contamine le suivant.

Le cache SHA-256 par cote est deterministe et n'enregistre jamais une erreur,
un timeout ou un code instable. Les etiquettes ``raw_label`` restent
strictement compatibles avec ``oracle.py`` tandis que ``label`` applique la
taxonomie stricte Phase 3 (A/B/C/D/E/F).
"""

from __future__ import annotations

import ast
import contextlib
import hashlib
import json
import math
import os
import shutil
import sqlite3
import tempfile
import threading
import time
from collections.abc import Mapping, Sequence
from concurrent.futures import ThreadPoolExecutor
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any

from sci_data.oracle import (
    DEFAULT_SIZES,
    ORACLE_IMAGE,
    ImageStatus,
    OracleError,
    SandboxOracle,
    _canonical_hash,
    _compare_results,
    _sandbox_trace_fields,
    compute_cost_truth,
    ensure_oracle_image,
    evaluate_cost_pair,
    evaluate_semantic_pair,
    function_name_from_source,
    generate_input_vectors,
)
from sci_data.sandbox import SandboxSpec, run_sandbox

ORACLE_VERSION = "batch_oracle/1.0"
SEMANTIC_BATCH_MIN = 24
SEMANTIC_BATCH_MAX = 32
COST_BATCH_MIN = 16
COST_BATCH_MAX = 24
DEFAULT_SEMANTIC_BATCH_SIZE = 28
DEFAULT_COST_BATCH_SIZE = 20
CHILD_MAX_OUTPUT_BYTES = 1024 * 1024
RLIMIT_AS_BYTES = 192 * 1024 * 1024
RLIMIT_NOFILE = 32
SEMANTIC_CPU_LIMIT_S = 5
COST_CPU_LIMIT_S = 20
SEMANTIC_WATCHDOG_S = 5.0
COST_WATCHDOG_S = 20.0
DEFAULT_CALL_TIMEOUT_S = 1.0
_BATCH_TMP_ROOT = Path(os.environ.get("SCI_ORACLE_TMP", "/tmp/opencode"))

_SUPERVISOR_SOURCE = r'''
import json
import os
import selectors
import signal
import shutil
import subprocess
import sys
import time

MAX_OUTPUT = 1024 * 1024
REQUEST_PATH = "/mnt/input/batch.json"
CHILD_PATH = "/mnt/input/child.py"
WORK_DIR = "/work"
MIN_ENV = {
    "PATH": "/usr/local/bin:/usr/bin:/bin",
    "PYTHONHASHSEED": "0",
    "PYTHONDONTWRITEBYTECODE": "1",
    "LC_ALL": "C.UTF-8",
    "LANG": "C.UTF-8",
}


def clean_work():
    try:
        entries = os.listdir(WORK_DIR)
    except OSError:
        return
    for name in entries:
        path = os.path.join(WORK_DIR, name)
        try:
            if os.path.isdir(path) and not os.path.islink(path):
                shutil.rmtree(path, ignore_errors=True)
            else:
                os.unlink(path)
        except OSError:
            pass


def run_case(case):
    payload = json.dumps(
        case["request"], sort_keys=True, separators=(",", ":"), ensure_ascii=False
    ).encode("utf-8")
    timeout = max(0.05, float(case.get("watchdog_s", 5.0)))
    start = time.monotonic()
    deadline = start + timeout
    clean_work()
    try:
        proc = subprocess.Popen(
            [sys.executable, "-B", CHILD_PATH],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            env=dict(MIN_ENV),
            cwd=WORK_DIR,
            close_fds=True,
            start_new_session=True,
        )
    except OSError as exc:
        clean_work()
        return {
            "status": "harness_error",
            "error": "spawn: " + str(exc)[:300],
            "duration_s": round(time.monotonic() - start, 6),
        }
    selector = selectors.DefaultSelector()
    buffers = {"stdin": memoryview(payload), "stdout": bytearray(), "stderr": bytearray()}
    totals = {"stdout": 0, "stderr": 0}
    limits = {"stdout": MAX_OUTPUT, "stderr": MAX_OUTPUT}
    streams = {"stdout": proc.stdout, "stderr": proc.stderr}
    if proc.stdin is not None:
        os.set_blocking(proc.stdin.fileno(), False)
        selector.register(proc.stdin, selectors.EVENT_WRITE, "stdin")
    for name, stream in streams.items():
        if stream is not None:
            os.set_blocking(stream.fileno(), False)
            selector.register(stream, selectors.EVENT_READ, name)
    timed_out = False
    output_exceeded = None
    try:
        while selector.get_map():
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                timed_out = True
                break
            events = selector.select(min(remaining, 0.05))
            if proc.poll() is not None:
                for key in list(selector.get_map().values()):
                    if key.data == "stdin":
                        selector.unregister(key.fileobj)
                        try:
                            key.fileobj.close()
                        except OSError:
                            pass
            for key, _mask in events:
                name = key.data
                if name == "stdin":
                    view = buffers["stdin"]
                    try:
                        written = os.write(key.fileobj.fileno(), view[:65536])
                    except (BlockingIOError, InterruptedError):
                        continue
                    except OSError:
                        selector.unregister(key.fileobj)
                        continue
                    if written >= len(view):
                        selector.unregister(key.fileobj)
                        try:
                            key.fileobj.close()
                        except OSError:
                            pass
                    else:
                        buffers["stdin"] = view[written:]
                    continue
                try:
                    chunk = os.read(key.fileobj.fileno(), 65536)
                except (BlockingIOError, InterruptedError):
                    continue
                except OSError:
                    chunk = b""
                if not chunk:
                    selector.unregister(key.fileobj)
                    try:
                        key.fileobj.close()
                    except OSError:
                        pass
                    continue
                totals[name] += len(chunk)
                if len(buffers[name]) < limits[name]:
                    room = limits[name] - len(buffers[name])
                    buffers[name].extend(chunk[:room])
                if totals[name] > limits[name]:
                    output_exceeded = name
                    break
            if output_exceeded is not None:
                break
            if proc.poll() is not None and not selector.get_map():
                break
        if timed_out or output_exceeded is not None:
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except OSError:
                pass
            try:
                proc.kill()
            except OSError:
                pass
            try:
                proc.wait(timeout=2.0)
            except subprocess.TimeoutExpired:
                pass
            if timed_out:
                return {
                    "status": "timeout",
                    "error": "watchdog timeout",
                    "duration_s": round(time.monotonic() - start, 6),
                }
            return {
                "status": "output_limit",
                "error": "sortie " + str(output_exceeded) + " > 1 Mio",
                "duration_s": round(time.monotonic() - start, 6),
            }
        try:
            proc.wait(timeout=1.0)
        except subprocess.TimeoutExpired:
            pass
        returncode = proc.returncode
    finally:
        selector.close()
        for stream in (proc.stdin, proc.stdout, proc.stderr):
            if stream is not None:
                try:
                    stream.close()
                except OSError:
                    pass
        clean_work()
    duration = round(time.monotonic() - start, 6)
    if returncode != 0:
        stderr_text = bytes(buffers["stderr"]).decode("utf-8", errors="replace")[:400]
        status = "resource_limit" if returncode in (-24, -9, -11) else "child_error"
        return {
            "status": status,
            "error": "child returncode " + str(returncode) + ": " + stderr_text,
            "returncode": returncode,
            "duration_s": duration,
        }
    try:
        parsed = json.loads(bytes(buffers["stdout"]).decode("utf-8"))
    except (UnicodeDecodeError, ValueError) as exc:
        return {
            "status": "protocol_error",
            "error": "JSON enfant invalide: " + str(exc)[:200],
            "returncode": returncode,
            "duration_s": duration,
        }
    if not isinstance(parsed, dict):
        return {
            "status": "protocol_error",
            "error": "reponse enfant non objet",
            "returncode": returncode,
            "duration_s": duration,
        }
    parsed["duration_s"] = duration
    parsed["returncode"] = returncode
    return parsed


def main():
    with open(REQUEST_PATH, encoding="utf-8") as handle:
        batch = json.load(handle)
    results = []
    for case in batch.get("cases", []):
        results.append({"id": case.get("id"), "result": run_case(case)})
    sys.__stdout__.write(
        json.dumps({"status": "ok", "results": results}, sort_keys=True, separators=(",", ":"))
    )
    sys.__stdout__.flush()


if __name__ == "__main__":
    main()
'''

_CHILD_SOURCE = r'''
import contextlib
import copy
import gc
import io
import json
import math
import os
import re
import resource
import signal
import sys
import time
import tracemalloc


def _apply_limits(limits):
    try:
        as_limit = int(limits["as_bytes"])
        resource.setrlimit(resource.RLIMIT_AS, (as_limit, as_limit))
    except (ValueError, OSError):
        pass
    try:
        cpu = int(limits["cpu_s"])
        resource.setrlimit(resource.RLIMIT_CPU, (cpu, cpu))
    except (ValueError, OSError):
        pass
    try:
        nofile = int(limits["nofile"])
        resource.setrlimit(resource.RLIMIT_NOFILE, (nofile, nofile))
    except (ValueError, OSError):
        pass
    try:
        resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
        resource.setrlimit(resource.RLIMIT_FSIZE, (0, 0))
    except (ValueError, OSError):
        pass


class _CallTimeout(Exception):
    pass


def _alarm_handler(signum, frame):
    raise _CallTimeout("sandbox call timeout")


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


def _invoke(source, function_name, args, timeout_s):
    before = _canon_json(_canon(args))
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
            "args_before": before,
            "elapsed_s": 0.0,
        }
    except _CallTimeout:
        return {
            "status": "timeout",
            "stdout": _norm_text(out.getvalue()),
            "stderr": _norm_text(err.getvalue()),
            "args_after": _canon_json(_canon(args)),
            "args_before": before,
        }
    except MemoryError:
        return {
            "status": "memory_limit",
            "stdout": _norm_text(out.getvalue()),
            "stderr": _norm_text(err.getvalue()),
            "args_after": _canon_json(_canon(args)),
            "args_before": before,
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
            "args_before": before,
        }
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0.0)


def _run_call(payload):
    source = payload["source"]
    function_name = payload["function_name"]
    vectors = payload["vectors"]
    timeout_s = float(payload["call_timeout_s"])
    results = []
    for args in vectors:
        copied = copy.deepcopy(args)
        results.append(_invoke(source, function_name, copied, timeout_s))
    return {
        "status": "ok",
        "python_version": sys.version.split()[0],
        "results": results,
    }


def _measure_time(source, function_name, n, target_seconds=0.04):
    fn = _load_function(source, function_name)

    def run_batch(repeats):
        gc.collect()
        start_cpu = time.process_time()
        start_wall = time.perf_counter()
        value = None
        for _ in range(repeats):
            value = fn(n)
        cpu = (time.process_time() - start_cpu) / repeats
        wall = (time.perf_counter() - start_wall) / repeats
        return cpu, wall, value

    cpu0, wall0, value = run_batch(1)
    unit = max(cpu0, wall0, 1e-8)
    repeats = min(20000, max(3, int(target_seconds / unit)))
    trials = []
    for _ in range(3):
        cpu, wall, value = run_batch(repeats)
        trials.append((cpu, wall))
    best = min(trials, key=lambda pair: pair[0])
    return {
        "cpu_s": best[0],
        "wall_s": best[1],
        "repeats": repeats,
        "value": value,
    }


def _measure_memory(source, function_name, n):
    fn = _load_function(source, function_name)
    gc.collect()
    tracemalloc.start()
    try:
        value = fn(n)
        current, peak = tracemalloc.get_traced_memory()
    finally:
        tracemalloc.stop()
    cumulative = int(peak + max(0, current))
    rss_kb = int(resource.getrusage(resource.RUSAGE_SELF).ru_maxrss)
    return {
        "peak_bytes": int(peak),
        "current_bytes": int(current),
        "cumulative_bytes": cumulative,
        "rss_peak_kb": rss_kb,
        "value": value,
    }


def _run_cost(payload):
    source = payload["source"]
    function_name = payload["function_name"]
    sizes = [int(size) for size in payload["sizes"]]
    measurements = {}
    outputs = {}
    for n in sizes:
        timed = _measure_time(source, function_name, n)
        mem = _measure_memory(source, function_name, n)
        measurements[str(n)] = {
            "n": n,
            "cpu_s": timed["cpu_s"],
            "wall_s": timed["wall_s"],
            "repeats": timed["repeats"],
            "peak_bytes": mem["peak_bytes"],
            "current_bytes": mem["current_bytes"],
            "cumulative_bytes": mem["cumulative_bytes"],
            "rss_peak_kb": mem["rss_peak_kb"],
        }
        outputs[str(n)] = _canon_json(_canon(timed["value"]))
        if _canon_json(_canon(timed["value"])) != _canon_json(_canon(mem["value"])):
            return {
                "status": "error",
                "error": "sortie non deterministe entre mesure temps et memoire",
                "python_version": sys.version.split()[0],
            }
    return {
        "status": "ok",
        "python_version": sys.version.split()[0],
        "measurements": measurements,
        "outputs": outputs,
    }


def _json_restore(value):
    if isinstance(value, dict):
        if set(value.keys()) == {"__poc_set__"}:
            return set(_json_restore(item) for item in value["__poc_set__"])
        if set(value.keys()) == {"__poc_frozenset__"}:
            return frozenset(_json_restore(item) for item in value["__poc_frozenset__"])
        if set(value.keys()) == {"__poc_tuple__"}:
            return tuple(_json_restore(item) for item in value["__poc_tuple__"])
        return {key: _json_restore(item) for key, item in value.items()}
    if isinstance(value, list):
        return [_json_restore(item) for item in value]
    return value


def main():
    try:
        payload = _json_restore(json.load(sys.stdin))
    except (ValueError, OSError) as exc:
        sys.__stdout__.write(json.dumps({"status": "error", "error": "payload: " + str(exc)}))
        return
    _apply_limits(payload.get("limits", {}))
    mode = payload.get("mode")
    try:
        if mode == "call":
            response = _run_call(payload)
        elif mode == "cost":
            response = _run_cost(payload)
        else:
            response = {"status": "error", "error": "mode inconnu: " + str(mode)}
    except BaseException as exc:
        response = {
            "status": "error",
            "error": _norm_text(type(exc).__name__ + ": " + str(exc), 1500),
            "python_version": sys.version.split()[0],
        }
    sys.__stdout__.write(json.dumps(response, sort_keys=True, separators=(",", ":")))
    sys.__stdout__.flush()


if __name__ == "__main__":
    main()
'''


class BatchOracleError(OracleError):
    """Erreur de configuration ou de protocole du lot oracle."""


@dataclass(frozen=True)
class SemanticPairRequest:
    pair_id: str
    left_source: str
    right_source: str
    left_name: str | None = None
    right_name: str | None = None
    vectors: list[list[Any]] | None = None
    timeout_s: float = SEMANTIC_WATCHDOG_S
    call_timeout_s: float = DEFAULT_CALL_TIMEOUT_S

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


@dataclass(frozen=True)
class CostPairRequest:
    pair_id: str
    reference_source: str
    candidate_source: str
    reference_name: str | None = None
    candidate_name: str | None = None
    sizes: tuple[int, ...] = DEFAULT_SIZES
    timeout_s: float = COST_WATCHDOG_S

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


@dataclass
class BatchStats:
    containers_launched: int = 0
    sides_requested: int = 0
    sides_executed: int = 0
    cache_hits: int = 0
    cache_writes: int = 0
    cache_skipped_errors: int = 0
    batches_run: int = 0
    replayed_sides: int = 0
    duration_s: float = 0.0
    batch_durations_s: list[float] = field(default_factory=list)

    def to_dict(self) -> dict[str, Any]:
        return {
            "containers_launched": self.containers_launched,
            "sides_requested": self.sides_requested,
            "sides_executed": self.sides_executed,
            "cache_hits": self.cache_hits,
            "cache_writes": self.cache_writes,
            "cache_skipped_errors": self.cache_skipped_errors,
            "batches_run": self.batches_run,
            "replayed_sides": self.replayed_sides,
            "duration_s": round(self.duration_s, 6),
            "mean_batch_duration_s": (
                round(sum(self.batch_durations_s) / len(self.batch_durations_s), 6)
                if self.batch_durations_s
                else 0.0
            ),
        }


class _SideCache:
    """Cache SQLite sur disque, sur par identifiant SHA-256 de cote."""

    def __init__(self, path: Path | None) -> None:
        self.path = path
        self._lock = threading.Lock()
        self._conn: sqlite3.Connection | None = None
        if self.path is not None:
            self.path.parent.mkdir(parents=True, exist_ok=True)
            conn = self._connection()
            with self._lock:
                conn.execute("PRAGMA journal_mode=WAL")
                conn.execute(
                    """
                    CREATE TABLE IF NOT EXISTS side_cache (
                        cache_key TEXT PRIMARY KEY,
                        kind TEXT NOT NULL,
                        payload TEXT NOT NULL,
                        created_at REAL NOT NULL
                    )
                    """
                )
                conn.commit()

    def _connection(self) -> sqlite3.Connection:
        if self._conn is None:
            if self.path is None:
                raise BatchOracleError("cache desactive")
            self._conn = sqlite3.connect(
                self.path, timeout=30.0, check_same_thread=False, isolation_level=None
            )
            self._conn.execute("PRAGMA busy_timeout=30000")
            self._conn.execute("PRAGMA synchronous=NORMAL")
        return self._conn

    def get(self, key: str) -> dict[str, Any] | None:
        if self.path is None:
            return None
        try:
            with self._lock:
                row = self._connection().execute(
                    "SELECT payload FROM side_cache WHERE cache_key = ?", (key,)
                ).fetchone()
        except sqlite3.Error:
            return None
        if row is None:
            return None
        try:
            payload = json.loads(row[0])
        except (TypeError, ValueError):
            return None
        return payload if isinstance(payload, dict) else None

    def put(self, key: str, kind: str, payload: Mapping[str, Any]) -> None:
        if self.path is None:
            return
        text = json.dumps(payload, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
        try:
            with self._lock:
                conn = self._connection()
                conn.execute(
                    """
                    INSERT INTO side_cache (cache_key, kind, payload, created_at)
                    VALUES (?, ?, ?, ?)
                    ON CONFLICT(cache_key) DO UPDATE SET payload = excluded.payload,
                        created_at = excluded.created_at
                    """,
                    (key, kind, text, time.time()),
                )
        except sqlite3.Error:
            return

    def close(self) -> None:
        with self._lock:
            if self._conn is not None:
                with contextlib.suppress(sqlite3.Error):
                    self._conn.close()
                self._conn = None


def _json_safe(value: Any) -> Any:
    if isinstance(value, dict):
        return {str(key): _json_safe(item) for key, item in value.items()}
    if isinstance(value, set):
        items = [_json_safe(item) for item in value]
        items.sort(key=lambda item: json.dumps(item, sort_keys=True, separators=(",", ":")))
        return {"__poc_set__": items}
    if isinstance(value, frozenset):
        items = [_json_safe(item) for item in value]
        items.sort(key=lambda item: json.dumps(item, sort_keys=True, separators=(",", ":")))
        return {"__poc_frozenset__": items}
    if isinstance(value, tuple):
        return {"__poc_tuple__": [_json_safe(item) for item in value]}
    if isinstance(value, list):
        return [_json_safe(item) for item in value]
    return value


def _canonical_json(value: Any) -> str:
    return json.dumps(
        _json_safe(value), sort_keys=True, separators=(",", ":"), ensure_ascii=False
    )


def side_cache_key(
    *,
    kind: str,
    source: str,
    function_name: str,
    vectors: list[list[Any]] | None = None,
    sizes: Sequence[int] | None = None,
    contract: str = "semantic_v1",
    seed: int = 0,
    image_digest: str | None = None,
    limits: Mapping[str, Any] | None = None,
    oracle_version: str = ORACLE_VERSION,
) -> str:
    """SHA-256 du tuple canonique d'un cote deterministe."""
    payload = {
        "kind": kind,
        "source": source,
        "function_name": function_name,
        "vectors": vectors,
        "sizes": list(sizes) if sizes is not None else None,
        "contract": contract,
        "seed": seed,
        "image_digest": image_digest,
        "limits": dict(limits or {}),
        "oracle_version": oracle_version,
    }
    return hashlib.sha256(_canonical_json(payload).encode("utf-8")).hexdigest()


def _limits_for(kind: str) -> dict[str, Any]:
    if kind == "semantic":
        return {
            "as_bytes": RLIMIT_AS_BYTES,
            "cpu_s": SEMANTIC_CPU_LIMIT_S,
            "nofile": RLIMIT_NOFILE,
            "watchdog_s": SEMANTIC_WATCHDOG_S,
            "call_timeout_s": DEFAULT_CALL_TIMEOUT_S,
            "max_output_bytes": CHILD_MAX_OUTPUT_BYTES,
            "memory": "256m",
            "cpus": 1.0,
            "pids_limit": 64,
            "tmpfs_mb": 32,
        }
    return {
        "as_bytes": RLIMIT_AS_BYTES,
        "cpu_s": COST_CPU_LIMIT_S,
        "nofile": RLIMIT_NOFILE,
        "watchdog_s": COST_WATCHDOG_S,
        "sizes": list(DEFAULT_SIZES),
        "target_seconds": 0.04,
        "trials": 3,
        "warmup": 1,
        "max_output_bytes": CHILD_MAX_OUTPUT_BYTES,
        "memory": "256m",
        "cpus": 1.0,
        "pids_limit": 64,
        "tmpfs_mb": 32,
    }


def _is_cacheable_semantic(result: Mapping[str, Any]) -> bool:
    if result.get("status") != "ok":
        return False
    items = result.get("results")
    if not isinstance(items, list) or not items:
        return False
    return all(
        isinstance(item, dict) and item.get("status") in {"return", "exception"}
        for item in items
    )


def _is_cacheable_cost(result: Mapping[str, Any]) -> bool:
    if result.get("status") != "ok":
        return False
    measurements = result.get("measurements")
    outputs = result.get("outputs")
    if not isinstance(measurements, dict) or not isinstance(outputs, dict):
        return False
    for key, item in measurements.items():
        if key not in outputs or not isinstance(item, dict):
            return False
        for field_name in ("cpu_s", "wall_s", "peak_bytes", "current_bytes", "cumulative_bytes"):
            value = item.get(field_name)
            if isinstance(value, bool) or not isinstance(value, (int, float)):
                return False
            if not math.isfinite(float(value)) or float(value) < 0:
                return False
    return True


def _valid_semantic_payload(result: Mapping[str, Any], vector_count: int) -> bool:
    status = result.get("status")
    if status == "ok":
        items = result.get("results")
        return isinstance(items, list) and len(items) == vector_count
    return status in {
        "timeout",
        "harness_error",
        "protocol_error",
        "child_error",
        "resource_limit",
        "output_limit",
        "error",
    }


def _valid_cost_payload(result: Mapping[str, Any], sizes: Sequence[int]) -> bool:
    status = result.get("status")
    if status == "ok":
        measurements = result.get("measurements")
        outputs = result.get("outputs")
        if not isinstance(measurements, dict) or not isinstance(outputs, dict):
            return False
        expected = {str(int(size)) for size in sizes}
        return expected <= set(measurements) and expected <= set(outputs)
    return status in {
        "timeout",
        "harness_error",
        "protocol_error",
        "child_error",
        "resource_limit",
        "output_limit",
        "error",
    }


def _contains_boundary(value: Any, depth: int = 0) -> bool:
    if depth > 4:
        return False
    if isinstance(value, bool):
        return value is False
    if value is None:
        return True
    if isinstance(value, (int, float)):
        return value <= 0
    if isinstance(value, str):
        return value == ""
    if isinstance(value, (list, tuple)):
        return len(value) == 0 or any(_contains_boundary(item, depth + 1) for item in value)
    if isinstance(value, dict):
        return len(value) == 0 or any(
            _contains_boundary(item, depth + 1) for item in value.values()
        )
    if isinstance(value, (set, frozenset)):
        return len(value) == 0
    return False


def _vector_boundary(vector: Sequence[Any]) -> bool:
    return any(_contains_boundary(item) for item in vector)


def _vector_key(vector: Any) -> str:
    return json.dumps(vector, sort_keys=True, separators=(",", ":"), default=str)


def _deterministic_ast_equal(left_source: str, right_source: str) -> bool:
    try:
        left_tree = ast.parse(left_source)
        right_tree = ast.parse(right_source)
    except SyntaxError:
        return False
    left_fn = [
        node
        for node in ast.walk(left_tree)
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
    ]
    right_fn = [
        node
        for node in ast.walk(right_tree)
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
    ]
    if len(left_fn) != 1 or len(right_fn) != 1:
        return False
    if isinstance(left_fn[0], ast.AsyncFunctionDef) or isinstance(
        right_fn[0], ast.AsyncFunctionDef
    ):
        return False
    left_body = ast.dump(left_fn[0], include_attributes=False)
    right_body = ast.dump(right_fn[0], include_attributes=False)
    return left_body == right_body


class BatchOracle:
    """Oracle a lots: un conteneur durci par lot de cotes homogenes."""

    def __init__(
        self,
        *,
        image: str = ORACLE_IMAGE,
        docker_bin: str = "docker",
        tmp_root: str | Path | None = None,
        cache_path: str | Path | None = None,
        allow_pull: bool = True,
        replay_modulus: int | None = None,
    ) -> None:
        self.image = image
        self.docker_bin = docker_bin
        self.tmp_root = Path(tmp_root) if tmp_root is not None else _BATCH_TMP_ROOT
        self.allow_pull = allow_pull
        self.cache = _SideCache(Path(cache_path) if cache_path is not None else None)
        if replay_modulus is not None and (
            isinstance(replay_modulus, bool)
            or not isinstance(replay_modulus, int)
            or replay_modulus < 1
        ):
            raise BatchOracleError("replay_modulus doit etre un entier >= 1 ou None")
        self.replay_modulus = replay_modulus
        self._image_status: ImageStatus | None = None
        self.stats = BatchStats()
        self._stats_lock = threading.Lock()

    def ensure_image(self) -> ImageStatus:
        if self._image_status is None:
            self._image_status = ensure_oracle_image(
                self.image,
                allow_pull=self.allow_pull,
                docker_bin=self.docker_bin,
            )
        return self._image_status

    def image_digest(self) -> str | None:
        try:
            return self.ensure_image().digest
        except Exception:
            return None

    def close(self) -> None:
        self.cache.close()

    def _bump(self, **increments: Any) -> None:
        with self._stats_lock:
            for key, value in increments.items():
                current = getattr(self.stats, key)
                if isinstance(value, list):
                    current.extend(value)
                else:
                    setattr(self.stats, key, current + value)

    def _run_container_batch(
        self, cases: Sequence[dict[str, Any]], *, timeout_s: float
    ) -> dict[str, dict[str, Any]]:
        self.ensure_image()
        self.tmp_root.mkdir(parents=True, exist_ok=True)
        with contextlib.suppress(OSError):
            os.chmod(self.tmp_root, 0o755)
        temp_dir = Path(tempfile.mkdtemp(prefix="batch-oracle-", dir=self.tmp_root))
        try:
            os.chmod(temp_dir, 0o755)
            supervisor = temp_dir / "supervisor.py"
            child = temp_dir / "child.py"
            batch_file = temp_dir / "batch.json"
            supervisor.write_text(_SUPERVISOR_SOURCE, encoding="utf-8")
            child.write_text(_CHILD_SOURCE, encoding="utf-8")
            batch_file.write_text(
                json.dumps(
                    _json_safe({"cases": list(cases)}),
                    sort_keys=True,
                    separators=(",", ":"),
                ),
                encoding="utf-8",
            )
            for path in (supervisor, child, batch_file):
                os.chmod(path, 0o644)
            spec = SandboxSpec(
                image=self.image,
                command=("python", "-B", "/mnt/input/supervisor.py"),
                ro_mounts=((str(temp_dir), "/mnt/input"),),
                timeout_s=timeout_s,
                max_output_bytes=CHILD_MAX_OUTPUT_BYTES,
                memory="256m",
                cpus=1.0,
                pids_limit=64,
                tmpfs_size_mb=32,
            )
            result = run_sandbox(spec, docker_bin=self.docker_bin)
        finally:
            shutil.rmtree(temp_dir, ignore_errors=True)
        self._bump(
            containers_launched=1,
            batches_run=1,
            batch_durations_s=[result.duration_s],
        )
        if result.timed_out:
            return {
                str(case["id"]): {
                    "status": "timeout",
                    "error": "timeout conteneur lot",
                    "duration_s": result.duration_s,
                }
                for case in cases
            }
        if result.returncode != 0:
            error = result.stderr.decode("utf-8", errors="replace")[:400]
            return {
                str(case["id"]): {
                    "status": "harness_error",
                    "error": f"conteneur returncode={result.returncode}: {error}",
                    "duration_s": result.duration_s,
                }
                for case in cases
            }
        try:
            parsed = json.loads(result.stdout.decode("utf-8"))
        except (UnicodeDecodeError, ValueError) as exc:
            return {
                str(case["id"]): {
                    "status": "harness_error",
                    "error": f"sortie lot JSON invalide: {exc}",
                    "duration_s": result.duration_s,
                }
                for case in cases
            }
        if not isinstance(parsed, dict) or not isinstance(parsed.get("results"), list):
            return {
                str(case["id"]): {
                    "status": "harness_error",
                    "error": "reponse lot mal formee",
                    "duration_s": result.duration_s,
                }
                for case in cases
            }
        mapped: dict[str, dict[str, Any]] = {}
        container_name = result.container_name
        for entry in parsed["results"]:
            if not isinstance(entry, dict):
                continue
            case_id = str(entry.get("id"))
            payload = entry.get("result")
            if not isinstance(payload, dict):
                payload = {"status": "protocol_error", "error": "resultat enfant non objet"}
            payload = dict(payload)
            payload["container_name"] = container_name
            payload["container_duration_s"] = round(result.duration_s, 6)
            mapped[case_id] = payload
        for case in cases:
            mapped.setdefault(
                str(case["id"]),
                {
                    "status": "protocol_error",
                    "error": "cas absent de la reponse lot",
                    "container_name": container_name,
                },
            )
        return mapped

    def _execute_sides(
        self,
        side_specs: Sequence[dict[str, Any]],
        *,
        kind: str,
        workers: int,
        use_cache: bool,
        batch_size: int | None = None,
    ) -> dict[str, dict[str, Any]]:
        """Execute/deduplique des cotes homogenes et retourne {side_id: result}."""
        if kind == "semantic":
            batch_size = batch_size or DEFAULT_SEMANTIC_BATCH_SIZE
            if not SEMANTIC_BATCH_MIN <= batch_size <= SEMANTIC_BATCH_MAX:
                raise BatchOracleError(
                    f"batch_size semantique dans [{SEMANTIC_BATCH_MIN}, {SEMANTIC_BATCH_MAX}]"
                )
            contract = "semantic_v1"
            default_limits = _limits_for("semantic")
            watchdog_default = SEMANTIC_WATCHDOG_S
        else:
            batch_size = batch_size or DEFAULT_COST_BATCH_SIZE
            if not COST_BATCH_MIN <= batch_size <= COST_BATCH_MAX:
                raise BatchOracleError(
                    f"batch_size cout dans [{COST_BATCH_MIN}, {COST_BATCH_MAX}]"
                )
            contract = "cost_multi_n_v1"
            default_limits = _limits_for("cost")
            watchdog_default = COST_WATCHDOG_S
        image_digest = self.image_digest()
        results: dict[str, dict[str, Any]] = {}
        pending_by_key: dict[str, dict[str, Any]] = {}
        key_order: list[str] = []
        self._bump(sides_requested=len(side_specs))
        for spec in side_specs:
            side_id = str(spec["id"])
            vectors = spec.get("vectors")
            sizes = tuple(int(size) for size in spec.get("sizes", ()))
            limits = dict(spec.get("limits") or default_limits)
            limits["watchdog_s"] = float(spec.get("timeout_s", watchdog_default))
            if kind == "semantic":
                limits["call_timeout_s"] = float(
                    spec.get("call_timeout_s", DEFAULT_CALL_TIMEOUT_S)
                )
            key = side_cache_key(
                kind=kind,
                source=spec["source"],
                function_name=spec["function_name"],
                vectors=vectors if kind == "semantic" else None,
                sizes=sizes if kind == "cost" else None,
                contract=contract,
                seed=int(spec.get("seed", 0)),
                image_digest=image_digest,
                limits=limits,
            )
            cached = self.cache.get(key) if use_cache else None
            if cached is not None:
                valid = (
                    _is_cacheable_semantic(cached)
                    if kind == "semantic"
                    else _is_cacheable_cost(cached)
                )
                if valid:
                    results[side_id] = cached
                    self._bump(cache_hits=1)
                    continue
            if key not in pending_by_key:
                key_order.append(key)
                pending_by_key[key] = {
                    "key": key,
                    "side_ids": [side_id],
                    "spec": spec,
                    "limits": limits,
                }
            else:
                pending_by_key[key]["side_ids"].append(side_id)
        pending = [pending_by_key[key] for key in key_order]
        total_pending_sides = sum(len(item["side_ids"]) for item in pending)
        self._bump(sides_executed=total_pending_sides)
        if not pending:
            return results
        # Decoupe en lots de taille fixee (homogenes), chaque item unique = 1 cote.
        batches: list[list[dict[str, Any]]] = []
        for start in range(0, len(pending), batch_size):
            batches.append(pending[start : start + batch_size])

        def _build_cases(
            batch: list[dict[str, Any]],
        ) -> tuple[list[dict[str, Any]], dict[str, dict]]:
            cases: list[dict[str, Any]] = []
            lookup: dict[str, dict] = {}
            for item in batch:
                spec = item["spec"]
                side_id = f"side-{len(cases)}"
                limits = item["limits"]
                if kind == "semantic":
                    request = {
                        "mode": "call",
                        "source": spec["source"],
                        "function_name": spec["function_name"],
                        "vectors": spec.get("vectors"),
                        "call_timeout_s": float(
                            spec.get("call_timeout_s", DEFAULT_CALL_TIMEOUT_S)
                        ),
                        "limits": limits,
                    }
                    watchdog = float(spec.get("timeout_s", limits["watchdog_s"]))
                else:
                    request = {
                        "mode": "cost",
                        "source": spec["source"],
                        "function_name": spec["function_name"],
                        "sizes": [int(size) for size in spec.get("sizes", DEFAULT_SIZES)],
                        "limits": limits,
                    }
                    watchdog = float(spec.get("timeout_s", limits["watchdog_s"]))
                cases.append(
                    {
                        "id": side_id,
                        "request": request,
                        "watchdog_s": max(0.05, watchdog),
                    }
                )
                lookup[side_id] = item
            return cases, lookup

        def _run_one(batch: list[dict[str, Any]]) -> tuple[list[dict[str, Any]], dict]:
            cases, lookup = _build_cases(batch)
            per_side_timeout = sum(float(case["watchdog_s"]) for case in cases)
            container_timeout = max(10.0, per_side_timeout + 15.0)
            mapped = self._run_container_batch(cases, timeout_s=container_timeout)
            return batch, {lookup[cid]["key"]: payload for cid, payload in mapped.items()}

        if batches:
            max_workers = max(1, min(int(workers), len(batches)))
            with ThreadPoolExecutor(max_workers=max_workers) as pool:
                futures = [pool.submit(_run_one, batch) for batch in batches]
                for future in futures:
                    batch, mapped = future.result()
                    for item in batch:
                        key = item["key"]
                        payload = mapped.get(key)
                        if payload is None:
                            payload = {
                                "status": "harness_error",
                                "error": "resultat de lot manquant",
                            }
                        for side_id in item["side_ids"]:
                            results[side_id] = dict(payload)
                        cacheable = (
                            _is_cacheable_semantic(payload)
                            if kind == "semantic"
                            else _is_cacheable_cost(payload)
                        )
                        if cacheable:
                            if use_cache:
                                clean = {
                                    key_name: value
                                    for key_name, value in payload.items()
                                    if key_name
                                    not in {"container_name", "container_duration_s", "duration_s"}
                                }
                                self.cache.put(key, kind, clean)
                                self._bump(cache_writes=1)
                        else:
                            self._bump(cache_skipped_errors=1)
        return results

    def _semantic_side_specs(
        self,
        requests: Sequence[SemanticPairRequest],
        vectors_by_pair: Mapping[str, list[list[Any]]],
        names: Mapping[str, tuple[str, str]],
        *,
        suffix: str = "",
    ) -> list[dict[str, Any]]:
        specs: list[dict[str, Any]] = []
        for request in requests:
            left_fn, right_fn = names[request.pair_id]
            vectors = vectors_by_pair[request.pair_id]
            specs.append(
                {
                    "id": f"{request.pair_id}:left{suffix}",
                    "source": request.left_source,
                    "function_name": left_fn,
                    "vectors": vectors,
                    "call_timeout_s": request.call_timeout_s,
                    "timeout_s": request.timeout_s,
                }
            )
            specs.append(
                {
                    "id": f"{request.pair_id}:right{suffix}",
                    "source": request.right_source,
                    "function_name": right_fn,
                    "vectors": vectors,
                    "call_timeout_s": request.call_timeout_s,
                    "timeout_s": request.timeout_s,
                }
            )
        return specs

    def _prepare_semantic_request(
        self, request: SemanticPairRequest
    ) -> tuple[dict[str, Any] | None, tuple[str, str] | None, list[list[Any]]]:
        """Retourne (resultat F immediat ou None, noms, vecteurs)."""
        try:
            left_fn = function_name_from_source(request.left_source, request.left_name)
            right_fn = function_name_from_source(request.right_source, request.right_name)
        except OracleError as exc:
            return (
                {
                    "case_id": request.pair_id,
                    "axis": "semantic",
                    "raw_label": "F",
                    "label": "F",
                    "reason": f"fonction introuvable: {exc}",
                    "trace": {},
                    "comparisons": [],
                    "valid_inputs": 0,
                    "boundary_hit": False,
                },
                None,
                [],
            )
        if request.vectors is None:
            vectors = generate_input_vectors(request.left_source, left_fn)
            right_vectors = generate_input_vectors(request.right_source, right_fn)
            if right_vectors and json.dumps(
                vectors, sort_keys=True, default=str
            ) != json.dumps(right_vectors, sort_keys=True, default=str):
                vectors = vectors[: min(len(vectors), len(right_vectors))]
        else:
            vectors = request.vectors
        if not vectors:
            return (
                {
                    "case_id": request.pair_id,
                    "axis": "semantic",
                    "raw_label": "F",
                    "label": "F",
                    "reason": "aucune entree generable (entree indecidable)",
                    "trace": {"reason": "aucune entree generable"},
                    "comparisons": [],
                    "valid_inputs": 0,
                    "boundary_hit": False,
                },
                None,
                [],
            )
        return None, (left_fn, right_fn), vectors

    def _evaluate_semantic_results(
        self,
        request: SemanticPairRequest,
        vectors: list[list[Any]],
        names: tuple[str, str],
        left_side: Mapping[str, Any],
        right_side: Mapping[str, Any],
        *,
        replay_check: Mapping[str, Any] | None = None,
    ) -> dict[str, Any]:
        left_fn, right_fn = names
        trace_base: dict[str, Any] = {
            "axis": "semantic",
            "method": "batch_isolated_subprocess_sandbox",
            "image": self.image,
            "image_digest": self.image_digest(),
            "sandbox": _sandbox_trace_fields(),
            "timeout_s": request.timeout_s,
            "call_timeout_s": request.call_timeout_s,
            "batch_containers": sorted(
                {
                    str(left_side.get("container_name", "")),
                    str(right_side.get("container_name", "")),
                }
                - {""}
            ),
        }
        left_results = left_side.get("results") or []
        right_results = right_side.get("results") or []
        trace = dict(trace_base)
        trace["vectors"] = _json_safe(vectors)
        trace["left"] = {
            "status": left_side.get("status"),
            "python_version": left_side.get("python_version"),
            "result_digest": _canonical_hash(left_results),
            "error": left_side.get("error"),
            "duration_s": left_side.get("duration_s"),
            "container_name": left_side.get("container_name"),
            "timed_out": left_side.get("status") == "timeout",
            "returncode": left_side.get("returncode"),
        }
        trace["right"] = {
            "status": right_side.get("status"),
            "python_version": right_side.get("python_version"),
            "result_digest": _canonical_hash(right_results),
            "error": right_side.get("error"),
            "duration_s": right_side.get("duration_s"),
            "container_name": right_side.get("container_name"),
            "timed_out": right_side.get("status") == "timeout",
            "returncode": right_side.get("returncode"),
        }
        if replay_check is not None:
            trace["replay"] = dict(replay_check)

        def _finish(
            raw_label: str,
            label: str,
            reason: str,
            comparisons: list[dict[str, Any]],
            *,
            valid_inputs: int = 0,
            boundary_hit: bool = False,
            certified: bool = False,
        ) -> dict[str, Any]:
            trace["reason"] = reason
            trace["comparisons"] = comparisons
            return {
                "case_id": request.pair_id,
                "axis": "semantic",
                "raw_label": raw_label,
                "label": label,
                "reason": reason,
                "trace": trace,
                "comparisons": comparisons,
                "valid_inputs": valid_inputs,
                "boundary_hit": boundary_hit,
                "certified": certified,
            }

        left_status = str(left_side.get("status"))
        right_status = str(right_side.get("status"))
        if left_status in {"timeout", "resource_limit", "output_limit"} or right_status in {
            "timeout",
            "resource_limit",
            "output_limit",
        }:
            return _finish("F", "F", f"limite/timeout cote: {left_status}/{right_status}", [])
        if left_status != "ok" or right_status != "ok":
            err = (
                left_side.get("error")
                or right_side.get("error")
                or f"{left_status}/{right_status}"
            )
            return _finish("F", "F", f"erreur harnais/exception non comparable: {err}", [])
        if (
            not isinstance(left_results, list)
            or not isinstance(right_results, list)
            or len(left_results) != len(right_results)
            or len(left_results) != len(vectors)
        ):
            return _finish("F", "F", "resultats incomplets", [])
        comparisons: list[dict[str, Any]] = []
        successes = 0
        matched_exceptions = 0
        any_return = False
        value_divergences = 0
        effect_divergences = 0
        exception_divergences = 0
        indeterminate = 0
        dependency_missing = 0
        success_keys: set[str] = set()
        boundary_hit = False
        for index, (left_item, right_item) in enumerate(
            zip(left_results, right_results, strict=True)
        ):
            cmp_result = _compare_results(left_item, right_item)
            kind = str(cmp_result["kind"])
            left_item_status = str(left_item.get("status"))
            right_item_status = str(right_item.get("status"))
            if left_item_status in {"timeout", "memory_limit"} or right_item_status in {
                "timeout",
                "memory_limit",
            }:
                kind = (
                    "timeout"
                    if "timeout" in {left_item_status, right_item_status}
                    else "memory_limit"
                )
            dependency_exc = {"NameError", "ModuleNotFoundError", "ImportError"}
            is_dependency_missing = bool(
                (
                    left_item.get("status") == "exception"
                    and left_item.get("exc_type") in dependency_exc
                )
                or (
                    right_item.get("status") == "exception"
                    and right_item.get("exc_type") in dependency_exc
                )
            )
            if is_dependency_missing:
                dependency_missing += 1
                comparisons.append(
                    {"index": index, "kind": f"dependency_missing:{kind}"}
                )
            else:
                comparisons.append({"index": index, "kind": kind})
            if kind in {"timeout", "memory_limit"}:
                indeterminate += 1
                continue
            if left_item_status == "return" or right_item_status == "return":
                any_return = True
            if kind == "match_return":
                successes += 1
                success_keys.add(_vector_key(vectors[index]))
                if _vector_boundary(vectors[index]):
                    boundary_hit = True
            elif kind == "match_exception":
                matched_exceptions += 1
            elif kind == "value_divergence":
                value_divergences += 1
            elif kind == "effect_divergence":
                effect_divergences += 1
            elif kind == "exception_divergence":
                exception_divergences += 1
        valid_inputs = len(success_keys)
        if dependency_missing > 0:
            # Compatibilite raw_label avec l'ancien oracle (qui voit une
            # divergence), mais taxonomie stricte Phase 3: dependance absente
            # dans Alpine => F (jamais D/E).
            raw_dependency = "F"
            if value_divergences + exception_divergences + effect_divergences > 0:
                if not any_return:
                    raw_dependency = "F"
                elif value_divergences + exception_divergences > 0:
                    raw_dependency = "D"
                else:
                    raw_dependency = "E"
            elif successes >= 3 and matched_exceptions == 0:
                raw_dependency = "A"
            elif successes >= 2:
                raw_dependency = "B"
            elif successes >= 1:
                raw_dependency = "C"
            return _finish(
                raw_dependency,
                "F",
                "dependance absente dans Alpine (NameError/ImportError/ModuleNotFoundError)",
                comparisons,
                valid_inputs=valid_inputs,
                boundary_hit=boundary_hit,
            )
        if indeterminate > 0:
            raw_label = "F"
            strict = "F"
            return _finish(
                raw_label,
                strict,
                "timeout ou limite memoire pendant un vecteur",
                comparisons,
                valid_inputs=valid_inputs,
                boundary_hit=boundary_hit,
            )
        if value_divergences + exception_divergences + effect_divergences > 0:
            if not any_return:
                raw_label = "F"
                strict = "F"
                reason = "exceptions non comparables / entrees indecides sans retour exploitable"
            elif value_divergences + exception_divergences > 0:
                raw_label = "D"
                strict = "E"
                reason = (
                    "difference probable documentee (contre-exemple unique, non rejoue): "
                    "divergence de valeur ou d'exception"
                )
            else:
                raw_label = "E"
                strict = "E"
                reason = (
                    "difference probable documentee (effet observable divergent, non rejoue)"
                )
            if replay_check is not None:
                reproduced = int(replay_check.get("reproduced", 0))
                if reproduced >= 2:
                    strict = "D"
                    reason = "contre-exemple rejoue deux fois a neuf: " + reason
                elif reproduced == 1:
                    strict = "E"
                    reason = "divergence observee une seule fois (probable): " + reason
                else:
                    strict = "F"
                    reason = "divergence non reproduite a neuf (instable): " + reason
            return _finish(
                raw_label,
                strict,
                reason,
                comparisons,
                valid_inputs=valid_inputs,
                boundary_hit=boundary_hit,
            )
        if successes == 0:
            return _finish(
                "F",
                "F",
                "aucune entree exploitable: exceptions identiques sur tous les vecteurs",
                comparisons,
                valid_inputs=0,
                boundary_hit=False,
            )
        if successes >= 3 and matched_exceptions == 0:
            raw_label = "A"
            reason = "equivalence exacte sur >=3 vecteurs types distincts"
        elif successes >= 2:
            raw_label = "B"
            reason = "equivalence conditionnelle (preconditions/exceptions identiques documentees)"
        else:
            raw_label = "C"
            reason = "equivalence observee sur un seul vecteur exploitable (couverture faible)"
        certified = _deterministic_ast_equal(request.left_source, request.right_source)
        if certified and left_fn == right_fn:
            strict = "A"
            reason = "equivalence certifiee par AST identique (domaine ferme)"
        elif raw_label == "A":
            if valid_inputs >= 3 and boundary_hit:
                strict = "C"
                reason = (
                    "equivalence probable par tests differentiels >=3 entrees distinctes "
                    "avec frontiere"
                )
            else:
                strict = "B"
                reason = (
                    "equivalence conditionnelle: frontiere non couverte ou domaine restreint"
                )
        elif raw_label == "B":
            if matched_exceptions > 0 and valid_inputs >= 2:
                strict = "B"
                reason = "equivalence conditionnelle avec memes exceptions sur le domaine teste"
            else:
                strict = "F"
                reason = "couverture differentielle faible (<3 entrees valides)"
        else:
            strict = "F"
            reason = "couverture faible (<3 entrees valides, un seul succes)"
        return _finish(
            raw_label,
            strict,
            reason,
            comparisons,
            valid_inputs=valid_inputs,
            boundary_hit=boundary_hit,
            certified=certified,
        )

    def evaluate_semantic_pairs(
        self,
        requests: Sequence[SemanticPairRequest],
        *,
        workers: int = 4,
        batch_size: int | None = None,
        replay_divergences: bool = True,
        allow_ast_certification: bool = True,
        use_cache: bool = True,
    ) -> list[dict[str, Any]]:
        started = time.perf_counter()
        if not requests:
            return []
        prepared: dict[str, tuple[tuple[str, str], list[list[Any]]]] = {}
        immediate: dict[str, dict[str, Any]] = {}
        valid_requests: list[SemanticPairRequest] = []
        for request in requests:
            early, names, vectors = self._prepare_semantic_request(request)
            if early is not None:
                immediate[request.pair_id] = early
                continue
            assert names is not None
            if (
                allow_ast_certification
                and names[0] == names[1]
                and (
                    request.left_source.strip() == request.right_source.strip()
                    or _deterministic_ast_equal(
                        request.left_source, request.right_source
                    )
                )
                and len(vectors) >= 3
            ):
                trace = {
                    "axis": "semantic",
                    "method": "ast_certified_closed_domain",
                    "image": self.image,
                    "image_digest": self.image_digest(),
                    "sandbox": _sandbox_trace_fields(),
                    "reason": "AST identique certifie (aucune execution requise)",
                    "vectors": vectors,
                    "comparisons": [],
                }
                immediate[request.pair_id] = {
                    "case_id": request.pair_id,
                    "axis": "semantic",
                    "raw_label": "A",
                    "label": "A",
                    "reason": "equivalence certifiee par AST identique (domaine ferme)",
                    "trace": trace,
                    "comparisons": [],
                    "valid_inputs": len(vectors),
                    "boundary_hit": any(_vector_boundary(v) for v in vectors),
                    "certified": True,
                }
                continue
            prepared[request.pair_id] = (names, vectors)
            valid_requests.append(request)
        names_by_id = {pair_id: item[0] for pair_id, item in prepared.items()}
        vectors_by_id = {pair_id: item[1] for pair_id, item in prepared.items()}
        side_results: dict[str, dict[str, Any]] = {}
        if valid_requests:
            specs = self._semantic_side_specs(
                valid_requests,
                {pair_id: vectors_by_id[pair_id] for pair_id in names_by_id},
                names_by_id,
            )
            side_results = self._execute_sides(
                specs,
                kind="semantic",
                workers=workers,
                use_cache=use_cache,
                batch_size=batch_size,
            )
        first_pass: dict[str, dict[str, Any]] = {}
        need_replay: list[SemanticPairRequest] = []
        for request in valid_requests:
            left_side = side_results[f"{request.pair_id}:left"]
            right_side = side_results[f"{request.pair_id}:right"]
            result = self._evaluate_semantic_results(
                request,
                vectors_by_id[request.pair_id],
                names_by_id[request.pair_id],
                left_side,
                right_side,
            )
            first_pass[request.pair_id] = result
            if replay_divergences and result["raw_label"] in {"D", "E"}:
                selected_for_replay = (
                    self.replay_modulus is None
                    or int(
                        hashlib.sha256(request.pair_id.encode("utf-8")).hexdigest()[:8],
                        16,
                    )
                    % self.replay_modulus
                    == 0
                )
                if selected_for_replay:
                    need_replay.append(request)
        if need_replay:
            replay_specs: list[dict[str, Any]] = []
            replay_indices: dict[str, list[int]] = {}
            for request in need_replay:
                left_fn, right_fn = names_by_id[request.pair_id]
                first = first_pass[request.pair_id]
                indices = [
                    int(item["index"])
                    for item in first.get("comparisons", [])
                    if item.get("kind")
                    in {
                        "value_divergence",
                        "exception_divergence",
                        "effect_divergence",
                    }
                ][:3]
                if not indices:
                    indices = list(range(len(vectors_by_id[request.pair_id])))
                replay_indices[request.pair_id] = indices
                vectors = [
                    vectors_by_id[request.pair_id][index] for index in indices
                ]
                for replay_index in (1, 2):
                    for side_name, source, fn_name in (
                        ("left", request.left_source, left_fn),
                        ("right", request.right_source, right_fn),
                    ):
                        replay_specs.append(
                            {
                                "id": (
                                    f"{request.pair_id}:{side_name}:replay{replay_index}"
                                ),
                                "source": source,
                                "function_name": fn_name,
                                "vectors": vectors,
                                "call_timeout_s": request.call_timeout_s,
                                "timeout_s": request.timeout_s,
                            }
                        )
            self._bump(replayed_sides=len(replay_specs))
            replay_results = self._execute_sides(
                replay_specs,
                kind="semantic",
                workers=workers,
                use_cache=False,
                batch_size=batch_size,
            )
            for request in need_replay:
                first = first_pass[request.pair_id]
                base_left = side_results[f"{request.pair_id}:left"]
                base_right = side_results[f"{request.pair_id}:right"]
                reproduced = 0
                for replay_index in (1, 2):
                    left_side = replay_results.get(
                        f"{request.pair_id}:left:replay{replay_index}", {}
                    )
                    right_side = replay_results.get(
                        f"{request.pair_id}:right:replay{replay_index}", {}
                    )
                    if self._divergence_reproduced(
                        request,
                        replay_indices[request.pair_id],
                        names_by_id[request.pair_id],
                        base_left,
                        base_right,
                        left_side,
                        right_side,
                        first,
                    ):
                        reproduced += 1
                updated = self._evaluate_semantic_results(
                    request,
                    vectors_by_id[request.pair_id],
                    names_by_id[request.pair_id],
                    base_left,
                    base_right,
                    replay_check={"reproduced": reproduced, "replays": 2},
                )
                first_pass[request.pair_id] = updated
        outputs = [
            immediate.get(request.pair_id) or first_pass[request.pair_id]
            for request in requests
        ]
        self._bump(duration_s=time.perf_counter() - started)
        return outputs

    def _divergence_reproduced(
        self,
        request: SemanticPairRequest,
        indices: list[int],
        names: tuple[str, str],
        base_left: Mapping[str, Any],
        base_right: Mapping[str, Any],
        replay_left: Mapping[str, Any],
        replay_right: Mapping[str, Any],
        first_result: Mapping[str, Any],
    ) -> bool:
        del request, names, first_result
        if replay_left.get("status") != "ok" or replay_right.get("status") != "ok":
            return False
        left_results = replay_left.get("results")
        right_results = replay_right.get("results")
        if not isinstance(left_results, list) or not isinstance(right_results, list):
            return False
        if len(left_results) != len(indices) or len(right_results) != len(indices):
            return False
        base_left_results = base_left.get("results") or []
        base_right_results = base_right.get("results") or []
        for position, index in enumerate(indices):
            if index >= len(base_left_results) or index >= len(base_right_results):
                continue
            base_kind = _compare_results(
                base_left_results[index], base_right_results[index]
            )["kind"]
            replay_kind = _compare_results(
                left_results[position], right_results[position]
            )["kind"]
            if replay_kind == base_kind and replay_kind in {
                "value_divergence",
                "exception_divergence",
                "effect_divergence",
            }:
                return True
        return False

    def evaluate_cost_pairs(
        self,
        requests: Sequence[CostPairRequest],
        *,
        workers: int = 4,
        batch_size: int | None = None,
        replay_divergences: bool = True,
        use_cache: bool = True,
    ) -> list[dict[str, Any]]:
        started = time.perf_counter()
        if not requests:
            return []
        names: dict[str, tuple[str, str]] = {}
        sizes_by_id: dict[str, list[int]] = {}
        immediate: dict[str, dict[str, Any]] = {}
        valid: list[CostPairRequest] = []
        for request in requests:
            try:
                ref_name = function_name_from_source(
                    request.reference_source, request.reference_name
                )
                cand_name = function_name_from_source(
                    request.candidate_source, request.candidate_name
                )
            except OracleError as exc:
                immediate[request.pair_id] = {
                    "case_id": request.pair_id,
                    "axis": "cost",
                    "raw_label": "F",
                    "label": "F",
                    "reason": f"fonction introuvable: {exc}",
                    "cost_truth": None,
                    "trace": {},
                }
                continue
            size_list = [int(size) for size in request.sizes]
            if not size_list or min(size_list) <= 0:
                immediate[request.pair_id] = {
                    "case_id": request.pair_id,
                    "axis": "cost",
                    "raw_label": "F",
                    "label": "F",
                    "reason": "tailles de cout invalides",
                    "cost_truth": None,
                    "trace": {},
                }
                continue
            names[request.pair_id] = (ref_name, cand_name)
            sizes_by_id[request.pair_id] = size_list
            valid.append(request)
        side_results: dict[str, dict[str, Any]] = {}
        if valid:
            specs: list[dict[str, Any]] = []
            for request in valid:
                ref_name, cand_name = names[request.pair_id]
                for side_name, source, fn_name in (
                    ("ref", request.reference_source, ref_name),
                    ("cand", request.candidate_source, cand_name),
                ):
                    specs.append(
                        {
                            "id": f"{request.pair_id}:{side_name}",
                            "source": source,
                            "function_name": fn_name,
                            "sizes": sizes_by_id[request.pair_id],
                            "timeout_s": request.timeout_s,
                        }
                    )
            side_results = self._execute_sides(
                specs,
                kind="cost",
                workers=workers,
                use_cache=use_cache,
                batch_size=batch_size,
            )
        results_by_id: dict[str, dict[str, Any]] = {}
        need_replay: list[CostPairRequest] = []
        for request in valid:
            side_ref = side_results[f"{request.pair_id}:ref"]
            side_cand = side_results[f"{request.pair_id}:cand"]
            result = self._evaluate_cost_results(
                request,
                names[request.pair_id],
                sizes_by_id[request.pair_id],
                side_ref,
                side_cand,
            )
            results_by_id[request.pair_id] = result
            if replay_divergences and result["raw_label"] == "D":
                selected_for_replay = (
                    self.replay_modulus is None
                    or int(
                        hashlib.sha256(request.pair_id.encode("utf-8")).hexdigest()[:8],
                        16,
                    )
                    % self.replay_modulus
                    == 0
                )
                if selected_for_replay:
                    need_replay.append(request)
        if need_replay:
            replay_specs: list[dict[str, Any]] = []
            replay_sizes: dict[str, list[int]] = {}
            for request in need_replay:
                ref_name, cand_name = names[request.pair_id]
                base_result = results_by_id[request.pair_id]
                comparisons = (base_result.get("trace") or {}).get("comparisons") or {}
                divergent_sizes = sorted(
                    {int(key) for key in comparisons if str(key).isdigit()}
                )
                if not divergent_sizes:
                    divergent_sizes = list(sizes_by_id[request.pair_id])
                replay_sizes[request.pair_id] = divergent_sizes
                for replay_index in (1, 2):
                    for side_name, source, fn_name in (
                        ("ref", request.reference_source, ref_name),
                        ("cand", request.candidate_source, cand_name),
                    ):
                        replay_specs.append(
                            {
                                "id": (
                                    f"{request.pair_id}:{side_name}:replay{replay_index}"
                                ),
                                "source": source,
                                "function_name": fn_name,
                                "sizes": divergent_sizes,
                                "timeout_s": request.timeout_s,
                            }
                        )
            self._bump(replayed_sides=len(replay_specs))
            replay_results = self._execute_sides(
                replay_specs,
                kind="cost",
                workers=workers,
                use_cache=False,
                batch_size=batch_size,
            )
            for request in need_replay:
                base = results_by_id[request.pair_id]
                reproduced = 0
                for replay_index in (1, 2):
                    ref_side = replay_results.get(
                        f"{request.pair_id}:ref:replay{replay_index}", {}
                    )
                    cand_side = replay_results.get(
                        f"{request.pair_id}:cand:replay{replay_index}", {}
                    )
                    if (
                        ref_side.get("status") == "ok"
                        and cand_side.get("status") == "ok"
                        and ref_side.get("outputs") != cand_side.get("outputs")
                    ):
                        reproduced += 1
                updated = dict(base)
                updated["trace"] = dict(base.get("trace") or {})
                updated["trace"]["replay"] = {"reproduced": reproduced, "replays": 2}
                if reproduced >= 2:
                    updated["label"] = "D"
                    updated["reason"] = (
                        "sorties divergentes rejouees deux fois a neuf"
                    )
                elif reproduced == 1:
                    updated["label"] = "E"
                    updated["reason"] = "sorties divergentes observees une seule fois"
                else:
                    updated["label"] = "F"
                    updated["reason"] = "divergence de sorties non reproduite (instable)"
                results_by_id[request.pair_id] = updated
        outputs = [
            immediate.get(request.pair_id) or results_by_id[request.pair_id]
            for request in requests
        ]
        self._bump(duration_s=time.perf_counter() - started)
        return outputs

    def _evaluate_cost_results(
        self,
        request: CostPairRequest,
        names: tuple[str, str],
        size_list: list[int],
        ref_side: Mapping[str, Any],
        cand_side: Mapping[str, Any],
    ) -> dict[str, Any]:
        trace: dict[str, Any] = {
            "axis": "cost",
            "method": "batch_isolated_subprocess_multin_timing_tracemalloc",
            "image": self.image,
            "image_digest": self.image_digest(),
            "sandbox": _sandbox_trace_fields(),
            "timeout_s": request.timeout_s,
            "sizes": size_list,
            "batch_containers": sorted(
                {
                    str(ref_side.get("container_name", "")),
                    str(cand_side.get("container_name", "")),
                }
                - {""}
            ),
        }
        trace["reference"] = {
            "status": ref_side.get("status"),
            "python_version": ref_side.get("python_version"),
            "error": ref_side.get("error"),
            "duration_s": ref_side.get("duration_s"),
            "container_name": ref_side.get("container_name"),
            "timed_out": ref_side.get("status") == "timeout",
            "returncode": ref_side.get("returncode"),
        }
        trace["candidate"] = {
            "status": cand_side.get("status"),
            "python_version": cand_side.get("python_version"),
            "error": cand_side.get("error"),
            "duration_s": cand_side.get("duration_s"),
            "container_name": cand_side.get("container_name"),
            "timed_out": cand_side.get("status") == "timeout",
            "returncode": cand_side.get("returncode"),
        }

        def _finish(
            raw_label: str,
            label: str,
            reason: str,
            cost_truth: dict[str, Any] | None,
        ) -> dict[str, Any]:
            trace["reason"] = reason
            if cost_truth is not None:
                trace["cost_summary"] = {
                    "complexity_class": cost_truth.get("complexity_class"),
                    "reference_complexity_class": cost_truth.get(
                        "reference_complexity_class"
                    ),
                    "optimality": cost_truth.get("optimality"),
                    "optimality_gap": cost_truth.get("optimality_gap"),
                }
            return {
                "case_id": request.pair_id,
                "axis": "cost",
                "raw_label": raw_label,
                "label": label,
                "reason": reason,
                "cost_truth": cost_truth,
                "trace": trace,
            }

        ref_status = str(ref_side.get("status"))
        cand_status = str(cand_side.get("status"))
        if ref_status in {"timeout", "resource_limit", "output_limit"} or cand_status in {
            "timeout",
            "resource_limit",
            "output_limit",
        }:
            return _finish("F", "F", "timeout mesure de cout", None)
        if ref_status != "ok" or cand_status != "ok":
            return _finish("F", "F", "erreur execution mesure de cout", None)
        ref_outputs = ref_side.get("outputs", {})
        cand_outputs = cand_side.get("outputs", {})
        if ref_outputs != cand_outputs:
            trace["comparisons"] = {
                key: {"reference": ref_outputs.get(key), "candidate": cand_outputs.get(key)}
                for key in sorted(set(ref_outputs) | set(cand_outputs))
                if ref_outputs.get(key) != cand_outputs.get(key)
            }
            return _finish(
                "D",
                "E",
                "difference probable documentee (sorties divergentes, non rejoue) "
                "entre reference et candidat",
                None,
            )
        try:
            cost_truth = compute_cost_truth(
                ref_side["measurements"], cand_side["measurements"], sizes=size_list
            )
        except (KeyError, ValueError, OracleError) as exc:
            return _finish("F", "F", f"mesures de cout invalides: {exc}", None)
        return _finish(
            "A",
            "A",
            "equivalence de sortie multi-tailles + vecteur cout mesure",
            cost_truth,
        )

    def run_semantic_sides(
        self,
        sides: Sequence[dict[str, Any]],
        *,
        workers: int = 1,
        batch_size: int | None = None,
        use_cache: bool = False,
    ) -> dict[str, dict[str, Any]]:
        """Execute des cotes semantiques bruts (utile pour les tests isolation)."""
        return self._execute_sides(
            sides,
            kind="semantic",
            workers=workers,
            use_cache=use_cache,
            batch_size=batch_size,
        )


def _semantic_timing_document(comparisons: Mapping[str, Any]) -> dict[str, Any]:
    return dict(comparisons)


def verify_batch_parity(
    cases: Sequence[Mapping[str, Any]],
    *,
    oracle: SandboxOracle | None = None,
    batch_oracle: BatchOracle | None = None,
    workers: int = 4,
    replay_divergences: bool = False,
) -> dict[str, Any]:
    """Compare l'ancien oracle (1 conteneur/cas) et le nouveau par lots.

    Verifie l'accord 100 % des labels bruts deterministes et documente les
    ecarts de timing CPU/pic dans les tolerances (mediane <=1 %, p95 <=5 % ou
    256 octets absolus, derive CPU mediane <=5 %). Les labels stricts Phase 3
    sont publies separement.
    """
    started = time.perf_counter()
    single = oracle if oracle is not None else SandboxOracle()
    batch = batch_oracle if batch_oracle is not None else BatchOracle()
    semantic_cases = [case for case in cases if case.get("axis") == "semantic"]
    cost_cases = [case for case in cases if case.get("axis") == "cost"]

    def _run_semantic_single(case: Mapping[str, Any]) -> dict[str, Any]:
        return evaluate_semantic_pair(
            str(case["left_source"]),
            str(case["right_source"]),
            left_name=case.get("left_name"),
            right_name=case.get("right_name"),
            vectors=case.get("vectors"),
            timeout_s=float(case.get("timeout_s", SEMANTIC_WATCHDOG_S)),
            call_timeout_s=float(case.get("call_timeout_s", DEFAULT_CALL_TIMEOUT_S)),
            oracle=single,
        )

    def _run_cost_single(case: Mapping[str, Any]) -> dict[str, Any]:
        return evaluate_cost_pair(
            str(case["reference_source"]),
            str(case["candidate_source"]),
            reference_name=case.get("reference_name"),
            candidate_name=case.get("candidate_name"),
            sizes=tuple(int(size) for size in case.get("sizes", DEFAULT_SIZES)),
            timeout_s=float(case.get("timeout_s", COST_WATCHDOG_S)),
            oracle=single,
        )

    single.ensure_image()
    single_results: list[dict[str, Any] | None] = [None] * len(cases)
    max_workers = max(1, min(int(workers), max(len(cases), 1)))
    with ThreadPoolExecutor(max_workers=max_workers) as pool:
        futures = {}
        for index, case in enumerate(cases):
            if case.get("axis") == "semantic":
                futures[pool.submit(_run_semantic_single, case)] = index
            elif case.get("axis") == "cost":
                futures[pool.submit(_run_cost_single, case)] = index
        for future, index in list(futures.items()):
            single_results[index] = future.result()

    semantic_requests = [
        SemanticPairRequest(
            pair_id=str(case.get("case_id", f"case-{index}")),
            left_source=str(case["left_source"]),
            right_source=str(case["right_source"]),
            left_name=case.get("left_name"),
            right_name=case.get("right_name"),
            vectors=case.get("vectors"),
            timeout_s=float(case.get("timeout_s", SEMANTIC_WATCHDOG_S)),
            call_timeout_s=float(case.get("call_timeout_s", DEFAULT_CALL_TIMEOUT_S)),
        )
        for index, case in enumerate(cases)
        if case.get("axis") == "semantic"
    ]
    cost_requests = [
        CostPairRequest(
            pair_id=str(case.get("case_id", f"case-{index}")),
            reference_source=str(case["reference_source"]),
            candidate_source=str(case["candidate_source"]),
            reference_name=case.get("reference_name"),
            candidate_name=case.get("candidate_name"),
            sizes=tuple(int(size) for size in case.get("sizes", DEFAULT_SIZES)),
            timeout_s=float(case.get("timeout_s", COST_WATCHDOG_S)),
        )
        for index, case in enumerate(cases)
        if case.get("axis") == "cost"
    ]
    semantic_batch = {
        item["case_id"]: item
        for item in batch.evaluate_semantic_pairs(
            semantic_requests,
            workers=workers,
            replay_divergences=replay_divergences,
            allow_ast_certification=False,
            use_cache=False,
        )
    }
    cost_batch = {
        item["case_id"]: item
        for item in batch.evaluate_cost_pairs(
            cost_requests,
            workers=workers,
            replay_divergences=replay_divergences,
            use_cache=False,
        )
    }
    per_case: list[dict[str, Any]] = []
    disagreements: list[dict[str, Any]] = []
    raw_agreement = 0
    verdict_agreement = 0
    peak_rel: list[float] = []
    peak_abs: list[int] = []
    cpu_rel: list[float] = []
    deterministic_ok = True
    for index, case in enumerate(cases):
        case_id = str(case.get("case_id", f"case-{index}"))
        axis = str(case.get("axis"))
        single_result = single_results[index] or {}
        if axis == "semantic":
            batch_result = semantic_batch[case_id]
            single_raw = str(single_result.get("label", "F"))
            batch_raw = str(batch_result.get("raw_label", "F"))
            raw_ok = single_raw == batch_raw
            single_core = single_raw in {"A", "B", "C"} or single_raw in {"D", "E", "F"}
            batch_core = batch_raw in {"A", "B", "C"} or batch_raw in {"D", "E", "F"}
            verdict_ok = raw_ok and single_core and batch_core
            entry = {
                "case_id": case_id,
                "axis": axis,
                "single_label": single_raw,
                "batch_raw_label": batch_raw,
                "batch_label": batch_result.get("label"),
                "raw_label_agree": raw_ok,
                "reason": batch_result.get("reason"),
            }
        else:
            batch_result = cost_batch[case_id]
            single_raw = str(single_result.get("label", "F"))
            batch_raw = str(batch_result.get("raw_label", "F"))
            raw_ok = single_raw == batch_raw
            single_truth = single_result.get("cost_truth") or {}
            batch_truth = batch_result.get("cost_truth") or {}
            deterministic_fields = (
                "complexity_class",
                "reference_complexity_class",
                "optimality",
                "already_optimal",
            )
            fields_ok = all(
                single_truth.get(field) == batch_truth.get(field)
                for field in deterministic_fields
                if single_truth or batch_truth
            )
            verdict_ok = raw_ok and fields_ok
            timing_ok = True
            if single_truth and batch_truth:
                single_meas = single_truth.get("measurements") or {}
                batch_meas = batch_truth.get("measurements") or {}
                for side_name in ("reference", "candidate"):
                    s_side = single_meas.get(side_name) or {}
                    b_side = batch_meas.get(side_name) or {}
                    for size_key in s_side:
                        s_item = s_side.get(size_key) or {}
                        b_item = b_side.get(size_key) or {}
                        s_peak = float(s_item.get("peak_bytes", 0.0))
                        b_peak = float(b_item.get("peak_bytes", 0.0))
                        diff_abs = abs(s_peak - b_peak)
                        denominator = max(s_peak, 1.0)
                        peak_abs.append(int(diff_abs))
                        peak_rel.append(diff_abs / denominator)
                        s_cpu = float(s_item.get("cpu_s", 0.0))
                        b_cpu = float(b_item.get("cpu_s", 0.0))
                        if max(s_cpu, b_cpu) > 0:
                            cpu_rel.append(abs(s_cpu - b_cpu) / max(s_cpu, b_cpu))
                if peak_rel:
                    sorted_peak = sorted(peak_rel)
                    median_peak = sorted_peak[len(sorted_peak) // 2]
                    p95_peak = sorted_peak[min(len(sorted_peak) - 1, int(len(sorted_peak) * 0.95))]
                    timing_ok = median_peak <= 0.01 or all(
                        item <= 256 for item in peak_abs
                    )
                    timing_ok = timing_ok and (p95_peak <= 0.05 or max(peak_abs) <= 256)
                if cpu_rel:
                    sorted_cpu = sorted(cpu_rel)
                    median_cpu = sorted_cpu[len(sorted_cpu) // 2]
                    timing_ok = timing_ok and median_cpu <= 0.05
            verdict_ok = verdict_ok and timing_ok
            entry = {
                "case_id": case_id,
                "axis": axis,
                "single_label": single_raw,
                "batch_raw_label": batch_raw,
                "batch_label": batch_result.get("label"),
                "raw_label_agree": raw_ok,
                "deterministic_fields_agree": fields_ok,
                "timing_ok": timing_ok,
            }
        if raw_ok:
            raw_agreement += 1
        if verdict_ok:
            verdict_agreement += 1
        else:
            deterministic_ok = False
            disagreements.append(entry)
        per_case.append(entry)
    total = len(cases)
    timing_document = {
        "peak_bytes_rel_values": len(peak_rel),
        "peak_bytes_median_rel": (
            round(sorted(peak_rel)[len(peak_rel) // 2], 6) if peak_rel else None
        ),
        "peak_bytes_p95_rel": (
            round(
                sorted(peak_rel)[min(len(peak_rel) - 1, int(len(peak_rel) * 0.95))], 6
            )
            if peak_rel
            else None
        ),
        "peak_bytes_max_abs": max(peak_abs) if peak_abs else None,
        "cpu_median_rel": (
            round(sorted(cpu_rel)[len(cpu_rel) // 2], 6) if cpu_rel else None
        ),
        "tolerances": {
            "peak_median_rel": 0.01,
            "peak_p95_rel": 0.05,
            "peak_abs_bytes": 256,
            "cpu_median_rel": 0.05,
        },
    }
    return {
        "parity_ok": deterministic_ok and total > 0,
        "total_cases": total,
        "semantic_cases": len(semantic_cases),
        "cost_cases": len(cost_cases),
        "raw_label_agreement": raw_agreement / total if total else 0.0,
        "deterministic_verdict_agreement": verdict_agreement / total if total else 0.0,
        "disagreements": disagreements,
        "timing": timing_document,
        "single_oracle_stats": {
            "containers": total * 2 if total else 0,
        },
        "batch_oracle_stats": batch.stats.to_dict(),
        "duration_s": round(time.perf_counter() - started, 3),
        "cases": per_case,
    }
