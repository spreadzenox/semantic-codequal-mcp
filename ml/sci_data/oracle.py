"""Oracle d'evaluation sandboxe sur Docker reel durci.

Toutes les executions passent par ``sci_data.sandbox.run_sandbox`` avec
``--network none``, ``--read-only``, ``--cap-drop ALL``, ``--user 65532:65532``
et un timeout strict. Deux axes sont fournis:

* duplication/semantique: generation deterministe de vecteurs d'entree types,
  execution isolee des deux variantes puis attribution honnete A..F (F pour
  timeout, exception non comparable ou entree indecidable, jamais D/E);
* cout CPU/RAM/optimalite: mesures multi-tailles (CPU, wall, tracemalloc pic
  et cumule), ajustement de complexite empirique et classe ``already_optimal``
  ou ``improvable`` avec ``optimality_gap``.
"""

from __future__ import annotations

import ast
import contextlib
import hashlib
import json
import math
import os
import re
import shutil
import subprocess
import tempfile
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any

from sci_bench.metrics import (
    COST_CLASSES,
    cost_class_rank,
    normalize_cost_class,
)
from sci_data.sandbox import (
    SandboxResult,
    SandboxSpec,
    SandboxUnavailableError,
    docker_available,
    image_available,
    run_sandbox,
)

ORACLE_IMAGE = "python:3.13-alpine"
DEFAULT_SIZES: tuple[int, ...] = (64, 256, 1024)
DEFAULT_VECTOR_COUNT = 5
_ORACLE_TMP_ROOT = Path(os.environ.get("SCI_ORACLE_TMP", "/tmp/opencode"))
_ADDRESS_RE = re.compile(r"0x[0-9a-fA-F]+")
_DEFAULT_TIMEOUT_S = 5.0
_DEFAULT_COST_TIMEOUT_S = 25.0

_RUNNER_SOURCE = r'''
import contextlib
import copy
import gc
import io
import json
import math
import resource
import signal
import sys
import time
import tracemalloc


class _CallTimeout(Exception):
    pass


def _alarm_handler(signum, frame):
    raise _CallTimeout("sandbox call timeout")


def _norm_text(text, limit=2000):
    import re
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
        elapsed = 0.0
        return {
            "status": "return",
            "value": _canon(result),
            "stdout": _norm_text(out.getvalue()),
            "stderr": _norm_text(err.getvalue()),
            "args_after": _canon_json(_canon(args)),
            "args_before": before,
            "elapsed_s": elapsed,
        }
    except _CallTimeout:
        return {
            "status": "timeout",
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

    # Warmup (non mesure) puis estimation pour choisir un nombre de repetitions
    # suffisant sans bruit de granularite.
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
    # Proxy cumule deterministe: pic + octets retenus apres l'appel.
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


def main():
    with open("/mnt/input/input.json", encoding="utf-8") as handle:
        payload = json.load(handle)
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


class OracleError(Exception):
    """Erreur d'oracle (hors erreur d'infrastructure Docker)."""


@dataclass(frozen=True)
class ImageStatus:
    image: str
    digest: str | None
    available: bool
    pulled: bool

    def to_dict(self) -> dict[str, Any]:
        return asdict(self)


@dataclass(frozen=True)
class ParameterSpec:
    name: str
    kind: str
    default_repr: Any = None


def ensure_oracle_image(
    image: str = ORACLE_IMAGE,
    *,
    allow_pull: bool = True,
    docker_bin: str = "docker",
    timeout_s: float = 180.0,
) -> ImageStatus:
    """Verifie l'image Python minimaliste et la pull une fois si absente."""
    if not docker_available(docker_bin):
        raise SandboxUnavailableError("Docker indisponible pour l'oracle sandboxe")
    available = image_available(image, docker_bin)
    pulled = False
    if not available:
        if not allow_pull:
            return ImageStatus(image=image, digest=None, available=False, pulled=False)
        try:
            proc = subprocess.run(
                [docker_bin, "pull", image],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.PIPE,
                text=True,
                timeout=timeout_s,
                check=False,
            )
        except (OSError, subprocess.TimeoutExpired) as exc:
            raise SandboxUnavailableError(f"docker pull {image} impossible: {exc}") from exc
        if proc.returncode != 0:
            raise SandboxUnavailableError(
                f"docker pull {image} a echoue: {proc.stderr.strip()[:400]}"
            )
        pulled = True
        available = image_available(image, docker_bin)
        if not available:
            raise SandboxUnavailableError(f"image {image} toujours absente apres pull")
    try:
        proc = subprocess.run(
            [docker_bin, "image", "inspect", "--format", "{{.Id}}", image],
            capture_output=True,
            text=True,
            timeout=10.0,
            check=False,
        )
        digest = proc.stdout.strip() if proc.returncode == 0 else None
    except (OSError, subprocess.TimeoutExpired):
        digest = None
    return ImageStatus(image=image, digest=digest, available=True, pulled=pulled)


def _function_node(source: str, function_name: str | None = None) -> ast.FunctionDef:
    tree = ast.parse(source)
    functions = [
        node
        for node in ast.walk(tree)
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
    ]
    if not functions:
        raise OracleError("Aucune fonction trouvee dans la source")
    if function_name is not None:
        for node in functions:
            if node.name == function_name:
                return node  # type: ignore[return-value]
        raise OracleError(f"Fonction {function_name!r} introuvable")
    return functions[0]  # type: ignore[return-value]


def function_name_from_source(source: str, preferred: str | None = None) -> str:
    if preferred:
        return preferred
    node = _function_node(source)
    return node.name


def _annotation_kind(annotation: ast.expr | None) -> str | None:
    if annotation is None:
        return None
    try:
        text = ast.unparse(annotation).lower()
    except Exception:
        return None
    if text in {"int", "builtins.int"}:
        return "int"
    if text in {"float", "builtins.float"}:
        return "float"
    if text in {"str", "builtins.str"}:
        return "str"
    if text in {"bool", "builtins.bool"}:
        return "bool"
    if any(token in text for token in ("list[", "sequence[", "iterable[", "tuple[")):
        if "str" in text:
            return "list_str"
        if "float" in text:
            return "list_float"
        return "list_int"
    if any(token in text for token in ("dict[", "mapping[")):
        if "str" in text:
            return "dict_str"
        return "dict_int"
    if "set[" in text or "frozenset[" in text:
        return "set_int"
    return None


def _default_kind(default: ast.expr | None) -> str | None:
    if default is None:
        return None
    if isinstance(default, ast.Constant):
        value = default.value
        if isinstance(value, bool):
            return "bool"
        if isinstance(value, int):
            return "int"
        if isinstance(value, float):
            return "float"
        if isinstance(value, str):
            return "str"
        if value is None:
            return None
    if isinstance(default, ast.List):
        if not default.elts:
            return "list_int"
        return _default_kind(default.elts[0]) or "list_int"
    if isinstance(default, ast.Dict):
        return "dict_str"
    if isinstance(default, ast.Set):
        return "set_int"
    return None


def _name_kind(name: str) -> str:
    lower = name.lower()
    if lower in {"self", "cls"}:
        return "object"
    if lower in {
        "n",
        "i",
        "j",
        "k",
        "idx",
        "index",
        "count",
        "size",
        "length",
        "total",
        "width",
        "height",
        "num",
        "number",
        "start",
        "end",
        "step",
        "limit",
        "depth",
        "level",
        "age",
        "year",
        "offset",
        "attempts",
        "rounds",
        "times",
        "repeat",
        "precision",
        "base",
        "max_length",
        "max_len",
        "min_len",
        "maximum",
        "minimum",
        "col",
        "column",
        "pos",
        "position",
        "code",
        "line_no",
        "lineno",
    }:
        return "int"
    if lower in {
        "s",
        "text",
        "string",
        "name",
        "word",
        "path",
        "url",
        "prompt",
        "doc",
        "content",
        "message",
        "encoding",
        "errors",
        "help",
        "opt",
        "value",
        "line",
        "key",
        "prefix",
        "suffix",
        "label",
        "title",
        "pattern",
        "template",
        "separator",
        "sep",
        "char",
    }:
        return "str"
    if lower in {
        "items",
        "values",
        "data",
        "numbers",
        "words",
        "lines",
        "seq",
        "iterable",
        "args",
        "ratios",
        "maximums",
        "suffixes",
        "chars",
        "elements",
        "xs",
        "collection",
        "entries",
        "parts",
        "rows",
        "records",
    }:
        return "list_int"
    if lower in {"mapping", "dict", "options", "kwargs", "config", "table"}:
        return "dict_str"
    if lower in {
        "flag",
        "wait",
        "locate",
        "echo",
        "verbose",
        "enabled",
        "strict",
        "reverse",
        "case_sensitive",
        "upper",
        "lower",
        "sort",
        "unique",
        "allow_none",
    }:
        return "bool"
    if lower in {"ratio", "score", "rate", "weight", "amount", "threshold", "alpha", "beta"}:
        return "float"
    if lower.endswith("s") and lower[:-1] in {"item", "value", "word", "line", "part", "char"}:
        return "list_int"
    return "ambiguous"


def _usage_kind(node: ast.FunctionDef | ast.AsyncFunctionDef, name: str) -> str | None:
    """Infere un type simple depuis l'usage AST du parametre (fallback prudent)."""
    string_methods = {
        "split",
        "rsplit",
        "strip",
        "lstrip",
        "rstrip",
        "lower",
        "upper",
        "title",
        "capitalize",
        "startswith",
        "endswith",
        "replace",
        "encode",
        "join",
        "partition",
        "rpartition",
        "removeprefix",
        "removesuffix",
    }
    dict_methods = {"items", "keys", "values", "get", "setdefault"}
    list_methods = {"append", "extend", "insert", "sort", "reverse", "pop"}
    for child in ast.walk(node):
        if (
            isinstance(child, (ast.For, ast.AsyncFor))
            and isinstance(child.iter, ast.Name)
            and child.iter.id == name
        ):
            return "list_int"
        if (
            isinstance(child, ast.comprehension)
            and isinstance(child.iter, ast.Name)
            and child.iter.id == name
        ):
            return "list_int"
        if (
            isinstance(child, ast.Subscript)
            and isinstance(child.value, ast.Name)
            and child.value.id == name
        ):
            return "list_int"
        if (
            isinstance(child, ast.Attribute)
            and isinstance(child.value, ast.Name)
            and child.value.id == name
        ):
            if child.attr in string_methods:
                return "str"
            if child.attr in dict_methods:
                return "dict_str"
            if child.attr in list_methods:
                return "list_int"
        if isinstance(child, ast.BinOp):
            operands = (child.left, child.right)
            if any(isinstance(op, ast.Name) and op.id == name for op in operands):
                other = child.right if isinstance(child.left, ast.Name) else child.left
                if isinstance(other, ast.Constant) and isinstance(other.value, str):
                    return "str"
                if isinstance(other, ast.Constant) and isinstance(other.value, int):
                    return "int"
        if isinstance(child, ast.Compare):
            operands = [child.left, *child.comparators]
            if any(isinstance(op, ast.Name) and op.id == name for op in operands):
                others = [op for op in operands if not isinstance(op, ast.Name)]
                if any(
                    isinstance(op, ast.Constant) and isinstance(op.value, str) for op in others
                ):
                    return "str"
                if any(
                    isinstance(op, ast.Constant) and isinstance(op.value, int) for op in others
                ):
                    return "int"
    return None


def infer_parameters(source: str, function_name: str | None = None) -> list[ParameterSpec]:
    node = _function_node(source, function_name)
    args = list(node.args.posonlyargs) + list(node.args.args)
    defaults: list[ast.expr | None] = [None] * (len(args) - len(node.args.defaults))
    defaults.extend(node.args.defaults)
    specs: list[ParameterSpec] = []
    for index, (arg, default) in enumerate(zip(args, defaults, strict=True)):
        kind = _annotation_kind(arg.annotation)
        if kind is None:
            kind = _default_kind(default)
        if kind is None:
            kind = _usage_kind(node, arg.arg)
        if kind is None:
            kind = _name_kind(arg.arg)
        if kind == "ambiguous":
            kind = "int"
        default_repr = None
        if default is not None:
            try:
                default_repr = ast.literal_eval(default)
            except Exception:
                default_repr = None
        specs.append(ParameterSpec(name=arg.arg, kind=kind, default_repr=default_repr))
        if index > 12:
            break
    for arg, default in zip(
        node.args.kwonlyargs,
        node.args.kw_defaults,
        strict=True,
    ):
        kind = _annotation_kind(arg.annotation) or _default_kind(default) or _name_kind(arg.arg)
        default_repr = None
        if default is not None:
            try:
                default_repr = ast.literal_eval(default)
            except Exception:
                default_repr = None
        specs.append(ParameterSpec(name=arg.arg, kind=kind, default_repr=default_repr))
    return specs


def _value_for(kind: str, variant: int) -> Any:
    if kind == "int":
        return [0, 1, 2, 5, 10, 3][variant % 6]
    if kind == "float":
        return [0.0, 1.5, 2.0, -1.0, 10.5, 0.25][variant % 6]
    if kind == "str":
        return ["", "a", "hello", "a-b=c", "ABC abc 123", "  x  "][variant % 6]
    if kind == "bool":
        return [True, False, True, False, True, False][variant % 6]
    if kind == "list_int":
        return [[], [1], [1, 2, 3], [3, 2, 1, 2], [1, 2, 3, 4, 5], [5, 4, 3, 2, 1]][
            variant % 6
        ]
    if kind == "list_str":
        return [[], ["a"], ["a", "b", "c"], ["c", "b", "a"], ["a", "a", "b"], ["x"]][
            variant % 6
        ]
    if kind == "list_float":
        return [[], [1.0], [1.0, 2.0, 3.0], [3.0, 2.0, 1.0]][variant % 4]
    if kind == "dict_str":
        return [
            {},
            {"a": 1},
            {"a": 1, "b": 2},
            {"x": "y"},
            {"k": 0, "z": 3},
            {"a": 3, "b": 2, "c": 1},
        ][variant % 6]
    if kind == "dict_int":
        return [{}, {1: 2}, {1: 2, 3: 4}, {2: 1}, {0: 0}, {1: 1, 2: 2}][variant % 6]
    if kind == "set_int":
        return [set(), {1}, {1, 2, 3}, {3, 2, 1}, {1, 2, 3, 4, 5}, {5, 4}][variant % 6]
    if kind == "object":
        return [None, {}, [], "x"]
    return [[0, 1, 2], "abc", 3, {"a": 1}, 0, [1, 2]][variant % 6]


def generate_input_vectors(
    source: str,
    function_name: str | None = None,
    *,
    count: int = DEFAULT_VECTOR_COUNT,
) -> list[list[Any]]:
    """Genere des vecteurs d'entree deterministes types/inferes."""
    node = _function_node(source, function_name)
    if isinstance(node, ast.AsyncFunctionDef):
        return []
    specs = infer_parameters(source, function_name)
    if not specs:
        return [[]]
    vectors: list[list[Any]] = []
    for variant in range(max(1, count)):
        args: list[Any] = []
        for spec in specs:
            kind = "int" if spec.kind == "ambiguous" else spec.kind
            args.append(_value_for(kind, variant))
        vectors.append(args)
    # Dédoublonne en conservant l'ordre.
    unique: list[list[Any]] = []
    seen: set[str] = set()
    for vector in vectors:
        key = json.dumps(vector, sort_keys=True, default=str)
        if key not in seen:
            seen.add(key)
            unique.append(vector)
    return unique


@dataclass(frozen=True)
class SandboxRun:
    container_name: str
    returncode: int | None
    timed_out: bool
    duration_s: float
    stdout: bytes
    stderr: bytes

    def to_trace(self) -> dict[str, Any]:
        return {
            "container_name": self.container_name,
            "returncode": self.returncode,
            "timed_out": self.timed_out,
            "duration_s": round(self.duration_s, 6),
            "stdout_sha256": hashlib.sha256(self.stdout).hexdigest(),
            "stderr_preview": self.stderr.decode("utf-8", errors="replace")[:300],
        }


class SandboxOracle:
    """Façade d'execution sandboxee Docker durcie."""

    def __init__(
        self,
        *,
        image: str = ORACLE_IMAGE,
        docker_bin: str = "docker",
        tmp_root: str | Path | None = None,
        memory: str = "256m",
        cpus: float = 1.0,
        pids_limit: int = 64,
        tmpfs_size_mb: int = 32,
        allow_pull: bool = True,
    ) -> None:
        self.image = image
        self.docker_bin = docker_bin
        self.tmp_root = Path(tmp_root) if tmp_root is not None else _ORACLE_TMP_ROOT
        self.memory = memory
        self.cpus = cpus
        self.pids_limit = pids_limit
        self.tmpfs_size_mb = tmpfs_size_mb
        self.allow_pull = allow_pull
        self._image_status: ImageStatus | None = None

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
        except SandboxUnavailableError:
            return None

    def _run_payload(self, payload: dict[str, Any], *, timeout_s: float) -> tuple[SandboxRun, dict]:
        self.ensure_image()
        self.tmp_root.mkdir(parents=True, exist_ok=True)
        with contextlib.suppress(OSError):
            os.chmod(self.tmp_root, 0o755)
        temp_dir = Path(tempfile.mkdtemp(prefix="oracle-", dir=self.tmp_root))
        try:
            os.chmod(temp_dir, 0o755)
            runner = temp_dir / "runner.py"
            input_file = temp_dir / "input.json"
            runner.write_text(_RUNNER_SOURCE, encoding="utf-8")
            input_file.write_text(
                json.dumps(payload, sort_keys=True, separators=(",", ":")),
                encoding="utf-8",
            )
            os.chmod(runner, 0o644)
            os.chmod(input_file, 0o644)
            spec = SandboxSpec(
                image=self.image,
                command=("python", "-B", "/mnt/input/runner.py"),
                ro_mounts=((str(temp_dir), "/mnt/input"),),
                timeout_s=timeout_s,
                max_output_bytes=512 * 1024,
                memory=self.memory,
                cpus=self.cpus,
                pids_limit=self.pids_limit,
                tmpfs_size_mb=self.tmpfs_size_mb,
            )
            result: SandboxResult = run_sandbox(spec, docker_bin=self.docker_bin)
        finally:
            shutil.rmtree(temp_dir, ignore_errors=True)
        run = SandboxRun(
            container_name=result.container_name,
            returncode=result.returncode,
            timed_out=result.timed_out,
            duration_s=result.duration_s,
            stdout=result.stdout,
            stderr=result.stderr,
        )
        if result.timed_out:
            return run, {"status": "timeout"}
        try:
            parsed = json.loads(result.stdout.decode("utf-8"))
        except (UnicodeDecodeError, ValueError):
            parsed = {
                "status": "harness_error",
                "error": result.stderr.decode("utf-8", errors="replace")[:500],
            }
        if not isinstance(parsed, dict):
            parsed = {"status": "harness_error", "error": "reponse JSON non objet"}
        if result.returncode not in (0, None) and parsed.get("status") == "ok":
            parsed = {
                "status": "harness_error",
                "error": f"returncode inattendu {result.returncode}",
            }
        return run, parsed

    def run_calls(
        self,
        *,
        source: str,
        function_name: str,
        vectors: list[list[Any]],
        call_timeout_s: float = 1.0,
        timeout_s: float = _DEFAULT_TIMEOUT_S,
    ) -> tuple[SandboxRun, dict[str, Any]]:
        payload = {
            "mode": "call",
            "source": source,
            "function_name": function_name,
            "vectors": vectors,
            "call_timeout_s": call_timeout_s,
        }
        return self._run_payload(payload, timeout_s=timeout_s)

    def run_cost(
        self,
        *,
        source: str,
        function_name: str,
        sizes: tuple[int, ...] | list[int] = DEFAULT_SIZES,
        timeout_s: float = _DEFAULT_COST_TIMEOUT_S,
    ) -> tuple[SandboxRun, dict[str, Any]]:
        payload = {
            "mode": "cost",
            "source": source,
            "function_name": function_name,
            "sizes": [int(size) for size in sizes],
        }
        return self._run_payload(payload, timeout_s=timeout_s)


def _sandbox_trace_fields() -> dict[str, Any]:
    return {
        "network": "none",
        "read_only": True,
        "cap_drop": "ALL",
        "security_opt": "no-new-privileges:true",
        "user": "65532:65532",
    }


def _canonical_hash(value: Any) -> str:
    text = json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def _result_signature(result: dict[str, Any]) -> tuple[str, str, str, str]:
    status = str(result.get("status"))
    if status == "return":
        value = json.dumps(result.get("value"), sort_keys=True)
        stdout = str(result.get("stdout", ""))
        args_after = str(result.get("args_after", ""))
        return ("return", value, stdout, args_after)
    if status == "exception":
        return (
            "exception",
            f"{result.get('exc_type')}::{result.get('exc_msg')}",
            str(result.get("stdout", "")),
            str(result.get("args_after", "")),
        )
    return (status, "", "", "")


def _compare_results(
    left: dict[str, Any], right: dict[str, Any]
) -> dict[str, Any]:
    left_sig = _result_signature(left)
    right_sig = _result_signature(right)
    if left_sig[0] == "timeout" or right_sig[0] == "timeout":
        return {"kind": "timeout"}
    if left_sig[0] == "return" and right_sig[0] == "return":
        if left_sig[1] != right_sig[1]:
            return {"kind": "value_divergence"}
        if left_sig[2] != right_sig[2] or left_sig[3] != right_sig[3]:
            return {"kind": "effect_divergence"}
        return {"kind": "match_return"}
    if left_sig[0] == "exception" and right_sig[0] == "exception":
        if left_sig[1] != right_sig[1]:
            return {"kind": "exception_divergence"}
        return {"kind": "match_exception"}
    return {"kind": "value_divergence"}


def evaluate_semantic_pair(
    left_source: str,
    right_source: str,
    *,
    left_name: str | None = None,
    right_name: str | None = None,
    vectors: list[list[Any]] | None = None,
    timeout_s: float = _DEFAULT_TIMEOUT_S,
    call_timeout_s: float = 1.0,
    oracle: SandboxOracle | None = None,
) -> dict[str, Any]:
    """Execute les deux variantes en sandbox isolee et attribue A..F."""
    engine = oracle if oracle is not None else SandboxOracle()
    image_status = engine.ensure_image()
    left_fn = function_name_from_source(left_source, left_name)
    right_fn = function_name_from_source(right_source, right_name)
    if vectors is None:
        vectors = generate_input_vectors(left_source, left_fn)
        right_vectors = generate_input_vectors(right_source, right_fn)
        if right_vectors and json.dumps(vectors, sort_keys=True, default=str) != json.dumps(
            right_vectors, sort_keys=True, default=str
        ):
            # Meme signature attendue; sinon on garde le plus petit ensemble commun.
            vectors = vectors[: min(len(vectors), len(right_vectors))]
    trace_base: dict[str, Any] = {
        "axis": "semantic",
        "method": "differential_blackbox_isolated_sandbox",
        "image": engine.image,
        "image_digest": image_status.digest,
        "sandbox": _sandbox_trace_fields(),
        "timeout_s": timeout_s,
    }
    if not vectors:
        trace_base.update({"reason": "aucune entree generable", "comparisons": []})
        return {
            "axis": "semantic",
            "label": "F",
            "reason": "aucune entree generable (entree indecidable)",
            "oracle_trace": trace_base,
        }
    left_run, left_payload = engine.run_calls(
        source=left_source,
        function_name=left_fn,
        vectors=vectors,
        call_timeout_s=call_timeout_s,
        timeout_s=timeout_s,
    )
    right_run, right_payload = engine.run_calls(
        source=right_source,
        function_name=right_fn,
        vectors=vectors,
        call_timeout_s=call_timeout_s,
        timeout_s=timeout_s,
    )
    left_res = left_payload.get("results") or []
    right_res = right_payload.get("results") or []
    trace = dict(trace_base)
    trace["vectors"] = vectors
    trace["left"] = {
        **left_run.to_trace(),
        "status": left_payload.get("status"),
        "python_version": left_payload.get("python_version"),
        "result_digest": _canonical_hash(left_res),
        "error": left_payload.get("error"),
    }
    trace["right"] = {
        **right_run.to_trace(),
        "status": right_payload.get("status"),
        "python_version": right_payload.get("python_version"),
        "result_digest": _canonical_hash(right_res),
        "error": right_payload.get("error"),
    }

    def _finish(label: str, reason: str, comparisons: list[dict[str, Any]]) -> dict[str, Any]:
        trace["reason"] = reason
        trace["comparisons"] = comparisons
        return {
            "axis": "semantic",
            "label": label,
            "reason": reason,
            "oracle_trace": trace,
        }

    if left_run.timed_out or right_run.timed_out:
        return _finish("F", "timeout sandbox strict", [])
    if left_payload.get("status") != "ok" or right_payload.get("status") != "ok":
        err = left_payload.get("error") or right_payload.get("error") or "harness"
        return _finish("F", f"erreur harnais/exception non comparable: {err}", [])
    if len(left_res) != len(right_res) or len(left_res) != len(vectors):
        return _finish("F", "resultats incomplets", [])

    comparisons: list[dict[str, Any]] = []
    successes = 0
    matched_exceptions = 0
    any_return = False
    value_divergences = 0
    effect_divergences = 0
    exception_divergences = 0
    timeouts = 0
    for index, (left_item, right_item) in enumerate(zip(left_res, right_res, strict=True)):
        cmp_result = _compare_results(left_item, right_item)
        kind = cmp_result["kind"]
        comparisons.append({"index": index, "kind": kind})
        if kind == "timeout":
            timeouts += 1
        if left_item.get("status") == "return" or right_item.get("status") == "return":
            any_return = True
        if kind == "match_return":
            successes += 1
        elif kind == "match_exception":
            matched_exceptions += 1
        elif kind == "value_divergence":
            value_divergences += 1
        elif kind == "effect_divergence":
            effect_divergences += 1
        elif kind == "exception_divergence":
            exception_divergences += 1
    if timeouts > 0:
        return _finish("F", "timeout pendant l'execution d'un vecteur", comparisons)
    if value_divergences + exception_divergences + effect_divergences > 0:
        if not any_return:
            return _finish(
                "F",
                "exceptions non comparables / entrees indecides sans retour exploitable",
                comparisons,
            )
        if value_divergences + exception_divergences > 0:
            return _finish(
                "D",
                "divergence de valeur ou d'exception reproduite",
                comparisons,
            )
        return _finish(
            "E",
            "meme valeur retournee mais effet observable (mutation/stdout) divergent",
            comparisons,
        )
    if successes == 0:
        return _finish(
            "F",
            "aucune entree exploitable: exceptions identiques sur tous les vecteurs",
            comparisons,
        )
    if successes >= 3 and matched_exceptions == 0:
        return _finish(
            "A",
            "equivalence exacte sur >=3 vecteurs typés distincts",
            comparisons,
        )
    if successes >= 2:
        return _finish(
            "B",
            "equivalence conditionnelle (preconditions/exceptions identiques documentees)",
            comparisons,
        )
    return _finish(
        "C",
        "equivalence observee sur un seul vecteur exploitable (couverture faible)",
        comparisons,
    )


def fit_complexity_class(
    sizes: list[int] | tuple[int, ...],
    values: list[float] | tuple[float, ...],
) -> dict[str, Any]:
    """Ajuste une classe de complexite empirique sur des mesures multi-tailles.

    Le fit log-log est volontairement robuste aux effets de cache/allocation
    des petites tailles Python: un exposant empirique legerement > 1 (cache)
    reste classe lineaire, tandis qu'un vrai quadratique reste >= 1.8.
    """
    n = len(sizes)
    if n < 2 or len(values) != n:
        raise OracleError("fit_complexity_class exige au moins deux tailles")
    clean_sizes: list[float] = []
    clean_values: list[float] = []
    for size, value in zip(sizes, values, strict=True):
        if size <= 0 or not math.isfinite(float(value)) or float(value) < 0:
            raise OracleError("mesures de cout invalides")
        clean_sizes.append(float(size))
        clean_values.append(max(float(value), 1e-12))
    xs = [math.log(x) for x in clean_sizes]
    ys = [math.log(y) for y in clean_values]
    mean_x = sum(xs) / n
    mean_y = sum(ys) / n
    numerator = sum((x - mean_x) * (y - mean_y) for x, y in zip(xs, ys, strict=True))
    denominator = sum((x - mean_x) ** 2 for x in xs)
    slope = numerator / denominator if denominator > 0 else 0.0
    growth_ratio = max(clean_values) / min(clean_values)
    if growth_ratio < 1.8 or max(clean_values) < 2e-6:
        best = "O(1)"
    elif slope < 0.5:
        best = "O(log n)"
    elif slope < 1.55:
        best = "O(n)"
    elif slope < 1.78:
        best = "O(n log n)"
    elif slope < 2.45:
        best = "O(n^2)"
    else:
        best = "O(n^k)"
    bases: dict[str, list[float]] = {
        "O(1)": [1.0] * n,
        "O(log n)": [math.log2(x) for x in clean_sizes],
        "O(n)": clean_sizes,
        "O(n log n)": [x * math.log2(x) for x in clean_sizes],
        "O(n^2)": [x * x for x in clean_sizes],
        "O(n^k)": [x * x * x for x in clean_sizes],
    }
    basis = bases[best]
    basis_denominator = sum(b * b for b in basis)
    scale = (
        sum(y * b for y, b in zip(clean_values, basis, strict=True)) / basis_denominator
        if basis_denominator > 0
        else 0.0
    )
    residual = sum(
        (y - scale * b) ** 2 for y, b in zip(clean_values, basis, strict=True)
    )
    total = sum(y * y for y in clean_values)
    relative_error = math.sqrt(residual / max(total, 1e-24))
    normalized = normalize_cost_class(best)
    return {
        "class": normalized,
        "slope": round(slope, 6),
        "growth_ratio": round(growth_ratio, 6),
        "relative_fit_error": round(relative_error, 6),
    }


def compute_cost_truth(
    reference_measurements: dict[str, dict[str, Any]],
    candidate_measurements: dict[str, dict[str, Any]],
    *,
    sizes: tuple[int, ...] | list[int] = DEFAULT_SIZES,
) -> dict[str, Any]:
    """Produit le vecteur cout verite + classe + optimalite/gap."""
    size_list = [int(size) for size in sizes]
    if not size_list:
        raise OracleError("sizes ne doit pas etre vide")
    ref_cpu = [float(reference_measurements[str(size)]["cpu_s"]) for size in size_list]
    cand_cpu = [float(candidate_measurements[str(size)]["cpu_s"]) for size in size_list]
    ref_peak = [float(reference_measurements[str(size)]["peak_bytes"]) for size in size_list]
    cand_peak = [float(candidate_measurements[str(size)]["peak_bytes"]) for size in size_list]
    ref_fit = fit_complexity_class(size_list, ref_cpu)
    cand_fit = fit_complexity_class(size_list, cand_cpu)
    ref_mem_fit = fit_complexity_class(size_list, ref_peak)
    cand_mem_fit = fit_complexity_class(size_list, cand_peak)
    ref_class = normalize_cost_class(ref_fit["class"])
    cand_class = normalize_cost_class(cand_fit["class"])
    if ref_class not in COST_CLASSES or cand_class not in COST_CLASSES:
        raise OracleError("classe de cout hors grille")
    largest = size_list[-1]
    largest_key = str(largest)
    ref_time = max(float(reference_measurements[largest_key]["cpu_s"]), 1e-12)
    cand_time = float(candidate_measurements[largest_key]["cpu_s"])
    ref_mem = max(float(reference_measurements[largest_key]["peak_bytes"]), 1.0)
    cand_mem = float(candidate_measurements[largest_key]["peak_bytes"])
    time_ratio = cand_time / ref_time
    mem_ratio = cand_mem / ref_mem
    rank_gap = max(0, cost_class_rank(cand_class) - cost_class_rank(ref_class))
    already_optimal = bool(rank_gap == 0 and time_ratio <= 2.5 and mem_ratio <= 2.5)
    score = max(1.0 + rank_gap, time_ratio, mem_ratio) - 1.0
    optimality_gap = 0.0 if already_optimal else max(0.0, score)
    return {
        "sizes": size_list,
        "complexity_class": cand_class,
        "reference_complexity_class": ref_class,
        "memory_complexity_class": cand_mem_fit["class"],
        "reference_memory_class": ref_mem_fit["class"],
        "optimality": "already_optimal" if already_optimal else "improvable",
        "already_optimal": already_optimal,
        "optimality_gap": round(optimality_gap, 6),
        "gap_details": {
            "complexity_rank_gap": rank_gap,
            "time_ratio_largest_n": round(time_ratio, 6),
            "peak_memory_ratio_largest_n": round(mem_ratio, 6),
        },
        "fit": {
            "candidate": cand_fit,
            "reference": ref_fit,
            "candidate_memory": cand_mem_fit,
            "reference_memory": ref_mem_fit,
        },
        "reference": {
            "complexity_class": ref_class,
            "fit": ref_fit,
            "measurements": reference_measurements,
        },
        "candidate": {
            "complexity_class": cand_class,
            "fit": cand_fit,
            "measurements": candidate_measurements,
        },
        "measurements": {
            "reference": reference_measurements,
            "candidate": candidate_measurements,
        },
    }


def evaluate_cost_pair(
    reference_source: str,
    candidate_source: str,
    *,
    reference_name: str | None = None,
    candidate_name: str | None = None,
    sizes: tuple[int, ...] | list[int] = DEFAULT_SIZES,
    timeout_s: float = _DEFAULT_COST_TIMEOUT_S,
    oracle: SandboxOracle | None = None,
) -> dict[str, Any]:
    """Mesure reference et candidat en sandboxes isolees sur N multi-tailles."""
    engine = oracle if oracle is not None else SandboxOracle()
    image_status = engine.ensure_image()
    ref_fn = function_name_from_source(reference_source, reference_name)
    cand_fn = function_name_from_source(candidate_source, candidate_name)
    size_list = [int(size) for size in sizes]
    trace: dict[str, Any] = {
        "axis": "cost",
        "method": "isolated_sandbox_multin_timing_tracemalloc",
        "image": engine.image,
        "image_digest": image_status.digest,
        "sandbox": _sandbox_trace_fields(),
        "timeout_s": timeout_s,
        "sizes": size_list,
    }
    if not size_list or min(size_list) <= 0:
        trace["reason"] = "tailles invalides"
        return {
            "axis": "cost",
            "label": "F",
            "reason": "tailles de cout invalides",
            "cost_truth": None,
            "oracle_trace": trace,
        }
    ref_run, ref_payload = engine.run_cost(
        source=reference_source,
        function_name=ref_fn,
        sizes=size_list,
        timeout_s=timeout_s,
    )
    cand_run, cand_payload = engine.run_cost(
        source=candidate_source,
        function_name=cand_fn,
        sizes=size_list,
        timeout_s=timeout_s,
    )
    trace["reference"] = {
        **ref_run.to_trace(),
        "status": ref_payload.get("status"),
        "python_version": ref_payload.get("python_version"),
        "error": ref_payload.get("error"),
    }
    trace["candidate"] = {
        **cand_run.to_trace(),
        "status": cand_payload.get("status"),
        "python_version": cand_payload.get("python_version"),
        "error": cand_payload.get("error"),
    }
    if ref_run.timed_out or cand_run.timed_out:
        trace["reason"] = "timeout mesure de cout"
        return {
            "axis": "cost",
            "label": "F",
            "reason": "timeout mesure de cout",
            "cost_truth": None,
            "oracle_trace": trace,
        }
    if ref_payload.get("status") != "ok" or cand_payload.get("status") != "ok":
        trace["reason"] = "erreur execution mesure de cout"
        return {
            "axis": "cost",
            "label": "F",
            "reason": "erreur execution mesure de cout",
            "cost_truth": None,
            "oracle_trace": trace,
        }
    ref_outputs = ref_payload.get("outputs", {})
    cand_outputs = cand_payload.get("outputs", {})
    if ref_outputs != cand_outputs:
        trace["reason"] = "sorties divergentes entre reference et candidat"
        trace["comparisons"] = {
            key: {"reference": ref_outputs.get(key), "candidate": cand_outputs.get(key)}
            for key in sorted(set(ref_outputs) | set(cand_outputs))
            if ref_outputs.get(key) != cand_outputs.get(key)
        }
        return {
            "axis": "cost",
            "label": "D",
            "reason": "sorties divergentes entre reference et candidat",
            "cost_truth": None,
            "oracle_trace": trace,
        }
    try:
        cost_truth = compute_cost_truth(
            ref_payload["measurements"],
            cand_payload["measurements"],
            sizes=size_list,
        )
    except (KeyError, ValueError, OracleError) as exc:
        trace["reason"] = f"mesures de cout invalides: {exc}"
        return {
            "axis": "cost",
            "label": "F",
            "reason": f"mesures de cout invalides: {exc}",
            "cost_truth": None,
            "oracle_trace": trace,
        }
    trace["reason"] = "mesures multi-tailles et equivalence de sortie ok"
    trace["cost_summary"] = {
        "complexity_class": cost_truth["complexity_class"],
        "reference_complexity_class": cost_truth["reference_complexity_class"],
        "optimality": cost_truth["optimality"],
        "optimality_gap": cost_truth["optimality_gap"],
    }
    return {
        "axis": "cost",
        "label": "A",
        "reason": "equivalence de sortie multi-tailles + vecteur cout mesuré",
        "cost_truth": cost_truth,
        "oracle_trace": trace,
    }


Oracle = SandboxOracle
differential_oracle = evaluate_semantic_pair
cost_oracle = evaluate_cost_pair


def cost_truth_summary(cost_truth: dict[str, Any] | None) -> dict[str, Any]:
    if not isinstance(cost_truth, dict):
        return {
            "complexity_class": None,
            "reference_complexity_class": None,
            "optimality": None,
            "optimality_gap": None,
        }
    return {
        "complexity_class": cost_truth.get("complexity_class"),
        "reference_complexity_class": cost_truth.get("reference_complexity_class"),
        "optimality": cost_truth.get("optimality"),
        "optimality_gap": cost_truth.get("optimality_gap"),
    }
