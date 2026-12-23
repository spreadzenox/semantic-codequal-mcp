"""Tests de la correction v2.1 (labels formels, Type-1..4, retrieval, classes)."""

from __future__ import annotations

import random
import shutil

import pytest

from sci_data_v2 import formal_gen as fg
from sci_data_v2 import repair_v21 as repair
from sci_data_v2.clone_types import classify_clone_type, clone_type_label
from sci_data_v2.components import SharedComponentRegistry, row_key_for
from sci_data_v2.perf_classes import (
    CLASS_CODES,
    PERF_TEMPLATES,
    best_class,
    verify_measurement,
    verify_static_class,
)
from sci_data_v2.schema import validate_dup_row, validate_perf_sample
from sci_data_v2.sci_oracle import default_sci_binary, label_from_proof, normalize_result
from sci_data_v2.seeds import _perf_class_codes
from sci_data_v2.shard_writer import perf_label
from sci_data_v2.strata import (
    StrataCounter,
    check_perf_strata,
    dup_row_keys,
    perf_row_keys,
)

FAKE = "0" * 64


def _proof(relation: str, level: str, assumptions=(), missing=(), artifact="p" * 64):
    return normalize_result(
        {
            "proof_level": level,
            "assumptions": list(assumptions),
            "data": {
                "relation": relation,
                "proof_artifact": artifact if relation != "unknown" else None,
                "missing_coverage": list(missing),
            },
            "counterexamples": [],
        }
    )


# --- Mapping A..F ---------------------------------------------------------------


def test_formal_label_mapping_a_to_f():
    assert label_from_proof(_proof("equal", "P4_DEMONSTRATED")) == "A"
    assert (
        label_from_proof(_proof("equal", "P3_CONDITIONAL", assumptions=["param x: int"])) == "B"
    )
    assert label_from_proof(_proof("different", "P4_DEMONSTRATED")) == "D"
    assert (
        label_from_proof(_proof("unknown", "P0_UNKNOWN", missing=["Reflection: eval"])) == "F"
    )
    assert (
        label_from_proof(_proof("unknown", "P0_UNKNOWN", missing=["opaque or dynamic call"]))
        == "F"
    )
    # Inconnu sans marqueur dynamique : aucune etiquette formelle (C/E viennent
    # d'autres oracles : Docker seul / boilerplate).
    assert label_from_proof(_proof("unknown", "P0_UNKNOWN", missing=["loops"])) is None
    assert label_from_proof(normalize_result(None)) is None


def _candidate_row(cand, proof):
    row = repair._dup_row_from_candidate(cand, proof, repair.BlobSink())
    if row is not None:
        row["component"] = FAKE
    return row


def test_generated_rows_follow_labels_and_f_three_nulls():
    rng_cands = repair._function_candidates("train", 1)
    positive = next(c for c in rng_cands if c["intent"] == "positive")
    negative = next(c for c in rng_cands if c["intent"] == "negative")
    a_row = _candidate_row(positive, _proof("equal", "P4_DEMONSTRATED"))
    assert a_row["label"] == "A" and a_row["duplicate"] and a_row["factorable"]
    assert a_row["gold_pairs"] and a_row["views"][0]["proof_ids"] == ["p" * 64]
    assert a_row["views"][3]["proof_ids"] == [] and a_row["views"][3]["critical_missing"]
    b_row = _candidate_row(positive, _proof("equal", "P3_CONDITIONAL", assumptions=["x: int"]))
    assert b_row["label"] == "B" and b_row["applicable"] is True
    d_row = _candidate_row(negative, _proof("different", "P4_DEMONSTRATED"))
    assert d_row["label"] == "D" and d_row["duplicate"] is False and d_row["hard_negative"]
    # Une intention non confirmee par la preuve est ecartee.
    assert _candidate_row(negative, _proof("equal", "P4_DEMONSTRATED")) is None
    assert _candidate_row(positive, _proof("different", "P4_DEMONSTRATED")) is None
    f_cand = repair._f_candidates("train", 0)[0]
    f_row = _candidate_row(f_cand, _proof("unknown", "P0_UNKNOWN", missing=["Reflection"]))
    assert f_row["label"] == "F"
    assert (f_row["duplicate"], f_row["factorable"], f_row["relevant"]) == (None, None, None)
    assert f_row["hard_negative"] is False and f_row["negative_source"] is None
    for row in (a_row, b_row, d_row, f_row):
        assert validate_dup_row(row) == []


# --- Type-1..4 --------------------------------------------------------------------


def test_clone_types_one_to_four():
    base = "def f(a, b):\n    c = a + b\n    if c > 3:\n        return c * 2\n    return c\n"
    t1 = (
        "def g(a, b):\n    # commentaire\n    c = a + b\n\n    if c > 3:\n"
        "        return c * 2\n    return c\n"
    )
    t2 = "def h(x, y):\n    z = x + y\n    if z > 7:\n        return z * 5\n    return z\n"
    t3 = (
        "def k(x, y):\n    z = x + y\n    trace = x * 3\n    if z > 3:\n"
        "        return z * 2\n    return z\n"
    )
    t4 = "def m(p, q):\n    return (p + q) * 2 if p + q > 3 else p + q\n"
    assert [classify_clone_type(base, other) for other in (t1, t2, t3, t4)] == [1, 2, 3, 4]
    assert clone_type_label(3) == "Type-3"


def test_type3_intra_fragments_have_exact_gold_pairs():
    cands = repair._fragment_candidates("tune", 2)
    intra = next(c for c in cands if c["relation"] == "intra_fn" and c["intent"] == "positive")
    row = _candidate_row(intra, _proof("equal", "P4_DEMONSTRATED"))
    text = intra["left"]["text"].encode("utf-8")
    (left_span, right_span) = row["gold_pairs"][0]
    assert left_span == row["left"]["region"] and right_span == row["right"]["region"]
    assert left_span["end_byte"] <= right_span["start_byte"]
    assert row["left"]["function"] == row["right"]["function"]
    fragment = text[left_span["start_byte"] : left_span["end_byte"]].decode("utf-8")
    assert fragment.strip() and "def " not in fragment
    assert "factorable" in dup_row_keys(row)


# --- Retrieval ----------------------------------------------------------------------


def test_retrieval_pool_has_query_relevant_and_distractors():
    cands = repair._retrieval_candidates("audit", 4)
    assert len({c["query_id"] for c in cands}) == 1
    tags = [c["tag"] for c in cands]
    assert any(t.startswith("relevant") for t in tags)
    assert sum(1 for t in tags if t == "distractor") == 5
    assert "boilerplate" in tags and any(t.startswith("hard_negative") for t in tags)
    query_id = cands[0]["query_id"]
    for cand in cands:
        # Pas de fuite d'identite : chemins opaques, query_id sans label.
        assert "relevant" not in cand["right"]["path"] and query_id not in cand["right"]["path"]
    rows = []
    for cand in cands:
        if cand["intent"] == "positive":
            proof = _proof("equal", "P4_DEMONSTRATED")
        elif cand["intent"] == "negative":
            proof = _proof("different", "P4_DEMONSTRATED")
        else:
            proof = None
        rows.append(_candidate_row(cand, proof))
    assert all(r["task"] == "retrieval" and r["query_id"] == query_id for r in rows)
    assert any(r["relevant"] for r in rows) and any(r["relevant"] is False for r in rows)
    boiler = next(r for r in rows if r["boilerplate"])
    assert boiler["label"] == "E"
    distractors = [r for r in rows if r["label"] == "D" and not r["hard_negative"]]
    assert len(distractors) == 5
    counter = StrataCounter("dup_v2")
    for row in rows:
        counter.add(row)
    matrix = counter.matrix()["audit"]
    assert matrix["retrieval_queries"] == 1 and matrix["retrieval_queries_with_relevant"] == 1
    assert counter.leaked_queries() == []


# --- Classes [cpu, peak_ram] --------------------------------------------------------


def test_class_fit_detects_growth_and_rejects_flat_curves():
    sizes = [64, 128, 256, 512, 1024]
    quadratic = [5 * n * n + 100 for n in sizes]
    assert best_class(sizes, quadratic) == CLASS_CODES["O(n^2)"]
    assert verify_static_class(4, sizes, quadratic)["verified"]
    assert not verify_static_class(2, sizes, quadratic)["verified"]
    flat = [1000.0, 1010.0, 990.0, 1005.0, 1000.0]
    # Une courbe plate ne verifie pas une classe cubique (croissance absente).
    assert not verify_static_class(5, sizes, flat)["verified"]
    assert verify_static_class(0, sizes, flat)["verified"]


def test_verify_measurement_returns_cpu_then_peak_ram():
    sizes = [64, 128, 256, 512, 1024]
    measurement = {
        "sizes": sizes,
        "cpu_ns": [n * n * 40 for n in sizes],
        "peak": [n * 56 for n in sizes],
    }
    verdict = verify_measurement(measurement, 4, 2)
    assert verdict["classes"] == [4, 2]
    masked = verify_measurement(measurement, 1, 2)
    assert masked["classes"] == [None, 2]


def test_perf_templates_cover_seven_classes_on_both_axes():
    assert {t.cpu for t in PERF_TEMPLATES} == set(range(7))
    assert {t.ram for t in PERF_TEMPLATES} == set(range(7))


def test_seed_perf_classes_are_cpu_then_peak():
    record = {
        "pattern": "membership_list_vs_set",
        "suboptimal_class": "O(n^2)",
        "optimal_class": "O(n)",
    }
    assert _perf_class_codes(record) == [4, 2]
    recurrence = {
        "pattern": "naive_recurrence_vs_iterative",
        "suboptimal_class": "O(2^n)",
        "optimal_class": "O(n)",
    }
    assert _perf_class_codes(recurrence) == [6, 0]


def _perf_row(classes, opaque=(False, False), split="test"):
    text = "def solve(data):\n    return data['k']\n"
    measure = {"cpu_ns": [1, 2, 3], "wall_ns": [1, 2, 3], "peak": [0, 0, 0]}
    row = repair._perf_sample(
        sink=repair.BlobSink(),
        repo="synthetic/v21/perf/test/row",
        path="t.py",
        text=text,
        split=split,
        template="unit",
        sizes=[] if any(opaque) else [1, 2, 3],
        measure=None if any(opaque) else measure,
        classes=list(classes),
        opaque=opaque,
        hotspot=("unit", (0, 10)),
        oracle_doc={"unit": True},
        seed=1,
    )
    row["component"] = FAKE
    return row


def test_perf_rows_classes_and_opaque_invariants():
    measured = _perf_row([4, 2])
    assert measured["classes"] == [4, 2] and validate_perf_sample(measured) == []
    assert perf_label(measured) == "MEASURED"
    assert measured["hotspot_ids"] == ["unit:0-10"]
    opaque = _perf_row([3, 3], opaque=(True, False))
    assert opaque["classes"] == [None, None]
    assert opaque["uncertain"] is True and opaque["optimal"] is None
    assert opaque["actionable"] is None and validate_perf_sample(opaque) == []
    assert perf_label(opaque) == "UNKNOWN"
    assert "opaque_well_formed" in perf_row_keys(opaque)
    assert {"cpu:4", "peak_ram:2"} <= set(perf_row_keys(measured))


def test_perf_strata_require_all_classes_and_opaque():
    counter = StrataCounter("perf_v2")
    for split in ("train", "tune", "calib_temp", "calib_conformal", "audit", "test"):
        for code in range(7):
            counter.add(_perf_row([code, code], split=split))
    failures = check_perf_strata(counter.matrix())
    assert not any("cpu:" in f or "peak_ram:" in f for f in failures)
    assert any("opaque" in f for f in failures)


# --- Registre partage --------------------------------------------------------------


def test_register_pinned_assigns_and_quarantines(tmp_path):
    cands = repair._function_candidates("train", 3)[:2]
    cands += repair._function_candidates("test", 3)[:2]
    rows = [_candidate_row(c, _proof("equal", "P4_DEMONSTRATED")) for c in cands]
    for row in rows:
        row["component"] = ""
    registry = SharedComponentRegistry(tmp_path / "registry.sqlite")
    try:
        result = registry.register_pinned(
            {"dup_v2": rows, "perf_v2": []},
            {"dup_v2": [r["split"] for r in rows], "perf_v2": []},
        )
        assert result.ok
        comps = [result.components[row_key_for("dup_v2", i, r)] for i, r in enumerate(rows)]
        assert comps[0] == comps[1] and comps[2] == comps[3] and comps[0] != comps[2]
        assert registry.split_for_component(comps[0]) == "train"
        # Les memes identites epinglees dans un autre split sont mises en quarantaine.
        clash = registry.register_pinned(
            {"dup_v2": rows[:1], "perf_v2": []}, {"dup_v2": ["audit"], "perf_v2": []}
        )
        assert not clash.ok and clash.quarantined
    finally:
        registry.close()


# --- Preuve sci reelle (si binaire disponible) ---------------------------------------


@pytest.mark.skipif(
    not default_sci_binary().is_file() or shutil.which("git") is None,
    reason="binaire sci indisponible",
)
def test_sci_prover_labels_generated_family():
    from sci_data_v2.sci_oracle import SciProver, prove_with_cache

    cands = repair._function_candidates("calib_temp", 5)
    prover = SciProver(workers=2)
    proofs = prove_with_cache(
        prover, [(str(i), c["proof"][0], c["proof"][1]) for i, c in enumerate(cands)], {}
    )
    labels = {c["tag"]: label_from_proof(proofs[str(i)]) for i, c in enumerate(cands)}
    assert labels["T1:layout"] == "A" and labels["T2:alpha"] == "A"
    assert labels["T2:untyped"] == "B"
    assert all(v in {"D", None} for k, v in labels.items() if k.startswith("neg:"))


def test_formal_generator_is_deterministic():
    first = fg.render_program(fg.random_program(random.Random(7), "finance"), fg.Style("f", {}))
    second = fg.render_program(fg.random_program(random.Random(7), "finance"), fg.Style("f", {}))
    assert first == second
    compile(first, "f.py", "exec")

