import hashlib
import json
import math
import sys

import pytest

from sci_ml_jobs.manifest import sha256_file
from sci_ml_jobs_v2 import abi_v2 as abi
from sci_ml_jobs_v2 import ablation_v2 as abl
from sci_ml_jobs_v2 import calibration_v2 as cal
from sci_ml_jobs_v2 import cli
from sci_ml_jobs_v2 import export_onnx_v2 as ex
from sci_ml_jobs_v2 import modal_v2 as jobs
from sci_ml_jobs_v2 import models_v2 as models

SHA = "a" * 64


def template():
    binary = dict(
        temperature=1,
        temperature_f=1,
        tau=0.8,
        max_f=0.25,
        q_r0_r3=[1, 0.5, 0.3, 0.2],
        n_r0_r3=[0, 19, 19, 19],
    )
    route = dict(
        pair=binary,
        span=binary,
        factor_temperature=1,
        factor_tau=0.5,
        class_temperature=[1, 1],
        flag_temperature=[1, 1],
        action_temperature=1,
        action_tau=0.9,
        max_optimal=0.05,
        max_uncertain=0.1,
        q_cost=[0.2] * 5,
        n_cost=[9] * 5,
    )
    return dict(
        abi=2,
        opset=17,
        normalizer_version="2",
        blast_version=2,
        cost_catalog="v2",
        encoder_sha256=None,
        tokenizer_sha256=None,
        features_sha256=SHA,
        split_sha256=SHA,
        alpha_pair=0.05,
        alpha_cost=0.10,
        routes={"structural-fp32": route},
    )


def metrics():
    m = cal.DUP_MIN | cal.DUP_MAX | cal.COST_MIN | dict.fromkeys(cal.ERROR_KEYS, 0)
    return dict(
        m,
        support=dict.fromkeys(m, 250),
        n_optimal=cal.N_OPTIMAL_MIN,
        fp_optimal=5,
        n_calib_cost_components=9,
        exchangeable=True,
        drift_free=True,
        # Deterministic baseline (B0 / P0) on the same split, below the served hybrid.
        baseline={k: 0.3 for names in cal.VERSUS.values() for k in names},
    )


def test_features():
    rows = [[0, 1, None, 3, 0.2, 0.3, 1, 1], [3, 1, None, 3, 0.2, 0.3, 1, 1]]
    f = abi.build_features(SHA, SHA, dict(context=rows))
    assert f["dimensions"] == dict(
        embedding=768,
        projected=128,
        pair=328,
        modalities=8,
        span=16,
        site=32,
        hidden=64,
        pooled=256,
        context=8,
        classes=7,
        targets=5,
        flags=2,
    )
    for key in abi.NAMES:
        assert len(set(f[key]["names"])) == f["dimensions"][key]
    assert f["version"] == "F2/2" and f["flag_order"] == ["optimal", "uncertain"]
    assert [
        f["pair"]["names"][i] for i in [0, 127, 128, 255, 256, 263, 264, 279, 280, 303, 304, 327]
    ] == [
        "absdiff_0",
        "absdiff_127",
        "product_0",
        "product_127",
        "r_a",
        "reciprocal",
        "score",
        "truncated",
        "signature_jaccard",
        "exits_cov_b",
        "a_dispatch_resolved",
        "b_effects_unevaluated",
    ]
    x, v = abi.normalize(f, "context", rows[0])
    assert v == [1, 1, 0, 1, 1, 1, 1, 1] and x == pytest.approx([-1, 0, 0, 0, 0, 0, 1, 1], abs=1e-6)
    assert abi.normalize(f, "context", rows[0], 0) == ([0] * 8, [0] * 8)
    assert f["context"]["mean"][0] == pytest.approx(math.log(2))
    assert f["context"]["std"][1:] == [1] * 7
    for bad in [dict(f, abi=1), dict(f, junk=True), dict(f, modalities=[])]:
        with pytest.raises(ValueError):
            abi.validate_features(bad)
    f["site"]["std"][0] = 0
    with pytest.raises(ValueError):
        abi.validate_features(f)
    with pytest.raises(ValueError):
        abi.loads('{"a":1,"a":2}')


def test_maxsim():
    a, b = [[1, 0], [1, 0], [0, 1]], [[1, 0]]
    assert abi.maxsim(a, b, [1, 1, 2]) == ([0.5, 1, 0.5, 1, 2 / 3, 0, 1, 0.5], [1] * 8)
    assert abi.maxsim(a, []) == ([0] * 8, [0] * 8)
    assert abi.maxsim(b, [[-1, 0]]) == ([0] * 8, [1] * 8)
    assert sum(w for _, w in models.windows(range(257), 128)) == 257


@pytest.fixture(scope="module")
def graphs():
    return ex.build_graphs(ex.default_weights())


def test_onnx(graphs):
    for name in ex.INPUTS:
        raw = graphs[name + ".onnx"]
        parsed = ex.pb.parse_onnx_model(raw)
        assert parsed["ir_version"] == 8 and parsed["opsets"] == [("", 17)]
        g = parsed["graph"]
        assert [i["name"] for i in g["inputs"]] == list(ex.INPUTS[name])
        assert [o["name"] for o in g["outputs"]] == list(ex.OUTPUTS[name])
        for node in g["nodes"]:
            assert node["op_type"] in {"Gemm", "Mul", "Add", "Concat", "Relu", "Reshape"}
            if node["op_type"] == "Gemm":
                assert node["attrs"] == ex.GEMM
        with pytest.raises(ValueError):
            ex.validate_graph(name, raw.replace(b"Gemm", b"Cast", 1))
        with pytest.raises(ValueError):
            ex.validate_graph(name, raw + b"\x08\x09")
    g = ex.validate_graph("cost", graphs["cost.onnx"])
    t = g["initializers"]["cost_flags_weight"]
    assert t["dims"] == (2, 264)
    x = dict(pooled=[0] * 256, context=[2] * 8, valid=[0] * 8)
    base = ex.execute(g, x)
    assert base == ex.execute(g, dict(x, context=[-2] * 8))
    x["pooled"][0] = 3
    for i in range(2):
        delta = ex.execute(g, x)["flags"][i] - base["flags"][i]
        assert delta == pytest.approx(t["values"][264 * i] * 3, abs=1e-6)
    weights = ex.default_weights()
    weights["cost_flags_weight"][264:520] = [0] * 256
    with pytest.raises(ValueError, match="degenerate"):
        ex.validate_graph("cost", ex.encode("cost", weights))


def test_manifest(tmp_path, graphs):
    for k, data in graphs.items():
        (tmp_path / k).write_bytes(data)
    f = abi.dumps(abi.build_features(SHA, SHA))
    (tmp_path / "features.json").write_bytes(f)
    c = cal.evaluate_audit_and_build_calibration(template(), metrics())
    c["features_sha256"] = hashlib.sha256(f).hexdigest()
    (tmp_path / "calibration.json").write_bytes(abi.dumps(c))
    manifest = abi.make_manifest(tmp_path, "student", "abc")
    assert len(manifest["files"]) == 7
    path = tmp_path / "manifest.json"
    path.write_bytes(abi.dumps(manifest))
    digest = sha256_file(path)
    assert abi.verify_bundle(tmp_path, digest) == manifest
    (tmp_path / "site.onnx").write_bytes(b"x")
    with pytest.raises(ValueError):
        abi.verify_bundle(tmp_path, digest)


@pytest.mark.parametrize(
    "k,n,value",
    [(0, 15, 0.181036), (0, 59, 0.049508), (5, 250, 0.041590), (6, 250, 0.046817), (1, 1, 1)],
)
def test_beta(k, n, value):
    assert cal.beta_inv_upper(k, n) == pytest.approx(value, abs=1e-6)


def test_conformal():
    policy = template()["routes"]["structural-fp32"]["pair"]
    assert cal.aggregate([], policy) == cal.Vote(0, 0.5, 1, frozenset((0, 1)), None)
    vote = cal.aggregate([(3, -4)], policy)
    assert vote.decision == 1
    assert cal.aggregate([(6, -4)], policy, vote).C == vote.C
    assert cal.aggregate([(3, -4), (-1, -1)], policy).decision is None
    rows = [(i, r, p) for i in range(19) for r, p in enumerate([0.5, 0.9, 0.5, 0.8])]
    result = cal.conformal_pair([*rows, (0, 3, 0.7)])
    assert result["q_r0_r3"] == pytest.approx([1, 0.5, 0.5, 0.3])
    assert result["n_r0_r3"] == [19] * 4
    q, n, s = cal.conformal_cost([(i, [(0, 0, 0)] * 5, [0, 0, 0, 0, 2]) for i in range(9)])
    assert q == pytest.approx([2 - math.log(2)] * 5) and n == [9] * 5 and s == 9
    assert cal.temperature([(1, 1)] * 3 + [(1, 0)]) == pytest.approx(1 / math.log(3))
    with pytest.raises(ValueError):
        cal.temperature([], split="test")


def test_audit():
    c = cal.evaluate_audit_and_build_calibration(template(), metrics())
    cal.validate_calibration(c)
    audit = c["routes"]["structural-fp32"]["audit"]
    assert audit["preregistered_gates_passed"] and audit["dup_gates_passed"]
    assert audit["versus_baseline"]["dup"]["strict_f1"] == [0.92, 0.3]
    assert audit["versus_baseline"]["cost"]["top1"] == [0.85, 0.3]
    with pytest.raises(ValueError):
        cal.validate_calibration(dict(c, opset=18))
    # The former absolute levels are reported and no longer close the route: the hybrid
    # still beats the deterministic baseline on every gate metric.
    for change in [
        dict(fp_optimal=23),
        dict(n_optimal=cal.N_OPTIMAL_MIN - 1),
        dict(span_f1=0.84),
        dict(opaque_abstention=0.94),
        dict(r3_r0=1),
        dict(exchangeable=False),
        dict(recall10=0.89),
        dict(coverage_pair=0.90, ece_pair=0.08),
    ]:
        kept = cal.evaluate_audit_and_build_calibration(template(), metrics() | change)
        route = kept["routes"]["structural-fp32"]
        assert route["audit_passed"] and not route["audit"]["preregistered_gates_passed"]
        cal.validate_calibration(kept)
    # A tie, a loss, an undefined or unsupported metric on either task closes it.
    base = metrics()["baseline"]
    for change in [
        dict(baseline=base | dict(strict_f1=0.92)),
        dict(baseline=base | dict(recall10=0.95)),
        dict(baseline=base | dict(top1=None)),
        dict(baseline=base | dict(action_f1=0.88)),
        dict(baseline={}),
        dict(support={}),
        dict(span_f1=0.2),
        dict(cpu_macro_f1=None),
    ]:
        bad = cal.evaluate_audit_and_build_calibration(template(), metrics() | change)
        assert not bad["routes"]["structural-fp32"]["audit_passed"]
        with pytest.raises(ValueError):
            cal.validate_calibration(bad)
    # A bundle cannot claim a pass that its recorded comparison contradicts.
    forged = cal.evaluate_audit_and_build_calibration(template(), metrics())
    forged["routes"]["structural-fp32"]["audit"]["versus_baseline"]["cost"]["top1"] = [0.3, 0.3]
    with pytest.raises(ValueError):
        cal.validate_calibration(forged)
    with pytest.raises(ValueError):
        cal.evaluate_audit_and_build_calibration(template(), metrics(), split="test")


def test_matching_metrics():
    b = (50, 60)
    pred = [((1, 11), b), ((0, 10), b)]
    gold = [((0, 10), b), ((2, 12), b)]
    assert abl.span_f1(pred, gold)["f1"] == 1
    assert abl.span_f1([(b, (0, 7))], gold[:1], True)["tp"] == 1
    assert abl.span_f1([(b, (0, 7))], gold[:1])["tp"] == 0
    assert abl.span_f1([(b, (0, 6))], gold[:1], True)["tp"] == 0
    assert abl.recall_at_10([([1], [1, 2]), ([], [])]) == dict(recall10=0.5, support=1, excluded=1)
    assert abl.macro_f1([(i, i) for i in range(7)])["macro_f1"] == 1
    assert abl.spearman([(1, 2), (1, 2), (4, 8)]) == pytest.approx(1)
    assert abl.action_scores([(True, True, False)])["fn"] == 1
    assert abl.ece([(1, 1), (0, 0)]) == 0


def test_keep_drop():
    rows = [("a", 0, 0.03)] * 20 + [("b", 0, 0.04)]
    stats = abl.bootstrap(rows)
    assert stats["components"] == 2 and stats["lower"] == pytest.approx(0.03)
    assert abl.holm({"a": 0.03, "b": 0.04}) == {"a": 0.06, "b": 0.06}
    t = dict(
        family="gbdt", safe=True, budget_ok=True, pre_selection=True, stats={"strict_f1": stats}
    )
    assert abl.keep_drop(dict(a=t, b=dict(t, safe=False))) == dict(a="Keep", b="Drop")
    # A student is tried against the deterministic baseline: kept when it beats it on
    # every endpoint, dropped on a single tie or loss.
    student = dict(
        t,
        family="student_perf",
        stats=dict.fromkeys(
            abl.STUDENT["student_perf"],
            abl.bootstrap([("a", 0.2, 0.9), ("b", 0.3, 0.95)]),
        ),
    )
    assert abl.keep_drop(dict(x=student))["x"] == "Keep"
    student["stats"]["top1"] = dict(stats, lower=0.0)
    assert abl.keep_drop(dict(x=student))["x"] == "Drop"
    del student["stats"]["top1"]
    assert abl.keep_drop(dict(x=student))["x"] == "Drop"


def test_stream(tmp_path):
    import pyarrow as pa
    import pyarrow.parquet as pq

    path = tmp_path / "dup_v2" / "train"
    path.mkdir(parents=True)
    pq.write_table(pa.table(dict(id=["a"], split=["train"])), path / "shard-00000.parquet")
    assert next(jobs.stream(tmp_path, "dup_v2", "dup", "train", ["id"])).to_pydict() == {
        "id": ["a"]
    }
    for stage in jobs.STAGES:
        with pytest.raises(ValueError):
            next(jobs.stream(tmp_path, "perf_v2", stage, "test"))


def test_plan(capsys, monkeypatch):
    monkeypatch.setitem(sys.modules, "modal", None)
    assert cli.main(["train-all", "--dry-run"]) == 0
    p = json.loads(capsys.readouterr().out)
    assert p["modal_calls"] == p["spent_usd"] == 0
    assert p["pilot_ceiling_usd"] < 1 and p["cap_usd"] == 24
    assert [s["stage"] for s in p["stages"]] == list(jobs.STAGES)
    assert sum(jobs.slices("pilot")) == 2400
    assert max(t for s in p["stages"] for t in s["timeouts"]) <= 1200
    assert all("test" not in s["splits"] for s in p["stages"][:-1])


def pilot_data():
    stages = jobs.SECONDS.keys() - {"pilot"}
    return dict(
        samples=[(k, "short", 100, 1) for k in ("tokens", "nodes", "pairs")],
        fp32=[[1.0, 0.0]] * 128,
        fp16=[[1.0, 0.0]] * 128,
        peak_bytes=1000,
        work={k: [("pairs", "short", 100, 2)] for k in stages},
        fixed=dict.fromkeys(stages, 1),
    )


def test_pilot_campaign(tmp_path):
    from types import SimpleNamespace

    calls = []

    def invoke(job_id, seconds, worker, payload):
        calls.append((payload, seconds))
        return dict(finished=len(calls) > 1, measurements=pilot_data())

    recipe = SimpleNamespace(
        prepare=lambda stage, *_: stage, worker=None, preflight=lambda: (25, jobs.RATE, 0, 0.1)
    )
    result = jobs.campaign(tmp_path, tmp_path / "ledger", recipe, invoke=invoke, until="pilot")
    assert calls == [("pilot", 1200), ("pilot", 1200)]
    assert result["ledger"]["spent_usd"] + result["overhead_ceiling"] < 1
    assert result["pilot"]["t_prevu"]["embed"] == 3.5
    recipe.preflight = lambda: (25, jobs.RATE, 1, 0)
    with pytest.raises(ValueError, match="billing"):
        jobs.campaign(tmp_path, tmp_path / "other", recipe, invoke=invoke)
    assert len(calls) == 2
    with pytest.raises(ValueError, match="parity"):
        jobs.pilot_summary(**(pilot_data() | dict(fp16=[[0.0, 1.0]] * 128)))
    with pytest.raises(ValueError, match="pilot"):
        jobs.pilot_summary(**(pilot_data() | dict(peak_bytes=21 * 2**30)))


def test_remote_cleanup(monkeypatch):
    from types import SimpleNamespace

    deleted = []

    def fail(**opts):
        assert opts["max_containers"] == 1 and opts["retries"] == 0 and opts["gpu"] == "L4"
        raise RuntimeError("interrupted")

    image = SimpleNamespace(
        apt_install=lambda *_: image,
        pip_install=lambda *_: image,
        add_local_python_source=lambda *_: image,
    )
    fake = SimpleNamespace(
        App=lambda _: SimpleNamespace(function=fail),
        Image=SimpleNamespace(debian_slim=lambda **_: image),
        Volume=SimpleNamespace(from_name=lambda *_a, **_k: object()),
    )
    monkeypatch.setitem(sys.modules, "modal", fake)
    monkeypatch.setattr(jobs, "cleanup_temporary_volume", deleted.append)
    with pytest.raises(RuntimeError, match="interrupted"):
        jobs.invoke_modal("abc", 1200, None, None)
    assert deleted == [jobs.volume_name_for_job("abc")]


def test_policy_and_pool():
    r = template()["routes"]["structural-fp32"]
    args = (r, [-6, -6], 6, [(2, 0, 0)] * 5)
    assert cal.action_allowed(*args, applicable=True, opaque=False)[0]
    assert not cal.action_allowed(*args, applicable=True, opaque=True)[0]
    assert not cal.action_allowed(*args, applicable=True, opaque=False, previous=[(-1, 1)] * 5)[0]
    assert abi.pool([], []) == ([0.0] * 256, [0, 0])
    assert abi.pool([[1] * 64, [3] * 64], [])[0] == [2] * 64 + [3] * 64 + [0] * 128


def test_out_of_fold():
    groups = [1, 1, 2, 2, 3]

    def fit(train, held):
        assert not {groups[i] for i in train}.intersection(groups[i] for i in held)
        return held

    assert models.out_of_fold(groups, fit, 3) == list(range(5))


def test_campaign_frozen(tmp_path, monkeypatch):
    from types import SimpleNamespace

    # Exercise publication with a small parity batch (production always uses >= 1000).
    real = ex.build_graphs
    monkeypatch.setattr(
        ex, "build_graphs", lambda weights, examples, n: real(weights, examples, n=1)
    )
    cfg = template()
    f = abi.build_features(SHA, SHA)
    cfg["features_sha256"] = hashlib.sha256(abi.dumps(f)).hexdigest()

    def local(stage, scan, state):
        if stage == "export":
            return dict(
                destination=tmp_path / "student",
                weights=ex.default_weights(),
                features=f,
                calibration=cfg,
                model_name="student",
                git_commit="abc",
                examples={k: list(ex.vectors(k)) for k in ex.INPUTS},
            )
        if stage == "evaluate-test":
            assert abi.verify_bundle(*state["audit"])["abi"] == 2
            # On test the hybrid ties the deterministic baseline on one metric.
            return metrics() | dict(baseline=metrics()["baseline"] | dict(top1=0.85))
        return metrics()

    recipe = SimpleNamespace(
        prepare=lambda stage, *_: stage,
        worker=None,
        preflight=lambda: (25, jobs.RATE, 0, 0.01),
        local=local,
    )

    def invoke(job_id, seconds, worker, payload):
        return dict(finished=True, measurements=pilot_data())

    db = tmp_path / "ledger"
    result = jobs.campaign(tmp_path, db, recipe, invoke=invoke)
    assert result["test"]["passed"] is False
    assert result["completed"] == jobs.STAGES
    with pytest.raises(ValueError, match="already evaluated"):
        jobs.campaign(tmp_path, db, recipe, invoke=invoke)


def test_reference_runtime(graphs):
    """Use ONNX ReferenceEvaluator in the optional export image, scalar fallback offline."""
    try:
        import numpy as np
        import onnx
        from onnx.reference import ReferenceEvaluator
    except ImportError:
        onnx = None
    weights = ex.default_weights()
    for name in ex.INPUTS:
        raw = graphs[name + ".onnx"]
        assert raw == ex.encode(name, weights)
        row = next(ex.vectors(name))
        expected = ex.reference(name, weights, row)
        if onnx:
            evaluator = ReferenceEvaluator(onnx.load_from_string(raw))
            inputs = {k: np.asarray([v], dtype=np.float32) for k, v in row.items()}
            outputs = evaluator.run(None, inputs)
            for key, out in zip(expected, outputs, strict=True):
                assert out.shape == ex.OUTPUTS[name][key]
                np.testing.assert_allclose(out.ravel(), expected[key], atol=1e-5, rtol=1e-4)
        else:
            out = ex.execute(ex.validate_graph(name, raw), row)
            for key, y in expected.items():
                assert out[key] == pytest.approx(y, abs=1e-5, rel=1e-4)


def test_perf_decisions_and_report(tmp_path):
    def trial(family, metric=None, **extra):
        stats = {metric: dict(lower=0.01, gain=0.02, p=0.001)} if metric else {}
        return dict(
            family=family, stats=stats, safe=True, budget_ok=True, pre_selection=True, **extra
        )

    trials = dict(
        p0=trial("P0"),
        p1=trial("P1", "macro_f1"),
        p2=trial("P2", "top1"),
        p3=trial("P3", "action_f1", precision=0.95, optimal_fpr=0.021),
        p4=trial("P4", "recall", fixed_precision=True),
    )
    result = abl.report(tmp_path, {}, trials)
    assert result["decisions"] == dict(p0="Keep", p1="Keep", p2="Keep", p3="Drop", p4="Keep")
    assert json.loads((tmp_path / "report.json").read_text()) == result
    assert "| p3 | Drop |" in (tmp_path / "report.md").read_text()
