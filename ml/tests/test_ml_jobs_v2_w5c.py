"""W5C: schedules past 12 epochs, P3 hotspots, constrained tune thresholds, binary-keyed
feature cache, monotone R3 -> R2 regularization and the Spearman ranking loss.

Pure-Python tests always run. Training tests need torch and numpy, which the remote
image ships; they skip without them (no network, no Modal, CPU only)."""

import gzip
import json
import math
import random
import time
from array import array
from types import SimpleNamespace

import pytest

from sci_ml_jobs_v2 import ablation_v2 as abl
from sci_ml_jobs_v2 import campaign_v2 as cv
from sci_ml_jobs_v2 import models_v2 as models
from sci_ml_jobs_v2 import prod_adapters as pa
from sci_ml_jobs_v2 import rust_bridge as rb

C = pa.CLASSES


def logit(p):
    return math.log(p / (1 - p))


# ---- schedules -------------------------------------------------------------------------


def test_schedules_lift_the_12_epoch_cap():
    for family in ("student_dup", "student_perf", "P3"):
        s = models.schedule(family)
        # W5D / W6C tune iterations: both students run long with patience 40.
        patience = dict(student_perf=40, student_dup=40).get(family, 15)
        epochs = dict(student_perf=150, student_dup=200).get(family, 120)
        assert (s["epochs"], s["warmup"], s["patience"]) == (epochs, 5, patience)
        assert (s["weight_decay"], s["clip"]) == (1e-4, 1.0)
    for family in ("biencoder", "pdg", "P2", "fusion"):
        s = models.schedule(family)
        assert 50 <= s["epochs"] <= 60 and s["patience"] == 12 and s["warmup"] == 5
    assert models.schedule("P3")["lr"] == models.schedule("student_perf")["lr"] == 2e-3
    assert models.schedule("student_perf")["batch"] == 128
    assert models.schedule("P3", epochs=30)["epochs"] == 30
    assert all(pa.PASSES[f] == models.SCHEDULES[f]["epochs"] for f in models.SCHEDULES)
    # Linear warmup up to lr, then a cosine down to eta_min.
    s = models.schedule("student_perf")
    lrs = [models.lr_at(e, s) for e in range(s["epochs"])]
    assert lrs[:6] == sorted(lrs[:6]) and lrs[5] == s["lr"]
    assert lrs[5:] == sorted(lrs[5:], reverse=True)
    assert lrs[-1] == pytest.approx(s["lr"] * s["eta_min"], rel=0.05)
    with pytest.raises(ValueError):
        models.schedule("P3", epochs=4)  # shorter than the warmup


# ---- constrained thresholds on tune ------------------------------------------------------


def dup_case(hard_scores):
    """100 strict positives, 60 easy and len(hard_scores) hard negatives (all D)."""
    rng = random.Random(1)
    meta, out = [], []

    def add(label, y, p, hard=False):
        meta.append(dict(y=y, label=label, hard_negative=hard, factor=y))
        z = logit(p)
        out.append([(3, [z, -6.0], [z, -6.0, z])])

    for _ in range(100):
        add("A", 1, rng.uniform(0.55, 0.995))
    for _ in range(60):
        add("D", 0, rng.uniform(0.05, 0.5))
    for p in hard_scores:
        add("D", 0, p, hard=True)
    return SimpleNamespace(meta=meta), out


def dup_stats(pack, out, tau, max_f, head=1):
    rows = [(m, v[-1]) for m, v in zip(pack.meta, out, strict=True)]

    def alert(v):
        return pa.sigmoid(v[head][0]) >= tau and pa.sigmoid(v[head][1]) <= max_f

    st = abl.binary((bool(m["y"]), alert(v)) for m, v in rows if m["label"] in "AD")
    hard = [alert(v) for m, v in rows if m["hard_negative"]]
    return st, sum(hard) / len(hard)


def test_dup_thresholds_respect_precision_and_hard_negative_fpr():
    rng = random.Random(2)
    pack, out = dup_case([rng.uniform(0.5, 0.85) for _ in range(40)])
    # Unconstrained, the best F1 sits low and lets the hard negatives through.
    loose = max(pa.TAU_GRID, key=lambda t: dup_stats(pack, out, t, 0.5)[0]["f1"])
    st, fpr = dup_stats(pack, out, loose, 0.5)
    assert st["precision"] < 0.965 or fpr > 0.015
    report = {}
    th = pa.dup_thresholds(pack, out, report)
    assert set(th) == {"pair_tau", "pair_max_f", "span_tau", "span_max_f", "factor_tau"}
    st, fpr = dup_stats(pack, out, th["pair_tau"], th["pair_max_f"])
    assert st["precision"] >= pa.DUP_TUNE["precision"] == 0.965
    assert fpr <= pa.DUP_TUNE["hard_neg_fpr"] == 0.015
    assert report["pair"]["feasible"] and report["pair"]["f1"] == pytest.approx(st["f1"])
    # Among feasible points the chosen one has the best strict F1.
    feasible = [
        dup_stats(pack, out, t, f)[0]["f1"]
        for f in pa.MAX_F_GRID
        for t in pa.TAU_GRID
        if dup_stats(pack, out, t, f)[0]["precision"] >= 0.965
        and dup_stats(pack, out, t, f)[1] <= 0.015
    ]
    assert st["f1"] == pytest.approx(max(feasible))


def test_threshold_fallback_is_the_closest_point():
    # Hard negatives above every positive: no point is feasible (a weak seed).
    pack, out = dup_case([0.999] * 40)
    report = {}
    th = pa.dup_thresholds(pack, out, report)
    assert report["pair"]["feasible"] is False and 0.5 <= th["pair_tau"] <= 0.99

    def gap(params):
        st, fpr = dup_stats(pack, out, *params)
        if not st["tp"]:
            return math.inf
        return max(0, 0.965 - st["precision"]) + max(0, fpr - 0.015)

    grid = [(t, f) for f in pa.MAX_F_GRID for t in pa.TAU_GRID]
    assert gap((th["pair_tau"], th["pair_max_f"])) == pytest.approx(min(map(gap, grid)))
    params, st = pa.select_operating_point(
        [1, 2], lambda p: dict(tp=0, f1=0, precision=0, fpr=0), min_precision=1, max_fpr=0
    )
    assert params is None and st["feasible"] is False


def perf_case():
    rng = random.Random(3)
    meta, out = [], []
    for i in range(200):
        optimal = i % 5 == 0
        actionable = not optimal and i % 2 == 0
        if actionable:
            a = rng.uniform(0.6, 0.99)
        elif optimal:
            a = rng.uniform(0.7, 0.97)  # confident, wrong: only the optimal flag can stop it
        else:
            a = rng.uniform(0.01, 0.75)
        opt = rng.uniform(0.0, 0.06) if optimal else rng.uniform(0.0, 0.015)
        meta.append(
            dict(
                masked=False,
                applicable=True,
                opaque=[False, False],
                actionable=actionable,
                optimal=optimal,
            )
        )
        out.append(dict(flags=[logit(opt), logit(0.01)], action_logit=[logit(a)]))
    return SimpleNamespace(meta=meta), out


def test_perf_thresholds_respect_precision_and_optimal_fpr():
    pack, out = perf_case()
    report = {}
    th = pa.perf_thresholds(pack, out, report)
    assert set(th) == {"action_tau", "max_optimal", "max_uncertain"}
    assert th["max_optimal"] <= pa.MAX_OPTIMAL and th["max_uncertain"] == pa.MAX_UNCERTAIN

    def alerts(m, o):
        opt, unc = (pa.sigmoid(z) for z in o["flags"])
        return (
            pa.sigmoid(o["action_logit"][0]) >= th["action_tau"]
            and opt < th["max_optimal"]
            and unc <= th["max_uncertain"]
        )

    rows = list(zip(pack.meta, out, strict=True))
    st = abl.action_scores((m["actionable"], alerts(m, o), True) for m, o in rows)
    fpr = abl.mean(alerts(m, o) for m, o in rows if m["optimal"])
    assert report["action"]["feasible"] and st["tp"] > 0
    assert st["precision"] >= pa.PERF_TUNE["precision"] == 0.96
    assert fpr <= pa.PERF_TUNE["optimal_fpr"] == 0.015
    # The fixed 0.05 policy alone lets optimal functions through at its best F1.
    loose = pa.select_operating_point(
        [(t, pa.MAX_OPTIMAL) for t in pa.TAU_GRID],
        lambda p: dict(
            tp=1,
            f1=-p[0],
            precision=1.0,
            fpr=abl.mean(
                pa.sigmoid(o["action_logit"][0]) >= p[0] and pa.sigmoid(o["flags"][0]) < p[1]
                for m, o in rows
                if m["optimal"]
            ),
        ),
        min_precision=0,
        max_fpr=1,
    )
    assert loose[1]["fpr"] > 0.015


# ---- P3 hotspots --------------------------------------------------------------------------


def test_p3_hotspots_are_scored_like_p2():
    gold = ["loop:110-130"]
    meta = [dict(gold_ids=gold, masked=False, opaque=[False, False], classes=[1, 2])] * 3
    meta = [dict(m, actionable=None, id=str(i), component="c") for i, m in enumerate(meta)]
    pack = SimpleNamespace(meta=meta)
    logits = [5.0 * (j == 1) for j in range(C)] + [5.0 * (j == 2) for j in range(C)] + [3.0]
    tune = [logits + [112.0, 118.0], logits + [10.0, 20.0], logits + [math.nan, math.nan]]
    for family in ("P2", "P3"):
        preds = pa.teacher_scores("perf", family, tune, 3)
        assert [p.get("hotspot") for p in preds] == [[112, 118], [10, 20], None]
        rows = pa.perf_rows(pack, preds)
        assert [r["hotspot"] for r in rows] == ["loop:110-130", "miss", None]
        assert cv.METRICS["top1"](rows) == pytest.approx(1 / 3)
    assert pa.hotspot_columns("P3", logits) is None  # W4B layout: no hotspot at all


# ---- feature cache keyed by the binary digest -----------------------------------------------


def binary(path, body):
    path.write_text("#!/bin/sh\n# " + body + "\n")
    path.chmod(0o755)
    return path


def test_cache_invalidated_when_extract_features_changes(tmp_path, monkeypatch):
    monkeypatch.delenv("SCI_GRAPH_STREAM", raising=False)
    monkeypatch.setattr(rb, "GRAPH_STREAM", ())
    exe = binary(tmp_path / "extract_features", "v1")
    calls = []

    def runner(_binary, tool, code):
        calls.append(code)
        return dict(tool=tool, code=code, n=len(calls))

    db = tmp_path / "sci_cache.sqlite"
    legacy = pa.SciCache(db, None, runner)
    legacy.many("inspect-semantic-ir", dict(old="x"))  # pre-W5C row, no namespace
    d1 = rb.toolchain_digests(exe)
    assert d1 == dict(extract_features=pa.sha256_file(exe))
    first = pa.SciCache(db, None, runner, d1)
    assert first.purged == 1  # the unkeyed row is from an unknown binary
    assert first.many("inspect-semantic-ir", dict(k="code"))["k"]["n"] == 2
    again = pa.SciCache(db, None, runner, rb.toolchain_digests(exe))
    assert again.many("inspect-semantic-ir", dict(k="code"))["k"]["n"] == 2  # hit
    assert len(calls) == 2 and again.purged == 0

    time.sleep(0.01)
    binary(exe, "v2, recompiled")  # same path, new bytes
    d2 = rb.toolchain_digests(exe)
    assert d2["extract_features"] != d1["extract_features"]
    fresh = pa.SciCache(db, None, runner, d2)
    assert fresh.purged == 1 and fresh.namespace != first.namespace
    assert fresh.many("inspect-semantic-ir", dict(k="code"))["k"]["n"] == 3  # regenerated
    tools = {t for (t,) in fresh.db.execute("select tool from cache")}
    assert tools == {"inspect-semantic-ir@" + fresh.namespace}

    # graph_stream, when compiled, joins the key: rows of another one are not read.
    gs = binary(tmp_path / "graph_stream", "g1")
    with_gs = pa.SciCache(db, None, runner, rb.toolchain_digests(exe, gs))
    assert with_gs.namespace != fresh.namespace
    assert with_gs.many("inspect-semantic-ir", dict(k="code"))["k"]["n"] == 4


def test_prod_adapters_drop_stale_features_keep_embeddings(tmp_path, monkeypatch):
    monkeypatch.setattr(rb, "GRAPH_STREAM", ())
    exe = binary(tmp_path / "extract_features", "v1")
    ckpt = tmp_path / "ckpt.sqlite"
    ctx = SimpleNamespace(
        campaign=SimpleNamespace(extractor=str(exe), ckpt=SimpleNamespace(path=ckpt))
    )
    work = tmp_path / "ckpt.sqlite.prod"
    embed = tmp_path / "ckpt.sqlite.embed"
    embed.mkdir()
    (embed / "vectors-1.f16").write_bytes(b"\x00\x3c" * 768)

    def populate():
        (work / "dup/train").mkdir(parents=True, exist_ok=True)
        (work / "dup/train/meta.jsonl.gz").write_bytes(b"x")
        (work / "perf/tune").mkdir(parents=True, exist_ok=True)
        (work / "fits").mkdir(exist_ok=True)
        (work / "fits/keep.json.gz").write_bytes(b"fit")

    work.mkdir()
    populate()
    # A W4B work dir: no stamp, features.json written by an older extractor.
    (work / "features.json").write_text(json.dumps(dict(extractor_sha256="0" * 64)))
    a = pa.ProdAdapters(sci_runner=lambda *x: None, env={}, apps=lambda: [])
    assert a._root(ctx) == work
    assert a.invalidated == dict(old="0" * 64, new=pa.sha256_file(exe))
    assert not (work / "features.json").exists() and not (work / "dup").exists()
    assert not (work / "perf").exists() and (work / "fits/keep.json.gz").exists()
    assert (embed / "vectors-1.f16").exists()  # CodeRankEmbed FP16 cache untouched
    stamp = json.loads((work / "binaries.json").read_text())
    assert stamp == dict(extract_features=pa.sha256_file(exe))

    populate()
    b = pa.ProdAdapters(sci_runner=lambda *x: None, env={}, apps=lambda: [])
    b._root(ctx)
    assert b.invalidated is None and (work / "dup/train/meta.jsonl.gz").exists()
    time.sleep(0.01)
    binary(exe, "v2")
    c = pa.ProdAdapters(sci_runner=lambda *x: None, env={}, apps=lambda: [])
    c._root(ctx)
    assert c.invalidated["new"] == pa.sha256_file(exe) and not (work / "dup").exists()
    assert c.sci(ctx).digests == dict(extract_features=pa.sha256_file(exe))


# ---- torch: training loop, P3, students, auxiliary losses -----------------------------------


@pytest.fixture
def torch():
    torch = pytest.importorskip("torch")
    pytest.importorskip("numpy")
    torch.manual_seed(0)
    return torch


def test_fit_epochs_runs_past_12_with_cosine(torch):
    model = torch.nn.Linear(4, 1)
    x = torch.randn(64, 4)
    y = x @ torch.tensor([[1.0], [-2.0], [0.5], [3.0]])

    def step():
        for s in range(0, 64, 16):
            yield ((model(x[s : s + 16]) - y[s : s + 16]) ** 2).mean()

    info = models.fit_epochs(
        [model],
        step,
        lambda: ((model(x) - y) ** 2).mean(),
        deadline=time.monotonic() + 60,
        family="student_perf",
        lr=0.05,
        patience=200,
    )
    s = models.schedule("student_perf", lr=0.05)
    assert info["epochs"] == 150 > 12 and info["schedule"] == "warmup-cosine"  # W6C: 150
    assert info["lr"] == pytest.approx([models.lr_at(e, s) for e in range(150)], rel=1e-5)
    assert info["validation"] < 1e-2 and not info["truncated"]

    # Early stopping counts patience after the warmup; a passed deadline truncates.
    flat = torch.nn.Linear(4, 1)
    info = models.fit_epochs([flat], lambda: iter(()), lambda: torch.tensor(1.0), family="P3")
    assert info["epochs"] == 5 + 15 and info["best_epoch"] == 0
    info = models.fit_epochs(
        [model], step, lambda: torch.tensor(1.0), deadline=time.monotonic() - 1, family="P3"
    )
    assert info["truncated"] and info["epochs"] == 1


def test_monotone_penalty_and_spearman_loss(torch):
    sure = torch.tensor([[4.0, -6.0]])
    unsure = torch.tensor([[0.2, -6.0]])
    # Removing facts (R3 -> R2) may lower the confidence for free, never raise it.
    assert float(models.monotone_penalty(sure, unsure)) == 0
    poorer = unsure.clone().requires_grad_(True)
    raised = models.monotone_penalty(unsure, poorer + torch.tensor([[4.0, 0.0]]))
    assert float(raised) > 0.5
    raised.backward()
    assert float(poorer.grad[0, 0]) > 0  # gradient pushes the poorer view's logit down
    indeterminate = torch.tensor([[4.0, 6.0]])  # u ~ 1: no confidence at all
    assert float(models.confidence(indeterminate)) < 0.01

    target = torch.tensor([0.0, 1.0, 2.0, 3.0, math.nan, 5.0])
    good = torch.tensor([0.0, 1.0, 2.0, 3.0, 9.0, 5.0], requires_grad=True)
    assert float(models.spearman_loss(good, target)) < 0.01
    bad = torch.tensor([5.0, 3.0, 2.0, 1.0, 0.0, 0.0], requires_grad=True)
    loss = models.spearman_loss(bad, target)
    assert float(loss) > 1.9
    loss.backward()
    assert torch.isfinite(bad.grad).all() and float(bad.grad.abs().sum()) > 0
    assert float(models.spearman_loss(good, torch.tensor([1.0] * 6))) == 0  # no spread


def test_hotspot_loss_margin(torch):
    mask = torch.tensor([[False, True, False]])
    right = torch.tensor([[0.0, 5.0, 0.0]])
    wrong = torch.tensor([[5.0, 0.0, -torch.inf]])
    assert float(models.hotspot_loss(right, mask)) < 0.05
    wrong_loss = models.hotspot_loss(wrong, mask)
    nll = float(torch.logsumexp(wrong[0, :2], 0) - wrong[0, 1])
    assert float(wrong_loss) == pytest.approx(nll + models.HOTSPOT_MARGIN + 5.0)
    assert float(models.hotspot_loss(right, torch.zeros_like(mask))) == 0


def write_perf_pack(path, n=48, seed=0):
    """A packed perf split: 3 sites per row, gold = the site with the largest feature 0."""
    import numpy as np

    rng = random.Random(seed)
    path.mkdir(parents=True)
    metas, ctx, sites, emb, index = [], [], [], [], []
    for i in range(n):
        off = 1000 * i
        feats = [[rng.gauss(0, 1) for _ in range(32)] for _ in range(3)]
        g = max(range(3), key=lambda k: feats[k][0])
        spans = [[off + 10 * k + 100, off + 10 * k + 105, k] for k in range(3)]
        metas.append(
            dict(
                id=str(i),
                component=f"c{i // 4}",
                masked=False,
                classes=[g, (i + 3) % C],
                targets=[float(g), 1.0 + i % 3, 2.0, 0.1 * (i % 4), 0.2],
                optimal=i % 6 == 0,
                uncertain=False,
                actionable=i % 2 == 0 and i % 6 != 0,
                gold_ids=[f"loop:{spans[g][0]}-{spans[g][1]}"],
                site_spans=spans,
                offset=off,
                sites=[3 * i, 3],
            )
        )
        ctx.append([rng.random() for _ in range(8)] + [1.0] * 8)
        sites.extend(f + [1.0] * 32 for f in feats)
        emb.append([rng.gauss(0, 1) for _ in range(768)])
        index.append([[i, 1, [1.0]]])
    with gzip.open(path / "meta.jsonl.gz", "wt") as fh:
        fh.writelines(json.dumps(m) + "\n" for m in metas)
    (path / "ctx.f32").write_bytes(array("f", [v for r in ctx for v in r]).tobytes())
    (path / "sites.f32").write_bytes(array("f", [v for r in sites for v in r]).tobytes())
    np.asarray(emb, dtype="<f2").tofile(path / "emb.f16")
    with gzip.open(path / "emb.jsonl.gz", "wt") as fh:
        fh.writelines(json.dumps(r) + "\n" for r in index)
    return pa.RemotePack(path)


def test_p3_emits_and_learns_hotspots(torch, tmp_path):
    import numpy as np

    pa.np = np
    data = dict(
        train=write_perf_pack(tmp_path / "train"), tune=write_perf_pack(tmp_path / "tune", seed=1)
    )
    out = pa.REMOTE["P3"](data, dict(seed=42), "cpu", time.monotonic() + 300)
    assert len(out["tune"][0]) == 2 * C + 3  # classes | action | hotspot start, end
    assert all(f["epochs"] > 12 and f["schedule"] == "warmup-cosine" for f in out["fits"])
    preds = pa.teacher_scores("perf", "P3", out["tune"], len(data["tune"].meta))
    spans = [[s, e] for m in data["tune"].meta for s, e, _ in m["site_spans"]]
    assert all(p["hotspot"] in spans for p in preds)  # an actual site, absolute bytes
    meta = [dict(m, opaque=[False, False]) for m in data["tune"].meta]
    rows = pa.perf_rows(SimpleNamespace(meta=meta), preds)
    assert cv.METRICS["top1"](rows) > 1 / 3  # W4B: 0.0, nothing emitted; chance: 1/3
    oof = pa.teacher_scores("perf", "P3", out["train"], len(data["train"].meta))
    assert sum(p.get("hotspot") is not None for p in oof) == len(oof)


def test_student_perf_distills_p2_and_keeps_flags(torch, tmp_path):
    import numpy as np

    pa.np = np
    tr = write_perf_pack(tmp_path / "train")
    n = len(tr.meta)
    p1 = [
        [[0.0 if j == m["classes"][a] else -9.0 for j in range(C)] for a in (0, 1)] for m in tr.meta
    ]
    hot = [m["site_spans"][int(m["classes"][0])][:2] for m in tr.meta]
    teacher = dict(
        classes=p1,
        action=[3.0 if m["actionable"] else -3.0 for m in tr.meta],
        classes_p2=p1,
        hotspot=[h if i % 2 else None for i, h in enumerate(hot)],
    )
    project = random_project()
    out = pa.REMOTE["student_perf"](
        dict(train=tr),
        dict(seed=42, teacher=teacher, project=project),
        "cpu",
        time.monotonic() + 300,
    )
    (info,) = out["fits"]
    assert info["epochs"] > 12 and info["max_epochs"] == 150 and info["cost_flags_active"] == 512
    cv.flags_sensitivity(out["weights"])
    pa.ProdAdapters.check_weights(out["weights"], "perf")
    assert n == 48 and info["embedded_rows"] == n  # pooled[128:256] + embeddings_present
    # The shared frozen layer is exported bit for bit (the bundle keeps dup's copy).
    assert out["weights"]["project_weight"] == project["weight"]
    assert out["project_sha256"] == pa._proj_key(project)
    mean, ctx, _ = pa._full_perf(tr, project)
    assert (ctx[:, 6] == 1).all() and (ctx[:, 14] == 1).all() and abs(mean).sum() > 0


def random_project(seed=3):
    """A frozen bi-encoder projection (f32 values, as in the fit files)."""
    rng = random.Random(seed)
    weight = [float(array("f", [rng.gauss(0, 0.05)])[0]) for _ in range(128 * 768)]
    return dict(weight=weight, bias=[0.0] * 128)


def write_dup_pack(path, n=60, seed=0):
    import numpy as np

    rng = random.Random(seed)
    path.mkdir(parents=True)
    metas, xs = [], []
    # Two encoder windows per side; clones share their direction.
    base = [[rng.gauss(0, 1) for _ in range(768)] for _ in range(n)]
    emb, index = [], []
    for i in range(n):
        for side in range(2):
            twin = (i % 3 != 0) or side == 0
            v = base[i] if twin else [rng.gauss(0, 1) for _ in range(768)]
            index_entry = [len(emb), 2, [1.0, 1.0]]
            emb.extend([[x + rng.gauss(0, 0.1) for x in v] for _ in range(2)])
            if side == 0:
                index.append([index_entry])
            else:
                index[-1].append(index_entry)
    np.asarray(emb, dtype="<f2").tofile(path / "emb.f16")
    with gzip.open(path / "emb.jsonl.gz", "wt") as fh:
        fh.writelines(json.dumps(r) + "\n" for r in index)
    for i in range(n):
        label = "AD"[i % 2] if i % 3 else "B"
        y = int(label in "AB")
        x = [rng.gauss(y, 0.5) if 264 <= k < 328 else 0.0 for k in range(328)]
        valid = [1.0 if 264 <= k < 328 else 0.0 for k in range(328)]
        mods = [1.0] * 8
        span = [rng.gauss(y, 0.5) for _ in range(16)]
        xs.append(x + valid + mods + span + [1.0] * 16)
        metas.append(
            dict(
                id=str(i),
                component=f"c{i // 3}",
                label=label,
                y=y,
                ind=0,
                factor=y if label == "A" else None,
                hard_negative=label == "D" and i % 5 == 0,
                reversed=i % 4 == 0,
                rs=[3, 2, 1, 0],
                views=[[[], [], []], [[264, 265], [], []], [[264, 265, 300], [0], [1]], None],
            )
        )
    with gzip.open(path / "meta.jsonl.gz", "wt") as fh:
        fh.writelines(json.dumps(m) + "\n" for m in metas)
    (path / "x.f32").write_bytes(array("f", [v for r in xs for v in r]).tobytes())
    return pa.RemotePack(path)


def test_student_dup_weights_and_monotone(torch, tmp_path):
    import numpy as np

    pa.np = np
    tr = write_dup_pack(tmp_path / "train")
    m = tr.meta
    assert [pa.dup_weights(x) for x in m[:4]] == [1.0, 3.0, 3.0, 1.0]
    assert pa.dup_weights(dict(label="D", y=0, hard_negative=True)) == pa.HARD_NEG_WEIGHT >= 3
    pairs = pa.monotone_pairs(m[0])
    assert pairs == [(m[0]["views"][0], m[0]["views"][1]), (m[0]["views"][1], m[0]["views"][2])]
    teacher = [[5.0 if x["y"] else -5.0, -5.0, math.nan] for x in m]
    with pytest.raises(ValueError, match="bi-encoder projection"):
        pa.REMOTE["student_dup"](dict(train=tr), dict(seed=42), "cpu", time.monotonic() + 9)
    project = random_project()
    out = pa.REMOTE["student_dup"](
        dict(train=tr),
        dict(seed=42, teacher=teacher, project=project),
        "cpu",
        time.monotonic() + 300,
    )
    (info,) = out["fits"]
    assert info["epochs"] > 12 and info["max_epochs"] == 200
    assert set(info["inputs"]) == {
        "pair_0_263",
        "pair_valid_0_263",
        "span_pair_0_263",
        "pair_264_327",
        "pair_valid_264_327",
        "modalities",
        "span",
        "span_valid",
    }
    assert info["embedded_rows"] == len(m)
    pa.ProdAdapters.check_weights(out["weights"], "dup")
    # project stays the frozen bi-encoder layer; pair[0:264] is what Rust would serve.
    assert out["weights"]["project_weight"] == project["weight"]
    x, _ = pa._full_dup_x(tr, project)
    assert (x[:, 328:592] == 1).all() and (x[:, 656:658] == 1).all()
    assert x[:, 0:264].std() > 0 and (x[:, 264:328] == tr.x[:, 264:328]).all()
