from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Any

import pytest

from sci_bench import runner
from sci_bench.metrics import ForbiddenBinaryLabelError

ML_DIR = Path(__file__).resolve().parents[1]
REPO_ROOT = ML_DIR.parent
DATASET_DIR = REPO_ROOT / "data" / "microlot_v1"
SCI_BIN = REPO_ROOT / "data" / "work" / "sci-m15-g4"


def _load_examples_and_splits() -> tuple[list[dict[str, Any]], dict[str, Any]]:
    examples = [
        json.loads(line)
        for line in (DATASET_DIR / "examples.jsonl").read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    splits = json.loads((DATASET_DIR / "splits.json").read_text(encoding="utf-8"))
    return examples, splits


def _write_small_dataset(
    target: Path,
    examples: list[dict[str, Any]],
    splits: dict[str, Any],
) -> None:
    target.mkdir(parents=True, exist_ok=True)
    assignments = splits["assignments"]
    with (target / "examples.jsonl").open("w", encoding="utf-8") as handle:
        for example in examples:
            handle.write(json.dumps(example, ensure_ascii=False) + "\n")
    payload = {
        "schema": splits.get("schema", "microlot_splits_v1"),
        "seed": splits.get("seed", 42),
        "zero_leakage_ok": True,
        "assignments": {
            str(example["example_id"]): assignments[str(example["example_id"])]
            for example in examples
        },
    }
    (target / "splits.json").write_text(
        json.dumps(payload, sort_keys=True, indent=2) + "\n", encoding="utf-8"
    )


def test_load_microlot_and_zero_leakage() -> None:
    examples, splits = runner.load_dataset(DATASET_DIR)
    assert len(examples) == 500
    tracks = {track: 0 for track in ("duplication", "cost")}
    for example in examples:
        tracks[example["track"]] += 1
    assert tracks == {"duplication": 330, "cost": 170}
    assert sum(1 for example in examples if example["label"] == "F") == 93
    runner.validate_no_forced_f(examples)
    report = runner.check_zero_leakage(examples, splits)
    assert report["blocking_ok"] is True
    assert report["full"]["ok"] is True
    assert report["full"]["intersections"] == {}
    assert report["validation_test_overlap_count"] == 0
    assert report["scopes"]["validation"]["ok"] is True
    assert report["scopes"]["test"]["ok"] is True
    assert report["scopes"]["all_non_f"]["ok"] is True
    assert report["full"]["counts"]["test"] == 52
    assert report["full"]["counts"]["validation"] == 126
    assert report["full"]["counts"]["train"] == 322
    assert report["full"]["counts"]["quarantined"] == 0


def test_f_label_is_excluded_and_forced_negative_f_is_rejected(tmp_path: Path) -> None:
    examples, splits = _load_examples_and_splits()
    f_example = next(
        item for item in examples if item["track"] == "duplication" and item["label"] == "F"
    )
    assert runner.binary_truth_from_example(f_example, "strict") is None
    assert runner.binary_truth_from_example(f_example, "operational") is None

    forced = dict(f_example)
    forced["binary_label"] = False
    with pytest.raises(ForbiddenBinaryLabelError):
        runner.validate_no_forced_f([forced])
    with pytest.raises(ForbiddenBinaryLabelError):
        runner.binary_truth_from_example(forced, "strict")

    forced_negative_flag = dict(f_example)
    forced_negative_flag["is_negative"] = True
    with pytest.raises(ForbiddenBinaryLabelError):
        runner.validate_no_forced_f([forced_negative_flag])

    # Le runner doit echouer avant toute execution de binaire si un F est force.
    dataset = tmp_path / "forced_f_dataset"
    _write_small_dataset(dataset, [forced], splits)
    with pytest.raises(ForbiddenBinaryLabelError):
        runner.run_campaign(
            dataset_dir=dataset,
            sci_bin=tmp_path / "missing-sci-bin",
            out_path=tmp_path / "report.json",
            md_path=tmp_path / "report.md",
            n_resamples=10,
        )


def test_b1_b2_deterministic_manifest_and_b1_b10_report_without_gpu(
    tmp_path: Path,
) -> None:
    examples = [
        {
            "example_id": "dup-a-rename",
            "track": "duplication",
            "label": "A",
            "repo": "demo",
            "strategy": "rename_alpha",
            "near_dup_group": "g1",
            "pair_id": "p1",
            "left_source": "def f(x, y):\n    total = x + y\n    return total\n",
            "right_source": "def f(alpha, beta):\n    result = alpha + beta\n    return result\n",
            "left_function_source": "def f(x, y):\n    total = x + y\n    return total\n",
            "right_function_source": (
                "def f(alpha, beta):\n    result = alpha + beta\n    return result\n"
            ),
        },
        {
            "example_id": "dup-d-mutate",
            "track": "duplication",
            "label": "D",
            "repo": "demo",
            "strategy": "mutate_arithmetic",
            "near_dup_group": "g2",
            "pair_id": "p2",
            "left_source": "def g(x):\n    return x + 1\n",
            "right_source": "def g(x):\n    return x - 1\n",
            "left_function_source": "def g(x):\n    return x + 1\n",
            "right_function_source": "def g(x):\n    return x - 1\n",
        },
    ]
    first = runner.evaluate_b1_b2(examples)
    second = runner.evaluate_b1_b2(examples)

    def _stable(payload: dict[str, Any]) -> dict[str, Any]:
        return {
            eid: {
                baseline: {
                    key: value for key, value in record[baseline].items() if key != "elapsed_s"
                }
                for baseline in ("B1", "B2")
            }
            for eid, record in payload.items()
        }

    assert _stable(first) == _stable(second)
    assert first["dup-a-rename"]["B1"]["prediction"] is False
    assert first["dup-a-rename"]["B2"]["prediction"] is True
    assert first["dup-a-rename"]["B2"]["score"] == 1.0
    assert first["dup-d-mutate"]["B1"]["prediction"] is False
    assert first["dup-d-mutate"]["B2"]["prediction"] is False

    fake_sci_bin = tmp_path / "sci-fake"
    fake_sci_bin.write_bytes(b"fake-binary-for-manifest-digest")
    dataset = tmp_path / "dataset"
    dataset.mkdir()
    (dataset / "examples.jsonl").write_text("{}\n", encoding="utf-8")
    (dataset / "splits.json").write_text('{"assignments": {}}\n', encoding="utf-8")
    splits_payload = {"schema": "microlot_splits_v1", "seed": 42}
    manifest_a = runner.build_run_manifest(
        dataset, splits_payload, fake_sci_bin, {"frontend": "py1", "ir": "1"}
    )
    manifest_b = runner.build_run_manifest(
        dataset, splits_payload, fake_sci_bin, {"frontend": "py1", "ir": "1"}
    )
    assert manifest_a == manifest_b
    assert runner.verify_campaign_manifest(manifest_a) is True
    assert manifest_a["hardware"]["gpu"] is None
    assert manifest_a["hardware"]["gpu_budget_usd"] == 0.0
    assert manifest_a["quotas"]["gpu_budget_usd"] == 0.0

    summaries = {
        "B1": {
            "coverage": 1.0,
            "reason": "test",
            "score": 0.5,
            "metrics": {"strict_micro": {"f1": 0.5}},
            "elapsed_s": 0.01,
            "evaluated_count": 2,
        },
        "B2": {
            "coverage": 1.0,
            "reason": "test",
            "score": 0.75,
            "metrics": {"strict_micro": {"f1": 0.75}},
            "elapsed_s": 0.02,
            "evaluated_count": 2,
        },
        "B3": {
            "coverage": 1.0,
            "reason": "test",
            "score": 0.8,
            "metrics": {"strict_micro": {"f1": 0.8}},
            "elapsed_s": 0.03,
            "evaluated_count": 2,
        },
    }
    baseline_report = runner.build_b1_b10_report(2, summaries, str(manifest_a["manifest_sha256"]))
    rows = baseline_report.to_dict()["rows"]
    assert [row["id"] for row in rows] == [f"B{i}" for i in range(1, 11)]
    assert [row["status"] for row in rows[:3]] == ["measured"] * 3
    assert all(row["status"] == "inapplicable" for row in rows[3:])
    assert all(row["inapplicability_code"] for row in rows[3:])
    assert all(row["evaluated_count"] == 0 for row in rows[3:])
    assert all(row["coverage"] == 0.0 for row in rows[3:])
    assert "B10" in baseline_report.to_markdown()


def test_runner_integration_small_sample_with_sci_bin_and_z3(tmp_path: Path) -> None:
    if not SCI_BIN.is_file():
        pytest.skip(f"binaire Rust fige absent: {SCI_BIN}")
    env = dict(os.environ)
    local_bin = Path.home() / ".local" / "bin"
    env["PATH"] = str(local_bin) + os.pathsep + env.get("PATH", "")
    if not shutil.which("z3", path=env["PATH"]):
        pytest.skip("z3 absent du PATH")

    examples, splits = _load_examples_and_splits()
    assignments = splits["assignments"]
    duplication = [item for item in examples if item["track"] == "duplication"]
    cost = [item for item in examples if item["track"] == "cost"]

    validation_dup = next(
        item
        for item in duplication
        if assignments[item["example_id"]] == "validation" and item["label"] in ("A", "D")
    )
    test_dup = next(
        item
        for item in duplication
        if assignments[item["example_id"]] == "test" and item["label"] in ("A", "D")
    )
    cost_constant = next(
        item
        for item in cost
        if item.get("template") == "already_optimal_constant"
        and assignments[item["example_id"]] == "test"
    )
    cost_linear = next(
        item
        for item in cost
        if item.get("template") == "already_optimal_linear"
        and assignments[item["example_id"]] == "validation"
    )
    subset = [validation_dup, test_dup, cost_constant, cost_linear]
    dataset = tmp_path / "small_microlot"
    _write_small_dataset(dataset, subset, splits)
    out_path = tmp_path / "baselines_report.json"
    md_path = tmp_path / "phase2-baselines-microlot.md"
    proc = subprocess.run(
        [
            sys.executable,
            "-m",
            "sci_bench.runner",
            "--dataset",
            str(dataset),
            "--sci-bin",
            str(SCI_BIN),
            "--out",
            str(out_path),
            "--md",
            str(md_path),
            "--bootstrap-resamples",
            "50",
        ],
        cwd=str(ML_DIR),
        env=env,
        capture_output=True,
        text=True,
        timeout=120,
        check=False,
    )
    assert proc.returncode == 0, proc.stderr
    assert out_path.is_file()
    assert md_path.is_file()
    report = json.loads(out_path.read_text(encoding="utf-8"))
    assert report["campaign_manifest_valid"] is True
    assert report["leakage"]["blocking_ok"] is True
    assert "Z3 version" in report["campaign_manifest"]["versions"]["z3"]
    rows = report["baseline_report"]["rows"]
    assert [row["id"] for row in rows] == [f"B{i}" for i in range(1, 11)]
    assert len(report["slices"]["validation"]["baselines"]) == 4
    assert report["slices"]["test"]["baselines"]["B3"]["binary_strict"]["micro"]["n_eligible"] >= 1
    assert report["baselines_b3_g4"]["proof_stats"]["attempts"] >= 2
    assert report["cost"]["overall"]["n_examples"] == 2
    assert report["cost"]["overall"]["cost_metrics_cpu"]["n_eligible"] == 2
    markdown = md_path.read_text(encoding="utf-8")
    assert "Tableau comparatif B1–B10" in markdown
    assert "Courbe de dégradation" in markdown

    # Verification formelle Z3 reelle sur une paire de cout entiere simple.
    session = runner.SciSession(SCI_BIN)
    work = tmp_path / "z3_repo"
    work.mkdir()
    _, mapping = runner.index_items_in_batches(work, "z3check", [cost_constant], session, 3000)
    batch = mapping[str(cost_constant["example_id"])]
    assert batch.snapshot_id is not None
    left_spec = batch.specs[(str(cost_constant["example_id"]), "left")]
    right_spec = batch.specs[(str(cost_constant["example_id"]), "right")]
    assert left_spec.start_byte is not None and right_spec.start_byte is not None
    response = session.invoke(
        batch.root,
        "prove-equivalence",
        {
            "repo": "app",
            "snapshot_id": batch.snapshot_id,
            "left": {
                "path": left_spec.path,
                "start_byte": left_spec.start_byte,
                "end_byte": left_spec.end_byte,
            },
            "right": {
                "path": right_spec.path,
                "start_byte": right_spec.start_byte,
                "end_byte": right_spec.end_byte,
            },
            "timeout_ms": 10000,
        },
        timeout_ms=10000,
    )
    assert response["ok"] is True
    payload = response["payload"]
    assert payload is not None
    assert payload["data"]["relation"] == "equal"
    assert payload["data"]["backend"] == "z3"
