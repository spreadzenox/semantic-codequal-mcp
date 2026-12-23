#!/usr/bin/env python3
"""Transparent MCP stdio timing proxy for bench/agent_ab_oss.

Tracks:
- startup_us and per-request monotonic latency (us) by tool kind
- real worktree-write detection (mtime_ns + size gated SHA-256) so
  `find_before_first_write` and `check_diff_after_last_write` reflect reality
- every `check_diff` verdict (PASS/WARN/FAIL) and `self_repaired` (blocked then
  resolved by a subsequent non-blocking check_diff)
"""

from __future__ import annotations

import contextlib
import hashlib
import json
import os
import re
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path

_BLOCK_RE = re.compile(
    r'"(?:blocked|is_blocking|blocking)"\s*:\s*true|'
    r'"status"\s*:\s*"blocked"|'
    r'"decision"\s*:\s*"block|'
    r'"allow"\s*:\s*false',
    re.IGNORECASE,
)

IGNORED_DIRS = {
    ".git",
    "__pycache__",
    "node_modules",
    ".cursor",
    ".codex",
    "target",
    ".pytest_cache",
}
IGNORED_FILES = {"opencode.json", ".mcp.json", ".sci-gate.toml"}


def parse_args(argv: list[str]) -> dict:
    opts: dict = {"worktree": None, "log": None, "pid_file": None, "answers": None, "command": []}
    index = 0
    while index < len(argv):
        token = argv[index]
        if token == "--":
            opts["command"] = argv[index + 1 :]
            break
        if token in ("--worktree", "--log", "--pid-file", "--answers"):
            if index + 1 >= len(argv):
                raise SystemExit(f"missing value for {token}")
            opts[token[2:].replace("-", "_")] = argv[index + 1]
            index += 2
            continue
        if token.startswith("--"):
            raise SystemExit(f"unknown option: {token}")
        opts["command"] = argv[index:]
        break
    if not opts["command"]:
        raise SystemExit(
            "usage: stdio_proxy.py [--worktree DIR] [--log FILE] [--pid-file FILE] [--answers FILE] -- CMD..."
        )
    return opts


def _wall_us() -> int:
    return time.time_ns() // 1000


def _mono_us() -> int:
    return time.monotonic_ns() // 1000


def _snapshot_worktree(
    worktree: Path | None,
    prev: dict[str, tuple[int, int, str]] | None = None,
) -> dict[str, tuple[int, int, str]]:
    """Fast mtime+size gated content snapshot of the worktree."""
    snapshot: dict[str, tuple[int, int, str]] = {}
    if worktree is None or not worktree.is_dir():
        return snapshot
    for root, dirs, files in os.walk(worktree):
        dirs[:] = [d for d in dirs if d not in IGNORED_DIRS]
        for name in files:
            path = Path(root) / name
            rel = path.relative_to(worktree).as_posix()
            if rel in IGNORED_FILES:
                continue
            try:
                st = path.stat()
            except OSError:
                continue
            prev_entry = prev.get(rel) if prev is not None else None
            if (
                prev_entry is not None
                and prev_entry[0] == st.st_mtime_ns
                and prev_entry[1] == st.st_size
            ):
                snapshot[rel] = prev_entry
                continue
            try:
                digest = hashlib.sha256(path.read_bytes()).hexdigest()
            except OSError:
                continue
            snapshot[rel] = (st.st_mtime_ns, st.st_size, digest)
    return snapshot


def _classify_request(payload: dict) -> tuple[str, str]:
    method = str(payload.get("method", ""))
    if method == "initialize":
        return "initialize", "initialize"
    if method == "tools/call":
        params = payload.get("params") or {}
        tool = str(params.get("name", "unknown"))
        if tool in ("find_existing_implementation", "check_diff", "scan_repo"):
            return tool, tool
        return "other_tool_call", tool
    if method.startswith("notifications/"):
        return "notification", method
    return "other", method


def _answer(payload: dict):
    """The answer of a tool call as the client reads it: the structured content, else the decoded text."""
    result = payload.get("result")
    if not isinstance(result, dict):
        return result if result is not None else payload.get("error")
    if isinstance(result.get("structuredContent"), dict):
        return result["structuredContent"]
    texts = [item.get("text") for item in result.get("content") or [] if isinstance(item, dict)]
    for text in texts:
        try:
            return json.loads(text)
        except (TypeError, ValueError):
            continue
    return texts


def _response_flags(payload: dict) -> tuple[bool, bool, str | None]:
    is_error = False
    blocked = False
    verdict: str | None = None
    if not isinstance(payload, dict):
        return False, False, None
    if payload.get("error") is not None:
        is_error = True
    result = payload.get("result")
    text_parts: list[str] = []
    if isinstance(result, dict):
        if result.get("isError"):
            is_error = True
        structured = result.get("structuredContent")
        if isinstance(structured, dict):
            if isinstance(structured.get("verdict"), str):
                verdict = structured["verdict"]
            if verdict == "FAIL":
                blocked = True
        content = result.get("content")
        if isinstance(content, list):
            for item in content:
                if isinstance(item, dict) and isinstance(item.get("text"), str):
                    text_parts.append(item["text"])
                    try:
                        decoded = json.loads(item["text"])
                    except (TypeError, ValueError):
                        decoded = None
                    if isinstance(decoded, dict):
                        if verdict is None and isinstance(decoded.get("verdict"), str):
                            verdict = decoded["verdict"]
                        if decoded.get("verdict") == "FAIL":
                            blocked = True
                        text_parts.append(json.dumps(decoded, ensure_ascii=False))
        try:
            text_parts.append(json.dumps(result, ensure_ascii=False))
        except (TypeError, ValueError):
            text_parts.append(str(result))
    elif isinstance(result, str):
        text_parts.append(result)
    text = "\n".join(text_parts)
    if text and _BLOCK_RE.search(text):
        blocked = True
    if is_error and "blocked" in text.lower():
        blocked = True
    return is_error, blocked, verdict


class Proxy:
    def __init__(self, opts: dict):
        self.worktree = Path(opts["worktree"]).resolve() if opts["worktree"] else None
        self.log_path = Path(opts["log"]) if opts["log"] else None
        self.pid_file = Path(opts["pid_file"]) if opts["pid_file"] else None
        self.command = list(opts["command"])
        self.log_lock = threading.Lock()
        self.pending: dict[str, dict] = {}
        self.responses: list[dict] = []
        self.startup_us = 0
        self.child: subprocess.Popen | None = None
        self.last_snapshot = _snapshot_worktree(self.worktree)
        self.first_find_wall_us: int | None = None
        self.find_called = False
        self.find_before_write_any = False
        self.first_write_seen_wall_us: int | None = None
        self.first_write_file: str | None = None
        self.last_change_wall_us: int | None = None
        self.check_diff_calls: list[dict] = []
        self._log_handle = None
        if self.log_path is not None:
            self.log_path.parent.mkdir(parents=True, exist_ok=True)
            self._log_handle = self.log_path.open("a", encoding="utf-8", buffering=1)  # noqa: SIM115
        # With --answers, what each tool call answered is kept, as the agent read it.
        self._answers_handle = None
        if opts.get("answers"):
            answers = Path(opts["answers"])
            answers.parent.mkdir(parents=True, exist_ok=True)
            self._answers_handle = answers.open("a", encoding="utf-8", buffering=1)  # noqa: SIM115
        if self.pid_file is not None:
            self.pid_file.parent.mkdir(parents=True, exist_ok=True)
            self.pid_file.write_text(str(os.getpid()), encoding="utf-8")

    def _log(self, event: dict) -> None:
        if self._log_handle is None:
            return
        with self.log_lock:
            self._log_handle.write(json.dumps(event, sort_keys=True) + "\n")
            self._log_handle.flush()

    def _scan_changes(self, wall_us: int) -> bool:
        if self.worktree is None:
            return False
        current = _snapshot_worktree(self.worktree, self.last_snapshot)
        changed = current != self.last_snapshot
        if changed:
            changed_files = sorted(
                rel for rel, val in current.items() if self.last_snapshot.get(rel) != val
            ) + sorted(set(self.last_snapshot) - set(current))
            if self.first_write_seen_wall_us is None:
                self.first_write_seen_wall_us = wall_us
                self.first_write_file = changed_files[0] if changed_files else None
            self.last_change_wall_us = wall_us
            self.last_snapshot = current
        return changed

    def _read_client(self) -> None:
        assert self.child is not None
        assert self.child.stdin is not None
        child_stdin = self.child.stdin
        stdin_fd = sys.stdin.buffer.fileno()
        buffer = b""
        try:
            while True:
                chunk = os.read(stdin_fd, 65536)
                if not chunk:
                    break
                buffer += chunk
                while b"\n" in buffer:
                    line, buffer = buffer.split(b"\n", 1)
                    self._handle_client_line(line)
                    try:
                        child_stdin.write(line + b"\n")
                        child_stdin.flush()
                    except (BrokenPipeError, OSError):
                        break
            if buffer:
                self._handle_client_line(buffer)
                try:
                    child_stdin.write(buffer + b"\n")
                    child_stdin.flush()
                except (BrokenPipeError, OSError):
                    pass
        except OSError:
            pass
        finally:
            with contextlib.suppress(OSError):
                child_stdin.close()

    def _handle_client_line(self, line: bytes) -> None:
        wall_us = _wall_us()
        mono_us = _mono_us()
        try:
            payload = json.loads(line.decode("utf-8", "replace"))
        except (json.JSONDecodeError, UnicodeDecodeError):
            return
        if not isinstance(payload, dict):
            return
        if "id" not in payload or "method" not in payload:
            self._scan_changes(wall_us)
            return
        changed_now = self._scan_changes(wall_us)
        request_id = str(payload["id"])
        kind, tool_or_method = _classify_request(payload)
        self.pending[request_id] = {
            "id": payload["id"],
            "method": payload.get("method"),
            "tool": tool_or_method
            if kind
            in ("find_existing_implementation", "check_diff", "scan_repo", "other_tool_call")
            else None,
            "kind": kind,
            "sent_wall_us": wall_us,
            "sent_mono_us": mono_us,
        }
        if self._answers_handle is not None and isinstance(payload.get("params"), dict):
            self.pending[request_id]["arguments"] = payload["params"].get("arguments")
        if kind == "find_existing_implementation":
            self.find_called = True
            if self.first_find_wall_us is None:
                self.first_find_wall_us = wall_us
            if not (changed_now or self.first_write_seen_wall_us is not None):
                self.find_before_write_any = True

    def _read_server(self) -> None:
        assert self.child is not None
        assert self.child.stdout is not None
        fd = self.child.stdout.fileno()
        buffer = b""
        current_first_byte_us: int | None = None
        try:
            while True:
                try:
                    chunk = os.read(fd, 65536)
                except OSError:
                    break
                if not chunk:
                    break
                with contextlib.suppress(OSError):
                    os.write(sys.stdout.fileno(), chunk)
                chunk_mono_us = _mono_us()
                if current_first_byte_us is None:
                    current_first_byte_us = chunk_mono_us
                buffer += chunk
                while b"\n" in buffer:
                    line, buffer = buffer.split(b"\n", 1)
                    self._handle_server_line(line, current_first_byte_us or chunk_mono_us)
                    current_first_byte_us = chunk_mono_us if buffer else None
        finally:
            if buffer:
                self._handle_server_line(buffer, current_first_byte_us or _mono_us())

    def _handle_server_line(self, line: bytes, first_byte_mono_us: int) -> None:
        complete_mono_us = _mono_us()
        if not line.strip():
            return
        try:
            payload = json.loads(line.decode("utf-8", "replace"))
        except (json.JSONDecodeError, UnicodeDecodeError):
            return
        if not isinstance(payload, dict) or "id" not in payload:
            return
        request_id = str(payload["id"])
        request = self.pending.pop(request_id, None)
        if request is None:
            return
        is_error, blocked, verdict = _response_flags(payload)
        latency_us = max(0, complete_mono_us - request["sent_mono_us"])
        ttfb_us = max(0, first_byte_mono_us - request["sent_mono_us"])
        event = {
            "type": "response",
            "id": request["id"],
            "method": request["method"],
            "tool": request["tool"],
            "kind": request["kind"],
            "sent_wall_us": request["sent_wall_us"],
            "latency_us": latency_us,
            "ttfb_us": ttfb_us,
            "response_is_error": is_error,
            "response_blocked": blocked,
            "verdict": verdict,
            "response_bytes": len(line),
        }
        self.responses.append(event)
        if request["kind"] == "check_diff":
            self.check_diff_calls.append(event)
        self._log(event)
        if self._answers_handle is not None and request["method"] == "tools/call":
            record = {"tool": request["tool"], "arguments": request.get("arguments"), "answer": _answer(payload)}
            with self.log_lock:
                self._answers_handle.write(json.dumps(record, sort_keys=True) + "\n")

    def _build_summary(self) -> dict:
        self._scan_changes(_wall_us())
        find_called = self.find_called
        find_before_first_write = bool(find_called and self.find_before_write_any)
        last_write_wall_us = self.last_change_wall_us
        check_diff_called = bool(self.check_diff_calls)
        check_diff_after_last_write = bool(
            check_diff_called
            and (
                last_write_wall_us is None
                or max(ev["sent_wall_us"] for ev in self.check_diff_calls) >= last_write_wall_us
            )
        )
        any_blocked = any(ev.get("response_blocked") for ev in self.check_diff_calls)
        final_blocked = bool(
            self.check_diff_calls and self.check_diff_calls[-1].get("response_blocked")
        )
        verdicts = [ev.get("verdict") for ev in self.check_diff_calls]
        any_warned = any(v == "WARN" for v in verdicts)
        request_us = sum(int(ev["latency_us"]) for ev in self.responses)
        by_kind: dict[str, list[int]] = {
            "initialize": [],
            "find_existing_implementation": [],
            "check_diff": [],
            "scan_repo": [],
            "other_tool_call": [],
            "notification": [],
            "other": [],
        }
        for ev in self.responses:
            by_kind.setdefault(ev["kind"], []).append(int(ev["latency_us"]))
        summary = {
            "type": "summary",
            "startup_us": int(self.startup_us),
            "request_micros": int(request_us),
            "total_mcp_us": int(self.startup_us) + int(request_us),
            "requests": len(self.responses),
            "latency_us_by_kind": by_kind,
            "find_called": find_called,
            "find_before_first_write": find_before_first_write,
            "first_find_wall_us": self.first_find_wall_us,
            "first_write_wall_us": self.first_write_seen_wall_us,
            "first_write_file": self.first_write_file,
            "check_diff_called": check_diff_called,
            "check_diff_calls_count": len(self.check_diff_calls),
            "check_diff_after_last_write": check_diff_after_last_write,
            "any_check_diff_blocked": any_blocked,
            "any_check_diff_warned": any_warned,
            "check_diff_blocked": final_blocked,
            "check_diff_verdicts": verdicts,
            "self_repaired": bool(any_blocked and not final_blocked),
            "self_repaired_any_finding": bool(
                (any_blocked or any_warned) and bool(verdicts) and verdicts[-1] == "PASS"
            ),
            "required_calls_ok": bool(
                find_called and find_before_first_write and check_diff_called
            ),
        }
        self._log(summary)
        return summary

    def run(self) -> int:
        spawn_start = _mono_us()
        self.child = subprocess.Popen(
            self.command,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=None,
            bufsize=0,
        )
        self.startup_us = max(0, _mono_us() - spawn_start)
        reader = threading.Thread(target=self._read_server, daemon=True)
        reader.start()
        client_thread = threading.Thread(target=self._read_client, daemon=True)
        client_thread.start()
        client_thread.join()
        if self.child.poll() is None:
            try:
                assert self.child.stdin is not None
                self.child.stdin.close()
            except OSError:
                pass
            try:
                self.child.wait(timeout=2.0)
            except subprocess.TimeoutExpired:
                self.child.terminate()
                try:
                    self.child.wait(timeout=1.0)
                except subprocess.TimeoutExpired:
                    self.child.kill()
                    self.child.wait(timeout=1.0)
        reader.join(timeout=1.0)
        self._build_summary()
        if self._log_handle is not None:
            self._log_handle.close()
        if self.pid_file is not None:
            with contextlib.suppress(OSError):
                self.pid_file.unlink()
        return 0


def main(argv: list[str] | None = None) -> int:
    opts = parse_args(sys.argv[1:] if argv is None else argv)
    proxy = Proxy(opts)

    def _terminate(signum, frame):
        if proxy.child is not None and proxy.child.poll() is None:
            proxy.child.terminate()
        raise SystemExit(0)

    signal.signal(signal.SIGTERM, _terminate)
    signal.signal(signal.SIGINT, _terminate)
    return proxy.run()


if __name__ == "__main__":
    raise SystemExit(main())
