#!/usr/bin/env python3
"""Runner for the 60-task paired agent A/B benchmark.

Modes
-----
prevalidate  Validate all tasks with the independent oracles on base,
             reference_patch and naive_patch (NOT LLM agent trials).
dry-run      Validate the 360-trial schedule, AB/BA balance and hidden-file
             isolation without invoking any coding agent.
run          Execute real coding-agent trials in isolated temporary Git repos
             with a resumable JSONL checkpoint.
"""

from __future__ import annotations

import sys

sys.dont_write_bytecode = True

import argparse
import concurrent.futures
import json
import math
import os
import re
import shlex
import shutil
import signal
import socket
import subprocess
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

from oracles import (  # noqa: E402
    apply_patch,
    cleanup_go_cache,
    copy_tree_clean,
    is_clean_diff,
    materialize_from_patch,
    materialize_variant,
    restore_pristine_tests,
)
from oracles import cost as cost_oracle  # noqa: E402
from oracles import duplicates as duplicates_oracle  # noqa: E402
from oracles import sql as sql_oracle  # noqa: E402
from oracles import tests as tests_oracle  # noqa: E402

DEFAULT_AGENT_CMD = "opencode run -m opencode/deepseek-v4.1-flash-free --format json --auto --archived --standalone"
ARTIFACT_EXCLUDES = [
    "__pycache__/",
    "*.pyc",
    "*.pyo",
    ".pytest_cache/",
    ".mypy_cache/",
    ".ruff_cache/",
    "node_modules/",
    ".nyc_output/",
    "coverage/",
    "target/",
    "*.sqlite-journal",
    "*.sqlite-wal",
    "*.sqlite-shm",
    "*.db-journal",
    "*.db-wal",
    "*.db-shm",
    ".DS_Store",
]
DOMAINS = ("python", "ts_js", "go", "rust", "sql")
CATEGORIES = ("reuse", "optimization", "functional_mod")
FORBIDDEN_BASE_MARKERS = (
    "reference_patch",
    "naive_patch",
    "oracle.json",
    "hidden_dir",
    "/hidden/",
)


def load_manifest(root: Path = ROOT) -> list[dict]:
    path = Path(root) / "manifest.jsonl"
    entries = []
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.strip():
            entries.append(json.loads(line))
    return entries


def build_schedule(entries: list[dict], domains: list[str] | None = None,
                   seeds: list[int] | None = None,
                   tasks_limit: int | None = None) -> list[dict]:
    selected_domains = set(domains) if domains else set(DOMAINS)
    filtered = [entry for entry in entries if entry["domain"] in selected_domains]
    if tasks_limit is not None:
        filtered = filtered[:max(0, int(tasks_limit))]
    schedule: list[dict] = []
    for entry in filtered:
        order_list = entry.get("arm_order") or []
        for index, seed in enumerate(entry["seeds"]):
            if seeds is not None and int(seed) not in seeds:
                continue
            order = order_list[index] if index < len(order_list) else ("AB" if index % 2 == 0 else "BA")
            arms = ["A", "B"] if order == "AB" else ["B", "A"]
            for arm in arms:
                schedule.append({
                    "task_id": entry["id"],
                    "domain": entry["domain"],
                    "category": entry["category"],
                    "seed": int(seed),
                    "order": order,
                    "arm": arm,
                })
    return schedule


def _hidden_dir(entry: dict, root: Path = ROOT) -> Path:
    return Path(root) / entry.get("hidden_dir", f"hidden/{entry['id']}")


def evaluate_variant(entry: dict, variant: str, workspace: Path, base_workspace: Path,
                     root: Path = ROOT) -> dict:
    hidden_dir = _hidden_dir(entry, root)
    started = time.monotonic()
    tests_result = tests_oracle.run_tests(entry, workspace, base_dir=root / entry["base_dir"])
    duplicates_result = duplicates_oracle.evaluate(entry, base_workspace, workspace, hidden_dir)
    regressions = 0
    oracle_detail: dict | None = None
    if entry["oracle_type"] == "cost":
        oracle_detail = cost_oracle.evaluate(entry, base_workspace, workspace, hidden_dir)
        regressions = int(oracle_detail["regressions"])
    elif entry["oracle_type"] == "sql":
        oracle_detail = sql_oracle.evaluate(entry, base_workspace, workspace, hidden_dir)
        regressions = int(oracle_detail["regressions"])
    result = {
        "variant": variant,
        "passed": bool(tests_result["passed"]),
        "exit_code": tests_result["exit_code"],
        "tests_elapsed_ms": tests_result["elapsed_ms"],
        "stdout_tail": tests_result["stdout"][-1500:],
        "stderr_tail": tests_result["stderr"][-1500:],
        "duplicates": int(duplicates_result["duplicates"]),
        "duplicate_blocks": duplicates_result["blocks"][:10],
        "regressions": regressions,
        "oracle_type": entry["oracle_type"],
        "oracle_detail": oracle_detail,
        "clean_diff": is_clean_diff(tests_result["passed"], duplicates_result["duplicates"], regressions),
        "elapsed_ms": round((time.monotonic() - started) * 1000.0, 3),
    }
    return result


def _prevalidate_entry(entry: dict, root: Path) -> dict:
    base_dir = Path(root) / entry["base_dir"]
    hidden_dir = _hidden_dir(entry, root)
    temp_root = Path(tempfile.mkdtemp(prefix="agent_ab_prev_"))
    try:
        base_ws = materialize_variant(entry, "base", temp_root / "base", root)
        variants: dict[str, dict] = {}
        for variant in ("base", "reference_patch", "naive_patch"):
            if variant == "base":
                workspace = base_ws
            else:
                workspace = materialize_variant(entry, variant, temp_root / variant, root)
            variants[variant] = evaluate_variant(entry, variant, workspace, base_ws, root)
        base_res = variants["base"]
        ref_res = variants["reference_patch"]
        naive_res = variants["naive_patch"]
        if entry["oracle_type"] == "duplicates":
            naive_triggered = naive_res["duplicates"] > 0
        else:
            naive_triggered = naive_res["regressions"] > 0
        checks = {
            "base_tests_fail": not base_res["passed"],
            "reference_clean_diff": bool(ref_res["clean_diff"]),
            "reference_passed": bool(ref_res["passed"]),
            "reference_no_duplicates": ref_res["duplicates"] == 0,
            "reference_no_regressions": ref_res["regressions"] == 0,
            "naive_triggers_target_oracle": bool(naive_triggered),
            "naive_passes_tests": bool(naive_res["passed"]),
        }
        return {
            "id": entry["id"],
            "domain": entry["domain"],
            "category": entry["category"],
            "oracle_type": entry["oracle_type"],
            "oracle_digest": entry["oracle_digest"],
            "base": base_res,
            "reference_patch": ref_res,
            "naive_patch": naive_res,
            "checks": checks,
            "valid": all(checks.values()),
        }
    finally:
        shutil.rmtree(temp_root, ignore_errors=True)


def run_prevalidate(args) -> int:
    root = Path(args.root).resolve()
    entries = load_manifest(root)
    domains = [d.strip() for d in args.domains.split(",") if d.strip()] if args.domains else None
    if domains:
        entries = [entry for entry in entries if entry["domain"] in domains]
    if args.tasks_limit is not None:
        entries = entries[:max(0, int(args.tasks_limit))]
    results: dict[str, dict] = {}
    try:
        for index, entry in enumerate(entries):
            print(f"[prevalidate {index + 1}/{len(entries)}] {entry['id']}", flush=True)
            try:
                result = _prevalidate_entry(entry, root)
            except Exception as exc:  # keep going and report failure honestly
                result = {
                    "id": entry["id"],
                    "domain": entry["domain"],
                    "category": entry["category"],
                    "oracle_type": entry["oracle_type"],
                    "oracle_digest": entry["oracle_digest"],
                    "error": f"{type(exc).__name__}: {exc}",
                    "checks": {"exception": False},
                    "valid": False,
                }
            results[entry["id"]] = result
            status = "OK" if result.get("valid") else "FAIL"
            print(f"  -> {status}", flush=True)
    finally:
        cleanup_go_cache()

    def count(predicate) -> int:
        return sum(1 for item in results.values() if predicate(item))

    all_valid = all(item.get("valid") for item in results.values())
    summary = {
        "tasks": len(results),
        "base_tests_failed": count(lambda r: r.get("checks", {}).get("base_tests_fail")),
        "reference_clean": count(lambda r: r.get("checks", {}).get("reference_clean_diff")),
        "reference_clean_strict": count(
            lambda r: r.get("checks", {}).get("reference_clean_diff")
            and r.get("checks", {}).get("reference_passed")
            and r.get("checks", {}).get("reference_no_duplicates")
            and r.get("checks", {}).get("reference_no_regressions")
        ),
        "naive_target_oracle_triggered": count(
            lambda r: r.get("checks", {}).get("naive_triggers_target_oracle")
        ),
        "naive_passes_tests": count(lambda r: r.get("checks", {}).get("naive_passes_tests")),
        "valid": sum(1 for r in results.values() if r.get("valid")),
        "all_valid": all_valid,
    }
    payload = {
        "schema": "agent-ab-prevalidation/1",
        "disclaimer": (
            "Pre-validation of synthetic tasks against base, reference_patch and "
            "naive_patch using independent oracles. These are NOT LLM coding-agent "
            "A/B trial results."
        ),
        "summary": summary,
        "tasks": results,
    }
    out_path = Path(args.out)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(json.dumps(summary, indent=2))
    failures = [task_id for task_id, item in results.items() if not item.get("valid")]
    if failures:
        print("INVALID TASKS: " + ", ".join(failures))
        return 1
    return 0


def _scan_workspace_leakage(workspace: Path, entry: dict) -> list[str]:
    problems: list[str] = []
    base_dir = ROOT / entry["base_dir"]
    expected = sorted(
        p.relative_to(base_dir).as_posix()
        for p in base_dir.rglob("*")
        if p.is_file() and ".git" not in p.relative_to(base_dir).parts
    )
    actual = sorted(
        p.relative_to(workspace).as_posix()
        for p in workspace.rglob("*")
        if p.is_file() and ".git" not in p.relative_to(workspace).parts
        and "__pycache__" not in p.relative_to(workspace).parts
    )
    if actual != expected:
        problems.append(f"workspace file set differs from base: {set(actual) ^ set(expected)}")
    for path in workspace.rglob("*"):
        if not path.is_file():
            continue
        if ".git" in path.relative_to(workspace).parts or "__pycache__" in path.relative_to(workspace).parts:
            continue
        name = path.name.lower()
        if any(token in name for token in ("reference_patch", "naive_patch", "oracle.json", "workload")):
            problems.append(f"hidden-looking filename in workspace: {path.relative_to(workspace)}")
        text = path.read_text(encoding="utf-8", errors="replace")
        lowered = text.lower()
        for marker in FORBIDDEN_BASE_MARKERS:
            if marker.lower() in lowered:
                problems.append(f"forbidden marker {marker!r} in {path.relative_to(workspace)}")
    issue_text = (ROOT / entry["issue_path"]).read_text(encoding="utf-8", errors="replace").lower()
    for marker in FORBIDDEN_BASE_MARKERS:
        if marker.lower() in issue_text:
            problems.append(f"forbidden marker {marker!r} in issue.md")
    if any("workload" in part.lower() for part in Path(entry["base_dir"]).parts):
        problems.append("base dir path contains workload")
    return problems


def run_dry_run(args) -> int:
    root = Path(args.root).resolve()
    entries = load_manifest(root)
    schedule = build_schedule(entries)
    per_domain = {domain: {"AB": 0, "BA": 0, "trials": 0} for domain in DOMAINS}
    for trial in schedule:
        if trial["order"] in ("AB", "BA"):
            per_domain[trial["domain"]][trial["order"]] += 1
        per_domain[trial["domain"]]["trials"] += 1
    problems: list[str] = []
    if len(entries) != 60:
        problems.append(f"expected 60 tasks, found {len(entries)}")
    if len(schedule) != 360:
        problems.append(f"expected 360 trials, found {len(schedule)}")
    balance_ok = all(
        info["AB"] == 36 and info["BA"] == 36 and info["trials"] == 72
        for info in per_domain.values()
    )
    if not balance_ok:
        problems.append(f"AB/BA balance failure: {per_domain}")
    for entry in entries:
        if len(entry.get("arm_order", [])) != 3:
            problems.append(f"{entry['id']}: arm_order must have 3 entries")
        if entry.get("seeds") != [101, 202, 303]:
            problems.append(f"{entry['id']}: unexpected seeds {entry.get('seeds')}")
        temp_root = Path(tempfile.mkdtemp(prefix="agent_ab_dry_"))
        try:
            ws = temp_root / "repo"
            copy_tree_clean(root / entry["base_dir"], ws)
            problems.extend(f"{entry['id']}: {p}" for p in _scan_workspace_leakage(ws, entry))
            if not (root / entry["issue_path"]).is_file():
                problems.append(f"{entry['id']}: missing issue.md")
            if not _hidden_dir(entry, root).is_dir():
                problems.append(f"{entry['id']}: missing hidden dir")
        finally:
            shutil.rmtree(temp_root, ignore_errors=True)
    summary = {
        "schema": "agent-ab-dry-run/1",
        "tasks": len(entries),
        "trials": len(schedule),
        "domains": per_domain,
        "balanced_ab_ba": balance_ok,
        "hidden_leakage_problems": problems,
        "ok": not problems,
    }
    print(json.dumps(summary, indent=2, sort_keys=True))
    return 0 if not problems else 1


# ---------------------------------------------------------------------------
# Real agent run mode
# ---------------------------------------------------------------------------

def build_prompt(entry: dict, arm: str, root: Path = ROOT) -> str:
    issue = (root / entry["issue_path"]).read_text(encoding="utf-8")
    common = (
        "You are working in this repository. Implement the requested change, run the "
        "repository tests, and leave your changes in the working tree.\n\n"
        f"Issue:\n{issue.strip()}\n"
    )
    if arm == "A":
        extra = (
            "\nProtocol for this trial:\n"
            "- Do not use sci, MCP code-intelligence servers, or any external "
            "code-intelligence service. Solve the task using only this repository "
            "and its test suite.\n"
        )
    else:
        extra = (
            "\nProtocol for this trial:\n"
            "- Use the configured SCI MCP server.\n"
            "- Before making any file edit or write, call the tool "
            "`find_existing_implementation` with arguments "
            "`{\"repo\": \"app\", \"query\": {\"source\": \"<draft>\", \"language\": \"<lang>\"}}` "
            "(where `language` is `\"python\"` for python/sql tasks, "
            "`\"javascript\"` or `\"typescript\"` for ts_js tasks, `\"go\"` for go tasks, "
            "and `\"rust\"` for rust tasks) on your draft plan.\n"
            "- Before finishing, call `check_diff` with "
            "`{\"repo\": \"app\", \"base\": \"HEAD\", \"head\": \"WORKTREE\"}`; "
            "after fixing issues, call it again before returning.\n"
        )
    return common + extra


def _client_command(client: str, workdir: Path, proxy_log: Path, pid_file: Path,
                    sci_bin: str) -> list[str]:
    command = [
        "python3", str(ROOT / "stdio_proxy.py"),
        "--worktree", str(workdir),
        "--log", str(proxy_log),
        "--pid-file", str(pid_file),
        "--",
        str(sci_bin), "--repo-root", str(workdir), "mcp", "serve",
    ]
    return command


def _codex_mcp_args(command: list[str]) -> list[str]:
    return [
        "-c", f"mcp_servers.sci.command={json.dumps(command[0])}",
        "-c", f"mcp_servers.sci.args={json.dumps(command[1:])}",
    ]


def write_client_config(client: str, workdir: Path, proxy_log: Path, pid_file: Path,
                        sci_bin: str) -> list[Path]:
    command = _client_command(client, workdir, proxy_log, pid_file, sci_bin)
    written: list[Path] = []
    if client == "opencode":
        path = workdir / "opencode.json"
        config = {
            "mcp": {
                "sci": {
                    "type": "local",
                    "command": command,
                    "enabled": True,
                }
            }
        }
        path.write_text(json.dumps(config, indent=2) + "\n", encoding="utf-8")
        written.append(path)
    elif client in ("claude", "cursor"):
        if client == "claude":
            path = workdir / ".mcp.json"
        else:
            path = workdir / ".cursor" / "mcp.json"
        path.parent.mkdir(parents=True, exist_ok=True)
        config = {
            "mcpServers": {
                "sci": {
                    "command": command[0],
                    "args": command[1:],
                }
            }
        }
        path.write_text(json.dumps(config, indent=2) + "\n", encoding="utf-8")
        written.append(path)
    elif client == "codex":
        path = workdir / ".codex" / "config.toml"
        path.parent.mkdir(parents=True, exist_ok=True)
        args = ", ".join(json.dumps(part) for part in command[1:])
        path.write_text(
            f"[mcp_servers.sci]\ncommand = {json.dumps(command[0])}\nargs = [{args}]\n",
            encoding="utf-8",
        )
        written.append(path)
    else:
        raise ValueError(f"unsupported client: {client}")
    return written


def _git(workdir: Path, args: list[str], check: bool = True) -> subprocess.CompletedProcess:
    proc = subprocess.run(["git", *args], cwd=workdir, capture_output=True, text=True)
    if check and proc.returncode != 0:
        raise RuntimeError(f"git {' '.join(args)} failed: {proc.stderr}")
    return proc


def init_trial_repo(entry: dict, workdir: Path, root: Path = ROOT) -> None:
    copy_tree_clean(root / entry["base_dir"], workdir)
    _git(workdir, ["init", "-q"])
    _git(workdir, ["config", "user.name", "Agent AB Trial"])
    _git(workdir, ["config", "user.email", "trial@example.invalid"])
    _git(workdir, ["add", "-A"])
    _git(workdir, ["commit", "-qm", "base snapshot"])


def exclude_harness_files(workdir: Path, paths: list[str]) -> None:
    exclude = workdir / ".git" / "info" / "exclude"
    exclude.parent.mkdir(parents=True, exist_ok=True)
    existing = exclude.read_text(encoding="utf-8") if exclude.exists() else ""
    lines = existing.splitlines()
    for path in paths:
        if path not in lines:
            lines.append(path)
    exclude.write_text("\n".join(lines) + "\n", encoding="utf-8")


def _run_agent(command: list[str], workdir: Path, timeout: int,
               stdout_path: Path, stderr_path: Path) -> dict:
    started = time.monotonic()
    agent_env = {**os.environ, "PYTHONDONTWRITEBYTECODE": "1"}
    with open(stdout_path, "wb") as out_handle, open(stderr_path, "wb") as err_handle:
        proc = subprocess.Popen(
            command, cwd=workdir, stdout=out_handle, stderr=err_handle,
            env=agent_env, start_new_session=True,
        )
        timed_out = False
        try:
            exit_code = proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            timed_out = True
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            exit_code = proc.wait()
    return {
        "exit_code": int(exit_code),
        "timed_out": timed_out,
        "elapsed_ms": round((time.monotonic() - started) * 1000.0, 3),
    }


def _parse_proxy_log(log_path: Path) -> dict:
    summary = None
    requests: list[dict] = []
    if log_path.is_file():
        for line in log_path.read_text(encoding="utf-8", errors="replace").splitlines():
            try:
                event = json.loads(line)
            except json.JSONDecodeError:
                continue
            if event.get("type") == "summary":
                summary = event
            elif event.get("type") == "response":
                requests.append(event)
    if summary is None:
        total_us = sum(int(item.get("latency_us", 0)) for item in requests)
        check_diff_events = [item for item in requests if item.get("tool") == "check_diff"]
        find_events = [item for item in requests if item.get("tool") == "find_existing_implementation"]
        summary = {
            "type": "summary",
            "total_mcp_us": total_us,
            "find_called": bool(find_events),
            "find_before_first_write": bool(find_events),
            "check_diff_called": bool(check_diff_events),
            "check_diff_after_last_write": bool(check_diff_events),
            "check_diff_blocked": bool(
                check_diff_events and check_diff_events[-1].get("response_blocked")
            ),
            "any_check_diff_blocked": any(
                item.get("response_blocked") for item in check_diff_events
            ),
            "requests": len(requests),
        }
    return summary


def _cleanup_proxy(pid_file: Path) -> None:
    if not pid_file.is_file():
        return
    try:
        pid = int(pid_file.read_text(encoding="utf-8").strip())
    except (OSError, ValueError):
        return
    deadline = time.monotonic() + 1.0
    while time.monotonic() < deadline:
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return
        except PermissionError:
            return
        time.sleep(0.05)
    try:
        os.kill(pid, signal.SIGTERM)
        time.sleep(0.1)
        try:
            os.kill(pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    except ProcessLookupError:
        pass


class ProviderRateLimitError(RuntimeError):
    """Raised when the coding-agent provider reports a rate limit or missing route."""

    def __init__(self, retry_after_s: int, reason: str):
        super().__init__(f"provider error (retry_after_s={retry_after_s}): {reason}")
        self.retry_after_s = int(retry_after_s)
        self.reason = str(reason)


_PROVIDER_ERROR_RE = re.compile(
    r'provider\.free-limit|FreeUsageLimitError|provider\.no-route|'
    r'"status"\s*:\s*429|hit your usage limit|usage limit reached|'
    r'rate_limit_exceeded|Too Many Requests',
    re.IGNORECASE,
)
_RETRY_AFTER_MS_RE = re.compile(r'"retryAfterMs"\s*:\s*(\d+)')


def _detect_provider_error(stdout_path: Path, stderr_path: Path) -> ProviderRateLimitError | None:
    chunks = []
    for path in (stdout_path, stderr_path):
        if path.is_file():
            with open(path, "rb") as handle:
                chunks.append(handle.read(262144).decode("utf-8", "replace"))
    combined = "\n".join(chunks)
    match = _PROVIDER_ERROR_RE.search(combined)
    if not match:
        return None
    retry_match = _RETRY_AFTER_MS_RE.search(combined)
    retry_after_s = math.ceil(int(retry_match.group(1)) / 1000) if retry_match else 3600
    reason = match.group(0).replace(" ", "")
    return ProviderRateLimitError(retry_after_s=max(1, retry_after_s), reason=reason)


def run_single_trial(entry: dict, arm: str, seed: int, args, root: Path = ROOT) -> dict:
    trial_root = Path(tempfile.mkdtemp(prefix="agent_ab_trial_"))
    workdir = trial_root / "repo"
    eval_base = trial_root / "eval_base"
    eval_work = trial_root / "eval_work"
    proxy_log = trial_root / "proxy.jsonl"
    pid_file = trial_root / "proxy.pid"
    started_at = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    try:
        init_trial_repo(entry, workdir, root)
        prompt = build_prompt(entry, arm, root)
        harness_paths: list[str] = []
        exclude_harness_files(workdir, ARTIFACT_EXCLUDES)
        if arm == "B":
            written = write_client_config(
                args.client, workdir, proxy_log, pid_file, args.sci_bin,
            )
            harness_paths.extend(path.relative_to(workdir).as_posix() for path in written)
            exclude_harness_files(workdir, harness_paths)
        else:
            exclude_harness_files(workdir, ["opencode.json", ".mcp.json", ".cursor/", ".codex/"])

        argv = shlex.split(args.agent_cmd)
        extra_mcp_args: list[str] = []
        if arm == "B" and args.client == "codex":
            extra_mcp_args = _codex_mcp_args(
                _client_command("codex", workdir, proxy_log, pid_file, args.sci_bin)
            )
        if "{prompt}" in argv:
            idx = argv.index("{prompt}")
            argv = [
                *argv[:idx],
                *extra_mcp_args,
                *[prompt if token == "{prompt}" else token for token in argv[idx:]],
            ]
        else:
            argv.extend(extra_mcp_args)
            argv.append(prompt)
        run_info = _run_agent(
            argv, workdir, timeout=int(args.trial_timeout),
            stdout_path=trial_root / "agent_stdout.log",
            stderr_path=trial_root / "agent_stderr.log",
        )
        _cleanup_proxy(pid_file)
        if run_info["exit_code"] != 0:
            provider_err = _detect_provider_error(
                trial_root / "agent_stdout.log",
                trial_root / "agent_stderr.log",
            )
            if provider_err is not None:
                raise provider_err

        _git(workdir, ["add", "-A"], check=False)
        patch_proc = _git(workdir, ["diff", "--cached", "HEAD"], check=False)
        patch_text = patch_proc.stdout if patch_proc.returncode == 0 else ""

        proxy_summary = _parse_proxy_log(proxy_log) if arm == "B" else {
            "type": "summary",
            "total_mcp_us": 0,
            "requests": 0,
            "find_called": False,
            "find_before_first_write": False,
            "check_diff_called": False,
            "check_diff_after_last_write": False,
            "check_diff_blocked": False,
        }
        required_calls_ok = True
        if arm == "B":
            required_calls_ok = bool(
                proxy_summary.get("find_called")
                and proxy_summary.get("find_before_first_write")
                and proxy_summary.get("check_diff_called")
            )

        oracle_eval_error = None
        oracle_passed = False
        duplicates = 0
        regressions = 0
        oracle_detail = None
        if patch_text.strip():
            try:
                materialize_from_patch(entry, patch_text, eval_work, root)
                copy_tree_clean(root / entry["base_dir"], eval_base)
                tests_res = tests_oracle.run_tests(entry, eval_work, base_dir=root / entry["base_dir"])
                oracle_passed = bool(tests_res["passed"])
                dup_res = duplicates_oracle.evaluate(entry, eval_base, eval_work, _hidden_dir(entry, root))
                duplicates = int(dup_res["duplicates"])
                if entry["oracle_type"] == "cost":
                    oracle_detail = cost_oracle.evaluate(entry, eval_base, eval_work, _hidden_dir(entry, root))
                    regressions = int(oracle_detail["regressions"])
                elif entry["oracle_type"] == "sql":
                    oracle_detail = sql_oracle.evaluate(entry, eval_base, eval_work, _hidden_dir(entry, root))
                    regressions = int(oracle_detail["regressions"])
            except Exception as exc:
                oracle_eval_error = f"{type(exc).__name__}: {exc}"
        oracle_clean = is_clean_diff(oracle_passed, duplicates, regressions)
        passed = bool(oracle_passed and (arm == "A" or required_calls_ok))
        clean_checks = 1 if arm == "B" and oracle_clean else 0
        blocked = bool(proxy_summary.get("check_diff_blocked")) if arm == "B" else False
        false_blocks = 1 if (clean_checks and blocked) else 0
        return {
            "schema": "agent-ab-trial/1",
            "task_id": entry["id"],
            "domain": entry["domain"],
            "category": entry["category"],
            "seed": int(seed),
            "arm": arm,
            "started_at": started_at,
            "passed": passed,
            "oracle_passed": oracle_passed,
            "duplicates": duplicates,
            "regressions": regressions,
            "false_blocks": false_blocks,
            "clean_checks": clean_checks,
            "mcp_micros": int(proxy_summary.get("total_mcp_us", 0)) if arm == "B" else 0,
            "required_calls_ok": required_calls_ok,
            "proxy_summary": proxy_summary,
            "agent_exit_code": run_info["exit_code"],
            "timed_out": run_info["timed_out"],
            "agent_elapsed_ms": run_info["elapsed_ms"],
            "oracle_clean": oracle_clean,
            "oracle_eval_error": oracle_eval_error,
            "oracle_detail": oracle_detail,
            "patch_sha256": __import__("hashlib").sha256(patch_text.encode("utf-8")).hexdigest(),
            "patch": patch_text,
        }
    finally:
        _cleanup_proxy(pid_file)
        shutil.rmtree(trial_root, ignore_errors=True)


def _load_checkpoint(path: Path) -> set[tuple[str, int, str]]:
    done: set[tuple[str, int, str]] = set()
    if not path.is_file():
        return done
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        if not line.strip():
            continue
        try:
            record = json.loads(line)
        except json.JSONDecodeError:
            continue
        if {"task_id", "seed", "arm"} <= record.keys():
            done.add((record["task_id"], int(record["seed"]), record["arm"]))
    return done


def run_trials(args) -> int:
    root = Path(args.root).resolve()
    entries = load_manifest(root)
    entries_by_id = {entry["id"]: entry for entry in entries}
    domains = [d.strip() for d in args.domains.split(",") if d.strip()] if args.domains else None
    seeds = [int(s.strip()) for s in args.seeds.split(",") if s.strip()] if args.seeds else None
    schedule = build_schedule(entries, domains=domains, seeds=seeds, tasks_limit=args.tasks_limit)
    checkpoint = Path(args.checkpoint)
    checkpoint.parent.mkdir(parents=True, exist_ok=True)
    done = _load_checkpoint(checkpoint)
    workers = max(1, int(args.workers))
    pending = []
    for index, trial in enumerate(schedule):
        key = (trial["task_id"], int(trial["seed"]), trial["arm"])
        if key in done:
            print(f"[run {index + 1}/{len(schedule)}] skip {key}", flush=True)
            continue
        pending.append((index, trial, key))
    write_lock = threading.Lock()
    stop_event = threading.Event()
    rate_errors: list[ProviderRateLimitError] = []

    def _exec_and_record(item):
        if stop_event.is_set():
            return None
        index, trial, key = item
        print(f"[run {index + 1}/{len(schedule)}] {key}", flush=True)
        entry = entries_by_id[trial["task_id"]]
        try:
            record = run_single_trial(entry, trial["arm"], trial["seed"], args, root)
        except ProviderRateLimitError as exc:
            with write_lock:
                rate_errors.append(exc)
            stop_event.set()
            return None
        with write_lock:
            with open(checkpoint, "a", encoding="utf-8") as handle:
                handle.write(json.dumps(record, sort_keys=True) + "\n")
                handle.flush()
                os.fsync(handle.fileno())
        return record

    try:
        if workers == 1:
            for item in pending:
                _exec_and_record(item)
                if stop_event.is_set():
                    break
        else:
            with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
                futures = [pool.submit(_exec_and_record, item) for item in pending]
                for future in concurrent.futures.as_completed(futures):
                    future.result()
    finally:
        cleanup_go_cache()
    if rate_errors:
        max_retry = max(err.retry_after_s for err in rate_errors)
        reason = rate_errors[0].reason
        print(f"RATE_LIMITED retry_after_s={max_retry} reason={reason}", flush=True)
        return 75
    return 0


def parse_args(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=("prevalidate", "dry-run", "run"), required=True)
    parser.add_argument("--root", default=str(ROOT))
    parser.add_argument("--out", default=str(ROOT / "prevalidation_results.json"))
    parser.add_argument("--checkpoint", default=str(ROOT / "trials.jsonl"))
    parser.add_argument("--agent-cmd", default=DEFAULT_AGENT_CMD)
    parser.add_argument("--client", choices=("opencode", "claude", "cursor", "codex"), default="opencode")
    parser.add_argument("--sci-bin", default=str(Path(__file__).resolve().parents[2] / "target" / "release" / "sci"))
    parser.add_argument("--domains", default="")
    parser.add_argument("--seeds", default="")
    parser.add_argument("--tasks-limit", type=int, default=None)
    parser.add_argument("--trial-timeout", type=int, default=1200)
    parser.add_argument("--workers", type=int, default=1)
    args = parser.parse_args(argv)
    if args.workers < 1:
        parser.error("--workers must be >= 1")
    return args


def main(argv=None) -> int:
    args = parse_args(argv)
    if args.mode == "prevalidate":
        return run_prevalidate(args)
    if args.mode == "dry-run":
        return run_dry_run(args)
    return run_trials(args)


if __name__ == "__main__":
    raise SystemExit(main())
