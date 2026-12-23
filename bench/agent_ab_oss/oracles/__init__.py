"""Independent oracles for bench/agent_ab_oss (zero dependency on `sci`)."""

from __future__ import annotations

import os
import shutil
import subprocess
from pathlib import Path

ARTIFACT_EXCLUDES = [
    "__pycache__/",
    "*.pyc",
    "*.pyo",
    ".pytest_cache/",
    ".mypy_cache/",
    ".ruff_cache/",
    "node_modules/",
    "target/",
    "opencode.json",
    "*.db-wal",
    "*.db-shm",
    "*.db-journal",
]


def apply_patch(workspace: Path, patch_path: Path) -> None:
    text = patch_path.read_text(encoding="utf-8")
    if not text.strip():
        return
    r = subprocess.run(
        ["git", "-C", str(workspace), "apply", "--whitespace=nowarn", "-p1"],
        input=text,
        text=True,
        capture_output=True,
    )
    if r.returncode != 0:
        raise RuntimeError(f"git apply failed for {patch_path}: {r.stderr}")


def copy_repo_at_commit(repo_cache: Path, commit: str, dst: Path) -> None:
    """Clone a local pinned OSS repo cleanly at `commit` (no hardlink pollution)."""
    r = subprocess.run(
        ["git", "clone", "--no-hardlinks", "-q", str(repo_cache), str(dst)],
        capture_output=True,
        text=True,
    )
    if r.returncode != 0:
        raise RuntimeError(f"git clone failed: {r.stderr}")
    r = subprocess.run(
        ["git", "-C", str(dst), "checkout", "-q", commit],
        capture_output=True,
        text=True,
    )
    if r.returncode != 0:
        raise RuntimeError(f"git checkout {commit} failed: {r.stderr}")
    subprocess.run(["git", "-C", str(dst), "config", "user.name", "bench"], check=True)
    subprocess.run(["git", "-C", str(dst), "config", "user.email", "bench@local"], check=True)
    subprocess.run(["git", "-C", str(dst), "config", "commit.gpgsign", "false"], check=True)


def install_task_tests(task_dir: Path, workspace: Path, test_rel: str) -> None:
    src = task_dir / Path(test_rel).name
    dst = workspace / test_rel
    dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(src, dst)


def is_clean_diff(passed: bool, duplicates: int, regressions: int) -> bool:
    return bool(passed and duplicates == 0 and regressions == 0)


def env_clean() -> dict[str, str]:
    env = dict(os.environ)
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    return env
