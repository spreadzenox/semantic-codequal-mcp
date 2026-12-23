from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import pytest

import sci_data.microlot as microlot
from sci_data import collector
from sci_data.collector import ALLOWED_SPDX, LicenseAudit
from sci_data.microlot import (
    SimulatedCrashError,
    extra_zero_leakage_check,
    run_campaign,
    run_queue_resume_check,
)
from sci_data.splits import verify_zero_leakage
from sci_ml_jobs.manifest import verify_manifest

REPO_ROOT = Path(__file__).resolve().parents[2]
MICROLOT_DIR = REPO_ROOT / "data" / "microlot_v1"

REQUIRED_EXAMPLE_FIELDS = {
    "example_id",
    "repo",
    "commit",
    "spdx",
    "file_path",
    "function_id",
    "chunk_id",
    "parent_function_id",
    "pair_ids",
    "problem_family",
    "stratum",
    "is_business_code",
    "resolution_level",
    "track",
    "label",
    "cost_truth",
    "oracle_trace",
    "tool_versions",
}


class _FakeImage:
    def __init__(self, image: str = "python:3.13-alpine") -> None:
        self.image = image
        self.digest = "sha256:fake-oracle-image"
        self.available = True
        self.pulled = False


class _FakeOracle:
    image = "python:3.13-alpine"

    def ensure_image(self) -> _FakeImage:
        return _FakeImage(self.image)


def _fake_semantic_pair(
    left: str,
    right: str,
    *,
    left_name: str | None = None,
    right_name: str | None = None,
    oracle: Any = None,
    **_: Any,
) -> dict[str, Any]:
    label = "A" if left.strip() and right.strip() else "F"
    return {
        "axis": "semantic",
        "label": label,
        "reason": "fake sandbox semantic for orchestration test",
        "oracle_trace": {
            "axis": "semantic",
            "infra_ok": True,
            "left": {"container_name": "fake-left", "timed_out": False},
            "right": {"container_name": "fake-right", "timed_out": False},
        },
        "cost_truth": None,
    }


def _fake_cost_pair(
    reference: str,
    candidate: str,
    *,
    reference_name: str | None = None,
    candidate_name: str | None = None,
    sizes: tuple[int, ...] = (64, 256, 1024),
    oracle: Any = None,
    **_: Any,
) -> dict[str, Any]:
    improvable = "list(range(n))" in candidate
    truth = {
        "sizes": list(sizes),
        "complexity_class": "O(n^2)" if improvable else "O(n)",
        "reference_complexity_class": "O(n)",
        "memory_complexity_class": "O(n)",
        "reference_memory_class": "O(n)",
        "optimality": "improvable" if improvable else "already_optimal",
        "already_optimal": not improvable,
        "optimality_gap": 10.0 if improvable else 0.0,
        "gap_details": {
            "complexity_rank_gap": 2 if improvable else 0,
            "time_ratio_largest_n": 11.0 if improvable else 1.0,
            "peak_memory_ratio_largest_n": 1.0,
        },
        "fit": {},
        "reference": {"complexity_class": "O(n)", "fit": {}, "measurements": {}},
        "candidate": {
            "complexity_class": truth_class(improvable),
            "fit": {},
            "measurements": {},
        },
        "measurements": {"reference": {}, "candidate": {}},
    }
    return {
        "axis": "cost",
        "label": "A",
        "reason": "fake sandbox cost for orchestration test",
        "oracle_trace": {
            "axis": "cost",
            "infra_ok": True,
            "reference": {"container_name": "fake-ref", "timed_out": False},
            "candidate": {"container_name": "fake-cand", "timed_out": False},
        },
        "cost_truth": truth,
    }


def truth_class(improvable: bool) -> str:
    return "O(n^2)" if improvable else "O(n)"


def _make_prepared_work(base: Path) -> Path:
    work = base / "work"
    sources = work / "sources"
    repos: dict[str, Any] = {}
    for index, spec in enumerate(collector.DEFAULT_REPOS):
        name = spec["name"]
        repo_dir = sources / name / "pkg"
        repo_dir.mkdir(parents=True, exist_ok=True)
        (repo_dir / f"{name}_sample.py").write_text(
            f"def process_{index}(x: int, values: list[int]) -> int:\n"
            "    total = x + 1\n"
            "    for item in values:\n"
            "        if item > total:\n"
            "            total = item\n"
            "    return total\n",
            encoding="utf-8",
        )
        audit = LicenseAudit(
            repo=name,
            spdx="MIT",
            source_path="LICENSE",
            resolved=True,
            quarantined=False,
            reason="licence permissive verifiee: MIT",
        )
        repos[name] = {
            "slug": spec["slug"],
            "url": spec["url"],
            "commit": spec["commit"],
            "requested_commit": spec["commit"],
            "commit_verified": True,
            "spdx": "MIT",
            "license_audit": audit.to_dict(),
            "source_dir": f"sources/{name}",
            "quarantined": False,
            "stats": {"files_copied": 1, "files_excluded": 0},
            "excluded_files": {},
        }
    manifest = {
        "repos": repos,
        "allowed_spdx": list(ALLOWED_SPDX),
        "repos_count": len(repos),
        "admitted_repos": sorted(repos),
        "quarantined_repos": [],
    }
    (work / "repos_manifest.json").write_text(
        json.dumps(manifest, indent=2, sort_keys=True), encoding="utf-8"
    )
    return work


def test_queue_resume_check_detects_no_duplicate(tmp_path: Path) -> None:
    result = run_queue_resume_check(tmp_path)
    assert result["passed"] is True
    assert result["simulated_crash"] is True
    assert result["checkpoint_preserved"] is True
    assert result["attempts"] == 2
    assert result["duplicate_logical_jobs"] == 0
    assert result["final_status"] == "done"


def test_mini_microlot_generation_and_resume_without_duplicates(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(microlot, "evaluate_semantic_pair", _fake_semantic_pair)
    monkeypatch.setattr(microlot, "evaluate_cost_pair", _fake_cost_pair)
    data_root = tmp_path / "data"
    work = _make_prepared_work(data_root)
    output = data_root / "microlot_v1"
    common = dict(
        output_dir=output,
        work_dir=work,
        total_semantic=4,
        total_cost=2,
        workers=2,
        oracle_engine=_FakeOracle(),
        data_root=data_root,
        repo_root=REPO_ROOT,
        allow_clone=False,
    )
    with pytest.raises(SimulatedCrashError):
        run_campaign(simulate_crash_after=1, **common)
    assert not (output / "report.json").exists()

    report = run_campaign(resume=True, **common)
    assert report["total_examples"] == 6
    assert report["zero_leakage_ok"] is True
    assert report["quarantined_count"] == 0
    assert report["unresolved_license_count"] == 0
    assert report["f_labeled_negative_count"] == 0
    assert report["non_infra_completion_rate"] == 1.0
    assert report["real_code_fraction"] >= 0.60
    assert report["validation_errors"] == []
    assert report["resume_test"]["passed"] is True
    recovery = report["pipeline_recovery"]
    assert recovery["jobs_total"] == 6
    recovered_steps = {item["step"] for item in recovery["recovered_multi_attempt_jobs"]}
    assert "oracle_dup" in recovered_steps
    assert recovery["status_counts"]["done"] == 6
    assert recovery["status_counts"]["running"] == 0

    examples = [
        json.loads(line)
        for line in (output / "examples.jsonl").read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    assert len(examples) == 6
    assert len({example["example_id"] for example in examples}) == 6
    assert all(set(example) >= REQUIRED_EXAMPLE_FIELDS for example in examples)
    assert {example["track"] for example in examples} == {"duplication", "cost"}
    assert {example["resolution_level"] for example in examples} >= {0, 1, 2, 3}
    splits = json.loads((output / "splits.json").read_text(encoding="utf-8"))
    leakage = verify_zero_leakage(splits["assignments"], examples)
    assert leakage.ok is True
    assert leakage.quarantined_count == 0
    assert splits["zero_leakage_ok"] is True
    assert extra_zero_leakage_check(examples, splits["assignments"])["ok"] is True
    manifest = verify_manifest(output / "manifest.json", output)
    assert manifest["metrics"]["seed"] == 42
    assert manifest["metrics"]["commits"]

    noop = run_campaign(resume=True, **common)
    assert noop.get("_resume_noop") is True

    verified = run_campaign(verify_only=True, **common)
    assert verified["total_examples"] == 6


@pytest.mark.skipif(not MICROLOT_DIR.is_dir(), reason="microlot_v1 pas encore genere")
def test_real_microlot_v1_report_splits_manifest() -> None:
    report_path = MICROLOT_DIR / "report.json"
    if not report_path.is_file():
        pytest.skip("microlot_v1/report.json absent")
    report = json.loads(report_path.read_text(encoding="utf-8"))
    assert report["total_examples"] == 500
    assert report["non_infra_completion_rate"] >= 0.95
    assert report["real_code_fraction"] >= 0.60
    assert report["zero_leakage_ok"] is True
    assert report["quarantined_count"] == 0
    assert report["unresolved_license_count"] == 0
    assert report["f_labeled_negative_count"] == 0
    assert report["resume_test"]["passed"] is True
    assert report["data_disk"]["within_limit"] is True
    assert set(report["label_distribution"]) == {"A", "B", "C", "D", "E", "F"}
    assert sum(report["label_distribution"].values()) == 500
    assert report["cost_distribution"]["optimality"]["already_optimal"] > 0
    assert report["cost_distribution"]["optimality"]["improvable"] > 0

    manifest = verify_manifest(MICROLOT_DIR / "manifest.json", MICROLOT_DIR)
    manifest_files = {entry["path"] for entry in manifest["files"]}
    assert {"examples.jsonl", "splits.json"} <= manifest_files
    assert manifest["metrics"]["seed"] == 42
    assert manifest["metrics"]["commits"]
    assert manifest["metrics"]["licenses"]

    examples = [
        json.loads(line)
        for line in (MICROLOT_DIR / "examples.jsonl").read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    assert len(examples) == 500
    assert len({example["example_id"] for example in examples}) == 500
    for example in examples:
        assert set(example) >= REQUIRED_EXAMPLE_FIELDS
        assert example["spdx"] in {"MIT", "BSD-3-Clause", "Apache-2.0"}
        assert example["is_business_code"] is True
        if example["track"] == "cost":
            assert isinstance(example["cost_truth"], dict)
            assert example["cost_truth"]["optimality"] in {
                "already_optimal",
                "improvable",
            }
        if example["label"] == "F":
            assert example["binary_label"] is None
            assert example["is_negative"] is False
    splits = json.loads((MICROLOT_DIR / "splits.json").read_text(encoding="utf-8"))
    leakage = verify_zero_leakage(splits["assignments"], examples)
    assert leakage.ok is True
    assert leakage.quarantined_count == 0
    assert splits["zero_leakage_ok"] is True
    assert extra_zero_leakage_check(examples, splits["assignments"])["ok"] is True
    assert splits["counts"]["quarantined"] == 0
