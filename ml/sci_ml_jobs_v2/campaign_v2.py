"""Wave 4B campaign: six resumable stages, one L4, <= 24 USD, SQLite WAL checkpoint.

Stages run in order and each completed stage is committed with the SHA-256 of its
canonical JSON result. A restart skips completed stages, resumes embedding slices and
per-family fits from their units, and never reopens ``audit`` or ``test``: both are
sealed in the checkpoint before the first labelled row is read. Once ``test`` is
sealed every earlier stage refuses to run (no re-tuning on test).

Heavy work is supplied by a pinned adapters module (``--adapters module:attr``):

* ``preflight() -> (credits_usd, rate_usd_per_s, running_gpu_calls, overhead_usd)``
  read fresh from Modal before every GPU slice.
* ``fit(task, family, seed, ctx) -> dict``: JSON result. GPU work goes through
  ``ctx.gpu(label, timeout_s, worker, payload)`` which enforces the ledger.
* ``predict(task, family, seed, fit, ctx, split) -> list[dict]``: one row per tune
  example with ``id``, ``component`` and the fields used by ``METRICS``.
* ``candidate(ctx, decisions) -> dict`` with ``weights``, ``features``, ``examples``,
  ``model_name``, ``git_commit`` and the tune-selected ``thresholds``.
* ``calibration_samples(ctx, candidate, split)`` for ``calib_temp`` (inputs of
  ``calibration_v2.fit_temperatures``) and ``calib_conformal`` (``pair``, ``span``,
  ``cost`` rows of ``conformal_pair`` / ``conformal_cost``).
* ``evaluate(ctx, candidate, split) -> metrics`` for ``audit`` then ``test``.
"""

import argparse
import contextlib
import copy
import fcntl
import hashlib
import json
import math
import os
import random
import sqlite3
import subprocess
import time
from collections import defaultdict
from importlib import import_module
from pathlib import Path

from sci_ml_jobs.budget import GPU_HOURLY_RATES_USD, BudgetRegistry

from . import abi_v2 as abi
from . import ablation_v2 as abl
from . import calibration_v2 as cal
from . import export_onnx_v2 as ex
from . import rust_bridge
from .modal_v2 import wave4

STAGES = ("inventory", "embed", "train_dup", "train_perf", "calibrate_and_audit", "evaluate_test")
SPLITS = ("train", "tune", "calib_temp", "calib_conformal", "audit", "test")
HOLDOUT = SPLITS[1:]
ACCESS = dict(
    inventory=("train", "tune"),
    embed=("train", "tune"),
    train_dup=("train", "tune"),
    train_perf=("train", "tune"),
    calibrate_and_audit=("calib_temp", "calib_conformal", "audit"),
    evaluate_test=("test",),
)
CAP_USD = 24.0
ENVELOPE_USD = 23.0
RESERVES = dict(network_storage=1.0, retries=2.0, margin=1.0)
# docs/research/modal-v2-pilot-report.md, L4 p10 throughputs.
P10 = dict(tokens=158101.75, pairs=49.3306, nodes=6314.31, samples=54.6989)
RATE = GPU_HOURLY_RATES_USD["L4"] / 3600
SLICE_MAX_S = 1800
SLICE_FIXED_S = 57
NODES_PER_PAIR = 128
# 128-token windows every 96 tokens over code, about 2.9 bytes per token, rounded up.
WINDOW_TOKENS_PER_BYTE = 0.5
EMBED_CACHE_BYTES = 2 * 2**30
EMBED_RETURN_BYTES = 256 * 2**20
# Timeout margin over the P10 128-token windows: whole texts up to 2 046 tokens (quadratic
# attention, padding) and the FP32 reference batches.
EMBED_SLOWDOWN = 4
VECTOR_BYTES = 768 * 2
ENCODER = dict(
    checkpoint="BAAI/bge-base-en-v1.5",
    revision="a5beb1e3e68b9ab74eb54cfd186867f64f240e1a",
    width=128,
    license="mit",
)
REQUIRED_REPOS = 250
SEEDS = abl.SEEDS
N_BOOT = 2000
PARITY_ROWS = 200
FAMILIES = dict(
    dup=("gbdt", "biencoder", "pdg", "fusion"),
    perf=("P1", "P2", "P3"),
)
BASELINE = dict(dup="B0", perf="P0")
STUDENT = dict(dup="student_dup", perf="student_perf")
TEMP_PREFIX = "sci-ml-job-"


def _f1(rows, keep=lambda r: True, y="y", p="alert"):
    return abl.binary((r[y], r[p]) for r in rows if keep(r) and y in r)["f1"]


def _strict_f1(rows):
    strict = [r for r in rows if r.get("label", "A") in ("A", "D")]
    if not any(r.get("y") for r in strict):
        return None
    return _f1(strict)


def _ece(rows):
    return abl.ece((r["p"], int(r["y"])) for r in rows if "p" in r and r.get("y") is not None)


def _macro(axis):
    def metric(rows):
        return abl.macro_f1(r[axis] for r in rows if axis in r)["macro_f1"]

    return metric


def _fpr(flag):
    def metric(rows):
        return abl.mean(bool(r["alert"]) for r in rows if r.get(flag) and not r["y"])

    return metric


def _mean(key):
    return lambda rows: abl.mean(r[key] for r in rows if r.get(key) is not None)


def _span(rows):
    tp, fp, fn = (sum(r.get("span_" + k, 0) for r in rows) for k in ("tp", "fp", "fn"))
    return abl.scores(tp, fp, fn)["f1"] if tp + fp + fn else None


def _action(key):
    def metric(rows):
        data = [
            (r["action_y"], r["action_alert"], r.get("action_valid", True))
            for r in rows
            if "action_y" in r
        ]
        return abl.action_scores(data)[key] if data else None

    return metric


METRICS = dict(
    strict_f1=_strict_f1,
    relaxed_f1=lambda rows: _f1(rows),
    type34_f1=lambda rows: _f1(rows, lambda r: r.get("clone_type") in (3, 4)),
    factor_f1=lambda rows: _f1(rows, y="factorable", p="factor_alert"),
    recall10=_mean("recall10"),
    span_f1=_span,
    boilerplate_reduction=_fpr("boilerplate"),
    ece_reduction=_ece,
    macro_f1=lambda rows: abl.mean(
        x for x in (_macro("cpu")(rows), _macro("peak")(rows)) if x is not None
    ),
    cpu_macro_f1=_macro("cpu"),
    peak_macro_f1=_macro("peak"),
    action_f1=_action("f1"),
    recall=_action("recall"),
    top1=lambda rows: abl.top1(
        (r["hotspot"], r["hotspot_gold"]) for r in rows if "hotspot_gold" in r
    ),
)
LOWER_IS_BETTER = {"boilerplate_reduction", "ece_reduction"}
RELATIVE = {"boilerplate_reduction"}


def canonical(obj):
    return abi.dumps(obj)


def digest(obj):
    return hashlib.sha256(canonical(obj)).hexdigest()


class Checkpoint:
    """SQLite WAL. Stage results, resumable units, one-time seals, train selection."""

    def __init__(self, path):
        self.path = Path(path)
        self.path.parent.mkdir(parents=True, exist_ok=True)
        self.db = sqlite3.connect(self.path, timeout=30, isolation_level=None)
        self.db.execute("pragma journal_mode=wal")
        self.db.execute("pragma synchronous=full")
        self.db.executescript(
            """
            create table if not exists stages(name text primary key, status text not null,
                result text, sha256 text, updated real);
            create table if not exists units(stage text, key text, result text not null,
                sha256 text not null, primary key(stage, key));
            create table if not exists seals(split text primary key, candidate text not null,
                opened real not null);
            create table if not exists inv_rows(dataset text, id text, component text,
                split text, stratum text, h text, primary key(dataset, id));
            create table if not exists inv_texts(key text primary key, bytes integer,
                blob text, start integer, end integer);
            create table if not exists inv_links(dataset text, id text, key text);
            create index if not exists inv_links_key on inv_links(dataset, id);
            create table if not exists selected(dataset text, component text,
                primary key(dataset, component));
            create table if not exists windows(digest text primary key, file text,
                offset integer);
            create table if not exists text_windows(text text, idx integer, window text,
                mass real, primary key(text, idx));
            """
        )

    def close(self):
        self.db.close()

    def stage(self, name):
        row = self.db.execute(
            "select status, result, sha256 from stages where name=?", (name,)
        ).fetchone()
        if not row or row[0] != "done":
            return None
        abi.require(hashlib.sha256(row[1].encode()).hexdigest() == row[2], "checkpoint digest")
        return abi.loads(row[1])

    def start(self, name):
        self.db.execute(
            "insert into stages(name, status, updated) values (?, 'running', ?) "
            "on conflict(name) do update set status='running', updated=excluded.updated",
            (name, time.time()),
        )

    def finish(self, name, result):
        raw = canonical(result).decode()
        self.db.execute(
            "update stages set status='done', result=?, sha256=?, updated=? where name=?",
            (raw, hashlib.sha256(raw.encode()).hexdigest(), time.time(), name),
        )
        return abi.loads(raw)

    def unit(self, stage, key):
        row = self.db.execute(
            "select result, sha256 from units where stage=? and key=?", (stage, key)
        ).fetchone()
        if row is None:
            return None
        abi.require(hashlib.sha256(row[0].encode()).hexdigest() == row[1], "unit digest")
        return abi.loads(row[0])

    def save_unit(self, stage, key, value):
        raw = canonical(value).decode()
        self.db.execute(
            "insert into units values (?, ?, ?, ?)",
            (stage, key, raw, hashlib.sha256(raw.encode()).hexdigest()),
        )
        return abi.loads(raw)

    def seal(self, split, candidate):
        """Open a held-out split exactly once per checkpoint."""
        try:
            self.db.execute("insert into seals values (?, ?, ?)", (split, candidate, time.time()))
        except sqlite3.IntegrityError as exc:
            raise ValueError(f"Invalid ABI v2: {split} already opened") from exc

    def sealed(self, split):
        row = self.db.execute("select candidate from seals where split=?", (split,)).fetchone()
        return row and row[0]


class ModalVolumes:
    """Temporary volume purge and the final ``modal volume list`` emptiness check."""

    def list(self):
        out = subprocess.run(
            ["modal", "volume", "list", "--json"],
            capture_output=True,
            text=True,
            timeout=120,
            check=True,
        )
        return [v.get("Name") or v.get("name") for v in json.loads(out.stdout or "[]")]

    def purge(self, job_id):
        from modal.exception import NotFoundError

        from sci_ml_jobs.modal_app import cleanup_temporary_volume, volume_name_for_job

        # A completed delete may briefly remain visible in the list API.
        if job_id == "final":
            return
        name = volume_name_for_job(job_id)
        if name in self.list():
            with contextlib.suppress(NotFoundError):
                cleanup_temporary_volume(name)
            for delay in (1, 2, 4, 8):
                if name not in self.list():
                    break
                time.sleep(delay)


def invoke_modal(job_id, timeout, worker, payload):
    """Modal 1.7.0 conventions of pilot.py. Small payloads travel by value. Files named
    in ``payload["upload"]`` ({remote path: local path}) go through a temporary Volume
    mounted at ``/artifacts`` and deleted in ``finally``."""
    import modal

    from sci_ml_jobs.modal_app import cleanup_temporary_volume, volume_name_for_job

    from .pilot import image

    abi.require(0 < timeout <= SLICE_MAX_S, "timeout")
    upload = dict(payload.get("upload") or {})
    payload = {k: v for k, v in payload.items() if k != "upload"}
    name = volume_name_for_job(job_id)
    try:
        volumes = {}
        if upload:
            volume = modal.Volume.from_name(name, create_if_missing=True)
            with volume.batch_upload() as batch:
                for remote_path, local in sorted(upload.items()):
                    abi.require(not Path(remote_path).is_absolute(), "volume path")
                    batch.put_file(str(local), "/" + remote_path)
            volumes = {"/artifacts": volume}
        return _run_modal(job_id, timeout, worker, payload, volumes, image)
    finally:
        if upload:
            cleanup_temporary_volume(name)


def _run_modal(job_id, timeout, worker, payload, volumes, image):
    import modal

    app = modal.App(f"sci-w4b-{job_id[:8]}")
    base = image()
    if payload.get("pip"):  # pinned extras of the encoder's remote code (einops)
        base = base.pip_install(*payload["pip"])
    remote = app.function(
        image=base.add_local_python_source("sci_ml_jobs", "sci_ml_jobs_v2", "sci_bench"),
        gpu="L4",
        cpu=(2, 2),
        memory=(8192, 8192),
        retries=0,
        max_containers=1,
        timeout=int(timeout),
        startup_timeout=120,
        scaledown_window=2,
        volumes=volumes,
    )(worker)
    with app.run():
        return remote.remote(payload)


def _sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for block in iter(lambda: fh.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def encoder_digests(checkpoint, revision):
    """SHA-256 of the pinned weights (``model.safetensors``) and ``tokenizer.json``."""
    from huggingface_hub import hf_hub_download

    return dict(
        encoder_sha256=_sha256_file(
            hf_hub_download(checkpoint, "model.safetensors", revision=revision)
        ),
        tokenizer_sha256=_sha256_file(
            hf_hub_download(checkpoint, "tokenizer.json", revision=revision)
        ),
    )


EMBED_BATCH_TOKENS = 16384


def embed_worker(payload):
    """Remote: frozen windows, deduplicated by token digest, FP16 compute and storage.

    An FP32 copy of the encoder re-encodes the shortest, quartile and longest batches:
    the minimum cosine against the stored FP16 vectors must stay >= 0.999.

    Mask-aware mean pooling over bare windows, or the CLS state of ``[CLS] ids [SEP]``
    when ``pooling`` is ``cls`` (CodeRankEmbed's sentence-transformers pooling). With
    ``full_max`` a text of at most that many tokens is one window (the whole text, the
    vector ``EmbeddingStore::get`` serves); longer texts use ``width`` windows. With
    ``offsets`` the UTF-8 ``token_boundaries`` of windowed texts are returned as well.
    The pinned encoder and tokenizer files are hashed (``encoder_sha256``,
    ``tokenizer_sha256``) for ``calibration.json`` and the ``sci-embeddings/1`` header."""
    import torch
    from torch.nn.functional import normalize

    from . import embed_v2
    from . import models_v2 as models

    tokenizer, encoder = models.frozen_encoder(
        payload["checkpoint"],
        payload["revision"],
        trust_remote_code=payload.get("trust_remote_code", False),
    )
    digests = encoder_digests(payload["checkpoint"], payload["revision"])
    begin = time.monotonic()
    abi.require("L4" in torch.cuda.get_device_name(), "GPU")
    torch.backends.cuda.matmul.allow_tf32 = False
    torch.backends.cudnn.allow_tf32 = False
    reference = encoder.cuda().float()
    encoder = copy.deepcopy(reference).half()
    width = payload["width"]
    full_max = payload.get("full_max")
    cls = payload.get("pooling", "mean") == "cls"
    abi.require(payload.get("pooling", "mean") in ("mean", "cls"), "pooling")
    records, pending, seen, boundaries = [], [], set(), {}
    for text_id, text in payload["texts"]:
        tokens = tokenizer.encode(text, add_special_tokens=False)
        if full_max and 0 < len(tokens) <= full_max:
            pieces = [(tokens, 1.0)]
        else:
            pieces = models.windows(tokens, width)
            if payload.get("offsets") and len(tokens) > width:
                enc = tokenizer(text, add_special_tokens=False, return_offsets_mapping=True)
                abi.require(list(enc["input_ids"]) == list(tokens), "offset tokens")
                boundaries[text_id] = embed_v2.byte_boundaries(text, enc["offset_mapping"])
        for i, (ids, mass) in enumerate(pieces):
            if cls:
                ids = tokenizer.build_inputs_with_special_tokens(ids)
            key = hashlib.sha256(abi.dumps(ids)).hexdigest()
            records.append((text_id, i, key, mass))
            if key not in seen:
                seen.add(key)
                pending.append((key, ids))
    pending.sort(key=lambda item: len(item[1]))
    vectors = {}
    cosine = 1.0

    def pool(batch, model):
        mask = batch["attention_mask"].unsqueeze(-1)
        h = model(
            input_ids=batch["input_ids"], attention_mask=batch["attention_mask"]
        ).last_hidden_state.float()
        return normalize(h[:, 0] if cls else (h * mask).sum(1) / mask.sum(1), dim=-1)

    batches, current = [], []
    for item in pending:
        if current and (len(current) + 1) * len(item[1]) > EMBED_BATCH_TOKENS:
            batches.append(current)
            current = []
        current.append(item)
    if current:
        batches.append(current)
    n = len(batches)
    check = {0, n // 4, n // 2, (3 * n) // 4, n - 1} if n else set()
    checked = 0
    with torch.inference_mode():
        for b, chunk in enumerate(batches):
            batch = tokenizer.pad(
                [dict(input_ids=ids) for _, ids in chunk], padding=True, return_tensors="pt"
            ).to("cuda")
            stored = pool(batch, encoder).half()
            abi.require(torch.isfinite(stored).all().item(), "nonfinite window")
            if b in check:
                exact = pool(batch, reference)
                cosine = min(
                    cosine,
                    torch.nn.functional.cosine_similarity(exact, stored.float(), dim=1)
                    .min()
                    .item(),
                )
                checked += len(chunk)
            for (key, _), vector in zip(chunk, stored.cpu().numpy(), strict=True):
                vectors[key] = vector.tobytes()
            if b % 200 == 0 or b == n - 1:
                print(f"embed batch {b + 1}/{n} {time.monotonic() - begin:.0f}s", flush=True)
    abi.require(cosine >= 0.999, f"FP16 cosine {cosine}")
    # Only the first occurrence of a window carries its vector.
    windows = [(t, i, k, m, vectors.pop(k, None)) for t, i, k, m in records]
    return dict(
        windows=windows,
        boundaries=boundaries,
        finished=True,
        seconds=time.monotonic() - begin,
        cosine_min=cosine,
        checked=checked,
        unique=len(pending),
        max_tokens=max((len(ids) for _, ids in pending), default=0),
        **digests,
    )


def paired_bootstrap(groups, key, *, n_boot=N_BOOT, seed=42, margin=0.0, max_undefined=0.01):
    """Groups are lists of (baseline_row, candidate_row) per component.

    A draw that loses a required stratum (e.g. a class for macro-F1) leaves the metric
    undefined. Such draws are excluded and counted, up to ``max_undefined`` of them.
    """
    metric = METRICS[key]
    groups = list(groups)
    abi.require(len(groups) >= 2, "components")

    def gain(draw):
        a = [x for g in draw for x, _ in g]
        b = [y for g in draw for _, y in g]
        ma, mb = metric(a), metric(b)
        if ma is None or mb is None:
            return None
        if key in RELATIVE:
            return (ma - mb) / ma if ma else 0.0
        return ma - mb if key in LOWER_IS_BETTER else mb - ma

    point = gain(groups)
    abi.require(point is not None, f"support {key}")
    rng = random.Random(seed)
    from .bootstrap_counts import samples

    draws = samples(groups, key, n_boot, seed) if len(groups) >= 100 else None
    if draws is None:
        draws = [gain(rng.choices(groups, k=len(groups))) for _ in range(n_boot)]
    undefined = draws.count(None)
    abi.require(undefined <= max_undefined * n_boot, f"support {key}")
    draws = sorted(d for d in draws if d is not None)
    n = len(draws)
    return dict(
        gain=point,
        lower=draws[math.ceil(0.025 * n) - 1],
        upper=draws[math.ceil(0.975 * n) - 1],
        p=(1 + sum(d <= -margin for d in draws)) / (n + 1),
        components=len(groups),
        undefined_draws=undefined,
    )


def pair_rows(baseline, candidate):
    """Rows keyed by (seed, id). Every candidate row needs its baseline twin."""
    base = {(s, r["id"]): r for s, rows in baseline.items() for r in rows}
    groups = defaultdict(list)
    for s, rows in candidate.items():
        for r in rows:
            twin = base.get((s, r["id"])) or base.get((None, r["id"]))
            abi.require(twin is not None and twin["component"] == r["component"], "paired rows")
            groups[r["component"]].append((twin, r))
    return list(groups.values())


def flags_sensitivity(weights, tol=1e-5):
    """Each of the 2 x 256 pooled dimensions moves its flag by exactly its weight."""
    w = weights["cost_flags_weight"]
    abi.require(len(w) == 2 * 264, "cost_flags_weight")
    zero = dict(pooled=[0.0] * 256, context=[0.0] * 8, valid=[0.0] * 8)
    base = [float(v) for v in ex.reference("cost", weights, zero)["flags"]]
    peak = 0.0
    for i in range(256):
        pooled = [0.0] * 256
        pooled[i] = 1.0
        out = ex.reference("cost", weights, dict(zero, pooled=pooled))
        moved = [float(v) for v in out["flags"]]
        for j in range(2):
            delta = moved[j] - base[j]
            expected = w[264 * j + i]
            abi.require(
                delta != 0 and abs(delta - expected) <= tol + 1e-4 * abs(expected),
                "flags sensitivity",
            )
            peak = max(peak, abs(delta - expected))
    return peak


def reference_vectors(weights, rows=PARITY_ROWS):
    """``reference_vectors.json`` layout of fixtures/ml/v2_valid, read by parity_check_v2."""

    def flat(values):
        if hasattr(values, "tolist"):
            values = values.tolist()
        return [float(v) for v in values]

    refs = {}
    for name in ex.INPUTS:
        cases = []
        for x in ex.vectors(name, rows):
            y = ex.reference(name, weights, x)
            cases.append(
                [[flat(x[k]) for k in ex.INPUTS[name]], [flat(y[k]) for k in ex.OUTPUTS[name]]]
            )
        refs[name] = cases
    refs["flags_weight"] = [float(v) for v in weights["cost_flags_weight"]]
    return refs


class Context:
    """What adapters may touch: guarded split access, the GPU ledger, resumable units."""

    def __init__(self, campaign, stage):
        self.campaign = campaign
        self.stage = stage
        self.root = campaign.root
        self.teacher = None

    def _guard(self, split):
        abi.require(split in ACCESS[self.stage], f"split {split} closed in {self.stage}")

    def keep(self, dataset, split):
        if split != "train" or not self.campaign.subsampled():
            return None
        kept = {
            c
            for (c,) in self.campaign.ckpt.db.execute(
                "select component from selected where dataset=?", (dataset,)
            )
        }
        return lambda row: row["component"] in kept

    def rows(self, dataset, split):
        self._guard(split)
        yield from rust_bridge.iter_rows(self.root, dataset, split, keep=self.keep(dataset, split))

    def features(self, dataset, split, *, features=None, sci=None, **options):
        self._guard(split)
        with rust_bridge.Extractor(self.campaign.extractor) as extractor:
            yield from rust_bridge.stream_features(
                self.root,
                dataset,
                split,
                extractor=extractor,
                sci=sci,
                features=features,
                keep=self.keep(dataset, split),
                **options,
            )

    def embeddings(self, text_key):
        return self.campaign.embedding(text_key)

    def embed_split(self, split):
        """Encode a split's texts. Test texts only after the test seal."""
        self._guard(split)
        abi.require(split != "test" or self.campaign.ckpt.sealed("test"), "test sealed")
        return self.campaign.embed_splits(self, (split,))

    def gpu(self, label, timeout, worker, payload):
        return self.campaign.gpu(f"{self.stage}/{label}", timeout, worker, payload)

    def unit(self, key, compute):
        found = self.campaign.ckpt.unit(self.stage, key)
        return (
            found if found is not None else self.campaign.ckpt.save_unit(self.stage, key, compute())
        )


class Campaign:
    def __init__(
        self,
        root,
        checkpoint,
        *,
        budget_db=None,
        adapters=None,
        invoke=invoke_modal,
        volumes=None,
        verify_report=None,
        output_model_dir=None,
        report=None,
        extractor=None,
        parity_checker=None,
        seed=42,
        envelope_usd=ENVELOPE_USD,
        cap_usd=CAP_USD,
    ):
        self.root = Path(root)
        self.ckpt = Checkpoint(checkpoint)
        self.cache_dir = Path(str(checkpoint) + ".embed")
        self.adapters = adapters
        self.encoder = getattr(adapters, "encoder", None) or ENCODER
        self.invoke = invoke
        self.volumes = volumes or ModalVolumes()
        self.verify_report = verify_report
        self.output_model_dir = Path(output_model_dir) if output_model_dir else None
        self.report = Path(report) if report else None
        self.extractor = extractor
        self.parity_checker = parity_checker
        self.seed = seed
        abi.require(0 < envelope_usd < cap_usd <= CAP_USD, "budget cap")
        self.envelope = envelope_usd
        self.cap = cap_usd
        self.registry = BudgetRegistry(
            budget_db or str(checkpoint) + ".budget.sqlite",
            budget_cap_usd=cap_usd,
            margin_ratio=0,
            max_timeout_s=SLICE_MAX_S,
        )
        self.overhead = 0.0
        self.gpu_calls = 0
        self.embed_stats = []
        self.results = {}

    # ---- GPU ledger -------------------------------------------------------------

    def gpu(self, label, timeout, worker, payload):
        abi.require(0 < timeout <= SLICE_MAX_S, "slice > 30 min")
        summary = self.registry.summary()
        abi.require(summary.active_count == 0, "concurrent GPU")
        credits, rate, running, extras = self.adapters.preflight()
        abi.require(
            abi.number(credits)
            and credits >= summary.remaining_usd
            and 0 < rate <= RATE
            and running == 0
            and abi.number(extras)
            and extras >= 0,
            "billing",
        )
        cost = RATE * timeout
        abi.require(
            summary.committed_usd + cost + self.overhead + extras
            <= self.cap - RESERVES["network_storage"],
            "envelope",
        )
        self.overhead += extras
        job = self.registry.reserve("L4", timeout)
        self.registry.mark_running(job)
        self.gpu_calls += 1
        status = "failed"
        try:
            result = self.invoke(job, timeout, worker, dict(payload, label=label))
            status = "succeeded"
            return result
        finally:
            # Never refund unused time on unverified remote billing.
            self.registry.settle(job, self.registry.get_reservation(job).reserved_cost_usd, status)
            self.volumes.purge(job)
            abi.require(not self.volumes.list(), "modal volume list not empty")

    # ---- driver -----------------------------------------------------------------

    def subsampled(self):
        inv = self.results.get("inventory") or self.ckpt.stage("inventory")
        return bool(inv and inv["subsample"]["fraction"] < 1)

    def run(self, until="evaluate_test"):
        abi.require(until in STAGES, "stage")
        stages = STAGES[: STAGES.index(until) + 1]
        lock_path = Path(str(self.ckpt.path) + ".lock")
        with lock_path.open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            abi.require(not self.registry.summary().active_count, "concurrent GPU")
            try:
                for stage in stages:
                    done = self.ckpt.stage(stage)
                    if done is not None:
                        self.results[stage] = done
                        if stage == "inventory":
                            self.check_manifests(done)
                        continue
                    if self.ckpt.sealed("test"):
                        raise ValueError(f"Invalid ABI v2: test opened, {stage} cannot re-tune")
                    self.ckpt.start(stage)
                    result = getattr(self, stage)(Context(self, stage))
                    self.results[stage] = self.ckpt.finish(stage, result)
            finally:
                if self.gpu_calls:
                    self.volumes.purge("final")
                    abi.require(not self.volumes.list(), "modal volume list not empty")
        return dict(
            completed=[s for s in STAGES if self.ckpt.stage(s) is not None],
            ledger=self.registry.summary().to_dict(),
            results=self.results,
        )

    # ---- stage 0 ----------------------------------------------------------------

    def manifests(self):
        out = {}
        for dataset in ("dup_v2", "perf_v2"):
            m = abi.loads((self.root / dataset / "manifest.json").read_bytes())
            body = {k: v for k, v in m.items() if k != "manifest_sha256"}
            raw = json.dumps(body, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
            abi.require(
                hashlib.sha256(raw.encode()).hexdigest() == m["manifest_sha256"],
                f"{dataset} manifest digest",
            )
            leakage = m.get("leakage", {})
            abi.require(
                leakage.get("quarantined") == 0 and leakage.get("ok") is True, f"{dataset} leakage"
            )
            out[dataset] = m
        return out

    def check_manifests(self, inventory):
        current = {k: m["manifest_sha256"] for k, m in self.manifests().items()}
        abi.require(current == inventory["manifests"], "data changed since inventory")

    def verify(self):
        if self.verify_report:
            report = abi.loads(Path(self.verify_report).read_bytes())
        else:
            raise ValueError("Provide --verify-report from harvest to keep test sealed")
        gate = report.get("production_audit_gate", {})
        audit = report.get("audit_optimal_distinct_repos", gate.get("distinct_audit_sources"))
        test = report.get("test_optimal_distinct_repos", gate.get("distinct_test_sources"))
        checks = dict(
            verify_zero_leakage=report.get("verify_zero_leakage") is True,
            quarantined=report.get("quarantined") == 0,
            f_labeled_negative=report.get("f_labeled_negative") == 0,
            audit_optimal_distinct_repos=type(audit) is int and audit >= REQUIRED_REPOS,
            test_optimal_distinct_repos=type(test) is int and test >= REQUIRED_REPOS,
        )
        for key, ok in checks.items():
            abi.require(ok, key)
        return dict(
            audit_optimal_distinct_repos=audit,
            test_optimal_distinct_repos=test,
            verify_zero_leakage=True,
            report_sha256=digest(report),
        )

    def scan_inventory(self):
        db = self.ckpt.db
        if db.execute("select count(*) from inv_rows").fetchone()[0]:
            return
        # embed_keys reads perf sources (def spans): warm the optional pack-ordered cache.
        for dataset in ("dup_v2", "perf_v2"):
            for split in ACCESS["inventory"]:
                if (self.root / dataset / split).is_dir():
                    rust_bridge.prefetch_sources(self.root, dataset, split)
        db.execute("begin")
        store = rust_bridge.BlobStore(self.root)
        for dataset in ("dup_v2", "perf_v2"):
            for split in ACCESS["inventory"]:
                folder = self.root / dataset / split
                if not folder.is_dir():
                    continue
                for rows in rust_bridge.iter_rows(self.root, dataset, split):
                    for row in rows:
                        size = 0
                        # The exact texts Rust projects (rust_bridge.embed_keys).
                        for key, blob, start, end in rust_bridge.embed_keys(store, dataset, row):
                            size += end - start
                            db.execute(
                                "insert or ignore into inv_texts values (?, ?, ?, ?, ?)",
                                (key, end - start, blob, start, end),
                            )
                            db.execute(
                                "insert into inv_links values (?, ?, ?)", (dataset, row["id"], key)
                            )
                        bucket = next(b for b in (256, 1024, 4096, 2**63) if size < b)
                        if dataset == "dup_v2":
                            stratum = (
                                row["label"],
                                row["clone_type"],
                                row["relation"],
                                row["task"],
                                bucket,
                            )
                        else:
                            stratum = (
                                row["optimal"],
                                row["actionable"],
                                row["uncertain"],
                                any(row["opaque"]),
                                bucket,
                            )
                        h = hashlib.sha256(f"{self.seed}:{row['component']}".encode()).hexdigest()
                        db.execute(
                            "insert into inv_rows values (?, ?, ?, ?, ?, ?)",
                            (dataset, row["id"], row["component"], split, json.dumps(stratum), h),
                        )
        store.close()
        db.execute("commit")

    def workload(self, splits=SPLITS, train="all"):
        """Units for one joint epoch. ``train`` is all, selected or none."""
        db = self.ckpt.db
        clause = {
            "all": "1",
            "selected": "r.component in (select component from selected s "
            "where s.dataset = r.dataset)",
            "none": "0",
        }[train]
        marks = ",".join("?" * len(splits))
        where = f"r.split in ({marks}) and (r.split != 'train' or {clause})"
        counts = dict(
            db.execute(
                f"select r.dataset, count(*) from inv_rows r where {where} group by r.dataset",
                splits,
            ).fetchall()
        )
        (size,) = db.execute(
            f"select coalesce(sum(t.bytes), 0) from inv_texts t where t.key in ("
            f"select l.key from inv_links l join inv_rows r using(dataset, id) where {where})",
            splits,
        ).fetchone()
        # No held-out payloads before their stages. Charge raw shard bytes as
        # a planning estimate for unseen code, with exact manifest row counts.
        for dataset, manifest in self.manifests().items():
            for shard in manifest["shards"]:
                if shard["split"] in splits and shard["split"] not in ACCESS["inventory"]:
                    counts[dataset] = counts.get(dataset, 0) + shard["example_count"]
                    size += shard["raw_bytes"]
        pairs = counts.get("dup_v2", 0)
        return dict(
            tokens=math.ceil(size * WINDOW_TOKENS_PER_BYTE),
            pairs=pairs,
            nodes=pairs * NODES_PER_PAIR,
            samples=counts.get("perf_v2", 0),
            bytes=size,
        )

    @staticmethod
    def price(work):
        units = {k: max(work[k], 1) for k in ("tokens", "pairs", "nodes", "samples")}
        plan = wave4(P10, **units)
        total = plan["compute_usd"] + sum(RESERVES.values())
        return dict(
            t_prevu=plan["t_prevu"],
            stages=plan["stages"],
            compute_usd=plan["compute_usd"],
            reserves=RESERVES,
            total_usd=total,
        )

    def select(self, fraction):
        db = self.ckpt.db
        db.execute("delete from selected")
        db.execute(
            """
            insert or ignore into selected
            select dataset, component from (
              select dataset, component,
                     row_number() over (partition by dataset, stratum order by h, component) rn,
                     count(*) over (partition by dataset, stratum) n
              from (select distinct dataset, stratum, component, h from inv_rows
                    where split = 'train'))
            where rn - 1 < ? * n
            """,
            (fraction,),
        )

    def inventory(self, ctx):
        manifests = self.manifests()
        gates = self.verify()
        self.scan_inventory()
        full = self.price(self.workload())
        holdout = self.price(self.workload(train="none"))
        abi.require(holdout["total_usd"] <= self.envelope, "hold-out alone exceeds envelope")
        fraction = 1.0
        plan = full
        if full["total_usd"] > self.envelope:
            lo, hi = 0.0, 1.0
            for _ in range(24):
                mid = (lo + hi) / 2
                self.select(mid)
                if self.price(self.workload(train="selected"))["total_usd"] <= self.envelope:
                    lo = mid
                else:
                    hi = mid
            fraction = lo
            abi.require(fraction > 0, "train subsample empty")
            self.select(fraction)
            plan = self.price(self.workload(train="selected"))
            abi.require(plan["total_usd"] <= self.envelope, "envelope")
        counts = {
            f"{d}/{s}": n
            for d, s, n in self.ckpt.db.execute(
                "select dataset, split, count(*) from inv_rows group by dataset, split"
            )
        }
        for dataset, manifest in manifests.items():
            for shard in manifest["shards"]:
                if shard["split"] not in ACCESS["inventory"]:
                    key = f"{dataset}/{shard['split']}"
                    counts[key] = counts.get(key, 0) + shard["example_count"]
        kept = dict(
            self.ckpt.db.execute(
                "select r.dataset, count(*) from inv_rows r join selected s "
                "using(dataset, component) where r.split = 'train' group by r.dataset"
            )
        )
        return dict(
            manifests={k: m["manifest_sha256"] for k, m in manifests.items()},
            gates=gates,
            counts=counts,
            work=self.workload(train="selected" if fraction < 1 else "all"),
            plan=plan,
            full_plan=full,
            subsample=dict(
                fraction=fraction, split="train", kept_rows=kept if fraction < 1 else {}
            ),
            envelope_usd=self.envelope,
            cap_usd=self.cap,
        )

    # ---- stage 1 ----------------------------------------------------------------

    def text_key(self, key):
        e = self.encoder
        prefix = f"{e['checkpoint']}@{e['revision']}:{e['width']}:"
        if e.get("full_max"):
            prefix += f"full{e['full_max']}:"
        return hashlib.sha256(prefix.encode() + key.encode()).hexdigest()

    def pending_texts(self, splits):
        db = self.ckpt.db
        marks = ",".join("?" * len(splits))
        keep = (
            "1"
            if not self.subsampled()
            else "r.component in (select component from selected s where s.dataset = r.dataset)"
        )
        return db.execute(
            f"select distinct t.key, t.bytes, t.blob, t.start, t.end from inv_texts t "
            f"join inv_links l on l.key = t.key join inv_rows r using(dataset, id) "
            f"where r.split in ({marks}) and (r.split != 'train' or {keep}) order by t.key",
            splits,
        ).fetchall()

    def cache_bytes(self):
        (n,) = self.ckpt.db.execute("select count(*) from windows").fetchone()
        return n * VECTOR_BYTES

    def held_out_texts(self, ctx, splits):
        """(key, bytes, blob, start, end) of held-out splits, read inside their stage."""
        out = {}
        store = rust_bridge.BlobStore(self.root)
        try:
            for dataset in ("dup_v2", "perf_v2"):
                for split in splits:
                    for rows in ctx.rows(dataset, split):
                        for row in rows:
                            for key, blob, s, e in rust_bridge.embed_keys(store, dataset, row):
                                out[key] = (key, e - s, blob, s, e)
        finally:
            store.close()
        return [out[k] for k in sorted(out)]

    def digests(self):
        """Encoder / tokenizer SHA-256 reported by every encoder slice (one pair)."""
        found = {
            (s["encoder_sha256"], s["tokenizer_sha256"])
            for s in self.embed_stats
            if s.get("encoder_sha256")
        }
        done = self.results.get("embed") or self.ckpt.stage("embed") or {}
        if done.get("encoder_sha256"):
            found.add((done["encoder_sha256"], done["tokenizer_sha256"]))
        abi.require(len(found) <= 1, "encoder digests differ between slices")
        if not found:
            return {}
        ((enc, tok),) = found
        abi.sha(enc)
        abi.sha(tok)
        return dict(encoder_sha256=enc, tokenizer_sha256=tok)

    def embed_splits(self, ctx, splits):
        done = {k for (k,) in self.ckpt.db.execute("select distinct text from text_windows")}
        if all(s in ACCESS["inventory"] for s in splits):
            candidates = self.pending_texts(splits)
        else:
            candidates = self.held_out_texts(ctx, splits)
        texts = [t for t in candidates if self.text_key(t[0]) not in done]
        slow = EMBED_SLOWDOWN if self.encoder.get("full_max") else 1
        per_slice = (SLICE_MAX_S - SLICE_FIXED_S) / 1.25 / slow * P10["tokens"]
        windows_cap = EMBED_RETURN_BYTES // VECTOR_BYTES
        encoded = skipped = 0
        store = rust_bridge.BlobStore(self.root)
        try:
            start = 0
            while start < len(texts):
                batch, tokens = [], 0
                while start < len(texts):
                    size = texts[start][1] * WINDOW_TOKENS_PER_BYTE
                    if batch and (tokens + size > per_slice or (tokens + size) / 96 > windows_cap):
                        break
                    batch.append(texts[start])
                    tokens += size
                    start += 1
                if self.cache_bytes() + tokens / 96 * VECTOR_BYTES > EMBED_CACHE_BYTES:
                    skipped += len(texts) - start + len(batch)
                    break
                payload = dict(self.encoder, texts=[])
                for k, _, blob, s, e in batch:
                    try:
                        payload["texts"].append((self.text_key(k), store.get(blob)[s:e].decode()))
                    except UnicodeDecodeError:
                        skipped += 1
                if not payload["texts"]:
                    continue
                timeout = min(SLICE_MAX_S, math.ceil(1.25 * slow * tokens / P10["tokens"]) + 240)
                result = ctx.gpu(f"embed-{start}", timeout, embed_worker, payload)
                if "cosine_min" in result:
                    self.embed_stats.append(
                        {k: v for k, v in result.items() if k not in ("windows", "boundaries")}
                    )
                self.digests()  # every slice must name the same pinned encoder
                self.store_windows(result["windows"])
                encoded += len(batch)
        finally:
            store.close()
        return encoded, skipped

    def store_windows(self, windows):
        self.cache_dir.mkdir(exist_ok=True)
        db = self.ckpt.db
        db.execute("begin")
        try:
            path = self.cache_dir / f"vectors-{int(time.time() * 1e6)}.f16"
            with path.open("ab") as fh:
                for text, idx, key, mass, vector in windows:
                    abi.require(abi.number(mass) and mass > 0, "mass")
                    known = db.execute("select 1 from windows where digest=?", (key,)).fetchone()
                    if not known:
                        abi.require(vector is not None and len(vector) == VECTOR_BYTES, "vector")
                        db.execute(
                            "insert into windows values (?, ?, ?)", (key, path.name, fh.tell())
                        )
                        fh.write(vector)
                    db.execute(
                        "insert or replace into text_windows values (?, ?, ?, ?)",
                        (text, idx, key, mass),
                    )
                fh.flush()
                os.fsync(fh.fileno())
            abi.require(self.cache_bytes() <= EMBED_CACHE_BYTES, "embedding cache > 2 GiB")
            db.execute("commit")
        except BaseException:
            db.execute("rollback")
            raise

    def embedding(self, key):
        """FP16 window vectors and masses of one (blob, start, end) text, or None."""
        rows = self.ckpt.db.execute(
            "select w.file, w.offset, t.mass from text_windows t join windows w "
            "on w.digest = t.window where t.text = ? order by t.idx",
            (self.text_key(key),),
        ).fetchall()
        out = []
        for file, offset, mass in rows:
            with (self.cache_dir / file).open("rb") as fh:
                fh.seek(offset)
                out.append((fh.read(VECTOR_BYTES), mass))
        return out or None

    def embed(self, ctx):
        encoded, skipped = self.embed_splits(ctx, ACCESS["embed"])
        total = encoded + skipped
        return dict(
            encoder=self.encoder,
            **self.digests(),
            encoded_texts=encoded,
            slices=self.embed_stats,
            structural_texts=skipped,
            encoded_fraction=encoded / total if total else 1.0,
            cache_bytes=self.cache_bytes(),
            ledger=self.registry.summary().to_dict(),
        )

    # ---- stages 2 and 3 ---------------------------------------------------------

    def fit_predict(self, ctx, task, family, seeds):
        out = {}
        for seed in seeds:
            fit = ctx.unit(
                f"{family}/{seed}/fit", lambda s=seed: self.adapters.fit(task, family, s, ctx)
            )
            rows = ctx.unit(
                f"{family}/{seed}/tune",
                lambda s=seed, f=fit: self.adapters.predict(task, family, s, f, ctx, "tune"),
            )
            abi.require(rows and all("id" in r and "component" in r for r in rows), "tune rows")
            out[seed] = dict(fit=fit, rows=rows)
        return out

    def trial(self, family, baseline, candidate, *, margin=0.0):
        keys = abl.STUDENT[family] if family in abl.STUDENT else abl.PRIMARY.get(family, {})
        groups = pair_rows(
            {s: v["rows"] for s, v in baseline.items()},
            {s: v["rows"] for s, v in candidate.items()},
        )
        stats = {}
        for key in keys:
            if key not in METRICS:
                continue
            try:
                stats[key] = paired_bootstrap(groups, key, margin=margin, seed=self.seed)
            except ValueError:
                continue  # missing support blocks this endpoint
        per_seed = [METRICS[k](v["rows"]) for k in stats for v in candidate.values()]
        fits = [v["fit"] for v in candidate.values()]
        trial = dict(
            family=family,
            stats=stats,
            safe=all(f.get("safe") is True for f in fits),
            budget_ok=self.registry.summary().committed_usd <= self.envelope,
            pre_selection=all(f.get("pre_selection", True) is True for f in fits)
            and all(x is not None for x in per_seed),
            seeds=sorted(candidate),
        )
        # Constraints hold on every seed: worst case across seeds.
        for k, worst in [
            ("recall_delta", min),
            ("f1_delta", min),
            ("precision", min),
            ("fixed_precision", min),
            ("optimal_fpr", max),
            ("heads_p95_ms", max),
        ]:
            values = [f[k] for f in fits if k in f]
            if values:
                trial[k] = worst(values)
        return trial

    def train(self, ctx, task):
        base = self.fit_predict(ctx, task, BASELINE[task], (SEEDS[0],))
        base = {s: v for s in SEEDS for v in base.values()}
        chain = [(BASELINE[task], base)]
        trials = {}
        if task == "perf":
            trials["P0"] = dict(
                family="P0",
                stats={},
                safe=True,
                budget_ok=True,
                pre_selection=True,
                seeds=list(SEEDS),
            )
        for family in FAMILIES[task]:
            runs = self.fit_predict(ctx, task, family, SEEDS)
            trials[family] = self.trial(family, chain[-1][1], runs)
            chain.append((family, runs))
        teachers = abl.keep_drop(trials)
        kept = [(f, r) for f, r in chain if teachers.get(f, "Keep") == "Keep"]
        teacher, teacher_runs = kept[-1]
        ctx.teacher = teacher  # adapters distil the student from the last kept family
        student = STUDENT[task]
        runs = self.fit_predict(ctx, task, student, SEEDS)
        # The student is kept when the hybrid beats the deterministic baseline. Its
        # non-inferiority to the teacher (margin 0.01) is reported only.
        student_trial = self.trial(student, base, runs)
        decision = abl.keep_drop({student: student_trial})
        return dict(
            trials=trials | {student: student_trial},
            decisions=teachers | decision,
            versus_teacher=self.trial(student, teacher_runs, runs, margin=0.01),
            teacher=teacher,
            student=dict(name=student, fits={str(s): v["fit"] for s, v in runs.items()}),
            ledger=self.registry.summary().to_dict(),
        )

    def student_versus_baseline(self, task):
        """Student decision recomputed from the checkpointed tune rows of a finished
        train stage (no model call): Keep when it beats the deterministic baseline."""
        stage, student = "train_" + task, STUDENT[task]

        def runs(family, seeds):
            out = {}
            for seed in seeds:
                fit = self.ckpt.unit(stage, f"{family}/{seed}/fit")
                rows = self.ckpt.unit(stage, f"{family}/{seed}/tune")
                abi.require(fit is not None and rows, f"{family}/{seed} checkpoint")
                out[seed] = dict(fit=fit, rows=rows)
            return out

        base = runs(BASELINE[task], (SEEDS[0],))
        base = {s: v for s in SEEDS for v in base.values()}
        trial = self.trial(student, base, runs(student, SEEDS))
        return trial, abl.keep_drop({student: trial})[student]

    def train_dup(self, ctx):
        return self.train(ctx, "dup")

    def train_perf(self, ctx):
        return self.train(ctx, "perf")

    # ---- stage 4 ----------------------------------------------------------------

    def calibration_template(self, candidate, temps, conformal):
        th = candidate["thresholds"]
        pair_q = cal.conformal_pair(conformal["pair"])
        span_q = cal.conformal_pair(conformal["span"])
        q_cost, n_cost, n_components = cal.conformal_cost(conformal["cost"])
        route = dict(
            pair=dict(temps["pair"], tau=th["pair_tau"], max_f=th["pair_max_f"], **pair_q),
            span=dict(temps["span"], tau=th["span_tau"], max_f=th["span_max_f"], **span_q),
            factor_temperature=temps["factor_temperature"],
            factor_tau=th["factor_tau"],
            class_temperature=temps["class_temperature"],
            flag_temperature=temps["flag_temperature"],
            action_temperature=temps["action_temperature"],
            action_tau=th["action_tau"],
            max_optimal=th["max_optimal"],
            max_uncertain=th["max_uncertain"],
            q_cost=q_cost,
            n_cost=n_cost,
        )
        inv = self.results["inventory"]
        full = candidate.get("encoder_sha256") is not None
        return dict(
            abi=2,
            opset=17,
            blast_version=2,
            alpha_pair=0.05,
            alpha_cost=0.1,
            normalizer_version=candidate.get("normalizer_version", "2"),
            cost_catalog=candidate.get("cost_catalog", "v2"),
            encoder_sha256=candidate.get("encoder_sha256"),
            tokenizer_sha256=candidate.get("tokenizer_sha256"),
            features_sha256=hashlib.sha256(abi.dumps(candidate["features"])).hexdigest(),
            split_sha256=digest(dict(manifests=inv["manifests"], subsample=inv["subsample"])),
            routes={"full-fp32" if full else "structural-fp32": route},
        ), n_components

    def calibrate_and_audit(self, ctx):
        decisions = {
            **self.results["train_dup"]["decisions"],
            **self.results["train_perf"]["decisions"],
        }
        # Train stages finished under the former rule (student within 0.01 of its teacher)
        # are re-decided from their checkpointed tune rows: hybrid versus deterministic.
        versus = {}
        for task, student in STUDENT.items():
            versus[student], decisions[student] = self.student_versus_baseline(task)
        if any(decisions.get(s) != "Keep" for s in STUDENT.values()):
            return dict(
                audit_passed=False,
                reason="student dropped",
                bundle=None,
                student_versus_baseline=versus,
            )
        a = self.adapters
        candidate = ctx.unit("candidate", lambda: a.candidate(ctx, decisions))
        temps = cal.fit_temperatures(
            a.calibration_samples(ctx, candidate, "calib_temp"), split="calib_temp"
        )
        conformal = a.calibration_samples(
            ctx, dict(candidate, temperatures=temps), "calib_conformal"
        )
        template, n_components = self.calibration_template(candidate, temps, conformal)
        sensitivity = flags_sensitivity(candidate["weights"])
        # Checks that could fail at export run before audit is opened, never after.
        examples = {
            name: [{k: x[k] for k in ex.INPUTS[name]} for x in rows]
            for name, rows in candidate["examples"].items()
        }
        abi.require(all(examples.get(name) for name in ex.INPUTS), "real examples")
        ex.build_graphs(candidate["weights"], examples, n=1)
        abi.require(
            self.output_model_dir is not None and not self.output_model_dir.exists(),
            "output model dir must not exist",
        )
        frozen = digest(
            dict(
                template=template,
                weights=candidate["weights"],
                features=candidate["features"],
                name=candidate["model_name"],
                commit=candidate["git_commit"],
            )
        )
        # The audit is measured once. An interrupted stage (lost GPU slice) may resume
        # for the very same frozen candidate, and then reuses the stored metrics.
        sealed = self.ckpt.sealed("audit")
        if sealed:
            abi.require(sealed == frozen, "audit already opened")
        else:
            self.ckpt.seal("audit", frozen)
        metrics = ctx.unit(
            "audit_metrics",
            lambda: a.evaluate(ctx, dict(candidate, calibration=template), "audit"),
        )
        metrics = dict(metrics, n_calib_cost_components=n_components)
        calibration = cal.evaluate_audit_and_build_calibration(template, metrics)
        (route,) = calibration["routes"].values()
        result = dict(
            audit_passed=route["audit_passed"],
            audit=route["audit"],
            candidate_sha256=frozen,
            flags_sensitivity_peak=sensitivity,
            temperatures=temps,
            student_versus_baseline=versus,
            bundle=None,
        )
        if not route["audit_passed"]:
            return result | dict(reason="audit failed, deterministic paths only")
        cal.validate_calibration(calibration)
        manifest = ex.export_bundle(
            destination=self.output_model_dir,
            weights=candidate["weights"],
            features=candidate["features"],
            calibration=calibration,
            model_name=candidate["model_name"],
            git_commit=candidate["git_commit"],
            examples=examples,  # ABI input order restored after the canonical checkpoint
        )
        m = abi.verify_bundle(self.output_model_dir, manifest)
        return result | dict(
            bundle=dict(path=str(self.output_model_dir), manifest_sha256=manifest, files=m["files"])
        )

    # ---- stage 5 ----------------------------------------------------------------

    def checker(self):
        default = rust_bridge.ROOT / "target/release/examples/parity_check_v2"
        checker = self.parity_checker or os.environ.get("SCI_PARITY_CHECKER") or default
        abi.require(Path(checker).is_file() and os.access(checker, os.X_OK), "tract parity checker")
        return checker

    def parity(self, bundle):
        """NumPy/scalar reference then tract-onnx through ``parity_check_v2``."""
        checker = self.checker()
        weights = {}
        for name in ex.INPUTS:
            graph = ex.validate_graph(name, (bundle / f"{name}.onnx").read_bytes())
            weights.update(
                {k: v["values"] for k, v in graph["initializers"].items() if v["data_type"] == 1}
            )
            ex.parity(name, graph, weights, ex.vectors(name, PARITY_ROWS))
        refs = Path(str(self.ckpt.path) + ".reference_vectors.json")
        refs.write_bytes(abi.dumps(reference_vectors(weights, PARITY_ROWS)))
        try:
            out = subprocess.run(
                [checker, bundle, refs], text=True, capture_output=True, timeout=1800
            )
        finally:
            refs.unlink(missing_ok=True)
        report = json.loads(out.stdout or "{}")
        abi.require(out.returncode == 0 and report.get("ok") is True, "tract parity")
        abi.require(set(report["graphs"]) == set(ex.INPUTS), "tract parity output")
        return report

    def evaluate_test(self, ctx):
        audit = self.results["calibrate_and_audit"]
        abi.require(audit["audit_passed"] is True and audit["bundle"], "audit failed, test sealed")
        bundle = Path(audit["bundle"]["path"])
        digest_ = audit["bundle"]["manifest_sha256"]
        abi.verify_bundle(bundle, digest_)
        self.checker()  # before the seal: never spend the test split without parity
        self.ckpt.seal("test", digest_)
        candidate = self.ckpt.unit("calibrate_and_audit", "candidate")
        calibration = abi.loads((bundle / "calibration.json").read_bytes())
        metrics = self.adapters.evaluate(ctx, dict(candidate, calibration=calibration), "test")
        (route,) = calibration["routes"].values()
        # Calibration support is frozen with the bundle, never re-measured on test.
        metrics = dict(metrics, n_calib_cost_components=route["audit"]["n_calib_cost_components"])
        abi.verify_bundle(bundle, digest_)
        passed = cal.evaluate_frozen_test(calibration, metrics)
        peaks = self.parity(bundle)
        result = dict(
            metrics=metrics,
            passed=passed,
            manifest_sha256=digest_,
            parity=peaks,
            ledger=self.registry.summary().to_dict(),
        )
        if self.report:
            write_report(self.report, self.results | dict(evaluate_test=result))
        return result


def write_report(path, results):
    """Ablation results, Markdown and JSON, written atomically."""
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    inv = results["inventory"]
    lines = [
        "# Phase 4 v2 — résultats d'ablation Wave 4B",
        "",
        f"Plafond {inv.get('cap_usd', CAP_USD):.2f} USD, enveloppe {inv['envelope_usd']:.2f} USD, "
        f"t_prévu {inv['plan']['t_prevu']:.2f} s, budget prévu {inv['plan']['total_usd']:.5f} USD, "
        f"fraction train {inv['subsample']['fraction']:.6f}.",
        "",
        "| Tâche | Essai | Décision | Métrique | Gain | IC 95 % | p |",
        "|---|---|---|---|---:|---|---:|",
    ]
    for task in ("train_dup", "train_perf"):
        stage = results.get(task) or {}
        for name, trial in stage.get("trials", {}).items():
            decision = stage["decisions"].get(name, "?")
            for key, s in trial["stats"].items() or {"—": None}.items():
                if s is None:
                    lines.append(f"| {task} | {name} | {decision} | — | — | — | — |")
                    continue
                lines.append(
                    f"| {task} | {name} | {decision} | {key} | {s['gain']:.4f} | "
                    f"[{s['lower']:.4f}, {s['upper']:.4f}] | {s['p']:.4f} |"
                )
    audit = results.get("calibrate_and_audit", {})
    test = results.get("evaluate_test", {})
    lines += [
        "",
        f"Audit : `audit_passed = {str(audit.get('audit_passed')).lower()}`. "
        f"Test gelé : `passed = {str(test.get('passed')).lower()}`, "
        f"manifeste `{test.get('manifest_sha256')}`.",
        "",
        "## Données complètes",
        "",
        "~~~json",
        json.dumps(results, indent=2, sort_keys=True, allow_nan=False),
        "~~~",
        "",
    ]
    for target, text in [
        (path, "\n".join(lines)),
        (
            path.with_suffix(".json"),
            json.dumps(results, indent=2, sort_keys=True, allow_nan=False) + "\n",
        ),
    ]:
        tmp = target.with_name(target.name + ".tmp")
        tmp.write_text(text)
        os.replace(tmp, target)


def load_adapters(spec):
    module, _, attr = spec.partition(":")
    obj = import_module(module)
    obj = getattr(obj, attr or "ADAPTERS")
    # A class or a factory (``build_prod_adapters``) is called, an instance is used as is.
    return obj() if isinstance(obj, type) or not hasattr(obj, "fit") else obj


def main(argv=None):
    p = argparse.ArgumentParser(prog="sci_ml_jobs_v2.cli campaign")
    p.add_argument("stage", choices=(*STAGES, "all"))
    p.add_argument("--data", default="../data")
    p.add_argument("--checkpoint", required=True)
    p.add_argument("--budget-db")
    p.add_argument("--adapters", help="module:attr with the pinned model and data adapters")
    p.add_argument(
        "--verify-report",
        help="sci_data_v2 verify JSON, required to avoid reopening held-out shards",
    )
    p.add_argument("--output-model-dir", default="../models/v2_certified")
    p.add_argument("--report", default="../docs/research/phase4-v2-ablation-results.md")
    p.add_argument("--extractor")
    p.add_argument("--parity-checker")
    p.add_argument("--seed", type=int, default=42)
    p.add_argument("--cap-usd", type=float, default=CAP_USD, help="ledger cap of this campaign")
    p.add_argument("--envelope-usd", type=float, help="planning envelope, default cap - 1")
    args = p.parse_args(argv)
    until = STAGES[-1] if args.stage == "all" else args.stage
    if until != "inventory" and not args.adapters:
        p.error("stages after inventory require --adapters")
    campaign = Campaign(
        args.data,
        args.checkpoint,
        budget_db=args.budget_db,
        adapters=load_adapters(args.adapters) if args.adapters else None,
        verify_report=args.verify_report,
        output_model_dir=args.output_model_dir,
        report=args.report,
        extractor=args.extractor,
        parity_checker=args.parity_checker,
        seed=args.seed,
        cap_usd=args.cap_usd,
        envelope_usd=args.envelope_usd if args.envelope_usd is not None else args.cap_usd - 1,
    )
    result = campaign.run(until)
    print(
        json.dumps(
            dict(
                completed=result["completed"],
                ledger=result["ledger"],
                plan=result["results"].get("inventory", {}).get("plan"),
            ),
            allow_nan=False,
        )
    )
    return 0
