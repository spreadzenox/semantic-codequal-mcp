"""Independent functional test runner for bench/agent_ab_oss."""

from __future__ import annotations

import subprocess
import sys
import tempfile
import time
from pathlib import Path

from . import env_clean


def run_tests(entry: dict, workspace: Path, test_file: Path) -> dict:
    runtime = entry["runtime"]
    test_rel = entry["test_rel"]
    timeout_s = int(entry.get("test_timeout_s", 30))
    t0 = time.monotonic()

    if runtime == "python":
        r = subprocess.run(
            [sys.executable, "-m", "unittest", str(workspace / test_rel)],
            cwd=str(workspace),
            env={**env_clean(), "PYTHONPATH": str(workspace)},
            capture_output=True,
            text=True,
            timeout=timeout_s,
        )
    elif runtime == "node_docker":
        r = subprocess.run(
            [
                "docker",
                "run",
                "--rm",
                "--network",
                "none",
                "--memory",
                "512m",
                "--cpus",
                "1",
                "-v",
                f"{workspace}:/work:ro",
                "-w",
                "/work",
                "node:22-bookworm",
                "node",
                "--experimental-strip-types",
                "--test",
                test_rel,
            ],
            capture_output=True,
            text=True,
            timeout=timeout_s,
        )
    elif runtime == "go_docker":
        pkg = entry["go_pkg"]
        test_filter = entry["go_test_filter"]
        gocache = Path.home() / ".cache" / "sci_oss_repos" / ".gocache"
        gocache.mkdir(parents=True, exist_ok=True)
        r = subprocess.run(
            [
                "docker",
                "run",
                "--rm",
                "--network",
                "none",
                "--memory",
                "768m",
                "--cpus",
                "2",
                "-e",
                "HOME=/tmp",
                "-e",
                "GOCACHE=/gocache",
                "-v",
                f"{gocache}:/gocache",
                "-v",
                f"{workspace}:/work:ro",
                "-w",
                "/work",
                "golang:1.24-alpine",
                "go",
                "test",
                "-run",
                test_filter,
                f"./{pkg}",
            ],
            capture_output=True,
            text=True,
            timeout=max(timeout_s, 90),
        )
    elif runtime == "rustc":
        target_rs = workspace / entry["target_file"]
        if not target_rs.is_file():
            return {
                "passed": False,
                "exit_code": 1,
                "stdout": "",
                "stderr": f"target_file_missing: {entry['target_file']}",
                "elapsed_ms": round((time.monotonic() - t0) * 1000.0, 2),
            }
        with tempfile.TemporaryDirectory(prefix="sci_rstest_") as td:
            td_path = Path(td)
            combined = td_path / "test_harness.rs"
            # Support optional helper crate (serde_core compiled with OUT_DIR private.rs).
            extra_args: list[str] = []
            if entry.get("needs_serde_core"):
                (td_path / "private.rs").write_text(
                    "#[doc(hidden)]\n"
                    "pub mod __private228 {\n"
                    "    #[doc(hidden)]\n"
                    "    pub use crate::private::*;\n"
                    "}\n",
                    encoding="utf-8",
                )
                rlib = td_path / "libserde_core.rlib"
                c_dep = subprocess.run(
                    [
                        "rustc",
                        "--edition=2021",
                        "--crate-name",
                        "serde_core",
                        "--crate-type=lib",
                        str(workspace / "serde_core/src/lib.rs"),
                        "-o",
                        str(rlib),
                        "--cfg",
                        'feature="std"',
                    ],
                    env={**env_clean(), "OUT_DIR": str(td_path)},
                    capture_output=True,
                    text=True,
                    timeout=timeout_s,
                )
                if c_dep.returncode != 0:
                    return {
                        "passed": False,
                        "exit_code": c_dep.returncode,
                        "stdout": c_dep.stdout,
                        "stderr": f"serde_core compile failed: {c_dep.stderr}",
                        "elapsed_ms": round((time.monotonic() - t0) * 1000.0, 2),
                    }
                extra_args = ["--extern", f"serde_core={rlib}"]
            combined.write_text(
                target_rs.read_text(encoding="utf-8")
                + "\n\n"
                + test_file.read_text(encoding="utf-8"),
                encoding="utf-8",
            )
            bin_path = td_path / "tbin"
            comp = subprocess.run(
                [
                    "rustc",
                    "--edition=2021",
                    "--test",
                    str(combined),
                    "-o",
                    str(bin_path),
                    *extra_args,
                ],
                capture_output=True,
                text=True,
                timeout=timeout_s,
            )
            if comp.returncode != 0:
                return {
                    "passed": False,
                    "exit_code": comp.returncode,
                    "stdout": comp.stdout,
                    "stderr": f"rustc test compile failed: {comp.stderr}",
                    "elapsed_ms": round((time.monotonic() - t0) * 1000.0, 2),
                }
            r = subprocess.run([str(bin_path)], capture_output=True, text=True, timeout=timeout_s)
    else:
        raise ValueError(f"unsupported runtime: {runtime}")

    return {
        "passed": r.returncode == 0,
        "exit_code": r.returncode,
        "stdout": r.stdout,
        "stderr": r.stderr,
        "elapsed_ms": round((time.monotonic() - t0) * 1000.0, 2),
    }
