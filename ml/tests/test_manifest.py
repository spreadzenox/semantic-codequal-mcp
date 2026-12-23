from __future__ import annotations

import json
from pathlib import Path

import pytest

from sci_ml_jobs.manifest import (
    ManifestValidationError,
    ManifestVerificationError,
    build_manifest,
    dumps_manifest,
    sha256_file,
    verify_manifest,
    write_manifest,
)


def make_artifacts(root: Path) -> None:
    (root / "model").mkdir(parents=True, exist_ok=True)
    (root / "tokenizer").mkdir(parents=True, exist_ok=True)
    (root / "model" / "encoder.onnx").write_bytes(b"fake-onnx-payload-v1")
    (root / "tokenizer" / "vocab.json").write_bytes(b'{"a": 1}\n')
    (root / "calibration.bin").write_bytes(bytes(range(64)))


def build_sample(root: Path) -> dict:
    return build_manifest(
        root,
        model_name="code-rank-embed",
        artifact_type="onnx",
        ir_version="1",
        git_commit="6ea5f4f",
        metrics={"recall_at_10": 0.91, "threshold": 0.5},
        created_at_utc="2026-12-15T12:00:00Z",
    )


def test_build_manifest_is_deterministic_and_sorted(tmp_path: Path) -> None:
    root = tmp_path / "artifacts"
    make_artifacts(root)
    manifest_a = build_sample(root)
    manifest_b = build_sample(root)
    assert manifest_a == manifest_b
    assert set(manifest_a) == {
        "model_name",
        "artifact_type",
        "ir_version",
        "git_commit",
        "created_at_utc",
        "files",
        "metrics",
    }
    paths = [entry["path"] for entry in manifest_a["files"]]
    assert paths == sorted(paths)
    assert paths == ["calibration.bin", "model/encoder.onnx", "tokenizer/vocab.json"]
    for entry in manifest_a["files"]:
        assert set(entry) == {"path", "sha256", "size_bytes"}
        assert entry["sha256"] == sha256_file(root / entry["path"])
        assert entry["size_bytes"] == (root / entry["path"]).stat().st_size
    assert dumps_manifest(manifest_a) == dumps_manifest(manifest_b)
    assert dumps_manifest(manifest_a).endswith("\n")


def test_write_and_verify_manifest_success(tmp_path: Path) -> None:
    root = tmp_path / "artifacts"
    make_artifacts(root)
    manifest = build_sample(root)
    manifest_path = write_manifest(manifest, root / "manifest.json")
    raw = manifest_path.read_text(encoding="utf-8")
    assert raw == dumps_manifest(manifest)
    verified = verify_manifest(manifest_path, root)
    assert verified == manifest


def test_verify_detects_corrupted_file_same_size(tmp_path: Path) -> None:
    root = tmp_path / "artifacts"
    make_artifacts(root)
    manifest = build_sample(root)
    manifest_path = write_manifest(manifest, root / "manifest.json")
    target = root / "model" / "encoder.onnx"
    original = target.read_bytes()
    corrupted = b"X" * len(original)
    target.write_bytes(corrupted)
    assert target.stat().st_size == len(original)
    with pytest.raises(ManifestVerificationError, match="SHA-256 divergent"):
        verify_manifest(manifest_path, root)


def test_verify_detects_missing_file(tmp_path: Path) -> None:
    root = tmp_path / "artifacts"
    make_artifacts(root)
    manifest_path = write_manifest(build_sample(root), root / "manifest.json")
    (root / "tokenizer" / "vocab.json").unlink()
    with pytest.raises(ManifestVerificationError, match="manquant"):
        verify_manifest(manifest_path, root)


def test_verify_detects_modified_size(tmp_path: Path) -> None:
    root = tmp_path / "artifacts"
    make_artifacts(root)
    manifest_path = write_manifest(build_sample(root), root / "manifest.json")
    with (root / "calibration.bin").open("ab") as handle:
        handle.write(b"extra")
    with pytest.raises(ManifestVerificationError, match="Taille divergente"):
        verify_manifest(manifest_path, root)


def test_build_manifest_validates_type_commit_and_paths(tmp_path: Path) -> None:
    root = tmp_path / "artifacts"
    make_artifacts(root)
    with pytest.raises(ManifestValidationError):
        build_manifest(
            root,
            model_name="m",
            artifact_type="pickle",
            ir_version="1",
            git_commit="abc",
        )
    with pytest.raises(ManifestValidationError):
        build_manifest(
            root,
            model_name="m",
            artifact_type="onnx",
            ir_version="1",
            git_commit="",
        )
    with pytest.raises(ManifestValidationError):
        build_manifest(
            root,
            model_name="m",
            artifact_type="onnx",
            ir_version="1",
            git_commit="abc",
            files=["../escape.onnx"],
        )
    with pytest.raises(ManifestValidationError):
        build_manifest(
            root,
            model_name="m",
            artifact_type="onnx",
            ir_version="1",
            git_commit="abc",
            files=["does-not-exist.onnx"],
        )


def test_verify_rejects_bad_schema_and_traversal(tmp_path: Path) -> None:
    root = tmp_path / "artifacts"
    make_artifacts(root)
    manifest = build_sample(root)
    manifest_path = root / "manifest.json"

    broken = dict(manifest)
    del broken["metrics"]
    manifest_path.write_text(json.dumps(broken), encoding="utf-8")
    with pytest.raises(ManifestValidationError):
        verify_manifest(manifest_path, root)

    traversal = json.loads(json.dumps(manifest))
    traversal["files"][0]["path"] = "../outside.bin"
    manifest_path.write_text(json.dumps(traversal), encoding="utf-8")
    with pytest.raises(ManifestValidationError):
        verify_manifest(manifest_path, root)

    bad_sha = json.loads(json.dumps(manifest))
    bad_sha["files"][0]["sha256"] = "not-a-sha"
    manifest_path.write_text(json.dumps(bad_sha), encoding="utf-8")
    with pytest.raises(ManifestValidationError):
        verify_manifest(manifest_path, root)


def test_verify_missing_manifest_raises(tmp_path: Path) -> None:
    with pytest.raises(ManifestVerificationError):
        verify_manifest(tmp_path / "absent.json", tmp_path)
