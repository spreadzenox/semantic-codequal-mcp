import random
from types import SimpleNamespace

import pytest

from sci_ml_jobs_v2 import campaign_v2 as cv
from sci_ml_jobs_v2 import rust_bridge as rb
from sci_ml_jobs_v2.bootstrap_counts import samples


def test_whole_module_region():
    data = '"""é"""\nimport os\ndef solve(x):\n    return x + 1\n\n'.encode()
    full = dict(start_byte=0, end_byte=len(data))
    store = SimpleNamespace(get=lambda _: data)
    for extra in ({}, dict(function=full)):
        coords, code, offsets = rb._side(store, dict(blob="abc", region=full, **extra))
        assert coords == ("abc", data.index(b"def"), len(data) - 2)
        assert code == "def solve(x):\n    return x + 1"
        assert offsets == (0, len(code.encode()))
    with pytest.raises(rb.BridgeError):
        two = data + b"def g(): pass\n"
        rb.enclosing_function(two, 0, len(two))


def test_component_counts_match_resampling():
    groups = []
    for i in range(110):
        rows = []
        for j in range(2):
            rows.append(
                dict(
                    y=i % 2,
                    alert=bool((i + j) % 3),
                    label="A" if i % 2 else "D",
                    clone_type=i % 4 + 1,
                    span_tp=i % 2,
                    span_fp=j,
                    span_fn=i % 3,
                    factorable=i % 2,
                    factor_alert=j,
                    action_y=i % 2,
                    action_alert=j,
                    cpu=(i % 7, (i + j) % 7),
                    peak=(i % 7, None if i % 2 else i % 7),
                )
            )
        groups.append([rows] * (1 + i % 3))
    for key in (
        "macro_f1",
        "cpu_macro_f1",
        "peak_macro_f1",
        "strict_f1",
        "type34_f1",
        "factor_f1",
        "relaxed_f1",
        "span_f1",
        "action_f1",
    ):
        rng = random.Random(42)
        expected = []
        for _ in range(25):
            draw = rng.choices(groups, k=len(groups))
            x, y = [cv.METRICS[key]([pair[side] for g in draw for pair in g]) for side in range(2)]
            expected.append(y - x)
        draws = samples(groups, key, 25, 42)
        if draws is not None:
            assert draws == pytest.approx(expected)
        result = cv.paired_bootstrap(groups, key, n_boot=25)
        assert result["lower"] == pytest.approx(min(expected))
        assert result["upper"] == pytest.approx(max(expected))
        assert result["p"] == pytest.approx((1 + sum(d <= 0 for d in expected)) / 26)


def test_structural_blast_uses_alignment_not_maxsim(tmp_path):
    from sci_ml_jobs_v2 import prod_adapters as pa

    a = pa.ProdAdapters()
    x = [0.0] * 328
    x[266:268] = [0.5, 1.0]
    pack = SimpleNamespace(meta=[{"blast": None, "y": 1}], dup=lambda i: (x, [1] * 328))
    a.pack = lambda *args: pack
    a.features = lambda ctx: {"pair": {"mean": [0.0] * 328, "std": [1.0] * 328}}
    fit = a.fit_b0(None, tmp_path / "baseline.json.gz")
    assert fit["kind"] == "blast_coverage_hmean"
    assert fit["threshold"] == pytest.approx(2 / 3)
    assert a.load(fit)["tune"][0]["p"] == pytest.approx(2 / 3)
