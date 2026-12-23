from __future__ import annotations

import io
import subprocess
from pathlib import Path
from typing import Any

import pytest

from sci_data import sandbox
from sci_data.sandbox import (
    MAX_OUTPUT_BYTES,
    SandboxSpec,
    SandboxUnavailableError,
    SandboxValidationError,
    build_docker_command,
    run_sandbox,
)


def test_build_docker_command_is_hardened_and_mounts_inputs_readonly(
    tmp_path: Path,
) -> None:
    input_dir = tmp_path / "inputs"
    input_dir.mkdir()
    spec = SandboxSpec(
        image="python:3.13-slim@sha256:abc",
        command=("python", "-c", "print(1)"),
        ro_mounts=[(str(input_dir), "/mnt/input")],
        memory="256m",
        cpus=0.5,
        pids_limit=64,
        tmpfs_size_mb=64,
    )
    command = build_docker_command(spec, docker_bin="/usr/bin/docker", container_name="sci-test")
    assert command[0] == "/usr/bin/docker"
    assert command[1] == "run"
    pairs = list(zip(command, command[1:], strict=False))
    assert ("--network", "none") in pairs
    assert ("--read-only", "--read-only") not in pairs
    assert "--read-only" in command
    assert ("--cap-drop", "ALL") in pairs
    assert ("--security-opt", "no-new-privileges:true") in pairs
    assert ("--pids-limit", "64") in pairs
    assert ("--memory", "256m") in pairs
    assert ("--memory-swap", "256m") in pairs
    assert ("--cpus", "0.5") in pairs
    assert ("--user", "65532:65532") in pairs
    tmpfs_arg = command[command.index("--tmpfs") + 1]
    assert tmpfs_arg.startswith("/work:rw,size=64m")
    assert ("--name", "sci-test") in pairs
    assert "--privileged" not in command
    assert "--env" not in command
    assert "-e" not in command
    resolved = str(input_dir.resolve())
    assert f"{resolved}:/mnt/input:ro" in command
    assert "docker.sock" not in " ".join(command)
    assert str(Path.home().resolve()) not in " ".join(
        arg for arg in command if arg.startswith("/")
    )
    assert command[-3:] == ["python", "-c", "print(1)"]


def test_build_command_rejects_unsafe_mounts_and_specs(tmp_path: Path) -> None:
    secret_dir = tmp_path / ".ssh"
    secret_dir.mkdir()
    unsafe_mounts = [
        ("/var/run/docker.sock", "/sock"),
        ("/run/docker.sock", "/sock"),
        (str(Path.home()), "/home-host"),
        ("/etc/passwd", "/etc/passwd"),
        (str(secret_dir / "id_rsa"), "/key"),
        ("~/secret", "/secret"),
    ]
    for source, target in unsafe_mounts:
        spec = SandboxSpec(
            image="alpine:latest",
            command=("true",),
            ro_mounts=((source, target),),
        )
        with pytest.raises(SandboxValidationError):
            build_docker_command(spec)
    safe_spec = SandboxSpec(image="alpine:latest", command=("true",))
    invalid_specs = [
        SandboxSpec(image="", command=("true",)),
        SandboxSpec(image="alpine", command=()),
        SandboxSpec(image="alpine", command=("true",), user="root"),
        SandboxSpec(image="alpine", command=("true",), user="0:0"),
        SandboxSpec(image="alpine", command=("true",), timeout_s=0),
        SandboxSpec(image="alpine", command=("true",), cpus=0),
        SandboxSpec(image="alpine", command=("true",), pids_limit=0),
        SandboxSpec(image="alpine", command=("true",), tmpfs_size_mb=0),
        SandboxSpec(image="alpine", command=("true",), memory="not-a-size"),
        SandboxSpec(
            image="alpine",
            command=("true",),
            max_output_bytes=MAX_OUTPUT_BYTES + 1,
        ),
        SandboxSpec(image="alpine", command=("true",), ro_mounts=(("a", "/"),)),
        SandboxSpec(
            image="alpine",
            command=("true",),
            ro_mounts=(("a", "/data"), ("b", "/data")),
        ),
    ]
    for spec in invalid_specs:
        with pytest.raises(SandboxValidationError):
            build_docker_command(spec, container_name="sci-test")
    assert safe_spec.validated().user != "root"
    with pytest.raises(SandboxValidationError):
        build_docker_command(safe_spec, container_name="bad name")


class FakePopen:
    def __init__(
        self,
        stdout_payload: bytes,
        stderr_payload: bytes,
        *,
        returncode: int = 0,
        timeout_first_wait: bool = False,
    ) -> None:
        self.stdout = io.BytesIO(stdout_payload)
        self.stderr = io.BytesIO(stderr_payload)
        self.returncode: int | None = None
        self._final_returncode = returncode
        self._timeout_first = timeout_first_wait
        self._wait_calls = 0
        self.killed = False

    def wait(self, timeout: float | None = None) -> int:
        self._wait_calls += 1
        if self._timeout_first and self._wait_calls == 1:
            raise subprocess.TimeoutExpired(cmd="docker", timeout=timeout or 0)
        self.returncode = self._final_returncode
        return self.returncode

    def kill(self) -> None:
        self.killed = True
        self._final_returncode = -9


def test_mock_run_truncates_stdout_and_stderr_to_limit() -> None:
    created: list[dict[str, Any]] = []

    def popen_factory(command: list[str], **kwargs: Any) -> FakePopen:
        created.append({"command": command, "kwargs": kwargs})
        return FakePopen(b"A" * 50 + b"overflow", b"B" * 60, returncode=0)

    ticks = iter([10.0, 10.25])

    spec = SandboxSpec(
        image="alpine:latest",
        command=("sh", "-c", "echo big"),
        max_output_bytes=32,
        timeout_s=2.0,
    )
    result = run_sandbox(
        spec,
        container_name="sci-truncate",
        popen_factory=popen_factory,
        monotonic=lambda: next(ticks),
    )
    assert result.returncode == 0
    assert result.timed_out is False
    assert result.killed is False
    assert result.stdout == b"A" * 32
    assert result.stderr == b"B" * 32
    assert result.truncated_stdout is True
    assert result.truncated_stderr is True
    assert result.duration_s == pytest.approx(0.25)
    assert result.command == tuple(created[0]["command"])
    assert "sci-truncate" in created[0]["command"]
    payload = result.to_dict()
    assert "stdout" not in payload
    assert payload["stdout_preview"].startswith("AAAA")

    # Exactly at the limit is not marked truncated.
    exact_popen = lambda command, **kwargs: FakePopen(b"X" * 16, b"Y" * 16)  # noqa: E731
    exact = run_sandbox(
        SandboxSpec(image="alpine", command=("true",), max_output_bytes=16),
        container_name="sci-exact",
        popen_factory=exact_popen,
        monotonic=lambda: 1.0,
    )
    assert exact.stdout == b"X" * 16
    assert exact.truncated_stdout is False
    assert exact.truncated_stderr is False


def test_mock_run_timeout_forces_kill_and_isolates_successive_states() -> None:
    runner_calls: list[list[str]] = []

    def runner(argv: list[str], **kwargs: Any) -> subprocess.CompletedProcess[bytes]:
        runner_calls.append(list(argv))
        return subprocess.CompletedProcess(argv, 0, b"", b"")

    processes: list[FakePopen] = []

    def timeout_popen(command: list[str], **kwargs: Any) -> FakePopen:
        proc = FakePopen(b"partial", b"", timeout_first_wait=True)
        processes.append(proc)
        return proc

    spec = SandboxSpec(
        image="alpine:latest",
        command=("sh", "-c", "sleep 10"),
        timeout_s=0.5,
    )
    result = run_sandbox(
        spec,
        container_name="sci-timeout",
        popen_factory=timeout_popen,
        run_fn=runner,
        monotonic=lambda: 5.0,
    )
    assert result.timed_out is True
    assert result.killed is True
    assert result.returncode == -9
    assert result.stdout == b"partial"
    assert result.duration_s == 0.0
    assert processes[0].killed is True
    assert runner_calls == [
        ["docker", "kill", "sci-timeout"],
        ["docker", "rm", "-f", "sci-timeout"],
    ]

    # A following successful run has independent state and no leftover timeout.
    success = run_sandbox(
        SandboxSpec(image="alpine:latest", command=("true",), timeout_s=2.0),
        popen_factory=lambda command, **kwargs: FakePopen(b"ok", b""),
        run_fn=runner,
        monotonic=lambda: 7.0,
    )
    assert success.timed_out is False
    assert success.killed is False
    assert success.returncode == 0
    assert success.stdout == b"ok"
    assert success.container_name != "sci-timeout"
    assert len(runner_calls) == 2


def test_missing_docker_binary_raises_unavailable(tmp_path: Path) -> None:
    def missing_popen(command: list[str], **kwargs: Any) -> Any:
        raise FileNotFoundError("docker absent")

    with pytest.raises(SandboxUnavailableError):
        run_sandbox(
            SandboxSpec(image="alpine", command=("true",)),
            popen_factory=missing_popen,
        )


def test_real_docker_sandbox_blocks_network_and_kills_on_timeout() -> None:
    if not sandbox.docker_available():
        pytest.skip("docker info indisponible pour l'utilisateur courant")
    if not sandbox.image_available("alpine:latest"):
        pytest.skip("image alpine:latest absente localement (aucun pull reseau)")

    network_spec = SandboxSpec(
        image="alpine:latest",
        command=(
            "sh",
            "-c",
            "wget -q -T 1 -O /dev/null http://1.1.1.1/ 2>/dev/null "
            "&& echo NET_UP || echo NET_DOWN; "
            "touch /root_should_fail 2>/dev/null && echo ROOT_WRITABLE || echo ROOT_RO",
        ),
        timeout_s=8.0,
        memory="128m",
        cpus=0.5,
        pids_limit=64,
        tmpfs_size_mb=32,
    )
    result = run_sandbox(network_spec)
    assert result.returncode == 0, result.stderr
    assert b"NET_DOWN" in result.stdout
    assert b"NET_UP" not in result.stdout
    assert b"ROOT_RO" in result.stdout
    assert result.timed_out is False

    timeout_spec = SandboxSpec(
        image="alpine:latest",
        command=("sh", "-c", "sleep 5; echo SHOULD_NOT_PRINT"),
        timeout_s=0.7,
        memory="128m",
        cpus=0.5,
        pids_limit=64,
        tmpfs_size_mb=32,
    )
    timed = run_sandbox(timeout_spec)
    assert timed.timed_out is True
    assert timed.killed is True
    assert timed.duration_s < 4.5
    assert b"SHOULD_NOT_PRINT" not in timed.stdout
