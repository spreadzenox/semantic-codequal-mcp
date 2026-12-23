"""Independent oracles for the agent A/B benchmark.

None of these modules import or call ``sci`` or any ML model.  They are
deterministic, offline checks derived from the patched repository itself:

* ``tests`` runs the repository's functional test suite in an isolated copy.
* ``duplicates`` detects newly introduced structural duplicate blocks.
* ``cost`` measures controlled workload scaling on base versus patched code.
* ``sql`` executes real SQLite workloads and inspects plans and query counts.

The false-block helper is :func:`is_clean_diff`: a diff is clean exactly when
the functional tests pass, no duplicate block was newly introduced, and no
cost/SQL regression was detected.
"""

from __future__ import annotations

import hashlib
import os
import shutil
import subprocess
import tarfile
import tempfile
import time
from io import BytesIO
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

_DOCKER_GO_IMAGE = "golang:1.24-alpine"


def is_clean_diff(result_or_passed, duplicates=None, regressions=None) -> bool:
    """Return True for a clean diff (passed and zero oracle incidents)."""
    if isinstance(result_or_passed, dict):
        passed = bool(result_or_passed.get("passed", False))
        dup = int(result_or_passed.get("duplicates", 0) or 0)
        reg = int(result_or_passed.get("regressions", 0) or 0)
    else:
        passed = bool(result_or_passed)
        dup = int(duplicates or 0)
        reg = int(regressions or 0)
    return passed and dup == 0 and reg == 0


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def tree_digest(root: Path, exclude_names=("__pycache__", ".git")) -> str:
    """Deterministic SHA-256 of all regular files under *root*."""
    root = Path(root)
    digest = hashlib.sha256()
    for path in sorted(p for p in root.rglob("*") if p.is_file()):
        rel = path.relative_to(root).as_posix()
        if any(part in exclude_names for part in Path(rel).parts):
            continue
        digest.update(rel.encode("utf-8"))
        digest.update(b"\0")
        digest.update(sha256_file(path).encode("ascii"))
        digest.update(b"\n")
    return digest.hexdigest()


def copy_tree_clean(src: Path, dst: Path) -> None:
    """Copy a repository tree without caches or git metadata."""
    src = Path(src)
    dst = Path(dst)

    def _ignore(directory, names):
        skipped = []
        for name in names:
            if name in (".git", "__pycache__", ".pytest_cache", "node_modules"):
                skipped.append(name)
            elif name.endswith((".pyc", ".pyo")):
                skipped.append(name)
        return skipped

    shutil.copytree(src, dst, ignore=_ignore, dirs_exist_ok=True)


def restore_pristine_tests(base_dir: Path, workspace_dir: Path) -> None:
    """Replace tests/ with the pristine base tests to prevent tampering."""
    base_tests = Path(base_dir) / "tests"
    target_tests = Path(workspace_dir) / "tests"
    if not base_tests.is_dir():
        return
    if target_tests.exists():
        shutil.rmtree(target_tests)
    copy_tree_clean(base_tests, target_tests)


def apply_patch(workspace_dir: Path, patch_path: Path) -> None:
    """Apply a unified diff to *workspace_dir* with patch(1)."""
    workspace_dir = Path(workspace_dir)
    patch_path = Path(patch_path)
    if not patch_path.is_file() or patch_path.stat().st_size == 0:
        return
    proc = subprocess.run(
        ["patch", "-p1", "--batch", "--forward", "--no-backup-if-mismatch", "-i", str(patch_path)],
        cwd=workspace_dir,
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        raise RuntimeError(
            f"failed to apply {patch_path.name}: rc={proc.returncode}\n"
            f"stdout={proc.stdout[-1000:]}\nstderr={proc.stderr[-1000:]}"
        )


def materialize_variant(entry: dict, variant: str, destination: Path, root: Path | None = None) -> Path:
    """Create an isolated copy of a task at *variant*.

    ``variant`` is ``base``, ``reference_patch`` or ``naive_patch``.  The
    pristine base tests are always restored after applying a patch.
    """
    root = Path(root or ROOT)
    destination = Path(destination)
    base_dir = root / entry["base_dir"]
    copy_tree_clean(base_dir, destination)
    if variant != "base":
        hidden_dir = root / entry.get("hidden_dir", f"hidden/{entry['id']}")
        patch_file = hidden_dir / f"{variant}.diff"
        apply_patch(destination, patch_file)
    restore_pristine_tests(base_dir, destination)
    return destination


def materialize_from_patch(entry: dict, patch_text: str, destination: Path, root: Path | None = None) -> Path:
    """Create an isolated copy of base and apply an agent-produced patch."""
    root = Path(root or ROOT)
    destination = Path(destination)
    base_dir = root / entry["base_dir"]
    copy_tree_clean(base_dir, destination)
    if patch_text.strip():
        patch_file = destination.parent / f"{entry['id']}_agent.diff"
        patch_file.write_text(patch_text, encoding="utf-8")
        apply_patch(destination, patch_file)
    restore_pristine_tests(base_dir, destination)
    return destination


_GO_CACHE_DIR: Path | None = None


def _go_cache_dir() -> Path:
    global _GO_CACHE_DIR
    if _GO_CACHE_DIR is None:
        path = Path("/tmp/b4prep_gocache")
        path.mkdir(parents=True, exist_ok=True)
        try:
            os.chmod(path, 0o777)
        except OSError:
            pass
        _GO_CACHE_DIR = path
    return _GO_CACHE_DIR


def cleanup_go_cache() -> None:
    global _GO_CACHE_DIR
    if _GO_CACHE_DIR is not None:
        path = Path(_GO_CACHE_DIR)
        shutil.rmtree(path, ignore_errors=True)
        if path.exists():
            try:
                subprocess.run(
                    ["docker", "run", "--rm", "-v", f"{path.parent}:/host", "alpine:latest",
                     "sh", "-c", f"rm -rf /host/{path.name}"],
                    capture_output=True, timeout=60,
                )
            except (OSError, subprocess.SubprocessError):
                pass
        _GO_CACHE_DIR = None


def _tar_workspace(workspace: Path, extra_files: dict[str, str] | None = None) -> bytes:
    buffer = BytesIO()
    with tarfile.open(fileobj=buffer, mode="w") as archive:
        for path in sorted(p for p in Path(workspace).rglob("*") if p.is_file()):
            rel_parts = path.relative_to(workspace).parts
            if any(part in (".git", "__pycache__", "node_modules") for part in rel_parts):
                continue
            rel = path.relative_to(workspace).as_posix()
            archive.add(path, arcname=rel)
        for rel, content in (extra_files or {}).items():
            data = content.encode("utf-8")
            info = tarfile.TarInfo(name=rel)
            info.size = len(data)
            info.mode = 0o644
            archive.addfile(info, BytesIO(data))
    return buffer.getvalue()


def run_docker_go(workspace: Path, argv: list[str], extra_files: dict[str, str] | None = None,
                  env: dict[str, str] | None = None, timeout: int = 180) -> dict:
    """Run a Go command in an offline, read-only hardened container."""
    archive_bytes = _tar_workspace(workspace, extra_files)
    cache = _go_cache_dir()
    container_args = [
        "docker", "run", "--rm", "-i",
        "--network", "none",
        "--read-only",
        "--cap-drop", "ALL",
        "--security-opt", "no-new-privileges",
        "--pids-limit", "128",
        "--memory", "2g",
        "--cpus", "2",
        "--tmpfs", "/tmp:rw,exec,nosuid,nodev,size=256m",
        "--tmpfs", "/work:rw,exec,nosuid,nodev,size=512m",
        "--user", "65534:65534",
        "-v", f"{cache}:/cache:rw",
        "-e", "GOCACHE=/cache",
        "-e", "GOPROXY=off",
        "-e", "GOTOOLCHAIN=local",
        "-e", "HOME=/tmp",
        "-e", "GO111MODULE=on",
    ]
    for key, value in (env or {}).items():
        container_args.extend(["-e", f"{key}={value}"])
    container_args.extend([
        "-w", "/tmp", _DOCKER_GO_IMAGE,
        "sh", "-c",
        "set -e; rm -rf /tmp/work; mkdir -p /tmp/work; cd /tmp/work; tar xf -; "
        "set +e; \"$@\"; status=$?; chmod -R a+rwX /cache 2>/dev/null; exit $status",
        "sh", *argv,
    ])
    started = time.monotonic()
    try:
        proc = subprocess.run(
            container_args,
            input=archive_bytes,
            capture_output=True,
            timeout=timeout,
        )
        return {
            "returncode": proc.returncode,
            "stdout": proc.stdout.decode("utf-8", "replace"),
            "stderr": proc.stderr.decode("utf-8", "replace"),
            "elapsed_ms": round((time.monotonic() - started) * 1000.0, 3),
        }
    except subprocess.TimeoutExpired as exc:
        return {
            "returncode": 124,
            "stdout": (exc.stdout or b"").decode("utf-8", "replace") if isinstance(exc.stdout, bytes) else (exc.stdout or ""),
            "stderr": (exc.stderr or b"").decode("utf-8", "replace") if isinstance(exc.stderr, bytes) else (exc.stderr or ""),
            "elapsed_ms": round((time.monotonic() - started) * 1000.0, 3),
            "timeout": True,
        }


def run_in_workspace(entry: dict, workspace: Path, argv: list[str],
                     extra_files: dict[str, str] | None = None,
                     env: dict[str, str] | None = None,
                     timeout: int = 180) -> dict:
    """Execute *argv* for a workspace using the runtime declared by a task."""
    workspace = Path(workspace)
    runtime = entry.get("runtime", "")
    merged_env = os.environ.copy()
    merged_env.update({
        "PYTHONDONTWRITEBYTECODE": "1",
        "PYTHONUNBUFFERED": "1",
    })
    for key in ("HIDDEN_SIZES", "AGENT_AB_WORKDIR", "AGENT_AB_HIDDEN"):
        merged_env.pop(key, None)
    if env:
        merged_env.update({str(k): str(v) for k, v in env.items()})
    if runtime.startswith("docker:golang"):
        return run_docker_go(workspace, argv, extra_files=extra_files, env=env, timeout=timeout)
    started = time.monotonic()
    try:
        proc = subprocess.run(
            argv,
            cwd=workspace,
            env=merged_env,
            capture_output=True,
            timeout=timeout,
        )
        return {
            "returncode": proc.returncode,
            "stdout": proc.stdout.decode("utf-8", "replace"),
            "stderr": proc.stderr.decode("utf-8", "replace"),
            "elapsed_ms": round((time.monotonic() - started) * 1000.0, 3),
        }
    except subprocess.TimeoutExpired as exc:
        out = exc.stdout if isinstance(exc.stdout, bytes) else (exc.stdout or "").encode()
        err = exc.stderr if isinstance(exc.stderr, bytes) else (exc.stderr or "").encode()
        return {
            "returncode": 124,
            "stdout": out.decode("utf-8", "replace"),
            "stderr": err.decode("utf-8", "replace"),
            "elapsed_ms": round((time.monotonic() - started) * 1000.0, 3),
            "timeout": True,
        }
    except FileNotFoundError as exc:
        return {
            "returncode": 127,
            "stdout": "",
            "stderr": str(exc),
            "elapsed_ms": round((time.monotonic() - started) * 1000.0, 3),
        }


def compile_and_run_rust(workspace: Path, source: Path, extra_args: list[str] | None = None,
                         env: dict[str, str] | None = None, timeout: int = 180) -> dict:
    """Compile a Rust harness against src/lib.rs and run it (local rustc)."""
    workspace = Path(workspace)
    source = Path(source)
    tmp = Path(tempfile.mkdtemp(prefix="b4prep_rust_"))
    started = time.monotonic()
    try:
        lib_compile = subprocess.run(
            ["rustc", "--edition=2021", "--crate-type=lib", "--crate-name", "app",
             str(workspace / "src" / "lib.rs"), "-o", str(tmp / "libapp.rlib")],
            cwd=workspace, capture_output=True, text=True, timeout=timeout,
        )
        if lib_compile.returncode != 0:
            return {
                "returncode": lib_compile.returncode,
                "stdout": "",
                "stderr": lib_compile.stderr,
                "elapsed_ms": round((time.monotonic() - started) * 1000.0, 3),
            }
        if source.name == "run.rs" and source.parent.name == "tests":
            binary = tmp / "tests"
            compile_cmd = [
                "rustc", "--edition=2021", "--test", str(source),
                "--extern", f"app={tmp / 'libapp.rlib'}", "-L", str(tmp),
                "-o", str(binary),
            ]
        else:
            binary = tmp / "workload"
            compile_cmd = [
                "rustc", "--edition=2021", "-O", str(source),
                "--extern", f"app={tmp / 'libapp.rlib'}", "-L", str(tmp),
                "-o", str(binary),
            ]
        compile_proc = subprocess.run(
            compile_cmd, cwd=workspace, capture_output=True, text=True, timeout=timeout,
        )
        if compile_proc.returncode != 0:
            return {
                "returncode": compile_proc.returncode,
                "stdout": compile_proc.stdout,
                "stderr": compile_proc.stderr,
                "elapsed_ms": round((time.monotonic() - started) * 1000.0, 3),
            }
        run_env = os.environ.copy()
        run_env["PYTHONDONTWRITEBYTECODE"] = "1"
        if env:
            run_env.update({str(k): str(v) for k, v in env.items()})
        run_proc = subprocess.run(
            [str(binary), *(extra_args or [])],
            cwd=workspace, env=run_env, capture_output=True, text=True, timeout=timeout,
        )
        return {
            "returncode": run_proc.returncode,
            "stdout": run_proc.stdout,
            "stderr": run_proc.stderr,
            "elapsed_ms": round((time.monotonic() - started) * 1000.0, 3),
        }
    except subprocess.TimeoutExpired as exc:
        return {
            "returncode": 124,
            "stdout": exc.stdout.decode("utf-8", "replace") if isinstance(exc.stdout, bytes) else (exc.stdout or ""),
            "stderr": exc.stderr.decode("utf-8", "replace") if isinstance(exc.stderr, bytes) else (exc.stderr or ""),
            "elapsed_ms": round((time.monotonic() - started) * 1000.0, 3),
            "timeout": True,
        }
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def parse_workload_json(stdout: str) -> dict:
    """Extract the JSON workload payload from stdout (supports Go marker)."""
    import json

    for line in reversed(stdout.splitlines()):
        text = line.strip()
        if text.startswith("HIDDEN_METRICS:"):
            text = text[len("HIDDEN_METRICS:"):].strip()
        if text.startswith("{"):
            try:
                data = json.loads(text)
            except json.JSONDecodeError:
                continue
            if "sizes" in data:
                return data
    raise ValueError(f"workload did not emit JSON metrics: {stdout[-500:]!r}")
