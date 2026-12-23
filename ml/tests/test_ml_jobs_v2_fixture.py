"""Rebuild only the synthetic cross-language fixture with NumPy installed."""

from pathlib import Path

from test_ml_jobs_v2 import SHA, metrics, template

from sci_ml_jobs.manifest import sha256_file
from sci_ml_jobs_v2 import abi_v2 as abi
from sci_ml_jobs_v2 import calibration_v2 as cal
from sci_ml_jobs_v2 import export_onnx_v2 as ex

ROOT = Path(__file__).resolve().parents[2] / "fixtures/ml/v2_valid"


def regenerate():
    import numpy as np

    ROOT.mkdir(parents=True, exist_ok=True)
    weights = ex.default_weights()
    for name, raw in ex.build_graphs(weights).items():
        (ROOT / name).write_bytes(raw)
    (ROOT / "features.json").write_bytes(abi.dumps(abi.build_features(SHA, SHA)))
    config = template()
    config["features_sha256"] = sha256_file(ROOT / "features.json")
    calibration = cal.evaluate_audit_and_build_calibration(config, metrics())
    (ROOT / "calibration.json").write_bytes(abi.dumps(calibration))
    manifest = abi.make_manifest(ROOT, "synthetic-tests-only", "fixture")
    manifest["created_at_utc"] = "2026-01-01T00:00:00Z"
    (ROOT / "manifest.json").write_bytes(abi.dumps(manifest))
    rows = {}
    for graph in ex.INPUTS:
        rows[graph] = []
        for x in ex.vectors(graph, 200):
            inputs = {k: np.asarray(v, dtype=np.float32) for k, v in x.items()}
            y = ex.reference(graph, weights, inputs)
            rows[graph].append([[a.tolist() for a in block.values()] for block in (inputs, y)])
    rows["flags_weight"] = weights["cost_flags_weight"]
    (ROOT / "reference_vectors.json").write_bytes(abi.dumps(rows))


def test_fixture():
    abi.verify_bundle(ROOT, sha256_file(ROOT / "manifest.json"))


if __name__ == "__main__":
    regenerate()
