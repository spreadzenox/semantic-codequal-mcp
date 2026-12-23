from __future__ import annotations

import json
import subprocess
from pathlib import Path
from typing import Any

import pytest

from sci_data_v2.oss_catalog import build_curated_catalog
from sci_data_v2.oss_miner import (
    DiskBudgetExceeded,
    DiskGuard,
    MinerError,
    MinerQueue,
    build_intra_fragment_helper_pair,
    classify_clone_type,
    clone_shallow_no_checkout,
    mine_catalog_parallel,
    mine_repository,
    purge_clone,
    purge_stale_clones,
)

MIT_LICENSE = (
    "MIT License\n"
    "Permission is hereby granted, free of charge, to any person obtaining a copy "
    "of this software.\n"
    "THE SOFTWARE IS PROVIDED AS IS.\n"
)


def _git(cwd: Path, *args: str) -> str:
    proc = subprocess.run(
        ["git", *args],
        cwd=cwd,
        check=True,
        capture_output=True,
        text=True,
    )
    return proc.stdout.strip()


def _make_fixture_repo(root: Path) -> Path:
    repo = root / "fixture_repo"
    repo.mkdir(parents=True)
    _git(repo, "init", "-q")
    _git(repo, "config", "user.email", "worker@example.test")
    _git(repo, "config", "user.name", "worker")
    (repo / "LICENSE").write_text(MIT_LICENSE, encoding="utf-8")
    (repo / "mod.py").write_text(
        "def sum_even(values: list[int]) -> int:\n"
        "    total = 0\n"
        "    for value in values:\n"
        "        if value % 2 == 0:\n"
        "            total += value\n"
        "    return total\n"
        "\n"
        "def count_words(text: str) -> int:\n"
        "    return len(text.split())\n"
        "\n"
        "def clamp(value: int, low: int, high: int) -> int:\n"
        "    if value < low:\n"
        "        return low\n"
        "    if value > high:\n"
        "        return high\n"
        "    return value\n",
        encoding="utf-8",
    )
    _git(repo, "add", ".")
    _git(repo, "commit", "-qm", "initial import")
    (repo / "mod.py").write_text(
        "def sum_even(values: list[int]) -> int:\n"
        "    return sum(value for value in values if value % 2 == 0)\n"
        "\n"
        "def count_words(text: str) -> int:\n"
        "    return len(text.split())\n"
        "\n"
        "def clamp(value: int, low: int, high: int) -> int:\n"
        "    if value < low:\n"
        "        return low\n"
        "    if value > high:\n"
        "        return high\n"
        "    return value\n",
        encoding="utf-8",
    )
    _git(repo, "add", ".")
    _git(repo, "commit", "-qm", "perf: optimize even sum loop")
    (repo / "mod.py").write_text(
        "def sum_even(values: list[int]) -> int:\n"
        "    return sum(value for value in values if value % 2 == 0)\n"
        "\n"
        "def _parts(text: str) -> list[str]:\n"
        "    return text.split()\n"
        "\n"
        "def count_words(text: str) -> int:\n"
        "    return len(_parts(text))\n"
        "\n"
        "def clamp(value: int, low: int, high: int) -> int:\n"
        "    if value < low:\n"
        "        return low\n"
        "    if value > high:\n"
        "        return high\n"
        "    return value\n",
        encoding="utf-8",
    )
    _git(repo, "add", ".")
    _git(repo, "commit", "-qm", "refactor: dedup extract helper")
    return repo


def test_clone_shallow_flags_purge_and_helper_extraction(tmp_path: Path) -> None:
    repo = _make_fixture_repo(tmp_path)
    clone_dir = tmp_path / "work" / "clone-local"
    head = clone_shallow_no_checkout(str(repo), clone_dir, depth=100)
    assert len(head) == 40
    assert (clone_dir / ".git").is_dir()
    # Le clone est --no-checkout: aucun fichier suivi extrait dans le worktree.
    assert not (clone_dir / "mod.py").exists()
    purge_clone(clone_dir)
    assert not clone_dir.exists()
    assert not (clone_dir / ".git").exists()
    # Nettoyage des clones orphelins d'un crash precedent.
    stale = tmp_path / "work" / "clone-stale"
    (stale / ".git").mkdir(parents=True)
    assert purge_stale_clones(tmp_path / "work") == 1
    assert not stale.exists()


def test_mine_repository_extracts_fragments_git_pairs_and_purges(tmp_path: Path) -> None:
    repo = _make_fixture_repo(tmp_path)
    work = tmp_path / "work"
    result = mine_repository(
        {"slug": "local/fixture", "url": str(repo), "spdx": "MIT"},
        work_dir=work,
        max_files=20,
        max_functions=50,
        max_fragments=50,
        max_dup_pairs=30,
        max_perf_pairs=20,
        max_git_commits=10,
        max_fragments_per_function=24,
        collect_candidates=True,
    )
    stats = result["stats"]
    assert stats["status"] == "done"
    assert stats["spdx"] == "MIT"
    assert stats["functions"] >= 3
    assert stats["fragments"] >= 1
    assert stats["clone_purged"] is True
    assert stats["license_reason"].startswith("licence permissive verifiee: MIT")
    assert stats["git_commits_matched"] >= 1
    assert stats["git_commits_audited"] >= 1
    assert stats["git_commits_rejected_license"] == 0
    assert stats["git_perf_pairs"] + stats["git_refactor_pairs"] >= 1
    assert not any(path.name.startswith("clone-") for path in work.iterdir())
    assert not list(work.rglob(".git"))
    candidates = result["dup_candidates"] + result["perf_candidates"]
    assert candidates
    templates = {item["template"] for item in candidates}
    assert any(template.startswith("oss_git_") for template in templates)
    for item in candidates:
        assert item["dataset"] in {"dup_v2", "perf_v2"}
        meta = item["metadata"]
        if "spdx_parent" in meta:
            assert meta["spdx_parent"] == "MIT"
            assert meta["spdx_child"] == "MIT"
    # Les paires de l'historique Git portent le double audit SPDX.
    git_items = [
        item
        for item in candidates
        if "spdx_parent" in item.get("metadata", {})
        and item["metadata"].get("source_kind") in {"git_perf", "git_refactor"}
    ]
    assert git_items
    assert stats["dup_candidates"] + stats["perf_candidates"] == len(candidates)


def test_mine_repository_rejects_license_mismatch_and_cleans(tmp_path: Path) -> None:
    repo = _make_fixture_repo(tmp_path)
    work = tmp_path / "work"
    result = mine_repository(
        {"slug": "local/wrong", "url": str(repo), "spdx": "Apache-2.0"},
        work_dir=work,
    )
    stats = result["stats"]
    assert stats["status"] == "license_rejected"
    assert stats["clone_purged"] is True
    assert stats["error"] is not None and "Apache-2.0" in stats["error"]
    assert not list(work.glob("clone-*"))
    # Depôt avec licence GPL -> rejete.
    gpl_repo = tmp_path / "gpl_repo"
    gpl_repo.mkdir()
    _git(gpl_repo, "init", "-q")
    _git(gpl_repo, "config", "user.email", "w@e.t")
    _git(gpl_repo, "config", "user.name", "w")
    (gpl_repo / "LICENSE").write_text(
        "GNU GENERAL PUBLIC LICENSE\nVersion 3, 29 June 2007\n", encoding="utf-8"
    )
    (gpl_repo / "m.py").write_text("def f(x):\n    return x\n", encoding="utf-8")
    _git(gpl_repo, "add", ".")
    _git(gpl_repo, "commit", "-qm", "init")
    rejected = mine_repository(
        {"slug": "local/gpl", "url": str(gpl_repo), "spdx": "MIT"}, work_dir=work
    )
    assert rejected["stats"]["status"] == "license_rejected"
    assert rejected["stats"]["spdx"] == "GPL-3.0-only"
    assert rejected["stats"]["clone_purged"] is True


def test_intra_fragment_helper_pair_and_clone_types() -> None:
    source = (
        "def compute(xs: list[int]) -> int:\n"
        "    total = 0\n"
        "    for x in xs:\n"
        "        if x > 0:\n"
        "            total += x * 2\n"
        "            total += 1\n"
        "    return total\n"
    )
    from sci_data_v2.fragment_extractor import extract_fragments

    fragments = extract_fragments(source)
    block = next(
        frag
        for frag in fragments
        if frag.kind in {"loop_body", "branch_body"}
        and frag.statement_count >= 2
        and frag.factorizable
    )
    built = build_intra_fragment_helper_pair(source, block.to_dict())
    assert built is not None
    left_src, right_src, left_name, right_name = built
    assert left_name == right_name == "compute"
    assert "_sci_frag_helper" in right_src
    left_ns: dict[str, Any] = {}
    right_ns: dict[str, Any] = {}
    exec(compile(left_src, "<left>", "exec"), left_ns)
    exec(compile(right_src, "<right>", "exec"), right_ns)
    for values in ([], [1], [-2, 3, 4]):
        assert left_ns["compute"](list(values)) == right_ns["compute"](list(values))
    assert classify_clone_type("def f(x):\n    return x\n", "def f(y):\n    return y\n") == "Type-2"
    assert classify_clone_type("def f(x):\n    return x\n", "def f(x):\n    return x\n") == "Type-1"
    assert (
        classify_clone_type(
            "def f(x):\n    return x + 1\n",
            "def f(x):\n    for _ in range(3):\n        x += 1\n    return x\n",
        )
        == "Type-4"
    )


def test_miner_queue_wal_crash_resume_and_leases(tmp_path: Path) -> None:
    db = tmp_path / "queue.sqlite3"
    queue = MinerQueue(db, max_attempts=3)
    assert queue.enqueue({"slug": "a/one", "url": "https://example.invalid/a"}) is True
    assert queue.enqueue({"slug": "a/one", "url": "https://example.invalid/a"}) is False
    queue.enqueue({"slug": "b/two", "url": "https://example.invalid/b"})
    assert queue.counts() == {"queued": 2}
    claimed = queue.claim("worker-1", lease_seconds=60)
    assert claimed is not None and claimed["slug"] == "a/one"
    assert claimed["attempt"] == 1
    queue.close()
    # Simulation crash: le job reste 'running' sur disque, nouvelle instance le requeue.
    reopened = MinerQueue(db, max_attempts=3)
    mode = reopened._conn.execute("PRAGMA journal_mode").fetchone()[0]
    assert str(mode).lower() == "wal"
    assert reopened.counts() == {"queued": 1, "running": 1}
    assert reopened.reset_running() == 1
    assert reopened.counts() == {"queued": 2}
    first = reopened.claim("worker-2", lease_seconds=1, now=1000.0)
    second = reopened.claim("worker-3", lease_seconds=1, now=1000.0)
    assert first is not None and second is not None
    assert {first["slug"], second["slug"]} == {"a/one", "b/two"}
    # Bail expire -> requeue et nouvel essai.
    assert reopened.recover_expired(now=1002.0) == 2
    again = reopened.claim("worker-4", lease_seconds=60, now=1003.0)
    assert again is not None
    assert again["attempt"] == 3
    reopened.complete(again["slug"], {"status": "done"})
    other = reopened.claim("worker-5", lease_seconds=60, now=1004.0)
    assert other is not None
    reopened.fail(other["slug"], "boom", retry=False)
    store = reopened.get_result(again["slug"])
    assert store is not None and store["status"] == "done"
    assert reopened.counts() == {"done": 1, "failed": 1}
    reopened.close()


def test_disk_guard_bounds_and_parallel_worker_limit(tmp_path: Path) -> None:
    with pytest.raises(MinerError):
        DiskGuard(tmp_path, max_data_gb=30.1)
    with pytest.raises(MinerError):
        DiskGuard(tmp_path, max_data_gb=0)
    guard = DiskGuard(tmp_path, max_data_gb=0.001)
    (tmp_path / "blob.bin").write_bytes(b"x" * 2_000_000)
    assert guard.used_gb() > 0
    with pytest.raises(DiskBudgetExceeded):
        guard.ensure_capacity()
    with pytest.raises(MinerError):
        mine_catalog_parallel([], output_dir=tmp_path / "out", max_workers=3)


def test_parallel_miner_pipeline_local_repo(tmp_path: Path) -> None:
    repo = _make_fixture_repo(tmp_path)
    out = tmp_path / "out"
    summary = mine_catalog_parallel(
        [{"slug": "local/parallel", "url": str(repo), "spdx": "MIT"}],
        output_dir=out,
        max_workers=2,
        max_files=10,
        max_functions=20,
        max_fragments=20,
        max_dup_pairs=10,
        max_perf_pairs=6,
        max_git_commits=4,
    )
    assert summary["counts"].get("done") == 1
    assert not summary["errors"]
    assert not list(out.rglob(".git"))
    assert not list(out.rglob("clone-*"))
    assert (out / "dup_candidates.jsonl").is_file()
    assert (out / "perf_candidates.jsonl").is_file()
    assert (out / "miner_queue.sqlite3").is_file()
    # Les sorties JSONL sont valides et contiennent des paires OSS reelles.
    dup_lines = [
        json.loads(line)
        for line in (out / "dup_candidates.jsonl").read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    assert dup_lines
    assert all(item["source"] == "oss" for item in dup_lines)


def test_curated_catalog_has_real_repositories() -> None:
    catalog = build_curated_catalog()
    assert any(repo.slug == "more-itertools/more-itertools" for repo in catalog)
    assert all(repo.url.startswith("https://github.com/") for repo in catalog)
