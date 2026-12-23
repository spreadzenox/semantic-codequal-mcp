"""Offline gates for W3B. No Modal calls or ML frameworks."""

import hashlib
import json
import sqlite3

import pytest
import zstandard

from sci_ml_jobs_v2 import modal_v2 as jobs
from sci_ml_jobs_v2 import pilot, pilot_data


@pytest.mark.parametrize("compressed", [True, False])
@pytest.mark.parametrize("dataset", ["dup_v2", "perf_v2"])
def test_jsonl(tmp_path, dataset, compressed):
    base = tmp_path / dataset / "train"
    base.mkdir(parents=True)
    file = base / ("shard-00.jsonl.zst" if compressed else "shard-00.jsonl")
    rows = [dict(split="train", id=str(i), component="group") for i in range(129)]
    rows.append(dict(split="test", id="bad", component="group"))
    raw = "".join(json.dumps(r) + "\n" for r in rows).encode()
    file.write_bytes(zstandard.ZstdCompressor().compress(raw) if compressed else raw)
    batches = jobs.stream(tmp_path, dataset, "pilot", "train", ["id"])
    first = next(batches)
    assert first.column_names == ["id"] and len(first) == 128
    with pytest.raises(ValueError, match="mixed splits"):
        next(batches)


def test_packed_source(tmp_path):
    content = "def f(): return 'é'".encode()
    digest = hashlib.sha256(content).hexdigest()
    pack = tmp_path / "pack.zst"
    header = f"{digest} {len(content)}\n".encode()
    db = sqlite3.connect(":memory:")
    db.execute("create table blobs(sha,pack)")
    db.execute("insert into blobs values(?,?)", (digest, pack.name))
    for value in (content, content.upper()):
        pack.write_bytes(zstandard.ZstdCompressor().compress(header + value))
        if value == content:
            assert pilot_data.source_blob(tmp_path, db, digest) == content
        else:
            with pytest.raises(ValueError, match="integrity"):
                pilot_data.source_blob(tmp_path, db, digest)
    db.close()


def test_projection_and_reservation(tmp_path, monkeypatch):
    monkeypatch.setattr(pilot, "TMP", tmp_path)
    b = pilot.ledger()
    assert b.summary().budget_cap_usd == 0.95
    assert b.estimate_cost_usd("L4", pilot.TIMEOUT) < 0.95
    p10 = dict(tokens=158101.74, pairs=49.33, nodes=6314.31, samples=54.69)
    work = dict(tokens=3e9, pairs=1e6, nodes=128e6, samples=1e6)
    plan = jobs.wave4(p10, **work)
    assert plan["within_cap"] and 75510 < plan["t_prevu"] < 75520
    assert not jobs.wave4(p10, **dict(work, tokens=6e9))["within_cap"]
    with pytest.raises(ValueError, match="p10"):
        jobs.wave4(dict(p10, pairs=0), **work)


@pytest.mark.parametrize(
    ("license_id", "width", "error"), [("gpl", 768, "license"), ("mit", 384, "embedding")]
)
def test_preload_gate(monkeypatch, license_id, width, error):
    import sys
    from types import SimpleNamespace

    from sci_ml_jobs_v2.models_v2 import frozen_encoder

    rev = "a" * 40
    info = SimpleNamespace(sha=rev, card_data=SimpleNamespace(license=license_id))
    monkeypatch.setitem(
        sys.modules, "huggingface_hub", SimpleNamespace(model_info=lambda *a, **kw: info)
    )
    config = SimpleNamespace(from_pretrained=lambda *a, **kw: SimpleNamespace(hidden_size=width))
    monkeypatch.setitem(
        sys.modules,
        "transformers",
        SimpleNamespace(AutoConfig=config, AutoTokenizer=None, AutoModel=None),
    )
    with pytest.raises(ValueError, match=error):
        frozen_encoder("offline", rev)


def test_receipt(tmp_path, monkeypatch):
    from decimal import Decimal
    from types import SimpleNamespace

    monkeypatch.setattr(pilot, "TMP", tmp_path)
    b = pilot.ledger()
    j = b.reserve("L4", pilot.TIMEOUT)
    b.mark_running(j)
    (tmp_path / j).mkdir()
    items = [SimpleNamespace(object_id="app", cost=Decimal("0.01130716"))]
    with pytest.raises(ValueError, match="incomplete"):
        pilot.settle(j, items, {"image", "app"})
    items.append(SimpleNamespace(object_id="image", cost=Decimal("0.00511718")))
    pilot.settle(j, items, {"image", "app"})
    assert b.summary().active_count == 0
    assert json.loads((tmp_path / j / "receipt.json").read_bytes())["total"] == "0.01642434"
