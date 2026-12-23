"""Isolation Docker rootless/non-privilegiee et execution bornee.

Genere des commandes ``docker run`` durcies (reseau none, racine en lecture
seule, capacites supprimees, no-new-privileges, limites PID/memoire/CPU/tmpfs,
montages d'entree en lecture seule) puis execute avec troncature bornee de la
sortie et kill force au timeout. Aucun secret, socket Docker ni home n'est
monte.
"""

from __future__ import annotations

import contextlib
import math
import re
import shutil
import subprocess
import threading
import time
import uuid
from collections.abc import Callable, Mapping, Sequence
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any

MAX_OUTPUT_BYTES = 1024 * 1024
_MEMORY_RE = re.compile(r"^[0-9]+(?:\.[0-9]+)?[bkmgBKMG]?$")
_USER_RE = re.compile(r"^[A-Za-z_][A-Za-z0-9_.-]*(?::[A-Za-z0-9_.-]+)?$|^[0-9]+(?::[0-9]+)?$")
_FORBIDDEN_SOURCE_PARTS = frozenset(
    {
        ".ssh",
        ".aws",
        ".gnupg",
        ".docker",
        ".kube",
        ".config",
        ".modal.toml",
        ".env",
        ".netrc",
        "id_rsa",
        "id_ed25519",
    }
)


class SandboxError(Exception):
    """Erreur de configuration ou d'execution de la sandbox."""


class SandboxValidationError(SandboxError):
    """Specification de sandbox invalide ou dangereuse."""


class SandboxUnavailableError(SandboxError):
    """Runtime Docker indisponible ou refusant le lancement."""


@dataclass(frozen=True)
class SandboxSpec:
    image: str
    command: tuple[str, ...]
    ro_mounts: tuple[tuple[str, str], ...] = ()
    timeout_s: float = 10.0
    max_output_bytes: int = MAX_OUTPUT_BYTES
    memory: str = "512m"
    cpus: float = 1.0
    pids_limit: int = 128
    tmpfs_size_mb: int = 128
    tmpfs_target: str = "/work"
    workdir: str | None = None
    user: str = "65532:65532"

    def validated(self) -> SandboxSpec:
        if not isinstance(self.image, str) or not self.image.strip():
            raise SandboxValidationError("image doit etre non vide")
        if any(ch.isspace() for ch in self.image):
            raise SandboxValidationError("image ne doit pas contenir d'espace")
        if isinstance(self.command, str):
            raise SandboxValidationError("command doit etre une sequence d'arguments")
        command = tuple(self.command)
        if not command:
            raise SandboxValidationError("command ne doit pas etre vide")
        if any(not isinstance(arg, str) or "\x00" in arg for arg in command):
            raise SandboxValidationError("chaque argument de command doit etre une chaine")
        if isinstance(self.timeout_s, bool) or not isinstance(self.timeout_s, (int, float)):
            raise SandboxValidationError("timeout_s doit etre un nombre")
        timeout_s = float(self.timeout_s)
        if not math.isfinite(timeout_s) or timeout_s <= 0:
            raise SandboxValidationError("timeout_s doit etre fini et > 0")
        if isinstance(self.max_output_bytes, bool) or not isinstance(
            self.max_output_bytes, int
        ):
            raise SandboxValidationError("max_output_bytes doit etre un entier")
        if self.max_output_bytes <= 0 or self.max_output_bytes > MAX_OUTPUT_BYTES:
            raise SandboxValidationError(
                f"max_output_bytes doit etre dans [1, {MAX_OUTPUT_BYTES}]"
            )
        if not isinstance(self.memory, str) or not _MEMORY_RE.match(self.memory):
            raise SandboxValidationError(f"memory invalide: {self.memory!r}")
        if isinstance(self.cpus, bool) or not isinstance(self.cpus, (int, float)):
            raise SandboxValidationError("cpus doit etre un nombre")
        cpus = float(self.cpus)
        if not math.isfinite(cpus) or cpus <= 0:
            raise SandboxValidationError("cpus doit etre fini et > 0")
        if isinstance(self.pids_limit, bool) or not isinstance(self.pids_limit, int):
            raise SandboxValidationError("pids_limit doit etre un entier")
        if self.pids_limit < 1:
            raise SandboxValidationError("pids_limit doit etre >= 1")
        if isinstance(self.tmpfs_size_mb, bool) or not isinstance(
            self.tmpfs_size_mb, int
        ):
            raise SandboxValidationError("tmpfs_size_mb doit etre un entier")
        if self.tmpfs_size_mb < 1:
            raise SandboxValidationError("tmpfs_size_mb doit etre >= 1")
        if not isinstance(self.tmpfs_target, str) or not self.tmpfs_target.startswith("/"):
            raise SandboxValidationError("tmpfs_target doit etre un chemin absolu")
        if self.tmpfs_target == "/":
            raise SandboxValidationError("tmpfs_target ne peut pas etre /")
        if any(ch in self.tmpfs_target for ch in (":", ",")):
            raise SandboxValidationError("tmpfs_target contient des caracteres interdits")
        workdir = self.workdir if self.workdir is not None else self.tmpfs_target
        if not isinstance(workdir, str) or not workdir.startswith("/") or workdir == "/":
            raise SandboxValidationError("workdir doit etre un chemin absolu non racine")
        if not isinstance(self.user, str) or not _USER_RE.match(self.user):
            raise SandboxValidationError(f"user invalide: {self.user!r}")
        if self.user in {"root", "0", "0:0"} or self.user.startswith("0:"):
            raise SandboxValidationError("user root interdit: UID non privilegie requis")
        mounts = _validate_mounts(self.ro_mounts)
        return SandboxSpec(
            image=self.image.strip(),
            command=command,
            ro_mounts=mounts,
            timeout_s=timeout_s,
            max_output_bytes=self.max_output_bytes,
            memory=self.memory,
            cpus=cpus,
            pids_limit=self.pids_limit,
            tmpfs_size_mb=self.tmpfs_size_mb,
            tmpfs_target=self.tmpfs_target.rstrip("/") or "/work",
            workdir=workdir,
            user=self.user,
        )


def _is_relative_to(path: Path, parent: Path) -> bool:
    try:
        path.relative_to(parent)
        return True
    except ValueError:
        return False


def _validate_mount_source(source: str) -> Path:
    if not isinstance(source, str) or not source.strip():
        raise SandboxValidationError("Montage source vide")
    if ":" in source or "\x00" in source:
        raise SandboxValidationError(f"Montage source contient ':' ou NUL: {source!r}")
    if source.startswith("~"):
        raise SandboxValidationError("Montage source avec ~ interdit (home non monte)")
    raw = Path(source)
    try:
        resolved = raw.expanduser().resolve(strict=False)
    except OSError as exc:
        raise SandboxValidationError(f"Montage source invalide: {source!r}") from exc
    home = Path.home().resolve(strict=False)
    if resolved == home or _is_relative_to(home, resolved):
        raise SandboxValidationError(
            f"Repertoire personnel ou ancetre interdit en montage: {source!r}"
        )
    parts = set(resolved.parts)
    if parts & _FORBIDDEN_SOURCE_PARTS:
        raise SandboxValidationError(f"Chemin secret/sensible interdit en montage: {source!r}")
    name = resolved.name
    if name == "docker.sock" or str(resolved) in {"/var/run/docker.sock", "/run/docker.sock"}:
        raise SandboxValidationError("Socket Docker interdit en montage")
    for forbidden in ("/proc", "/sys", "/dev", "/run", "/var/run", "/etc"):
        forbidden_path = Path(forbidden)
        if resolved == forbidden_path or _is_relative_to(resolved, forbidden_path):
            raise SandboxValidationError(
                f"Chemin systeme interdit en montage: {source!r}"
            )
    if resolved == Path("/"):
        raise SandboxValidationError("Montage de / interdit")
    return resolved


def _validate_mount_target(target: str) -> str:
    if not isinstance(target, str) or not target.startswith("/"):
        raise SandboxValidationError("Montage cible doit etre un chemin absolu")
    if target == "/" or ":" in target or "," in target or "\x00" in target:
        raise SandboxValidationError(f"Montage cible invalide: {target!r}")
    if ".." in Path(target).parts:
        raise SandboxValidationError(f"Montage cible avec .. interdit: {target!r}")
    return target


def _validate_mounts(
    mounts: Sequence[tuple[str, str]] | Mapping[str, str],
) -> tuple[tuple[str, str], ...]:
    items = list(mounts.items()) if isinstance(mounts, Mapping) else list(mounts)
    normalized: list[tuple[str, str]] = []
    seen_targets: set[str] = set()
    for item in items:
        if not isinstance(item, (tuple, list)) or len(item) != 2:
            raise SandboxValidationError("Chaque montage doit etre un couple (source, cible)")
        source, target = item
        resolved = _validate_mount_source(source)
        clean_target = _validate_mount_target(target)
        if clean_target in seen_targets:
            raise SandboxValidationError(f"Cible de montage dupliquee: {clean_target!r}")
        seen_targets.add(clean_target)
        normalized.append((str(resolved), clean_target))
    return tuple(sorted(normalized, key=lambda pair: (pair[1], pair[0])))


def build_docker_command(
    spec: SandboxSpec,
    *,
    docker_bin: str = "docker",
    container_name: str | None = None,
) -> list[str]:
    """Construit la commande docker durcie (sans aucun secret ni socket)."""
    clean = spec.validated()
    if not isinstance(docker_bin, str) or not docker_bin.strip():
        raise SandboxValidationError("docker_bin doit etre non vide")
    name = container_name or f"sci-sandbox-{uuid.uuid4().hex}"
    if not re.match(r"^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$", name):
        raise SandboxValidationError(f"Nom de conteneur invalide: {name!r}")
    command: list[str] = [
        docker_bin,
        "run",
        "--rm",
        "--name",
        name,
        "--user",
        clean.user,
        "--network",
        "none",
        "--read-only",
        "--cap-drop",
        "ALL",
        "--security-opt",
        "no-new-privileges:true",
        "--pids-limit",
        str(clean.pids_limit),
        "--memory",
        clean.memory,
        "--memory-swap",
        clean.memory,
        "--cpus",
        f"{clean.cpus:g}",
        "--tmpfs",
        f"{clean.tmpfs_target}:rw,size={clean.tmpfs_size_mb}m,nosuid,nodev,mode=1777",
        "--workdir",
        clean.workdir or clean.tmpfs_target,
        "--log-driver",
        "none",
    ]
    for source, target in clean.ro_mounts:
        command.extend(["--volume", f"{source}:{target}:ro"])
    command.append(clean.image)
    command.extend(clean.command)
    return command


@dataclass(frozen=True)
class SandboxResult:
    container_name: str
    command: tuple[str, ...]
    returncode: int | None
    stdout: bytes
    stderr: bytes
    timed_out: bool
    truncated_stdout: bool
    truncated_stderr: bool
    duration_s: float
    killed: bool
    max_output_bytes: int

    def to_dict(self) -> dict[str, Any]:
        data = asdict(self)
        data["command"] = list(self.command)
        data["stdout_preview"] = self.stdout.decode("utf-8", errors="replace")
        data["stderr_preview"] = self.stderr.decode("utf-8", errors="replace")
        data.pop("stdout")
        data.pop("stderr")
        return data


class _BoundedCapture:
    def __init__(self, limit: int) -> None:
        self.limit = limit
        self.parts: list[bytes] = []
        self.size = 0
        self.total = 0
        self.truncated = False

    def consume(self, chunk: bytes) -> None:
        if not chunk:
            return
        self.total += len(chunk)
        if self.size < self.limit:
            remaining = self.limit - self.size
            keep = chunk[:remaining]
            self.parts.append(keep)
            self.size += len(keep)
        if self.total > self.limit:
            self.truncated = True

    def value(self) -> bytes:
        return b"".join(self.parts)


def _drain_stream(stream: Any, capture: _BoundedCapture) -> None:
    if stream is None:
        return
    try:
        while True:
            chunk = stream.read(65536)
            if not chunk:
                break
            if isinstance(chunk, str):
                chunk = chunk.encode("utf-8", errors="replace")
            capture.consume(chunk)
    except (OSError, ValueError):
        return
    finally:
        close = getattr(stream, "close", None)
        if callable(close):
            with contextlib.suppress(OSError):
                close()


def _run_control(
    runner: Callable[..., Any],
    argv: Sequence[str],
    *,
    timeout_s: float = 5.0,
) -> None:
    try:
        runner(
            list(argv),
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=timeout_s,
            check=False,
        )
    except Exception:
        return


def run_sandbox(
    spec: SandboxSpec,
    *,
    docker_bin: str = "docker",
    container_name: str | None = None,
    popen_factory: Callable[..., Any] | None = None,
    run_fn: Callable[..., Any] | None = None,
    monotonic: Callable[[], float] = time.monotonic,
) -> SandboxResult:
    """Execute la commande durcie avec timeout tue et sortie tronquee <= 1 Mio."""
    clean = spec.validated()
    name = container_name or f"sci-sandbox-{uuid.uuid4().hex}"
    command = build_docker_command(clean, docker_bin=docker_bin, container_name=name)
    popen = subprocess.Popen if popen_factory is None else popen_factory
    runner = subprocess.run if run_fn is None else run_fn
    start = monotonic()
    try:
        proc = popen(
            command,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            start_new_session=True,
        )
    except FileNotFoundError as exc:
        raise SandboxUnavailableError(
            f"Runtime Docker introuvable: {docker_bin!r}"
        ) from exc
    except OSError as exc:
        raise SandboxUnavailableError(f"Lancement Docker impossible: {exc}") from exc

    stdout_capture = _BoundedCapture(clean.max_output_bytes)
    stderr_capture = _BoundedCapture(clean.max_output_bytes)
    threads = [
        threading.Thread(
            target=_drain_stream,
            args=(getattr(proc, "stdout", None), stdout_capture),
            daemon=True,
        ),
        threading.Thread(
            target=_drain_stream,
            args=(getattr(proc, "stderr", None), stderr_capture),
            daemon=True,
        ),
    ]
    for thread in threads:
        thread.start()

    timed_out = False
    killed = False
    returncode: int | None = None
    try:
        try:
            returncode = proc.wait(timeout=clean.timeout_s)
        except subprocess.TimeoutExpired:
            timed_out = True
            killed = True
            _run_control(runner, [docker_bin, "kill", name])
            kill = getattr(proc, "kill", None)
            if callable(kill):
                with contextlib.suppress(OSError):
                    kill()
            with contextlib.suppress(subprocess.TimeoutExpired):
                proc.wait(timeout=5.0)
            _run_control(runner, [docker_bin, "rm", "-f", name])
        finally:
            if returncode is None:
                proc_returncode = getattr(proc, "returncode", None)
                if isinstance(proc_returncode, int):
                    returncode = proc_returncode
    except FileNotFoundError as exc:
        _run_control(runner, [docker_bin, "rm", "-f", name])
        raise SandboxUnavailableError(
            f"Runtime Docker introuvable pendant l'execution: {docker_bin!r}"
        ) from exc

    for thread in threads:
        thread.join(timeout=5.0)
    duration = monotonic() - start
    return SandboxResult(
        container_name=name,
        command=tuple(command),
        returncode=returncode,
        stdout=stdout_capture.value(),
        stderr=stderr_capture.value(),
        timed_out=timed_out,
        truncated_stdout=stdout_capture.truncated,
        truncated_stderr=stderr_capture.truncated,
        duration_s=duration,
        killed=killed,
        max_output_bytes=clean.max_output_bytes,
    )


def docker_available(docker_bin: str = "docker", *, timeout_s: float = 5.0) -> bool:
    """Indique si ``docker info`` repond pour l'utilisateur courant."""
    if shutil.which(docker_bin) is None:
        return False
    try:
        proc = subprocess.run(
            [docker_bin, "info"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=timeout_s,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired):
        return False
    return proc.returncode == 0


def image_available(image: str, docker_bin: str = "docker", *, timeout_s: float = 5.0) -> bool:
    """Verifie localement la presence d'une image sans pull reseau."""
    try:
        proc = subprocess.run(
            [docker_bin, "image", "inspect", image],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=timeout_s,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired):
        return False
    return proc.returncode == 0
