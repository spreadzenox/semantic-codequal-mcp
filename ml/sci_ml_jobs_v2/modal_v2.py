"""One L4 at a time. No Modal imports on planning or local evaluation paths."""

import fcntl
import hashlib
import math
import time
from collections import defaultdict
from pathlib import Path

from sci_ml_jobs.budget import GPU_HOURLY_RATES_USD, BudgetRegistry
from sci_ml_jobs.modal_app import cleanup_temporary_volume, volume_name_for_job

from .abi_v2 import dumps, number, require, verify_bundle
from .calibration_v2 import (
    evaluate_audit_and_build_calibration,
    evaluate_frozen_test,
    validate_calibration,
)
from .export_onnx_v2 import build_graphs, export_bundle
from .pilot import image as remote_image

STAGES = ("pilot", "embed", "dup", "perf", "distill", "export", "audit", "evaluate-test")
SECONDS = dict(pilot=2400, embed=28800, dup=18000, perf=7200, distill=21600)
RATE = GPU_HOURLY_RATES_USD["L4"] / 3600
CAP = 24.0
SPLITS = {
    "pilot": ("train",),
    "embed": ("train", "tune"),
    "dup": ("train", "tune"),
    "perf": ("train", "tune"),
    "distill": ("train", "tune"),
    "export": ("calib_temp", "calib_conformal"),
    "audit": ("audit",),
    "evaluate-test": ("test",),
}


def slices(stage):
    secs = SECONDS.get(stage, 0)
    return [min(1200, secs - t) for t in range(0, secs, 1200)]


def plan(stage="train-all"):
    stages = STAGES if stage == "train-all" else STAGES[: STAGES.index(stage) + 1]
    compute = sum(SECONDS.values()) * RATE
    require(compute + 1 + 2 + 1.42 <= CAP and SECONDS["pilot"] * RATE + 0.20 < 1, "budget")
    return dict(
        stages=[dict(stage=s, splits=SPLITS[s], timeouts=slices(s)) for s in stages],
        gpu="L4",
        max_concurrent=1,
        cap_usd=CAP,
        compute_ceiling_usd=math.ceil(compute * 100) / 100,
        pilot_ceiling_usd=math.ceil((SECONDS["pilot"] * RATE + 0.2) * 100) / 100,
        spent_usd=0.0,
        modal_calls=0,
    )


def stream(root, dataset, stage, split, columns=("id", "component", "payload"), *, frozen=None):
    require(dataset in ("dup_v2", "perf_v2") and split in SPLITS[stage], "split")
    if split == "test":
        require(frozen is not None, "frozen bundle")
        verify_bundle(*frozen)
    import pyarrow.parquet as pq

    path = Path(root) / dataset / split
    require(not path.is_symlink() and not path.parent.is_symlink(), "split path")
    shards = sorted(
        f for f in path.glob("shard-*") if f.name.endswith((".parquet", ".jsonl", ".jsonl.zst"))
    )
    require(shards, "shards")
    cols = list(dict.fromkeys([*columns, "split"]))
    for shard in shards:
        require(not shard.is_symlink(), "shard")
        if shard.suffix != ".parquet":
            yield from json_batches(shard, columns, split)
            continue
        with pq.ParquetFile(shard) as file:
            require(set(cols) <= set(file.schema_arrow.names), "columns")
            for batch in file.iter_batches(batch_size=128, columns=cols, use_threads=False):
                require(all(x == split for x in batch.column("split").to_pylist()), "mixed splits")
                yield batch.select(columns)


def pilot_summary(samples, fp32, fp16, peak_bytes, work, fixed):
    """Samples contain (unit, length bucket, count, elapsed seconds)."""
    rates = defaultdict(list)
    for unit, bucket, count, elapsed in samples:
        require(number(count) and count > 0 and number(elapsed) and elapsed > 0, "throughput")
        rates[unit, bucket].append(count / elapsed)
    require({k[0] for k in rates} == {"tokens", "nodes", "pairs"}, "pilot units")
    p10 = {k: sorted(v)[math.ceil(0.1 * len(v)) - 1] for k, v in rates.items()}
    require(len(fp32) == len(fp16) >= 128 and 0 < peak_bytes <= 20 * 2**30, "pilot")
    cosine = []
    for a, b in zip(fp32, fp16, strict=True):
        norm = math.hypot(*a) * math.hypot(*b)
        require(norm > 0 and math.isfinite(norm), "norm")
        score = math.sumprod(a, b) / norm
        require(score >= 0.999, "fp16 parity")
        cosine.append(score)
    projected = {}
    for stage in SECONDS.keys() - {"pilot"}:
        require(work[stage] and number(fixed[stage]) and fixed[stage] >= 0, "work")
        seconds = 0
        for unit, bucket, count, epochs in work[stage]:
            require(number(count) and number(epochs) and count > 0 and epochs > 0, "work units")
            seconds += count * epochs / p10[unit, bucket]
        projected[stage] = 1.25 * seconds + fixed[stage]
        require(projected[stage] <= SECONDS[stage], stage)
    return dict(
        p10={f"{unit}/{bucket}": v for (unit, bucket), v in p10.items()},
        peak_bytes=peak_bytes,
        min_cosine=min(cosine),
        t_prevu=projected,
    )


def measure_pilot(benchmarks, work, fixed):
    """Each benchmark callable returns its useful count and optionally paired encoder outputs."""
    import torch

    torch.cuda.reset_peak_memory_stats()
    samples = []
    fp32, fp16 = [], []
    for unit, bucket, run in benchmarks:
        torch.cuda.synchronize()
        start = time.monotonic()
        count, a, b = run()
        torch.cuda.synchronize()
        samples.append((unit, bucket, count, time.monotonic() - start))
        if a is not None:
            fp32.extend(a.float().cpu().tolist())
            fp16.extend(b.float().cpu().tolist())
    return dict(
        samples=samples,
        fp32=fp32,
        fp16=fp16,
        peak_bytes=torch.cuda.max_memory_reserved(),
        work=work,
        fixed=fixed,
    )


def invoke_modal(job_id, seconds, worker, payload):
    import modal

    name = volume_name_for_job(job_id)
    app = modal.App("sci-ml-v2")
    require(0 < seconds <= 1200, "timeout")
    image = remote_image().add_local_python_source("sci_ml_jobs", "sci_ml_jobs_v2", "sci_bench")
    try:
        volume = modal.Volume.from_name(name, create_if_missing=True)
        remote = app.function(
            image=image,
            gpu="L4",
            cpu=2.0,
            memory=8192,
            retries=0,
            max_containers=1,
            timeout=seconds,
            volumes={"/artifacts": volume},
            serialized=True,
        )(worker)
        with app.run():
            return remote.remote(payload)
    finally:
        cleanup_temporary_volume(name)


def candidate_digest(candidate):
    """Freeze model, transforms, split identifiers and thresholds before opening audit."""
    digest = hashlib.sha256()
    for key in ("calibration", "features", "weights", "model_name", "git_commit"):
        digest.update(dumps(candidate[key]))
    return digest.digest()


def campaign(root, db, recipe, *, invoke=invoke_modal, until="evaluate-test"):
    """Recipe supplies pinned data adapters and fresh billing checks for each bounded call.

    prepare(stage,index,scan,state) packages a bounded shard slice and checkpoint.
    Optional worker(payload) overrides run_slice and returns checkpoints or pilot measurements.
    local("export",scan,state) returns export_bundle kwargs with an unaudited calibration.
    local("audit" | "evaluate-test",scan,state) returns all supported metrics.
    preflight() returns available credits, total rate/s, concurrency, slice overhead ceiling.
    """
    registry = BudgetRegistry(db, budget_cap_usd=CAP, margin_ratio=0, max_timeout_s=1200)
    require(until in STAGES, "stage")
    state = {}
    pinned = None
    overhead = 0.0
    stages = STAGES[: STAGES.index(until) + 1]

    def make_scan(current):
        def read(dataset, split, columns=("id", "component", "payload")):
            return stream(root, dataset, current, split, columns, frozen=state.get("audit"))

        return read

    with Path(str(db) + ".lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        require(not registry.summary().active_count, "concurrent GPU")
        for name in ("audit", "evaluate-test"):
            require(not Path(str(db) + "." + name).exists(), "ledger already evaluated")
        for stage in stages:
            scan = make_scan(stage)
            if stage == "export":
                candidate = recipe.local(stage, scan, state)
                state[stage] = candidate
                frozen = candidate_digest(candidate)
                build_graphs(candidate["weights"], candidate["examples"])
                continue
            if stage in ("audit", "evaluate-test"):
                candidate = state["export"]
                if stage == "evaluate-test":
                    require(state["audit"] == pinned, "bundle modified")
                    verify_bundle(*pinned)
                # One attempt per ledger and split. Failed evaluations need an independent lot.
                with Path(str(db) + "." + stage).open("x") as marker:
                    marker.write(candidate["calibration"]["split_sha256"])
                require(candidate_digest(candidate) == frozen, "candidate modified")
                metrics = recipe.local(stage, scan, state)
                require(candidate_digest(candidate) == frozen, "candidate modified")
                if stage == "audit":
                    calibration = evaluate_audit_and_build_calibration(
                        candidate["calibration"], metrics
                    )
                    validate_calibration(calibration)
                    digest = export_bundle(**(candidate | dict(calibration=calibration)))
                    state[stage] = (candidate["destination"], digest)
                    pinned = state[stage]
                else:
                    require(state["audit"] == pinned, "bundle modified")
                    verify_bundle(*pinned)
                    state[stage] = dict(
                        metrics=metrics,
                        manifest_sha256=state["audit"][1],
                        passed=evaluate_frozen_test(candidate["calibration"], metrics),
                    )
                continue
            for index, timeout in enumerate(slices(stage)):
                payload = recipe.prepare(stage, index, scan, state)
                credits, rate, concurrent, extras = recipe.preflight()
                remaining = registry.summary().remaining_usd
                require(
                    number(credits)
                    and credits >= remaining
                    and 0 < rate <= RATE
                    and concurrent == 0
                    and number(extras)
                    and 0 <= extras <= 1 - overhead
                    and (stage != "pilot" or overhead + extras <= 0.20),
                    "billing",
                )
                require(remaining >= RATE * timeout + 1 + 1.42, "reserve")
                overhead += extras
                job_id = registry.reserve("L4", timeout)
                registry.mark_running(job_id)
                status = "failed"
                try:
                    worker = getattr(recipe, "worker", run_slice)
                    if worker is run_slice:
                        payload = dict(payload, stage=stage)
                    state[stage] = invoke(job_id, timeout, worker, payload)
                    status = "succeeded"
                finally:
                    # Never refund unused time on unverified remote billing.
                    registry.settle(
                        job_id, registry.get_reservation(job_id).reserved_cost_usd, status
                    )
                if state[stage].get("finished") is True:
                    break
            require(state[stage].get("finished") is True, "incomplete stage")
            if stage == "pilot":
                state[stage] = pilot_summary(**state[stage]["measurements"])
    return dict(
        stage=until,
        completed=stages,
        ledger=registry.summary().to_dict(),
        overhead_ceiling=overhead,
        pilot=state["pilot"],
        test=state.get("evaluate-test"),
    )


def run_slice(payload):
    """Built-in worker for a prepared, bounded slice. Adapters only supply data and objectives."""
    import torch

    from . import models_v2 as models

    stage = payload["stage"]
    args = payload["args"]
    torch.manual_seed(payload.get("seed", 42))
    result = dict(finished=payload["finished"])
    if stage == "pilot":
        result["measurements"] = measure_pilot(**args)
    elif stage == "embed":
        result["windows"] = list(models.embed_windows(**args))
    else:
        family = payload["family"]
        if stage == "distill":
            model = models.student(**args)
            objective = models.distill_batch
        else:
            require(stage in ("dup", "perf"), "training stage")
            if family == "fusion":
                model = models.fusion(**args)
            elif family == "biencoder":
                require(stage == "dup", "bi-encoder")
                model = torch.nn.Linear(768, 128)
            else:
                require(family in ("gnn", "graphormer"), "family")
                model = models.graph_encoder(
                    **args, perf=stage == "perf", graphormer=family == "graphormer"
                )
            objective = payload["objective"]
        if "state" in payload:
            model.load_state_dict(payload["state"])
        models.train(
            model.cuda(),
            payload["batches"],
            objective,
            payload["validate"],
            payload.get("epochs"),
            family="student_dup" if stage == "distill" else family,
        )
        result["state"] = model.cpu().state_dict()
        if stage == "distill":
            result["weights"] = model.export_weights()
    return result


def json_batches(path, columns, split):
    import json
    from itertools import islice

    import pyarrow as pa
    import zstandard

    opener = zstandard.open if path.suffix == ".zst" else open
    with opener(path, "rt", encoding="utf-8") as fh:
        while lines := list(islice(fh, 128)):
            rows = []
            for line in lines:
                row = json.loads(line)
                require(row.get("split") == split, "mixed splits")
                if "payload" in columns and "payload" not in row:
                    row["payload"] = line
                require(set(columns) <= row.keys(), "columns")
                rows.append({k: row[k] for k in columns})
            yield pa.RecordBatch.from_pylist(rows)


def wave4(p10, *, tokens, pairs, nodes, samples, fixed=3600):
    """One joint epoch. Caller must include all held-out rows in the counts."""
    require(all(number(x) and x > 0 for x in (tokens, pairs, nodes, samples, fixed)), "work")
    require(
        all(number(p10[k]) and p10[k] > 0 for k in ("pairs", "nodes", "tokens", "samples")), "p10"
    )
    stages = dict(
        embed=1.25 * tokens / p10["tokens"],
        dup=1.25 * max(pairs / p10["pairs"], nodes / p10["nodes"]),
        perf=1.25 * samples / p10["samples"],
        fixed=fixed,
    )
    total = sum(stages.values())
    cost = total * RATE
    return dict(stages=stages, t_prevu=total, compute_usd=cost, within_cap=cost + 4 <= 24)
