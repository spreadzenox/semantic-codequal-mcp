from __future__ import annotations

import json
import os
import subprocess
from pathlib import Path
from typing import Any

import pytest

from sci_data.collector import CodeUnit
from sci_data.git_miner import mine_repository_history
from sci_data.poc_pipeline import (
    MAX_REPO_SHARE,
    REAL_CODE_MIN_FRACTION,
    build_splits_payload,
    run_pipeline,
    select_balanced_units,
    validate_dataset_report,
)
from sci_data.splits import verify_zero_leakage
from sci_ml_jobs.manifest import verify_manifest

REPO_ROOT = Path(__file__).resolve().parents[2]
POC_DIR = REPO_ROOT / "data" / "poc_v1"

MIT_TEXT = """MIT License

Copyright (c) 2026 Example

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND.
"""


def _git(repo: Path, *args: str) -> None:
    env = {
        **os.environ,
        "GIT_AUTHOR_NAME": "tester",
        "GIT_AUTHOR_EMAIL": "tester@example.invalid",
        "GIT_COMMITTER_NAME": "tester",
        "GIT_COMMITTER_EMAIL": "tester@example.invalid",
    }
    proc = subprocess.run(
        ["git", "-C", str(repo), *args],
        capture_output=True,
        text=True,
        env=env,
        check=False,
    )
    assert proc.returncode == 0, proc.stderr


def test_git_miner_extracts_refactor_and_perf_locally(tmp_path: Path) -> None:
    repo = tmp_path / "repo"
    repo.mkdir()
    _git(repo, "init", "-q", "-b", "main")
    (repo / "LICENSE").write_text(MIT_TEXT, encoding="utf-8")
    (repo / "mod.py").write_text(
        "def compute(values: list[int]) -> int:\n"
        "    total = 0\n"
        "    for value in values:\n"
        "        if value > 0:\n"
        "            total += value\n"
        "    return total\n"
        "\n"
        "\n"
        "def double(x: int) -> int:\n"
        "    return x * 2\n",
        encoding="utf-8",
    )
    _git(repo, "add", ".")
    _git(repo, "commit", "-q", "-m", "base implementation")
    (repo / "mod.py").write_text(
        "def _positive(value: int) -> int:\n"
        "    return value if value > 0 else 0\n"
        "\n"
        "\n"
        "def compute(items: list[int]) -> int:\n"
        "    total = 0\n"
        "    for item in items:\n"
        "        total += _positive(item)\n"
        "    return total\n"
        "\n"
        "\n"
        "def double(x: int) -> int:\n"
        "    return x * 2\n",
        encoding="utf-8",
    )
    _git(repo, "add", ".")
    _git(repo, "commit", "-q", "-m", "refactor: extract positive helper")
    (repo / "mod.py").write_text(
        "def _positive(value: int) -> int:\n"
        "    return value if value > 0 else 0\n"
        "\n"
        "\n"
        "def compute(items: list[int]) -> int:\n"
        "    total = 0\n"
        "    for item in items:\n"
        "        total += _positive(item)\n"
        "    return total\n"
        "\n"
        "\n"
        "def double(x: int) -> int:\n"
        "    return x + x\n",
        encoding="utf-8",
    )
    _git(repo, "add", ".")
    _git(repo, "commit", "-q", "-m", "perf: optimize double")
    work = tmp_path / "work"
    mined = mine_repository_history(
        str(repo), work, repo_name="demo", slug="demo/demo", max_pairs=50
    )
    strategies = {item["strategy"] for item in mined["candidates"]}
    categories = {item["category"] for item in mined["candidates"]}
    assert "extract_helper" in strategies
    assert "perf_optimize" in strategies
    assert {"refactor", "perf"} <= categories
    assert mined["stats"]["license_rejections"] == 0
    for candidate in mined["candidates"]:
        assert candidate["license_parent"]["resolved"] is True
        assert candidate["license_child"]["resolved"] is True
        assert candidate["metadata"]["old_resolved"] is True or candidate[
            "metadata"
        ]["old_resolved"] is False
    assert mined["candidates"]
    assert any(
        item["metadata"].get("extraction", {}).get("helper_name") == "_positive"
        for item in mined["candidates"]
    )
    # Le clone brut (.git) est supprime immediatement apres extraction.
    assert not (work / "clone-demo").exists()
    assert not list(work.glob("**/.git"))


def _make_unit(repo: str, index: int, *, lines: int, nested: bool) -> CodeUnit:
    body = ["    total = x"]
    if nested:
        body.append("    for item in range(x):")
        body.append("        if item > 0:")
        body.append("            total += item")
    while len(body) < lines:
        body.append(f"    total += {index}")
    body.append("    return total")
    source = "def func(values: int) -> int:\n" + "\n".join(body) + "\n"
    function_id = f"{repo}:commit{index:02d}:mod{index}.py:func#{index:04d}"
    return CodeUnit(
        repo=repo,
        commit="a" * 40,
        spdx="MIT",
        file_path=f"pkg/mod_{index}.py",
        function_id=function_id,
        chunk_id=f"{function_id}:full",
        parent_function_id=None,
        name="func",
        qualname="func",
        kind="function",
        source=source,
        start_line=1,
        end_line=len(body) + 1,
        stratum="oss_function",
        is_business_code=True,
        is_async=False,
        chunk_kind=None,
        module_file=f"pkg/mod_{index}.py",
    )


def test_select_balanced_units_respects_fifteen_percent_cap() -> None:
    units: list[CodeUnit] = []
    for repo_idx in range(12):
        repo = f"repo{repo_idx:02d}"
        for index in range(25):
            units.append(
                _make_unit(
                    repo,
                    repo_idx * 100 + index,
                    lines=8 + (index % 7) * 5,
                    nested=index % 3 == 0,
                )
            )
    first = select_balanced_units(units, target=120, max_share=MAX_REPO_SHARE)
    second = select_balanced_units(units, target=120, max_share=MAX_REPO_SHARE)
    assert first["selected_count"] == 120
    assert first["selected_count"] == second["selected_count"]
    assert [unit.function_id for unit in first["units"]] == [
        unit.function_id for unit in second["units"]
    ]
    assert first["max_repo_share"] <= MAX_REPO_SHARE + 1e-9
    counts: dict[str, int] = {}
    for unit in first["units"]:
        counts[unit.repo] = counts.get(unit.repo, 0) + 1
    for count in counts.values():
        assert count / first["selected_count"] <= MAX_REPO_SHARE + 1e-9
    assert len(counts) == 12
    assert first["strata_counts"]


def _example(
    index: int,
    repo: str,
    *,
    is_real: bool,
    label: str = "C",
) -> dict[str, Any]:
    function_id = f"{repo}:c:mod.py:func_{index}#{index:06d}"
    pair_id = f"pair:{repo}:{index}"
    split_safe = index % 4000
    return {
        "example_id": f"ex-{repo}-{index:04d}",
        "repo": repo,
        "canonical_repo": repo,
        "commit": f"{repo}-commit",
        "file_path": f"pkg/mod_{split_safe}.py",
        "function_id": function_id,
        "left_function_id": function_id,
        "right_function_id": function_id,
        "pair_id": pair_id,
        "problem_family": f"{repo}:family",
        "transform_origin": f"{repo}:strategy:{index % 4}",
        "code_hash": f"{repo}-hash-{index}",
        "ir_hash": f"{repo}-ir-{index}",
        "near_dup_group": f"{repo}:near-{index}",
        "stratum": "python_oss",
        "track": "duplication",
        "axis": "duplication",
        "label": label,
        "raw_label": label,
        "resolution_level": 3,
        "is_business_code": True,
        "is_real_code": is_real,
        "spdx": "MIT",
        "is_negative": label in {"D", "E"},
        "binary_label": True if label == "A" else (False if label == "D" else None),
        "ancestor_ids": [function_id, pair_id],
        "ancestor_function_ids": [function_id, pair_id],
    }


def test_splits_zero_leakage_and_validation_subsplits() -> None:
    examples = []
    for repo_idx in range(20):
        repo = f"repo{repo_idx}"
        for index in range(10):
            examples.append(
                _example(
                    repo_idx * 100 + index,
                    repo,
                    is_real=index < 16,
                    label="C" if index % 3 else "D",
                )
            )
    payload = build_splits_payload(examples, seed=42)
    assert payload["zero_leakage_ok"] is True
    assert payload["quarantined_count"] == 0
    assert payload["leakage_report"]["ok"] is True
    assert payload["leakage_report"]["intersections"] == {}
    assert sum(payload["counts"][split] for split in ("train", "validation", "test")) == len(
        examples
    )
    assert payload["counts"]["quarantined"] == 0
    assert payload["validation_subsplits"]["subsplits"] == [
        "tune",
        "calib_temp",
        "calib_conformal",
        "audit",
    ]
    validation_ids = set(payload["splits"]["validation"])
    sub_assignments = payload["validation_subsplits"]["assignments"]
    assert set(sub_assignments.keys()) == validation_ids
    assert set(sub_assignments.values()) <= {
        "tune",
        "calib_temp",
        "calib_conformal",
        "audit",
    }
    assert sum(payload["validation_subsplits"]["counts"].values()) == len(validation_ids)
    assert all(
        count > 0 for count in payload["validation_subsplits"]["counts"].values()
    )
    report = verify_zero_leakage(
        payload["assignments"],
        examples,
        target_ratios=payload["ratios"],
        raise_on_leak=True,
    )
    assert report.ok is True
    assert report.quarantined_count == 0


def test_real_poc_report_and_resume(tmp_path: Path) -> None:
    report_path = POC_DIR / "report.json"
    if not report_path.is_file():
        pytest.skip("data/poc_v1 absent (pipeline non execute dans cet environnement)")
    report = json.loads(report_path.read_text(encoding="utf-8"))
    assert validate_dataset_report(report) == []
    assert report["schema"] == "poc_v1"
    assert 12_000 <= report["total_examples"] <= 20_000
    assert report["real_code_fraction"] >= REAL_CODE_MIN_FRACTION
    for value in report["real_code_fraction_by_split"].values():
        assert value is not None and value >= REAL_CODE_MIN_FRACTION
    assert report["zero_leakage"]["ok"] is True
    assert report["quarantined_count"] == 0
    assert report["unresolved_license_count"] == 0
    assert report["f_labeled_negative_count"] == 0
    assert report["duplication"]["total"] >= 3_000
    assert report["duplication"]["negative_fraction_non_f"] >= 0.25
    assert report["cost"]["total"] >= 1_200
    assert report["cost"]["optimality"]["already_optimal"] >= 450
    assert report["degradation"]["linked_complete_chains"] >= 250
    assert report["degradation"]["lines"] >= 1_000
    assert report["dataset"]["max_repo_share"] <= MAX_REPO_SHARE + 1e-9
    assert report["dataset"]["source_units"] >= 5_500
    assert set(report["validation_subsplits"]["subsplits"]) == {
        "tune",
        "calib_temp",
        "calib_conformal",
        "audit",
    }
    assert report["data_disk"]["within_limit"] is True
    assert verify_manifest(POC_DIR / "manifest.json", POC_DIR)
    # Reprise idempotente: aucun re-clone ni re-evaluation, retour rapide noop.
    resumed = run_pipeline(
        output_dir=POC_DIR,
        work_dir=tmp_path / "unused-work",
        resume=True,
        verify_only=False,
        repo_root=REPO_ROOT,
        cleanup_work=False,
    )
    assert resumed["_resume_noop"] is True
    assert resumed["total_examples"] == report["total_examples"]
    verified = run_pipeline(
        output_dir=POC_DIR,
        work_dir=tmp_path / "unused-work",
        verify_only=True,
        repo_root=REPO_ROOT,
    )
    assert verified["_manifest_verified"] is True
    assert verified["_leakage_verified"]["ok"] is True


def test_real_poc_examples_and_splits_consistency() -> None:
    examples_path = POC_DIR / "examples.jsonl"
    splits_path = POC_DIR / "splits.json"
    manifest_path = POC_DIR / "manifest.json"
    if not (examples_path.is_file() and splits_path.is_file() and manifest_path.is_file()):
        pytest.skip("data/poc_v1 absent")
    splits = json.loads(splits_path.read_text(encoding="utf-8"))
    examples = [
        json.loads(line)
        for line in examples_path.read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    assert len(examples) == len({example["example_id"] for example in examples})
    assert splits["zero_leakage_ok"] is True
    assert splits["quarantined_count"] == 0
    assignments = splits["assignments"]
    assert set(assignments) == {example["example_id"] for example in examples}
    for example in examples:
        assert example["label"] in {"A", "B", "C", "D", "E", "F"}
        assert example["raw_label"] in {"A", "B", "C", "D", "E", "F"}
        if example["label"] == "F":
            assert example["is_negative"] is False
            assert example["binary_label"] is None
        assert example["spdx"] in {"MIT", "BSD-3-Clause", "Apache-2.0"}
    # Chaines R3->R2->R1->R0 liees au meme function_id et au meme split.
    chains: dict[str, list[dict[str, Any]]] = {}
    for example in examples:
        if example["axis"] == "degradation":
            chains.setdefault(example["pair_id"], []).append(example)
    assert len(chains) >= 250
    for chain in chains.values():
        assert len(chain) == 4
        assert {item["resolution_level"] for item in chain} == {0, 1, 2, 3}
        assert len({item["function_id"] for item in chain}) == 1
        assert len({assignments[item["example_id"]] for item in chain}) == 1
    # Validation sub-splits disjoints et complets.
    validation_ids = set(splits["splits"]["validation"])
    sub_assignments = splits["validation_subsplits"]["assignments"]
    assert set(sub_assignments) == validation_ids
    assert sum(splits["validation_subsplits"]["counts"].values()) == len(validation_ids)
