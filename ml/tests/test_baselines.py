from __future__ import annotations

import json
import subprocess
from pathlib import Path
from typing import Any

import pytest

from sci_bench import baselines
from sci_bench.baselines import (
    AUDITED_INAPPLICABILITY_CODES,
    BASELINE_IDS,
    B3CodeBlastAdapter,
    BaselineError,
    BaselineResult,
    b1_lexical_hash,
    b1_lexical_similarity,
    b1_rank,
    b2_ast_hash,
    b2_rank,
    b2_signature,
    b2_similarity,
    build_b3_command,
    build_campaign_manifest,
    generate_baseline_report,
    lexical_n1_tokens,
    run_b3,
    verify_campaign_manifest,
    write_campaign_manifest,
)


def test_campaign_manifest_pins_reproducible_fields_and_digest(tmp_path: Path) -> None:
    kwargs = {
        "engine_commit": "ab6adf7",
        "dataset_id": "micro-batch-v1",
        "dataset_digest": "sha256:dataset",
        "splits_digest": "sha256:splits",
        "versions": {"frontend": "1", "ir": "2", "normalizer": "N3"},
        "digests": {"image": "sha256:image", "calibration": "sha256:cal"},
        "hardware": {"cpu": "4 vCPU", "ram_gb": 15.0, "gpu": None},
        "seeds": {"split": 42, "baseline": 7, "bootstrap": 11},
        "quotas": {"ram_gb": 2.0, "disk_gb": 20.0, "v_cpus": 2},
        "created_at_utc": "2026-12-15T12:00:00Z",
    }
    first = build_campaign_manifest(**kwargs)
    second = build_campaign_manifest(**kwargs)
    assert first == second
    assert first["engine_commit"] == "ab6adf7"
    assert first["dataset"] == {
        "id": "micro-batch-v1",
        "digest": "sha256:dataset",
        "splits_digest": "sha256:splits",
    }
    assert first["versions"]["normalizer"] == "N3"
    assert first["digests"]["image"] == "sha256:image"
    assert first["hardware"]["gpu"] is None
    assert first["seeds"]["split"] == 42
    assert verify_campaign_manifest(first) is True
    tampered = dict(first)
    tampered["engine_commit"] = "other"
    assert verify_campaign_manifest(tampered) is False
    path = write_campaign_manifest(first, tmp_path / "manifest.json")
    loaded = json.loads(path.read_text(encoding="utf-8"))
    assert loaded == first
    with pytest.raises(BaselineError):
        build_campaign_manifest(**{**kwargs, "engine_commit": ""})
    with pytest.raises(BaselineError):
        build_campaign_manifest(**{**kwargs, "versions": {}})


def test_b1_lexical_hash_normalizes_trivia_but_not_renames_or_literals() -> None:
    source_a = "def f(a, b):\n    # comment\n    x = a + b\n    return x\n"
    source_b = "def f(a,b):\n    x=a+b  # other comment\n    return x\n"
    assert lexical_n1_tokens(source_a) == lexical_n1_tokens(source_b)
    assert b1_lexical_hash(source_a) == b1_lexical_hash(source_b)
    assert b1_lexical_similarity(
        lexical_n1_tokens(source_a), lexical_n1_tokens(source_b)
    ) == 1.0
    renamed = "def f(alpha, beta):\n    y = alpha + beta\n    return y\n"
    assert b1_lexical_hash(source_a) != b1_lexical_hash(renamed)
    literal_changed = "def f(a, b):\n    x = a + b + 1\n    return x\n"
    assert b1_lexical_hash(source_a) != b1_lexical_hash(literal_changed)
    partial = b1_lexical_similarity(
        lexical_n1_tokens(source_a),
        lexical_n1_tokens(renamed),
        window_size=2,
    )
    assert 0.0 <= partial < 1.0
    with pytest.raises(BaselineError):
        lexical_n1_tokens("def broken(:\n")


def test_b1_ranking_is_deterministic_and_excludes_auto_matches() -> None:
    query = "def f(a, b):\n    x = a + b\n    return x\n"
    candidates = {
        "c-exact": "def f(a,b):\n    x=a+b\n    return x\n",
        "c-renamed": "def f(p, q):\n    z = p + q\n    return z\n",
        "c-other": "def g(x):\n    return x * 2\n",
        "c-tie-a": "def f(a, b):\n    x = a - b\n    return x\n",
        "c-tie-b": "def f(a, b):\n    x = a - b\n    return x\n",
    }
    ranked = b1_rank(query, candidates, window_size=2, exclude=["c-tie-b"])
    assert [entry["id"] for entry in ranked] == [
        "c-exact",
        "c-tie-a",
        "c-renamed",
        "c-other",
    ]
    assert ranked[0]["score"] == 1.0
    assert ranked[0]["rank"] == 1
    assert all(entry["id"] != "c-tie-b" for entry in ranked)
    assert ranked == b1_rank(query, candidates, window_size=2, exclude=["c-tie-b"])


def test_b2_ast_alpha_renaming_literals_and_subtree_overlap() -> None:
    source_a = "def f(x, y):\n    total = x + y\n    return total\n"
    renamed = "def f(alpha, beta):\n    result = alpha + beta\n    return result\n"
    assert b2_ast_hash(source_a) == b2_ast_hash(renamed)
    assert b2_similarity(source_a, renamed) == 1.0
    literal = "def f(x, y):\n    total = x + y + 1\n    return total\n"
    assert b2_ast_hash(source_a) != b2_ast_hash(literal)
    similar = b2_similarity(source_a, literal, min_subtree_size=2)
    assert 0.0 < similar < 1.0
    swapped = "def f(x, y):\n    total = y + x\n    return total\n"
    assert b2_ast_hash(source_a) != b2_ast_hash(swapped)
    different_function_name = "def g(x, y):\n    total = x + y\n    return total\n"
    assert b2_ast_hash(source_a) != b2_ast_hash(different_function_name)
    signature = b2_signature(source_a, min_subtree_size=2)
    assert signature.node_count > 4
    assert dict(signature.subtree_counts)
    with pytest.raises(BaselineError):
        b2_ast_hash("def broken(:\n")
    with pytest.raises(BaselineError):
        b2_signature(source_a, min_subtree_size=0)


def test_b2_ranking_orders_exact_then_overlap_with_stable_ties() -> None:
    query = "def f(x):\n    total = x + 1\n    return total\n"
    candidates = {
        "c-renamed": "def f(v):\n    acc = v + 1\n    return acc\n",
        "c-plus2": "def f(x):\n    total = x + 2\n    return total\n",
        "c-far": "def other(y):\n    return y * y\n",
        "c-tie1": "def f(x):\n    total = x + 3\n    return total\n",
        "c-tie2": "def f(x):\n    total = x + 3\n    return total\n",
    }
    ranked = b2_rank(query, candidates, min_subtree_size=2, exclude=["c-tie2"])
    assert ranked[0]["id"] == "c-renamed"
    assert ranked[0]["score"] == 1.0
    assert ranked[1]["score"] >= ranked[2]["score"] >= ranked[3]["score"]
    assert all(entry["id"] != "c-tie2" for entry in ranked)
    assert [entry["rank"] for entry in ranked] == [1, 2, 3, 4]
    assert ranked == b2_rank(query, candidates, min_subtree_size=2, exclude=["c-tie2"])


def test_b3_adapter_command_success_unavailable_and_abstentions(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    request = {"repo": "demo", "left": {"path": "a.py"}, "right": {"path": "b.py"}}
    command = build_b3_command(request, sci_bin="sci-test")
    assert command == ["sci-test", "compare-chunks", "--input", "-", "--json"]
    with pytest.raises(BaselineError):
        build_b3_command(request, tool="Bad Tool")

    captured: dict[str, Any] = {}

    def success_runner(argv: list[str], **kwargs: Any) -> subprocess.CompletedProcess[str]:
        captured["argv"] = argv
        captured["input"] = json.loads(kwargs["input"].decode("utf-8"))
        captured["timeout"] = kwargs["timeout"]
        return subprocess.CompletedProcess(
            argv,
            0,
            stdout=json.dumps({"verdict": "PASS", "similarity_pct": 85.0}),
            stderr="",
        )

    result = run_b3(
        request,
        sci_bin="sci-test",
        runner=success_runner,
        clock=iter([1.0, 1.5]).__next__,
    )
    assert result.status == "ok"
    assert result.score == pytest.approx(0.85)
    assert result.elapsed_s == pytest.approx(0.5)
    assert captured["argv"] == ["sci-test", "compare-chunks", "--input", "-", "--json"]
    assert captured["input"] == request
    assert captured["timeout"] == 10.0

    def timeout_runner(argv: list[str], **kwargs: Any) -> Any:
        raise subprocess.TimeoutExpired(argv, kwargs["timeout"])

    timed = run_b3(request, runner=timeout_runner, timeout_s=0.1)
    assert timed.status == "abstained"
    assert timed.reason_code == "BUDGET_EXHAUSTED"

    def unknown_runner(argv: list[str], **kwargs: Any) -> subprocess.CompletedProcess[str]:
        return subprocess.CompletedProcess(
            argv,
            0,
            stdout=json.dumps(
                {"verdict": "UNKNOWN", "reason": {"code": "TIMEOUT", "message": "late"}}
            ),
            stderr="",
        )

    unknown = run_b3(request, runner=unknown_runner)
    assert unknown.status == "abstained"
    assert unknown.reason_code == "TIMEOUT"

    def invalid_runner(argv: list[str], **kwargs: Any) -> subprocess.CompletedProcess[str]:
        return subprocess.CompletedProcess(argv, 0, stdout="not-json", stderr="")

    invalid = run_b3(request, runner=invalid_runner)
    assert invalid.status == "abstained"
    assert invalid.reason_code == "INVALID_OUTPUT"

    monkeypatch.setattr(baselines.shutil, "which", lambda name: None)
    unavailable = run_b3(request)
    assert unavailable.status == "inapplicable"
    assert unavailable.reason_code == "ARTIFACT_UNAVAILABLE"
    assert unavailable.coverage == 0.0
    assert B3CodeBlastAdapter(sci_bin="absent-sci-binary").available() is False


def test_ten_baseline_report_marks_unwired_with_audited_codes_and_coverage() -> None:
    report = generate_baseline_report(dataset_size=500)
    assert [row["id"] for row in report.rows] == list(BASELINE_IDS)
    assert len(report.rows) == 10
    rows = {row["id"]: row for row in report.rows}
    for baseline_id in ("B1", "B2"):
        row = rows[baseline_id]
        assert row["status"] == "implemented"
        assert row["applicable"] is True
        assert row["inapplicability_code"] is None
        assert row["coverage"] == 1.0
        assert row["evaluated_count"] == 500
        assert row["reason"]
    assert rows["B3"]["status"] == "adapter_ready"
    assert rows["B3"]["inapplicability_code"] == "ARTIFACT_UNAVAILABLE"
    assert rows["B3"]["applicable"] is False
    assert rows["B3"]["coverage"] == 0.0
    for baseline_id in ("B4", "B5", "B6", "B7", "B8", "B9", "B10"):
        row = rows[baseline_id]
        assert row["status"] == "not_wired"
        assert row["applicable"] is False
        assert row["inapplicability_code"] in AUDITED_INAPPLICABILITY_CODES
        assert row["coverage"] == 0.0
        assert row["evaluated_count"] == 0
        assert row["reason"]
    markdown = report.to_markdown()
    lines = markdown.strip().splitlines()
    assert len(lines) == 12
    for baseline_id in BASELINE_IDS:
        assert f"| {baseline_id} |" in markdown
    payload = json.loads(report.to_json())
    assert len(payload["rows"]) == 10
    assert report.row("B2")["id"] == "B2"


def test_baseline_report_accepts_results_and_coverage_overrides() -> None:
    results = {
        "B3": BaselineResult(
            baseline_id="B3",
            status="ok",
            score=0.92,
            coverage=1.0,
        ),
        "B5": {
            "status": "inapplicable",
            "reason_code": "MISSING_LLVM_INPUT",
            "reason": "Aucun IR LLVM dans le lot",
            "coverage": 0.0,
        },
    }
    report = generate_baseline_report(
        results,
        dataset_size=100,
        coverage={"B4": 0.4},
        manifest_digest="abc",
        native_coverage=True,
    )
    rows = {row["id"]: row for row in report.rows}
    assert rows["B3"]["status"] == "measured"
    assert rows["B3"]["score"] == pytest.approx(0.92)
    assert rows["B3"]["applicable"] is True
    assert rows["B3"]["evaluated_count"] == 100
    assert rows["B4"]["coverage"] == 0.4
    assert rows["B4"]["evaluated_count"] == 40
    assert rows["B4"]["coverage_scope"] == "native"
    assert rows["B5"]["inapplicability_code"] == "MISSING_LLVM_INPUT"
    assert report.manifest_digest == "abc"
    with pytest.raises(BaselineError):
        generate_baseline_report({"B1": {"status": "not_wired"}})
    with pytest.raises(BaselineError):
        generate_baseline_report({"B1": {"status": "measured", "reason_code": "BAD_CODE"}})
    with pytest.raises(BaselineError):
        generate_baseline_report({"B99": {"status": "measured"}})
    with pytest.raises(BaselineError):
        generate_baseline_report(dataset_size=-1)
    with pytest.raises(BaselineError):
        generate_baseline_report(coverage={"B1": 1.5})
