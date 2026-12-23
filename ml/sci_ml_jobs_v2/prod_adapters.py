"""Production adapters of the Wave 4B campaign.

    python -m sci_ml_jobs_v2.cli campaign ... \\
        --adapters sci_ml_jobs_v2.prod_adapters:build_prod_adapters

Local work (CPU, 0 USD), under ``<checkpoint>.prod/``:

* rows of ``data/dup_v2`` and ``data/perf_v2`` go through ``rust_bridge`` (F2/2 features
  from ``extract_features``, instruction graphs from ``sci inspect-semantic-ir``, the
  static P0 report from ``sci estimate-resource-cost``) and are packed per (task, split)
  into raw little-endian FP32 files plus a gzip JSONL of labels;
* the F2/2 normalizer (``features.json``) is a streaming Welford pass over train only,
  with exactly the formulas of ``abi_v2.build_features``;
* the exported student is scored with ``export_onnx_v2.reference``, the formulas that
  ``parity_check_v2`` proves equal to tract, so thresholds, calibration, the single audit
  and the locked test all see what Rust will run.

Remote work (``train_worker``): one Modal L4 slice per (family, seed), at most 30 min,
packed files uploaded to a temporary Volume that ``campaign_v2.invoke_modal`` deletes in
``finally``. The ledger (BudgetRegistry, 24 USD cap, one GPU at a time) is campaign_v2's;
``preflight`` adds the declared credit and the 0 USD Spend limit.

Families: Dup B0 (BLAST coverage or MaxSim r_hmean), GBDT (LightGBM / XGBoost / CatBoost sweep),
bi-encoder + ColBERT MaxSim, relational PDG GNN (3 layers) + Graphormer (<= 128 nodes),
multimodal fusion, then the student (project / pair / span). Perf P0 (sci-cost), P1 GBDT,
P2 hierarchical GNN over loops / calls / allocations, P3 hybrid CostNet (pooled + context
-> flags + action_logit), then the student (site / cost). Teachers expose out-of-fold
train logits (two component folds), the student is distilled at T = 2.

Hotspot localization: ``extract_features`` emits ``site_spans`` aligned with the
``site`` rows (site.onnx stays [1, 32]); rust_bridge moves them to blob bytes, the top
``hotspot_logit`` site is the prediction and ``top1`` matches it against the
``hotspot_ids`` of perf_v2 (``kind:start-end``, see ``span_match``).

Route ``full-fp32`` (W6C): ``pair[0:264]`` (projected |x - y|, x * y, MaxSim v2) and the
perf ``pooled[128:256]`` chunk mean are computed by ``embed_v2`` with the exact formulas of
the Rust runtime from the pinned CodeRankEmbed vectors and the frozen bi-encoder
projection that ships as ``project.onnx``; both students share that one layer. Held-out
splits are encoded inside the stage that opens them (``Context.embed_split``, test only
after its seal). ``features.json`` keeps ``pair.mean/std[0:264] = 0 / 1``.

Known limits, all fail-closed:

* A text without a stored vector leaves its block absent (valid 0), never imputed.
* CodeRankEmbed (MIT) runs remote code: only at the pinned ``CODERANK_REVISION`` (or a
  40-hex ``SCI_CODERANK_REVISION``); ``SCI_CODERANK_REVISION=off`` falls back to the
  pinned MIT ``BAAI/bge-base-en-v1.5``.
"""

import copy
import gzip
import hashlib
import json
import math
import os
import random
import re
import shutil
import sqlite3
import struct
import subprocess
import sys
import tempfile
import time
from array import array
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from pathlib import Path

from . import abi_v2 as abi
from . import ablation_v2 as abl
from . import calibration_v2 as cal
from . import campaign_v2 as cv
from . import embed_v2, models_v2, rust_bridge
from . import export_onnx_v2 as ex

try:
    import numpy as np
except ImportError:  # pure-Python reference fallback, slower but identical formulas
    np = None

DUP_W = 2 * 328 + 8 + 2 * 16  # pair x | pair valid | modalities | span | span valid
CTX_W = 16  # context | valid
SITE_W = 64  # site | valid
CLASSES = 7
BLAST = abi.NAMES["pair"].index("r_hmean")
OPAQUE_SITE = (abi.NAMES["site"].index("opaque_cpu"), abi.NAMES["site"].index("opaque_ram"))
OPCODES = (
    "call",
    "iter",
    "literal",
    "bind",
    "load",
    "phi",
    "branch",
    "operator",
    "comprehension",
    "return",
    "subscript",
    "mem",
)
DUP_REL = {"control": "cfg", "data": "dfg", "effect": "effect"}
CODERANK = "nomic-ai/CodeRankEmbed"
# huggingface.co/api/models/nomic-ai/CodeRankEmbed, checked 2026-12-17: license mit,
# NomicBert (n_embd 768), CLS pooling, remote code shipped in the same pinned repo.
CODERANK_REVISION = "3c4b60807d71f79b43f3c4363786d9493691f8b1"
CODERANK_PIP = ("einops==0.8.1",)
T_DISTILL = 2.0
STRICT_WEIGHT = 3.0  # strict A / D pairs in the dup student loss
HARD_NEG_WEIGHT = 4.0  # hard negatives (D / E with hard_negative)
MONOTONE_PAIRS = ((3, 2), (2, 1))
MONOTONE_WEIGHT = 1.0
TEACHER_HOTSPOT_WEIGHT = 0.5  # P2-localized sites on rows without a gold hotspot
P2_CLASS_WEIGHT = 0.5  # extra KL to P2's class logits when the kept teacher is not P2
GBDT_MAX_ROWS = 200_000
BATCH = 256
SCI_WORKERS = max(1, min(8, os.cpu_count() or 1))
TAU_GRID = tuple(i / 100 for i in range(50, 100))
MAX_F_GRID = (0.1, 0.25, 0.5)
# Fixed abstention policy for the cost flags, not tuned.
MAX_OPTIMAL = 0.05
MAX_UNCERTAIN = 0.10
MAX_OPTIMAL_GRID = (MAX_OPTIMAL, 0.02, 0.01)  # never looser than the fixed policy
# Operating-point constraints on tune (never audit / test), tighter than the audit gates.
DUP_TUNE = dict(precision=0.965, hard_neg_fpr=0.015)
PERF_TUNE = dict(precision=0.96, optimal_fpr=0.015)
LAUNCH_S = 120  # image start and Volume upload, inside the reserved slice
# P10 pilot throughput sizing each family's slice, and passes over train.
RATES = dict(
    gbdt="samples",
    biencoder="pairs",
    pdg="nodes",
    fusion="samples",
    student_dup="pairs",
    P1="samples",
    P2="nodes",
    P3="samples",
    student_perf="samples",
)
# Epoch budgets of models_v2.SCHEDULES (early stopping usually ends sooner); the slice
# stays capped at campaign_v2.SLICE_MAX_S and every loop checks its deadline.
PASSES = dict(gbdt=8, P1=8) | {k: v["epochs"] for k, v in models_v2.SCHEDULES.items()}
NEEDS = dict(  # packed extras uploaded with train and tune
    biencoder=("emb",),
    pdg=("graphs",),
    student_dup=("emb",),
    P2=("graphs",),
    P3=("emb",),
    student_perf=("emb",),
)
TEMP_KEYS = (
    "pair",
    "pair_f",
    "span",
    "span_f",
    "factor",
    "action",
    "class0",
    "class1",
    "flag0",
    "flag1",
)
HOTSPOT_FAMILIES = ("P2", "P3")
STUDENT_MODALITY_DROPOUT = 0.05
# W6C dup student, tune iteration 2 (train only, no ABI change): every batch on R3 with
# the degraded R1 / R2 views as a light auxiliary term, sharper distillation, lighter
# modality dropout and same-file relations (inter_fn / intra_fn) weighted up.
DUP_MODALITY_DROPOUT = 0.02
DUP_AUX_WEIGHT = 0.25
DUP_T_DISTILL = 1.5
DUP_KL_WEIGHT = 0.3
SAME_FILE_WEIGHT = 2.5
DUP_LAYERS = ("project", "pair1", "pair2", "pair3", "span1", "span2", "span3")


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for block in iter(lambda: fh.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def sigmoid(x):
    return cal.sigmoid(x)


def logit(p, eps=1e-6):
    p = min(max(p, eps), 1 - eps)
    return math.log(p / (1 - p))


def text_key(side):
    span = side.get("function", side["region"])
    return f"{side['blob']}:{span['start_byte']}:{span['end_byte']}"


def region_key(side):
    r = side["region"]
    return f"{side['blob']}:{r['start_byte']}:{r['end_byte']}"


def span_of(value):
    if isinstance(value, dict):
        return [value["start_byte"], value["end_byte"]]
    return [int(value[0]), int(value[1])]


def fold(component, k, seed):
    return int(hashlib.sha256(f"{seed}:{component}".encode()).hexdigest(), 16) % k


def encoder_config(env=None):
    """CodeRankEmbed (MIT) at a pinned revision by default, CLS pooling over windows with
    special tokens. ``SCI_CODERANK_REVISION`` pins another 40-hex revision; ``off`` keeps
    the pinned MIT ``BAAI/bge-base-en-v1.5`` (mean pooling) of the pilot."""
    env = os.environ if env is None else env
    revision = env.get("SCI_CODERANK_REVISION", CODERANK_REVISION)
    if revision.lower() in ("off", "bge", "none"):
        return dict(cv.ENCODER)
    abi.require(
        len(revision) == 40 and all(c in "0123456789abcdef" for c in revision),
        "CodeRankEmbed revision",
    )
    return dict(
        checkpoint=CODERANK,
        revision=revision,
        width=128,
        full_max=embed_v2.FULL_MAX_TOKENS,
        license="mit",
        trust_remote_code=True,
        pooling="cls",
        pip=list(CODERANK_PIP),
    )


# ---- billing preflight -------------------------------------------------------------


def modal_apps():
    out = subprocess.run(
        ["modal", "app", "list", "--json"], capture_output=True, text=True, timeout=120, check=True
    )
    return json.loads(out.stdout or "[]")


def declared_preflight(env=None, apps=modal_apps):
    """Credit is declared by the operator, the Spend limit must be exactly 0 USD and no
    other ``sci-`` app may be running. Unused time is never refunded by the ledger."""
    env = os.environ if env is None else env
    credit, spend = env.get("SCI_MODAL_CREDIT_USD"), env.get("SCI_MODAL_SPEND_LIMIT_USD")
    abi.require(credit is not None and spend is not None, "declared credit and Spend limit")
    credit, spend = float(credit), float(spend)
    abi.require(math.isfinite(credit) and credit >= 0, "credit")
    abi.require(spend == 0.0, "Modal Spend limit must be 0 USD")
    running = 0
    for app in apps():
        name = str(app.get("Description") or app.get("description") or app.get("name") or "")
        state = str(app.get("State") or app.get("state") or "").lower()
        running += name.startswith("sci-") and state not in ("stopped", "stopping", "")
    return credit, cv.RATE, running, 0.0


# ---- F2/2 normalizer ------------------------------------------------------------------


class Stats:
    """Streaming twin of ``abi_v2.build_features``: same transform, Welford and f32."""

    def __init__(self):
        self.acc = {k: ([0] * len(v), [0.0] * len(v), [0.0] * len(v)) for k, v in abi.NAMES.items()}

    def add(self, key, row):
        count, mean, m2 = self.acc[key]
        for i, x in enumerate(abi.transform(key, row)):
            if x is not None and i not in abi.BINARY[key]:
                count[i] += 1
                d = x - mean[i]
                mean[i] += d / count[i]
                m2[i] += d * (x - mean[i])

    def features(self, train_sha256, extractor_sha256):
        obj = abi.build_features(train_sha256, extractor_sha256)
        for k, (count, mean, m2) in self.acc.items():
            obj[k]["mean"] = list(map(abi.f32, mean))
            obj[k]["std"] = [
                abi.f32(math.sqrt(v / (n or 1))) or 1 for v, n in zip(m2, count, strict=True)
            ]
        return pin_embedding_block(obj)


def pin_embedding_block(obj):
    """``pair.mean/std[0:264] = 0 / 1``: Rust's ``(x - mean) / std`` leaves the full-fp32
    block (unit-norm projections, MaxSim in [0, 1]) invariant, and no normalizer depends
    on the ``project.onnx`` it is computed with."""
    obj["pair"]["mean"][: embed_v2.PAIR_BLOCK] = [0.0] * embed_v2.PAIR_BLOCK
    obj["pair"]["std"][: embed_v2.PAIR_BLOCK] = [1.0] * embed_v2.PAIR_BLOCK
    abi.validate_features(obj)
    return obj


# ---- sci static tools -----------------------------------------------------------------


def run_sci(binary, tool, code, timeout=60):
    """One function through ``sci`` in a throwaway repository, ML disabled (static only)."""
    env = {k: v for k, v in os.environ.items() if k != "SCI_MODEL_DIR"}
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "snippet.py"
        path.write_text(code)
        subprocess.run(["git", "init", "-q"], cwd=tmp, check=True, env=env)
        subprocess.run(["git", "add", path.name], cwd=tmp, check=True, env=env)
        query = dict(
            repo=".", target=dict(path=path.name, start_byte=0, end_byte=len(code.encode()))
        )
        out = subprocess.run(
            [str(binary), "--repo-root", tmp, tool, "--input", "-", "--json"],
            input=abi.dumps(query),
            capture_output=True,
            timeout=timeout,
            check=True,
            env=env,
        )
    data = json.loads(out.stdout)["data"]
    if tool == "inspect-semantic-ir":
        ids, nodes = {}, []
        for v in data["nodes"]:
            loc = v.get("location") or {}
            ids[v["id"]] = len(nodes)
            nodes.append([v["kind"], loc.get("start_byte", 0), loc.get("end_byte", 0)])
        edges = [
            [ids[e["from"]], ids[e["to"]], e["kind"]]
            for e in data["edges"]
            if e["from"] in ids and e["to"] in ids
        ]
        return dict(nodes=nodes, edges=edges)
    hotspots = []
    for h in data.get("hotspots") or []:
        loc = (h.get("locations") or [{}])[0]
        cc = h.get("cost_class") or {}
        hotspots.append(
            dict(
                start=loc.get("start_byte"),
                end=loc.get("end_byte"),
                observed=cc.get("observed"),
                alternative=cc.get("alternative"),
                verdict=h.get("verdict"),
            )
        )
    return dict(cpu=data.get("cpu"), peak=data.get("ram_peak_extra"), hotspots=hotspots)


class SciCache:
    """SQLite memo of static tool answers keyed by (tool, text key). Failures are cached
    as null: the row is scored without that modality, never silently retried.

    With ``digests`` ({binary: sha256}, see ``rust_bridge.toolchain_digests``) every key
    carries their namespace: a recompiled ``extract_features`` (or ``graph_stream``,
    ``sci``) misses and regenerates, and rows written by an older ``extract_features``
    (or before namespacing) are purged on open. Encoder embeddings live elsewhere
    (``<checkpoint>.embed``, keyed by text sha256 and encoder revision) and are kept."""

    def __init__(self, path, binary, runner=None, digests=None):
        self.binary = binary
        self.runner = runner or run_sci
        self.db = sqlite3.connect(path, check_same_thread=False)
        self.db.execute(
            "create table if not exists cache"
            "(tool text, key text, value text, primary key(tool, key))"
        )
        self.db.execute(
            "create table if not exists binaries(namespace text primary key, digests text)"
        )
        self.digests = dict(digests or {})
        self.namespace = rust_bridge.cache_namespace(self.digests) if self.digests else None
        self.purged = 0
        if self.namespace:
            self._purge_stale()

    def _purge_stale(self):
        current = self.digests.get("extract_features")
        with self.db:
            stale = [
                ns
                for ns, d in self.db.execute("select namespace, digests from binaries")
                if json.loads(d).get("extract_features") != current
            ]
            for ns in stale:
                self.purged += self.db.execute(
                    "delete from cache where substr(tool, -17) = ?", ("@" + ns,)
                ).rowcount
                self.db.execute("delete from binaries where namespace = ?", (ns,))
            self.purged += self.db.execute("delete from cache where instr(tool, '@') = 0").rowcount
            self.db.execute(
                "insert or replace into binaries values (?, ?)",
                (self.namespace, json.dumps(self.digests, sort_keys=True)),
            )

    def tool(self, tool):
        return tool if self.namespace is None else f"{tool}@{self.namespace}"

    def put(self, tool, key, value):
        """Store one answer; the caller holds the transaction."""
        self.db.execute(
            "insert or replace into cache values (?, ?, ?)",
            (self.tool(tool), key, json.dumps(value)),
        )

    def _one(self, tool, code):
        try:
            return self.runner(self.binary, tool, code)
        except (subprocess.SubprocessError, OSError, ValueError, KeyError, TypeError):
            return None

    def many(self, tool, items):
        """items: {key: code} -> {key: answer or None}."""
        found = {}
        for key in items:
            row = self.db.execute(
                "select value from cache where tool=? and key=?", (self.tool(tool), key)
            ).fetchone()
            if row:
                found[key] = json.loads(row[0])
        missing = [k for k in items if k not in found]
        with ThreadPoolExecutor(SCI_WORKERS) as pool:
            answers = list(pool.map(lambda k: self._one(tool, items[k]), missing))
        with self.db:
            for key, value in zip(missing, answers, strict=True):
                found[key] = value
                self.put(tool, key, value)
        return found


_TOKEN = re.compile(r"\s*(sum_\{|\d+(?:\.\d+)?|[A-Za-z_][\w.]*|\*\*|\S)")
_CLASS_CODES = {
    "o(1)": 0,
    "o(logn)": 1,
    "o(n)": 2,
    "o(nlogn)": 3,
    "o(n^2)": 4,
    "o(n^3)": 5,
    "o(2^n)": 6,
}


def complexity(expr):
    """Class code (abi class_order) of a sci-cost upper bound, None when unparsable.

    Degree in the size variables: products add, sums take the max, ``sum_{x < e} f``
    adds deg(e) to deg(f), ``log`` counts apart, a variable exponent is exponential."""
    tokens = _TOKEN.findall(expr)
    if "".join(tokens) != re.sub(r"\s+", "", expr):
        return None
    pos = 0

    def peek():
        return tokens[pos] if pos < len(tokens) else None

    def take(expected=None):
        nonlocal pos
        tok = peek()
        if tok is None or (expected is not None and tok != expected):
            raise ValueError(expr)
        pos += 1
        return tok

    def plus(a, b):
        return max(a, b)

    def times(a, b):
        return (a[0] or b[0], a[1] + b[1], a[2] + b[2])

    def expression():
        d = term()
        while peek() in ("+", "-"):
            take()
            d = plus(d, term())
        return d

    def term():
        d, _ = power()
        while peek() in ("*", "/"):
            op = take()
            f, _ = power()
            d = times(d, f) if op == "*" else d
        return d

    def power():
        base, value = atom()
        if peek() in ("^", "**"):
            take()
            exp, number = atom()
            if exp != (False, 0, 0):
                return (True, 0, 0), None
            k = number if number is not None else 1
            return (base[0], base[1] * k, base[2] * k), None
        return base, value

    def atom():
        tok = take()
        if re.fullmatch(r"\d+(?:\.\d+)?", tok):
            return (False, 0, 0), float(tok)
        if tok == "(":
            d = expression()
            take(")")
            return d, None
        if tok == "sum_{":
            take()
            take("<")
            bound = expression()
            take("}")
            body, _ = power()
            return times(bound, body), None
        if re.fullmatch(r"[A-Za-z_][\w.]*", tok):
            if peek() != "(":
                return (False, 1, 0), None
            take("(")
            args = [expression()]
            while peek() == ",":
                take()
                args.append(expression())
            take(")")
            if tok.startswith("log"):
                inner = max(args)
                return (inner[0], 0, int(inner[1] > 0 or inner[2] > 0)), None
            return max(args), None
        raise ValueError(expr)

    try:
        exp, deg, logs = expression()
        if peek() is not None:
            return None
    except (ValueError, IndexError):
        return None
    if exp:
        return 6
    if deg == 0:
        return 1 if logs else 0
    if deg == 1:
        return 3 if logs else 2
    return 4 if deg == 2 else 5


def bound_class(bound):
    if not bound or bound.get("status") != "bounded" or not bound.get("upper"):
        return None
    return complexity(str(bound["upper"]))


def class_code(text):
    return _CLASS_CODES.get(re.sub(r"\s+", "", str(text or "")).lower())


def span_match(pred, gold):
    """A predicted site localizes a gold hotspot when it lies inside it (sites are single
    instructions, gold spans may cover the statement) or overlaps it with IoU >= 0.5.
    Returns a sortable score, 0 when it does not match."""
    (a, b), (c, d) = pred, gold
    if not (a < b and c < d):
        return 0.0
    overlap = max(0, min(b, d) - max(a, c))
    iou = overlap / (max(b, d) - min(a, c))
    if c <= a and b <= d:
        return 1.0 + iou
    return iou if iou >= 0.5 else 0.0


def hotspot_id(pred, gold_ids):
    """The gold id best localized by the predicted absolute span, ``miss`` otherwise."""
    if pred is None:
        return None
    best, score = None, 0.0
    for gid in gold_ids:
        m = re.fullmatch(r".*:(\d+)-(\d+)", gid)
        if not m:
            continue
        value = span_match(pred, (int(m[1]), int(m[2])))
        if value > score:
            best, score = gid, value
    return best or "miss"


def top_site(meta, output):
    """Absolute span of the site with the highest site.onnx ``hotspot_logit``, or the
    span ranked first by the graph hotspot head when the candidate ships one."""
    if "top_span" in (output or {}):
        return output["top_span"]
    logits = (output or {}).get("hotspot") or []
    spans = meta.get("site_spans") or []
    if not logits or len(logits) != len(spans):
        return None
    k = _argmax(logits)
    return spans[k][:2]


def gold_spans(gold_ids):
    out = []
    for gid in gold_ids:
        m = re.fullmatch(r".*:(\d+)-(\d+)", gid)
        if m and int(m[1]) < int(m[2]):
            out.append([int(m[1]), int(m[2])])
    return out


def ks_pvalue(a, b):
    """Two-sample Kolmogorov-Smirnov, asymptotic p-value."""
    a, b = sorted(a), sorted(b)
    if not a or not b:
        return 0.0
    i = j = 0
    d = 0.0
    while i < len(a) and j < len(b):
        x = min(a[i], b[j])
        while i < len(a) and a[i] <= x:
            i += 1
        while j < len(b) and b[j] <= x:
            j += 1
        d = max(d, abs(i / len(a) - j / len(b)))
    en = math.sqrt(len(a) * len(b) / (len(a) + len(b)))
    lam = (en + 0.12 + 0.11 / en) * d
    if lam < 1e-3:
        return 1.0
    p = 2 * sum((-1) ** (k - 1) * math.exp(-2 * k * k * lam * lam) for k in range(1, 101))
    return min(1.0, max(0.0, p))


# ---- packed splits ----------------------------------------------------------------


def _write_f32(fh, values):
    array("f", values).tofile(fh)


class Pack:
    """One packed (task, split): ``meta.jsonl.gz`` plus raw little-endian FP32 arrays."""

    def __init__(self, path):
        self.path = Path(path)
        with gzip.open(self.path / "meta.jsonl.gz", "rt") as fh:
            self.meta = [json.loads(line) for line in fh]
        self._arrays = {}

    def array(self, name):
        if name not in self._arrays:
            values = array("f")
            values.frombytes((self.path / name).read_bytes())
            self._arrays[name] = values
        return self._arrays[name]

    def dup(self, i):
        r = self.array("x.f32")[i * DUP_W : (i + 1) * DUP_W].tolist()
        return r[:328], r[328:656], r[656:664], r[664:680], r[680:696]

    def ctx(self, i):
        r = self.array("ctx.f32")[i * CTX_W : (i + 1) * CTX_W].tolist()
        return r[:8], r[8:]

    def sites(self, i):
        start, count = self.meta[i]["sites"]
        flat = self.array("sites.f32")[start * SITE_W : (start + count) * SITE_W].tolist()
        return [(flat[k : k + 32], flat[k + 32 : k + 64]) for k in range(0, len(flat), SITE_W)]

    def files(self):
        return sorted(p for p in self.path.iterdir() if p.is_file())

    # -- full-fp32 inputs (embed_v2, the Rust serving formulas)

    def emb_index(self):
        if "emb_index" not in self._arrays:
            path = self.path / "emb.jsonl.gz"
            abi.require(path.exists(), f"{self.path.name} embeddings not packed")
            with gzip.open(path, "rt") as fh:
                self._arrays["emb_index"] = [json.loads(line) for line in fh]
        return self._arrays["emb_index"]

    def window_vectors(self, entry):
        if "emb" not in self._arrays:
            self._arrays["emb"] = (self.path / "emb.f16").read_bytes()
        raw, size = self._arrays["emb"], embed_v2.EMBED_DIM * 2
        offset, count, _ = entry
        return [
            embed_v2.half_vector(raw[(offset + k) * size : (offset + k + 1) * size])
            for k in range(count)
        ]

    def full(self, weights):
        """Per row: dup (x264, valid264, mods2) blocks or perf pooled[128:256] chunk
        means under the bundle's frozen ``project`` layer, memoized per layer."""
        if getattr(self, "structural", False):
            return [None] * len(self.meta)  # structural-fp32: no encoder block is served
        key = project_digest(weights)
        cache = self._arrays.setdefault("full", {})
        if key not in cache:
            projector = embed_v2.Projector(
                self.window_vectors, weights["project_weight"], weights["project_bias"]
            )
            if self.meta and "rs" in self.meta[0]:
                flags = [m.get("reversed", False) for m in self.meta]
                cache[key] = embed_v2.dup_blocks(self.emb_index(), flags, projector)
            else:
                cache[key] = embed_v2.perf_chunks(self.emb_index(), projector)
        return cache[key]

    def dup_full(self, i, weights):
        """``dup(i)`` with pair[0:264], its validity and modalities 0..1 as Rust serves."""
        x, valid, mods, span, span_valid = (list(v) for v in self.dup(i))
        block = self.full(weights)[i]
        if block is not None:
            bx, bv, bm = block
            x[0:264], valid[0:264], mods[0:2] = bx, bv, bm
        return x, valid, mods, span, span_valid

    def ctx_full(self, i, weights):
        """(context, valid) with ``embeddings_present`` as Rust serves it."""
        context, valid = self.ctx(i)
        if self.full(weights)[i] is not None:
            context[6] = valid[6] = 1.0
        return context, valid


def project_digest(weights):
    return hashlib.sha256(
        array("f", list(weights["project_weight"]) + list(weights["project_bias"])).tobytes()
    ).hexdigest()


def view_inputs(base, masks):
    """Lower view = the base view with the rust_bridge.view_masks columns nulled."""
    x, valid, mods, span, span_valid = (list(v) for v in base)
    pair_drop, span_drop, mod_drop = masks
    for i in pair_drop:
        x[i] = valid[i] = 0.0
    for i in span_drop:
        span[i] = span_valid[i] = 0.0
    for i in mod_drop:
        mods[i] = 0.0
    return dict(x=x, valid=valid, modalities=mods), dict(span=span, span_valid=span_valid)


def _dup_record(rec):
    row = rec["row"]
    label = row["label"]
    eff = "F" if label == "B" and row.get("applicable") is False else label
    rust = rec.get("rust")
    views, rs = [], []
    for view, out in zip(row["views"], rec["views"], strict=True):
        rs.append(view["r"])
        masks = None if out["masked"] else rust_bridge.view_masks(view)
        views.append(None if masks is None else [sorted(m) for m in masks])
    base = next((v for v in rec["views"] if not v["masked"]), rec["views"][0])
    vector = (
        base["pair"] + base["pair_valid"] + base["modalities"] + base["span"] + base["span_valid"]
    )
    blast = rust["pair"][BLAST] if rust else None
    meta = dict(
        id=row["id"],
        component=row["component"],
        error=rec["error"],
        y=None if eff == "F" else int(eff in "ABC"),
        ind=int(eff == "F"),
        factor=None if row.get("factorable") is None else int(bool(row["factorable"])),
        label=eff,
        applicable=row.get("applicable", True),
        duplicate=row.get("duplicate"),
        clone_type=row.get("clone_type"),
        boilerplate=bool(row.get("boilerplate")),
        hard_negative=bool(row.get("hard_negative")),
        relation=row.get("relation"),
        query_id=row.get("query_id"),
        relevant=row.get("relevant"),
        gold=[[span_of(a), span_of(b)] for a, b in row.get("gold_pairs") or []],
        regions=[span_of(row["left"]["region"]), span_of(row["right"]["region"])],
        texts=[text_key(row["left"]), text_key(row["right"])],
        # Embedded texts: the requested regions that compare-chunks projects.
        emb=[region_key(row["left"]), region_key(row["right"])],
        reversed=bool(rec.get("reversed")),
        blast=blast,
        rs=rs,
        views=views,
    )
    return meta, vector


def _perf_record(rec, store):
    row = rec["row"]
    lo, hi = row["region"]["start_byte"], row["region"]["end_byte"]
    if "function" in row:
        start, end = row["function"]["start_byte"], row["function"]["end_byte"]
    else:
        try:
            start, end = rust_bridge.enclosing_function(store.get(row["blob"]), lo, hi)
        except (rust_bridge.BridgeError, ValueError):
            start, end = lo, hi
    try:
        ds, de = rust_bridge.def_span(store.get(row["blob"]), start, end)
    except (rust_bridge.BridgeError, ValueError):
        ds, de = start, end
    rust = rec.get("rust") or {}
    rust_opaque = any(
        s[i] == 1 for s in rust.get("site") or [] for i in OPAQUE_SITE if s[i] is not None
    )
    alternatives = row.get("alternatives") or []
    meta = dict(
        id=row["id"],
        component=row["component"],
        error=rec["error"],
        classes=list(row.get("classes") or [None, None]),
        targets=list(row.get("targets") or [None] * 5),
        optimal=row.get("optimal"),
        actionable=row.get("actionable"),
        uncertain=row.get("uncertain"),
        opaque=list(row["opaque"]),
        applicable=any(a.get("applicable") is True for a in alternatives),
        gold_ids=list(row.get("hotspot_ids") or []),
        offset=start,
        fn=f"{row['blob']}:{start}:{end}",
        # Embedded text: the function definition estimate-resource-cost projects.
        text=f"{row['blob']}:{ds}:{de}",
        masked=rec["masked"],  # runtime opaque_dominant (W5D extractors)
        sci_cost_opaque=rust.get("sci_cost_opaque"),
        rust_opaque=rust_opaque,
        site_spans=[
            [sp["start_byte"], sp["end_byte"], sp["site_id"]] for sp in rec.get("site_spans") or []
        ],
    )
    ctx = rec["context"][0] + [float(v) for v in rec["context"][1]]
    sites = [x + [float(v) for v in valid] for x, valid in rec["site"]]
    return meta, ctx, sites


# ---- local inference (ONNX reference formulas) ------------------------------------


def run_graph(name, weights, inputs, chunk=1024):
    """Batched ``export_onnx_v2.reference``; flat output lists per input row."""
    out = []
    for start in range(0, len(inputs), chunk):
        part = inputs[start : start + chunk]
        if np is not None:
            x = {k: np.asarray([d[k] for d in part], dtype=np.float32) for k in ex.INPUTS[name]}
            y = {
                k: np.asarray(v).reshape(len(part), -1)
                for k, v in ex.reference(name, weights, x).items()
            }
            out.extend({k: v[i].tolist() for k, v in y.items()} for i in range(len(part)))
        else:
            for d in part:
                y = ex.reference(name, weights, {k: d[k] for k in ex.INPUTS[name]})
                out.append({k: [float(t) for t in v] for k, v in y.items()})
    return out


def dup_outputs(pack, weights):
    """Per row: [(r, pair logits[2], span logits[3])] over unmasked views R1..R3, r ascending.

    Inputs are the full-fp32 rows Rust serves: pair[0:264] from the packed encoder
    windows and the bundle's own ``project`` layer (``Pack.dup_full``)."""
    jobs = []
    for i, m in enumerate(pack.meta):
        base = None
        for r, masks in zip(m["rs"], m["views"], strict=True):
            if r >= 1 and masks is not None:
                base = base or pack.dup_full(i, weights)
                pair, span = view_inputs(base, masks)
                jobs.append((i, r, pair, span))
    pair = run_graph("pair", weights, [p for _, _, p, _ in jobs])
    span = run_graph("span", weights, [dict(p, **s) for _, _, p, s in jobs])
    out = [[] for _ in pack.meta]
    for (i, r, _, _), a, b in zip(jobs, pair, span, strict=True):
        out[i].append((r, a["logits"], b["span_logits"]))
    for views in out:
        views.sort(key=lambda v: v[0])
    return out


def cost_pooled(hidden, chunks):
    """``build_cost_features_with_embeddings``: [mean hidden | max hidden | chunk mean]."""
    pooled, _ = abi.pool(hidden, [])
    if chunks is not None:
        pooled[128:256] = chunks
    return pooled


def perf_outputs(pack, weights):
    """Per row: cost outputs, or None when the opaque dominant masks the record.

    pooled[128:256] and ``embeddings_present`` follow Rust's full-fp32 cost features."""
    site_jobs, rows = [], []
    for i, m in enumerate(pack.meta):
        if m["masked"]:
            rows.append(None)
            continue
        sites = pack.sites(i)
        rows.append((i, len(site_jobs), len(sites)))
        site_jobs.extend(dict(site=x, valid=v) for x, v in sites)
    site_out = run_graph("site", weights, site_jobs)
    hidden = [o["hidden"] for o in site_out]
    chunks = pack.full(weights)
    cost_in, index = [], []
    for k, item in enumerate(rows):
        if item is None:
            continue
        i, start, n = item
        pooled = cost_pooled(hidden[start : start + n], chunks[i])
        context, valid = pack.ctx_full(i, weights)
        cost_in.append(dict(pooled=pooled, context=context, valid=valid))
        index.append(k)
    out = [None] * len(rows)
    for k, y in zip(index, run_graph("cost", weights, cost_in), strict=True):
        _, start, n = rows[k]
        out[k] = dict(y, hotspot=[o["hotspot_logit"][0] for o in site_out[start : start + n]])
    return out


def _vote(views, policy, head):
    """Cascade R3 -> R2 -> R1 -> R0 with ``previous`` chaining, as served.

    ``head`` is "pair" (logits) or "span" (span_logits): clone / local, indeterminate."""
    votes = {}
    previous = None
    k = 1 if head == "pair" else 2
    logits = [(v[k][0], v[k][1]) for v in views]
    for k in range(len(logits), 0, -1):
        previous = votes[k] = cal.aggregate(logits[:k], policy, previous)
    votes[0] = cal.Vote()
    return votes


def _student_policy(temps, key):
    return dict(temps[key], q_r0_r3=[1.0] * 4, tau=1.0, max_f=1.0)


# ---- metric rows ---------------------------------------------------------------------


def dup_rows(pack, scores, threshold=0.5):
    """METRICS rows from per-row scores {p, factor} (None: no prediction, alert off)."""
    rows, queries = [], defaultdict(list)
    for i, (m, s) in enumerate(zip(pack.meta, scores, strict=True)):
        p = (s or {}).get("p")
        alert = p is not None and p >= threshold
        f = (s or {}).get("factor")
        regions = [tuple(r) for r in m["regions"] if r[0] < r[1]]
        gold = [tuple(map(tuple, g)) for g in m["gold"] if all(a < b for a, b in g)]
        pred = [tuple(regions)] if alert and len(regions) == 2 else []
        span = abl.span_f1(pred, gold, intra=m["relation"] == "intra_fn")
        r = dict(
            id=m["id"],
            component=m["component"],
            y=None if m["y"] is None else bool(m["y"]),
            alert=alert,
            label=m["label"],
            clone_type=m["clone_type"],
            boilerplate=m["boilerplate"] and m["y"] is not None,
            factorable=None if m["factor"] is None else bool(m["factor"]),
            factor_alert=alert and (f is None or f >= 0.5),
            span_tp=span["tp"],
            span_fp=span["fp"],
            span_fn=span["fn"],
        )
        if p is not None:
            r["p"] = min(1.0, max(0.0, float(p)))
        rows.append(r)
        if m["query_id"]:
            queries[m["query_id"]].append(i)
    for idx in queries.values():
        ranking = sorted(idx, key=lambda i: -rows[i].get("p", -1.0))
        gold = [i for i in idx if pack.meta[i]["relevant"]]
        if gold:
            rows[idx[0]]["recall10"] = abl.recall_at_10([(ranking, gold)])["recall10"]
    return rows


def perf_rows(pack, preds):
    """METRICS rows from {cpu, peak, action, hotspot}. Opaque dominant abstains."""
    rows = []
    for m, s in zip(pack.meta, preds, strict=True):
        # Served abstention only (runtime opaque_dominant); ground-truth opacity never
        # gates a prediction. Abstained rows keep their labels and count as misses.
        s = {} if s is None or m["masked"] else s
        r = dict(id=m["id"], component=m["component"])
        for axis, y in zip(("cpu", "peak"), m["classes"], strict=True):
            if y is not None:
                r[axis] = (y, s.get(axis))
        if m["actionable"] is not None:
            r["action_y"] = bool(m["actionable"])
            r["action_alert"] = bool(s.get("action"))
        if m["gold_ids"] and not any(m["opaque"]):
            r["hotspot_gold"] = m["gold_ids"]
            r["hotspot"] = hotspot_id(s.get("hotspot"), m["gold_ids"])
        rows.append(r)
    return rows


def _argmax(values):
    return max(range(len(values)), key=values.__getitem__) if values else None


def student_dup_scores(outputs):
    scores = []
    for views in outputs:
        if not views:
            scores.append(None)
            continue
        _, pair, span = views[-1]
        scores.append(dict(p=sigmoid(pair[0]), ind=sigmoid(pair[1]), factor=sigmoid(span[2])))
    return scores


def student_perf_preds(pack, outputs):
    preds = []
    for m, o in zip(pack.meta, outputs, strict=True):
        if o is None:
            preds.append(None)
            continue
        c = o["classes"]
        preds.append(
            dict(
                cpu=_argmax(c[:CLASSES]),
                peak=_argmax(c[CLASSES:]),
                action=sigmoid(o["action_logit"][0]) >= 0.5,
                hotspot=top_site(m, o),
            )
        )
    return preds


def select_operating_point(grid, evaluate, *, min_precision, max_fpr):
    """Max F1 under ``precision >= min_precision`` and ``fpr <= max_fpr``.

    ``evaluate(params)`` returns {tp, f1, precision, fpr}. Ties keep the first grid point.
    When no point is feasible (a weak seed), the controlled fallback is the point closest
    to the constraints (summed shortfall), then the best F1; ``feasible`` says which."""
    best = closest = None
    for params in grid:
        st = evaluate(params)
        if not st["tp"]:
            continue
        fpr = st["fpr"] or 0.0
        gap = max(0.0, min_precision - st["precision"]) + max(0.0, fpr - max_fpr)
        if gap <= 0:
            if best is None or st["f1"] > best[1]["f1"]:
                best = (params, st)
        elif closest is None or (gap, -st["f1"]) < closest[2]:
            closest = (params, st, (gap, -st["f1"]))
    if best is not None:
        return best[0], dict(best[1], feasible=True)
    if closest is not None:
        return closest[0], dict(closest[1], feasible=False)
    return None, dict(feasible=False, tp=0)


def dup_thresholds(pack, outputs, report=None):
    """(pair_tau, pair_max_f, span_tau, factor_tau) chosen on tune at T = 1.

    Strict F1 is maximized under precision >= 0.965 and hard-negative FPR <= 0.015."""
    rows = [(m, v[-1]) for m, v in zip(pack.meta, outputs, strict=True) if v and m["y"] is not None]
    grid = [(tau, max_f) for max_f in MAX_F_GRID for tau in TAU_GRID]

    def head_stats(head):
        population = [(m, v) for m, v in rows if head == 2 or m["label"] in "AD"]
        hard = [v for m, v in rows if m["label"] in "DE" and m["hard_negative"]]

        def alert(v, tau, max_f):
            return sigmoid(v[head][0]) >= tau and sigmoid(v[head][1]) <= max_f

        def evaluate(params):
            st = abl.binary((bool(m["y"]), alert(v, *params)) for m, v in population)
            fpr = abl.mean(alert(v, *params) for v in hard)
            return dict(tp=st["tp"], f1=st["f1"], precision=st["precision"], fpr=fpr)

        params, st = select_operating_point(
            grid, evaluate, min_precision=DUP_TUNE["precision"], max_fpr=DUP_TUNE["hard_neg_fpr"]
        )
        return (params or (0.99, MAX_F_GRID[0])), st

    (pair_tau, pair_max_f), pair_st = head_stats(1)
    (span_tau, span_max_f), span_st = head_stats(2)
    factor = [(m, v) for m, v in rows if m["factor"] is not None]

    def factor_f1(t):
        return abl.binary((bool(m["factor"]), sigmoid(v[2][2]) >= t) for m, v in factor)["f1"]

    if report is not None:
        report.update(pair=pair_st, span=span_st, constraints=dict(DUP_TUNE))
    return dict(
        pair_tau=pair_tau,
        pair_max_f=pair_max_f,
        span_tau=span_tau,
        span_max_f=span_max_f,
        factor_tau=max(TAU_GRID, key=lambda t: (factor_f1(t), -t)),
    )


def perf_thresholds(pack, outputs, report=None):
    """Action tau (and a max_optimal no looser than the fixed policy) chosen on tune.

    Actionable F1 is maximized under precision >= 0.96 and optimal FPR <= 0.015, with the
    served gate of ``sci-ml``: no runtime opaque dominant (rows already dropped), action,
    optimal and uncertain flags. Ground-truth applicability is never read."""
    rows = [
        (m, o) for m, o in zip(pack.meta, outputs, strict=True) if o is not None and not m["masked"]
    ]
    grid = [(tau, mo) for mo in MAX_OPTIMAL_GRID for tau in TAU_GRID]

    def alert(m, o, tau, max_optimal):
        optimal, uncertain = (sigmoid(z) for z in o["flags"])
        return (
            sigmoid(o["action_logit"][0]) >= tau
            and optimal < max_optimal
            and uncertain <= MAX_UNCERTAIN
        )

    def evaluate(params):
        st = abl.action_scores(
            (bool(m["actionable"]), alert(m, o, *params), True)
            for m, o in rows
            if m["actionable"] is not None
        )
        fpr = abl.mean(alert(m, o, *params) for m, o in rows if m["optimal"])
        return dict(tp=st["tp"], f1=st["f1"], precision=st["precision"], fpr=fpr)

    params, st = select_operating_point(
        grid, evaluate, min_precision=PERF_TUNE["precision"], max_fpr=PERF_TUNE["optimal_fpr"]
    )
    action_tau, max_optimal = params or (0.99, MAX_OPTIMAL)
    if report is not None:
        report.update(action=st, constraints=dict(PERF_TUNE))
    return dict(action_tau=action_tau, max_optimal=max_optimal, max_uncertain=MAX_UNCERTAIN)


# ---- remote (Modal L4) -------------------------------------------------------------


class RemotePack:
    def __init__(self, path):
        self.path = Path(path)
        with gzip.open(self.path / "meta.jsonl.gz", "rt") as fh:
            self.meta = [json.loads(line) for line in fh]
        self.components = [m["component"] for m in self.meta]
        self.x = self._load("x.f32", DUP_W)
        self.ctx = self._load("ctx.f32", CTX_W)
        self.sites = self._load("sites.f32", SITE_W)
        self.emb = self._load("emb.f16", 768, "<f2")
        self.emb_index = self._lines("emb.jsonl.gz")
        self.graphs = self._lines("graphs.jsonl.gz")

    def _load(self, name, width, dtype="<f4"):
        path = self.path / name
        if not path.exists():
            return None
        return np.fromfile(path, dtype=dtype).reshape(-1, width)

    def _lines(self, name):
        path = self.path / name
        if not path.exists():
            return None
        rows = []
        with gzip.open(path, "rt") as fh:
            for line in fh:
                row = json.loads(line)
                if name == "graphs.jsonl.gz":
                    # Apply the same node cap before retaining the whole split.
                    # graph_tensors applies the tighter pair cap again.
                    for g in row:
                        if g and len(g["nodes"]) > 128:
                            g["nodes"] = g["nodes"][:128]
                            g["edges"] = [e for e in g["edges"] if max(e[:2]) < 128]
                rows.append(row)
        return rows

    def labels(self, key):
        return np.array(
            [np.nan if m[key] is None else float(m[key]) for m in self.meta], dtype=np.float32
        )


def _split(idx, components, seed):
    """Inner validation (one tenth of components) for early stopping, never tune."""
    val = [i for i in idx if fold(components[i], 10, seed + 1) == 0]
    if not val or len(val) == len(idx):
        val = idx[:: max(2, len(idx) // max(1, len(idx) // 10))][: max(1, len(idx) // 10)]
    held = set(val)
    return [i for i in idx if i not in held], val


def _train(modules, step, validate, deadline, *, family=None, **overrides):
    """models_v2.fit_epochs: warmup + CosineAnnealingLR + clipping, bounded by deadline."""
    from . import models_v2 as models

    return models.fit_epochs(modules, step, validate, deadline=deadline, family=family, **overrides)


def _crossfit(pack, seed, deadline, build, fit, score, *, ensemble=False):
    """Two component folds: out-of-fold train scores, tune = mean of both fold models.

    ``ensemble``: ``score`` takes the list of fold models and averages their logits
    itself, so a hotspot span is the argmax of averaged site logits (an actual site),
    never the column mean of two different spans."""
    folds = [fold(c, 2, seed) for c in pack.components]
    n = len(pack.meta)
    oof, tune, info, models = None, [], [], []
    for f in (0, 1):
        stop = deadline if f else time.monotonic() + (deadline - time.monotonic()) / 2
        model = build()
        train = [i for i in range(n) if folds[i] != f]
        held = [i for i in range(n) if folds[i] == f]
        info.append(fit(model, train, stop))
        part = score(model, "train", held)
        if oof is None:
            oof = np.full((n, part.shape[1]), np.nan, dtype=np.float32)
        oof[held] = part
        if not ensemble:
            tune.append(score(model, "tune", None))
        models.append(model)
    if ensemble:
        return oof, score(models, "tune", None), info, models
    with np.errstate(invalid="ignore"):
        mean = np.nanmean(np.stack(tune), axis=0) if len(tune) else None
    return oof, mean, info, models


def _distill(logits, labels, teacher=None, T=T_DISTILL, weight=None, kl_weight=None):
    """BCE + ``kl_weight`` (default 0.5 T^2) KL to finite teacher logits, both masked and
    row-weighted."""
    import torch
    from torch.nn import functional as F

    from . import models_v2 as models

    loss = models.masked_mean(
        F.binary_cross_entropy_with_logits(logits, labels.nan_to_num(), reduction="none"),
        labels.isfinite(),
        weight,
    )
    if teacher is not None and bool(teacher.isfinite().any()):

        def dist(z):
            return torch.stack([torch.zeros_like(z), z / T], -1)

        kl = F.kl_div(
            dist(logits).log_softmax(-1), dist(teacher.nan_to_num()).softmax(-1), reduction="none"
        ).sum(-1)
        k = 0.5 * T * T if kl_weight is None else kl_weight
        loss = loss + k * models.masked_mean(kl, teacher.isfinite(), weight)
    return loss


def _expand(prob, classes, k):
    out = np.zeros((len(prob), k), dtype=np.float32)
    out[:, classes] = prob
    return out


def _fit_classes(engine, depth, x, y, xv, yv, seed, device):
    from . import models_v2 as models

    classes = sorted(set(y.tolist()))
    if len(classes) < 2:
        return None
    enc = {c: j for j, c in enumerate(classes)}
    keep = np.isin(yv, classes)
    if not keep.any():
        xv, yv, keep = x, y, np.ones(len(y), dtype=bool)
    ye = np.array([enc[v] for v in y.tolist()])
    yve = np.array([enc[v] for v in yv[keep].tolist()])
    try:
        model = models.fit_gbdt(engine, depth, (x, ye), (xv[keep], yve), seed, len(classes), device)
    except Exception as exc:  # noqa: BLE001 - a library refusing one config (e.g. CatBoost on
        # constant columns) skips that config only; an empty sweep still fails the slice.
        print(f"gbdt {engine}/{depth} skipped: {str(exc)[:200]}", file=sys.stderr)
        return None
    return model, classes


def _gbdt_matrix(pack, task):
    if task == "dup":
        return pack.x
    rows = []
    for m, c in zip(pack.meta, pack.ctx, strict=True):
        start, n = m["sites"]
        s = pack.sites[start : start + n]
        empty = np.zeros(SITE_W, dtype=np.float32)
        rows.append(np.concatenate([c, s.mean(0) if n else empty, s.max(0) if n else empty, [n]]))
    return np.stack(rows).astype(np.float32)


def _int(x):
    return None if x is None else int(bool(x))


GBDT_TARGETS = dict(
    dup=dict(clone=(lambda m: m["y"], 2), ind=(lambda m: m["ind"], 2)),
    perf=dict(
        cpu=(lambda m: None if m["masked"] else m["classes"][0], CLASSES),
        peak=(lambda m: None if m["masked"] else m["classes"][1], CLASSES),
        action=(lambda m: None if m["masked"] else _int(m["actionable"]), 2),
    ),
)


def _gbdt(data, p, device, deadline):
    task, seed = p["task"], int(p["seed"])
    tr, tu = data["train"], data["tune"]
    x, xt = _gbdt_matrix(tr, task), _gbdt_matrix(tu, task)
    out = dict(tune={}, train={}, configs={})
    for name, (get, k) in GBDT_TARGETS[task].items():
        idx = [i for i, m in enumerate(tr.meta) if get(m) is not None]
        idx = sorted(idx, key=lambda i: fold(tr.components[i], 1 << 30, seed))[:GBDT_MAX_ROWS]
        idx.sort()
        if len({get(tr.meta[i]) for i in idx}) < 2:
            out["tune"][name] = out["train"][name] = None
            continue
        fit_idx, val_idx = _split(idx, tr.components, seed)
        y = np.array([get(m) for m in tr.meta], dtype=object)
        best = None
        for engine in ("lightgbm", "xgboost", "catboost"):
            for depth in (4, 6):
                if best is not None and time.monotonic() > deadline:
                    break
                fitted = _fit_classes(
                    engine,
                    depth,
                    x[fit_idx],
                    y[fit_idx].astype(int),
                    x[val_idx],
                    y[val_idx].astype(int),
                    seed,
                    device,
                )
                if fitted is None:
                    continue
                model, classes = fitted
                prob = _expand(model.predict_proba(x[val_idx]), classes, k)
                truth = y[val_idx].astype(int)
                loss = -float(np.mean(np.log(np.clip(prob[np.arange(len(truth)), truth], 1e-7, 1))))
                sweep = out.setdefault("sweep", {}).setdefault(engine, {})
                if name not in sweep or loss < sweep[name]["loss"]:
                    sweep[name] = dict(
                        loss=loss,
                        depth=depth,
                        tune=_expand(model.predict_proba(xt), classes, k).tolist(),
                    )
                if best is None or loss < best[0]:
                    best = (loss, engine, depth, model, classes)
        abi.require(best is not None, "gbdt")
        loss, engine, depth, model, classes = best
        out["configs"][name] = dict(engine=engine, depth=depth, validation_logloss=loss)
        out["tune"][name] = _expand(model.predict_proba(xt), classes, k).tolist()
        oof = _expand(model.predict_proba(x), classes, k)  # unlabelled rows: full model
        folds = np.array([fold(tr.components[i], 2, seed) for i in idx])
        for f in (0, 1):
            a = [i for i, g in zip(idx, folds, strict=True) if g != f]
            b = [i for i, g in zip(idx, folds, strict=True) if g == f]
            if not a or not b:
                continue
            fa, va = _split(a, tr.components, seed)
            fitted = _fit_classes(
                engine, depth, x[fa], y[fa].astype(int), x[va], y[va].astype(int), seed, device
            )
            if fitted is not None:
                oof[b] = _expand(fitted[0].predict_proba(x[b]), fitted[1], k)
        out["train"][name] = oof.tolist()
    return out


def _windows(pack, i, side, device):
    import torch

    entry = pack.emb_index[i][side] if pack.emb_index else None
    if entry is None:
        return None
    offset, count, masses = entry
    vectors = torch.from_numpy(pack.emb[offset : offset + count].astype(np.float32))
    return vectors.to(device), torch.tensor(masses, dtype=torch.float32, device=device)


def _biencoder(data, p, device, deadline):
    import torch
    from torch import nn
    from torch.nn import functional as F
    from torch.nn.utils.rnn import pad_sequence

    seed = int(p["seed"])
    tr = data["train"]
    y = tr.labels("y")

    class Bi(nn.Module):
        def __init__(self):
            super().__init__()
            self.project = nn.Linear(768, 128)
            self.head = nn.Linear(3, 1)

        def forward(self, pack, rows):
            def side(k):
                entries = [pack.emb_index[i][k] for i in rows]
                vectors = pad_sequence(
                    [torch.from_numpy(pack.emb[o : o + n]) for o, n, _ in entries], batch_first=True
                ).to(device, dtype=torch.float32)
                masses = pad_sequence(
                    [torch.tensor(m, dtype=torch.float32) for _, _, m in entries], batch_first=True
                ).to(device)
                return F.normalize(self.project(F.normalize(vectors, dim=-1)), dim=-1), masses

            a, ma = side(0)
            b, mb = side(1)
            sim = a @ b.transpose(1, 2)

            def directed(scores, mass, other):
                best = scores.masked_fill(other[:, None, :] == 0, -torch.inf).amax(-1).clamp_min(0)
                return (best * mass).sum(-1) / mass.sum(-1)

            x, y = directed(sim, ma, mb), directed(sim.transpose(1, 2), mb, ma)
            return self.head(
                torch.stack([x, y, 2 * x * y / (x + y).clamp_min(1e-12)], dim=1)
            ).squeeze(-1)

    def score(model, split, idx):
        pack = data[split]
        idx = range(len(pack.meta)) if idx is None else idx
        out = np.full((len(idx), 1), np.nan, dtype=np.float32)
        valid = [j for j, i in enumerate(idx) if all(pack.emb_index[i])]
        with torch.no_grad():
            for start in range(0, len(valid), 32):
                js = valid[start : start + 32]
                out[js, 0] = model(pack, [idx[j] for j in js]).cpu().numpy()
        return out

    def fit(model, idx, stop):
        usable = [i for i in idx if np.isfinite(y[i]) and all(tr.emb_index[i])]
        abi.require(usable, "biencoder support")
        train, val = _split(usable, tr.components, seed)

        def loss(rows):
            logits = torch.cat([model(tr, rows[i : i + 32]) for i in range(0, len(rows), 32)])
            target = torch.tensor(y[rows], device=device)
            return F.binary_cross_entropy_with_logits(logits, target)

        def step():
            order = train[:]
            random.Random(seed).shuffle(order)
            for s in range(0, len(order), 32):
                yield loss(order[s : s + 32])

        return _train([model], step, lambda: loss(val), stop, family="biencoder")

    oof, tune, info, fitted = _crossfit(tr, seed, deadline, lambda: Bi().to(device), fit, score)
    project = fitted[0].project
    return dict(
        train=oof.tolist(),
        tune=tune.tolist(),
        project=dict(
            weight=project.weight.detach().float().cpu().flatten().tolist(),
            bias=project.bias.detach().float().cpu().tolist(),
        ),
        fits=info,
    )


def _distances(n, edges):
    adjacency = [[] for _ in range(n)]
    for a, b in edges:
        adjacency[a].append(b)
    dist = [[129] * n for _ in range(n)]
    for s in range(n):
        dist[s][s] = 0
        frontier = [s]
        while frontier:
            nxt = []
            for u in frontier:
                for v in adjacency[u]:
                    if dist[s][v] == 129:
                        dist[s][v] = min(129, dist[s][u] + 1)
                        nxt.append(v)
            frontier = nxt
    return dist


def graph_tensors(graphs, perf, device):
    """Pilot node features (exact opcode segments) and relation groups, <= 128 nodes."""
    import torch

    parts = [g for g in graphs or [] if g and g["nodes"]]
    if not parts:
        return None
    kinds, edges = [], defaultdict(list)
    for g in parts:
        nodes = g["nodes"][: 128 // len(parts)]
        base = len(kinds)
        kinds.extend(nodes)
        for a, b, rel in g["edges"]:
            if a < len(nodes) and b < len(nodes):
                key = rust_bridge.relation(nodes[b][0], rel) if perf else DUP_REL.get(rel, "pdg")
                edges[key].append((base + a, base + b))
    x = torch.tensor(
        [
            [float(s in tokens) for s in OPCODES]
            for tokens in (rust_bridge.opcode_tokens(k) for k, _, _ in kinds)
        ],
        device=device,
    )
    index = {k: torch.tensor(v, dtype=torch.long, device=device).T for k, v in edges.items() if v}
    dist = torch.tensor(
        _distances(len(kinds), [e for v in edges.values() for e in v]),
        dtype=torch.uint8,
        device=device,
    )
    return x, index, dist, kinds


def _graph_batch(graphs, device, attention=False):
    """Disjoint union for message passing, with independent attention masks."""
    import torch

    lengths = [len(g[0]) for g in graphs]
    offset = 0
    edges = defaultdict(list)
    for x, idx, _, _ in graphs:
        for rel, v in idx.items():
            edges[rel].append(v + offset)
        offset += len(x)
    merged = {r: torch.cat(v, dim=1).to(device) for r, v in edges.items()}
    distance = None
    if attention:
        n = max(lengths)
        distance = torch.zeros((len(graphs), n, n), dtype=torch.long)
        for j, g in enumerate(graphs):
            distance[j, : lengths[j], : lengths[j]] = g[2]
        distance = distance.to(device)
    return torch.cat([g[0] for g in graphs]).to(device), merged, distance, lengths


def _pdg(data, p, device, deadline):
    import torch
    from torch import nn
    from torch.nn import functional as F

    from . import models_v2 as models

    seed = int(p["seed"])
    tr = data["train"]
    # The fused eval path treats a learned floating-point distance bias
    # as a boolean exclusion mask. Use the same additive attention in both modes.
    torch.backends.mha.set_fastpath_enabled(False)
    y = tr.labels("y")
    cache = {}
    for split, pack in data.items():
        if not hasattr(pack, "pdg_cache"):
            pack.pdg_cache = [graph_tensors(g, False, "cpu") for g in pack.graphs]
            pack.graphs = None
        cache[split] = pack.pdg_cache

    class Pdg(nn.Module):
        def __init__(self):
            super().__init__()
            self.gnn = models.graph_encoder(len(OPCODES))
            self.attention = models.graph_encoder(len(OPCODES), graphormer=True)
            self.head = nn.Linear(256, 1)

        def forward(self, graphs):
            x, edges, dist, lengths = _graph_batch(graphs, device, True)
            h = torch.cat([self.gnn(x, edges), self.attention(x, edges, dist, lengths)], dim=1)
            pooled = torch.segment_reduce(h, "mean", lengths=torch.tensor(lengths, device=device))
            return self.head(pooled).squeeze(-1)

    def score(model, split, idx):
        graphs = cache[split]
        idx = range(len(graphs)) if idx is None else idx
        out = np.full((len(idx), 1), np.nan, dtype=np.float32)
        valid = [j for j, i in enumerate(idx) if graphs[i] is not None]
        with torch.no_grad():
            for start in range(0, len(valid), 32):
                js = valid[start : start + 32]
                out[js, 0] = model([graphs[idx[j]] for j in js]).cpu().numpy()
        return out

    def fit(model, idx, stop):
        usable = [i for i in idx if np.isfinite(y[i]) and cache["train"][i] is not None]
        abi.require(usable, "pdg support")
        train, val = _split(usable, tr.components, seed)

        def loss(rows):
            logits = torch.cat(
                [
                    model([cache["train"][i] for i in rows[k : k + 32]])
                    for k in range(0, len(rows), 32)
                ]
            )
            return F.binary_cross_entropy_with_logits(logits, torch.tensor(y[rows], device=device))

        def step():
            order = train[:]
            random.Random(seed).shuffle(order)
            for s in range(0, len(order), 32):
                yield loss(order[s : s + 32])

        return _train([model], step, lambda: loss(val), stop, family="pdg")

    oof, tune, info, _ = _crossfit(tr, seed, deadline, lambda: Pdg().to(device), fit, score)
    return dict(train=oof.tolist(), tune=tune.tolist(), fits=info)


def _fusion(data, p, device, deadline):
    """Stacked teacher logits + modalities, view sampling by masking whole teachers."""
    import torch

    from . import models_v2 as models

    seed = int(p["seed"])
    tr = data["train"]
    stack = {k: np.asarray(v, dtype=np.float32) for k, v in p["stack"].items()}
    width = stack["train"].shape[1]
    labels = np.stack([tr.labels(k) for k in ("y", "ind", "factor")], axis=1)
    gen = torch.Generator(device="cpu").manual_seed(seed)

    def tensors(split, rows):
        x = stack[split] if rows is None else stack[split][rows]
        mask = np.isfinite(x).astype(np.float32)
        return (
            torch.from_numpy(np.nan_to_num(x)).to(device),
            torch.from_numpy(mask).to(device),
        )

    def score(model, split, idx):
        x, mask = tensors(split, idx)
        with torch.no_grad():
            return model(x, mask).cpu().numpy()

    def fit(model, idx, stop):
        train, val = _split(idx, tr.components, seed)

        def loss(rows, sample):
            x, mask = tensors("train", rows)
            if sample:
                keep = (torch.rand(mask.shape, generator=gen) >= 0.15).float().to(device)
                mask = mask * keep
            z = model(x, mask)
            t = torch.from_numpy(labels[rows]).to(device)
            return sum(_distill(z[:, k], t[:, k]) for k in range(3))

        def step():
            order = train[:]
            random.Random(seed).shuffle(order)
            for s in range(0, len(order), BATCH):
                yield loss(order[s : s + BATCH], True)

        return _train([model], step, lambda: loss(val, False), stop, family="fusion")

    oof, tune, info, _ = _crossfit(
        tr, seed, deadline, lambda: models.fusion(width, 3).to(device), fit, score
    )
    return dict(train=oof.tolist(), tune=tune.tolist(), fits=info)


def _latency(model, names, runs=200):
    """p95 of the served heads on one CPU row, milliseconds."""
    import torch

    m = copy.deepcopy(model).cpu().eval()
    inputs = {n: {k: torch.zeros(1, d) for k, d in ex.INPUTS[n].items()} for n in names}
    times = []
    with torch.no_grad():
        for _ in range(runs):
            start = time.perf_counter()
            for n in names:
                m(n, **inputs[n])
            times.append(1000 * (time.perf_counter() - start))
    return sorted(times)[math.ceil(0.95 * runs) - 1]


def dup_weights(meta):
    """Row weights of the dup student: strict A / D pairs x3, hard negatives x4, and
    same-file relations (inter_fn / intra_fn) x2.5 on top (tune iteration 3)."""
    w = 1.0
    if meta["label"] in ("A", "D"):
        w = STRICT_WEIGHT
    if meta.get("hard_negative") and meta["y"] == 0:
        w = max(w, HARD_NEG_WEIGHT)
    if meta.get("relation") in ("inter_fn", "intra_fn"):
        w *= SAME_FILE_WEIGHT
    return w


def view_by_r(meta, r):
    """Column masks of the unmasked view at resolution ``r``, None when absent."""
    for rr, masks in zip(meta["rs"], meta["views"], strict=True):
        if rr == r and masks is not None:
            return masks
    return None


def monotone_pairs(meta):
    """(richer, poorer) view masks present for one row: (R3, R2) then (R2, R1)."""
    out = []
    for hi, lo in MONOTONE_PAIRS:
        a, b = view_by_r(meta, hi), view_by_r(meta, lo)
        if a is not None and b is not None:
            out.append((a, b))
    return out


def project_table(emb, weight, bias):
    """``embed_v2.project`` of every packed window at once (NumPy, same f32 rounding
    points; the f64 matmul replaces the correctly rounded ``fsum``). Rows of absent
    windows (norm <= 1e-12 before or after the layer) are None."""
    e = np.asarray(emb, dtype=np.float32).astype(np.float64)
    w = np.asarray(weight, dtype=np.float64).reshape(embed_v2.PROJECTED, embed_v2.EMBED_DIM)
    b = np.asarray(bias, dtype=np.float64)
    norm = np.sqrt((e * e).sum(1)).astype(np.float32).astype(np.float64)
    ok = np.isfinite(norm) & (norm > embed_v2.EPS)
    unit = (e / np.where(ok, norm, 1.0)[:, None]).astype(np.float32).astype(np.float64)
    raw = (unit @ w.T + b).astype(np.float32).astype(np.float64)
    rnorm = np.sqrt((raw * raw).sum(1)).astype(np.float32).astype(np.float64)
    ok &= np.isfinite(rnorm) & (rnorm > embed_v2.EPS)
    out = (raw / np.where(ok, rnorm, 1.0)[:, None]).astype(np.float32)
    return out, ok


class _TableProjector:
    """``embed_v2.Projector`` interface over a precomputed ``project_table``."""

    def __init__(self, table):
        self.out, self.ok = table

    def __call__(self, entry):
        if not entry:
            return None
        rows = [
            self.out[k].astype(np.float64).tolist()
            for k in range(entry[0], entry[0] + entry[1])
            if self.ok[k]
        ]
        return rows or None


def _remote_projector(pack, proj):
    """Projections of a RemotePack's FP16 windows under the frozen layer, vectorized
    (``project_table``); the pair block / MaxSim stay the pure-Python Rust formulas."""
    return _TableProjector(project_table(pack.emb, proj["weight"], proj["bias"]))


def _proj_key(proj):
    return project_digest(dict(project_weight=proj["weight"], project_bias=proj["bias"]))


def _full_dup_x(pack, proj):
    """Packed dup rows with pair[0:264] / valid / modalities 0..1 under a frozen layer."""
    cache = pack.__dict__.setdefault("_full", {})
    key = _proj_key(proj)
    if key not in cache:
        abi.require(pack.emb_index is not None, "full-fp32 needs packed embeddings")
        flags = [m.get("reversed", False) for m in pack.meta]
        blocks = embed_v2.dup_blocks(pack.emb_index, flags, _remote_projector(pack, proj))
        x = pack.x.copy()
        for i, block in enumerate(blocks):
            if block is not None:
                bx, bv, bm = block
                x[i, 0:264], x[i, 328:592], x[i, 656:658] = bx, bv, bm
        cache[key] = x, sum(b is not None for b in blocks)
    return cache[key]


def _full_perf(pack, proj):
    """(chunk means [n, 128], context rows with embeddings_present) under a frozen layer."""
    cache = pack.__dict__.setdefault("_full", {})
    key = _proj_key(proj)
    if key not in cache:
        abi.require(pack.emb_index is not None, "full-fp32 needs packed embeddings")
        chunks = embed_v2.perf_chunks(pack.emb_index, _remote_projector(pack, proj))
        mean = np.zeros((len(pack.meta), 128), dtype=np.float32)
        ctx = pack.ctx.copy()
        for i, c in enumerate(chunks):
            if c is not None:
                mean[i] = c
                ctx[i, 6] = ctx[i, 8 + 6] = 1.0
        cache[key] = mean, ctx, sum(c is not None for c in chunks)
    return cache[key]


def _freeze_project(model, proj, device):
    import torch

    with torch.no_grad():
        model["project"].weight.copy_(
            torch.tensor(proj["weight"], dtype=torch.float32, device=device).reshape(128, 768)
        )
        model["project"].bias.copy_(torch.tensor(proj["bias"], dtype=torch.float32, device=device))
    model["project"].requires_grad_(False)


def _input_usage(model):
    """First-layer weight norms over every input block the full-fp32 route feeds."""
    pair = model["pair1"].weight.detach()
    span = model["span1"].weight.detach()
    usage = dict(
        pair_0_263=float(pair[:, 0:264].norm()),
        pair_valid_0_263=float(pair[:, 328 : 328 + 264].norm()),
        span_pair_0_263=float(span[:, 0:264].norm()),
        pair_264_327=float(pair[:, 264:328].norm()),
        pair_valid_264_327=float(pair[:, 328 + 264 : 656].norm()),
        modalities=float(pair[:, 656:664].norm()),
        span=float(span[:, 664:680].norm()),
        span_valid=float(span[:, 680:696].norm()),
    )
    abi.require(all(v > 0 for v in usage.values()), "student ignores an input block")
    return usage


def _student_dup(data, p, device, deadline):
    import torch

    from . import models_v2 as models

    seed = int(p["seed"])
    tr = data["train"]
    # Small modality dropout: the heads must use embeddings / MaxSim (0:264) and the
    # structural blocks (264:328, span) together, and survive an absent block.
    model = models.student(dropout=DUP_MODALITY_DROPOUT).to(device)
    labels = np.stack([tr.labels(k) for k in ("y", "ind", "factor")], axis=1)
    weights = np.array([dup_weights(m) for m in tr.meta], dtype=np.float32)
    teacher = np.asarray(p["teacher"], dtype=np.float32) if p.get("teacher") else None
    proj = p.get("project")
    abi.require(proj is not None, "the student needs the frozen bi-encoder projection")
    _freeze_project(model, proj, device)
    if p.get("structural"):
        # structural-fp32: pair[0:264] and modalities 0..1 stay absent, as Rust serves
        # a pair without stored embeddings. The frozen project layer is exported as is.
        xfull, embedded = tr.x, 0
    else:
        xfull, embedded = _full_dup_x(tr, proj)
    usable = [i for i, m in enumerate(tr.meta) if any(v is not None for v in m["views"][:3])]
    abi.require(usable, "student support")
    train, val = _split(usable, tr.components, seed)
    rng = random.Random(seed)

    def inputs(rows, masks):
        masked = xfull[rows].copy()
        for j, (pair, span, mods) in enumerate(masks):
            for start, cols in ((0, pair), (328, pair), (656, mods), (664, span), (680, span)):
                if cols:
                    masked[j, start + np.asarray(cols)] = 0
        x, valid, mods, span, sv = (
            torch.from_numpy(masked).to(device).split([328, 328, 8, 16, 16], dim=1)
        )
        return dict(x=x, valid=valid, modalities=mods), dict(span=span, span_valid=sv)

    def views_of(i):
        """Unmasked views R3 -> R1, richest first."""
        m = tr.meta[i]
        pairs = sorted(zip(m["rs"], m["views"], strict=True), key=lambda rv: -rv[0])
        return [v for r, v in pairs if r >= 1 and v]

    def batch(rows, degraded=False):
        """The richest view (R3 when present); ``degraded``: a random poorer view."""
        picks = []
        for i in rows:
            views = views_of(i)
            picks.append(rng.choice(views[1:]) if degraded and len(views) > 1 else views[0])
        return inputs(rows, picks)

    def heads(rows, pair_in, span_in, y, wt, te):
        def tcol(k):
            return None if te is None else te[:, k]

        pl = model("pair", **pair_in)
        sl = model("span", **pair_in, **span_in)

        def d(z, k):
            return _distill(z, y[:, k], tcol(k), DUP_T_DISTILL, wt, DUP_KL_WEIGHT)

        return d(pl[:, 0], 0) + d(pl[:, 1], 1) + d(sl[:, 0], 0) + d(sl[:, 1], 1) + d(sl[:, 2], 2)

    def monotone(rows):
        """Confidence may only drop from R3 to R2 and from R2 to R1, on pair and span."""
        items = [(i, a, b) for i in rows for a, b in monotone_pairs(tr.meta[i])]
        if not items:
            return None
        idx = [i for i, _, _ in items]
        rich_pair, rich_span = inputs(idx, [a for _, a, _ in items])
        poor_pair, poor_span = inputs(idx, [b for _, _, b in items])
        wt = torch.from_numpy(weights[idx]).to(device)
        return models.monotone_penalty(
            model("pair", **rich_pair), model("pair", **poor_pair), wt
        ) + models.monotone_penalty(
            model("span", **rich_pair, **rich_span)[:, :2],
            model("span", **poor_pair, **poor_span)[:, :2],
            wt,
        )

    def loss(rows, sample):
        y = torch.from_numpy(labels[rows]).to(device)
        wt = torch.from_numpy(weights[rows]).to(device)
        te = torch.from_numpy(teacher[rows]).to(device) if teacher is not None else None
        total = heads(rows, *batch(rows), y, wt, te)
        poorer = [k for k, i in enumerate(rows) if len(views_of(i)) > 1]
        if sample and poorer:
            sub = [rows[k] for k in poorer]
            total = total + DUP_AUX_WEIGHT * heads(
                sub,
                *batch(sub, degraded=True),
                y[poorer],
                wt[poorer],
                te[poorer] if te is not None else None,
            )
        penalty = monotone(rows)
        if penalty is not None:
            total = total + MONOTONE_WEIGHT * penalty
        return total

    def step():
        order = train[:]
        rng.shuffle(order)
        for s in range(0, len(order), BATCH):
            yield loss(order[s : s + BATCH], True)

    def validate():
        parts = [loss(val[s : s + BATCH], False) for s in range(0, len(val), BATCH)]
        return sum(float(x) for x in parts) / len(parts)

    info = _train([model], step, validate, deadline, family="student_dup")
    model.eval()
    info["inputs"] = _input_usage(model)
    info["embedded_rows"] = embedded
    return dict(
        weights=model.cpu().export_weights(),
        project_sha256=_proj_key(proj),
        heads_p95_ms=_latency(model, ("project", "pair", "span")),
        fits=[info],
    )


def _perf_batch(pack, rows, device, model, chunks=None, full=None):
    """Site summaries through the CostNet site layer. Chunk half: P3 learns its own
    projection (``chunks``); the student reads the frozen full-fp32 means (``full``)."""
    import torch
    from torch.nn import functional as F

    spans = [pack.meta[i]["sites"] for i in rows]
    lengths = [n for _, n in spans]
    sizes = torch.tensor(lengths, device=device)
    sites = np.concatenate([pack.sites[o : o + n] for o, n in spans])
    s = torch.from_numpy(sites).to(device)
    h, logits = model("site", site=s[:, :32], valid=s[:, 32:])
    avg = torch.segment_reduce(h, "mean", lengths=sizes).nan_to_num()
    peak = torch.segment_reduce(h, "max", lengths=sizes, initial=0)
    hotspot = list(logits.flatten().split(lengths))
    mean = h.new_zeros((len(rows), 128))
    if chunks is not None:
        entries = [pack.emb_index[i][0] or (0, 0, []) for i in rows]
        vectors = np.concatenate([pack.emb[o : o + n] for o, n, _ in entries])
        t = torch.from_numpy(vectors).to(device, dtype=torch.float32)
        projections = F.normalize(model("project", embedding=t), dim=-1)
        counts = torch.tensor([n for _, n, _ in entries], device=device)
        mean = torch.segment_reduce(projections, "mean", lengths=counts).nan_to_num()
    table = pack.ctx
    if full is not None:
        means, table, _ = full
        mean = torch.from_numpy(means[rows]).to(device)
    ctx = torch.from_numpy(table[rows].astype(np.float32)).to(device)
    return torch.cat([avg, peak, mean], dim=1), ctx[:, :8], ctx[:, 8:], hotspot


def _hotspot_labels(pack, rows, logits, device, teacher_spans=None):
    """(padded site logits, target mask, row weight) for models_v2.cost_loss.

    Gold hotspots (site_spans inside ``hotspot_ids``) weigh 1. Rows without gold take
    the sites inside the teacher's (P2) predicted span at ``TEACHER_HOTSPOT_WEIGHT``."""
    import torch
    from torch.nn.utils.rnn import pad_sequence

    scores, masks, weights = [], [], []
    for i, z in zip(rows, logits, strict=True):
        m = pack.meta[i]
        gold = gold_spans(m["gold_ids"])
        spans = m.get("site_spans") or []
        z = z if z is not None else torch.empty(0, device=device)
        aligned = len(spans) == len(z)
        weight = 1.0
        if not gold and teacher_spans is not None and teacher_spans[i] is not None:
            gold, weight = [teacher_spans[i]], TEACHER_HOTSPOT_WEIGHT
        mask = [
            bool(gold) and aligned and any(span_match(s[:2], g) for g in gold)
            for s in spans[: len(z)]
        ] + [False] * max(0, len(z) - len(spans))
        scores.append(z)
        masks.append(torch.tensor(mask, dtype=torch.bool, device=device))
        weights.append(weight)
    return (
        pad_sequence(scores, batch_first=True, padding_value=-torch.inf),
        pad_sequence(masks, batch_first=True, padding_value=False),
        torch.tensor(weights, dtype=torch.float32, device=device),
    )


def _top_site(meta, logits):
    """Absolute [start, end] of the highest site logit, None when unaligned."""
    return top_site(meta, dict(hotspot=logits.detach().cpu().tolist()))


def _perf_labels(pack, rows, device):
    import torch

    meta = [pack.meta[i] for i in rows]
    classes = [[-1 if c is None else c for c in m["classes"]] for m in meta]

    def nan(v):
        return np.nan if v is None else float(v)

    return dict(
        classes=torch.tensor(classes, dtype=torch.long, device=device),
        targets=torch.tensor([[nan(t) for t in m["targets"]] for m in meta], device=device),
        flags=torch.tensor([[nan(m["optimal"]), nan(m["uncertain"])] for m in meta], device=device),
        action=torch.tensor([[nan(m["actionable"])] for m in meta], device=device),
    )


def _filled(teacher, pack, rows):
    """Teacher class logits with non-finite axes replaced by a confident label."""
    tc = teacher[rows].copy()
    for j, i in enumerate(rows):
        for axis, y in enumerate(pack.meta[i]["classes"]):
            if not np.isfinite(tc[j, axis]).all():
                tc[j, axis] = 0.0
                if y is not None:
                    tc[j, axis, y] = 5.0
    return tc


def _costnet(data, p, device, deadline, *, chunks):
    """P3 (labels, chunk embeddings) and the perf student (structural, distilled).

    Both: balanced CE on the 7 CPU / peak RAM classes, pinball + Spearman ranking on the
    5 targets, listwise + margin hotspot localization, optimal-aware flags and action.
    The student also distills the kept teacher (KL T = 2) and P2's hotspot sites."""
    import torch

    from . import models_v2 as models

    seed = int(p["seed"])
    tr = data["train"]
    family = "P3" if chunks else "student_perf"
    sched = models.schedule(family)
    size = sched["batch"] or BATCH
    teacher = p.get("teacher")
    t_classes = t_action = t_p2 = t_spans = None
    if teacher is not None:
        t_classes = np.asarray(teacher["classes"], dtype=np.float32)
        t_action = np.asarray(teacher["action"], dtype=np.float32)
        if teacher.get("classes_p2") is not None:
            t_p2 = np.asarray(teacher["classes_p2"], dtype=np.float32)
        t_spans = teacher.get("hotspot")

    full = {}
    proj = None
    structural = bool(p.get("structural"))
    if chunks is None:  # student: frozen shared project layer, full-fp32 pooled[128:256]
        proj = p.get("project")
        abi.require(proj is not None, "full-fp32 perf student needs the shared project layer")
        if not structural:
            full = {id(pack): _full_perf(pack, proj) for pack in data.values()}
        # structural-fp32: pooled[128:256] and ``embeddings_present`` stay absent, as Rust
        # serves a function without stored embeddings.

    def run(model, pack, rows, hotspots=False):
        pooled, context, valid, logits = _perf_batch(
            pack, rows, device, model, chunks, full.get(id(pack))
        )
        out = model("cost", pooled=pooled, context=context, valid=valid)
        return (out, logits) if hotspots else out

    class_weights = []

    def loss_fn(model, rows):
        out, logits = run(model, tr, rows, hotspots=True)
        labels = _perf_labels(tr, rows, device)
        labels["hotspots"] = _hotspot_labels(tr, rows, logits, device, t_spans)
        tc = None
        if t_classes is not None:
            tc = torch.from_numpy(_filled(t_classes, tr, rows)).to(device)
        total = models.cost_loss(out, labels, tc)
        for axis, weight in enumerate(class_weights):
            target = labels["classes"][:, axis]
            terms = torch.nn.functional.cross_entropy(
                out[0][:, axis], target, weight=weight, ignore_index=-1, reduction="none"
            )
            total = total + models.masked_mean(terms, target >= 0)
        if t_p2 is not None:
            t2 = torch.from_numpy(_filled(t_p2, tr, rows)).to(device)
            total = total + P2_CLASS_WEIGHT * 0.5 * models.class_kl(out[0], t2, T_DISTILL).mean()
        if t_action is not None:
            ta = torch.from_numpy(t_action[rows]).to(device)
            total = total + _distill(out[3][:, 0], labels["action"][:, 0], ta)
        return total

    def fit(model, idx, stop):
        usable = [i for i in idx if not tr.meta[i]["masked"]]
        abi.require(usable, "cost support")
        train, val = _split(usable, tr.components, seed)
        class_weights.clear()
        for axis in (0, 1):
            y = [tr.meta[i]["classes"][axis] for i in train]
            counts = np.bincount([v for v in y if v is not None], minlength=CLASSES)
            weights = np.sqrt(counts.sum() / (CLASSES * counts.clip(1)))
            class_weights.append(torch.tensor(weights, dtype=torch.float32, device=device))

        def step():
            order = train[:]
            random.Random(seed).shuffle(order)
            for s in range(0, len(order), size):
                yield loss_fn(model, order[s : s + size])

        def validate():
            parts = [loss_fn(model, val[s : s + size]) for s in range(0, len(val), size)]
            return sum(float(x) for x in parts) / len(parts)

        return _train([model], step, validate, stop, family=family)

    def score(model, split, idx):
        """[classes 2 x 7 | action | hotspot start, end] per row, like P2's layout.

        A list of fold models is averaged on logits (classes, action, site logits)."""
        fitted = model if isinstance(model, list) else [model]
        pack = data[split]
        idx = list(range(len(pack.meta)) if idx is None else idx)
        out = np.full((len(idx), 2 * CLASSES + 3), np.nan, dtype=np.float32)
        with torch.no_grad():
            for s in range(0, len(idx), BATCH):
                rows = idx[s : s + BATCH]
                runs = [run(m, pack, rows, hotspots=True) for m in fitted]
                classes = torch.stack([r[0][0] for r in runs]).mean(0)
                action = torch.stack([r[0][3] for r in runs]).mean(0)
                logits = [torch.stack(z).mean(0) for z in zip(*(r[1] for r in runs), strict=True)]
                out[s : s + len(rows), : 2 * CLASSES] = classes.reshape(len(rows), -1).cpu().numpy()
                out[s : s + len(rows), 2 * CLASSES] = action[:, 0].cpu().numpy()
                for j, (i, z) in enumerate(zip(rows, logits, strict=True)):
                    span = _top_site(pack.meta[i], z)
                    if span is not None:
                        out[s + j, -2:] = span
        return out

    if chunks is None:  # student: one model on all train, exported
        model = models.student(dropout=0.0).to(device)
        _freeze_project(model, proj, device)
        info = fit(model, list(range(len(tr.meta))), deadline)
        model.eval()
        info["cost_flags_active"] = _flags_active(model)
        info["embedded_rows"] = 0 if structural else full[id(tr)][2]
        return dict(
            weights=model.cpu().export_weights(),
            project_sha256=_proj_key(proj),
            heads_p95_ms=_latency(model, ("site", "cost")),
            fits=[info],
        )
    oof, tune, info, _ = _crossfit(
        tr,
        seed,
        deadline,
        lambda: models.student(dropout=0.0).to(device),
        fit,
        score,
        ensemble=True,
    )
    return dict(train=oof.tolist(), tune=tune.tolist(), fits=info)


def _flags_active(model):
    """Nonzero cost_flags_weight[:, 0:256] entries: all 512 must stay sensitive."""
    active = int((model["cost_flags"].weight.detach()[:, :256].abs() > 0).sum())
    abi.require(active == 512, "cost_flags_weight[:, 0:256] sensitivity")
    return active


def _p3(data, p, device, deadline):
    return _costnet(data, p, device, deadline, chunks=True)


def _student_perf(data, p, device, deadline):
    return _costnet(data, p, device, deadline, chunks=None)


def _p2(data, p, device, deadline):
    """Hierarchical GNN over loops / calls / allocations, node-level hotspot head."""
    import torch
    from torch import nn
    from torch.nn import functional as F

    from . import models_v2 as models

    seed = int(p["seed"])
    tr = data["train"]
    cache = {
        split: [graph_tensors(g, True, "cpu") for g in pack.graphs] for split, pack in data.items()
    }

    class P2(nn.Module):
        def __init__(self):
            super().__init__()
            self.gnn = models.graph_encoder(len(OPCODES), perf=True)
            self.node = nn.Linear(128, 1)
            self.head = nn.Sequential(nn.Linear(256 + CTX_W, 128), nn.ReLU(), nn.Linear(128, 15))

        def forward(self, pack, graphs, rows):
            x, edges, _, lengths = _graph_batch([graphs[i] for i in rows], device)
            h = self.gnn(x, edges)
            sizes = torch.tensor(lengths, device=device)
            ctx = torch.from_numpy(pack.ctx[rows]).to(device)
            z = self.head(
                torch.cat(
                    [torch.segment_reduce(h, k, lengths=sizes) for k in ("mean", "max")] + [ctx],
                    dim=1,
                )
            )
            return z, self.node(h).flatten().split(lengths)

    def loss(model, rows):
        graphs = cache["train"]
        z, nodes = model(tr, graphs, rows)
        labels = _perf_labels(tr, rows, device)
        classes = labels["classes"]
        action = labels["action"].flatten()
        ce = (
            F.cross_entropy(
                z[:, :14].reshape(-1, 7), classes.flatten(), ignore_index=-1, reduction="none"
            )
            .view(-1, 2)
            .sum(1)
        )
        bce = F.binary_cross_entropy_with_logits(z[:, -1], action.nan_to_num(), reduction="none")
        total = ce + bce * action.isfinite()
        masks = []
        for i in rows:
            m = tr.meta[i]
            spans = [(a - m["offset"], b - m["offset"]) for a, b in gold_spans(m["gold_ids"])]
            masks.append(
                torch.tensor([any(s < b and a < e for a, b in spans) for _, s, e in graphs[i][3]])
            )
        gold = nn.utils.rnn.pad_sequence(masks, batch_first=True).to(device)
        scores = nn.utils.rnn.pad_sequence(nodes, batch_first=True, padding_value=-torch.inf)
        valid = gold.any(1)
        logits = scores[valid]
        hotspot = logits.logsumexp(1) - logits.masked_fill(~gold[valid], -torch.inf).logsumexp(1)
        support = valid | (classes >= 0).any(1) | action.isfinite()
        return (total.sum() + hotspot.sum()) / support.sum().clamp_min(1)

    def fit(model, idx, stop):
        usable = [i for i in idx if cache["train"][i] is not None and not tr.meta[i]["masked"]]
        abi.require(usable, "P2 support")
        train, val = _split(usable, tr.components, seed)

        def step():
            order = train[:]
            random.Random(seed).shuffle(order)
            for s in range(0, len(order), 32):
                yield loss(model, order[s : s + 32])

        return _train([model], step, lambda: loss(model, val), stop, family="P2")

    def score(model, split, idx):
        fitted = model if isinstance(model, list) else [model]  # fold ensemble on logits
        pack, graphs = data[split], cache[split]
        idx = list(range(len(pack.meta)) if idx is None else idx)
        out = np.full((len(idx), 2 * CLASSES + 3), np.nan, dtype=np.float32)
        with torch.no_grad():
            valid = [j for j, i in enumerate(idx) if graphs[i] is not None]
            for start in range(0, len(valid), 32):
                js = valid[start : start + 32]
                rows = [idx[j] for j in js]
                runs = [m(pack, graphs, rows) for m in fitted]
                z = torch.stack([r[0] for r in runs]).mean(0)
                nodes = [torch.stack(x).mean(0) for x in zip(*(r[1] for r in runs), strict=True)]
                out[js, :15] = z.cpu().numpy()
                for j, i, scores in zip(js, rows, nodes, strict=True):
                    spans = [(s, e) for _, s, e in graphs[i][3]]
                    ranked = [
                        k
                        for k in scores.argsort(descending=True).tolist()
                        if spans[k][0] < spans[k][1]
                    ]
                    if ranked:
                        s, e = spans[ranked[0]]
                        out[j, -2:] = (pack.meta[i]["offset"] + s, pack.meta[i]["offset"] + e)
        return out

    oof, tune, info, fitted = _crossfit(
        tr, seed, deadline, lambda: P2().to(device), fit, score, ensemble=True
    )
    return dict(
        train=oof.tolist(),
        tune=tune.tolist(),
        fits=info,
        weights=[graph_weights(m) for m in fitted],
    )


def graph_weights(model):
    """Flat FP32 lists of one P2 fold model, keyed like its ``state_dict``. The served
    hotspot graph (``sci_ml::hotspot``) reads the fold models and averages their outputs,
    as ``score`` does on tune."""
    return {k: v.detach().cpu().flatten().tolist() for k, v in model.state_dict().items()}


REMOTE = dict(
    gbdt=_gbdt,
    P1=_gbdt,
    biencoder=_biencoder,
    pdg=_pdg,
    fusion=_fusion,
    student_dup=_student_dup,
    P2=_p2,
    P3=_p3,
    student_perf=_student_perf,
)


def train_seeds(payload):
    """Serial seeds in one bounded L4 invocation with one read-only upload."""
    results = {}
    packs = {}
    for job in payload["jobs"]:
        results[job["seed"]] = train_worker(job, packs)
        print(job["family"], job["seed"], results[job["seed"]]["seconds"], flush=True)
    return results


def train_worker(payload, packs=None):
    """Remote entry point: one (family, seed) slice, the deadline is enforced inside."""
    global np
    import numpy
    import torch

    np = numpy
    begin = time.monotonic()
    deadline = begin + float(payload["budget_s"])
    seed = int(payload["seed"])
    random.seed(seed)
    np.random.seed(seed)
    torch.manual_seed(seed)
    torch.backends.cuda.matmul.allow_tf32 = False
    torch.backends.cudnn.allow_tf32 = False
    torch.set_num_threads(2)
    device = payload.get("device", "cuda")
    if device == "cuda":
        abi.require("L4" in torch.cuda.get_device_name(), "GPU")
    root = Path(payload.get("root", "/artifacts"))
    data = {} if packs is None else packs
    if not data:
        data.update({s: RemotePack(root / payload["task"] / s) for s in ("train", "tune")})
    out = REMOTE[payload["family"]](data, payload, device, deadline)
    return dict(out, family=payload["family"], seconds=time.monotonic() - begin, device=device)


# ---- adapters --------------------------------------------------------------------------


class ProdAdapters:
    """campaign_v2 adapter protocol over packed splits, Modal L4 and local reference."""

    def __init__(
        self,
        work=None,
        *,
        sci=None,
        sci_runner=None,
        device="cuda",
        env=None,
        apps=modal_apps,
        graph_stream=None,
    ):
        self.encoder = encoder_config(env)
        self.work = Path(work) if work else None
        self.sci_binary = sci
        self.graph_stream = graph_stream
        self._checked = False
        self.invalidated = None
        self.sci_runner = sci_runner
        self.device = device
        self.env = env
        self.apps = apps
        self._sci = None
        self._packs = {}
        self._tune = {}
        # W7: serve without encoder blocks (structural-fp32), and localize with the
        # graph hotspot head: ``hotspot(ctx, split)`` -> absolute top span per perf row.
        self.structural = False
        self.hotspot = None

    # -- plumbing

    def preflight(self):
        return declared_preflight(self.env, self.apps)

    def _root(self, ctx):
        if self.work is None:
            self.work = Path(str(ctx.campaign.ckpt.path) + ".prod")
        self.work.mkdir(parents=True, exist_ok=True)
        if not self._checked:
            self._checked = True
            self._drop_stale_features(ctx)
        return self.work

    def _extractor_sha256(self, ctx):
        try:
            return rust_bridge.binary_sha256(
                rust_bridge.find_binary(override=ctx.campaign.extractor)
            )
        except FileNotFoundError:
            return None

    def _drop_stale_features(self, ctx):
        """A recompiled ``extract_features`` invalidates features.json and the packs.

        The digest is stamped in ``binaries.json``; a work dir from before the stamp is
        judged by the ``extractor_sha256`` of its features.json. Fits and the encoder
        embedding cache (``<checkpoint>.embed``) are not touched: packs rebuild their
        ``emb.f16`` from it without any GPU call."""
        digest = self._extractor_sha256(ctx)
        if digest is None:
            return
        stamp, features = self.work / "binaries.json", self.work / "features.json"
        old = None
        if stamp.exists():
            old = json.loads(stamp.read_text()).get("extract_features")
        elif features.exists():
            old = abi.loads(features.read_bytes()).get("extractor_sha256")
        if old is not None and old != digest:
            features.unlink(missing_ok=True)
            for task in ("dup", "perf"):
                shutil.rmtree(self.work / task, ignore_errors=True)
            self._packs.clear()
            self._tune.clear()
            self.invalidated = dict(old=old, new=digest)
        tmp = stamp.with_suffix(".tmp")
        tmp.write_text(json.dumps(dict(extract_features=digest)))
        os.replace(tmp, stamp)

    def sci(self, ctx):
        if self._sci is None:
            binary = self.sci_binary
            if binary is None and self.sci_runner is None:
                binary = rust_bridge.find_binary(rust_bridge.SCI, env="SCI_BIN")
            digests = {}
            if self._extractor_sha256(ctx) is not None:
                digests = rust_bridge.toolchain_digests(
                    ctx.campaign.extractor, self.graph_stream, binary
                )
            self._sci = SciCache(
                self._root(ctx) / "sci_cache.sqlite", binary, self.sci_runner, digests
            )
        return self._sci

    def features(self, ctx):
        path = self._root(ctx) / "features.json"
        if path.exists():
            return abi.loads(path.read_bytes())
        stats = Stats()
        for dataset in ("dup_v2", "perf_v2"):
            for batch in ctx.features(dataset, "train", with_row=True):
                for rec in batch:
                    rust = rec.get("rust")
                    if not rust:
                        continue
                    if dataset == "dup_v2":
                        stats.add("pair", rust["pair"])
                        stats.add("span", rust["span"])
                    elif not rec["masked"]:
                        for site in rust["site"]:
                            stats.add("site", site)
                        stats.add("context", rust["context"])
        inv = ctx.campaign.results.get("inventory") or ctx.campaign.ckpt.stage("inventory")
        train = cv.digest(
            dict(manifests=inv["manifests"], subsample=inv["subsample"], split="train")
        )
        extractor = rust_bridge.find_binary(override=ctx.campaign.extractor)
        obj = stats.features(train, sha256_file(extractor))
        tmp = path.with_suffix(".tmp")
        tmp.write_bytes(abi.dumps(obj))
        os.replace(tmp, path)
        return obj

    def pack(self, ctx, task, split):
        pack = self._pack(ctx, task, split)
        pack.structural = self.structural
        return pack

    def _pack(self, ctx, task, split):
        key = (task, split)
        if key in self._packs:
            return self._packs[key]
        out = self._root(ctx) / task / split
        if not (out / "meta.jsonl.gz").exists():
            features = self.features(ctx)
            if split not in ("train", "tune"):
                ctx._guard(split)  # held-out blobs only inside the stage that opens them
                rust_bridge.prefetch_sources(ctx.root, task + "_v2", split)
            tmp = out.with_name(split + ".tmp")
            shutil.rmtree(tmp, ignore_errors=True)
            tmp.mkdir(parents=True)
            n_sites = 0
            with (
                closing(rust_bridge.BlobStore(ctx.root)) as store,
                gzip.open(tmp / "meta.jsonl.gz", "wt") as meta,
                open(tmp / ("x.f32" if task == "dup" else "ctx.f32"), "wb") as main,
                open(tmp / "sites.f32", "wb") as sites,
            ):
                for batch in ctx.features(task + "_v2", split, features=features, with_row=True):
                    for rec in batch:
                        if task == "dup":
                            m, vector = _dup_record(rec)
                        else:
                            m, vector, rows = _perf_record(rec, store)
                            m["sites"] = [n_sites, len(rows)]
                            for r in rows:
                                _write_f32(sites, r)
                            n_sites += len(rows)
                        meta.write(json.dumps(m) + "\n")
                        _write_f32(main, vector)
            if task == "dup":
                (tmp / "sites.f32").unlink()
            shutil.rmtree(out, ignore_errors=True)
            os.replace(tmp, out)
        self._packs[key] = Pack(out)
        return self._packs[key]

    def _codes(self, ctx, keys):
        out = {}
        with closing(rust_bridge.BlobStore(ctx.root)) as store:
            for key in keys:
                blob, start, end = key.split(":")
                try:
                    out[key] = store.get(blob)[int(start) : int(end)].decode()
                except (UnicodeDecodeError, ValueError, KeyError, OSError):
                    continue
        return out

    def graphs(self, ctx, task, split):
        pack = self.pack(ctx, task, split)
        path = pack.path / "graphs.jsonl.gz"
        if not path.exists():
            keys = [m["texts"] if task == "dup" else [m["fn"]] for m in pack.meta]
            found = self.sci(ctx).many(
                "inspect-semantic-ir", self._codes(ctx, {k for ks in keys for k in ks})
            )
            tmp = path.with_suffix(".tmp")
            with gzip.open(tmp, "wt") as fh:
                for ks in keys:
                    fh.write(json.dumps([found.get(k) for k in ks]) + "\n")
            os.replace(tmp, path)
        return path

    def embeddings(self, ctx, task, split):
        """Cached FP16 windows of the split's texts, one copy per distinct text."""
        pack = self.pack(ctx, task, split)
        path = pack.path / "emb.jsonl.gz"
        if not path.exists():
            seen = {}
            tmp = path.with_suffix(".tmp")
            with open(pack.path / "emb.f16", "wb") as vec, gzip.open(tmp, "wt") as index:
                count = 0
                for m in pack.meta:
                    entries = []
                    for key in m.get("emb", m["texts"]) if task == "dup" else [m["text"]]:
                        if key not in seen:
                            windows = ctx.embeddings(key)
                            if windows:
                                for raw, _ in windows:
                                    vec.write(raw)
                                seen[key] = [count, len(windows), [w for _, w in windows]]
                                count += len(windows)
                            else:
                                seen[key] = None
                        entries.append(seen[key])
                    index.write(json.dumps(entries) + "\n")
            os.replace(tmp, path)
        return path

    def fit_path(self, ctx, task, family, seed):
        return self._root(ctx) / "fits" / task / f"{family}-{seed}.json.gz"

    def save(self, path, obj):
        path.parent.mkdir(parents=True, exist_ok=True)
        tmp = path.with_suffix(".tmp")
        with gzip.open(tmp, "wt") as fh:
            json.dump(obj, fh)
        os.replace(tmp, path)
        return dict(path=str(path), sha256=sha256_file(path))

    @staticmethod
    def load(fit):
        abi.require(sha256_file(fit["path"]) == fit["sha256"], "fit file changed")
        with gzip.open(fit["path"], "rt") as fh:
            return json.load(fh)

    def other_fit(self, ctx, task, family, seed):
        stage = "train_" + task
        found = ctx.campaign.ckpt.unit(stage, f"{family}/{seed}/fit")
        if found is None:
            found = ctx.campaign.ckpt.unit(stage, f"{family}/{abl.SEEDS[0]}/fit")
        return found

    # -- tune scoring shared by fit (constraints) and predict

    def student_tune(self, ctx, task, fit):
        """Reference outputs of an exported student on tune, memoized per fit file."""
        key = fit["sha256"]
        if key not in self._tune:
            w = self.load(fit)["weights"]
            self.embeddings(ctx, task, "tune")
            pack = self.pack(ctx, task, "tune")
            self._tune[key] = (dup_outputs if task == "dup" else perf_outputs)(pack, w)
        return self._tune[key]

    def scores(self, ctx, task, family, fit):
        """Per tune row: dup {p, ind, factor} / perf {cpu, peak, action, hotspot}."""
        if family.startswith("student"):
            out = self.student_tune(ctx, task, fit)
            if task == "dup":
                return student_dup_scores(out)
            return student_perf_preds(self.pack(ctx, task, "tune"), out)
        out = self.load(fit)
        if family in ("B0", "P0"):
            return out["tune"]
        return teacher_scores(task, family, out["tune"], len(self.pack(ctx, task, "tune").meta))

    def rows(self, ctx, task, family, fit):
        pack = self.pack(ctx, task, "tune")
        scores = self.scores(ctx, task, family, fit)
        if task == "dup":
            return dup_rows(pack, scores, fit.get("threshold", 0.5))
        return perf_rows(pack, scores)

    def constraints(self, ctx, task, family, fit):
        rows = self.rows(ctx, task, family, fit)
        base_family = cv.BASELINE[task]
        base_fit = self.other_fit(ctx, task, base_family, abl.SEEDS[0])
        base = self.rows(ctx, task, base_family, base_fit)
        if task == "dup":

            def strict(rs):
                return abl.binary(
                    (r["y"], r["alert"]) for r in rs if r["label"] in "AD" and r["y"] is not None
                )

            a, b = strict(rows), strict(base)
            return dict(
                recall_delta=a["recall"] - b["recall"],
                f1_delta=a["f1"] - b["f1"],
                precision=a["precision"],
            )

        def action(rs):
            return abl.binary((r["action_y"], r["action_alert"]) for r in rs if "action_y" in r)

        a, b = action(rows), action(base)
        pack = self.pack(ctx, task, "tune")
        optimal = [
            r["action_alert"]
            for r, m in zip(rows, pack.meta, strict=True)
            if m["optimal"] and "action_alert" in r
        ]
        return dict(
            recall_delta=a["recall"] - b["recall"],
            f1_delta=a["f1"] - b["f1"],
            precision=a["precision"],
            optimal_fpr=abl.mean(optimal) or 0.0,
        )

    # -- protocol

    def fit(self, task, family, seed, ctx):
        path = self.fit_path(ctx, task, family, seed)
        if family == "B0":
            fit = self.fit_b0(ctx, path)
        elif family == "P0":
            fit = self.fit_p0(ctx, path)
        else:
            fit = self.fit_remote(ctx, task, family, seed, path)
        n = len(self.pack(ctx, task, "train").meta)
        fit.update(n_train=n, safe=fit.get("safe", True), pre_selection=True)
        if family not in ("B0", "P0"):
            fit.update(self.constraints(ctx, task, family, fit))
        if family.startswith("student"):
            fit.update(self.student_summary(ctx, task, fit))
        return fit

    def student_summary(self, ctx, task, fit):
        """Tune-selected thresholds and the score that picks the exported seed."""
        pack, out = self.pack(ctx, task, "tune"), self.student_tune(ctx, task, fit)
        rows = self.rows(ctx, task, "student_" + task, fit)
        report = {}
        if task == "dup":
            score = cv.METRICS["strict_f1"](rows)
            th = dup_thresholds(pack, out, report)
            return dict(thresholds=th, threshold_report=report, tune_score=score)
        score = cv.METRICS["macro_f1"](rows)
        th = perf_thresholds(pack, out, report)
        return dict(thresholds=th, threshold_report=report, tune_score=score or 0.0)

    def b0_scorer(self, ctx, structural):
        """Deterministic dup score of one pack row: MaxSim r_hmean, or on the structural
        route the harmonic mean of the two actual sci-blast alignment coverages."""
        features = self.features(ctx)["pair"]
        columns = [abi.NAMES["pair"].index(k) for k in ("cov_a", "cov_b")]

        def score(pack, i):
            if not structural:
                return pack.meta[i]["blast"]
            x, valid, *_ = pack.dup(i)
            if not all(valid[k] for k in columns):
                return None
            a, b = [
                min(1.0, max(0.0, x[k] * features["std"][k] + features["mean"][k])) for k in columns
            ]
            return 2 * a * b / (a + b) if a + b else 0.0

        return score

    def fit_b0(self, ctx, path):
        train, tune = self.pack(ctx, "dup", "train"), self.pack(ctx, "dup", "tune")
        # r_hmean belongs to MaxSim and is absent on the structural route.
        # Use the two actual sci-blast alignment coverages on that route.
        structural = all(m["blast"] is None for m in train.meta)
        score = self.b0_scorer(ctx, structural)
        data = [
            (v, bool(m["y"]))
            for i, m in enumerate(train.meta)
            if m["y"] is not None and (v := score(train, i)) is not None
        ]
        candidates = sorted({s for s, _ in data})
        if len(candidates) > 1000:
            candidates = [candidates[i * len(candidates) // 1000] for i in range(1000)]
        threshold = max(
            candidates or [0.5],
            key=lambda t: (abl.binary((y, s >= t) for s, y in data)["f1"], -t),
        )
        scores = [
            None if (v := score(tune, i)) is None else dict(p=v) for i in range(len(tune.meta))
        ]
        return dict(
            self.save(path, dict(tune=scores)),
            threshold=threshold,
            kind="blast_coverage_hmean" if structural else "blast_r_hmean",
        )

    def p0_preds(self, ctx, pack):
        """sci-cost (deterministic) predictions {cpu, peak, action, hotspot} of one pack."""
        reports = self.sci(ctx).many(
            "estimate-resource-cost", self._codes(ctx, {m["fn"] for m in pack.meta})
        )
        preds = []
        for m in pack.meta:
            report = reports.get(m["fn"])
            if not report:
                preds.append(None)
                continue
            gains = [
                h
                for h in report["hotspots"]
                if h.get("verdict") == "WARN"
                and class_code(h.get("alternative")) is not None
                and class_code(h.get("observed")) is not None
                and class_code(h["alternative"]) < class_code(h["observed"])
            ]
            hot = next((h for h in report["hotspots"] if h.get("start") is not None), None)
            preds.append(
                dict(
                    cpu=bound_class(report["cpu"]),
                    peak=bound_class(report["peak"]),
                    action=bool(gains),
                    hotspot=None
                    if hot is None
                    else [m["offset"] + hot["start"], m["offset"] + hot["end"]],
                )
            )
        return preds

    def fit_p0(self, ctx, path):
        preds = self.p0_preds(ctx, self.pack(ctx, "perf", "tune"))
        return dict(self.save(path, dict(tune=preds)), kind="sci-cost")

    def baseline_metrics(self, ctx, dup, perf):
        """Deterministic baselines (B0, P0) on held-out packs, scored like the served
        hybrid. They are the reference of the ``versus_baseline`` audit gates."""
        fit = ctx.campaign.ckpt.unit("train_dup", f"{cv.BASELINE['dup']}/{abl.SEEDS[0]}/fit")
        abi.require(fit and abi.number(fit.get("threshold")), "B0 fit")
        score = self.b0_scorer(ctx, fit["kind"] == "blast_coverage_hmean")
        scores = [score(dup, i) for i in range(len(dup.meta))]
        return dict(
            baseline_dup_metrics(dup, scores, fit["threshold"]),
            **baseline_cost_metrics(perf, self.p0_preds(ctx, perf)),
        )

    def payload(self, ctx, task, family, seed):
        splits = ("train", "tune")
        upload = {}
        for split in splits:
            pack = self.pack(ctx, task, split)
            for need in NEEDS.get(family, ()):
                (self.graphs if need == "graphs" else self.embeddings)(ctx, task, split)
            for f in pack.files():
                if f.name.startswith("emb.") and "emb" not in NEEDS.get(family, ()):
                    continue
                if f.name.startswith("graphs.") and "graphs" not in NEEDS.get(family, ()):
                    continue
                upload[f"{task}/{split}/{f.name}"] = str(f)
        payload = dict(task=task, family=family, seed=seed, device=self.device, upload=upload)
        if family == "fusion":
            payload["stack"] = self.stack(ctx, seed)
        if family.startswith("student"):
            payload["teacher"] = self.teacher(ctx, task, seed)
            payload["balanced"] = os.getenv("SCI_V2_BALANCED") == "1"
            payload["project"] = self.shared_project(ctx, task, seed)
        return payload

    def shared_project(self, ctx, task, seed):
        """The frozen ``project`` layer of the full-fp32 students.

        Dup seed ``s`` starts from (and freezes) bi-encoder seed ``s``'s trained
        projection. Perf uses the layer of the dup seed ``candidate`` will export, so both
        axes read the one ``project.onnx`` of the bundle."""
        if task == "dup":
            bi = self.other_fit(ctx, "dup", "biencoder", seed)
            abi.require(bi is not None and "path" in bi, "bi-encoder projection")
            return self.load(bi)["project"]
        w = self.load(self.selected_fit(ctx, "dup"))["weights"]
        return dict(weight=w["project_weight"], bias=w["project_bias"])

    def selected_fit(self, ctx, task):
        """The exported seed of one student: best tune score, then the lowest seed."""
        student = cv.STUDENT[task]
        fits = {s: ctx.campaign.ckpt.unit("train_" + task, f"{student}/{s}/fit") for s in abl.SEEDS}
        abi.require(all(fits.values()), f"{student} fits")
        seed = max(fits, key=lambda s: (fits[s].get("tune_score", 0.0), -s))
        return dict(fits[seed], seed=seed)

    def stack(self, ctx, seed):
        """Fusion inputs: out-of-fold teacher logits on train, fold-averaged on tune."""
        out = {}
        for split in ("train", "tune"):
            n = len(self.pack(ctx, "dup", split).meta)
            columns = []
            for family in ("gbdt", "biencoder", "pdg"):
                fit = self.other_fit(ctx, "dup", family, seed)
                values = self.load(fit)[split] if fit else None
                columns.append(dup_logits(family, values, n)[:, 0] if values else [math.nan] * n)
            mods = [self.pack(ctx, "dup", split).dup(i)[2] for i in range(n)]
            out[split] = [[*(c[i] for c in columns), *mods[i]] for i in range(n)]
        return out

    def teacher(self, ctx, task, seed):
        """Out-of-fold train logits of the kept teacher. Perf also distills P2: its
        hotspot sites (``hotspot``) and, when the kept teacher is another family, its
        class logits (``classes_p2``)."""
        name = getattr(ctx, "teacher", None)
        n = len(self.pack(ctx, task, "train").meta)
        p2 = None
        if task == "perf":
            fit = self.other_fit(ctx, task, "P2", seed)
            if fit is not None and "path" in fit:
                p2 = self.load(fit)["train"]
        if name in (None, "B0", "P0"):
            if p2 is None:
                return None
            name, values = "P2", p2
        else:
            values = self.load(self.other_fit(ctx, task, name, seed))["train"]
        if task == "dup":
            return [list(row) for row in dup_logits(name, values, n)]
        classes, action = perf_logits(name, values, n)
        out = dict(classes=classes, action=action)
        if p2 is not None:
            out["hotspot"] = [hotspot_columns("P2", row) for row in p2]
            if name != "P2":
                out["classes_p2"] = perf_logits("P2", p2, n)[0]
        return out

    def fit_remote(self, ctx, task, family, seed, path):
        if os.getenv("SCI_V2_GROUP_SEEDS") == "1":
            key = f"{family}/{seed}/raw"
            cached = ctx.campaign.ckpt.unit(ctx.stage, key)
            if cached is None:
                jobs = []
                upload = None
                for s in abl.SEEDS:
                    if ctx.campaign.ckpt.unit(ctx.stage, f"{family}/{s}/raw") is not None:
                        continue
                    job = self.payload(ctx, task, family, s)
                    files = job.pop("upload")
                    abi.require(upload is None or upload == files, "different seed inputs")
                    upload = files
                    jobs.append(job)
                for job in jobs:
                    job["budget_s"] = (cv.SLICE_MAX_S - LAUNCH_S) // len(jobs)
                results = ctx.gpu(
                    f"{family}-seeds", cv.SLICE_MAX_S, train_seeds, dict(upload=upload, jobs=jobs)
                )
                for s, result in results.items():
                    raw = self.save(self.fit_path(ctx, task, family, s), result)
                    ctx.campaign.ckpt.save_unit(ctx.stage, f"{family}/{s}/raw", raw)
                cached = ctx.campaign.ckpt.unit(ctx.stage, key)
            return self.summarize_remote(task, family, cached, self.load(cached))
        payload = self.payload(ctx, task, family, seed)
        n_train = len(self.pack(ctx, task, "train").meta)
        n_tune = len(self.pack(ctx, task, "tune").meta)
        timeout = slice_timeout(family, n_train, n_tune)
        payload["budget_s"] = max(30, timeout - LAUNCH_S)
        result = ctx.gpu(f"{family}-{seed}", timeout, train_worker, payload)
        return self.summarize_remote(task, family, self.save(path, result), result)

    def summarize_remote(self, task, family, fit, result):
        abi.require(isinstance(result, dict) and result.get("family") == family, "worker result")
        fits = result.get("fits") or []
        fit.update(
            epochs=[f.get("epochs") for f in fits],
            truncated=any(f.get("truncated") for f in fits),
            seconds=result.get("seconds"),
        )
        if "heads_p95_ms" in result:
            fit["heads_p95_ms"] = result["heads_p95_ms"]
        if family.startswith("student"):
            self.check_weights(result["weights"], task)
        return fit

    @staticmethod
    def check_weights(weights, task):
        keys = {f"{k}_{s}" for k in ex.LAYERS for s in ("weight", "bias")}
        abi.require(set(weights) == keys, f"{task} student weights")
        for k, (i, o) in ex.LAYERS.items():
            abi.require(len(weights[k + "_weight"]) == i * o, k)
            abi.require(all(math.isfinite(v) for v in weights[k + "_weight"]), k)

    def predict(self, task, family, seed, fit, ctx, split):
        abi.require(split == "tune", "predict on tune only")
        return self.rows(ctx, task, family, fit)

    # -- stage 4 and 5

    def candidate(self, ctx, decisions):
        abi.require(
            decisions.get("student_dup") == decisions.get("student_perf") == "Keep", "students"
        )
        weights, chosen, loaded = {}, {}, {}
        for task in cv.STUDENT:
            fit = self.selected_fit(ctx, task)
            chosen[task] = fit["seed"]
            loaded[task] = w = self.load(fit)
            for layer in ex.LAYERS:
                if (layer in DUP_LAYERS) == (task == "dup"):
                    for suffix in ("weight", "bias"):
                        weights[f"{layer}_{suffix}"] = w["weights"][f"{layer}_{suffix}"]
        # Both students were trained on the one frozen layer the bundle exports.
        shared = project_digest(weights)
        abi.require(loaded["perf"].get("project_sha256") == shared, "shared project layer")
        abi.require(project_digest(loaded["perf"]["weights"]) == shared, "perf project layer")
        features = self.features(ctx)
        abi.require(
            all(features["pair"]["mean"][i] == 0 for i in range(embed_v2.PAIR_BLOCK))
            and all(features["pair"]["std"][i] == 1 for i in range(embed_v2.PAIR_BLOCK)),
            "pair[0:264] must stay unnormalized",
        )
        digests = ctx.campaign.digests()
        abi.require(digests.get("encoder_sha256"), "full-fp32 encoder digests")
        dup_fit = ctx.campaign.ckpt.unit("train_dup", f"student_dup/{chosen['dup']}/fit")
        perf_fit = ctx.campaign.ckpt.unit("train_perf", f"student_perf/{chosen['perf']}/fit")
        th = dict(dup_fit["thresholds"], **perf_fit["thresholds"])
        return dict(
            weights=weights,
            features=features,
            examples=self.examples(ctx, weights),
            model_name=f"sci-w6c-student-{self.encoder['checkpoint'].split('/')[-1].lower()}",
            git_commit=git_commit(),
            thresholds=th,
            seeds=chosen,
            **digests,
        )

    def examples(self, ctx, weights):
        """Real full-fp32 feature rows (calib_temp) for the exported parity examples."""
        dup, perf = self.embedded(ctx, "calib_temp")
        out = defaultdict(list)
        blocks, chunks = dup.full(weights), perf.full(weights)
        for i, m in enumerate(dup.meta):
            views = [v for r, v in zip(m["rs"], m["views"], strict=True) if r >= 1 and v]
            if views and (blocks[i] is not None or self.structural) and len(out["pair"]) < 2:
                pair, span = view_inputs(dup.dup_full(i, weights), views[0])
                out["pair"].append(pair)
                out["span"].append(dict(pair, **span))
        for i, m in enumerate(perf.meta):
            sites = perf.sites(i)
            usable = chunks[i] is not None or self.structural
            if not m["masked"] and sites and usable and len(out["cost"]) < 2:
                x, valid = sites[0]
                out["site"].append(dict(site=x, valid=valid))
                hidden = [
                    o["hidden"]
                    for o in run_graph("site", weights, [dict(site=a, valid=b) for a, b in sites])
                ]
                context, cvalid = perf.ctx_full(i, weights)
                out["cost"].append(
                    dict(pooled=cost_pooled(hidden, chunks[i]), context=context, valid=cvalid)
                )
        # The structural calibration split is never sent to the encoder.
        # Reuse a real, already-frozen vector solely for project.onnx parity.
        train = ctx.campaign.pending_texts(("train",))
        for key, *_ in train:
            windows = ctx.embeddings(key)
            if windows:
                out["project"].append(dict(embedding=list(struct.unpack("<768e", windows[0][0]))))
                break
        abi.require(out["project"], "missing real project embedding")
        return dict(out)

    def embedded(self, ctx, split):
        """Packs of a held-out split with their encoder windows. The split is encoded
        inside the stage that may open it (``Context.embed_split`` refuses ``test``
        before its seal) and packed under the same exact-text keys as train."""
        if not self.structural:
            ctx.embed_split(split)
            for task in ("dup", "perf"):
                self.embeddings(ctx, task, split)
        return self.pack(ctx, "dup", split), self.pack(ctx, "perf", split)

    def perf_outputs(self, ctx, pack, weights, split):
        """``perf_outputs`` plus the graph head's top span when the candidate has one."""
        out = perf_outputs(pack, weights)
        if self.hotspot is not None:
            for o, top in zip(out, self.hotspot(ctx, split), strict=True):
                if o is not None:
                    o["top_span"] = top
        return out

    def calibration_samples(self, ctx, candidate, split):
        w = candidate["weights"]
        dup, perf = self.embedded(ctx, split)
        d_out, p_out = dup_outputs(dup, w), perf_outputs(perf, w)
        if split == "calib_temp":
            s = {k: [] for k in TEMP_KEYS}
            for m, views in zip(dup.meta, d_out, strict=True):
                if not views:
                    continue
                _, pair, span = views[-1]
                s["pair"].append((pair[0], m["y"]))
                s["pair_f"].append((pair[1], m["ind"]))
                s["span"].append((span[0], m["y"]))
                s["span_f"].append((span[1], m["ind"]))
                s["factor"].append((span[2], m["factor"]))
            for m, o in zip(perf.meta, p_out, strict=True):
                if o is None:
                    continue
                c = o["classes"]
                s["class0"].append((c[:CLASSES], m["classes"][0]))
                s["class1"].append((c[CLASSES:], m["classes"][1]))
                s["flag0"].append((o["flags"][0], _int(m["optimal"])))
                s["flag1"].append((o["flags"][1], _int(m["uncertain"])))
                s["action"].append((o["action_logit"][0], _int(m["actionable"])))
            return s
        abi.require(split == "calib_conformal", "split")
        temps = candidate["temperatures"]
        pair, span, scores = [], [], []
        for m, views in zip(dup.meta, d_out, strict=True):
            if m["y"] is None:
                continue
            for name, rows in (("pair", pair), ("span", span)):
                votes = _vote(views, _student_policy(temps, name), name)
                for level, vote in votes.items():
                    p_true = vote.P if m["y"] else 1 - vote.P
                    rows.append((m["component"], level, min(1.0, max(0.0, p_true))))
                    if name == "pair" and level == len(views) and views:
                        scores.append(1 - p_true)
        cost = [
            (m["component"], _triples(o["quantiles"]), m["targets"])
            for m, o in zip(perf.meta, p_out, strict=True)
            if o is not None
        ]
        stats = dict(scores=scores, validity=validity(dup, w), context=context_validity(perf, w))
        (self._root(ctx) / "calib_conformal.json").write_text(json.dumps(stats))
        return dict(pair=pair, span=span, cost=cost)

    def evaluate(self, ctx, candidate, split):
        route = next(iter(candidate["calibration"]["routes"].values()))
        w = candidate["weights"]
        dup, perf = self.embedded(ctx, split)
        metrics, support = dup_metrics(dup, dup_outputs(dup, w), route)
        cost, cost_support = cost_metrics(perf, self.perf_outputs(ctx, perf, w, split), route)
        metrics.update(cost)
        support.update(cost_support)
        ref = json.loads((self._root(ctx) / "calib_conformal.json").read_text())
        metrics["exchangeable"] = ks_pvalue(ref["scores"], metrics.pop("_scores")) >= 0.05
        drift = [abs(a - b) for a, b in zip(ref["validity"], validity(dup, w), strict=True)]
        drift += [
            abs(a - b) for a, b in zip(ref["context"], context_validity(perf, w), strict=True)
        ]
        metrics["drift_free"] = max(drift, default=1.0) <= 0.05
        metrics["baseline"] = self.baseline_metrics(ctx, dup, perf)
        return dict(metrics, support=support)


def _triples(flat):
    return [list(map(float, flat[3 * i : 3 * i + 3])) for i in range(5)]


def validity(pack, weights):
    """Per-column validity rate of the served (full-fp32) R3 pair features."""
    if not pack.meta:
        return [0.0] * 328
    total = [0.0] * 328
    for i in range(len(pack.meta)):
        for k, v in enumerate(pack.dup_full(i, weights)[1]):
            total[k] += v
    return [t / len(pack.meta) for t in total]


def context_validity(pack, weights):
    if not pack.meta:
        return [0.0] * 8
    total = [0.0] * 8
    for i in range(len(pack.meta)):
        for k, v in enumerate(pack.ctx_full(i, weights)[1]):
            total[k] += v
    return [t / len(pack.meta) for t in total]


def dup_logits(family, values, n):
    """Teacher outputs -> [clone, indeterminate, factor] logits, NaN when absent."""
    out = [[math.nan] * 3 for _ in range(n)]
    if values is None:
        return _Matrix(out)
    if family == "gbdt":
        for key, col in (("clone", 0), ("ind", 1)):
            for i, row in enumerate(values.get(key) or []):
                out[i][col] = logit(row[1])
    else:
        for i, row in enumerate(values):
            for col, v in enumerate(row[:3]):
                out[i][col] = v if v is not None else math.nan
    return _Matrix(out)


def perf_logits(family, values, n):
    """Teacher outputs -> (classes [n][2][7], action [n]) logits, NaN when absent."""
    classes = [[[math.nan] * CLASSES for _ in range(2)] for _ in range(n)]
    action = [math.nan] * n
    if family == "P1":
        for axis, key in enumerate(("cpu", "peak")):
            for i, row in enumerate(values.get(key) or []):
                classes[i][axis] = [math.log(max(p, 1e-6)) for p in row]
        for i, row in enumerate(values.get("action") or []):
            action[i] = logit(row[1])
    else:
        for i, row in enumerate(values):
            classes[i] = [row[:CLASSES], row[CLASSES : 2 * CLASSES]]
            action[i] = row[2 * CLASSES]
    return classes, action


class _Matrix(list):
    """Row lists with a column view: ``m[:, 0]``."""

    def __getitem__(self, key):
        if isinstance(key, tuple):
            rows, col = key
            return [r[col] for r in list.__getitem__(self, rows)]
        return list.__getitem__(self, key)


def hotspot_columns(family, row):
    """P2 / P3 rows end with the absolute [start, end] of their top site (NaN: none)."""
    if family not in HOTSPOT_FAMILIES or row is None or len(row) < 2 * CLASSES + 3:
        return None
    start, end = row[-2], row[-1]
    if start is None or end is None or not (math.isfinite(start) and math.isfinite(end)):
        return None
    return [int(start), int(end)]


def teacher_scores(task, family, tune, n):
    if task == "dup":
        scores = []
        for clone, ind, factor in dup_logits(family, tune, n):
            if not math.isfinite(clone):
                scores.append(None)
                continue
            s = dict(p=sigmoid(clone))
            if math.isfinite(ind):
                s["ind"] = sigmoid(ind)
            if math.isfinite(factor):
                s["factor"] = sigmoid(factor)
            scores.append(s)
        return scores
    classes, action = perf_logits(family, tune, n)
    preds = []
    for i in range(n):
        c = classes[i]
        finite = [all(math.isfinite(v) for v in axis) for axis in c]
        pred = dict(
            cpu=_argmax(c[0]) if finite[0] else None,
            peak=_argmax(c[1]) if finite[1] else None,
            action=math.isfinite(action[i]) and action[i] >= 0,
        )
        span = hotspot_columns(family, tune[i]) if family in HOTSPOT_FAMILIES else None
        if span is not None:
            pred["hotspot"] = span
        preds.append(pred)
    return preds


def dup_metrics(pack, outputs, route):
    """Audit/test metrics of the served cascade, with their supports."""
    rows, queries, scores = [], defaultdict(list), []
    errors = dict.fromkeys(cal.ERROR_KEYS, 0)
    covered = dict(pair=[], span=[])
    ece = []
    span_counts = [0, 0, 0]
    span_support = 0
    for i, (m, views) in enumerate(zip(pack.meta, outputs, strict=True)):
        pv = _vote(views, route["pair"], "pair")
        sv = _vote(views, route["span"], "span")
        top = pv[len(views)]
        alert = top.decision == 1
        span_alert = sv[len(views)].decision == 1
        factor = (
            span_alert
            and bool(views)
            and sigmoid(views[-1][2][2] / route["factor_temperature"]) >= route["factor_tau"]
        )
        y = m["y"]
        if y is not None:
            covered["pair"].append(int(y) in top.labels)
            covered["span"].append(int(y) in sv[len(views)].labels)
            if views:
                ece.append((top.P, int(y)))
                scores.append(1 - (top.P if y else 1 - top.P))
            wrong = {k: v.decision is not None and v.decision != y for k, v in pv.items()}
            for key, (hi, lo) in zip(cal.ERROR_KEYS, ((3, 2), (2, 1), (1, 0), (3, 0)), strict=True):
                hi, lo = min(hi, len(views)), min(lo, len(views))
                errors[key] += int(wrong[lo] and not wrong[hi]) if hi != lo else 0
        regions = [tuple(r) for r in m["regions"] if r[0] < r[1]]
        gold = [tuple(map(tuple, g)) for g in m["gold"] if all(a < b for a, b in g)]
        pred = [tuple(regions)] if span_alert and len(regions) == 2 else []
        if pred or gold:
            span_support += 1
            s = abl.span_f1(pred, gold, intra=m["relation"] == "intra_fn")
            span_counts = [
                span_counts[0] + s["tp"],
                span_counts[1] + s["fp"],
                span_counts[2] + s["fn"],
            ]
        rows.append(
            dict(
                label=m["label"],
                applicable=m["applicable"],
                alert=alert,
                clone_type=m["clone_type"],
                factorable=None if m["factor"] is None else bool(m["factor"]),
                factor_alert=factor,
                duplicate=m["duplicate"],
                hard_negative=m["hard_negative"],
                boilerplate=m["boilerplate"],
                P=top.P,
            )
        )
        if m["query_id"]:
            queries[m["query_id"]].append(i)
    pw = abl.pairwise(rows)
    recall = abl.recall_at_10(
        (
            sorted(idx, key=lambda i: -rows[i]["P"]),
            [i for i in idx if pack.meta[i]["relevant"]],
        )
        for idx in queries.values()
    )

    def n(keep):
        return sum(1 for r in rows if keep(r))

    labelled = len(covered["pair"])
    metrics = dict(
        strict_f1=pw["strict"]["f1"],
        strict_precision=pw["strict"]["precision"],
        strict_recall=pw["strict"]["recall"],
        type34_f1=pw["type34"]["f1"],
        span_f1=abl.scores(*span_counts)["f1"],
        recall10=recall["recall10"],
        factor_f1=pw["factor"]["f1"],
        coverage_pair=abl.mean(covered["pair"]),
        coverage_span=abl.mean(covered["span"]),
        hard_neg_fpr=pw["hard_neg_fpr"],
        boilerplate_fpr=pw["boilerplate_fpr"],
        ece_pair=abl.ece(ece),
        _scores=scores,
        **errors,
    )
    strict = n(lambda r: r["label"] in "AD")
    support = dict(
        strict_f1=strict,
        strict_precision=strict,
        strict_recall=strict,
        type34_f1=n(lambda r: r["label"] in "AD" and r["clone_type"] in (3, 4)),
        span_f1=span_support,
        recall10=recall["support"],
        factor_f1=n(lambda r: r["factorable"] is not None),
        coverage_pair=labelled,
        coverage_span=labelled,
        hard_neg_fpr=n(lambda r: r["label"] in "DE" and r["hard_negative"]),
        boilerplate_fpr=n(lambda r: r["label"] in "DE" and r["boilerplate"]),
        ece_pair=len(ece),
        **dict.fromkeys(cal.ERROR_KEYS, labelled),
    )
    return metrics, support


def baseline_dup_metrics(pack, scores, threshold):
    """``VERSUS['dup']`` metrics of a deterministic score (None: no alert), computed with
    the formulas of ``dup_metrics``: a deterministic alert localizes the two regions."""
    rows, queries = [], defaultdict(list)
    span_counts = [0, 0, 0]
    for i, (m, p) in enumerate(zip(pack.meta, scores, strict=True)):
        alert = p is not None and p >= threshold
        regions = [tuple(r) for r in m["regions"] if r[0] < r[1]]
        gold = [tuple(map(tuple, g)) for g in m["gold"] if all(a < b for a, b in g)]
        pred = [tuple(regions)] if alert and len(regions) == 2 else []
        if pred or gold:
            s = abl.span_f1(pred, gold, intra=m["relation"] == "intra_fn")
            span_counts = [c + s[k] for c, k in zip(span_counts, ("tp", "fp", "fn"), strict=True)]
        rows.append(
            dict(
                label=m["label"],
                applicable=m["applicable"],
                alert=alert,
                clone_type=m["clone_type"],
                factorable=None,
                factor_alert=False,
                duplicate=m["duplicate"],
                hard_negative=m["hard_negative"],
                boilerplate=m["boilerplate"],
                P=-1.0 if p is None else float(p),
            )
        )
        if m["query_id"]:
            queries[m["query_id"]].append(i)
    pw = abl.pairwise(rows)
    recall = abl.recall_at_10(
        (
            sorted(idx, key=lambda i: -rows[i]["P"]),
            [i for i in idx if pack.meta[i]["relevant"]],
        )
        for idx in queries.values()
    )
    return dict(
        strict_f1=pw["strict"]["f1"],
        type34_f1=pw["type34"]["f1"],
        span_f1=abl.scores(*span_counts)["f1"],
        recall10=recall["recall10"],
    )


def baseline_cost_metrics(pack, preds):
    """``VERSUS['cost']`` metrics of deterministic predictions, with the formulas of
    ``cost_metrics``: the runtime opaque dominant abstains for the baseline too."""
    actions, cpu, peak, top1 = [], [], [], []
    for m, s in zip(pack.meta, preds, strict=True):
        s = {} if s is None or m["masked"] else s
        if m["actionable"] is not None:
            actions.append((bool(m["actionable"]), bool(s.get("action")), True))
        cpu.append((m["classes"][0], s.get("cpu")))
        peak.append((m["classes"][1], s.get("peak")))
        if m["gold_ids"] and not any(m["opaque"]):
            top1.append((hotspot_id(s.get("hotspot"), m["gold_ids"]), m["gold_ids"]))
    return dict(
        action_f1=abl.action_scores(actions)["f1"],
        cpu_macro_f1=abl.macro_f1(cpu)["macro_f1"],
        peak_macro_f1=abl.macro_f1(peak)["macro_f1"],
        top1=abl.top1(top1),
    )


def cost_metrics(pack, outputs, route):
    actions, cpu, peak, ops, peak_t, top1 = [], [], [], [], [], []
    opaque, rust_opaque, cover = [], [], []
    n_optimal = fp_optimal = 0
    for m, o in zip(pack.meta, outputs, strict=True):
        # Served behaviour: the runtime opaque_dominant (sci-cost rule, opaque or missing
        # sites) forces UNKNOWN; ground-truth opacity is only the evaluation population.
        dominant = m["masked"] or o is None
        alert = False
        uncertain = dominant
        pred = {}
        if not dominant:
            c = o["classes"]
            pred = dict(cpu=_argmax(c[:CLASSES]), peak=_argmax(c[CLASSES:]))
            q = _triples(o["quantiles"])
            alert, bounds = cal.action_allowed(
                route,
                o["flags"],
                o["action_logit"][0],
                q,
                applicable=True,  # sci-ml has no applicability gate (sci-cost proves it)
                opaque=False,
            )
            t_unc = route["flag_temperature"][1]
            uncertain = sigmoid(o["flags"][1] / t_unc) > route["max_uncertain"]
            for (lo, hi), t in zip(bounds, m["targets"], strict=True):
                if t is not None:
                    cover.append(lo <= t <= hi)
            ops.append((m["targets"][0], q[0][0]))
            peak_t.append((m["targets"][1], q[1][0]))
        if m["actionable"] is not None:
            actions.append((bool(m["actionable"]), alert, True))
        cpu.append((m["classes"][0], pred.get("cpu")))
        peak.append((m["classes"][1], pred.get("peak")))
        if m["gold_ids"] and not any(m["opaque"]):  # a served abstention is a miss
            hit = None if dominant else hotspot_id(top_site(m, o), m["gold_ids"])
            top1.append((hit, m["gold_ids"]))
        if any(m["opaque"]):
            # Real abstention: runtime opaque_dominant or the calibrated uncertain head.
            opaque.append(not alert and uncertain)
        if m["rust_opaque"]:
            rust_opaque.append(not alert)
        if m["optimal"]:
            n_optimal += 1
            fp_optimal += int(alert)
    a = abl.action_scores(actions)
    cpu_f1, peak_f1 = abl.macro_f1(cpu), abl.macro_f1(peak)
    metrics = dict(
        action_f1=a["f1"],
        action_precision=a["precision"],
        action_recall=a["recall"],
        cpu_macro_f1=cpu_f1["macro_f1"],
        peak_macro_f1=peak_f1["macro_f1"],
        spearman_ops=abl.spearman(ops),
        spearman_peak=abl.spearman(peak_t),
        top1=abl.top1(top1),
        coverage_cost=abl.mean(cover),
        opaque_abstention=abl.mean(opaque),
        rust_opaque_abstention=abl.mean(rust_opaque),
        n_optimal=n_optimal,
        fp_optimal=fp_optimal,
    )
    support = dict(
        action_f1=len(actions),
        action_precision=len(actions),
        action_recall=len(actions),
        cpu_macro_f1=sum(map(bool, cpu_f1["support"])) and sum(cpu_f1["support"]),
        peak_macro_f1=sum(map(bool, peak_f1["support"])) and sum(peak_f1["support"]),
        spearman_ops=len(ops),
        spearman_peak=len(peak_t),
        top1=len(top1),
        coverage_cost=len(cover),
        opaque_abstention=len(opaque),
        rust_opaque_abstention=len(rust_opaque),
    )
    return metrics, support


def slice_timeout(family, n_train, n_tune):
    """1.25 x work / P10 + fixed start, the pilot's wave4 rule, capped at 30 min."""
    rate = cv.P10[RATES[family]]
    units = n_train * PASSES[family] + n_tune
    if RATES[family] == "nodes":
        units *= cv.NODES_PER_PAIR
    seconds = math.ceil(1.25 * units / rate) + cv.SLICE_FIXED_S + LAUNCH_S
    return int(min(cv.SLICE_MAX_S, seconds))


def git_commit():
    try:
        out = subprocess.run(
            ["git", "rev-parse", "HEAD"],
            cwd=rust_bridge.ROOT,
            capture_output=True,
            text=True,
            timeout=30,
            check=True,
        ).stdout.strip()
    except (subprocess.SubprocessError, OSError):
        return "unknown"
    return out if re.fullmatch(r"[0-9a-f]{40}", out) else "unknown"


def build_prod_adapters():
    """``--adapters sci_ml_jobs_v2.prod_adapters:build_prod_adapters``."""
    abi.require(sys.byteorder == "little", "little-endian host")
    return ProdAdapters()
