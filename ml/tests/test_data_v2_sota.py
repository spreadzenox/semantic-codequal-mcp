from __future__ import annotations

import io
import json
import math
import sqlite3
import stat
import subprocess
import tarfile
import zipfile
from pathlib import Path
from typing import Any

import pytest

from sci_data_v2.batched_oracle import (
    MAX_TASKS_PER_CONTAINER,
    MIN_TASKS_PER_CONTAINER,
    BatchedDockerOracle,
    BatchedOracleError,
    bootstrap_gain_labels,
    docker_available,
    find_pure_functions,
    image_available,
    is_pure_deterministic_source,
    isolation_contract,
)
from sci_data_v2.components import (
    SharedComponentRegistry,
    assign_six_way_splits,
    row_identity_tokens,
)
from sci_data_v2.fragment_extractor import (
    build_resolution_views,
    extract_source,
    has_oo_boilerplate_markers,
)
from sci_data_v2.oss_catalog import classify_spdx_strict, detect_spdx_extended
from sci_data_v2.oss_harvester import (
    CURATED_PYPI_PACKAGES,
    DiskBudgetExceeded,
    HarvestConfig,
    HarvestDiskGuard,
    HarvestQueue,
    HttpClient,
    clone_history_shallow,
    discover_candidates,
    extract_sources_from_archive,
    harvest,
    mine_git_history_repo,
    parse_simple_index_names,
    process_remote_candidate,
    run_sci_batch,
    strict_spdx_from_pypi,
)
from sci_data_v2.schema import (
    DATASET_DUP,
    DATASET_PERF,
    SPLITS,
)
from sci_data_v2.seeds import (
    discover_seed_dir,
    load_python_seed_records,
    load_seed_records,
    mix_seed_records,
    seed_stats,
)

MIT_TEXT = (
    "MIT License\n"
    "Permission is hereby granted, free of charge, to any person obtaining a copy "
    "of this software and associated documentation files.\n"
    "THE SOFTWARE IS PROVIDED AS IS, WITHOUT WARRANTY OF ANY KIND.\n"
)


def _make_targz(files: dict[str, str]) -> bytes:
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w:gz") as archive:
        for name, content in files.items():
            data = content.encode("utf-8")
            info = tarfile.TarInfo(name)
            info.size = len(data)
            archive.addfile(info, io.BytesIO(data))
    return buffer.getvalue()


def _make_whl(files: dict[str, str]) -> bytes:
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w", compression=zipfile.ZIP_DEFLATED) as archive:
        for name, content in files.items():
            archive.writestr(name, content)
    return buffer.getvalue()


SAMPLE_MODULE = """
def sum_even(values: list[int]) -> int:
    total = 0
    for value in values:
        if value % 2 == 0:
            total += value
    return total


def pure_affine(n: int) -> int:
    return n * 3 + 7
"""


class FakeArchiveClient(HttpClient):
    def __init__(self, *, archive_bytes: bytes | None = None, license: str = "MIT") -> None:
        super().__init__(timeout_s=2.0)
        self.archive_bytes = archive_bytes
        self.license = license
        self.calls: list[str] = []

    def get_json(self, url: str, *, timeout_s: float | None = None) -> tuple[int, dict[str, Any]]:
        self.calls.append(url)
        archive = self.archive_bytes or _make_targz(
            {
                "pkg-1.0/LICENSE": MIT_TEXT,
                "pkg-1.0/pkg/mod.py": SAMPLE_MODULE,
            }
        )
        return 200, {
            "info": {
                "name": "fakepkg",
                "version": "1.0",
                "license_expression": self.license,
                "license": None,
                "summary": "Fake permissive package",
                "project_urls": {"Home": "https://github.com/acme/fakepkg"},
                "classifiers": ["License :: OSI Approved :: MIT License"],
            },
            "urls": [
                {
                    "filename": "fakepkg-1.0.tar.gz",
                    "url": "https://files.example/fakepkg-1.0.tar.gz",
                    "packagetype": "sdist",
                    "size": len(archive),
                }
            ],
        }

    def stream_to_file(self, url: str, handle: Any, *, max_bytes: int) -> int:
        self.calls.append(url)
        data = self.archive_bytes or _make_targz(
            {
                "pkg-1.0/LICENSE": MIT_TEXT,
                "pkg-1.0/pkg/mod.py": SAMPLE_MODULE,
            }
        )
        if len(data) > max_bytes:
            raise RuntimeError("too large")
        handle.write(data)
        return len(data)

    def get(self, url: str, *, timeout_s: float | None = None) -> tuple[int, bytes]:
        self.calls.append(url)
        return 200, b""


def test_spdx_strict_allowlist_and_immediate_rejections() -> None:
    for spdx in (
        "MIT",
        "Apache-2.0",
        "BSD-2-Clause",
        "BSD-3-Clause",
        "ISC",
        "PSF-2.0",
        "0BSD",
        "Unlicense",
    ):
        assert classify_spdx_strict(spdx)[0] == spdx
    for rejected in (
        "GPL-3.0-only",
        "AGPL-3.0-or-later",
        "LGPL-2.1-only",
        "MPL-2.0",
        "Proprietary-Unknown",
        "MIT OR GPL-3.0-only",
        "",
    ):
        spdx, reason = classify_spdx_strict(rejected)
        assert spdx is None
        assert reason.startswith("rejete")
    assert strict_spdx_from_pypi({"license_expression": "MIT"})[0] == "MIT"
    assert strict_spdx_from_pypi({"license": "MIT License\nCopyright X"})[0] == "MIT"
    assert strict_spdx_from_pypi({"license": "GPL-3.0-only"})[0] is None
    assert strict_spdx_from_pypi({"license": "Unknown"})[0] is None
    assert (
        strict_spdx_from_pypi(
            {"license": None, "classifiers": ["License :: OSI Approved :: BSD License"]}
        )[0]
        == "BSD-3-Clause"
    )
    assert detect_spdx_extended("GNU GENERAL PUBLIC LICENSE\nVersion 3") == "GPL-3.0-only"


def test_archive_streaming_extraction_tar_whl_and_no_residue(tmp_path: Path) -> None:
    tar_bytes = _make_targz(
        {
            "pkg/LICENSE": MIT_TEXT,
            "pkg/pkg/a.py": "def a(x: int) -> int:\n    return x + 1\n",
            "pkg/pkg/.git/config": "secret",
            "pkg/tests/test_a.py": "def test():\n    assert True\n",
        }
    )
    tar_path = tmp_path / "pkg.tar.gz"
    tar_path.write_bytes(tar_bytes)
    extracted = extract_sources_from_archive(tar_path, filename="pkg.tar.gz")
    names = [name for name, _ in extracted.sources]
    assert any(name.endswith("a.py") for name in names)
    assert not any(".git" in name for name in names)
    assert extracted.license_texts

    whl_bytes = _make_whl(
        {
            "pkg/LICENSE": MIT_TEXT,
            "pkg/mod.py": "def b(xs: list[int]) -> int:\n    return sum(xs)\n",
        }
    )
    whl_path = tmp_path / "pkg.whl"
    whl_path.write_bytes(whl_bytes)
    extracted_whl = extract_sources_from_archive(whl_path, filename="pkg.whl")
    assert any(name.endswith("mod.py") for name in [n for n, _ in extracted_whl.sources])
    # Le processus complet supprime l'archive temporaire et ne laisse aucun .git.
    client = FakeArchiveClient()
    work = tmp_path / "work"
    outcome, tasks = process_remote_candidate(
        {"kind": "pypi", "name": "fakepkg", "slug": "pypi/fakepkg"},
        client=client,
        work_dir=work,
        paired_index=None,
    )
    assert outcome.status == "done"
    assert outcome.spdx == "MIT"
    assert tasks
    assert not [path for path in work.rglob("*") if path.is_file()]
    assert not list(work.rglob(".git"))
    # Archive avec licence copyleft rejetee avant ingestion.
    gpl_archive = _make_targz(
        {
            "pkg/LICENSE": "GNU GENERAL PUBLIC LICENSE\nVersion 3\n",
            "pkg/mod.py": "def a(x):\n    return x\n",
        }
    )
    gpl_outcome, gpl_tasks = process_remote_candidate(
        {"kind": "pypi", "name": "fakepkg", "slug": "pypi/fakepkg"},
        client=FakeArchiveClient(archive_bytes=gpl_archive),
        work_dir=tmp_path / "work2",
    )
    assert gpl_outcome.status == "license_rejected"
    assert not gpl_tasks


def test_candidate_discovery_multi_domain_500_plus_and_simple_index() -> None:
    assert len(CURATED_PYPI_PACKAGES) >= 350

    class SimpleClient(HttpClient):
        def get(self, url: str, *, timeout_s: float | None = None) -> tuple[int, bytes]:
            links = "".join(
                f'<a href="/simple/pkg-{index}/">pkg-{index}</a>' for index in range(700)
            )
            return 200, links.encode("utf-8")

        def get_json(
            self, url: str, *, timeout_s: float | None = None
        ) -> tuple[int, dict[str, Any]]:
            return 404, {}

    html = "".join(f'<a href="/simple/n-{i}/">n-{i}</a>' for i in range(10))
    assert parse_simple_index_names(html, limit=5) == [f"n-{i}" for i in range(5)]
    candidates = discover_candidates(
        target=500,
        include_simple_index=True,
        client=SimpleClient(),
    )
    assert len(candidates) == 500
    assert len({item["slug"] for item in candidates}) == 500
    strata = {item.get("stratum") for item in candidates}
    assert {"long_tail", "mid_tier", "major"} <= strata


def test_shared_component_registry_six_way_disjoint_and_optimal_reservation(tmp_path: Path) -> None:
    dup_rows = []
    perf_rows = []
    for index in range(20):
        repo = f"org/repo-{index % 6}"
        dup_rows.append(
            {
                "example_id": f"dup:{index}",
                "schema": "dup_v2/1",
                "component": f"shared-{index % 6}",
                "left": {"repo": repo, "revision": f"r{index}", "fn_id": f"f{index}"},
                "right": {"repo": repo, "revision": f"r{index}", "fn_id": f"f{index}"},
                "label": "B",
                "family": f"family-{index % 6}",
                "chain": f"chain-{index % 6}",
            }
        )
        perf_rows.append(
            {
                "example_id": f"perf:{index}",
                "schema": "perf_v2/1",
                "component": f"shared-perf-{index % 6}",
                "repo": repo,
                "revision": f"r{index}",
                "fn_id": f"f{index}",
                "optimal": True,
            }
        )
    registry_path = tmp_path / "registry.sqlite3"
    assignment = assign_six_way_splits(
        dup_rows,
        perf_rows,
        seed=42,
        registry_path=registry_path,
        reserve_target=3,
    )
    assert assignment.ok
    assert len(assignment.assignments) == 40
    assert set(assignment.assignments.values()) <= set(SPLITS)
    # Meme depot/rev/fonction -> meme composante et meme split entre datasets.
    by_repo: dict[str, set[str]] = {}
    for dataset, rows in ((DATASET_DUP, dup_rows), (DATASET_PERF, perf_rows)):
        for index, row in enumerate(rows):
            key = f"{dataset}\x00{row['example_id']}\x00{index}"
            by_repo.setdefault(str(row.get("repo") or row.get("left", {}).get("repo")), set()).add(
                assignment.assignments[key]
            )
    assert all(len(splits) == 1 for splits in by_repo.values())
    # Les composantes optimales sont reservees en priorite audit/test.
    splits_used = {
        assignment.assignments[f"{DATASET_PERF}\x00perf:{index}\x00{index}"] for index in range(6)
    }
    assert "audit" in splits_used and "test" in splits_used
    # Registre persistant WAL partage.
    conn = sqlite3.connect(registry_path)
    try:
        assert conn.execute("PRAGMA journal_mode").fetchone()[0].lower() == "wal"
        assert conn.execute("SELECT COUNT(*) FROM components").fetchone()[0] >= 6
    finally:
        conn.close()
    with SharedComponentRegistry(registry_path) as registry:
        stats = registry.stats()
        assert stats["shared_registry"] is True
        assert stats["components"] >= 6
    tokens = row_identity_tokens(dup_rows[0], DATASET_DUP)
    assert any(token.startswith("repo:") for token in tokens)


def test_harvest_queue_wal_crash_resume_and_idempotent_examples(tmp_path: Path) -> None:
    db = tmp_path / "harvest.sqlite3"
    queue = HarvestQueue(db)
    assert queue.enqueue_job("pypi", "pypi/a", {"kind": "pypi", "name": "a"})
    assert not queue.enqueue_job("pypi", "pypi/a", {"kind": "pypi", "name": "a"})
    job = queue.claim_job("worker-1", lease_seconds=60)
    assert job is not None and job["job_id"] == "pypi/a"
    payload = {
        "schema": "dup_v2/1",
        "id": "x",
        "split": "",
        "label": "B",
        "_blobs": {},
    }
    assert queue.put_example(
        dataset=DATASET_DUP,
        example_id="dup:1",
        content_hash="hash-1",
        repo="a/b",
        payload=payload,
    )
    assert not queue.put_example(
        dataset=DATASET_DUP,
        example_id="dup:1",
        content_hash="hash-1",
        repo="a/b",
        payload=payload,
    )
    queue.close()
    reopened = HarvestQueue(db)
    mode = reopened._conn.execute("PRAGMA journal_mode").fetchone()[0]
    assert str(mode).lower() == "wal"
    assert reopened.job_counts() == {"running": 1}
    assert reopened.reset_running()["jobs"] == 1
    claimed = reopened.claim_job("worker-2", lease_seconds=60)
    assert claimed is not None and claimed["attempt"] == 2
    reopened.complete_job("pypi", "pypi/a", {"status": "done"})
    assert reopened.job_counts() == {"done": 1}
    examples = list(reopened.iter_examples(DATASET_DUP))
    assert len(examples) == 1
    assert reopened.put_artifacts("a/b", {"sha-a": "artifact-content"}) == 1
    assert reopened.put_artifacts("a/b", {"sha-a": "artifact-content"}) == 0
    assert list(reopened.iter_artifacts()) == [
        {"repo": "a/b", "sha": "sha-a", "content": "artifact-content"}
    ]
    assert reopened.task_counts() == {}
    # File d'oracle: claim/reprise/suppression atomique.
    assert reopened.enqueue_oracle_task(
        task_id="task-1",
        dataset=DATASET_DUP,
        kind="dup_equivalence",
        repo="a/b",
        payload={"kind": "dup_equivalence"},
        meta={"repo": "a/b"},
    )
    claimed_tasks = reopened.claim_oracle_tasks("dispatcher", statuses=("queued",))
    assert len(claimed_tasks) == 1
    assert reopened.task_counts() == {"running": 1}
    reopened.complete_oracle_task("task-1", {"status": "ok"}, status="done")
    assert reopened.task_counts() == {"done": 1}
    reopened.close()


def test_harvest_end_to_end_offline_resume_and_verify(tmp_path: Path) -> None:
    client = FakeArchiveClient()
    output = tmp_path / "data"
    queue_path = tmp_path / "harvest_queue.sqlite3"
    candidates = [
        {"kind": "pypi", "name": "fakepkg1", "slug": "pypi/fakepkg1", "stratum": "long_tail"},
        {"kind": "pypi", "name": "fakepkg2", "slug": "pypi/fakepkg2", "stratum": "mid_tier"},
        {"kind": "pypi", "name": "fakepkg3", "slug": "pypi/fakepkg3", "stratum": "major"},
    ]
    config = HarvestConfig(
        output_dir=output,
        smoke=True,
        max_seconds=30.0,
        workers=2,
        queue_path=queue_path,
        repos_limit=3,
        paired_every=0,
        max_dup_per_repo=1,
        max_negatives_per_repo=1,
        use_docker=False,
        client=client,
        candidates=candidates,
        sci_binary=str(tmp_path / "missing-sci"),
    )
    first = harvest(config)
    assert first["verify"]["ok"] is True
    assert first["verify"]["verify_zero_leakage"] is True
    assert first["verify"]["quarantined"] == 0
    assert first["verify"]["f_labeled_negative"] == 0
    assert first["examples"]["total"] > 0
    assert first["repos"]["distinct_permissive_processed"] >= 1
    assert first["repos"]["license_rejected"] == 0
    assert first["repos"]["seeds_loaded"] >= 60
    assert first["seed_stats"]["python_api"] is True
    assert first["seed_stats"]["domains"] >= 30
    assert first["repos"]["analysis_logical_bytes"] > 0
    assert first["repos"]["functions_extracted"] >= 2
    assert first["repos"]["artifacts_stored"] > 0
    assert list((output / "blobs" / "packs").glob("*.zst"))
    assert first["verify"]["blob_packs_ok"] is True
    assert not first["clones_left"]
    assert not first["temp_archives_left"]
    assert not first["git_dirs_left"]
    assert first["queue"]["jobs"].get("queued", 0) == 0
    assert first["queue"]["jobs"].get("failed", 0) == 0
    # Shards Parquet + blobs + manifeste.
    assert list((output / "dup_v2").rglob("*.parquet"))
    assert (output / "manifest.json").is_file()
    # Reprise idempotente: meme nombre d'exemples, pas de doublon.
    config.resume = True
    second = harvest(config)
    assert second["verify"]["ok"] is True
    assert second["examples"]["total"] == first["examples"]["total"]
    assert second["queue"]["jobs"].get("done", 0) == 3
    assert second["queue"]["oracle_tasks"].get("queued", 0) == 0
    assert second["queue"]["oracle_tasks"].get("done", 0) == first["queue"]["oracle_tasks"]["done"]
    # Garde disque stricte.
    guard = HarvestDiskGuard(output, max_disk_gb=0.000001)
    with pytest.raises(DiskBudgetExceeded):
        guard.ensure_capacity()


def test_git_history_miner_extracts_real_commits_and_purges(tmp_path: Path) -> None:
    repo = tmp_path / "repo"
    repo.mkdir()

    def git(*args: str) -> str:
        proc = subprocess.run(["git", *args], cwd=repo, check=True, capture_output=True, text=True)
        return proc.stdout.strip()

    git("init", "-q")
    git("config", "user.email", "worker@example.test")
    git("config", "user.name", "worker")
    (repo / "LICENSE").write_text(MIT_TEXT, encoding="utf-8")
    (repo / "mod.py").write_text(
        "def sum_even(values: list[int]) -> int:\n"
        "    total = 0\n"
        "    for value in values:\n"
        "        if value % 2 == 0:\n"
        "            total += value\n"
        "    return total\n",
        encoding="utf-8",
    )
    git("add", ".")
    git("commit", "-qm", "initial import")
    (repo / "mod.py").write_text(
        "def sum_even(values: list[int]) -> int:\n"
        "    return sum(value for value in values if value % 2 == 0)\n",
        encoding="utf-8",
    )
    git("add", ".")
    git("commit", "-qm", "perf: optimize even sum loop")
    (repo / "mod.py").write_text(
        "def _even(values: list[int]) -> list[int]:\n"
        "    return [value for value in values if value % 2 == 0]\n\n\n"
        "def sum_even(values: list[int]) -> int:\n"
        "    return sum(_even(values))\n",
        encoding="utf-8",
    )
    git("add", ".")
    git("commit", "-qm", "refactor: extract dedup helper")
    work = tmp_path / "work"
    # Le clone cible utilise --depth=150 --filter=blob:none et est purge.
    clone_dir = work / "clone-local"
    head = clone_history_shallow(str(repo), clone_dir, depth=150)
    assert len(head) == 40
    assert (clone_dir / ".git").exists()
    subprocess.run(["rm", "-rf", str(clone_dir)], check=True)
    outcome, tasks, stats = mine_git_history_repo(
        slug="local/fixture",
        url=str(repo),
        work_dir=work,
        depth=150,
        max_commits=10,
        max_pairs=4,
    )
    assert outcome.status == "done"
    assert outcome.spdx == "MIT"
    assert stats["commits_matched"] >= 1
    assert stats["commits_audited"] >= 1
    assert stats["commits_rejected_license"] == 0
    assert stats["refactor_pairs"] + stats["perf_pairs"] >= 1
    assert tasks
    assert stats["clone_purged"] is True
    assert not list(work.rglob(".git"))
    assert not list(work.glob("clone-*"))


def test_seeds_dynamic_discovery_absent_and_mix(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    seeds = tmp_path / "sci_data_v2_seeds"
    seeds.mkdir()
    (seeds / "dup.jsonl").write_text(
        json.dumps(
            {
                "kind": "dup",
                "dataset": DATASET_DUP,
                "example_id": "seed-dup-1",
                "source": "seeds",
                "label": "B",
                "left_source": "def f(x: int) -> int:\n    return x + 1\n",
                "right_source": "def f(y: int) -> int:\n    return y + 1\n",
            }
        )
        + "\n",
        encoding="utf-8",
    )
    (seeds / "perf.json").write_text(
        json.dumps(
            {
                "dataset": DATASET_PERF,
                "axis": "perf",
                "example_id": "seed-perf-1",
                "label": "A",
                "reference_source": "def g(n: int) -> int:\n    return n * 2\n",
                "candidate_source": "def g(n: int) -> int:\n    return 2 * n\n",
            }
        ),
        encoding="utf-8",
    )
    monkeypatch.setenv("SCI_DATA_V2_SEEDS", str(seeds))
    assert discover_seed_dir() == seeds
    records = load_seed_records()
    assert len(records) == 2
    stats = seed_stats()
    assert stats["present"] is True and stats["records"] == 2
    dup_mixed = mix_seed_records(records, dataset=DATASET_DUP)
    perf_mixed = mix_seed_records(records, dataset=DATASET_PERF)
    assert len(dup_mixed) == 1 and len(perf_mixed) == 1
    assert dup_mixed[0]["source"] == "seeds"
    # Repertoire absent: aucune levee d'erreur, liste vide.
    assert load_seed_records(tmp_path / "does-not-exist") == []
    # Banque W2B reelle: API Python 30 domaines ingeree et normalisee.
    real_seed_dir = Path(__file__).resolve().parents[1] / "sci_data_v2_seeds"
    if real_seed_dir.is_dir():
        python_records = load_python_seed_records(
            directory=real_seed_dir,
            seed=42,
            dup_count_per_domain=1,
            perf_count_per_domain=1,
        )
        assert len(python_records) == 60
        assert len({record["domain"] for record in python_records}) == 30
        assert {record["dataset"] for record in python_records} == {
            DATASET_DUP,
            DATASET_PERF,
        }
        assert {record["label"] for record in python_records} <= {"A", "B", "C", "D", "E"}


def test_rust_binary_optional_batch_hook(tmp_path: Path) -> None:
    fake = tmp_path / "sci"
    fake.write_text(
        "#!/usr/bin/env python3\n"
        "import json, sys\n"
        "print(json.dumps({'ok': True, 'tool': sys.argv[1], 'records': 1}))\n",
        encoding="utf-8",
    )
    fake.chmod(fake.stat().st_mode | stat.S_IEXEC)
    used = run_sci_batch([{"id": "a"}], binary=fake, timeout_s=5.0)
    assert used["used"] is True
    assert used["output"]["ok"] is True
    missing = run_sci_batch([{"id": "a"}], binary=tmp_path / "absent-sci")
    assert missing["used"] is False
    assert missing["available"] is False


def test_rich_representations_for_all_functions_and_fragments(tmp_path: Path) -> None:
    functions = []
    for index in range(12):
        functions.append(
            f"def task_{index}(values: list[int]) -> int:\n"
            f"    total = {index}\n"
            f"    for item in values:\n"
            f"        if item > {index}:\n"
            f"            total += item * 2\n"
            f"        else:\n"
            f"            total -= 1\n"
            f"    return total + len(values)\n"
        )
    module = "\n\n".join(functions)
    archive = _make_targz(
        {
            "rich-1.0/LICENSE": MIT_TEXT,
            "rich-1.0/rich/core.py": module,
            "rich-1.0/rich/extra.py": SAMPLE_MODULE,
        }
    )
    work = tmp_path / "work"
    outcome, tasks = process_remote_candidate(
        {"kind": "pypi", "name": "fakepkg", "slug": "pypi/fakepkg"},
        client=FakeArchiveClient(archive_bytes=archive),
        work_dir=work,
        paired_index=None,
    )
    assert outcome.status == "done"
    assert outcome.modules_extracted >= 2
    assert outcome.functions_extracted >= 13
    assert outcome.fragments_extracted >= 1
    assert outcome.analysis_blobs > 0
    assert outcome.analysis_logical_bytes > 50_000
    assert tasks
    parsed_docs = []
    for content in outcome._analysis_blobs.values():
        if content.startswith("{"):
            try:
                parsed_docs.append(json.loads(content))
            except ValueError:
                continue
    kinds = {doc.get("kind") for doc in parsed_docs}
    assert {"module", "function", "fragment"} <= kinds
    function_doc = next(doc for doc in parsed_docs if doc.get("kind") == "function")
    for key in (
        "ast",
        "cfg",
        "dfg",
        "pdg",
        "loops",
        "allocations",
        "cost_graph",
        "annotations",
        "views_levels",
    ):
        assert key in function_doc
    assert function_doc["views_levels"] == ["R3", "R2", "R1", "R0"]
    assert function_doc["cfg"]["block_count"] > 0
    assert function_doc["dfg"]["edge_count"] > 0
    assert function_doc["annotations"]["signature"]["args"]
    fragment_doc = next(doc for doc in parsed_docs if doc.get("kind") == "fragment")
    for key in ("ast", "cfg", "dfg", "loops", "allocations", "cost_graph", "live_in"):
        assert key in fragment_doc
    assert not [path for path in work.rglob("*") if path.is_file()]
    assert not list(work.rglob(".git"))


def test_variable_fragments_views_monotonic_and_boilerplate_markers() -> None:
    lines = ["def chain(v0: int) -> int:"]
    for index in range(1, 30):
        lines.append(f"    v{index} = v{index - 1} + {index}")
    lines.append("    return v29")
    source = "\n".join(lines) + "\n"
    extracted = extract_source(source, file_path="chain.py", max_fragments_per_function=80)
    fragments = extracted["fragments"]
    assert fragments
    instruction_counts = [frag["instruction_count"] for frag in fragments]
    assert any(3 <= count <= 80 for count in instruction_counts)
    views = build_resolution_views(
        "def f(x: int) -> int:\n    return x + 1\n",
        "def f(y: int) -> int:\n    return y + 1\n",
    )
    assert [view["r"] for view in views] == [3, 2, 1, 0]
    removed_sets = [set(view["removed"]) for view in views]
    assert removed_sets[0] <= removed_sets[1] <= removed_sets[2] <= removed_sets[3]
    assert views[3]["critical_missing"] is True
    markers = has_oo_boilerplate_markers(
        "class A:\n    def __init__(self, x: int) -> None:\n"
        "        super().__init__()\n        self.x = x\n"
    )
    assert markers == {"init": True, "super_init": True}


def test_batched_oracle_labels_bonferroni_isolation_and_bounds() -> None:
    contract = isolation_contract()
    assert contract["network_none"] is True
    assert contract["read_only"] is True
    assert contract["tmpfs_slash_tmp_256m"] is True
    assert contract["memory_1g"] is True
    assert contract["cpus_2"] is True
    assert contract["secrets_mounted"] is False
    assert contract["container_per_batch"] is True
    assert MIN_TASKS_PER_CONTAINER == 200
    assert MAX_TASKS_PER_CONTAINER == 1000
    # 1000 ns vs 400 ns (~2.5x) => g_cpu > ln2; RAM stable => actionnable.
    actionable = bootstrap_gain_labels(
        [1000, 1100, 1050, 1020, 990],
        [400, 420, 410, 405, 395],
        [1000, 1000, 1000, 1000, 1000],
        [1000, 1000, 1000, 1000, 1000],
        replications=2000,
        seed=7,
    )
    assert actionable["actionable"] is True
    assert actionable["optimal"] is False
    assert actionable["uncertain"] is False
    assert actionable["g_cpu"]["low"] >= math.log(2.0)
    assert abs(actionable["bonferroni_alpha"] - 0.05 / 2.0) < 1e-12
    # Ratios ~1 => pas de gain actionnable, optimal relatif vrai.
    equal = bootstrap_gain_labels(
        [1000, 1010, 995, 1005, 1002],
        [1000, 1005, 1000, 1000, 1003],
        [500, 500, 505, 495, 500],
        [500, 498, 500, 502, 500],
        replications=2000,
        seed=8,
    )
    assert equal["actionable"] is False
    assert equal["optimal"] is True
    assert equal["uncertain"] is False
    # Blocs insuffisants / censure => incertitude, jamais de faux optimal.
    uncertain = bootstrap_gain_labels(
        [1000],
        [500],
        [10],
        [5],
        replications=100,
        seed=9,
    )
    assert uncertain["uncertain"] is True
    assert uncertain["optimal"] is None
    assert uncertain["actionable"] is False
    # Bonferroni sur deux alternatives.
    multiple = bootstrap_gain_labels(
        [1000, 1010, 1005, 1000],
        [500, 505, 502, 501],
        [1000, 1000, 1000, 1000],
        [1000, 1000, 1000, 1000],
        alternatives=2,
        replications=500,
    )
    assert abs(multiple["bonferroni_alpha"] - 0.05 / 4.0) < 1e-12
    # Bornes du lot par conteneur.
    oracle = BatchedDockerOracle()
    with pytest.raises(BatchedOracleError):
        oracle.evaluate([], tasks_per_container=199)
    with pytest.raises(BatchedOracleError):
        oracle.evaluate([], tasks_per_container=1001)
    # Purete AST et detection de fonctions pures.
    pure_source = "def f(n: int) -> int:\n    return n * 2\n"
    impure_source = "def f(p):\n    return open(p).read()\n"
    assert is_pure_deterministic_source(pure_source) is True
    assert is_pure_deterministic_source(impure_source) is False
    assert find_pure_functions(pure_source + "\n" + impure_source)


requires_docker = pytest.mark.skipif(
    not (docker_available() and image_available()),
    reason="Docker et image oracle python:3.13-alpine requis",
)


@requires_docker
def test_batched_oracle_real_docker_container_200_plus_batch(tmp_path: Path) -> None:
    oracle = BatchedDockerOracle(tmp_root=tmp_path / "oracle")
    tasks = [
        {
            "task_id": "dup-ok",
            "payload": {
                "kind": "dup_equivalence",
                "left_source": "def f(x):\n    return x + 1\n",
                "right_source": "def f(y):\n    return y + 1\n",
                "left_name": "f",
                "right_name": "f",
                "vectors": [[0], [1], [2]],
                "min_inputs": 3,
            },
        },
        {
            "task_id": "dup-divergent",
            "payload": {
                "kind": "dup_equivalence",
                "left_source": "def f(x):\n    return x + 1\n",
                "right_source": "def f(x):\n    return x + 2\n",
                "left_name": "f",
                "right_name": "f",
                "vectors": [[0], [1], [2]],
                "min_inputs": 3,
            },
        },
        {
            "task_id": "audit-opt",
            "payload": {
                "kind": "optimal_audit",
                "source": "def f(n: int) -> int:\n    return n * 2 + 1\n",
                "function_name": "f",
                "vectors": [[0], [1]],
                "min_inputs": 1,
            },
        },
        {
            "task_id": "perf-pair",
            "payload": {
                "kind": "perf_paired",
                "base_source": "def f(n: int) -> int:\n    return n * (n - 1) // 2\n",
                "base_name": "f",
                "alt_source": "def f(n: int) -> int:\n    return n * (n - 1) // 2\n",
                "alt_name": "f",
                "sizes": [16],
                "warmups": 1,
                "paired_blocks": 4,
                "input_mode": "int",
            },
        },
    ]
    results = oracle.evaluate(tasks, tasks_per_container=200)
    assert oracle.stats.containers_launched == 1
    assert oracle.stats.batch_sizes == [4]
    assert oracle.stats.isolation["network_none"] is True
    assert oracle.stats.isolation["tmpfs_slash_tmp_256m"] is True
    by_id = {item["task_id"]: item for item in results}
    assert by_id["dup-ok"]["status"] == "ok"
    assert by_id["dup-ok"]["raw_label"] == "A"
    assert by_id["dup-ok"]["valid_inputs"] >= 3
    assert by_id["dup-ok"]["rlimits"]["as_bytes"] > 0
    assert by_id["dup-divergent"]["raw_label"] == "D"
    assert by_id["dup-divergent"]["hard_negative_witness"] is not None
    assert by_id["audit-opt"]["status"] == "ok"
    assert by_id["audit-opt"]["optimal"] is True
    assert by_id["audit-opt"]["deterministic"] is True
    assert by_id["perf-pair"]["status"] == "ok"
    assert by_id["perf-pair"]["outputs_equal"] is True
    assert "labels_by_scale" in by_id["perf-pair"]
    assert by_id["perf-pair"]["protocol_sha"]
