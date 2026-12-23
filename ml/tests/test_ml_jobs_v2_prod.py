"""Offline tests of the production adapters: no network, no Modal, no GPU."""

import gzip
import json
import math
import random
from pathlib import Path
from types import SimpleNamespace

import pytest
from test_ml_jobs_v2 import metrics as passing_metrics
from test_ml_jobs_v2 import template
from test_ml_jobs_v2_w3c import FAKE_EXTRACTOR, Volumes, make_data, offline, script, sha  # noqa: F401

from sci_ml_jobs_v2 import abi_v2 as abi
from sci_ml_jobs_v2 import calibration_v2 as cal
from sci_ml_jobs_v2 import campaign_v2 as cv
from sci_ml_jobs_v2 import export_onnx_v2 as ex
from sci_ml_jobs_v2 import prod_adapters as pa

ENV = dict(SCI_MODAL_CREDIT_USD="30", SCI_MODAL_SPEND_LIMIT_USD="0")
# Same fake as W3C with ABI-valid binary columns, since the normalizer is fitted here.
EXTRACTOR = FAKE_EXTRACTOR.replace(
    "else 0.5 for i in range(328)]", "else (1.0 if i in (277, 278) else 0.5) for i in range(328)]"
).replace("span=[2.0] * 16", "span=[1.0] * 16")
assert EXTRACTOR.count("277") == 1 and "[1.0] * 16" in EXTRACTOR


def labels(dataset, split, i, row):
    """Richer sci_data_v2 labels than the W3C fixture, deterministic in i."""
    if dataset == "dup_v2":
        y = row["label"] == "A"
        left, right = row["left"]["region"], row["right"]["region"]
        return dict(
            applicable=True,
            duplicate=y,
            factorable=y and i % 4 == 0,
            boilerplate=not y and i % 3 == 0,
            hard_negative=not y and i % 3 == 1,
            gold_pairs=[[left, right]] if y else [],
            query_id=sha(f"q{split}{i // 5}".encode()) if i < 20 else None,
            relevant=y,
        )
    lo = row["region"]["start_byte"]
    return dict(
        classes=[i % 7, (i + 3) % 7],
        targets=[float(i % 5), 1.0 + i % 3, 2.0, 0.1 * (i % 4), 0.2],
        optimal=i % 6 == 0,
        actionable=i % 2 == 0,
        hotspot_ids=[f"loop:{lo}-{lo + 10}"],
        alternatives=[dict(applicable=True)],
    )


def fake_sci(binary, tool, code):
    assert binary is None and code.startswith("@staticmethod")
    if tool == "inspect-semantic-ir":
        nodes = [["py.call", 0, 5], ["py.iter.next", 5, 12], ["py.literal.list", 12, 20]]
        return dict(nodes=nodes, edges=[[0, 1, "data"], [1, 2, "control"]])
    assert tool == "estimate-resource-cost"
    hot = dict(start=40, end=50, observed="O(N^2)", alternative="O(N)", verdict="WARN")
    return dict(
        cpu=dict(status="bounded", upper="sum_{x < len(xs)} (x) + xs"),
        peak=dict(status="bounded", upper="8 * xs + 16"),
        hotspots=[hot],
    )


def meta(upload, task, split):
    with gzip.open(upload[f"{task}/{split}/meta.jsonl.gz"], "rt") as fh:
        return [json.loads(line) for line in fh]


def fake_outputs(payload):
    """What train_worker returns, from the uploaded labels: every teacher is perfect."""
    task, family, up = payload["task"], payload["family"], payload["upload"]

    def z(v):
        return math.nan if v is None else (5.0 if v else -5.0)

    def dup(split):
        return [[z(m["y"]), z(m["ind"]), z(m["factor"])] for m in meta(up, task, split)]

    def onehot(c):
        return [float(j == c) for j in range(7)] if c is not None else [1 / 7] * 7

    def perf(split, extra=0):
        rows = []
        for m in meta(up, task, split):
            cpu, peak = m["classes"]
            logits = [5.0 * v for v in onehot(cpu) + onehot(peak)] + [z(m["actionable"])]
            rows.append(logits + [m["offset"] + 40, m["offset"] + 50][:extra])
        return rows

    fits = [dict(epochs=2, validation=0.1, truncated=False)]
    if family.startswith("student"):
        # full-fp32: the frozen shared project layer is exported unchanged.
        proj = payload["project"]
        weights = dict(
            ex.default_weights(), project_weight=proj["weight"], project_bias=proj["bias"]
        )
        return dict(
            family=family,
            weights=weights,
            project_sha256=pa._proj_key(proj),
            heads_p95_ms=4.0,
            fits=fits,
        )
    if family == "gbdt":

        def probs(split, key):
            return [
                [0.5, 0.5] if m[key] is None else [1 - m[key], m[key]]
                for m in meta(up, task, split)
            ]

        out = {s: dict(clone=probs(s, "y"), ind=probs(s, "ind")) for s in ("train", "tune")}
    elif family == "P1":

        def p1(split):
            ms = meta(up, task, split)
            return dict(
                cpu=[onehot(m["classes"][0]) for m in ms],
                peak=[onehot(m["classes"][1]) for m in ms],
                action=[[1.0 - bool(m["actionable"]), float(bool(m["actionable"]))] for m in ms],
            )

        out = {s: p1(s) for s in ("train", "tune")}
    elif task == "dup":
        width = 3 if family == "fusion" else 1
        out = {s: [r[:width] for r in dup(s)] for s in ("train", "tune")}
    else:
        out = {s: perf(s, 2 if family in pa.HOTSPOT_FAMILIES else 0) for s in ("train", "tune")}
    if family == "biencoder":
        out["project"] = dict(weight=[0.001] * (128 * 768), bias=[0.0] * 128)
    return dict(out, family=family, fits=fits)


def make_invoke(calls, payloads):
    def invoke(job_id, timeout, worker, payload):
        calls.append((payload["label"], timeout))
        assert 0 < timeout <= cv.SLICE_MAX_S
        if worker is cv.embed_worker:
            windows = []
            for text_id, text in payload["texts"]:
                for i in range(0, len(text), 60):
                    vector = bytes([0x00, 0x3C]) * 768  # FP16 1.0
                    windows.append((text_id, i // 60, sha(text[i : i + 60].encode()), 1.0, vector))
            return dict(
                windows=windows,
                finished=True,
                cosine_min=1.0,
                encoder_sha256=sha(b"encoder"),
                tokenizer_sha256=sha(b"tokenizer"),
            )
        assert worker is pa.train_worker
        assert payload["budget_s"] == max(30, timeout - pa.LAUNCH_S)
        for remote, local in payload["upload"].items():
            assert not Path(remote).is_absolute() and Path(local).is_file()
        payloads.append(payload)
        return fake_outputs(payload)

    return invoke


@pytest.fixture
def campaign(tmp_path):
    report = make_data(tmp_path / "data", extra=labels)
    calls, payloads = [], []
    adapters = pa.ProdAdapters(sci_runner=fake_sci, env=ENV, apps=lambda: [])
    camp = cv.Campaign(
        tmp_path / "data",
        tmp_path / "ckpt.sqlite",
        adapters=adapters,
        invoke=make_invoke(calls, payloads),
        volumes=Volumes(),
        verify_report=report,
        output_model_dir=tmp_path / "models/v2_certified",
        report=tmp_path / "report.md",
        extractor=script(tmp_path / "extract", EXTRACTOR),
    )
    return camp, adapters, calls, payloads


def test_prod_adapters_offline(campaign, tmp_path):
    camp, a, calls, payloads = campaign
    encoder = cv.load_adapters("sci_ml_jobs_v2.prod_adapters:build_prod_adapters").encoder
    assert encoder["revision"] == pa.CODERANK_REVISION or encoder == cv.ENCODER
    result = camp.run(until="train_perf")
    work = tmp_path / "ckpt.sqlite.prod"
    assert a.work == work

    # Packing: features from train only, raw FP32 arrays aligned with the labels.
    features = abi.loads((work / "features.json").read_bytes())
    abi.validate_features(features)
    packed = sorted(str(p.parent.relative_to(work)) for p in work.glob("*/*/meta.jsonl.gz"))
    assert packed == ["dup/train", "dup/tune", "perf/train", "perf/tune"]  # nothing else yet
    dup = pa.Pack(work / "dup/train")
    assert (work / "dup/train/x.f32").stat().st_size == len(dup.meta) * pa.DUP_W * 4
    assert sum(m["error"] is not None for m in dup.meta) == 1  # the BOOM row, fully masked
    x, valid, mods, span, span_valid = dup.dup(0)
    assert len(x) == 328 and set(valid) <= {0.0, 1.0} and mods == [1.0] * 8
    r3, r2, r1, r0 = dup.meta[0]["views"]
    assert r3 == [[], [], []] and set(r2[0]) < set(r1[0]) and r0 is None  # R0 fully null
    lower, _ = pa.view_inputs(dup.dup(0), r1)
    assert all(lower["valid"][i] == lower["x"][i] == 0 for i in r1[0])
    perf = pa.Pack(work / "perf/tune")
    assert perf.meta[0]["sites"] == [0, 2] and len(perf.sites(0)) == 2 and perf.meta[0]["gold_ids"]

    # One L4 slice per (family, seed), every teacher before its student, ledger <= 23 USD.
    families = [(p["family"], p["seed"]) for p in payloads]
    assert families == [
        (f, s)
        for f in (
            "gbdt",
            "biencoder",
            "pdg",
            "fusion",
            "student_dup",
            "P1",
            "P2",
            "P3",
            "student_perf",
        )
        for s in (42, 43, 44)
    ]
    by = {(p["family"], p["seed"]): p for p in payloads}
    assert "dup/train/graphs.jsonl.gz" in by["pdg", 42]["upload"]
    assert "dup/tune/emb.f16" in by["biencoder", 42]["upload"]
    assert len(by["fusion", 43]["stack"]["train"][0]) == 3 + 8
    teacher = result["results"]["train_dup"]["teacher"]
    assert teacher == "gbdt" and len(by["student_dup", 42]["teacher"]) == len(dup.meta)
    assert len(by["student_dup", 42]["project"]["weight"]) == 128 * 768
    assert result["results"]["train_perf"]["teacher"] == "P1"  # P2 / P3 only tie a perfect P1
    cpu = by["student_perf", 44]["teacher"]["classes"][0][0]  # P1 log-probabilities
    assert max(cpu) == 0 and min(cpu) == pytest.approx(math.log(1e-6))
    ledger = result["ledger"]
    assert ledger["active_count"] == 0 and ledger["spent_usd"] <= 23

    # Keep/Drop on tune with real metric rows: perfect teachers beat B0 / P0.
    dup_trials = result["results"]["train_dup"]
    assert dup_trials["decisions"]["gbdt"] == "Keep"
    p0 = camp.ckpt.unit("train_perf", "P0/42/fit")
    assert p0["kind"] == "sci-cost"
    rows = a.predict("perf", "P0", 42, p0, cv.Context(camp, "train_perf"), "tune")
    assert rows[1]["cpu"][1] == 4 and rows[1]["peak"][1] == 2 and rows[1]["action_alert"]
    student = camp.ckpt.unit("train_dup", "student_dup/42/fit")
    assert student["heads_p95_ms"] == 4.0 and set(student["thresholds"]) == {
        "pair_tau",
        "pair_max_f",
        "span_tau",
        "span_max_f",
        "factor_tau",
    }

    # Stage 4 pieces on the exported student, through the ONNX reference formulas.
    ctx = cv.Context(camp, "calibrate_and_audit")
    candidate = a.candidate(ctx, dict(student_dup="Keep", student_perf="Keep"))
    assert set(candidate["thresholds"]) == {
        "pair_tau",
        "pair_max_f",
        "span_tau",
        "span_max_f",
        "factor_tau",
        "action_tau",
        "max_optimal",
        "max_uncertain",
    }
    project = dict(project_weight=[0.001] * (128 * 768), project_bias=[0.0] * 128)
    assert candidate["weights"] == dict(ex.default_weights(), **project)
    assert candidate["encoder_sha256"] == sha(b"encoder")
    assert by["student_perf", 42]["project"]["weight"] == project["project_weight"]
    examples = {
        k: [{n: x[n] for n in ex.INPUTS[k]} for x in v] for k, v in candidate["examples"].items()
    }
    ex.build_graphs(candidate["weights"], examples, n=1)
    assert examples["project"][0]["embedding"] == [1.0] * 768
    cv.flags_sensitivity(candidate["weights"])
    temps = cal.fit_temperatures(
        a.calibration_samples(ctx, candidate, "calib_temp"), split="calib_temp"
    )
    conformal = a.calibration_samples(ctx, dict(candidate, temperatures=temps), "calib_conformal")
    assert {lvl for _, lvl, _ in conformal["pair"]} == {0, 1, 2, 3}
    template, n_components = camp.calibration_template(candidate, temps, conformal)
    assert "full-fp32" in template["routes"] and template["tokenizer_sha256"] == sha(b"tokenizer")
    # Held-out splits were encoded inside the stage, with every row's exact texts.
    assert (work / "dup/calib_temp/emb.f16").exists()
    assert (work / "perf/calib_conformal/emb.f16").exists()
    blocks = pa.Pack(work / "dup/calib_temp").full(candidate["weights"])
    assert any(b is not None and b[2] == [1.0, 1.0] for b in blocks)
    metrics = a.evaluate(ctx, dict(candidate, calibration=template), "audit")
    required = {*cal.DUP_MIN, *cal.DUP_MAX, *cal.COST_MIN, *cal.ERROR_KEYS}
    assert required <= set(metrics) and required - {"recall10"} <= set(metrics["support"])
    # Two fake sites per row; the gold covers only the second: top1 follows site.onnx's ranking.
    assert metrics["top1"] in (0.0, 1.0) and metrics["support"]["top1"] == 8  # 2 opaque rows
    assert all(metrics[k] == 0 for k in cal.ERROR_KEYS)
    assert metrics["opaque_abstention"] == 1.0 and metrics["n_optimal"] == 2
    assert type(metrics["exchangeable"]) is bool and type(metrics["drift_free"]) is bool
    # Deterministic baselines (B0, P0) scored on the same split, one value per gate metric.
    assert set(metrics["baseline"]) == {k for names in cal.VERSUS.values() for k in names}
    calibration = cal.evaluate_audit_and_build_calibration(
        template, dict(metrics, n_calib_cost_components=n_components)
    )
    (route,) = calibration["routes"].values()
    assert route["audit_passed"] is False and not route["audit"]["cost_gates_passed"]
    abi.dumps(metrics)  # canonical JSON: no NaN reaches the audit digest


def test_full_run_fails_closed(campaign, tmp_path):
    camp, a, calls, payloads = campaign
    with pytest.raises(ValueError, match="audit failed, test sealed"):
        camp.run()
    audit = camp.ckpt.stage("calibrate_and_audit")
    assert audit["audit_passed"] is False and audit["bundle"] is None
    assert not camp.ckpt.sealed("test") and not (tmp_path / "ckpt.sqlite.prod/dup/test").exists()
    assert not (tmp_path / "models/v2_certified").exists()


def test_stats_match_build_features():
    rng = random.Random(3)
    rows = dict(
        pair=[[rng.choice([None, rng.random() * 3]) for _ in range(328)] for _ in range(9)],
        context=[[rng.random(), 1.0, None, 3.0, 0.5, 0.2, 1, 0] for _ in range(5)],
    )
    for row in rows["pair"]:
        for i in abi.BINARY["pair"]:
            row[i] = rng.choice([0, 1])
    stats = pa.Stats()
    for key, values in rows.items():
        for row in values:
            stats.add(key, row)
    expected = pa.pin_embedding_block(abi.build_features(sha(b"t"), sha(b"e"), rows))
    assert stats.features(sha(b"t"), sha(b"e")) == expected
    assert expected["pair"]["mean"][:264] == [0.0] * 264 and expected["pair"]["std"][263] == 1.0


@pytest.mark.parametrize(
    "expr, code",
    [
        ("4", 0),
        ("log(n) + 2", 1),
        ("8 * xs + 16", 2),
        ("n * log(n)", 3),
        ("sum_{x < len(xs)} (x) + xs + xs * ys + 4", 4),
        ("8 * xs * ys + max(16, 32, xs)", 4),
        ("n ^ 3 + n", 5),
        ("2 ^ n", 6),
        ("a ? b", None),
    ],
)
def test_sci_cost_classes(expr, code):
    assert pa.complexity(expr) == code


def test_helpers():
    assert pa.bound_class(dict(status="partial", upper="n")) is None
    assert pa.class_code("O(N log N)") == 3 and pa.class_code("O(2^N)") == 6
    assert pa.hotspot_id([10, 20], ["loop:10-20", "call:30-40"]) == "loop:10-20"
    assert pa.hotspot_id([0, 3], ["loop:10-20"]) == "miss" and pa.hotspot_id(None, ["x"]) is None
    assert pa.ks_pvalue([0.1, 0.2, 0.3] * 20, [0.1, 0.2, 0.3] * 20) > 0.99
    assert pa.ks_pvalue([0.0] * 60, [1.0] * 60) < 1e-6
    assert pa._distances(3, [(0, 1), (1, 2)]) == [[0, 1, 2], [129, 0, 1], [129, 129, 0]]
    assert pa.slice_timeout("pdg", 10**6, 10**5) == cv.SLICE_MAX_S
    assert pa.slice_timeout("gbdt", 100, 10) < 400
    pinned = pa.encoder_config({})
    assert pinned["checkpoint"] == pa.CODERANK and pinned["revision"] == pa.CODERANK_REVISION
    assert pinned["license"] == "mit" and pinned["pooling"] == "cls"
    assert pinned["pip"] == ["einops==0.8.1"] and pinned["trust_remote_code"] is True
    rev = "0123456789abcdef0123456789abcdef01234567"
    coderank = pa.encoder_config(dict(SCI_CODERANK_REVISION=rev))
    assert coderank["checkpoint"] == pa.CODERANK and coderank["revision"] == rev
    assert pa.encoder_config(dict(SCI_CODERANK_REVISION="off")) == cv.ENCODER
    with pytest.raises(ValueError, match="revision"):
        pa.encoder_config(dict(SCI_CODERANK_REVISION="main"))


def test_declared_preflight():
    assert pa.declared_preflight(ENV, lambda: []) == (30.0, cv.RATE, 0, 0.0)
    with pytest.raises(ValueError, match="declared"):
        pa.declared_preflight({}, lambda: [])
    with pytest.raises(ValueError, match="Spend limit"):
        pa.declared_preflight(dict(ENV, SCI_MODAL_SPEND_LIMIT_USD="5"), lambda: [])
    apps = [
        dict(Description="sci-w4b-1", State="ephemeral"),
        dict(Description="x", State="deployed"),
    ]
    assert pa.declared_preflight(ENV, lambda: apps)[2] == 1


def perf_meta(i, **change):
    return (
        dict(
            id=f"r{i}",
            component=f"c{i}",
            error=None,
            classes=[i % 7, (i + 3) % 7],
            targets=[float(i % 13) + i / 1000, float(i % 11) + i / 1000, 2.0, 0.0, 0.0],
            optimal=False,
            actionable=False,
            uncertain=False,
            opaque=[False, False],
            applicable=True,
            gold_ids=[],
            offset=0,
            fn="",
            text="",
            masked=False,
            rust_opaque=False,
            site_spans=[],
        )
        | change
    )


def write_pack(path, rows):
    """A packed perf split: meta, context and site rows (x | valid)."""
    path.mkdir(parents=True)
    n = 0
    with (
        gzip.open(path / "meta.jsonl.gz", "wt") as meta,
        open(path / "ctx.f32", "wb") as ctx,
        open(path / "sites.f32", "wb") as sites,
        gzip.open(path / "emb.jsonl.gz", "wt") as emb,  # no encoder window: block absent
    ):
        (path / "emb.f16").write_bytes(b"")
        for m, site_rows in rows:
            meta.write(json.dumps(dict(m, sites=[n, len(site_rows)])) + "\n")
            emb.write(json.dumps([None]) + "\n")
            pa._write_f32(ctx, [0.0] * 8 + [1.0] * 8)
            for row in site_rows:
                pa._write_f32(sites, row)
            n += len(site_rows)
    return pa.Pack(path)


def hotspot_weights():
    """site.onnx whose hotspot_logit is relu(amplified_ops) of the site."""
    w = ex.default_weights()
    w["site_weight"] = [0.0] * 64 * 64
    w["site_weight"][abi.NAMES["site"].index("amplified_ops")] = 1.0  # hidden[0]
    w["site_bias"] = [0.0] * 64
    w["hotspot_weight"] = [1.0] + [0.0] * 63
    w["hotspot_bias"] = [0.0]
    return w


def site(ops):
    x = [0.0] * 32
    x[abi.NAMES["site"].index("amplified_ops")] = ops
    return x + [1.0] * 32


def test_top1_follows_site_onnx_ranking(tmp_path):
    spans = [[100, 110, "f1.i1"], [120, 135, "f1.i2"], [140, 150, "f1.i3"]]
    gold = ["loop:118-140"]  # the statement holding the second site
    m = perf_meta(0, actionable=True, gold_ids=gold, site_spans=spans)
    pack = write_pack(tmp_path / "ok", [(m, [site(1.0), site(5.0), site(2.0)])])
    w = hotspot_weights()
    out = pa.perf_outputs(pack, w)
    assert out[0]["hotspot"] == pytest.approx([1.0, 5.0, 2.0])
    preds = pa.student_perf_preds(pack, out)
    assert preds[0]["hotspot"] == [120, 135]
    assert cv.METRICS["top1"](pa.perf_rows(pack, preds)) == 1.0
    route = template()["routes"]["structural-fp32"]
    metrics, support = pa.cost_metrics(pack, out, route)
    assert metrics["top1"] == 1.0 and support["top1"] == 1
    # The same ranking against a gold on the first site is a miss.
    other = write_pack(
        tmp_path / "miss", [(dict(m, gold_ids=["loop:98-112"]), [site(1.0), site(5.0), site(2.0)])]
    )
    out = pa.perf_outputs(other, w)
    assert pa.cost_metrics(other, out, route)[0]["top1"] == 0.0
    assert pa.hotspot_id([120, 135], gold) == gold[0] and pa.hotspot_id([100, 160], gold) == "miss"


def clean_cost_set(right=True, opaque_mode="masked"):
    """1150 perf rows a perfect, calibrated student would produce: 1100 optimal rows
    never alerted, 40 actionable rows with their hotspot ranked first, 10 opaque rows.

    ``opaque_mode``: ``masked`` (runtime opaque_dominant, no output), ``uncertain``
    (scored, uncertain head raised) or ``missed`` (scored and confident: no abstention)."""
    meta, outputs = [], []
    for i in range(1150):
        kind = "optimal" if i < 1100 else "action" if i < 1140 else "opaque"
        spans = [[10 * i, 10 * i + 5, f"f1.i{i}a"], [10 * i + 5, 10 * i + 9, f"f1.i{i}b"]]
        m = perf_meta(
            i,
            optimal=kind == "optimal",
            actionable=kind == "action",
            opaque=[kind == "opaque", False],
            rust_opaque=kind == "optimal" and i % 50 == 0,
            gold_ids=[f"loop:{10 * i + 5}-{10 * i + 9}"] if kind == "action" else [],
            site_spans=spans,
        )
        if kind == "action":
            m["targets"][3:] = [1.0, 0.5]  # log cpu / peak ratios of the alternative
        meta.append(m)
        if kind == "opaque" and opaque_mode == "masked" or m["rust_opaque"]:
            meta.append(dict(meta.pop(), masked=True))
            outputs.append(None)
            continue
        classes = [0.0] * 14
        classes[m["classes"][0]] = classes[7 + m["classes"][1]] = 10.0
        outputs.append(
            dict(
                classes=classes,
                quantiles=[v for t in m["targets"] for v in (t, -3.0, -3.0)],
                flags=[-10.0, 10.0 if kind == "opaque" and opaque_mode == "uncertain" else -10.0],
                action_logit=[10.0 if kind == "action" else -10.0],
                hotspot=[0.0, 3.0] if right else [3.0, 0.0],
            )
        )
    return SimpleNamespace(meta=meta), outputs


def test_cost_audit_gate_can_pass():
    tpl = template()
    route = tpl["routes"]["structural-fp32"]
    for right in (True, False):
        pack, outputs = clean_cost_set(right)
        cost, support = pa.cost_metrics(pack, outputs, route)
        assert cost["top1"] == (1.0 if right else 0.0) and support["top1"] == 40
        assert cost["n_optimal"] == cal.N_OPTIMAL_MIN and cost["fp_optimal"] == 0
        base = passing_metrics()
        metrics = dict(base, **cost, support=dict(base["support"], **support))
        abi.dumps(metrics)
        audit = cal.evaluate_audit_and_build_calibration(tpl, metrics)
        (result,) = audit["routes"].values()
        assert result["audit"]["cost_gates_passed"] is right, cost
        assert result["audit_passed"] is right


def test_opaque_abstention_is_served_not_ground_truth():
    """Ground-truth opacity never masks a prediction: only the runtime opaque_dominant
    (masked rows) or the calibrated uncertain head count as an abstention."""
    route = template()["routes"]["structural-fp32"]
    for mode, expected in (("masked", 1.0), ("uncertain", 1.0), ("missed", 0.0)):
        pack, outputs = clean_cost_set(True, opaque_mode=mode)
        cost, support = pa.cost_metrics(pack, outputs, route)
        assert support["opaque_abstention"] == 10
        assert cost["opaque_abstention"] == expected, mode
        assert cost["rust_opaque_abstention"] == 1.0
