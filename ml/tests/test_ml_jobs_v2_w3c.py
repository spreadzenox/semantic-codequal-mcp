"""W3C offline tests: Rust bridge, resumable Wave 4B campaign, OSS validator. $0, no network."""

import hashlib
import json
import socket
import sqlite3
import subprocess
import sys
from collections import Counter

import pytest
import zstandard
from test_ml_jobs_v2 import SHA, metrics

from sci_ml_jobs.budget import BudgetRegistry
from sci_ml_jobs_v2 import abi_v2 as abi
from sci_ml_jobs_v2 import campaign_v2 as cv
from sci_ml_jobs_v2 import cli
from sci_ml_jobs_v2 import export_onnx_v2 as ex
from sci_ml_jobs_v2 import oss_validate_v2 as oss
from sci_ml_jobs_v2 import rust_bridge as rb

SIZES = dict(train=20, tune=70, calib_temp=10, calib_conformal=30, audit=10, test=10)
REMOVED = {3: [], 2: ["types_annotations"], 1: ["types_annotations", "appels_builtins_dynamiques"]}
REMOVED[0] = REMOVED[1] + ["imports_noms_dynamiques"]


@pytest.fixture(autouse=True)
def offline(monkeypatch):
    def refuse(*_a, **_k):
        raise AssertionError("network access")

    monkeypatch.setattr(socket.socket, "connect", refuse)
    monkeypatch.setitem(sys.modules, "modal", None)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def script(path, body):
    path.write_text(f"#!{sys.executable}\n" + body)
    path.chmod(0o755)
    return path


FAKE_EXTRACTOR = """
import json, sys
for line in sys.stdin:
    req = json.loads(line)
    assert set(req) == {"source", "functions", "spans"}, req
    if "BOOM" in req["source"]:
        sys.exit(1)
    lo, hi = req["spans"][0]
    assert 0 <= lo < hi <= len(req["source"].encode())
    pair = [None if i % 3 == 0 else 0.5 for i in range(328)]
    src = req["source"].encode()
    def at(i, a, b):
        return dict(site_id=f"f1.i{i}", start_byte=a, end_byte=b, call_path_key="",
                    start_line=src[:a].count(b"\\n") + 1,
                    end_line=src[:max(a, b - 1)].count(b"\\n") + 1)
    out = dict(abi=2, version="F2/2", reversed=False, pair=pair, modalities=[1.0] * 8,
               span=[2.0] * 16, site=[[1.0] * 32, [None] * 32],
               context=[None, None, None, 2.0, None, 0.5, 0.0, 1.0],
               site_spans=[at(0, lo, hi), at(1, lo, lo + 1)])
    print(json.dumps(out), flush=True)
"""


def view(r):
    return dict(
        r=r,
        removed=REMOVED[r],
        left_facts=SHA,
        right_facts=SHA,
        features=SHA,
        valid=SHA,
        modalities=SHA,
        proof_ids=[],
        critical_missing=r == 0,
        quality_counts=[[[0] * 4] * 3] * 2,
        denominators=[[1] * 3] * 2,
    )


def source(tag, i):
    body = "BOOM" if tag == "dup-train-3" else f"v * {i}"
    return (
        f"import os\n\n\n@staticmethod\ndef f_{i}(x):\n    total = 0\n"
        f"    for v in x:\n        total += {body}\n    return total\n"
    ).encode()


def make_data(root, sizes=SIZES, extra=None):
    """sci_data_v2 layout: index.sqlite, blobs/packs, {dup_v2,perf_v2}/<split>/shard-*.parquet.

    ``extra(dataset, split, i, row)`` may return more label fields for a row."""
    import pyarrow as pa
    import pyarrow.parquet as pq

    root.mkdir(parents=True, exist_ok=True)
    blobs = {}

    def side(tag, i):
        data = source(tag, i)
        blobs[sha(data)] = data
        start = data.index(b"@staticmethod")
        lo = data.index(b"    total = 0")
        span = dict(start_byte=start, end_byte=len(data) - 1)
        return dict(
            repo=f"r/{tag}",
            blob=sha(data),
            function=span,
            region=dict(start_byte=lo, end_byte=len(data) - 1),
        )

    for dataset in ("dup_v2", "perf_v2"):
        shards = []
        n = 0
        for split, count in sizes.items():
            rows = []
            for i in range(count):
                n += 1
                tag = f"{dataset[:3]}-{split}-{i}"
                comp = sha(tag.encode())
                if dataset == "dup_v2":
                    y = i % 2 == 0
                    row = dict(
                        schema="dup_v2/1",
                        id=sha(b"id" + tag.encode()),
                        component=comp,
                        split=split,
                        task="function",
                        label="A" if y else "D",
                        clone_type=3 + i % 2,
                        relation="inter_file",
                        left=side(tag, n),
                        right=side(tag + "r", n + 1000),
                        views=[view(r) for r in (3, 2, 1, 0)],
                    )
                else:
                    s = side(tag, n + 5000)
                    row = dict(
                        schema="perf_v2/1",
                        id=sha(b"id" + tag.encode()),
                        component=comp,
                        split=split,
                        blob=s["blob"],
                        region=s["region"],
                        opaque=[i % 5 == 4, False],
                        optimal=None if i % 5 == 4 else False,
                        actionable=None,
                        uncertain=i % 5 == 4,
                    )
                if extra:
                    row |= extra(dataset, split, i, row)
                rows.append(row)
            folder = root / dataset / split
            folder.mkdir(parents=True)
            path = folder / "shard-00000.parquet"
            table = pa.table(
                dict(
                    id=[r["id"] for r in rows],
                    component=[r["component"] for r in rows],
                    split=[split] * len(rows),
                    payload=[json.dumps(r, sort_keys=True, separators=(",", ":")) for r in rows],
                )
            )
            pq.write_table(table, path, compression="zstd")
            shards.append(
                dict(
                    path=f"{dataset}/{split}/{path.name}",
                    split=split,
                    example_count=len(rows),
                    raw_bytes=table.nbytes,
                    sha256=sha(path.read_bytes()),
                )
            )
        manifest = dict(
            dataset=dataset,
            shards=shards,
            leakage=dict(ok=True, quarantined=0, shared_component_registry=True),
        )
        body = json.dumps(manifest, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
        manifest["manifest_sha256"] = sha(body.encode())
        (root / dataset / "manifest.json").write_text(json.dumps(manifest, indent=2))
    (root / "blobs/packs").mkdir(parents=True)
    pack = root / "blobs/packs/pack-00000.zst"
    with pack.open("wb") as fh, zstandard.ZstdCompressor().stream_writer(fh) as w:
        for key in sorted(blobs):
            w.write(f"{key} {len(blobs[key])}\n".encode() + blobs[key])
    db = sqlite3.connect(root / "index.sqlite")
    db.execute("create table blobs(sha text primary key, pack text, logical_bytes integer)")
    db.executemany(
        "insert into blobs values (?, ?, ?)",
        [(k, "blobs/packs/pack-00000.zst", len(v)) for k, v in blobs.items()],
    )
    db.commit()
    db.close()
    report = root / "verify.json"
    report.write_text(
        json.dumps(
            dict(
                verify_zero_leakage=True,
                quarantined=0,
                f_labeled_negative=0,
                production_audit_gate=dict(distinct_audit_sources=250, distinct_test_sources=251),
            )
        )
    )
    return report


# ---- rust_bridge ------------------------------------------------------------------


def rust_row(**change):
    row = dict(
        abi=2,
        version="F2/2",
        reversed=False,
        pair=[0.5] * 328,
        modalities=[1] * 8,
        span=[1.0] * 16,
        site=[[1.0] * 32],
        context=[1.0] * 8,
        site_spans=[SITE_SPAN],
    )
    return json.dumps(row | change)


SITE_SPAN = dict(
    site_id="f1.i4", start_byte=3, end_byte=9, start_line=1, end_line=2, call_path_key="1:2"
)


def test_bridge_parse_and_masks():
    row = rb.parse_line(rust_row())
    for bad in [
        dict(pair=[0.5] * 327),
        dict(abi=1),
        dict(modalities=[2] * 8),
        dict(site=[[1.0] * 31]),
        dict(extra=1),
        dict(site_spans=[]),
        dict(site_spans=[dict(SITE_SPAN, start_byte=10)]),
        dict(site_spans=[dict(SITE_SPAN, end_line=0)]),
        dict(site_spans=[{k: v for k, v in SITE_SPAN.items() if k != "call_path_key"}]),
        dict(site=[[1.0] * 32] * 2, site_spans=[SITE_SPAN] * 2),
    ]:
        with pytest.raises(ValueError):
            rb.parse_line(rust_row(**bad))
    with pytest.raises(ValueError):
        rb.parse_line(rust_row().replace("0.5", "NaN", 1))
    r3 = rb.dup_view(row, view(3))
    assert r3["pair"] == [0.5] * 328 and r3["pair_valid"] == [1] * 328 and not r3["masked"]
    r2 = rb.dup_view(row, view(2))
    types = [i for i, k in enumerate(abi.NAMES["pair"]) if "types" in k]
    assert len(types) == 11 and all(r2["pair_valid"][i] == 0 for i in types)
    assert r2["modalities"][abi.ORDERS["modalities"].index("types")] == 0
    r1 = rb.dup_view(row, view(1))
    assert r1["span_valid"][8:10] == [0, 0] and r1["modalities"][7] == 0
    assert sum(r1["pair_valid"]) == 328 - 11 - 8 - 3 - 8
    for masked in [view(0), dict(view(2), critical_missing=True), dict(view(3), removed=["?"])]:
        out = rb.dup_view(row, masked)
        assert out["masked"] and out["modalities"] == [0] * 8
        assert set(out["pair"]) == {0.0} and set(out["pair_valid"] + out["span_valid"]) == {0}
    opaque = rb.perf_record(row, [False, True])
    assert opaque["masked"] and opaque["site"] == [([0.0] * 32, [0] * 32)]
    assert opaque["context"] == ([0.0] * 8, [0] * 8)
    clear = rb.perf_record(row, [False, False])
    assert clear["context"] == ([1.0] * 8, [1] * 8)
    features = abi.build_features(SHA, SHA)
    x, valid = rb.encode("site", [None] * 16 + [3.0] * 10 + [1] * 6, features)
    assert valid == [0] * 16 + [1] * 16 and x[16] == 3.0
    assert x[18] == pytest.approx(abi.f32(1.3862943611))


def test_function_ids_and_graph():
    src = (
        "def a(x):\n    f = lambda y: y\n    return sum(i for i in x)\n\n"
        "@d(lambda: 1)\ndef b(): pass\n"
    )
    at = src.encode().index
    assert rb.function_ids(src, [0, at(b"@")]) == [1, 5]
    assert rb.function_ids(src, [0, at(b"def b")]) == [1, 5]
    with pytest.raises(rb.BridgeError):
        rb.function_ids(src, [3])
    with pytest.raises(rb.BridgeError):
        rb.function_ids("def (", [0])
    g = rb.perf_graph(
        [("1", "py.iter.next"), ("2", "py.call"), ("3", "py.literal.list"), ("4", "py.literal")],
        [
            ("1", "2", "data"),
            ("2", "1", "data"),
            ("1", "3", "data"),
            ("3", "4", "memory"),
            ("4", "9", "data"),
        ],
    )
    assert g["edges"] == dict(
        loop=[[1, 0]], call=[[0, 1]], allocation=[[0, 2]], alias=[[2, 3]], effect=[]
    )


def test_bridge_stream(tmp_path):
    make_data(tmp_path / "data")
    root = tmp_path / "data"
    fake = script(tmp_path / "extract", FAKE_EXTRACTOR)
    with rb.Extractor(fake) as extractor:
        batches = list(
            rb.stream_features(root, "dup_v2", "train", extractor=extractor, batch_size=8)
        )
        assert [len(b) for b in batches] == [8, 8, 4]
        rows = [r for b in batches for r in b]
        assert [v["r"] for v in rows[0]["views"]] == [3, 2, 1, 0]
        good = rows[0]["views"]
        assert good[0]["pair_valid"] == [int(i % 3 != 0) for i in range(328)]
        assert good[3]["masked"] and good[3]["pair_valid"] == [0] * 328
        boom = rows[3]
        assert boom["error"] and all(v["masked"] for v in boom["views"])
        assert not rows[4]["error"]  # the extractor restarts after a rejected row
        perf = [
            r for b in rb.stream_features(root, "perf_v2", "tune", extractor=extractor) for r in b
        ]
        assert [r["masked"] for r in perf[:5]] == [False] * 4 + [True]
        assert perf[0]["context"][1] == [0, 0, 0, 1, 0, 1, 1, 1]
        assert perf[4]["site"][0] == ([0.0] * 32, [0] * 32)
    store = rb.BlobStore(root)
    row = next(iter(rb.iter_rows(root, "perf_v2", "tune")))[0]
    raw, region = store.get(row["blob"]), row["region"]
    loop, one = perf[0]["site_spans"]  # moved from request bytes to blob bytes and lines
    assert (loop["start_byte"], loop["end_byte"]) == (region["start_byte"], region["end_byte"])
    assert loop["start_line"] == raw[: region["start_byte"]].count(b"\n") + 1
    assert one["end_byte"] == one["start_byte"] + 1 and one["site_id"] == "f1.i1"
    first = next(iter(rb.iter_rows(root, "perf_v2", "test")))[0]
    assert store.get(first["blob"]).startswith(b"import os")
    with pytest.raises(ValueError, match="missing blob"):
        store.get("b" * 64)
    store.close()
    shard = root / "perf_v2/test/shard-00000.parquet"
    shard.write_bytes(shard.read_bytes() + b"x")
    with pytest.raises(ValueError, match="shard digest"):
        next(rb.iter_rows(root, "perf_v2", "test"))


@pytest.mark.skipif(not (rb.ROOT / rb.EXTRACTORS[1]).exists(), reason="prebuilt example absent")
def test_bridge_real_binary(tmp_path):
    make_data(tmp_path / "data", dict(train=3))
    with rb.Extractor(rb.find_binary()) as extractor:
        rows = [
            r
            for b in rb.stream_features(tmp_path / "data", "dup_v2", "train", extractor=extractor)
            for r in b
        ]
        perf = [
            r
            for b in rb.stream_features(tmp_path / "data", "perf_v2", "train", extractor=extractor)
            for r in b
        ]
    assert not rows[0]["error"] and len(rows[0]["views"][0]["pair"]) == 328
    assert len(rows[0]["views"][0]["span"]) == 16 and rows[0]["views"][3]["masked"]
    assert all(len(x) == 32 for x, _ in perf[0]["site"]) and len(perf[0]["context"][0]) == 8
    # Real site spans: one per site row, inside the extracted function, in blob bytes.
    spans = perf[0]["site_spans"]
    assert spans and len(spans) == len(perf[0]["site"])
    raw = source("per-train-0", 5001)
    fn = raw.index(b"@staticmethod")
    assert all(fn <= s["start_byte"] <= s["end_byte"] <= len(raw) for s in spans)
    assert any(raw[s["start_byte"] : s["end_byte"]].startswith(b"total +=") for s in spans)


# ---- campaign_v2 ------------------------------------------------------------------

QUALITY = dict(
    B0=0.5,
    gbdt=1,
    biencoder=1,
    pdg=1,
    fusion=1,
    student_dup=1,
    P0=0.5,
    P1=1,
    P2=1,
    P3=1,
    student_perf=1,
)
GPU = {"biencoder", "pdg", "fusion", "student_dup", "P2", "P3", "student_perf"}


class Offline:
    """Deterministic adapters: B0/P0 at 50 %, every learned family perfect."""

    def __init__(self, fail=None, audit=None):
        self.calls = Counter()
        self.fail = fail
        self.audit = audit or {}
        self.features_seen = 0

    def preflight(self):
        return 30.0, cv.RATE, 0, 0.0

    def fit(self, task, family, seed, ctx):
        self.calls[family, seed] += 1
        if family == self.fail:
            self.fail = None
            raise RuntimeError("preempted")
        dataset = "dup_v2" if task == "dup" else "perf_v2"
        n = sum(map(len, ctx.rows(dataset, "train")))
        if family == "gbdt" and seed == 42:
            records = [r for b in ctx.features(dataset, "train") for r in b]
            assert all(r["views"][3]["masked"] for r in records)
            self.features_seen = len(records)
        if family in GPU:
            ctx.gpu(f"{family}-{seed}", 600, None, dict(n=n))
        return dict(
            n_train=n,
            safe=True,
            pre_selection=True,
            recall_delta=0.0,
            f1_delta=0.0,
            precision=0.97,
            optimal_fpr=0.01,
            fixed_precision=True,
            heads_p95_ms=12.0,
        )

    def predict(self, task, family, seed, fit, ctx, split):
        dataset = "dup_v2" if task == "dup" else "perf_v2"
        out = []
        for i, row in enumerate(r for b in ctx.rows(dataset, split) for r in b):
            ok = i % 10 < QUALITY[family] * 10
            base = dict(id=row["id"], component=row["component"])
            if task == "dup":
                y = row["label"] == "A"
                out.append(
                    base
                    | dict(
                        y=y,
                        alert=y if ok else not y,
                        label=row["label"],
                        clone_type=row["clone_type"],
                        boilerplate=i % 4 == 1,
                        factorable=y,
                        factor_alert=y if ok else not y,
                        recall10=1.0 if ok else 0.0,
                        span_tp=int(ok and y),
                        span_fp=int(not ok),
                        span_fn=int(not ok and y),
                        p=(0.9 if y else 0.1) if ok else 0.5,
                    )
                )
            else:
                cls, act = i % 7, i % 3 == 0
                wrong = (cls + 1) % 7
                out.append(
                    base
                    | dict(
                        cpu=(cls, cls if ok else wrong),
                        peak=(cls, cls if ok else wrong),
                        action_y=act,
                        action_alert=act if ok else not act,
                        hotspot="s1" if ok else "s2",
                        hotspot_gold=["s1"],
                    )
                )
        return out

    def candidate(self, ctx, decisions):
        assert decisions["student_dup"] == decisions["student_perf"] == "Keep"
        return dict(
            weights=ex.default_weights(),
            features=abi.build_features(SHA, SHA),
            examples={k: list(ex.vectors(k)) for k in ex.INPUTS},
            model_name="student-w4b",
            git_commit="w3c",
            thresholds=dict(
                pair_tau=0.8,
                pair_max_f=0.25,
                span_tau=0.8,
                span_max_f=0.25,
                factor_tau=0.5,
                action_tau=0.9,
                max_optimal=0.05,
                max_uncertain=0.1,
            ),
        )

    def calibration_samples(self, ctx, candidate, split):
        rows = [r for b in ctx.rows("dup_v2", split) for r in b]
        if split == "calib_temp":
            data = [(2.0, 1), (-2.0, 0), (1.0, 1), (-1.0, 0), (0.5, 0)] * (len(rows) // 5)
            keys = [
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
            ]
            return {k: data for k in keys}
        pair = [(r["component"], level, 0.9) for r in rows for level in range(4)]
        cost = [(r["component"], [(0.0, 0.0, 0.0)] * 5, [0.1] * 5) for r in rows]
        return dict(pair=pair, span=pair, cost=cost)

    def evaluate(self, ctx, candidate, split):
        assert sum(map(len, ctx.rows("perf_v2", split))) == SIZES[split]
        self.calls["evaluate", split] += 1
        return metrics() | (self.audit if split == "audit" else {})


class Volumes:
    def __init__(self):
        self.purged = []
        self.left = []

    def purge(self, job):
        self.purged.append(job)

    def list(self):
        return self.left


def fake_invoke(calls):
    def invoke(job_id, timeout, worker, payload):
        calls.append((payload["label"], timeout))
        assert 0 < timeout <= 1800
        if worker is cv.embed_worker:
            assert payload["checkpoint"] == "BAAI/bge-base-en-v1.5"
            windows = []
            for text_id, text in payload["texts"]:
                for i in range(0, len(text), 60):
                    key = sha(text[i : i + 60].encode())
                    windows.append((text_id, i // 60, key, 1.0, bytes([i % 256]) * 1536))
            return dict(windows=windows, finished=True)
        return dict(ok=True)

    return invoke


def make_campaign(tmp_path, adapters, calls, **kw):
    report = (
        make_data(tmp_path / "data")
        if not (tmp_path / "data").exists()
        else (tmp_path / "data/verify.json")
    )
    checker = script(
        tmp_path / "parity",
        """
import json, sys
from pathlib import Path
bundle, refs = Path(sys.argv[1]), json.loads(Path(sys.argv[2]).read_text())
assert (bundle / "manifest.json").is_file() and len(refs.pop("flags_weight")) == 528
Path(sys.argv[0]).with_suffix(".cases").write_text(json.dumps({k: len(v) for k, v in refs.items()}))
graphs = {k: dict(cases=len(v), max_abs=0.0, failures=0) for k, v in refs.items()}
sens = dict(checked=512, max_abs=0.0, failures=0, unchanged=0)
print(json.dumps(dict(ok=True, abi=2, graphs=graphs, sensitivity=sens)))
""",
    )
    return cv.Campaign(
        tmp_path / "data",
        tmp_path / "ckpt.sqlite",
        adapters=adapters,
        invoke=fake_invoke(calls),
        volumes=kw.pop("volumes", Volumes()),
        verify_report=report,
        output_model_dir=tmp_path / "models/v2_certified",
        report=tmp_path / "report.md",
        extractor=script(tmp_path / "extract", FAKE_EXTRACTOR),
        parity_checker=checker,
        **kw,
    )


PARITY_BIN = rb.ROOT / "target/release/examples/parity_check_v2"
V2_VALID = rb.ROOT / "fixtures/ml/v2_valid"


@pytest.mark.skipif(
    not PARITY_BIN.is_file(), reason="cargo build -p sci-ml --example parity_check_v2"
)
def test_parity_check_v2_real(tmp_path, monkeypatch):
    def check(refs):
        out = subprocess.run([PARITY_BIN, V2_VALID, refs], capture_output=True, text=True)
        return out.returncode, json.loads(out.stdout)

    code, report = check(V2_VALID / "reference_vectors.json")
    assert code == 0 and report["ok"] and report["abi"] == 2
    assert report["graphs"] == {
        n: dict(cases=200, failures=0, max_abs=report["graphs"][n]["max_abs"]) for n in ex.INPUTS
    }
    assert all(g["max_abs"] <= 1e-5 for g in report["graphs"].values())
    assert report["sensitivity"] == dict(report["sensitivity"], checked=512, failures=0)

    # Tampered outputs and tampered flag weights both fail closed with exit code 1.
    refs = json.loads((V2_VALID / "reference_vectors.json").read_text())
    refs["cost"][0][1][2][0] += 1e-3
    (tmp_path / "out.json").write_text(json.dumps(refs))
    code, report = check(tmp_path / "out.json")
    assert code == 1 and not report["ok"] and report["graphs"]["cost"]["failures"] == 1
    refs = json.loads((V2_VALID / "reference_vectors.json").read_text())
    refs["flags_weight"][7] += 1e-2
    (tmp_path / "flags.json").write_text(json.dumps(refs))
    code, report = check(tmp_path / "flags.json")
    assert code == 1 and report["sensitivity"]["failures"] == 1
    code, report = check(tmp_path / "missing.json")
    assert code == 1 and report["ok"] is False and report["error"]

    # campaign_v2 finds the release binary by default and its own reference vectors pass.
    monkeypatch.delenv("SCI_PARITY_CHECKER", raising=False)
    camp = cv.Campaign.__new__(cv.Campaign)
    camp.parity_checker = None
    camp.ckpt = type("Ckpt", (), dict(path=tmp_path / "ckpt.sqlite"))()
    assert str(camp.checker()) == str(PARITY_BIN)
    report = camp.parity(V2_VALID)
    assert report["ok"] and report["graphs"]["pair"]["cases"] == cv.PARITY_ROWS
    assert not list(tmp_path.glob("*.reference_vectors.json"))
    monkeypatch.setenv("SCI_PARITY_CHECKER", str(tmp_path / "nope"))
    with pytest.raises(ValueError, match="parity checker"):
        camp.checker()


@pytest.fixture
def small_export(monkeypatch):
    real = ex.build_graphs
    monkeypatch.setattr(ex, "build_graphs", lambda w, examples, n: real(w, examples, n=1))
    monkeypatch.setattr(cv, "PARITY_ROWS", 2)


def test_pilot_projection():
    plan = cv.Campaign.price(dict(tokens=3e9, pairs=1e6, nodes=1.28e8, samples=1e6))
    assert plan["t_prevu"] == pytest.approx(75510.55, abs=0.01)
    assert plan["total_usd"] == pytest.approx(22.87462, abs=1e-5)


def test_campaign_end_to_end(tmp_path, small_export):
    calls = []
    adapters = Offline(fail="P2")
    camp = make_campaign(tmp_path, adapters, calls)
    with pytest.raises(RuntimeError, match="preempted"):
        camp.run()
    done = [s for s in cv.STAGES if camp.ckpt.stage(s) is not None]
    assert done == ["inventory", "embed", "train_dup"]
    before = Counter(adapters.calls)
    camp.ckpt.close()

    camp = make_campaign(tmp_path, adapters, calls)
    result = camp.run()
    assert result["completed"] == list(cv.STAGES)
    # Resume: nothing finished is fitted twice, the failed family restarts once.
    assert all(adapters.calls[k] == n for k, n in before.items() if k[0] != "P2")
    assert adapters.calls["P2", 42] == 2 and adapters.calls["P1", 42] == 1
    assert adapters.features_seen == SIZES["train"]

    r = result["results"]
    inv = r["inventory"]
    assert inv["subsample"]["fraction"] == 1 and inv["plan"]["total_usd"] <= 23
    assert inv["gates"]["test_optimal_distinct_repos"] == 251
    assert inv["counts"]["dup_v2/test"] == SIZES["test"]
    assert r["embed"]["encoded_fraction"] == 1 and r["embed"]["cache_bytes"] > 0
    first = camp.embedding(camp.ckpt.db.execute("select key from inv_texts").fetchone()[0])
    assert first and len(first[0][0]) == 1536
    assert r["train_dup"]["decisions"] == dict(
        gbdt="Keep", biencoder="Drop", pdg="Drop", fusion="Drop", student_dup="Keep"
    )
    assert r["train_perf"]["decisions"] == dict(
        P0="Keep", P1="Keep", P2="Drop", P3="Drop", student_perf="Keep"
    )
    assert r["train_dup"]["teacher"] == "gbdt" and r["train_perf"]["teacher"] == "P1"
    gbdt = r["train_dup"]["trials"]["gbdt"]["stats"]["strict_f1"]
    assert gbdt["gain"] == pytest.approx(1 - 6 / 11) and gbdt["lower"] > 0 and gbdt["p"] < 0.01

    audit = r["calibrate_and_audit"]
    assert audit["audit_passed"] is True and audit["flags_sensitivity_peak"] < 1e-5
    bundle = tmp_path / "models/v2_certified"
    files = sorted(p.name for p in bundle.iterdir())
    assert files == sorted([*abi.FILES, "manifest.json"]) and len(audit["bundle"]["files"]) == 7
    digest = audit["bundle"]["manifest_sha256"]
    assert abi.verify_bundle(bundle, digest)["abi"] == 2
    route = abi.loads((bundle / "calibration.json").read_bytes())["routes"]["structural-fp32"]
    assert route["audit_passed"] and route["pair"]["n_r0_r3"] == [30] * 4

    test = r["evaluate_test"]
    assert test["passed"] is True and test["manifest_sha256"] == digest
    assert test["parity"]["ok"] and set(test["parity"]["graphs"]) == set(ex.INPUTS)
    assert test["parity"]["sensitivity"]["checked"] == 512
    assert json.loads((tmp_path / "parity.cases").read_text()) == dict.fromkeys(ex.INPUTS, 2)
    assert not list(tmp_path.glob("*.reference_vectors.json"))
    report = (tmp_path / "report.md").read_text()
    assert "| train_dup | gbdt | Keep | strict_f1 |" in report and "`passed = true`" in report
    assert json.loads((tmp_path / "report.json").read_text())["evaluate_test"]["passed"]

    ledger = result["ledger"]
    gpu_slices = [c for c in calls if not c[0].startswith("embed/")]
    assert ledger["active_count"] == 0 and ledger["spent_usd"] <= 23
    assert ledger["spent_usd"] == pytest.approx(sum(t for _, t in calls) * cv.RATE, abs=1e-4)
    assert len(gpu_slices) == 7 * 3  # GPU families x seeds, the preempted fit never reserved
    assert camp.volumes.purged[-1] == "final"

    # Resume after completion is a no-op; re-tuning after the test seal is refused.
    assert camp.run()["completed"] == list(cv.STAGES)
    camp.ckpt.db.execute("delete from stages where name = 'train_perf'")
    with pytest.raises(ValueError, match="test opened"):
        camp.run()
    with pytest.raises(ValueError, match="already opened"):
        camp.ckpt.seal("audit", "again")


def test_audit_fail_closed(tmp_path, small_export):
    # On audit the hybrid ties the deterministic baseline on one gate metric.
    tie = dict(fp_optimal=23, baseline=metrics()["baseline"] | dict(strict_f1=0.92))
    camp = make_campaign(tmp_path, Offline(audit=tie), [])
    with pytest.raises(ValueError, match="audit failed, test sealed"):
        camp.run()
    audit = camp.ckpt.stage("calibrate_and_audit")
    assert audit["audit_passed"] is False and audit["bundle"] is None
    assert audit["audit"]["beta_upper"] == pytest.approx(0.029494, abs=1e-6)
    assert not (tmp_path / "models/v2_certified").exists()
    assert camp.ckpt.sealed("audit") and not camp.ckpt.sealed("test")
    # Replaying the stage for the same frozen candidate never measures audit again: it
    # returns the stored verdict. Any other candidate finds the split already opened.
    camp.ckpt.db.execute("delete from stages where name = 'calibrate_and_audit'")
    again = camp.run("calibrate_and_audit")["results"]["calibrate_and_audit"]
    assert again["audit_passed"] is False and again["audit"] == audit["audit"]
    assert camp.adapters.calls["evaluate", "audit"] == 1
    camp.ckpt.db.execute("delete from stages where name = 'calibrate_and_audit'")
    camp.ckpt.db.execute("update seals set candidate = 'other' where split = 'audit'")
    with pytest.raises(ValueError, match="audit already opened"):
        camp.run("calibrate_and_audit")


def test_split_guards_and_ledger(tmp_path):
    calls = []
    volumes = Volumes()
    camp = make_campaign(tmp_path, Offline(), calls, volumes=volumes)
    camp.run("inventory")
    ctx = cv.Context(camp, "train_dup")
    for split in ("test", "audit", "calib_temp"):
        with pytest.raises(ValueError, match="closed"):
            next(ctx.rows("dup_v2", split))
    with pytest.raises(ValueError, match="30 min"):
        ctx.gpu("long", 1801, None, {})
    volumes.left = ["sci-ml-job-orphan"]
    with pytest.raises(ValueError, match="volume list"):
        ctx.gpu("x", 60, None, {})
    volumes.left = []
    assert camp.registry.summary().active_count == 0
    camp.adapters.preflight = lambda: (30.0, cv.RATE, 1, 0.0)
    with pytest.raises(ValueError, match="billing"):
        ctx.gpu("x", 60, None, {})
    camp.adapters.preflight = lambda: (30.0, cv.RATE, 0, 0.0)
    other = BudgetRegistry(
        camp.registry.db_path, budget_cap_usd=cv.CAP_USD, margin_ratio=0, max_timeout_s=1800
    )
    other.mark_running(other.reserve("L4", 60))
    with pytest.raises(ValueError, match="concurrent GPU"):
        ctx.gpu("x", 60, None, {})
    assert len(calls) == 1


def test_train_subsample(tmp_path, monkeypatch):
    monkeypatch.setattr(cv, "P10", dict(tokens=10.0, pairs=0.1, nodes=1e9, samples=0.1))
    camp = make_campaign(tmp_path, None, [])
    camp.scan_inventory()
    full = camp.price(camp.workload())
    holdout = camp.price(camp.workload(train="none"))
    camp.envelope = (holdout["total_usd"] + full["total_usd"]) / 2
    inv = camp.run("inventory")["results"]["inventory"]
    frac = inv["subsample"]["fraction"]
    assert (
        0 < frac < 1 and inv["plan"]["total_usd"] <= camp.envelope < inv["full_plan"]["total_usd"]
    )
    kept = inv["subsample"]["kept_rows"]
    assert 0 < kept["dup_v2"] < SIZES["train"] and 0 < kept["perf_v2"] < SIZES["train"]
    assert inv["work"]["pairs"] == kept["dup_v2"] + sum(SIZES.values()) - SIZES["train"]
    ctx = cv.Context(camp, "train_dup")
    assert sum(map(len, ctx.rows("dup_v2", "train"))) == kept["dup_v2"]
    assert sum(map(len, ctx.rows("dup_v2", "tune"))) == SIZES["tune"]
    camp.envelope = holdout["total_usd"] - 1
    camp.ckpt.db.execute("delete from stages")
    with pytest.raises(ValueError, match="hold-out"):
        camp.run("inventory")


def test_cli_inventory(tmp_path, capsys):
    report = make_data(tmp_path / "data")
    assert (
        cli.main(
            [
                "campaign",
                "inventory",
                "--data",
                str(tmp_path / "data"),
                "--checkpoint",
                str(tmp_path / "c.sqlite"),
                "--verify-report",
                str(report),
            ]
        )
        == 0
    )
    out = json.loads(capsys.readouterr().out)
    assert out["completed"] == ["inventory"] and out["ledger"]["spent_usd"] == 0
    assert out["plan"]["total_usd"] == pytest.approx(cv.RATE * out["plan"]["t_prevu"] + 4)
    bad = json.loads(report.read_text())
    bad["production_audit_gate"]["distinct_test_sources"] = 249
    report.write_text(json.dumps(bad))
    with pytest.raises(ValueError, match="test_optimal_distinct_repos"):
        cli.main(
            [
                "campaign",
                "inventory",
                "--data",
                str(tmp_path / "data"),
                "--checkpoint",
                str(tmp_path / "d.sqlite"),
                "--verify-report",
                str(report),
            ]
        )
    with pytest.raises(SystemExit):
        cli.main(["campaign", "embed", "--checkpoint", str(tmp_path / "e.sqlite")])


# ---- oss_validate_v2 --------------------------------------------------------------

MODULE = '''import os


def compute(items, factor=2, offset=1):
    """Aggregate values after normalising every entry of the input sequence."""
    total = 0
    count = 0
    largest = None
    for item in items:
        value = (item * factor + offset) if item is not None else 0
        total += value
        count += 1
        largest = value if largest is None or value > largest else largest
    average = total / count if count else 0.0
    return dict(total=total, count=count, average=average, largest=largest)


def pairs(a, b):
    out = []
    for x in a:
        for y in b:
            if x == y:
                out.append((x, y))
    return out


def twice(path):
    with open(path) as fh:
        first = [line.strip().lower() for line in fh if line.strip()]
    with open(path) as fh:
        second = [line.strip().lower() for line in fh if line.strip()]
    return first + second
'''

FAKE_SCI = """
import json, os, sys
from pathlib import Path
args = sys.argv[1:]
root = Path(args[args.index("--repo-root") + 1])
tool = args[args.index("--repo-root") + 2]
req = json.load(sys.stdin)
assert bool(os.environ.get("SCI_MODEL_DIR")) != bool(os.environ.get("FAKE_NO_MODEL"))
src = (root / "pkg/mod.py").read_bytes()
off = bool(os.environ.get("FAKE_ML_OFF"))
ml = dict(available=not off, ml_available=not off, reason="model audit failed" if off else None)
def loc(a, b):
    return dict(snapshot_id="s", path="pkg/mod.py", start_byte=a, end_byte=b)
data = {}
out = dict(tool=tool, data=data, similar_candidates=[])
if tool == "index-repository":
    data.update(indexed_functions=3, skipped_files=[], complete=True)
elif tool == "find-duplicates":
    a = src.index(b"with open(path) as fh:\\n        first")
    b = src.index(b"with open(path) as fh:\\n        second")
    data.update(truncated=False, findings=[dict(rule_id="duplicate_regression",
        locations=[loc(a, a + 90), loc(b, b + 91)])])
elif tool == "find-existing-implementation":
    start = src.index(req["query"]["source"].encode())
    out["similar_candidates"] = [dict(id="f", score=1.0, name="compute",
                                      location=loc(start, start + 10))]
    full = bool(os.environ.get("SCI_EMBEDDINGS")) and not os.getenv("FAKE_G3_OFF")
    data.update(truncated=False, g3=dict(available=full, indexed_vectors=int(full)))
elif tool == "compare-chunks":
    assert Path(os.environ["SCI_EMBEDDINGS"]).is_file()
    assert req["left"]["path"] == req["right"]["path"] == "pkg/mod.py"
    if not os.getenv("FAKE_SPAN_OFF"):
        ml.update(span_rank=0.3, p_clone=0.5, confidence=0.7)
    data.update(ml=ml)
elif tool == "estimate-resource-cost":
    data.update(cpu={}, ram_peak_extra={}, hotspots=[dict(rule_id="resource_regression")], ml=ml)
elif tool == "scan-repo":
    data.update(historical_debt=[dict(rule_id="resource_regression",
        cost_class=dict(observed="O(n^2)", alternative="O(n)"))], diff_regressions=[],
        unclassified=[], ml=ml)
elif tool == "check-diff":
    assert b"compute_sci_v2_copy" in src
    data.update(report_id="r", gates=[], historical_debt=[], unclassified=[])
else:
    sys.exit(2)
print(json.dumps(out))
"""


@pytest.fixture
def oss_repo(tmp_path):
    repo = tmp_path / "upstream"
    (repo / "pkg").mkdir(parents=True)
    (repo / "pkg/mod.py").write_text(MODULE)
    run = dict(cwd=repo, check=True, capture_output=True)
    subprocess.run(["git", "init", "-q"], **run)
    subprocess.run(["git", "add", "."], **run)
    subprocess.run(
        ["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "init"],
        **run,
    )
    bundle = tmp_path / "bundle"
    bundle.mkdir()
    (bundle / "manifest.json").write_text("{}")
    return repo, bundle, script(tmp_path / "sci", FAKE_SCI)


def test_oss_validate(tmp_path, oss_repo):
    repo, bundle, sci = oss_repo
    work = tmp_path / "tmp"
    work.mkdir()
    out = tmp_path / "docs/VALIDATION-REPORT-V2.md"
    report = oss.validate(
        sci, bundle, out, local=dict.fromkeys(oss.REPOS, repo), runs=3, tmp_root=work
    )
    assert report["errors"] == [] and report["passed"], report
    assert not list(work.iterdir()) and report["tmp_left"] == 0
    first = report["repos"][0]
    assert first["intra_verified"] == 1 and first["find_existing_rank"] == 1
    assert first["check_diff_runs"] == 3 and first["workspace_clean"]
    assert first["cost_target"].startswith("pkg/mod.py:") and first["scan_actionable"] == 1
    assert len(report["ml_statuses"]) == 10 and all(ok for _, ok, _ in report["ml_statuses"])
    text = out.read_text()
    assert (
        "**VALIDÉ**" in text
        and text.count("| pallets/") == 3
        and "| `ml_available` | oui |" in text
    )
    assert git_clean(repo)


def git_clean(repo):
    return not subprocess.run(
        ["git", "-C", repo, "status", "--porcelain"], check=True, capture_output=True, text=True
    ).stdout


@pytest.mark.parametrize("failure", [None, "FAKE_G3_OFF", "FAKE_SPAN_OFF"])
def test_oss_embeddings(tmp_path, oss_repo, monkeypatch, failure):
    repo, bundle, sci = oss_repo
    store = tmp_path / "vectors.jsonl"
    store.touch()
    if failure:
        monkeypatch.setenv(failure, "1")
    out = tmp_path / "report.md"
    args = [
        "--sci-binary", str(sci), "--bundle", str(bundle), "--embeddings", str(store),
        "--report", str(out), "--runs", "1",
    ]
    assert oss.main([*args, *[f"--local={r}={repo}" for r in oss.REPOS]]) == int(bool(failure))
    text = out.read_text()
    if failure:
        assert ("g3" if failure == "FAKE_G3_OFF" else "span_rank") in text
    else:
        assert "statut ML : 20" in text


def test_oss_silent_fallback(tmp_path, oss_repo, monkeypatch):
    repo, bundle, sci = oss_repo
    monkeypatch.setenv("FAKE_ML_OFF", "1")
    out = tmp_path / "report.md"
    assert (
        oss.main(
            [
                "--sci",
                str(sci),
                "--model-dir",
                str(bundle),
                "--report",
                str(out),
                "--runs",
                "1",
                *[f"--local={r}={repo}" for r in oss.REPOS],
            ]
        )
        == 1
    )
    text = out.read_text()
    assert "**ÉCHEC**" in text and text.count("silent fallback in estimate-resource-cost") == 5
    assert oss.p95([5, 1, 2, 3, 4]) == 5 and oss.p95(list(range(1, 101))) == 95


def test_oss_deterministic_only(tmp_path, oss_repo, monkeypatch):
    """Without a certified bundle the product is still measured, SCI_MODEL_DIR is unset,
    ml_available is reported as is and the verdict stays a failure."""
    repo, _, sci = oss_repo
    monkeypatch.setenv("FAKE_NO_MODEL", "1")
    monkeypatch.setenv("FAKE_ML_OFF", "1")
    monkeypatch.setenv("SCI_MODEL_DIR", "/nonexistent")
    out = tmp_path / "report.md"
    args = ["--sci", str(sci), "--report", str(out), "--runs", "2", "--deterministic-only"]
    assert oss.main([*args, *[f"--local={r}={repo}" for r in oss.REPOS]]) == 1
    text = out.read_text()
    assert "exécution déterministe seule" in text and "**ÉCHEC**" in text
    assert "| `ml_available` | **non** |" in text and "| `no_ml_only_block` | oui |" in text
    assert "| `check_diff_p95` | oui |" in text and "## Erreurs" not in text
    assert git_clean(repo)


def test_audit_not_opened_when_export_would_fail(tmp_path, small_export):
    (tmp_path / "models/v2_certified").mkdir(parents=True)
    camp = make_campaign(tmp_path, Offline(), [])
    with pytest.raises(ValueError, match="output model dir must not exist"):
        camp.run("calibrate_and_audit")
    assert not camp.ckpt.sealed("audit")
    (tmp_path / "models/v2_certified").rmdir()
    assert camp.run("calibrate_and_audit")["results"]["calibrate_and_audit"]["audit_passed"]
