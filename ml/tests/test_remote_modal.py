from __future__ import annotations

import ast
import hashlib
import inspect
import json
import socket
import subprocess
import sys
import types
from pathlib import Path
from typing import Any

import pytest

from sci_ml_jobs import campaign, export, remote_modal, run_phase4
from sci_ml_jobs.budget import BudgetRegistry
from sci_ml_jobs.manifest import build_manifest, sha256_file, verify_manifest, write_manifest

ML_ROOT = Path(__file__).resolve().parents[1]
ML_MODULES = ML_ROOT / "sci_ml_jobs"
MODEL_REVISION = "98f12e89dacca707cdd54906eaf675dd92d0118f"


def _write_embed_bundle(
    staging: Path,
    texts_payload: list[dict[str, str]],
    *,
    corrupt_after_manifest: bool = False,
) -> dict[str, Any]:
    vectors: list[list[float]] = []
    for item in texts_payload:
        digest = hashlib.sha256(("embed:" + item["item_id"]).encode()).digest()
        values = [((digest[index % 16] / 255.0) * 2.0 - 1.0) for index in range(768)]
        norm = sum(value * value for value in values) ** 0.5
        vectors.append([value / norm for value in values])
    run_phase4.write_npz(
        staging / "embeddings_fp16.npz",
        {"embeddings": vectors},
        dtypes={"embeddings": "<f2"},
    )
    index_payload = {
        "model_id": "nomic-ai/CodeRankEmbed",
        "revision": MODEL_REVISION,
        "row_by_item_id": {
            item["item_id"]: row for row, item in enumerate(texts_payload)
        },
    }
    (staging / "embed_index.json").write_text(
        json.dumps(index_payload, sort_keys=True), encoding="utf-8"
    )
    pilot_metrics = {
        "n_vectors": len(texts_payload),
        "parity": {"passed": True, "min_cosine": 0.9995},
        "within_pilot_budget": True,
    }
    (staging / "pilot_metrics.json").write_text(
        json.dumps(pilot_metrics, sort_keys=True), encoding="utf-8"
    )
    manifest = build_manifest(
        staging,
        model_name="code-rank-embed-b4",
        artifact_type="tokenizer",
        ir_version="1",
        git_commit="test-commit",
        metrics=pilot_metrics,
        created_at_utc="2026-12-16T00:00:00Z",
        files=["embeddings_fp16.npz", "embed_index.json", "pilot_metrics.json"],
    )
    write_manifest(manifest, staging / "manifest.json")
    digest = sha256_file(staging / "manifest.json")
    if corrupt_after_manifest:
        (staging / "pilot_metrics.json").write_text("{}", encoding="utf-8")
    return {"manifest_sha256": digest, "elapsed_s": 1.25, "pilot_metrics": pilot_metrics}


def _write_train_bundle(
    staging: Path,
    *,
    seed: int = 3,
    corrupt_after_manifest: bool = False,
) -> dict[str, Any]:
    weights = export.default_weights(seed=seed)
    calibration = export.synthetic_calibration(seed=seed)
    metrics = {"audit_passed": True, "seed": seed}
    manifest = export.export_bundle(
        staging,
        weights,
        calibration,
        model_name="sci-poc-v1",
        git_commit="test-commit",
        metrics=metrics,
        created_at_utc="2026-12-16T00:00:00Z",
    )
    train_metrics = {"pair_history": [], "cost_history": [], "audit_passed": True}
    (staging / "train_metrics.json").write_text(
        json.dumps(train_metrics, sort_keys=True), encoding="utf-8"
    )
    final_manifest = build_manifest(
        staging,
        model_name="sci-poc-v1",
        artifact_type="onnx",
        ir_version="1",
        git_commit="test-commit",
        metrics=metrics,
        created_at_utc=manifest["created_at_utc"],
        files=[*export.REQUIRED_BUNDLE_FILES, "train_metrics.json"],
    )
    write_manifest(final_manifest, staging / "manifest.json")
    digest = sha256_file(staging / "manifest.json")
    if corrupt_after_manifest:
        (staging / "calibration.json").write_text("{}", encoding="utf-8")
    return {"manifest_sha256": digest, "elapsed_s": 2.5, "train_metrics": train_metrics}


def _make_mini_dataset(root: Path) -> Path:
    root.mkdir(parents=True, exist_ok=True)
    examples: list[dict[str, Any]] = []
    assignments: dict[str, str] = {}

    def add(
        split: str,
        component: str,
        index: int,
        label: str,
        left: str,
        right: str,
        *,
        track: str = "duplication",
        cost_truth: dict[str, Any] | None = None,
    ) -> None:
        example_id = f"{split}-{component}-{track}-{index}"
        example = {
            "example_id": example_id,
            "track": track,
            "label": label,
            "left_source": left,
            "right_source": right,
            "left_function_source": left,
            "right_function_source": right,
            "canonical_repo": f"repo_{component}",
            "problem_family": f"fam_{component}",
            "near_dup_group": f"grp_{component}",
            "code_hash": hashlib.sha256(left.encode()).hexdigest(),
            "ir_hash": hashlib.sha256(right.encode()).hexdigest(),
            "left_function_id": f"fn_{component}_{track}_{index}_l",
            "right_function_id": f"fn_{component}_{track}_{index}_r",
            "function_a_id": f"fn_{component}_{track}_{index}_l",
            "function_b_id": f"fn_{component}_{track}_{index}_r",
            "stratum": "python_oss",
            "resolution_level": "3",
            "is_business_code": True,
        }
        if cost_truth is not None:
            example["cost_truth"] = cost_truth
        examples.append(example)
        assignments[example_id] = split

    cost_optimal = {
        "already_optimal": True,
        "complexity_class": "O(1)",
        "memory_complexity_class": "O(1)",
        "optimality_gap": 0.0,
        "measurements": {
            "candidate": {
                "64": {"cpu_s": 1e-7, "peak_bytes": 16, "cumulative_bytes": 16}
            }
        },
    }
    cost_improvable = {
        "already_optimal": False,
        "complexity_class": "O(n)",
        "memory_complexity_class": "O(n)",
        "optimality_gap": 0.5,
        "measurements": {
            "candidate": {
                "64": {"cpu_s": 5e-6, "peak_bytes": 512, "cumulative_bytes": 1024}
            }
        },
    }
    plan = (("train", 4), ("validation", 8), ("test", 2))
    for split, count in plan:
        for index in range(count):
            component = f"{split}_{index}"
            positive_left = f"def f_{component}(x):\n    return x + {index + 1}\n"
            negative_right = (
                f"def g_{component}(n):\n"
                "    total = 0\n"
                "    for i in range(n):\n"
                f"        total += i + {index}\n"
                "    return total\n"
            )
            add(split, component, 0, "A", positive_left, positive_left)
            add(split, component, 1, "D", positive_left, negative_right)
            add(split, component, 2, "C", positive_left, positive_left + "\n")
            if index % 2 == 0:
                add(
                    split,
                    component,
                    3,
                    "F",
                    f"def h_{component}(value):\n    pass\n",
                    f"def k_{component}(value):\n    return None\n",
                )
            optimal_source = (
                f"def solve_opt_{component}(n):\n    return n * {index + 2}\n"
            )
            improvable_source = (
                f"def solve_imp_{component}(n):\n"
                "    out = []\n"
                "    for item in range(n):\n"
                f"        out.append(item + {index})\n"
                "    return out\n"
            )
            add(
                split,
                component,
                0,
                "A",
                optimal_source,
                optimal_source,
                track="cost",
                cost_truth=cost_optimal,
            )
            add(
                split,
                component,
                1,
                "A",
                improvable_source,
                improvable_source,
                track="cost",
                cost_truth=cost_improvable,
            )
    with (root / "examples.jsonl").open("w", encoding="utf-8") as handle:
        for example in examples:
            handle.write(json.dumps(example, sort_keys=True) + "\n")
    (root / "splits.json").write_text(
        json.dumps({"assignments": assignments}, indent=2), encoding="utf-8"
    )
    return root


# --- 1. Imports paresseux et API Modal 1.7.0 -------------------------------


def test_imports_do_not_load_modal_torch_transformers_or_network_modules() -> None:
    script = (
        "import sys; import sci_ml_jobs.remote_modal, sci_ml_jobs.run_phase4; "
        "forbidden = {'modal', 'torch', 'transformers', 'numpy', 'scipy', 'onnx', "
        "'onnxruntime', 'huggingface_hub'}; "
        "loaded = forbidden.intersection(sys.modules); "
        "assert not loaded, loaded"
    )
    proc = subprocess.run(
        [sys.executable, "-c", script],
        cwd=ML_ROOT,
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )
    assert proc.returncode == 0, proc.stderr


def test_ast_has_no_top_level_heavy_imports_and_modal_calls_exist() -> None:
    forbidden = {"modal", "torch", "transformers", "numpy", "scipy"}
    for path in (ML_MODULES / "remote_modal.py", ML_MODULES / "run_phase4.py"):
        tree = ast.parse(path.read_text(encoding="utf-8"))
        for node in tree.body:
            if isinstance(node, ast.Import):
                for alias in node.names:
                    assert alias.name.split(".")[0] not in forbidden
            elif isinstance(node, ast.ImportFrom) and node.module:
                assert node.module.split(".")[0] not in forbidden
    source = (ML_MODULES / "remote_modal.py").read_text(encoding="utf-8")
    for needle in (
        "modal.Image.debian_slim",
        ".add_local_python_source(\"sci_ml_jobs\", \"sci_bench\")",
        "modal.Volume.from_name",
        "volume.batch_upload()",
        "batch.put_file",
        "volume.listdir",
        "volume.read_file",
        "volume.commit",
    ):
        assert needle in source
    assert "add_local_dir(" not in source
    assert ".stub(" not in source


def test_modal_170_api_contract_and_phase4_image_spec() -> None:
    import modal

    assert modal.__version__ == "1.7.0"
    assert hasattr(modal.Image, "debian_slim")
    signature = inspect.signature(modal.Image.add_local_python_source)
    assert "modules" in signature.parameters
    assert "copy" in signature.parameters
    assert "ignore" in signature.parameters
    assert "create_if_missing" in inspect.signature(modal.Volume.from_name).parameters
    assert hasattr(modal.Volume, "read_file")
    assert hasattr(modal.Volume, "batch_upload")
    assert hasattr(modal.Volume.objects, "delete")
    assert remote_modal.PHASE4_IMAGE_SPEC["python_version"] == "3.13"
    assert list(remote_modal.PHASE4_PIP_PACKAGES) == [
        "torch==2.5.1",
        "transformers==4.48.3",
        "einops==0.8.1",
        "onnx==1.18.0",
        "numpy>=1.26,<2.3",
        "scipy>=1.14",
        "huggingface_hub>=0.28",
        "safetensors>=0.4",
    ]


def test_build_phase4_image_calls_add_local_python_source_only(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    calls: list[tuple[str, Any]] = []

    class FakeImage:
        def pip_install(self, *packages: str) -> FakeImage:
            calls.append(("pip_install", packages))
            return self

        def add_local_python_source(self, *modules: str, **kwargs: Any) -> FakeImage:
            calls.append(("add_local_python_source", (modules, kwargs)))
            return self

    class FakeModalImage:
        @staticmethod
        def debian_slim(*, python_version: str) -> FakeImage:
            calls.append(("debian_slim", python_version))
            return FakeImage()

    fake_modal = types.SimpleNamespace(Image=FakeModalImage)
    monkeypatch.setitem(sys.modules, "modal", fake_modal)
    image = remote_modal.build_phase4_image()
    assert isinstance(image, FakeImage)
    assert calls[0] == ("debian_slim", "3.13")
    assert calls[1][0] == "pip_install"
    assert calls[1][1] == tuple(remote_modal.PHASE4_PIP_PACKAGES)
    assert calls[2] == ("add_local_python_source", (("sci_ml_jobs", "sci_bench"), {}))


def test_remote_functions_decorators_and_training_module_calls() -> None:
    source = (ML_MODULES / "remote_modal.py").read_text(encoding="utf-8")
    tree = ast.parse(source)
    function_nodes = {
        node.name: node for node in ast.walk(tree) if isinstance(node, ast.FunctionDef)
    }
    for name in ("embed_job", "train_job"):
        assert name in function_nodes
        decorator = function_nodes[name].decorator_list[0]
        assert isinstance(decorator, ast.Call)
        keywords = {kw.arg: kw.value for kw in decorator.keywords}
        assert ast.literal_eval(keywords["gpu"]) == "L4"
        assert ast.literal_eval(keywords["cpu"]) == 2.0
        assert ast.literal_eval(keywords["memory"]) == 8192
        assert ast.literal_eval(keywords["max_containers"]) == 1
        assert ast.literal_eval(keywords["retries"]) == 0
        assert isinstance(keywords["volumes"], ast.Dict)
        assert ast.literal_eval(keywords["volumes"].keys[0]) == "/artifacts"
        assert isinstance(keywords["timeout"], ast.Call)
        assert ast.unparse(keywords["timeout"]) == "int(timeout_s)"
    for needle in (
        "train_pair.train_pair_torch(",
        "train_cost.train_cost_torch(",
        "train_pair.fit_temperatures(",
        "train_pair.project_monotone_r0_r3(",
        "train_pair.conformal_pair_quantiles(",
        "train_cost.conformal_cost_widening(",
        "train_pair.audit_pair_predictions(",
        "train_cost.audit_cost_predictions(",
        "export.export_bundle(",
        "trust_remote_code=True",
        "embed.load_encoder(",
        "verify_model_revision(",
        "embeddings_fp16.npz",
        "embed_index.json",
        "pilot_metrics.json",
        "train_metrics.json",
    ):
        assert needle in source


# --- 2. Dry-runs hors ligne ------------------------------------------------


def test_embed_dry_run_offline_releases_budget_and_never_cleans(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    db = tmp_path / "budget.sqlite3"

    def forbid_network(*_args: Any, **_kwargs: Any) -> None:
        raise AssertionError("aucun appel reseau autorise")

    monkeypatch.setattr(socket, "socket", forbid_network)
    monkeypatch.setattr(socket, "create_connection", forbid_network)
    monkeypatch.setattr(
        remote_modal,
        "cleanup_temporary_volume",
        lambda _name: (_ for _ in ()).throw(AssertionError("cleanup en dry-run")),
    )
    plan = remote_modal.execute_modal_embed_b4(
        texts_payload=[{"item_id": "text-1", "source": "def f(x):\n    return x\n"}],
        destination=tmp_path / "pilot",
        db_path=db,
        credit_usd=30.0,
        spend_limit_usd=0.0,
        timeout_s=1200.0,
        budget_cap_usd=0.49,
        execute_real=False,
    )
    assert plan["mode"] == "dry_run"
    assert plan["network_calls"] == 0
    assert plan["gpu_execution"] is False
    assert plan["reserved_cost_usd"] < 0.50
    assert plan["n_texts"] == 1
    assert plan["reservation_released"] is True
    assert plan["actual_cost_usd"] == 0.0
    assert plan["budget_after"]["spent_usd"] == 0.0
    assert plan["budget_after"]["active_count"] == 0
    assert plan["temporary_volume"] == f"sci-ml-job-{plan['job_id']}"
    registry = BudgetRegistry(db, budget_cap_usd=0.49)
    reservations = registry.list_reservations()
    assert len(reservations) == 1
    assert reservations[0].status == "cancelled"
    assert reservations[0].actual_cost_usd == 0.0
    assert not (tmp_path / "pilot").exists()


def test_train_dry_run_offline_releases_budget(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    db = tmp_path / "budget.sqlite3"
    pack = tmp_path / "train_pack.npz"
    meta = tmp_path / "pack_meta.json"
    pack.write_bytes(b"synthetic-pack")
    meta.write_text("{}", encoding="utf-8")

    def forbid_network(*_args: Any, **_kwargs: Any) -> None:
        raise AssertionError("aucun appel reseau autorise")

    monkeypatch.setattr(socket, "socket", forbid_network)
    monkeypatch.setattr(socket, "create_connection", forbid_network)
    monkeypatch.setattr(
        remote_modal,
        "cleanup_temporary_volume",
        lambda _name: (_ for _ in ()).throw(AssertionError("cleanup en dry-run")),
    )
    plan = remote_modal.execute_modal_train_bundle(
        train_pack_path=pack,
        pack_meta_path=meta,
        destination=tmp_path / "bundle",
        db_path=db,
        credit_usd=30.0,
        spend_limit_usd=0.0,
        timeout_s=1800.0,
        budget_cap_usd=10.0,
        execute_real=False,
    )
    assert plan["mode"] == "dry_run"
    assert plan["job_kind"] == "train_bundle"
    assert plan["network_calls"] == 0
    assert plan["gpu_execution"] is False
    assert plan["reservation_released"] is True
    assert plan["budget_after"]["active_count"] == 0
    assert plan["budget_after"]["spent_usd"] == 0.0
    assert plan["reserved_cost_usd"] < 0.52
    registry = BudgetRegistry(db, budget_cap_usd=10.0)
    assert registry.list_reservations()[0].status == "cancelled"


# --- 3. Execution reelle mockee -------------------------------------------


def test_embed_real_mock_success_verifies_publishes_cleans_and_settles(
    tmp_path: Path,
) -> None:
    db = tmp_path / "budget.sqlite3"
    destination = tmp_path / "pilot_published"
    cleanup_calls: list[str] = []
    payload = [
        {"item_id": "text-a", "source": "def f():\n    return 1\n"},
        {"item_id": "text-b", "source": "def g():\n    return 2\n"},
    ]

    def remote_runner(*, staging: Path, **_kwargs: Any) -> dict[str, Any]:
        result = _write_embed_bundle(staging, payload)
        result["actual_cost_usd"] = 0.123456
        return result

    result = remote_modal.execute_modal_embed_b4(
        texts_payload=payload,
        destination=destination,
        db_path=db,
        credit_usd=30.0,
        spend_limit_usd=0.0,
        timeout_s=1200.0,
        budget_cap_usd=0.49,
        execute_real=True,
        remote_runner=remote_runner,
        volume_cleaner=cleanup_calls.append,
    )
    assert result["mode"] == "real"
    assert result["status"] == "succeeded"
    assert result["actual_cost_usd"] == pytest.approx(0.123456)
    assert result["files"] == [
        "embed_index.json",
        "embeddings_fp16.npz",
        "pilot_metrics.json",
    ]
    assert result["volume_cleanup_performed"] is True
    assert result["volume_deleted"] is True
    assert cleanup_calls == [f"sci-ml-job-{result['job_id']}"]
    assert (destination / "manifest.json").is_file()
    manifest = verify_manifest(destination / "manifest.json", destination)
    assert manifest["model_name"] == "code-rank-embed-b4"
    assert (destination / "embeddings_fp16.npz").is_file()
    assert list(tmp_path.glob(".staging-*")) == []
    registry = BudgetRegistry(db, budget_cap_usd=0.49)
    reservation = registry.list_reservations()[0]
    assert reservation.status == "succeeded"
    assert reservation.actual_cost_usd == pytest.approx(0.123456)
    summary = registry.summary()
    assert summary.active_count == 0
    assert summary.active_reserved_usd == 0.0
    assert summary.spent_usd == pytest.approx(0.123456)


def test_embed_real_mock_sha_corruption_cleans_and_never_publishes(
    tmp_path: Path,
) -> None:
    db = tmp_path / "budget.sqlite3"
    destination = tmp_path / "never_published"
    cleanup_calls: list[str] = []
    payload = [{"item_id": "text-a", "source": "def f():\n    return 1\n"}]

    def corrupt_runner(*, staging: Path, **_kwargs: Any) -> dict[str, Any]:
        result = _write_embed_bundle(staging, payload)
        result["manifest_sha256"] = "0" * 64
        result["actual_cost_usd"] = 0.05
        return result

    with pytest.raises(campaign.CampaignVerificationError, match="Digest"):
        remote_modal.execute_modal_embed_b4(
            texts_payload=payload,
            destination=destination,
            db_path=db,
            credit_usd=30.0,
            spend_limit_usd=0.0,
            execute_real=True,
            remote_runner=corrupt_runner,
            volume_cleaner=cleanup_calls.append,
        )
    assert len(cleanup_calls) == 1
    assert cleanup_calls[0].startswith("sci-ml-job-")
    assert not destination.exists()
    assert list(tmp_path.glob(".staging-*")) == []
    registry = BudgetRegistry(db, budget_cap_usd=0.49)
    reservation = registry.list_reservations()[0]
    assert reservation.status == "failed"
    assert reservation.actual_cost_usd == pytest.approx(0.05)
    assert registry.summary().active_count == 0


def test_embed_real_mock_file_corruption_is_detected_and_cleans(
    tmp_path: Path,
) -> None:
    db = tmp_path / "budget.sqlite3"
    cleanup_calls: list[str] = []
    payload = [{"item_id": "text-a", "source": "def f():\n    return 1\n"}]

    def corrupted_file_runner(*, staging: Path, **_kwargs: Any) -> dict[str, Any]:
        return _write_embed_bundle(staging, payload, corrupt_after_manifest=True)

    with pytest.raises(campaign.CampaignVerificationError):
        remote_modal.execute_modal_embed_b4(
            texts_payload=payload,
            destination=tmp_path / "never2",
            db_path=db,
            credit_usd=30.0,
            spend_limit_usd=0.0,
            execute_real=True,
            remote_runner=corrupted_file_runner,
            volume_cleaner=cleanup_calls.append,
        )
    assert len(cleanup_calls) == 1
    assert not (tmp_path / "never2").exists()
    registry = BudgetRegistry(db, budget_cap_usd=0.49)
    reservation = registry.list_reservations()[0]
    assert reservation.status == "failed"
    expected_cost = 0.899856 * (1.25 / 3600.0)
    assert reservation.actual_cost_usd == pytest.approx(expected_cost, abs=1e-6)
    assert registry.summary().active_count == 0


def test_embed_real_mock_remote_exception_still_cleans_and_settles_failed(
    tmp_path: Path,
) -> None:
    db = tmp_path / "budget.sqlite3"
    cleanup_calls: list[str] = []

    def failing_runner(**_kwargs: Any) -> dict[str, Any]:
        raise RuntimeError("boom GPU L4")

    with pytest.raises(RuntimeError, match="boom GPU L4"):
        remote_modal.execute_modal_embed_b4(
            texts_payload=[{"item_id": "text-a", "source": "def f():\n    return 1\n"}],
            destination=tmp_path / "failed",
            db_path=db,
            credit_usd=30.0,
            spend_limit_usd=0.0,
            execute_real=True,
            remote_runner=failing_runner,
            volume_cleaner=cleanup_calls.append,
        )
    assert len(cleanup_calls) == 1
    assert cleanup_calls[0].startswith("sci-ml-job-")
    assert not (tmp_path / "failed").exists()
    registry = BudgetRegistry(db, budget_cap_usd=0.49)
    reservation = registry.list_reservations()[0]
    assert reservation.status == "failed"
    assert reservation.actual_cost_usd == 0.0
    assert registry.summary().active_count == 0


def test_train_real_mock_success_validates_abi_v1_bundle_and_settles(
    tmp_path: Path,
) -> None:
    db = tmp_path / "budget.sqlite3"
    pack = tmp_path / "train_pack.npz"
    meta = tmp_path / "pack_meta.json"
    pack.write_bytes(b"npz-placeholder")
    meta.write_text("{}", encoding="utf-8")
    destination = tmp_path / "bundle_published"
    cleanup_calls: list[str] = []

    def remote_runner(*, staging: Path, **_kwargs: Any) -> dict[str, Any]:
        result = _write_train_bundle(staging, seed=5)
        result["actual_cost_usd"] = 0.234567
        return result

    result = remote_modal.execute_modal_train_bundle(
        train_pack_path=pack,
        pack_meta_path=meta,
        destination=destination,
        db_path=db,
        credit_usd=30.0,
        spend_limit_usd=0.0,
        timeout_s=1800.0,
        budget_cap_usd=10.0,
        execute_real=True,
        remote_runner=remote_runner,
        volume_cleaner=cleanup_calls.append,
    )
    assert result["status"] == "succeeded"
    assert result["actual_cost_usd"] == pytest.approx(0.234567)
    assert cleanup_calls == [f"sci-ml-job-{result['job_id']}"]
    assert verify_manifest(destination / "manifest.json", destination)["model_name"] == (
        "sci-poc-v1"
    )
    calibration = json.loads((destination / "calibration.json").read_text())
    export.validate_calibration_payload(calibration)
    for graph_name in export.GRAPH_ABI:
        export.validate_onnx_contract(
            (destination / graph_name).read_bytes(), graph_name
        )
    assert (destination / "train_metrics.json").is_file()
    registry = BudgetRegistry(db, budget_cap_usd=10.0)
    reservation = registry.list_reservations()[0]
    assert reservation.status == "succeeded"
    assert reservation.actual_cost_usd == pytest.approx(0.234567)
    assert registry.summary().active_count == 0


def test_train_real_mock_corruption_cleans_and_never_publishes(
    tmp_path: Path,
) -> None:
    db = tmp_path / "budget.sqlite3"
    pack = tmp_path / "train_pack.npz"
    meta = tmp_path / "pack_meta.json"
    pack.write_bytes(b"npz-placeholder")
    meta.write_text("{}", encoding="utf-8")
    destination = tmp_path / "bundle_failed"
    cleanup_calls: list[str] = []

    def corrupt_runner(*, staging: Path, **_kwargs: Any) -> dict[str, Any]:
        result = _write_train_bundle(staging, corrupt_after_manifest=True)
        result["actual_cost_usd"] = 0.07
        return result

    with pytest.raises(campaign.CampaignVerificationError):
        remote_modal.execute_modal_train_bundle(
            train_pack_path=pack,
            pack_meta_path=meta,
            destination=destination,
            db_path=db,
            credit_usd=30.0,
            spend_limit_usd=0.0,
            execute_real=True,
            remote_runner=corrupt_runner,
            volume_cleaner=cleanup_calls.append,
        )
    assert len(cleanup_calls) == 1
    assert not destination.exists()
    registry = BudgetRegistry(db, budget_cap_usd=10.0)
    reservation = registry.list_reservations()[0]
    assert reservation.status == "failed"
    assert reservation.actual_cost_usd == pytest.approx(0.07)
    assert registry.summary().active_count == 0


# --- 4. Garde-fous, validation des entrees et protocole Volume -----------


def test_real_guards_reject_spend_limit_missing_credit_and_concurrency(
    tmp_path: Path,
) -> None:
    db = tmp_path / "budget.sqlite3"
    pack = tmp_path / "train_pack.npz"
    meta = tmp_path / "pack_meta.json"
    pack.write_bytes(b"pack")
    meta.write_text("{}", encoding="utf-8")
    payload = [{"item_id": "a", "source": "def f():\n    return 1\n"}]
    common = {
        "texts_payload": payload,
        "destination": tmp_path / "out",
        "db_path": db,
        "execute_real": True,
        "remote_runner": lambda **_kwargs: (_ for _ in ()).throw(
            AssertionError("runner ne doit pas etre appele")
        ),
        "volume_cleaner": lambda _name: (_ for _ in ()).throw(
            AssertionError("cleanup ne doit pas etre appele")
        ),
    }
    with pytest.raises(campaign.GuardError):
        remote_modal.execute_modal_embed_b4(
            **common, spend_limit_usd=1.0, credit_usd=30.0
        )
    with pytest.raises(campaign.GuardError):
        remote_modal.execute_modal_embed_b4(
            **common, spend_limit_usd=None, credit_usd=30.0
        )
    with pytest.raises(campaign.GuardError):
        remote_modal.execute_modal_embed_b4(
            **common, spend_limit_usd=0.0, credit_usd=None
        )
    with pytest.raises(campaign.GuardError):
        remote_modal.execute_modal_embed_b4(
            **common, spend_limit_usd=0.0, credit_usd=0.001
        )
    with pytest.raises(campaign.BudgetExceededError):
        remote_modal.execute_modal_train_bundle(
            train_pack_path=pack,
            pack_meta_path=meta,
            destination=tmp_path / "bundle",
            db_path=db,
            credit_usd=30.0,
            spend_limit_usd=0.0,
            timeout_s=1800.0,
            budget_cap_usd=0.1,
            execute_real=True,
            remote_runner=common["remote_runner"],
            volume_cleaner=common["volume_cleaner"],
        )
    registry = BudgetRegistry(db, budget_cap_usd=10.0)
    active_job = registry.reserve("L4", 600.0)
    calls: list[str] = []
    with pytest.raises(campaign.ConcurrentCampaignError):
        remote_modal.execute_modal_embed_b4(
            texts_payload=payload,
            destination=tmp_path / "blocked",
            db_path=db,
            credit_usd=30.0,
            spend_limit_usd=0.0,
            execute_real=True,
            remote_runner=lambda **_kwargs: {"actual_cost_usd": 0.0},
            volume_cleaner=calls.append,
        )
    assert calls == []
    assert registry.get_reservation(active_job).status == "reserved"


def test_embed_rejects_bad_timeout_cap_and_payload(tmp_path: Path) -> None:
    payload = [{"item_id": "a", "source": "def f():\n    return 1\n"}]
    common = {
        "texts_payload": payload,
        "destination": tmp_path / "out",
        "db_path": tmp_path / "budget.sqlite3",
        "credit_usd": 30.0,
        "spend_limit_usd": 0.0,
    }
    with pytest.raises(remote_modal.RemoteModalError):
        remote_modal.execute_modal_embed_b4(**common, budget_cap_usd=0.50)
    with pytest.raises(remote_modal.RemoteModalError):
        remote_modal.execute_modal_embed_b4(**common, budget_cap_usd=0.75)
    with pytest.raises(remote_modal.RemoteModalError):
        remote_modal.execute_modal_embed_b4(**common, timeout_s=1201.0)
    with pytest.raises(remote_modal.RemoteModalError):
        remote_modal.execute_modal_embed_b4(
            **{**common, "texts_payload": [{"item_id": "a", "source": ""}]}
        )
    with pytest.raises(remote_modal.RemoteModalError):
        remote_modal.execute_modal_embed_b4(
            **{
                **common,
                "texts_payload": [
                    {"item_id": "dup", "source": "def f():\n    return 1\n"},
                    {"item_id": "dup", "source": "def g():\n    return 2\n"},
                ],
            }
        )
    with pytest.raises(remote_modal.RemoteModalError):
        remote_modal.execute_modal_embed_b4(
            **{**common, "texts_payload": [{"source": "def f():\n    return 1\n"}]}
        )
    pack = tmp_path / "pack.npz"
    meta = tmp_path / "meta.json"
    meta.write_text("{}", encoding="utf-8")
    with pytest.raises(remote_modal.RemoteModalError):
        remote_modal.execute_modal_train_bundle(
            train_pack_path=pack,
            pack_meta_path=meta,
            destination=tmp_path / "bundle",
            db_path=tmp_path / "budget.sqlite3",
            credit_usd=30.0,
            spend_limit_usd=0.0,
            execute_real=False,
        )
    pack.write_bytes(b"pack")
    with pytest.raises(remote_modal.RemoteModalError):
        remote_modal.execute_modal_train_bundle(
            train_pack_path=pack,
            pack_meta_path=meta,
            destination=tmp_path / "bundle",
            db_path=tmp_path / "budget.sqlite3",
            credit_usd=30.0,
            spend_limit_usd=0.0,
            timeout_s=1801.0,
            execute_real=False,
        )


def test_download_volume_output_streams_all_files_without_network(
    tmp_path: Path,
) -> None:
    class Entry:
        def __init__(self, path: str, entry_type: str = "file") -> None:
            self.path = path
            self.type = entry_type

    class FakeVolume:
        def __init__(self) -> None:
            self.read_calls: list[str] = []

        def listdir(self, path: str, *, recursive: bool = False) -> list[Entry]:
            assert path == "/out"
            assert recursive is True
            return [
                Entry("out/manifest.json"),
                Entry("out/sub/data.bin"),
                Entry("out/empty-dir/", "directory"),
            ]

        def read_file(self, path: str) -> Any:
            self.read_calls.append(path)
            if path == "/out/manifest.json":
                return iter([b"{\"a\":", b"1}"])
            return b"binary-payload"

    staging = tmp_path / "staging"
    staging.mkdir()
    volume = FakeVolume()
    downloaded = remote_modal._download_volume_output(volume, staging)
    assert downloaded == ["manifest.json", "sub/data.bin"]
    assert (staging / "manifest.json").read_bytes() == b'{"a":1}'
    assert (staging / "sub" / "data.bin").read_bytes() == b"binary-payload"
    assert volume.read_calls == ["/out/manifest.json", "/out/sub/data.bin"]


def test_npz_roundtrip_2d_3d_and_bundle_validation(tmp_path: Path) -> None:
    arrays = {
        "matrix": [[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]],
        "cube": [[[1.0, 2.0], [3.0, 4.0]], [[5.0, 6.0], [7.0, 8.0]]],
        "labels": [0, 1, 2, 3],
    }
    path = run_phase4.write_npz(
        tmp_path / "data.npz", arrays, dtypes={"labels": "<i4"}
    )
    loaded = run_phase4.read_npz(path)
    assert loaded["matrix"] == arrays["matrix"]
    assert loaded["cube"] == arrays["cube"]
    assert loaded["labels"] == [0, 1, 2, 3]
    bundle = tmp_path / "bundle"
    _write_train_bundle(bundle, seed=7)
    validation = run_phase4.validate_exported_bundle(bundle)
    assert validation["features_version"] == "F1/1"
    assert set(validation["graphs"]) == set(export.GRAPH_ABI)
    assert validation["profile_files"] == sorted(
        [*export.REQUIRED_BUNDLE_FILES, "train_metrics.json"]
    )
    assert run_phase4.read_npz(tmp_path / "data.npz", keys=["labels"]) == {
        "labels": [0, 1, 2, 3]
    }


# --- 5. Bout en bout Phase 4 hors ligne -----------------------------------


def test_end_to_end_phase4_extract_blosum_embed_train_export_and_ablation(
    tmp_path: Path,
) -> None:
    dataset = _make_mini_dataset(tmp_path / "dataset")
    out = tmp_path / "out"
    extracted = run_phase4.extract_features(dataset, out, sci_bin=None)
    assert extracted["feature_backend"] == "python_ast_token"
    assert extracted["feature_stats_source"] == "train"
    assert extracted["n_semantic"] > 0
    assert extracted["n_cost"] > 0
    assert extracted["validation_subsplit_counts"] == {
        "tune": extracted["validation_subsplit_counts"]["tune"],
        "calib_temp": extracted["validation_subsplit_counts"]["calib_temp"],
        "calib_conformal": extracted["validation_subsplit_counts"]["calib_conformal"],
        "audit": extracted["validation_subsplit_counts"]["audit"],
    }
    assert all(
        value > 0 for value in extracted["validation_subsplit_counts"].values()
    )
    assert (out / "features_pack.npz").is_file()
    assert (out / "unique_texts.jsonl").is_file()
    meta = json.loads((out / "pack_meta.json").read_text())
    assert meta["feature_stats"]["source"] == "train"
    assert meta["feature_stats"]["train_count"] == sum(
        1 for record in meta["semantic_records"] if record["split"] == "train"
    )
    assert len(meta["feature_stats"]["mean"]) == 328
    assert all(value > 0 for value in meta["feature_stats"]["std"])
    for component in meta["validation_components"]:
        subsplits = {
            meta["validation_subsplit"][example_id]
            for example_id in component["example_ids"]
        }
        assert subsplits == {component["subsplit"]}

    blosum = run_phase4.run_fit_blosum(dataset, out)
    assert blosum["negative_expectation_ok"] is True
    assert blosum["lambda"] in (1, 10, 100)
    assert (out / "code_blosum.json").is_file()
    assert json.loads((out / "code_blosum.json").read_text())["digest"] == blosum["digest"]

    cleanup_calls: list[str] = []

    def mock_embed_runner(*, staging: Path, texts_payload: list[dict[str, str]], **_):
        result = _write_embed_bundle(staging, texts_payload)
        result["actual_cost_usd"] = 0.02
        return result

    embedded = run_phase4.run_pilot_b4(
        out,
        execute_real=True,
        spend_limit_usd=0.0,
        credit_usd=30.0,
        remote_runner=mock_embed_runner,
        volume_cleaner=cleanup_calls.append,
    )
    assert embedded["status"] == "succeeded"
    assert len(cleanup_calls) == 1
    assert (out / "pilot_b4" / "embeddings_fp16.npz").is_file()

    def mock_train_runner(*, staging: Path, **_):
        result = _write_train_bundle(staging, seed=9)
        result["actual_cost_usd"] = 0.03
        return result

    trained = run_phase4.run_train_bundle(
        out,
        execute_real=True,
        spend_limit_usd=0.0,
        credit_usd=30.0,
        remote_runner=mock_train_runner,
        volume_cleaner=cleanup_calls.append,
        git_commit="test-commit",
    )
    assert trained["status"] == "succeeded"
    assert len(cleanup_calls) == 2
    validation = trained["bundle_validation"]
    assert validation["profile_files"] == sorted(
        [*export.REQUIRED_BUNDLE_FILES, "train_metrics.json"]
    )
    bundle_dir = out / "bundle"
    assert verify_manifest(bundle_dir / "manifest.json", bundle_dir)["model_name"] == (
        "sci-poc-v1"
    )
    export.validate_calibration_payload(
        json.loads((bundle_dir / "calibration.json").read_text())
    )
    for graph_name in export.GRAPH_ABI:
        export.validate_onnx_contract(
            (bundle_dir / graph_name).read_bytes(), graph_name
        )
    pack_meta = json.loads((out / "pack_meta.json").read_text())
    assert pack_meta["train_pack"]["embeddings_present"] is True
    assert (out / "train_pack.npz").is_file()

    evaluated = run_phase4.run_evaluate_ablation(dataset, out)
    assert evaluated["bundle_available"] is True
    report_path = out / "ablation_report.json"
    markdown_path = out / "ablation_report.md"
    assert report_path.is_file()
    assert markdown_path.is_file()
    report = json.loads(report_path.read_text())
    assert report["schema"] == run_phase4.SCHEMA_ABLATION
    assert report["feature_stats"]["source"] == "train"
    for split_name in ("validation", "test"):
        split_report = report["splits"][split_name]
        baselines = split_report["semantic_baselines"]
        for baseline_id in ("B1", "B2", "B3", "B4", "B7", "B8", "B9", "B10"):
            assert baselines[baseline_id]["status"] == "measured"
            assert baselines[baseline_id]["strict"] is not None
            assert baselines[baseline_id]["operational"] is not None
        assert baselines["B5"]["status"] == "not_applicable"
        assert baselines["B6"]["status"] == "not_applicable"
        cost_report = split_report["cost"]
        assert cost_report["sci_cost_deterministic"]["status"] == "measured"
        assert cost_report["cost_student_onnx"]["status"] == "measured"
        assert cost_report["cost_student_onnx"]["fpr_optimal"] is not None
        assert split_report["r3_to_r0_degradation"] is not None
        assert split_report["r3_to_r0_degradation"]["passed"] in (True, False)
        assert split_report["g4_verification"]["checked"] > 0
    assert "Label F" in markdown_path.read_text() or "F " in markdown_path.read_text()


def test_ablation_never_treats_label_f_as_binary_negative(tmp_path: Path) -> None:
    dataset = _make_mini_dataset(tmp_path / "dataset")
    out = tmp_path / "out"
    run_phase4.extract_features(dataset, out)
    run_phase4.run_fit_blosum(dataset, out)
    run_phase4.run_evaluate_ablation(dataset, out)
    report = json.loads((out / "ablation_report.json").read_text())
    for split_name in ("validation", "test"):
        split_report = report["splits"][split_name]
        labels = split_report["counts"]["labels"]
        f_count = labels.get("F", 0)
        assert f_count > 0
        b1 = split_report["semantic_baselines"]["B1"]
        strict_truth = labels.get("A", 0) + labels.get("D", 0)
        operational_truth = (
            labels.get("A", 0)
            + labels.get("B", 0)
            + labels.get("C", 0)
            + labels.get("D", 0)
            + labels.get("E", 0)
        )
        assert b1["strict"]["n_truth"] == strict_truth
        assert b1["operational"]["n_truth"] == operational_truth
        assert b1["operational"]["n_truth"] == (
            split_report["counts"]["semantic"] - f_count
        )
    assert report["ablations"]["label_f_policy"] == (
        "excluded_from_binary_denominators_never_negative"
    )


def test_run_phase4_cli_dry_run_all_and_conflicting_modes(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], monkeypatch: pytest.MonkeyPatch
) -> None:
    dataset = _make_mini_dataset(tmp_path / "dataset")
    out = tmp_path / "out"

    def forbid_network(*_args: Any, **_kwargs: Any) -> None:
        raise AssertionError("aucun appel reseau en dry-run")

    monkeypatch.setattr(socket, "socket", forbid_network)
    monkeypatch.setattr(socket, "create_connection", forbid_network)
    code = run_phase4.main(
        [
            "--stage",
            "all",
            "--dataset",
            str(dataset),
            "--out-dir",
            str(out),
            "--dry-run",
        ]
    )
    assert code == 0, capsys.readouterr().err
    payload = json.loads(capsys.readouterr().out)
    assert payload["stage"] == "all"
    for stage_name in (
        "extract_features",
        "fit_blosum",
        "pilot_b4",
        "train_bundle",
        "evaluate_ablation",
    ):
        assert stage_name in payload["stages"]
    assert payload["stages"]["pilot_b4"]["mode"] == "dry_run"
    assert payload["stages"]["pilot_b4"]["network_calls"] == 0
    assert payload["stages"]["train_bundle"]["mode"] == "dry_run"
    assert (out / "ablation_report.json").is_file()
    assert (out / "ablation_report.md").is_file()
    assert (out / "code_blosum.json").is_file()
    registry = BudgetRegistry(out / "budget.sqlite3", budget_cap_usd=10.0)
    assert registry.summary().active_count == 0
    assert registry.summary().spent_usd == 0.0

    conflict = run_phase4.main(
        [
            "--stage",
            "extract_features",
            "--dataset",
            str(dataset),
            "--out-dir",
            str(out),
            "--dry-run",
            "--execute-real",
        ]
    )
    assert conflict == 2
    capsys.readouterr()
    missing_guards = run_phase4.main(
        [
            "--stage",
            "pilot_b4",
            "--dataset",
            str(dataset),
            "--out-dir",
            str(out),
            "--execute-real",
        ]
    )
    assert missing_guards == 1
    capsys.readouterr()
