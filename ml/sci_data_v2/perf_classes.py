"""Classes asymptotiques ``perf_v2`` : ``classes = [cpu_class, peak_ram_class]``.

Semantique normative (``docs/research/sota-v2-perf-cost-and-abi-v2.md`` §4.2,
``class_order`` = constant, logarithmic, linear, linearithmic, quadratic,
higher_polynomial, exponential ; axes CPU **puis** pic RAM retenu) :

* ``classes[0]`` : classe de croissance du temps CPU de la region mesuree ;
* ``classes[1]`` : classe de croissance du pic d'octets supplementaires
  (``peak_extra_bytes``, ``tracemalloc``) de la meme region.

Chaque classe provient d'une derivation statique independante (gabarit
annote) **verifiee** par des mesures multi-echelles en sandbox Docker : la
classe statique est retenue seulement si l'ajustement empirique ne la rejette
pas ; sinon l'axe est masque (``None``).

Ce module fournit aussi les gabarits multi-domaines couvrant les 7 classes sur
les deux axes (dont pic RAM ``O(n^3)`` par tables DP 3D et ``O(2^n)`` par
materialisation d'ensembles de parties a ``n`` borne) et les gabarits opaques.
"""

from __future__ import annotations

import json
import math
import os
import shutil
import subprocess
import tempfile
from collections.abc import Mapping, Sequence
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from .schema import canonical_json, sha256_text

CLASS_NAMES: tuple[str, ...] = (
    "O(1)",
    "O(log n)",
    "O(n)",
    "O(n log n)",
    "O(n^2)",
    "O(n^3)",
    "O(2^n)",
)
CLASS_ORDER: tuple[str, ...] = (
    "constant",
    "logarithmic",
    "linear",
    "linearithmic",
    "quadratic",
    "higher_polynomial",
    "exponential",
)
CLASS_CODES: dict[str, int] = {name: index for index, name in enumerate(CLASS_NAMES)}
AXES: tuple[str, ...] = ("cpu", "peak_ram")
FIT_TOLERANCE = 1.30
PEAK_NOISE_FLOOR_BYTES = 512.0
MEASURE_PROTOCOL = {
    "kind": "sci_data_v2/perf_measure/v21",
    "cpu": "time.process_time_ns, median of 3 fresh calls",
    "peak": "tracemalloc peak during one call (input allocated before start)",
    "isolation": "docker python:3.13-alpine --network none --read-only "
    "--memory 1g --cpus 1 --cap-drop ALL --user 65534",
}
MEASURE_PROTOCOL_SHA = sha256_text(canonical_json(MEASURE_PROTOCOL))
DOCKER_IMAGE = "python:3.13-alpine"


def class_code(name: str | None) -> int | None:
    if name is None:
        return None
    return CLASS_CODES.get(str(name))


def _basis(code: int, n: float) -> float:
    if code == 0:
        return 1.0
    if code == 1:
        return math.log2(max(n, 2.0))
    if code == 2:
        return n
    if code == 3:
        return n * math.log2(max(n, 2.0))
    if code == 4:
        return n * n
    if code == 5:
        return n**3
    return 2.0**n


def fit_errors(
    sizes: Sequence[int], values: Sequence[float], *, floor: float = 1.0
) -> dict[int, float]:
    """Erreur relative RMS du meilleur ``a + b f(n)`` (b >= 0) par classe.

    ``floor`` borne inferieurement les mesures (resolution/bruit absolu) :
    un pic de quelques centaines d'octets n'est pas une croissance."""
    xs = [float(s) for s in sizes]
    ys = [max(1.0, float(floor), float(v)) for v in values]
    errors: dict[int, float] = {}
    for code in range(7):
        if code == 6 and max(xs) > 64:
            errors[code] = math.inf  # 2^n hors echelle : classe non ajustable
            continue
        fs = [_basis(code, x) for x in xs]
        # Moindres carres ponderes par 1/y (erreur relative).
        w = [1.0 / (y * y) for y in ys]
        sw = sum(w)
        sf = sum(wi * f for wi, f in zip(w, fs, strict=True))
        sy = sum(wi * y for wi, y in zip(w, ys, strict=True))
        sff = sum(wi * f * f for wi, f in zip(w, fs, strict=True))
        sfy = sum(wi * f * y for wi, f, y in zip(w, fs, ys, strict=True))
        det = sw * sff - sf * sf
        if code == 0 or abs(det) < 1e-30:
            a, b = sy / sw, 0.0
        else:
            b = (sw * sfy - sf * sy) / det
            a = (sy - b * sf) / sw
            if b < 0:
                a, b = sy / sw, 0.0
            if a < 0:
                a = 0.0
                b = sfy / sff if sff > 0 else 0.0
        resid = [((a + b * f) - y) / y for f, y in zip(fs, ys, strict=True)]
        errors[code] = math.sqrt(sum(r * r for r in resid) / len(resid))
    return errors


def best_class(sizes: Sequence[int], values: Sequence[float], *, floor: float = 1.0) -> int:
    errors = fit_errors(sizes, values, floor=floor)
    best = min(errors.values())
    for code in range(7):
        if errors[code] <= best * 1.05 + 1e-9:
            return code
    return min(errors, key=errors.__getitem__)


def verify_static_class(
    static_code: int | None,
    sizes: Sequence[int],
    values: Sequence[float],
    *,
    floor: float = 1.0,
) -> dict[str, Any]:
    """La classe statique est verifiee si les mesures ne la rejettent pas."""
    if static_code is None or len(sizes) < 3 or len(values) != len(sizes):
        return {"verified": False, "static": static_code, "empirical": None, "errors": {}}
    errors = fit_errors(sizes, values, floor=floor)
    best = min(errors.values())
    empirical = best_class(sizes, values, floor=floor)
    # Une courbe plate s'ajuste a toute classe (b ~ 0) : la classe statique
    # doit donc aussi etre au plus a un cran de la classe empirique la plus
    # simple compatible (croissance effectivement observee).
    ok = errors[static_code] <= best * FIT_TOLERANCE + 0.02 and abs(static_code - empirical) <= 1
    return {
        "verified": bool(ok),
        "static": static_code,
        "empirical": empirical,
        "errors": {str(k): round(v, 5) for k, v in errors.items()},
    }


# --- Gabarits multi-domaines -----------------------------------------------------


@dataclass(frozen=True)
class PerfTemplate:
    key: str
    cpu: int
    ram: int
    input_kind: str  # list | sorted | int
    sizes: tuple[int, ...]
    body: str  # corps indente de solve(data), placeholders {k} {a} {b} {c} {m}
    hotspot: str  # sous-chaine marquant la ligne chaude


PERF_TEMPLATES: tuple[PerfTemplate, ...] = (
    PerfTemplate(
        "const_formula",
        0,
        0,
        "int",
        (64, 1024, 16384, 262144, 4194304),
        "    {a} = int(data['{k}'])\n    {b} = ({a} * {c} + {m}) // 7\n    return {b} % 1000003\n",
        "{b} = ",
    ),
    PerfTemplate(
        "pow_by_squaring",
        1,
        0,
        "int",
        (64, 1024, 16384, 262144, 4194304),
        "    {a} = int(data['{k}'])\n    {b} = 1\n    base = {c}\n"
        "    while {a} > 0:\n        if {a} % 2 == 1:\n"
        "            {b} = ({b} * base) % 1000003\n"
        "        base = (base * base) % 1000003\n        {a} //= 2\n    return {b}\n",
        "while {a} > 0:",
    ),
    PerfTemplate(
        "halving_levels",
        1,
        1,
        "int",
        (64, 1024, 16384, 262144, 4194304),
        "    {a} = int(data['{k}'])\n    levels = []\n    while {a} > 0:\n"
        "        levels.append(({a} % 1000003, {a} % {m}, str({a})))\n"
        "        {a} //= 2\n    return len(levels) + sum(t[1] for t in levels)\n",
        "levels.append(",
    ),
    PerfTemplate(
        "digit_expansion",
        1,
        1,
        "int",
        (64, 1024, 16384, 262144, 4194304),
        "    {a} = int(data['{k}'])\n    digits = []\n    while {a}:\n"
        "        digits.append([{a} % 3, {a} // 3 % {m}])\n        {a} //= 3\n"
        "    return sum(d[0] + d[1] for d in digits)\n",
        "digits.append(",
    ),
    PerfTemplate(
        "bisect_lookup",
        1,
        0,
        "sorted",
        (256, 1024, 4096, 16384, 65536),
        "    from bisect import bisect_right\n    {a} = data['{k}']\n"
        "    return bisect_right({a}, {c} * 13) + bisect_right({a}, {m})\n",
        "return bisect_right(",
    ),
    PerfTemplate(
        "linear_threshold_sum",
        2,
        0,
        "list",
        (256, 1024, 4096, 16384, 65536),
        "    {b} = 0\n    for {a} in data['{k}']:\n        if {a} > {m}:\n"
        "            {b} += {a} * {c}\n    return {b}\n",
        "for {a} in data[",
    ),
    PerfTemplate(
        "prefix_sums",
        2,
        2,
        "list",
        (256, 1024, 4096, 16384, 65536),
        "    {b} = [0]\n    for {a} in data['{k}']:\n"
        "        {b}.append({b}[-1] + {a} * {c})\n    return {b}[-1] - {b}[len({b}) // 2]\n",
        "{b}.append(",
    ),
    PerfTemplate(
        "frequency_table",
        2,
        2,
        "list",
        (256, 1024, 4096, 16384, 65536),
        "    {b} = {{}}\n    for i, {a} in enumerate(data['{k}']):\n"
        "        slot = i * {c} + {a} % {m}\n"
        "        {b}[slot] = {b}.get(slot, 0) + {a}\n"
        "    return len({b})\n",
        "{b}[slot] =",
    ),
    PerfTemplate(
        "sorted_topk",
        3,
        2,
        "list",
        (256, 1024, 4096, 16384, 65536),
        "    {b} = sorted(x * {c} - {m} for x in data['{k}'])\n"
        "    return sum({b}[len({b}) // 2:])\n",
        "{b} = sorted(",
    ),
    PerfTemplate(
        "sparse_table",
        3,
        3,
        "list",
        (256, 1024, 4096, 8192, 16384),
        "    {b} = [list(data['{k}'])]\n    width = 1\n"
        "    while width * 2 <= len({b}[0]):\n        prev = {b}[-1]\n"
        "        {b}.append([min(prev[i], prev[i + width]) + {c} * 0"
        " for i in range(len(prev) - width)])\n"
        "        width *= 2\n    return sum(len(row) for row in {b})\n",
        "{b}.append([min(",
    ),
    PerfTemplate(
        "merge_levels",
        3,
        3,
        "list",
        (256, 1024, 4096, 8192, 16384),
        "    {b} = [[x * {c}] for x in data['{k}']]\n    history = [{b}]\n"
        "    while len({b}) > 1:\n        merged = []\n"
        "        for i in range(0, len({b}) - 1, 2):\n"
        "            left, right = {b}[i], {b}[i + 1]\n            out, p, q = [], 0, 0\n"
        "            while p < len(left) and q < len(right):\n"
        "                if left[p] <= right[q]:\n"
        "                    out.append(left[p])\n                    p += 1\n"
        "                else:\n                    out.append(right[q])\n"
        "                    q += 1\n            out.extend(left[p:])\n"
        "            out.extend(right[q:])\n            merged.append(out)\n"
        "        if len({b}) % 2:\n            merged.append({b}[-1])\n"
        "        {b} = merged\n        history.append({b})\n"
        "    return len(history)\n",
        "history.append(",
    ),
    PerfTemplate(
        "insertion_sort_copy",
        4,
        2,
        "list",
        (64, 128, 256, 512, 1024),
        "    {b} = list(data['{k}'])\n    for i in range(1, len({b})):\n"
        "        {a} = {b}[i]\n        j = i - 1\n"
        "        while j >= 0 and {b}[j] > {a}:\n"
        "            {b}[j + 1] = {b}[j]\n            j -= 1\n"
        "        {b}[j + 1] = {a}\n    return {b}[len({b}) // {c}]\n",
        "while j >= 0 and",
    ),
    PerfTemplate(
        "pair_residue_count",
        4,
        0,
        "list",
        (64, 128, 256, 512, 1024),
        "    {a} = data['{k}']\n    {b} = 0\n    for i in range(len({a})):\n"
        "        for j in range(i + 1, len({a})):\n"
        "            if ({a}[i] + {a}[j]) % {m} == {c}:\n                {b} += 1\n"
        "    return {b}\n",
        "for j in range(i + 1",
    ),
    PerfTemplate(
        "product_grid",
        4,
        4,
        "list",
        (32, 64, 128, 256, 512),
        "    {a} = data['{k}']\n"
        "    {b} = [[(x * y + {c}) % {m} for y in {a}] for x in {a}]\n"
        "    return sum(sum(row) for row in {b})\n",
        "{b} = [[(",
    ),
    PerfTemplate(
        "lcs_table",
        4,
        4,
        "list",
        (32, 64, 128, 256, 512),
        "    {a} = data['{k}']\n    half = len({a}) // 2\n"
        "    u, v = [x % {m} for x in {a}], [x % {m} for x in reversed({a})]\n"
        "    {b} = [[0] * (len(v) + 1) for _ in range(len(u) + 1)]\n"
        "    for i in range(1, len(u) + 1):\n        for j in range(1, len(v) + 1):\n"
        "            if u[i - 1] == v[j - 1]:\n"
        "                {b}[i][j] = {b}[i - 1][j - 1] + 1\n"
        "            else:\n                {b}[i][j] = max({b}[i - 1][j], {b}[i][j - 1])\n"
        "    return {b}[half][half] + {c} * 0\n",
        "{b} = [[0] *",
    ),
    PerfTemplate(
        "floyd_closure",
        5,
        4,
        "list",
        (16, 24, 32, 48, 64),
        "    {a} = data['{k}']\n    size = len({a})\n"
        "    {b} = [[abs({a}[i] - {a}[j]) % {m} + {c} for j in range(size)]"
        " for i in range(size)]\n"
        "    for p in range(size):\n        for i in range(size):\n"
        "            for j in range(size):\n"
        "                if {b}[i][p] + {b}[p][j] < {b}[i][j]:\n"
        "                    {b}[i][j] = {b}[i][p] + {b}[p][j]\n"
        "    return sum(map(sum, {b}))\n",
        "for j in range(size):",
    ),
    PerfTemplate(
        "triple_residue_count",
        5,
        0,
        "list",
        (16, 24, 32, 48, 64),
        "    {a} = data['{k}']\n    {b} = 0\n    n = len({a})\n"
        "    for i in range(n):\n        for j in range(i + 1, n):\n"
        "            for t in range(j + 1, n):\n"
        "                if ({a}[i] + {a}[j] + {a}[t]) % {m} == {c}:\n"
        "                    {b} += 1\n    return {b}\n",
        "for t in range(j + 1",
    ),
    PerfTemplate(
        "dp_cube",
        5,
        5,
        "list",
        (8, 12, 16, 20, 24),
        "    {a} = data['{k}']\n    n = len({a})\n"
        "    {b} = [[[0] * n for _ in range(n)] for _ in range(n)]\n"
        "    for i in range(n):\n        for j in range(n):\n"
        "            for t in range(n):\n"
        "                base = ({a}[i] * {c} + {a}[j] + {a}[t]) % {m}\n"
        "                prev = {b}[i - 1][j][t] if i else 0\n"
        "                {b}[i][j][t] = max(prev, base)\n"
        "    return {b}[n - 1][n - 1][n - 1]\n",
        "{b} = [[[0] * n",
    ),
    PerfTemplate(
        "triple_tensor",
        5,
        5,
        "list",
        (8, 12, 16, 20, 24),
        "    {a} = data['{k}']\n"
        "    {b} = [[[(x * y + z * {c}) % {m} for z in {a}] for y in {a}] for x in {a}]\n"
        "    return sum(sum(map(sum, plane)) for plane in {b})\n",
        "{b} = [[[(",
    ),
    PerfTemplate(
        "bitmask_scan",
        6,
        0,
        "list",
        (8, 10, 12, 14, 16),
        "    {a} = data['{k}']\n    n = len({a})\n    {b} = 0\n"
        "    for mask in range(1 << n):\n        total = 0\n"
        "        for i in range(n):\n            if mask >> i & 1:\n"
        "                total += {a}[i]\n"
        "        if total % {m} == {c}:\n            {b} += 1\n    return {b}\n",
        "for mask in range(1 << n):",
    ),
    PerfTemplate(
        "powerset_materialize",
        6,
        6,
        "list",
        (8, 10, 12, 14, 16),
        "    {a} = data['{k}']\n    {b} = [[]]\n    for x in {a}:\n"
        "        {b} = {b} + [s + [x * {c}] for s in {b}]\n"
        "    return sum(1 for s in {b} if sum(s) % {m} == 0)\n",
        "{b} = {b} + [s +",
    ),
    PerfTemplate(
        "bitstrings_materialize",
        6,
        6,
        "list",
        (8, 10, 12, 14, 16),
        "    from itertools import product\n    {a} = data['{k}']\n"
        "    {b} = list(product((0, 1), repeat=len({a})))\n"
        "    return sum(1 for bits in {b} if sum(bits) % {m} == {c} % {m})\n",
        "{b} = list(product(",
    ),
)
TEMPLATES_BY_KEY: dict[str, PerfTemplate] = {t.key: t for t in PERF_TEMPLATES}

OPAQUE_TEMPLATES: tuple[tuple[str, tuple[bool, bool], str], ...] = (
    (
        "opaque_io_read",
        (True, False),
        "    {a} = data['{k}']\n    with open(data['path']) as handle:\n"
        "        {b} = handle.read()\n    return len({b}) + {a}\n",
    ),
    (
        "opaque_subprocess",
        (True, False),
        "    import subprocess\n    {a} = data['{k}']\n"
        "    {b} = subprocess.run(data['argv'], capture_output=True).stdout\n"
        "    return len({b}) * {a}\n",
    ),
    (
        "opaque_eval",
        (True, True),
        "    {a} = data['{k}']\n    {b} = eval(data['expr'])\n    return {b} + {a}\n",
    ),
    (
        "opaque_dynamic_dispatch",
        (True, True),
        "    {a} = data['{k}']\n    {b} = getattr(data['backend'], data['method'])({a})\n"
        "    return {b}\n",
    ),
    (
        "opaque_native_extension",
        (False, True),
        "    import importlib\n    {a} = data['{k}']\n"
        "    ext = importlib.import_module(data['extension'])\n"
        "    {b} = ext.materialize({a})\n    return len({b})\n",
    ),
    (
        "opaque_network_client",
        (True, False),
        "    {a} = data['{k}']\n    {b} = data['client'].fetch(data['url'], limit={a})\n"
        "    return sum(len(chunk) for chunk in {b})\n",
    ),
)


def render_perf_source(body: str, *, names: Mapping[str, str], doc: str) -> str:
    text = body.format(**names)
    return f'def solve(data):\n    """{doc}"""\n{text}'


# --- Mesure Docker multi-echelles ------------------------------------------------

_RUNNER = r"""
import json, sys, time, tracemalloc, random, subprocess, os
def make(spec, n):
    rng = random.Random(spec["seed"] * 1000003 + n)
    data = {}
    for key, kind in spec["keys"].items():
        if kind == "int":
            data[key] = n
        else:
            vals = [rng.randint(0, 997) for _ in range(n)]
            data[key] = sorted(vals) if kind == "sorted" else vals
    return data
def one(job, n, data):
    ns = {}
    exec(compile(job["source"], "region.py", "exec"), ns)
    fn = ns["solve"]
    cpu = []
    for _ in range(3):
        t0 = time.process_time_ns(); w0 = time.perf_counter_ns()
        fn(data)
        cpu.append((time.process_time_ns() - t0, time.perf_counter_ns() - w0))
    tracemalloc.start()
    tracemalloc.reset_peak()
    base = tracemalloc.get_traced_memory()[0]
    fn(data)
    peak = tracemalloc.get_traced_memory()[1] - base
    tracemalloc.stop()
    cpu.sort()
    return cpu[1][0], cpu[1][1], max(0, peak)
if len(sys.argv) > 2:
    job = json.load(open(sys.argv[1]))[int(sys.argv[2])]
    out = {"id": job["id"], "sizes": [], "cpu_ns": [], "wall_ns": [], "peak": []}
    for n in job["sizes"]:
        data = job["inputs"][str(n)] if job.get("inputs") else make(job["input"], n)
        c, w, p = one(job, n, data)
        for key, value in (("sizes", n), ("cpu_ns", c), ("wall_ns", w), ("peak", p)):
            out[key].append(value)
    print(json.dumps(out))
else:
    jobs = json.load(open(sys.argv[1]))
    for index in range(len(jobs)):
        try:
            r = subprocess.run([sys.executable, __file__, sys.argv[1], str(index)],
                               capture_output=True, text=True,
                               timeout=jobs[index].get("timeout", 60))
            line = r.stdout.strip().splitlines()[-1] if r.stdout.strip() else ""
            err = {"id": jobs[index]["id"], "error": r.stderr[-300:]}
            print(line if line else json.dumps(err), flush=True)
        except subprocess.TimeoutExpired:
            print(json.dumps({"id": jobs[index]["id"], "error": "timeout"}), flush=True)
"""


def _docker_batch(jobs: Sequence[Mapping[str, Any]], tmp_root: str | None) -> list[dict[str, Any]]:
    work = tempfile.mkdtemp(prefix="sci-perf-", dir=tmp_root)
    try:
        Path(work, "jobs.json").write_text(json.dumps(list(jobs)), encoding="utf-8")
        Path(work, "runner.py").write_text(_RUNNER, encoding="utf-8")
        os.chmod(work, 0o755)
        for name in ("jobs.json", "runner.py"):
            os.chmod(Path(work, name), 0o644)
        cmd = [
            "docker",
            "run",
            "--rm",
            "--network",
            "none",
            "--read-only",
            "--tmpfs",
            "/tmp:size=64m",
            "--memory",
            "1g",
            "--cpus",
            "1",
            "--pids-limit",
            "64",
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
            DOCKER_IMAGE,
            "python",
            "-I",
            "/job/runner.py",
            "/job/jobs.json",
        ]
        budget = sum(float(job.get("timeout", 60)) for job in jobs) + 120
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=budget, check=False)
        results = []
        for line in proc.stdout.splitlines():
            try:
                results.append(json.loads(line))
            except ValueError:
                continue
        return results
    finally:
        shutil.rmtree(work, ignore_errors=True)


def measure_jobs(
    jobs: Sequence[Mapping[str, Any]],
    *,
    batch_size: int = 40,
    parallel: int = 3,
    tmp_root: str | None = None,
) -> dict[str, dict[str, Any]]:
    """Mesure CPU/pic multi-echelles de chaque job en conteneurs durcis."""
    batches = [list(jobs[i : i + batch_size]) for i in range(0, len(jobs), batch_size)]
    out: dict[str, dict[str, Any]] = {}
    with ThreadPoolExecutor(max(1, parallel)) as pool:
        for results in pool.map(lambda b: _docker_batch(b, tmp_root), batches):
            for item in results:
                if isinstance(item, dict) and "id" in item:
                    out[str(item["id"])] = item
    return out


def verify_measurement(
    measurement: Mapping[str, Any], cpu_static: int | None, ram_static: int | None
) -> dict[str, Any]:
    sizes = list(measurement.get("sizes") or [])
    cpu = verify_static_class(cpu_static, sizes, list(measurement.get("cpu_ns") or []))
    ram = verify_static_class(
        ram_static, sizes, list(measurement.get("peak") or []), floor=PEAK_NOISE_FLOOR_BYTES
    )
    return {
        "cpu": cpu,
        "peak_ram": ram,
        "classes": [
            cpu_static if cpu["verified"] else None,
            ram_static if ram["verified"] else None,
        ],
    }


__all__ = [
    "AXES",
    "CLASS_CODES",
    "CLASS_NAMES",
    "CLASS_ORDER",
    "MEASURE_PROTOCOL",
    "MEASURE_PROTOCOL_SHA",
    "OPAQUE_TEMPLATES",
    "PEAK_NOISE_FLOOR_BYTES",
    "PERF_TEMPLATES",
    "PerfTemplate",
    "TEMPLATES_BY_KEY",
    "best_class",
    "class_code",
    "fit_errors",
    "measure_jobs",
    "render_perf_source",
    "verify_measurement",
    "verify_static_class",
]
