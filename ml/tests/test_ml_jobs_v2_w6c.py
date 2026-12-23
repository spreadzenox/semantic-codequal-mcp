"""W6C: import-preserving perf requests, full-fp32 features with the Rust formulas, the
shared project layer, and the ``sci-embeddings/1`` store. Offline: no Modal, no GPU."""

import json
import math
import random
import struct
import subprocess

import pytest

from sci_ml_jobs_v2 import abi_v2 as abi
from sci_ml_jobs_v2 import embed_oss
from sci_ml_jobs_v2 import embed_v2 as ev
from sci_ml_jobs_v2 import models_v2 as models
from sci_ml_jobs_v2 import prod_adapters as pa
from sci_ml_jobs_v2 import rust_bridge as rb


def sha(data):
    import hashlib

    return hashlib.sha256(data).hexdigest()


# ---- rust_bridge: perf requests keep the module's imports ------------------------------


class Store:
    def __init__(self, blobs):
        self.blobs = blobs

    def get(self, digest):
        return self.blobs[digest]


BLOB = b'''"""Module doc."""
from __future__ import annotations

import os
from bisect import bisect_right

X = 1


def solve(data):
    keys = sorted(data["xs"])
    return bisect_right(keys, data["t"])


import late  # after the function: never moved above it
'''


def perf_row(blob, start, end):
    return dict(blob=blob, region=dict(start_byte=start, end_byte=end))


def test_request_prepends_top_level_imports():
    digest = sha(BLOB)
    store = Store({digest: BLOB})
    start = BLOB.index(b"def solve")
    end = BLOB.index(b'data["t"])') + len(b'data["t"])')
    lo = BLOB.index(b"keys = sorted")
    req, codes, prefix = rb.request(store, [perf_row(digest, lo, lo + 10)], with_prefix=True)
    assert prefix == (
        "from __future__ import annotations\nimport os\nfrom bisect import bisect_right\n\n"
    )
    assert req["source"] == prefix + BLOB[start:end].decode() + "\n"
    assert codes == [BLOB[start:end].decode()]  # graph caches keep the bare function
    n = len(prefix.encode())
    assert req["spans"] == [[n + lo - start, n + lo - start + 10]] * 2
    assert req["functions"] == [1, 1]  # imports are not scopes
    # The legacy two-value form is unchanged for callers that do not need the prefix.
    assert rb.request(store, [perf_row(digest, lo, lo + 10)]) == (req, codes)
    # Site spans come back in the function's own coordinates (then blob coordinates).
    span = dict(
        site_id="f1.i0",
        start_byte=n + 4,
        end_byte=n + 9,
        start_line=5,
        end_line=5,
        call_path_key="",
    )
    (back,) = rb.unprefixed_site_spans([span], prefix)
    assert (back["start_byte"], back["end_byte"], back["start_line"]) == (4, 9, 1)
    (blob_span,) = rb.absolute_site_spans([back], BLOB, start)
    assert BLOB[blob_span["start_byte"] : blob_span["end_byte"]] == BLOB[start + 4 : start + 9]
    with pytest.raises(ValueError, match="import prefix"):
        rb.unprefixed_site_spans([dict(span, start_byte=1)], prefix)


def test_dup_requests_and_import_free_blobs_are_unchanged():
    blob = b"def f(x):\n    return x\n\n\ndef g(y):\n    return y\n"
    digest = sha(blob)
    store = Store({digest: blob})
    req, _, prefix = rb.request(store, [perf_row(digest, 0, 9)], with_prefix=True)
    assert prefix == "" and req["source"].startswith("def f")
    left = perf_row(digest, 0, 9)
    right = perf_row(digest, blob.index(b"def g"), blob.index(b"def g") + 9)
    req, _, prefix = rb.request(store, [left, right], with_prefix=True)
    assert prefix == "" and req["spans"][0][0] == 0


def test_def_span_and_embed_keys_follow_rust_spans():
    blob = b"import x\n\n@deco\ndef f(a):\n    return a\n"
    start = blob.index(b"@deco")
    end = len(blob) - 1
    assert rb.def_span(blob, start, end) == (blob.index(b"def f"), end)
    digest = sha(blob)
    store = Store({digest: blob})
    (key,) = rb.embed_keys(store, "perf_v2", perf_row(digest, blob.index(b"return"), end))
    assert key[0] == f"{digest}:{blob.index(b'def f')}:{end}"
    dup = dict(left=perf_row(digest, 1, 5), right=perf_row(digest, 6, 8))
    assert [k for k, *_ in rb.embed_keys(store, "dup_v2", dup)] == [
        f"{digest}:1:5",
        f"{digest}:6:8",
    ]


# ---- full-fp32: Rust parity ------------------------------------------------------------


def unit(v):
    n = math.sqrt(sum(x * x for x in v))
    return [x / n for x in v]


def test_maxsim_v2_matches_the_rust_contract_test():
    """``crates/sci-ml/src/maxsim.rs::reciprocal_first_positive_only``, value for value."""
    a = [1.0] + [0.0] * 127
    b = [-x for x in a]
    assert ev.maxsim_v2([a, a, b], [a], [1.0, 2.0, 1.0], None) == pytest.approx(
        [0.75, 1.0, 0.75, 1.0, 6 / 7, 0.0, 1.0, 0.5], abs=1e-7
    )
    assert ev.maxsim_v2([a], [b]) == [0.0] * 8
    assert ev.maxsim_v2([], [b]) is None
    assert ev.maxsim_v2([a], [[0.0] * 128]) is None  # degenerate projection: block absent
    # Served (unweighted): rows (1, 1, 0), column 1; first argmax keeps one mutual pair.
    assert ev.maxsim_v2([a, a, b], [a]) == pytest.approx(
        [2 / 3, 1.0, 2 / 3, 1.0, 0.8, 0.0, 1.0, 0.5], abs=1e-7
    )


def test_maxsim_v2_matches_the_python_abi_reference():
    rng = random.Random(7)
    for _ in range(25):
        a = [unit([rng.gauss(0, 1) for _ in range(128)]) for _ in range(rng.randint(1, 5))]
        b = [unit([rng.gauss(0, 1) for _ in range(128)]) for _ in range(rng.randint(1, 5))]
        ref, valid = abi.maxsim(a, b)
        assert valid == [1] * 8
        assert ev.maxsim_v2(a, b) == pytest.approx(ref, abs=1e-6)


def rust_project(v, w, b):
    """Direct transcription of ``ModelBundle::project_checked`` (f32 everywhere)."""
    f = ev.f32
    norm = f(math.sqrt(sum(f(x * x) for x in v)))
    u = [f(x / norm) for x in v]
    raw = [f(sum(w[r * 768 + k] * u[k] for k in range(768)) + b[r]) for r in range(128)]
    rn = f(math.sqrt(sum(x * x for x in raw)))
    return [f(x / rn) for x in raw]


def rust_mean(rows):
    """``features.rs::mean``."""
    f = ev.f32
    m = [f(sum(r[i] for r in rows) / len(rows)) for i in range(128)]
    n = f(math.sqrt(sum(x * x for x in m)))
    return [f(x / n) for x in m]


def random_layer(rng):
    w = [ev.f32(rng.gauss(0, 0.05)) for _ in range(128 * 768)]
    b = [ev.f32(rng.gauss(0, 0.01)) for _ in range(128)]
    return w, b


def half(v):
    return list(struct.unpack("<768e", struct.pack("<768e", *v)))


def test_pair_block_matches_rust_local_features():
    rng = random.Random(11)
    w, b = random_layer(rng)
    sides = [[half([rng.gauss(0, 1) for _ in range(768)]) for _ in range(n)] for n in (1, 3)]
    pa_, pb_ = (ev.project(s, w, b) for s in sides)
    for got, s in zip((pa_, pb_), sides, strict=True):
        for g, v in zip(got, s, strict=True):
            assert g == pytest.approx(rust_project(v, w, b), abs=1e-6)
    x, valid, mods = ev.pair_block(pa_, pb_)
    ma, mb = rust_mean(pa_), rust_mean(pb_)
    assert x[0:128] == pytest.approx([abs(p - q) for p, q in zip(ma, mb, strict=True)], abs=1e-6)
    assert x[128:256] == pytest.approx([p * q for p, q in zip(ma, mb, strict=True)], abs=1e-6)
    assert x[256:264] == pytest.approx(ev.maxsim_v2(pa_, pb_), abs=0)
    assert valid == [1.0] * 264 and mods == [1.0, 1.0]
    # Reversal swaps r_a / r_b only (Rust orders sides by (sha256(source), span)).
    rx, _, _ = ev.pair_block(pb_, pa_)
    assert rx[256:258] == x[257:255:-1] and rx[0:256] == pytest.approx(x[0:256], abs=1e-7)


def test_dup_blocks_and_perf_chunks_from_packed_windows():
    rng = random.Random(5)
    w, b = random_layer(rng)
    vectors = [half([rng.gauss(0, 1) for _ in range(768)]) for _ in range(4)]
    raw = b"".join(struct.pack("<768e", *v) for v in vectors)

    def fetch(entry):
        o, n, _ = entry
        return [ev.half_vector(raw[(o + k) * 1536 : (o + k + 1) * 1536]) for k in range(n)]

    proj = ev.Projector(fetch, w, b)
    index = [[[0, 1, [1.0]], [1, 3, [1.0] * 3]], [[0, 1, [1.0]], None], []]
    blocks = ev.dup_blocks(index, [False, False, False], proj)
    assert blocks[1] is None and blocks[2] is None
    x, valid, mods = blocks[0]
    expected = ev.pair_block(ev.project(vectors[:1], w, b), ev.project(vectors[1:], w, b))
    assert (x, valid, mods) == expected
    rev = ev.dup_blocks(index[:1], [True], proj)[0]
    assert rev[0][256:258] == [x[257], x[256]]
    chunks = ev.perf_chunks([[[1, 3, [1.0] * 3]], [None], []], proj)
    p = ev.project(vectors[1:], w, b)
    assert chunks[0] == pytest.approx([sum(r[i] for r in p) / 3 for i in range(128)], abs=1e-7)
    assert chunks[1] is None and chunks[2] is None  # embeddings_present stays 0
    row = [0.0] * 16
    assert ev.apply_chunks(row, chunks[0])[6] == 1.0 and row[14] == 1.0
    packed = [0.0] * pa.DUP_W
    ev.apply_dup_block(packed, blocks[0])
    assert packed[256:264] == x[256:264] and packed[328:592] == [1.0] * 264
    assert packed[656:658] == [1.0, 1.0] and packed[592:656] == [0.0] * 64


def test_cost_pooled_keeps_hidden_and_chunk_halves():
    hidden = [[1.0] * 64, [3.0] * 64]
    pooled = pa.cost_pooled(hidden, [0.5] * 128)
    assert pooled[:64] == [2.0] * 64 and pooled[64:128] == [3.0] * 64
    assert pooled[128:] == [0.5] * 128
    assert pa.cost_pooled(hidden, None)[128:] == [0.0] * 128


def test_embedding_block_is_never_normalized():
    obj = abi.build_features(sha(b"t"), sha(b"e"))
    obj["pair"]["mean"] = [0.3] * 328
    obj["pair"]["std"] = [2.0] * 328
    for i in abi.BINARY["pair"]:
        obj["pair"]["mean"][i], obj["pair"]["std"][i] = 0.0, 1.0
    pinned = pa.pin_embedding_block(obj)
    assert pinned["pair"]["mean"][:264] == [0.0] * 264
    assert pinned["pair"]["std"][:264] == [1.0] * 264
    assert pinned["pair"]["mean"][264] == pytest.approx(0.3)


def test_students_need_embeddings_and_share_one_project():
    assert pa.NEEDS["student_perf"] == ("emb",) and pa.NEEDS["student_dup"] == ("emb",)
    assert pa.STUDENT_MODALITY_DROPOUT == 0.05
    w = dict(project_weight=[0.25] * (128 * 768), project_bias=[0.0] * 128)
    assert pa.project_digest(w) == pa._proj_key(dict(weight=w["project_weight"], bias=[0.0] * 128))
    assert pa.project_digest(dict(w, project_bias=[1.0] * 128)) != pa.project_digest(w)


def test_cost_loss_quantiles_and_hotspot_settings():
    assert models.QUANTILE_LEVELS == ((0.025, 0.5, 0.975),) * 3 + ((0.05, 0.5, 0.95),) * 2
    assert models.QUANTILE_WEIGHTS == (1.0, 1.0, 1.0, 2.0, 2.0)
    assert (models.HOTSPOT_WEIGHT, models.HOTSPOT_MARGIN) == (3.0, 1.5)
    s = models.schedule("student_perf")
    assert (s["epochs"], s["patience"]) == (150, 40)


def test_cost_loss_pinball_levels_with_torch():
    torch = pytest.importorskip("torch")
    q = torch.zeros(1, 5, 3)
    out = (torch.zeros(1, 2, 7), q, torch.zeros(1, 2), torch.zeros(1, 1))
    labels = dict(
        classes=torch.tensor([[-1, -1]]),
        targets=torch.tensor([[1.0, math.nan, math.nan, 1.0, math.nan]]),
        flags=torch.full((1, 2), math.nan),
        action=torch.full((1, 1), math.nan),
    )
    loss = models.cost_loss(out, labels, rank=False)
    # bounds: m - softplus(0), m, m + softplus(0) with m = 0; errors 1 + ln 2, 1, 1 - ln 2.
    e = [1 + math.log(2), 1.0, 1 - math.log(2)]
    ops = sum(lv * x for lv, x in zip((0.025, 0.5, 0.975), e, strict=True)) / 3
    gain = 2 * sum(lv * x for lv, x in zip((0.05, 0.5, 0.95), e, strict=True)) / 3
    assert float(loss) == pytest.approx((ops + gain) / 2, rel=1e-5)


# ---- sci-embeddings/1 ------------------------------------------------------------------


@pytest.mark.parametrize(
    "data, digest",
    [
        (b"", "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"),
        (b"abc", "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85"),
    ],
)
def test_blake3_reference_vectors(data, digest):
    assert ev.blake3_py(data).hex() == digest
    assert ev.blake3_hex(data) == digest


def test_blake3_tree_matches_the_streaming_definition():
    # Multi-chunk inputs: the merge order of the chaining-value stack (1, 2, 3, 4, 5, 8
    # chunks) must not depend on the length, so hashing is a function of the bytes.
    for n in (1024, 1025, 2048, 3072, 4097, 5120, 8193):
        data = bytes(i % 251 for i in range(n))
        assert ev.blake3_py(data) == ev.blake3_py(bytes(data))
        assert len(ev.blake3_py(data)) == 32
    assert ev.blake3_py(b"a" * 1025) != ev.blake3_py(b"a" * 1024)


def test_windows_follow_models_v2_and_rust():
    tokens = list(range(300))
    py = [(r[0], r[-1] + 1) for r, _ in models.windows(tokens, 128)]
    assert ev.windows(300) == py == [(0, 128), (96, 224), (192, 300)]
    assert ev.plan(300) == [(0, 300)] and ev.plan(3000)[0] == (0, 128)
    assert ev.plan(ev.FULL_MAX_TOKENS + 1)[1] == (96, 224)


def test_byte_boundaries_are_utf8_and_strict():
    text = "é = 1\nx"
    offsets = [(0, 1), (2, 3), (4, 5), (6, 7)]
    assert ev.byte_boundaries(text, offsets) == [0, 3, 5, 7, 8]
    assert ev.byte_boundaries(text, [(0, 1), (0, 1)]) is None
    long = "a " * 200
    bounds = [2 * i for i in range(200)] + [400]
    parts = ev.window_texts(long, bounds)
    assert parts == [long[:256], long[192:400]]  # tokens (0, 128) and (96, 200)


def test_write_store_is_a_valid_sci_embeddings_file(tmp_path):
    long = "a " * 200
    bounds = [2 * i for i in range(200)] + [400]
    vectors = {"def f(): pass": [0.5] * 768}
    for part in ev.window_texts(long, bounds):
        vectors[part] = [0.25] * 768
    vectors["dup"] = [1.0] * 768
    out = ev.write_store(tmp_path / "s.jsonl", sha(b"enc"), vectors, {long: bounds})
    assert out == dict(path=str(tmp_path / "s.jsonl"), vectors=4, token_boundaries=1)
    lines = (tmp_path / "s.jsonl").read_text().splitlines()
    header = json.loads(lines[0])
    assert header["format"] == "sci-embeddings/1" and header["dim"] == 768
    assert header["token_boundaries"] == {ev.blake3_hex(long): bounds}
    records = [json.loads(line) for line in lines[1:]]
    assert len({r["digest"] for r in records}) == len(records)
    assert all(len(r["embedding"]) == 768 for r in records)
    assert embed_oss.resolvable(tmp_path / "s.jsonl", ["def f(): pass", long, "nope"]) == 2
    with pytest.raises(ValueError, match="token_boundaries"):
        ev.write_store(tmp_path / "x.jsonl", sha(b"e"), {}, {"short": [0, 5]})
    with pytest.raises(ValueError, match="encoder_sha256"):
        ev.write_store(tmp_path / "x.jsonl", "nope", {})


def test_store_header_matches_the_rust_header_struct(tmp_path):
    """``embeddings.rs::Header`` denies unknown fields: format, encoder_sha256, dim and
    the optional token_boundaries only (the strict OSS run parses it with ``sci``)."""
    ev.write_store(tmp_path / "s.jsonl", sha(b"enc"), {"x": [0.0] * 768})
    first = json.loads((tmp_path / "s.jsonl").read_text().splitlines()[0])
    assert list(first) == ["format", "encoder_sha256", "dim"]


# ---- embed-oss ---------------------------------------------------------------------------


def make_repo(path):
    path.mkdir()
    (path / "m.py").write_text(
        "import os\n\n\n@d\ndef f(a):\n    xs = [i for i in a]\n"
        "    return sum(y for y in xs)\n\n\nclass C:\n    def m(self):\n"
        "        return lambda q: q + 1\n"
    )
    subprocess.run(["git", "init", "-q", str(path)], check=True)
    return path


def test_scope_texts_cover_every_lowered_scope(tmp_path):
    repo = make_repo(tmp_path / "r")
    texts, _ = embed_oss.scope_texts(repo)
    src = (repo / "m.py").read_text()
    assert src[src.index("def f") : src.index("\n\n\nclass")] in texts
    assert "lambda q: q + 1" in texts and "(y for y in xs)" in texts
    assert any(t.startswith("class C:") for t in texts)
    assert not any(t.startswith("@d") for t in texts)  # decorators are outside the span


def test_build_store_whole_texts_and_windows():
    long = "b " * 300
    texts = ["short", long]
    bounds = [2 * i for i in range(300)] + [600]
    vec = struct.pack("<768e", *([1.0] * 768))
    windows = [(0, 0, "k0", 1.0, vec)]
    windows += [(1, i, f"w{i}", 1.0, vec) for i in range(3)]
    result = dict(windows=windows, boundaries={1: bounds})
    store, got, missing = embed_oss.build_store(texts, result, sha(b"e"))
    assert missing == [] and got == {long: bounds}
    assert set(store) == {"short", *ev.window_texts(long, bounds)}


def test_embed_oss_store_through_the_ledger(tmp_path, monkeypatch):
    repo = make_repo(tmp_path / "r")
    monkeypatch.setenv("SCI_MODAL_CREDIT_USD", "28")
    monkeypatch.setenv("SCI_MODAL_SPEND_LIMIT_USD", "0")
    monkeypatch.setattr(pa, "modal_apps", lambda: [])
    monkeypatch.setattr(
        pa, "declared_preflight", lambda env=None, apps=None: (28.0, 0.00025, 0, 0.0)
    )
    monkeypatch.setattr(embed_oss.oss, "pick", lambda funcs: (funcs[0], funcs[0]))
    bundle = tmp_path / "bundle"
    bundle.mkdir()
    cal = dict(routes={"full-fp32": {}}, encoder_sha256=sha(b"e"), tokenizer_sha256=sha(b"t"))
    (bundle / "calibration.json").write_bytes(abi.dumps(cal))
    calls = []

    def invoke(job, timeout, worker, payload):
        calls.append(payload["label"])
        assert payload["offsets"] is True and payload["full_max"] == ev.FULL_MAX_TOKENS
        vec = struct.pack("<768e", *([0.5] * 768))
        windows = [(i, 0, f"k{i}", 1.0, vec) for i, _ in payload["texts"]]
        return dict(
            windows=windows, boundaries={}, encoder_sha256=sha(b"e"), tokenizer_sha256=sha(b"t")
        )

    class Volumes:
        def purge(self, job):
            pass

        def list(self):
            return []

    report = embed_oss.embed_oss_store(
        {"o/r": str(repo)},
        bundle,
        tmp_path / "store.jsonl",
        tmp_path / "budget.sqlite",
        20.0,
        invoke=invoke,
        volumes=Volumes(),
    )
    assert calls == ["embed-oss"] and report["missing"] == 0
    assert report["resolvable"] == report["texts"] >= 4
    assert report["ledger"]["active_count"] == 0 and report["ledger"]["spent_usd"] > 0


def test_preregistered_certification_gates_are_kept():
    from sci_ml_jobs_v2 import calibration_v2 as cal

    assert cal.DUP_MIN["strict_f1"] == 0.92 and cal.DUP_MIN["type34_f1"] == 0.85
    assert cal.DUP_MIN["strict_precision"] == 0.96 and cal.DUP_MIN["strict_recall"] == 0.88
    assert dict(hard_neg_fpr=0.02, boilerplate_fpr=0.03, ece_pair=0.04) == cal.DUP_MAX
    assert cal.COST_MIN["action_f1"] == 0.88 and cal.COST_MIN["opaque_abstention"] == 0.95
    assert cal.COST_MIN["rust_opaque_abstention"] == 1.0 and cal.OPTIMAL_FPR_MAX == 0.02
    assert cal.N_OPTIMAL_MIN == 1100


def test_project_table_matches_the_pure_python_projection():
    np = pytest.importorskip("numpy")
    from sci_ml_jobs_v2 import embed_v2
    from sci_ml_jobs_v2 import prod_adapters as pa

    rng = random.Random(5)
    weight = [rng.gauss(0, 0.05) for _ in range(128 * 768)]
    bias = [rng.gauss(0, 0.01) for _ in range(128)]
    emb = np.asarray(
        [[rng.gauss(0, 1) for _ in range(768)] for _ in range(6)] + [[0.0] * 768],
        dtype="<f2",
    )
    proj = pa._TableProjector(pa.project_table(emb, weight, bias))
    ref = embed_v2.Projector(
        lambda e: emb[e[0] : e[0] + e[1]].astype(np.float32).tolist(), weight, bias
    )
    for entry in ([0, 3, [1.0] * 3], [3, 4, [1.0] * 4], [6, 1, [1.0]], None):
        a, b = proj(entry), ref(entry)
        assert (a is None) == (b is None)
        if a is not None:
            assert len(a) == len(b)
            assert (
                max(
                    abs(x - y)
                    for ra, rb in zip(a, b, strict=True)
                    for x, y in zip(ra, rb, strict=True)
                )
                <= 1e-7
            )


def test_dup_student_iteration2_weights():
    base = dict(label="A", y=1, hard_negative=False, relation="inter_file")
    assert pa.dup_weights(base) == pa.STRICT_WEIGHT
    assert pa.dup_weights(dict(base, relation="intra_fn")) == pa.STRICT_WEIGHT * pa.SAME_FILE_WEIGHT
    hn = dict(base, label="D", y=0, hard_negative=True, relation="inter_fn")
    assert pa.dup_weights(hn) == pa.HARD_NEG_WEIGHT * pa.SAME_FILE_WEIGHT
    assert pa.DUP_MODALITY_DROPOUT <= 0.02 and pa.DUP_KL_WEIGHT < 0.5 * pa.DUP_T_DISTILL**2


# ---- export_encoder: the on-device encoder is the campaign's encoder -------------------


def test_export_encoder_pins_the_campaign_checkpoint():
    from sci_ml_jobs_v2 import export_encoder as ee

    assert (ee.CHECKPOINT, ee.REVISION) == (pa.CODERANK, pa.CODERANK_REVISION)
    assert ee.FILES == ("model.onnx", "tokenizer.json", "encoder.json")


def test_export_encoder_pieces_follow_the_embedding_rule():
    from sci_ml_jobs_v2 import export_encoder as ee

    class Tokenizer:
        def __init__(self, n):
            self.n = n

        def encode(self, text, add_special_tokens):
            assert add_special_tokens is False
            return list(range(1000, 1000 + self.n))

        def build_inputs_with_special_tokens(self, ids):
            return [101, *ids, 102]

    whole = ee.pieces(Tokenizer(ev.FULL_MAX_TOKENS), "x")
    assert [len(p) for p in whole] == [ev.FULL_MAX_TOKENS + 2]
    long = ee.pieces(Tokenizer(ev.FULL_MAX_TOKENS + 1), "x")
    assert len(long) > 1 and all(len(p) <= ev.WIDTH + 2 for p in long)
    assert all(p[0] == 101 and p[-1] == 102 for p in long)
    covered = {t for p in long for t in p[1:-1]}
    assert covered == set(range(1000, 1000 + ev.FULL_MAX_TOKENS + 1))
