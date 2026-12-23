"""W7: the structural route and the graph hotspot head, on top of the W6C checkpoint.

W6C audited one bundle, ``full-fp32``: its duplicate student reads CodeRankEmbed vectors
and its cost student ranks hotspot sites one by one. W7 adds what the engine can serve
without any embedding (``depth`` 1):

* ``student_dup`` and ``student_perf`` retrained with the embedding blocks absent
  (``structural-fp32``);
* P2, the graph network over the instructions of a function, retrained with its weights
  exported so the Rust engine scores every node of a function together.

The packs, the teachers, the frozen projection and the baselines are those of W6C. Units
are saved under ``w7/...`` keys of the same checkpoint and never replace a W6C unit.
"""

from __future__ import annotations

import argparse
import gzip
import hashlib
import json
import math
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

from . import abi_v2 as abi
from . import ablation_v2 as abl
from . import calibration_v2 as cal
from . import campaign_v2 as cv
from . import export_onnx_v2 as ex
from . import hotspot_v2 as hs
from . import prod_adapters as pa

REPO = Path(__file__).resolve().parents[2]
OUT = REPO / "models" / "w6c_experimental"
# (task, family, unit name, payload extras)
JOBS = (
    ("dup", "student_dup", "student_dup_structural", dict(structural=True)),
    ("perf", "P2", "P2", {}),
    ("perf", "student_perf", "student_perf_structural", dict(structural=True)),
)
# Audit seal of each served candidate. ``structural`` is at its second candidate: the first
# one (seal ``audit:w7-structural``) served the W6C cost student, trained with embeddings,
# without them, and raised no action alert on the audit split (action F1 0.0 = baseline).
SEALS = dict(structural="audit:w7-structural-2", full="audit:w7-full")


def campaign(out=OUT, cap_usd=cv.CAP_USD, bundle=None):
    return cv.Campaign(
        str(REPO / "data"),
        str(out / "checkpoint.sqlite"),
        budget_db=str(out / "budget.sqlite"),
        adapters=pa.build_prod_adapters(),
        verify_report=str(REPO / "data" / "verify_production_report.json"),
        output_model_dir=str(bundle or out / "bundle_structural"),
        report=str(out / "ablation_report.md"),
        extractor=str(REPO / "target/release/examples/extract_features"),
        parity_checker=str(REPO / "target/release/examples/parity_check_v2"),
        cap_usd=cap_usd,
        envelope_usd=cap_usd - 1.0,
    )


def unit_key(name, seed):
    return f"w7/{name}/{seed}/fit"


def train(c, only=None):
    """One bounded L4 slice per (family, seed), resumable unit by unit."""
    a = c.adapters
    done = {}
    for task, family, name, extra in JOBS:
        if only and name not in only:
            continue
        stage = "train_" + task
        ctx = cv.Context(c, stage)
        ctx.teacher = c.ckpt.stage(stage)["teacher"]  # the W6C teacher: fusion / P2
        for seed in abl.SEEDS:
            key = unit_key(name, seed)
            fit = c.ckpt.unit(stage, key)
            if fit is None:
                payload = dict(a.payload(ctx, task, family, seed), **extra)
                if extra.get("structural"):
                    payload["upload"] = {
                        k: v for k, v in payload["upload"].items() if "/emb." not in k
                    }
                n_train = len(a.pack(ctx, task, "train").meta)
                n_tune = len(a.pack(ctx, task, "tune").meta)
                timeout = pa.slice_timeout(family, n_train, n_tune)
                payload["budget_s"] = max(30, timeout - pa.LAUNCH_S)
                result = ctx.gpu(f"w7-{name}-{seed}", timeout, pa.train_worker, payload)
                path = a.fit_path(ctx, task, "w7-" + name, seed)
                fit = a.summarize_remote(task, family, a.save(path, result), result)
                fit = c.ckpt.save_unit(stage, key, fit)
            done[key] = {k: fit.get(k) for k in ("epochs", "seconds", "truncated", "sha256")}
            print(key, json.dumps(done[key]), flush=True)
    print("ledger:", c.registry.summary().to_dict(), flush=True)
    return done


# ---- graph hotspot head, run by the Rust engine ------------------------------------------


def hotspot_eval():
    path = REPO / "target/release/examples/hotspot_eval"
    abi.require(path.is_file() and os.access(path, os.X_OK), "hotspot_eval is not built")
    return path


def run_hotspot(folds, graphs, temperature=1.0):
    """Rust outputs for ``graphs`` (one {nodes, edges} or None per row)."""
    with tempfile.TemporaryDirectory() as tmp:
        weights = Path(tmp) / hs.FILE
        weights.write_bytes(hs.pack(folds, temperature))
        text = "".join(json.dumps(g) + "\n" for g in graphs)
        out = subprocess.run(
            [str(hotspot_eval()), str(weights)],
            input=text,
            capture_output=True,
            text=True,
            timeout=3600,
            check=True,
        )
    rows = [json.loads(line) for line in out.stdout.splitlines()]
    abi.require(len(rows) == len(graphs), "hotspot_eval rows")
    return rows


def split_graphs(c, ctx, split):
    """(pack, graph per perf row) of one split, masked rows included."""
    a = c.adapters
    pack = a.pack(ctx, "perf", split)
    with gzip.open(a.graphs(ctx, "perf", split), "rt") as fh:
        graphs = [(json.loads(line) or [None])[0] for line in fh]
    abi.require(len(graphs) == len(pack.meta), "perf graphs")
    return pack, graphs


def hotspot_adapter(c, folds):
    """``ProdAdapters.hotspot``: absolute span ranked first per perf row of a split."""
    cache = {}

    def tops(ctx, split):
        if split not in cache:
            pack, graphs = split_graphs(c, ctx, split)
            out = run_hotspot(folds, graphs)
            cache[split] = [
                None
                if o is None or o["top"] is None
                else [m["offset"] + o["top"][0], m["offset"] + o["top"][1]]
                for m, o in zip(pack.meta, out, strict=True)
            ]
        return cache[split]

    return tops


def hotspot_temperature(c, ctx, folds):
    """Temperature of the node softmax: minimal mean -log(mass on the gold nodes) over the
    calib_temp functions with a gold hotspot. The gold nodes are those overlapping a gold
    span, as in the P2 training loss."""
    pack, graphs = split_graphs(c, ctx, "calib_temp")
    rows = []
    for m, g, o in zip(pack.meta, graphs, run_hotspot(folds, graphs), strict=True):
        if o is None or m["masked"] or any(m["opaque"]):
            continue
        spans = [(a - m["offset"], b - m["offset"]) for a, b in pa.gold_spans(m["gold_ids"])]
        gold = [any(s < b and a < e for a, b in spans) for _, s, e in g["nodes"][: hs.MAX_NODES]]
        if any(gold):
            rows.append((o["scores"], gold))
    abi.require(len(rows) >= 30, "hotspot calibration support")

    def nll(t):
        total = 0.0
        for scores, gold in rows:
            peak = max(scores)
            weights = [math.exp((v - peak) / t) for v in scores]
            mass = sum(w for w, g in zip(weights, gold, strict=True) if g) / sum(weights)
            total -= math.log(max(mass, 1e-9))
        return total / len(rows)

    grid = [round(0.05 * k, 2) for k in range(2, 201)]  # 0.10 .. 10.00
    best = min(grid, key=nll)
    return best, dict(n=len(rows), nll=nll(best), nll_at_1=nll(1.0))


# ---- seed selection on tune ---------------------------------------------------------------


def select(c):
    """Seeds of the structural dup student and of P2, chosen on tune only."""
    a = c.adapters
    out = {}
    ctx = cv.Context(c, "train_dup")
    a.structural = True
    summaries = {}
    for seed in abl.SEEDS:
        fit = c.ckpt.unit("train_dup", unit_key("student_dup_structural", seed))
        abi.require(fit is not None, "structural student fits")
        summaries[seed] = c.ckpt.unit("train_dup", f"w7/student_dup_structural/{seed}/summary") or (
            c.ckpt.save_unit(
                "train_dup",
                f"w7/student_dup_structural/{seed}/summary",
                a.student_summary(ctx, "dup", fit),
            )
        )
        print(
            "structural dup",
            seed,
            "tune strict F1",
            round(summaries[seed]["tune_score"], 4),
            flush=True,
        )
    seed = max(summaries, key=lambda k: (summaries[k]["tune_score"], -k))
    out["dup"] = dict(seed=seed, **summaries[seed])
    ctx = cv.Context(c, "train_perf")
    summaries = {}
    for seed in abl.SEEDS:
        fit = c.ckpt.unit("train_perf", unit_key("student_perf_structural", seed))
        abi.require(fit is not None, "structural cost student fits")
        key = f"w7/student_perf_structural/{seed}/summary"
        summaries[seed] = c.ckpt.unit("train_perf", key) or c.ckpt.save_unit(
            "train_perf", key, a.student_summary(ctx, "perf", fit)
        )
        print(
            "structural perf",
            seed,
            "tune macro F1",
            round(summaries[seed]["tune_score"], 4),
            flush=True,
        )
    seed = max(summaries, key=lambda k: (summaries[k]["tune_score"], -k))
    out["perf"] = dict(seed=seed, **summaries[seed])
    a.structural = False
    a._tune.clear()  # the memoized tune outputs above are structural
    tune = a.pack(ctx, "perf", "tune")
    scores = {}
    for seed in abl.SEEDS:
        fit = c.ckpt.unit("train_perf", unit_key("P2", seed))
        abi.require(fit is not None, "P2 fits")
        preds = pa.teacher_scores("perf", "P2", a.load(fit)["tune"], len(tune.meta))
        rows = pa.perf_rows(tune, preds)
        scores[seed] = {k: cv.METRICS[k](rows) for k in ("top1", "action_f1")}
        print("P2", seed, "tune", {k: round(v, 4) for k, v in scores[seed].items()}, flush=True)
    seed = max(scores, key=lambda k: (scores[k]["top1"], scores[k]["action_f1"], -k))
    out["P2"] = dict(seed=seed, **scores[seed])
    return out


def hotspot_parity(c, seed):
    """Rust engine against the torch outputs of the training slice, on tune: share of rows
    whose top span is the same, and the tune Top-1 of the Rust engine."""
    a = c.adapters
    ctx = cv.Context(c, "train_perf")
    fit = a.load(c.ckpt.unit("train_perf", unit_key("P2", seed)))
    pack, graphs = split_graphs(c, ctx, "tune")
    rust = hotspot_adapter(c, fit["weights"])(ctx, "tune")
    torch = [pa.hotspot_columns("P2", row) for row in fit["tune"]]
    both = [(r, t) for r, t in zip(rust, torch, strict=True) if t is not None]
    preds = [None if m["masked"] else dict(hotspot=r) for m, r in zip(pack.meta, rust, strict=True)]
    return dict(
        rows=len(both),
        same_top=sum(r == t for r, t in both) / max(1, len(both)),
        rust_top1=cv.METRICS["top1"](pa.perf_rows(pack, preds)),
    )


# ---- candidates, calibration, audit, export ----------------------------------------------


def candidates(c, chosen):
    """The two served candidates. ``structural``: the W7 dup and cost students trained
    without embeddings. ``full``: the audited W6C candidate. Both localize with P2."""
    a = c.adapters
    ctx = cv.Context(c, "calibrate_and_audit")
    full = c.ckpt.unit("calibrate_and_audit", "candidate")
    abi.require(full is not None, "W6C candidate")
    dup = a.load(
        c.ckpt.unit("train_dup", unit_key("student_dup_structural", chosen["dup"]["seed"]))
    )
    perf = a.load(
        c.ckpt.unit("train_perf", unit_key("student_perf_structural", chosen["perf"]["seed"]))
    )
    weights = {}
    for layer in ex.LAYERS:
        source = dup if layer in pa.DUP_LAYERS else perf
        for suffix in ("weight", "bias"):
            weights[f"{layer}_{suffix}"] = source["weights"][f"{layer}_{suffix}"]
    abi.require(set(weights) == set(full["weights"]), "structural layers")
    a.structural = True
    structural = dict(
        weights=weights,
        features=full["features"],
        examples=a.examples(ctx, weights),
        model_name="sci-w7-structural",
        git_commit=pa.git_commit(),
        thresholds=dict(chosen["dup"]["thresholds"], **chosen["perf"]["thresholds"]),
        seeds=dict(
            dup=chosen["dup"]["seed"], perf=chosen["perf"]["seed"], hotspot=chosen["P2"]["seed"]
        ),
    )
    a.structural = False
    full = dict(full, model_name="sci-w7-full-coderankembed", git_commit=pa.git_commit())
    return dict(structural=structural, full=full)


def audit(c, name, candidate, folds, bundle):
    """Calibrate one candidate, measure it once on the audit split against the
    deterministic baseline, and export its bundle when the hybrid wins everywhere."""
    a = c.adapters
    ctx = cv.Context(c, "calibrate_and_audit")
    a.structural = name == "structural"
    a.hotspot = hotspot_adapter(c, folds)
    try:
        temps = cal.fit_temperatures(
            a.calibration_samples(ctx, candidate, "calib_temp"), split="calib_temp"
        )
        hot_t, hot_stats = hotspot_temperature(c, ctx, folds)
        conformal = a.calibration_samples(
            ctx, dict(candidate, temperatures=temps), "calib_conformal"
        )
        template, n_components = c.calibration_template(candidate, temps, conformal)
        examples = {
            k: [{i: x[i] for i in ex.INPUTS[k]} for x in rows]
            for k, rows in candidate["examples"].items()
        }
        ex.build_graphs(candidate["weights"], examples, n=1)
        hotspot = hs.pack(folds, hot_t)
        frozen = cv.digest(
            dict(
                template=template,
                weights=candidate["weights"],
                features=candidate["features"],
                name=candidate["model_name"],
                hotspot=hashlib.sha256(hotspot).hexdigest(),
            )
        )
        # The audit split is opened once per W7 candidate (step C of the launch goal:
        # retrain, then audit again under the hybrid-versus-baseline rule), and only for a
        # candidate that already beats the baseline on tune.
        seal = SEALS[name]
        sealed = c.ckpt.sealed(seal)
        if sealed:
            abi.require(sealed == frozen, f"{seal} already opened for another candidate")
        else:
            rehearsal = ctx.unit(
                f"w7/{name}/{frozen[:16]}/tune_metrics",
                lambda: a.evaluate(ctx, dict(candidate, calibration=template), "tune"),
            )
            versus = {
                key: [rehearsal[key], rehearsal["baseline"][key]]
                for keys in cal.VERSUS.values()
                for key in keys
                if rehearsal["support"].get(key)
            }
            print(name, "tune rehearsal [hybrid, baseline]:", json.dumps(versus), flush=True)
            losing = sorted(key for key, pair in versus.items() if not cal.beats(pair))
            abi.require(not losing, f"{name} does not beat the baseline on tune: {losing}")
            c.ckpt.seal(seal, frozen)
        metrics = ctx.unit(
            f"w7/{seal.removeprefix('audit:w7-')}/audit_metrics",
            lambda: a.evaluate(ctx, dict(candidate, calibration=template), "audit"),
        )
    finally:
        a.structural, a.hotspot = False, None
    calibration = cal.evaluate_audit_and_build_calibration(
        template, dict(metrics, n_calib_cost_components=n_components)
    )
    (route,) = calibration["routes"].values()
    result = dict(
        name=name,
        candidate_sha256=frozen,
        audit_passed=route["audit_passed"],
        versus_baseline=route["audit"]["versus_baseline"],
        hotspot_temperature=hot_t,
        hotspot_calibration=hot_stats,
        metrics={k: v for k, v in metrics.items() if k not in ("support", "baseline")},
        support=metrics["support"],
        bundle=None,
    )
    if route["audit_passed"]:
        cal.validate_calibration(calibration)
        shutil.rmtree(bundle, ignore_errors=True)
        manifest = ex.export_bundle(
            destination=bundle,
            weights=candidate["weights"],
            features=candidate["features"],
            calibration=calibration,
            model_name=candidate["model_name"],
            git_commit=candidate["git_commit"],
            examples=examples,
            hotspot=hotspot,
        )
        abi.verify_bundle(bundle, manifest)
        parity = c.parity(Path(bundle))
        result["bundle"] = dict(path=str(bundle), manifest_sha256=manifest, parity=parity.get("ok"))
    return result


def calibrate(c, out=OUT):
    c.run("train_perf")  # loads the finished W6C stages, runs nothing
    chosen = c.ckpt.unit("calibrate_and_audit", "w7/selection-2") or c.ckpt.save_unit(
        "calibrate_and_audit", "w7/selection-2", select(c)
    )
    print("selection:", json.dumps(chosen, sort_keys=True), flush=True)
    folds = c.adapters.load(c.ckpt.unit("train_perf", unit_key("P2", chosen["P2"]["seed"])))[
        "weights"
    ]
    parity = hotspot_parity(c, chosen["P2"]["seed"])
    print("hotspot parity (Rust vs torch, tune):", json.dumps(parity), flush=True)
    abi.require(parity["same_top"] >= 0.98, "Rust hotspot head diverges from the torch reference")
    report = dict(selection=chosen, hotspot_parity=parity)
    built = candidates(c, chosen)
    for name in ("structural", "full"):
        report[name] = audit(c, name, built[name], folds, out / f"bundle_w7_{name}")
        print(name, json.dumps(report[name], sort_keys=True), flush=True)
    (out / "w7_report.json").write_text(json.dumps(report, indent=1, sort_keys=True) + "\n")
    print("ledger:", c.registry.summary().to_dict(), flush=True)
    return report


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("step", choices=("train", "calibrate"))
    parser.add_argument("--only", nargs="*")
    parser.add_argument("--cap-usd", type=float, default=cv.CAP_USD)
    args = parser.parse_args(argv)
    c = campaign(cap_usd=args.cap_usd)
    if args.step == "train":
        train(c, args.only)
    else:
        calibrate(c)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
