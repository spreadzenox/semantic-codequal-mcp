"""Functional test-suite oracle.

Runs the task's real test command in an isolated copy of the patched
repository.  Pristine tests from the base tree are restored first so an agent
cannot weaken or delete them.
"""

from __future__ import annotations

import time
from pathlib import Path

from . import restore_pristine_tests, run_in_workspace

MAX_OUTPUT = 4000


def run_tests(entry: dict, workspace: Path, base_dir: Path | None = None,
              timeout: int = 180) -> dict:
    workspace = Path(workspace)
    if base_dir is not None and Path(base_dir).is_dir():
        restore_pristine_tests(Path(base_dir), workspace)
    started = time.monotonic()
    command = list(entry["tests_cmd"])
    result = run_in_workspace(entry, workspace, command, timeout=timeout)
    elapsed_ms = round((time.monotonic() - started) * 1000.0, 3)
    stdout = result.get("stdout", "")
    stderr = result.get("stderr", "")
    passed = result["returncode"] == 0 and not result.get("timeout")
    return {
        "passed": bool(passed),
        "exit_code": int(result["returncode"]),
        "timeout": bool(result.get("timeout", False)),
        "elapsed_ms": float(result.get("elapsed_ms", elapsed_ms)),
        "stdout": stdout[-MAX_OUTPUT:],
        "stderr": stderr[-MAX_OUTPUT:],
        "stdout_lines": len(stdout.splitlines()),
        "stderr_lines": len(stderr.splitlines()),
        "command": command,
    }


def evaluate(entry: dict, workspace: Path, base_dir: Path | None = None,
             hidden_dir: Path | None = None) -> dict:
    return run_tests(entry, workspace, base_dir=base_dir)
