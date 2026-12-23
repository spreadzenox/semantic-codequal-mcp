"""Explicit paid L4 smoke run. No Modal calls on import."""

from pathlib import Path

from sci_ml_jobs.budget import BudgetRegistry

TMP = Path("/tmp/sci_v2_pilot")
TIMEOUT = 600


def ledger():
    TMP.mkdir(mode=0o700, exist_ok=True)
    return BudgetRegistry(
        TMP / "billing.sqlite", budget_cap_usd=0.95, margin_ratio=0.5, max_timeout_s=1200
    )


def image():
    import modal

    return (
        modal.Image.debian_slim(python_version="3.11")
        .apt_install("libgomp1")
        .pip_install(
            "torch==2.6.0",
            "transformers==4.49.0",
            "onnx==1.17.0",
            "lightgbm==4.6.0",
            "xgboost==2.1.4",
            "catboost==1.2.8",
            "pyarrow==19.0.1",
            "numpy==1.26.4",
            "scipy==1.15.2",
            "scikit-learn==1.6.1",
        )
    )


def invoke(job):
    import hashlib

    import modal

    from .abi_v2 import dumps, require
    from .pilot_worker import worker

    b = ledger()
    require(
        b.summary().active_count == 1 and b.get_reservation(job).status == "running", "reservation"
    )
    out = TMP / job
    out.mkdir()
    app = modal.App("sci-w3b-l4")
    img = image().add_local_python_source("sci_ml_jobs", "sci_ml_jobs_v2", "sci_bench")
    remote = app.function(
        image=img,
        gpu="L4",
        cpu=(2, 2),
        memory=(8192, 8192),
        retries=0,
        max_containers=1,
        timeout=TIMEOUT,
        startup_timeout=120,
        scaledown_window=2,
    )(worker)
    with modal.enable_output(), app.run():
        graphs, refs, flags, stats = remote.remote((TMP / "data").read_bytes())
    print(stats)
    for name, value in graphs.items():
        (out / name).write_bytes(value)
    (out / "refs").write_bytes(refs)
    (out / "flags").write_bytes(dumps(flags))
    (out / "stats").write_bytes(dumps(stats))
    (out / "sha").write_bytes(dumps({k: hashlib.sha256(v).hexdigest() for k, v in graphs.items()}))


def parity(job):
    """Test-only calibration fixture. Never publish or reuse its audit fields."""
    import shutil
    import subprocess

    from sci_ml_jobs.manifest import sha256_file

    from . import abi_v2 as abi
    from .export_onnx_v2 import INPUTS
    from .pilot_data import ROOT

    out = TMP / job
    bundle = Path("/tmp/sci_v2_pilot_bundle")
    bundle.mkdir(mode=0o700)
    try:
        hashes = abi.loads((out / "sha").read_bytes())
        for name in INPUTS:
            file = name + ".onnx"
            shutil.copyfile(out / file, bundle / file)
            abi.require(sha256_file(bundle / file) == hashes[file], file)
        schema = abi.loads((TMP / "data").read_bytes())["schema"]
        (bundle / "features.json").write_bytes(abi.dumps(schema))
        calibration = abi.loads((ROOT / "fixtures/ml/v2_valid/calibration.json").read_bytes())
        calibration["features_sha256"] = sha256_file(bundle / "features.json")
        (bundle / "calibration.json").write_bytes(abi.dumps(calibration))
        manifest = abi.make_manifest(bundle, "synthetic-tests-only", "w3b-local-pilot")
        raw = abi.dumps(manifest)
        import hashlib

        digest = hashlib.sha256(raw).hexdigest()
        (bundle / "manifest.json").write_bytes(raw)
        abi.verify_bundle(bundle, digest)
        print(digest, flush=True)
        refs = abi.loads((out / "refs").read_bytes())
        lines = []
        for name in INPUTS:
            for x, y in refs[name]:
                lines.extend(" ".join(map(str, row)) for row in x)
                lines.append(" ".join(str(a) for row in y for a in row))
        lines.append(" ".join(map(str, abi.loads((out / "flags").read_bytes()))))
        subprocess.run([TMP / "parity", bundle], input="\n".join(lines), text=True, check=True)
    finally:
        shutil.rmtree(bundle)


def settle(job, items, app_ids, status="succeeded"):
    """Settle using per-object Modal totals, retaining precision beyond SQLite's 6 places."""
    from decimal import Decimal

    from .abi_v2 import dumps, require

    matched = [r for r in items if r.object_id in app_ids]
    require(app_ids and {r.object_id for r in matched} == set(app_ids), "incomplete billing")
    amount = sum((r.cost for r in matched), Decimal(0))
    require(amount.is_finite() and amount >= 0, "billing")
    receipt = dict(total=str(amount), charges=[(r.object_id, str(r.cost)) for r in matched])
    (TMP / job / "receipt.json").write_bytes(dumps(receipt))
    return ledger().settle(job, float(amount), status)


def build_checker():
    """Standalone harness linked with existing Cargo dependencies, without a workspace build."""
    import subprocess

    from .pilot_data import ROOT

    target = ROOT / "target/debug"
    search = [target / "deps", *(target / "build").glob("*/*/out")]
    lib = max(
        (p for folder in search for p in folder.glob("libsci_ml-*.rlib")),
        key=lambda p: p.stat().st_mtime,
    )
    subprocess.run(
        [
            "rustc",
            "--edition=2021",
            Path(__file__).with_name("parity.rs"),
            "--extern",
            f"sci_ml={lib}",
            *[f"-Ldependency={p}" for p in search],
            "-o",
            TMP / "parity",
        ],
        check=True,
    )


def run():
    """Explicit submission. Keep the reservation until Modal reports all charges."""
    import fcntl

    from .abi_v2 import dumps, require
    from .pilot_data import prepare

    b = ledger()
    with (TMP / "lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        require(not b.summary().active_count, "active reservation")
        build_checker()
        try:
            (TMP / "data").write_bytes(dumps(prepare()))
            job = b.reserve("L4", TIMEOUT)
            b.mark_running(job)
            print("Reservation", job, flush=True)
            invoke(job)
            parity(job)
        finally:
            (TMP / "data").unlink(missing_ok=True)
            (TMP / "parity").unlink(missing_ok=True)
            if "job" in locals():
                for path in (TMP / job).glob("*"):
                    if path.suffix == ".onnx" or path.name in ("refs", "flags"):
                        path.unlink()
