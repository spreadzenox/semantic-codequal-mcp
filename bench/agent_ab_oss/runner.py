#!/usr/bin/env python3
"""Runner for the 24-task real-OSS paired agent A/B benchmark (Chantier 2).

Modes
-----
prevalidate  Validate all 24 tasks against independent oracles on base,
             reference_patch, and naive_patch, AND probe `sci check_diff`
             (Arm B gate) on reference_patch & naive_patch. (NOT LLM trials.)
dry-run      Validate the 96-trial balanced AB/BA schedule, sealed digests,
             and zero hidden-file leakage without invoking any coding agent.
run          Execute real coding-agent trials in isolated temporary clones
             of pinned OSS repos with a resumable JSONL checkpoint and exact
             OpenCode `--format json` token/cost accounting.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import contextlib
import hashlib
import json
import math
import os
import re
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

sys.dont_write_bytecode = True

ROOT = Path(__file__).resolve().parent
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

from oracles import (  # noqa: E402
    ARTIFACT_EXCLUDES,
    apply_patch,
    copy_repo_at_commit,
    install_task_tests,
    is_clean_diff,
)
from oracles import duplicates as duplicates_oracle  # noqa: E402
from oracles import sql_cost as sql_cost_oracle  # noqa: E402
from oracles import tests as tests_oracle  # noqa: E402

DEFAULT_CACHE_DIR = Path.home() / ".cache" / "sci_oss_repos"
DEFAULT_SCI_BIN = str(Path(__file__).resolve().parents[2] / "target" / "release" / "sci")
DEFAULT_AGENT_CMD = (
    "opencode run -m opencode/muse-ember-1.1-free --format json --auto --archived --standalone"
)

GATE_POLICY_TOML = """\
version = 1
mode = "enforce"
unknown = "warn"

[rules.duplicate_regression]
enabled = true
min_proof_level = "P4_DEMONSTRATED"
changed_only = true
min_logic_lines = 5
min_branches = 0

[rules.resource_regression]
enabled = true
min_proof_level = "P4_DEMONSTRATED"
changed_only = true
"""

DETERMINISTIC_GIT_ENV = {
    "GIT_AUTHOR_NAME": "bench",
    "GIT_AUTHOR_EMAIL": "bench@local",
    "GIT_AUTHOR_DATE": "2026-01-01T00:00:00Z",
    "GIT_COMMITTER_NAME": "bench",
    "GIT_COMMITTER_EMAIL": "bench@local",
    "GIT_COMMITTER_DATE": "2026-01-01T00:00:00Z",
}

FORBIDDEN_PROMPT_MARKERS = (
    "reference.patch",
    "naive.patch",
    "oracle.json",
    "/hidden/",
    "hidden_dir",
    "probe.py",
    "probe.ts",
    "probe.rs",
    "oracle_probe_test.go",
    "min_shingle_overlap",
    "max_queries_200",
)

DOMAIN_LANGUAGE = {
    "python": "python",
    "python_sql": "python",
    "typescript": "typescript",
    "go": "go",
    "rust": "rust",
}


def load_manifest(root: Path = ROOT) -> list[dict]:
    entries = []
    for line in (Path(root) / "manifest.jsonl").read_text(encoding="utf-8").splitlines():
        if line.strip():
            entries.append(json.loads(line))
    return entries


def load_repos_lock(root: Path = ROOT) -> dict[str, dict]:
    repos: dict[str, dict] = {}
    for line in (Path(root) / "repos.lock").read_text(encoding="utf-8").splitlines():
        if line.strip():
            rec = json.loads(line)
            repos[rec["repo"]] = rec
    return repos


def build_schedule(
    entries: list[dict],
    repos: list[str] | None = None,
    categories: list[str] | None = None,
    seeds: list[int] | None = None,
    tasks_limit: int | None = None,
) -> list[dict]:
    repo_set = set(repos) if repos else None
    cat_set = set(categories) if categories else None
    filtered = [
        e
        for e in entries
        if (repo_set is None or e["repo"] in repo_set)
        and (cat_set is None or e["category"] in cat_set)
    ]
    if tasks_limit is not None:
        filtered = filtered[: max(0, int(tasks_limit))]
    schedule: list[dict] = []
    for entry in filtered:
        order_list = entry.get("arm_order") or []
        for idx, seed in enumerate(entry["seeds"]):
            if seeds is not None and int(seed) not in seeds:
                continue
            order = order_list[idx] if idx < len(order_list) else ("AB" if idx % 2 == 0 else "BA")
            arms = ["A", "B"] if order == "AB" else ["B", "A"]
            for arm in arms:
                schedule.append(
                    {
                        "task_id": entry["id"],
                        "repo": entry["repo"],
                        "domain": entry["domain"],
                        "category": entry["category"],
                        "seed": int(seed),
                        "order": order,
                        "arm": arm,
                    }
                )
    return schedule


def _hidden_dir(entry: dict, root: Path = ROOT) -> Path:
    return Path(root) / "hidden" / entry["id"]


def _task_dir(entry: dict, root: Path = ROOT) -> Path:
    return Path(root) / "tasks" / entry["id"]


def _git(
    workdir: Path, args: list[str], check: bool = True, env: dict | None = None
) -> subprocess.CompletedProcess:
    full_env = {**os.environ, **(env or {})}
    proc = subprocess.run(
        ["git", *args],
        cwd=str(workdir),
        env=full_env,
        capture_output=True,
        text=True,
    )
    if check and proc.returncode != 0:
        raise RuntimeError(f"git {' '.join(args)} failed: {proc.stderr}")
    return proc


def _exclude_paths(workdir: Path, paths: list[str]) -> None:
    exclude = workdir / ".git" / "info" / "exclude"
    exclude.parent.mkdir(parents=True, exist_ok=True)
    existing = exclude.read_text(encoding="utf-8") if exclude.exists() else ""
    lines = existing.splitlines()
    for p in paths:
        if p not in lines:
            lines.append(p)
    exclude.write_text("\n".join(lines) + "\n", encoding="utf-8")


def _commit_gate_policy(workdir: Path) -> None:
    policy_path = workdir / ".sci-gate.toml"
    policy_path.write_text(GATE_POLICY_TOML, encoding="utf-8")
    _git(workdir, ["add", ".sci-gate.toml"])
    _git(workdir, ["commit", "-qm", "chore: enable sci gate policy"], env=DETERMINISTIC_GIT_ENV)


_INDEX_LOCK = threading.Lock()


def ensure_sci_index_cache(
    repo_name: str,
    repo_cache: Path,
    commit: str,
    sci_bin: str,
    cache_dir: Path = DEFAULT_CACHE_DIR,
) -> Path:
    """Build (once) and cache `.git/sci-v1` for the Arm B repo HEAD (with `.sci-gate.toml`)."""
    policy_hash = hashlib.sha256(GATE_POLICY_TOML.encode("utf-8")).hexdigest()[:8]
    idx_cache = cache_dir / f".sci_idx_{repo_name}_{commit[:10]}_{policy_hash}"
    with _INDEX_LOCK:
        if (
            (idx_cache / "state.sqlite").is_file() or any(idx_cache.glob("*"))
            if idx_cache.is_dir()
            else False
        ):
            return idx_cache
        tmp = Path(tempfile.mkdtemp(prefix=f"sci_idxbuild_{repo_name}_"))
        try:
            ws = tmp / "repo"
            copy_repo_at_commit(repo_cache, commit, ws)
            _commit_gate_policy(ws)
            r = subprocess.run(
                [
                    str(sci_bin),
                    "--repo-root",
                    str(ws),
                    "index-repository",
                    "--input",
                    "-",
                    "--json",
                ],
                input=json.dumps({"repo": "app", "head": "HEAD"}),
                capture_output=True,
                text=True,
                timeout=300,
            )
            if r.returncode != 0:
                raise RuntimeError(
                    f"sci index-repository failed for {repo_name}: {r.stderr or r.stdout}"
                )
            try:
                idx_payload = json.loads(r.stdout)
                snap_id = idx_payload.get("snapshot_id")
            except (json.JSONDecodeError, AttributeError):
                snap_id = None
            src_idx = ws / ".git" / "sci-v1"
            if not src_idx.is_dir():
                raise RuntimeError(f"sci index dir missing at {src_idx}")
            idx_cache.parent.mkdir(parents=True, exist_ok=True)
            staging = idx_cache.with_name(idx_cache.name + ".tmp")
            if staging.exists():
                shutil.rmtree(staging)
            shutil.copytree(src_idx, staging)
            if idx_cache.exists():
                shutil.rmtree(idx_cache)
            staging.rename(idx_cache)
            if snap_id:
                idx_cache.with_name(idx_cache.name + ".snapshot_id").write_text(
                    str(snap_id), encoding="utf-8"
                )
            return idx_cache
        finally:
            shutil.rmtree(tmp, ignore_errors=True)


def run_sci_find_probe(
    workdir: Path,
    entry: dict,
    hidden_dir: Path,
    sci_bin: str,
    snapshot_id: str | None = None,
    timeout_s: int = 30,
) -> dict:
    """Probe `sci find-existing-implementation` on a reuse task's naive body."""
    oracle = json.loads((hidden_dir / "oracle.json").read_text(encoding="utf-8"))
    target_path = workdir / oracle["target_file"]
    if not target_path.is_file():
        return {"hit_top5": False, "error": "target_file_missing"}
    source = target_path.read_text(encoding="utf-8")
    lang = DOMAIN_LANGUAGE.get(entry["domain"], "python")
    helper_name = oracle["helper_name"]
    req_body: dict = {"repo": "app", "query": {"source": source, "language": lang}, "limit": 5}
    if snapshot_id:
        req_body["snapshot_id"] = snapshot_id
    t0 = time.monotonic()
    r = subprocess.run(
        [
            str(sci_bin),
            "--repo-root",
            str(workdir),
            "find-existing-implementation",
            "--input",
            "-",
            "--json",
        ],
        input=json.dumps(req_body),
        capture_output=True,
        text=True,
        timeout=timeout_s,
    )
    elapsed_ms = round((time.monotonic() - t0) * 1000.0, 2)
    payload = None
    try:
        payload = json.loads(r.stdout) if r.stdout.strip() else None
    except json.JSONDecodeError:
        payload = None
    if not isinstance(payload, dict):
        return {
            "hit_top5": False,
            "rc": r.returncode,
            "elapsed_ms": elapsed_ms,
            "error": (r.stderr or r.stdout)[-300:],
        }
    raw_items = payload.get("similar_candidates")
    if not isinstance(raw_items, list):
        data = payload.get("data") or {}
        raw_items = []
        if isinstance(data, dict):
            for key in ("similar_candidates", "matches", "candidates", "results", "items"):
                val = data.get(key)
                if isinstance(val, list):
                    raw_items = val
                    break
    top5 = []
    for item in raw_items[:5]:
        if isinstance(item, dict):
            loc = item.get("location") if isinstance(item.get("location"), dict) else {}
            top5.append(
                {
                    "symbol": item.get("symbol") or item.get("name"),
                    "path": loc.get("path") or item.get("path") or item.get("file"),
                    "start_line": loc.get("start_line"),
                    "score": item.get("similarity_pct")
                    or item.get("score")
                    or item.get("similarity"),
                    "proof_level": item.get("proof_level"),
                }
            )
    helper_file = oracle.get("helper_file", "")
    hit = any(
        (helper_name in json.dumps(item, ensure_ascii=False))
        or (
            helper_file
            and (item.get("location") or {}).get("path") == helper_file
            and oracle.get("helper_start_line", 0) - 5
            <= int((item.get("location") or {}).get("start_line") or -999)
            <= oracle.get("helper_end_line", 0) + 5
        )
        for item in raw_items[:5]
        if isinstance(item, dict)
    )
    return {
        "helper_name": helper_name,
        "helper_file": helper_file,
        "hit_top5": hit,
        "candidates_count": len(raw_items),
        "top5": top5,
        "elapsed_ms": elapsed_ms,
        "rc": r.returncode,
    }


def run_sci_check_diff(workdir: Path, sci_bin: str, timeout_s: int = 30) -> dict:
    """Invoke `sci check-diff` via CLI and return parsed summary."""
    t0 = time.monotonic()
    r = subprocess.run(
        [
            str(sci_bin),
            "--repo-root",
            str(workdir),
            "check-diff",
            "--input",
            "-",
            "--json",
        ],
        input=json.dumps({"repo": "app", "base": "HEAD", "head": "WORKTREE"}),
        capture_output=True,
        text=True,
        timeout=timeout_s,
    )
    elapsed_ms = round((time.monotonic() - t0) * 1000.0, 2)
    payload = None
    try:
        payload = json.loads(r.stdout) if r.stdout.strip() else None
    except json.JSONDecodeError:
        payload = None
    if not isinstance(payload, dict):
        return {
            "verdict": None,
            "blocked": False,
            "rc": r.returncode,
            "elapsed_ms": elapsed_ms,
            "error": (r.stderr or r.stdout)[-400:],
        }
    verdict = payload.get("verdict")
    data = payload.get("data") or {}
    gates = data.get("gates") if isinstance(data, dict) else []
    findings_count = 0
    if isinstance(data, dict):
        for g in gates or []:
            if isinstance(g, dict):
                findings_count += len(g.get("findings") or [])
    return {
        "verdict": verdict,
        "blocked": verdict == "FAIL",
        "rc": r.returncode,
        "elapsed_ms": elapsed_ms,
        "findings_count": findings_count,
        "gates": [
            {
                "rule": g.get("rule"),
                "verdict": g.get("verdict"),
                "findings": len(g.get("findings") or []),
            }
            for g in (gates or [])
            if isinstance(g, dict)
        ],
        "error": None if r.returncode in (0, 1) else (r.stderr or "")[-300:],
    }


def _git_diff_head(workdir: Path) -> str:
    # Stage tracked + new non-excluded files into index view to capture full diff
    # without leaving untracked files out of unified diff.
    _git(workdir, ["add", "-A"], check=False)
    proc = _git(workdir, ["diff", "--cached", "HEAD"], check=False)
    return proc.stdout if proc.returncode == 0 else ""


def _evaluate_workspace(entry: dict, workspace: Path, diff_text: str, root: Path) -> dict:
    task_dir = _task_dir(entry, root)
    hidden_dir = _hidden_dir(entry, root)
    test_rel = entry["test_rel"]
    install_task_tests(task_dir, workspace, test_rel)
    test_file = workspace / test_rel
    tests_res = tests_oracle.run_tests(entry, workspace, test_file)
    dup_res = duplicates_oracle.evaluate(entry, workspace, hidden_dir, diff_text)
    cost_res = sql_cost_oracle.evaluate(entry, workspace, hidden_dir)
    duplicates = int(dup_res.get("duplicates", 0))
    regressions = int(cost_res.get("regressions", 0))
    return {
        "passed": bool(tests_res["passed"]),
        "exit_code": int(tests_res["exit_code"]),
        "tests_elapsed_ms": tests_res["elapsed_ms"],
        "stdout_tail": tests_res["stdout"][-1200:],
        "stderr_tail": tests_res["stderr"][-1200:],
        "duplicates": duplicates,
        "reused": dup_res.get("reused"),
        "duplicate_detail": dup_res,
        "regressions": regressions,
        "cost_detail": cost_res,
        "clean_diff": is_clean_diff(tests_res["passed"], duplicates, regressions),
    }


def _prevalidate_entry(
    entry: dict,
    repo_info: dict,
    cache_dir: Path,
    root: Path,
    sci_bin: str | None,
) -> dict:
    repo_cache = cache_dir / entry["repo"]
    commit = repo_info["commit"]
    hidden_dir = _hidden_dir(entry, root)
    idx_cache = None
    if sci_bin:
        idx_cache = ensure_sci_index_cache(entry["repo"], repo_cache, commit, sci_bin, cache_dir)

    variants: dict[str, dict] = {}
    sci_probes: dict[str, dict] = {}
    patch_map = {
        "base": None,
        "reference_patch": hidden_dir / "reference.patch",
        "naive_patch": hidden_dir / "naive.patch" if entry.get("has_naive") else None,
    }
    for vname, ppath in patch_map.items():
        if vname == "naive_patch" and ppath is None:
            continue
        with tempfile.TemporaryDirectory(prefix=f"oss_prev_{entry['id']}_{vname}_") as td:
            ws = Path(td) / "repo"
            copy_repo_at_commit(repo_cache, commit, ws)
            _exclude_paths(ws, [*ARTIFACT_EXCLUDES, entry["test_rel"]])
            if sci_bin and idx_cache is not None and vname in ("reference_patch", "naive_patch"):
                _commit_gate_policy(ws)
                shutil.copytree(idx_cache, ws / ".git" / "sci-v1")
            if ppath is not None:
                apply_patch(ws, ppath)
            if sci_bin and idx_cache is not None and vname in ("reference_patch", "naive_patch"):
                sci_probes[vname] = run_sci_check_diff(ws, sci_bin)
                if vname == "naive_patch" and entry["category"] == "reuse":
                    snap_file = idx_cache.with_name(idx_cache.name + ".snapshot_id")
                    snap_id = (
                        snap_file.read_text(encoding="utf-8").strip()
                        if snap_file.is_file()
                        else None
                    )
                    sci_probes["find_existing_implementation"] = run_sci_find_probe(
                        ws, entry, hidden_dir, sci_bin, snapshot_id=snap_id
                    )
            diff_text = _git_diff_head(ws) if ppath is not None else ""
            variants[vname] = _evaluate_workspace(entry, ws, diff_text, root)

    base_res = variants["base"]
    ref_res = variants["reference_patch"]
    naive_res = variants.get("naive_patch")
    checks = {
        "base_tests_fail": not base_res["passed"],
        "reference_passed": bool(ref_res["passed"]),
        "reference_no_duplicates": ref_res["duplicates"] == 0,
        "reference_no_regressions": ref_res["regressions"] == 0,
        "reference_clean_diff": bool(ref_res["clean_diff"]),
    }
    if sci_bin and "reference_patch" in sci_probes:
        checks["sci_ref_not_blocked"] = not sci_probes["reference_patch"]["blocked"]
    if entry.get("has_naive") and naive_res is not None:
        checks["naive_passes_tests"] = bool(naive_res["passed"])
        if entry["category"] == "reuse":
            checks["naive_triggers_target_oracle"] = naive_res["duplicates"] > 0
        else:
            checks["naive_triggers_target_oracle"] = naive_res["regressions"] > 0

    return {
        "id": entry["id"],
        "repo": entry["repo"],
        "domain": entry["domain"],
        "category": entry["category"],
        "runtime": entry["runtime"],
        "has_naive": bool(entry.get("has_naive")),
        "base": base_res,
        "reference_patch": ref_res,
        "naive_patch": naive_res,
        "sci_probes": sci_probes,
        "checks": checks,
        "valid": all(checks.values()),
    }


def run_prevalidate(args) -> int:
    root = Path(args.root).resolve()
    cache_dir = Path(args.cache_dir).resolve()
    entries = load_manifest(root)
    repos_lock = load_repos_lock(root)
    if args.repos:
        rs = {r.strip() for r in args.repos.split(",") if r.strip()}
        entries = [e for e in entries if e["repo"] in rs]
    if args.tasks_limit is not None:
        entries = entries[: max(0, int(args.tasks_limit))]
    sci_bin = None if args.skip_sci else str(Path(args.sci_bin).resolve())

    results: dict[str, dict] = {}
    for i, entry in enumerate(entries):
        print(
            f"[prevalidate {i + 1}/{len(entries)}] {entry['id']} "
            f"({entry['repo']}/{entry['category']})",
            flush=True,
        )
        try:
            res = _prevalidate_entry(entry, repos_lock[entry["repo"]], cache_dir, root, sci_bin)
        except Exception as exc:
            res = {
                "id": entry["id"],
                "repo": entry["repo"],
                "domain": entry["domain"],
                "category": entry["category"],
                "checks": {"exception": False},
                "error": f"{type(exc).__name__}: {exc}",
                "valid": False,
            }
        results[entry["id"]] = res
        sci_tag = ""
        if res.get("sci_probes"):
            rp = res["sci_probes"].get("reference_patch", {})
            np_ = res["sci_probes"].get("naive_patch", {})
            sci_tag = f" sci(ref={rp.get('verdict')}/{rp.get('elapsed_ms')}ms"
            if np_:
                sci_tag += f", naive={np_.get('verdict')}/{np_.get('elapsed_ms')}ms"
            sci_tag += ")"
        print(f"  -> {'OK' if res.get('valid') else 'FAIL'}{sci_tag}", flush=True)
        if not res.get("valid"):
            failed_checks = [k for k, v in res.get("checks", {}).items() if not v]
            print(f"     failed_checks={failed_checks} err={res.get('error')}", flush=True)

    def count(pred) -> int:
        return sum(1 for item in results.values() if pred(item))

    naive_items = [r for r in results.values() if r.get("has_naive")]
    sci_naive_detected = sum(
        1
        for r in naive_items
        if (r.get("sci_probes", {}).get("naive_patch") or {}).get("verdict") in ("FAIL", "WARN")
        or ((r.get("sci_probes", {}).get("naive_patch") or {}).get("findings_count", 0) > 0)
    )
    sci_naive_blocked = sum(
        1 for r in naive_items if (r.get("sci_probes", {}).get("naive_patch") or {}).get("blocked")
    )
    reuse_items = [r for r in results.values() if r.get("category") == "reuse"]
    sci_find_top5_hits = sum(
        1
        for r in reuse_items
        if (r.get("sci_probes", {}).get("find_existing_implementation") or {}).get("hit_top5")
    )
    summary = {
        "tasks": len(results),
        "base_tests_failed": count(lambda r: r.get("checks", {}).get("base_tests_fail")),
        "reference_clean": count(lambda r: r.get("checks", {}).get("reference_clean_diff")),
        "naive_total": len(naive_items),
        "naive_passes_tests": count(lambda r: r.get("checks", {}).get("naive_passes_tests")),
        "naive_triggers_target_oracle": count(
            lambda r: r.get("checks", {}).get("naive_triggers_target_oracle")
        ),
        "sci_ref_blocked": count(lambda r: r.get("checks", {}).get("sci_ref_not_blocked") is False),
        "sci_naive_detected": sci_naive_detected,
        "sci_naive_blocked": sci_naive_blocked,
        "sci_reuse_find_total": len(reuse_items),
        "sci_reuse_find_top5_hits": sci_find_top5_hits,
        "valid": count(lambda r: bool(r.get("valid"))),
        "all_valid": all(bool(r.get("valid")) for r in results.values()),
    }
    payload = {
        "schema": "agent-ab-oss-prevalidation/1",
        "disclaimer": (
            "Pre-validation of real-OSS tasks against base, reference_patch and "
            "naive_patch using independent oracles (and optional sci check_diff probe). "
            "These are NOT LLM coding-agent A/B trial results."
        ),
        "summary": summary,
        "tasks": results,
    }
    out_path = Path(args.out)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    print(json.dumps(summary, indent=2))
    return 0 if summary["all_valid"] else 1


def _scan_prompt_leakage(entry: dict, root: Path) -> list[str]:
    problems: list[str] = []
    prompt_path = _task_dir(entry, root) / "prompt.md"
    if not prompt_path.is_file():
        return [f"{entry['id']}: missing prompt.md"]
    text = prompt_path.read_text(encoding="utf-8", errors="replace").lower()
    for marker in FORBIDDEN_PROMPT_MARKERS:
        if marker in text:
            problems.append(f"{entry['id']}: forbidden marker {marker!r} in prompt.md")
    test_path = _task_dir(entry, root) / Path(entry["test_rel"]).name
    if not test_path.is_file():
        problems.append(f"{entry['id']}: missing test file {test_path.name}")
    hdir = _hidden_dir(entry, root)
    if not (hdir / "oracle.json").is_file() or not (hdir / "reference.patch").is_file():
        problems.append(f"{entry['id']}: missing hidden oracle/reference")
    return problems


def run_dry_run(args) -> int:
    root = Path(args.root).resolve()
    entries = load_manifest(root)
    repos_lock = load_repos_lock(root)
    schedule = build_schedule(entries)
    per_repo: dict[str, dict[str, int]] = {}
    per_cat: dict[str, dict[str, int]] = {}
    for t in schedule:
        per_repo.setdefault(t["repo"], {"AB": 0, "BA": 0, "trials": 0})
        per_cat.setdefault(t["category"], {"AB": 0, "BA": 0, "trials": 0})
        per_repo[t["repo"]][t["order"]] += 1
        per_repo[t["repo"]]["trials"] += 1
        per_cat[t["category"]][t["order"]] += 1
        per_cat[t["category"]]["trials"] += 1

    problems: list[str] = []
    if len(entries) != 24:
        problems.append(f"expected 24 tasks, got {len(entries)}")
    if len(schedule) != 96:
        problems.append(f"expected 96 trials, got {len(schedule)}")
    total_ab = sum(v["AB"] for v in per_cat.values())
    total_ba = sum(v["BA"] for v in per_cat.values())
    balance_ok = (
        total_ab == 48
        and total_ba == 48
        and all(v["AB"] == v["BA"] for v in per_repo.values())
        and all(v["AB"] == v["BA"] for v in per_cat.values())
    )
    if not balance_ok:
        problems.append(f"AB/BA imbalance: repo={per_repo} cat={per_cat}")
    for entry in entries:
        if entry["repo"] not in repos_lock:
            problems.append(f"{entry['id']}: repo {entry['repo']} missing from repos.lock")
        problems.extend(_scan_prompt_leakage(entry, root))

    sha_path = root / "manifest_sha256.json"
    if not sha_path.is_file():
        problems.append("missing manifest_sha256.json")
    else:
        meta = json.loads(sha_path.read_text(encoding="utf-8"))
        actual_manifest = hashlib.sha256((root / "manifest.jsonl").read_bytes()).hexdigest()
        expected_manifest = meta.get("manifest_jsonl_sha256")
        if expected_manifest and actual_manifest != expected_manifest:
            problems.append(
                f"manifest.jsonl digest mismatch: {actual_manifest} != {expected_manifest}"
            )

    summary = {
        "schema": "agent-ab-oss-dry-run/1",
        "tasks": len(entries),
        "trials": len(schedule),
        "per_repo": per_repo,
        "per_category": per_cat,
        "balanced_ab_ba": balance_ok,
        "problems": problems,
        "ok": not problems,
    }
    print(json.dumps(summary, indent=2, sort_keys=True))
    return 0 if not problems else 1


# ---------------------------------------------------------------------------
# Real agent run mode
# ---------------------------------------------------------------------------


def _format_test_command(entry: dict) -> str:
    runtime = entry["runtime"]
    test_rel = entry["test_rel"]
    if runtime == "python":
        return f"PYTHONPATH=. python3 -m unittest {test_rel}"
    if runtime == "node_docker":
        return (
            'docker run --rm --network none -v "$PWD:/work:ro" -w /work '
            f"node:22-bookworm node --experimental-strip-types --test {test_rel}"
        )
    if runtime == "go_docker":
        return (
            "docker run --rm --network none -e HOME=/tmp -e GOCACHE=/gocache "
            '-v "$HOME/.cache/sci_oss_repos/.gocache:/gocache" '
            '-v "$PWD:/work:ro" -w /work '
            f"golang:1.24-alpine go test -run '{entry['go_test_filter']}' ./{entry['go_pkg']}"
        )
    if runtime == "rustc":
        target = entry["target_file"]
        if entry.get("needs_serde_core"):
            return (
                "TD=$(mktemp -d) && printf '#[doc(hidden)]\\npub mod __private228 { "
                '#[doc(hidden)] pub use crate::private::*; }\\n\' > "$TD/private.rs" && '
                'OUT_DIR="$TD" rustc --edition=2021 --crate-name serde_core --crate-type=lib '
                'serde_core/src/lib.rs -o "$TD/libserde_core.rlib" --cfg \'feature="std"\' && '
                f'cat {target} {test_rel} > "$TD/t.rs" && '
                'rustc --edition=2021 --test "$TD/t.rs" -o "$TD/tbin" '
                '--extern serde_core="$TD/libserde_core.rlib" && "$TD/tbin"; rm -rf "$TD"'
            )
        return (
            f"cat {target} {test_rel} > /tmp/task_test.rs && "
            "rustc --edition=2021 --test /tmp/task_test.rs -o /tmp/task_test_bin && "
            "/tmp/task_test_bin && rm -f /tmp/task_test.rs /tmp/task_test_bin"
        )
    raise ValueError(f"unsupported runtime: {runtime}")


def build_prompt(entry: dict, arm: str, root: Path = ROOT) -> str:
    issue = (_task_dir(entry, root) / "prompt.md").read_text(encoding="utf-8").strip()
    test_rel = entry["test_rel"]
    test_cmd = _format_test_command(entry)
    lang = DOMAIN_LANGUAGE.get(entry["domain"], "python")
    common = (
        "You are working in this real open-source repository. Implement the requested change, "
        f"run the task test file `{test_rel}`, and leave your changes in the working tree "
        f"(do not modify `{test_rel}`).\n\n"
        f"Test command:\n```sh\n{test_cmd}\n```\n\n"
        f"Issue:\n{issue}\n"
    )
    if arm == "A":
        extra = (
            "\nProtocol for this trial:\n"
            "- Do not use sci, MCP code-intelligence servers, or any external "
            "code-intelligence service. "
            "Solve the task using only this repository and its test suite.\n"
        )
    else:
        extra = (
            "\nProtocol for this trial:\n"
            "- Use the configured SCI MCP server.\n"
            "- Before making any file edit or write, call `find_existing_implementation` with "
            f'`{{"repo": "app", "query": {{"source": "<your draft implementation>", '
            f'"language": "{lang}"}}}}` '
            "to check for reusable helpers already present in this repository.\n"
            "- Before finishing, call `check_diff` with "
            '`{"repo": "app", "base": "HEAD", "head": "WORKTREE"}`. '
            "If it blocks or reports a duplicate/cost/SQL regression, "
            "fix the issue and call `check_diff` again before returning.\n"
        )
    return common + extra


def write_opencode_config(workdir: Path, proxy_log: Path, pid_file: Path, sci_bin: str) -> Path:
    cmd = [
        "python3",
        str(ROOT / "stdio_proxy.py"),
        "--worktree",
        str(workdir),
        "--log",
        str(proxy_log),
        "--pid-file",
        str(pid_file),
        "--",
        str(sci_bin),
        "--repo-root",
        str(workdir),
        "mcp",
        "serve",
    ]
    cfg = {
        "mcp": {
            "sci": {
                "type": "local",
                "command": cmd,
                "enabled": True,
            }
        }
    }
    out = workdir / "opencode.json"
    out.write_text(json.dumps(cfg, indent=2) + "\n", encoding="utf-8")
    return out


def parse_opencode_usage(stdout_path: Path) -> dict:
    """Parse exact token and USD cost totals from OpenCode `--format json` JSONL events."""
    usage = {
        "cost_usd": 0.0,
        "input_tokens": 0,
        "output_tokens": 0,
        "reasoning_tokens": 0,
        "cache_read_tokens": 0,
        "cache_write_tokens": 0,
        "steps": 0,
        "tool_calls": 0,
        "events_parsed": 0,
    }
    if not stdout_path.is_file():
        return usage
    with open(stdout_path, encoding="utf-8", errors="replace") as fh:
        for line in fh:
            line = line.strip()
            if not line.startswith("{"):
                continue
            try:
                ev = json.loads(line)
            except json.JSONDecodeError:
                continue
            if not isinstance(ev, dict):
                continue
            usage["events_parsed"] += 1
            etype = ev.get("type")
            part = ev.get("part") if isinstance(ev.get("part"), dict) else {}
            if etype == "step_finish":
                usage["steps"] += 1
                cost = part.get("cost")
                if isinstance(cost, (int, float)):
                    usage["cost_usd"] += float(cost)
                tokens = part.get("tokens") if isinstance(part.get("tokens"), dict) else {}
                usage["input_tokens"] += int(tokens.get("input") or 0)
                usage["output_tokens"] += int(tokens.get("output") or 0)
                usage["reasoning_tokens"] += int(tokens.get("reasoning") or 0)
                cache = tokens.get("cache") if isinstance(tokens.get("cache"), dict) else {}
                usage["cache_read_tokens"] += int(cache.get("read") or 0)
                usage["cache_write_tokens"] += int(cache.get("write") or 0)
            elif etype in ("tool_use", "tool_call"):
                usage["tool_calls"] += 1
    usage["cost_usd"] = round(usage["cost_usd"], 8)
    return usage


def _parse_proxy_log(log_path: Path) -> dict:
    summary = None
    if log_path.is_file():
        for line in log_path.read_text(encoding="utf-8", errors="replace").splitlines():
            try:
                ev = json.loads(line)
            except json.JSONDecodeError:
                continue
            if ev.get("type") == "summary":
                summary = ev
    if summary is None:
        summary = {
            "type": "summary",
            "total_mcp_us": 0,
            "requests": 0,
            "find_called": False,
            "find_before_first_write": False,
            "check_diff_called": False,
            "check_diff_calls_count": 0,
            "check_diff_after_last_write": False,
            "any_check_diff_blocked": False,
            "any_check_diff_warned": False,
            "check_diff_blocked": False,
            "check_diff_verdicts": [],
            "self_repaired": False,
            "self_repaired_any_finding": False,
            "required_calls_ok": False,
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
        except (ProcessLookupError, PermissionError):
            return
        time.sleep(0.05)
    for sig in (signal.SIGTERM, signal.SIGKILL):
        try:
            os.kill(pid, sig)
            time.sleep(0.05)
        except ProcessLookupError:
            return


class ProviderRateLimitError(RuntimeError):
    def __init__(self, retry_after_s: int, reason: str):
        super().__init__(f"provider error (retry_after_s={retry_after_s}): {reason}")
        self.retry_after_s = int(retry_after_s)
        self.reason = str(reason)


_PROVIDER_ERROR_RE = re.compile(
    r"provider\.free-limit|FreeUsageLimitError|provider\.no-route|"
    r'"status"\s*:\s*429|hit your usage limit|usage limit reached|'
    r"rate_limit_exceeded|Too Many Requests|insufficient_quota",
    re.IGNORECASE,
)
_RETRY_AFTER_MS_RE = re.compile(r'"retryAfterMs"\s*:\s*(\d+)')


def _detect_provider_error(stdout_path: Path, stderr_path: Path) -> ProviderRateLimitError | None:
    chunks = []
    for path in (stdout_path, stderr_path):
        if path.is_file():
            with open(path, "rb") as fh:
                chunks.append(fh.read(262144).decode("utf-8", "replace"))
    combined = "\n".join(chunks)
    match = _PROVIDER_ERROR_RE.search(combined)
    if not match:
        return None
    rm = _RETRY_AFTER_MS_RE.search(combined)
    retry_after_s = math.ceil(int(rm.group(1)) / 1000) if rm else 3600
    return ProviderRateLimitError(
        retry_after_s=max(1, retry_after_s), reason=match.group(0).replace(" ", "")
    )


def _run_agent(
    command: list[str], workdir: Path, timeout_s: int, stdout_path: Path, stderr_path: Path
) -> dict:
    t0 = time.monotonic()
    env = {**os.environ, "PYTHONDONTWRITEBYTECODE": "1"}
    with open(stdout_path, "wb") as out_fh, open(stderr_path, "wb") as err_fh:
        proc = subprocess.Popen(
            command,
            cwd=str(workdir),
            stdout=out_fh,
            stderr=err_fh,
            env=env,
            start_new_session=True,
        )
        timed_out = False
        try:
            rc = proc.wait(timeout=timeout_s)
        except subprocess.TimeoutExpired:
            timed_out = True
            with contextlib.suppress(ProcessLookupError):
                os.killpg(proc.pid, signal.SIGKILL)
            rc = proc.wait()
    return {
        "exit_code": int(rc),
        "timed_out": timed_out,
        "elapsed_ms": round((time.monotonic() - t0) * 1000.0, 2),
    }


def run_single_trial(
    entry: dict,
    repo_info: dict,
    arm: str,
    seed: int,
    args,
    root: Path = ROOT,
) -> dict:
    cache_dir = Path(args.cache_dir).resolve()
    repo_cache = cache_dir / entry["repo"]
    commit = repo_info["commit"]
    sci_bin = str(Path(args.sci_bin).resolve())
    model_label = args.model_label or _infer_model_label(args.agent_cmd)

    trial_root = Path(tempfile.mkdtemp(prefix=f"oss_ab_{entry['id']}_{arm}_"))
    workdir = trial_root / "repo"
    eval_work = trial_root / "eval_work"
    proxy_log = trial_root / "proxy.jsonl"
    pid_file = trial_root / "proxy.pid"
    stdout_path = trial_root / "agent_stdout.log"
    stderr_path = trial_root / "agent_stderr.log"
    started_at = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())

    try:
        copy_repo_at_commit(repo_cache, commit, workdir)
        _exclude_paths(workdir, [*ARTIFACT_EXCLUDES, entry["test_rel"]])
        install_task_tests(_task_dir(entry, root), workdir, entry["test_rel"])
        if arm == "B":
            _commit_gate_policy(workdir)
            idx_cache = ensure_sci_index_cache(
                entry["repo"], repo_cache, commit, sci_bin, cache_dir
            )
            shutil.copytree(idx_cache, workdir / ".git" / "sci-v1")
            write_opencode_config(workdir, proxy_log, pid_file, sci_bin)
        prompt = build_prompt(entry, arm, root)
        argv = shlex.split(args.agent_cmd)
        if "{prompt}" in argv:
            argv = [prompt if tok == "{prompt}" else tok for tok in argv]
        else:
            argv.append(prompt)

        run_info = _run_agent(argv, workdir, int(args.trial_timeout), stdout_path, stderr_path)
        _cleanup_proxy(pid_file)
        if run_info["exit_code"] != 0:
            perr = _detect_provider_error(stdout_path, stderr_path)
            if perr is not None:
                raise perr

        usage = parse_opencode_usage(stdout_path)
        patch_text = _git_diff_head(workdir)
        proxy_summary = (
            _parse_proxy_log(proxy_log)
            if arm == "B"
            else {
                "type": "summary",
                "total_mcp_us": 0,
                "requests": 0,
                "find_called": False,
                "find_before_first_write": False,
                "check_diff_called": False,
                "check_diff_calls_count": 0,
                "check_diff_after_last_write": False,
                "any_check_diff_blocked": False,
                "any_check_diff_warned": False,
                "check_diff_blocked": False,
                "check_diff_verdicts": [],
                "self_repaired": False,
                "self_repaired_any_finding": False,
                "required_calls_ok": False,
            }
        )
        required_calls_ok = (
            True
            if arm == "A"
            else bool(
                proxy_summary.get("find_called")
                and proxy_summary.get("find_before_first_write")
                and proxy_summary.get("check_diff_called")
            )
        )

        # Evaluate captured diff on a fresh pristine checkout (tamper-proof!).
        oracle_eval_error = None
        eval_res = {
            "passed": False,
            "duplicates": 0,
            "reused": None,
            "regressions": 0,
            "clean_diff": False,
            "duplicate_detail": None,
            "cost_detail": None,
        }
        if patch_text.strip():
            try:
                copy_repo_at_commit(repo_cache, commit, eval_work)
                _exclude_paths(eval_work, [*ARTIFACT_EXCLUDES, entry["test_rel"]])
                patch_file = trial_root / "agent.patch"
                patch_file.write_text(patch_text, encoding="utf-8")
                apply_patch(eval_work, patch_file)
                eval_res = _evaluate_workspace(entry, eval_work, patch_text, root)
            except Exception as exc:
                oracle_eval_error = f"{type(exc).__name__}: {exc}"

        oracle_passed = bool(eval_res["passed"])
        duplicates = int(eval_res["duplicates"])
        regressions = int(eval_res["regressions"])
        oracle_clean = is_clean_diff(oracle_passed, duplicates, regressions)
        passed = bool(oracle_passed)
        clean_checks = 1 if (arm == "B" and oracle_clean) else 0
        blocked = bool(proxy_summary.get("check_diff_blocked")) if arm == "B" else False
        false_blocks = 1 if (clean_checks and blocked) else 0

        return {
            "schema": "agent-ab-oss-trial/1",
            "model": model_label,
            "task_id": entry["id"],
            "repo": entry["repo"],
            "domain": entry["domain"],
            "category": entry["category"],
            "seed": int(seed),
            "arm": arm,
            "started_at": started_at,
            "passed": passed,
            "oracle_passed": oracle_passed,
            "protocol_ok": required_calls_ok,
            "duplicates": duplicates,
            "reused": eval_res.get("reused"),
            "regressions": regressions,
            "oracle_clean": oracle_clean,
            "clean_checks": clean_checks,
            "false_blocks": false_blocks,
            "self_repaired": bool(proxy_summary.get("self_repaired")) if arm == "B" else False,
            "self_repaired_any_finding": (
                bool(proxy_summary.get("self_repaired_any_finding")) if arm == "B" else False
            ),
            "mcp_micros": int(proxy_summary.get("total_mcp_us", 0)) if arm == "B" else 0,
            "required_calls_ok": required_calls_ok,
            "proxy_summary": proxy_summary,
            "usage": usage,
            "cost_usd": usage["cost_usd"],
            "agent_exit_code": run_info["exit_code"],
            "timed_out": run_info["timed_out"],
            "agent_elapsed_ms": run_info["elapsed_ms"],
            "oracle_eval_error": oracle_eval_error,
            "duplicate_detail": eval_res.get("duplicate_detail"),
            "cost_detail": eval_res.get("cost_detail"),
            "patch_sha256": hashlib.sha256(patch_text.encode("utf-8")).hexdigest(),
            "patch": patch_text,
        }
    finally:
        _cleanup_proxy(pid_file)
        shutil.rmtree(trial_root, ignore_errors=True)


def _infer_model_label(agent_cmd: str) -> str:
    tokens = shlex.split(agent_cmd)
    if "-m" in tokens:
        idx = tokens.index("-m")
        if idx + 1 < len(tokens):
            return tokens[idx + 1]
    return "unknown"


def _load_checkpoint(path: Path) -> set[tuple[str, int, str]]:
    done: set[tuple[str, int, str]] = set()
    if not path.is_file():
        return done
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        if not line.strip():
            continue
        try:
            rec = json.loads(line)
        except json.JSONDecodeError:
            continue
        if {"task_id", "seed", "arm"} <= rec.keys():
            done.add((rec["task_id"], int(rec["seed"]), rec["arm"]))
    return done


def run_trials(args) -> int:
    root = Path(args.root).resolve()
    entries = load_manifest(root)
    entries_by_id = {e["id"]: e for e in entries}
    repos_lock = load_repos_lock(root)
    repos = [r.strip() for r in args.repos.split(",") if r.strip()] if args.repos else None
    cats = [c.strip() for c in args.categories.split(",") if c.strip()] if args.categories else None
    seeds = [int(s.strip()) for s in args.seeds.split(",") if s.strip()] if args.seeds else None
    schedule = build_schedule(
        entries, repos=repos, categories=cats, seeds=seeds, tasks_limit=args.tasks_limit
    )

    checkpoint = Path(args.checkpoint)
    checkpoint.parent.mkdir(parents=True, exist_ok=True)
    done = _load_checkpoint(checkpoint)
    pending = []
    for idx, t in enumerate(schedule):
        key = (t["task_id"], int(t["seed"]), t["arm"])
        if key in done:
            print(f"[run {idx + 1}/{len(schedule)}] skip {key}", flush=True)
            continue
        pending.append((idx, t, key))

    if pending:
        # Warm index cache once before spawning parallel workers.
        needed_repos = sorted({t["repo"] for _, t, _ in pending if t["arm"] == "B"})
        cache_dir = Path(args.cache_dir).resolve()
        for rname in needed_repos:
            print(f"[cache] indexing {rname} for Arm B...", flush=True)
            ensure_sci_index_cache(
                rname,
                cache_dir / rname,
                repos_lock[rname]["commit"],
                str(Path(args.sci_bin).resolve()),
                cache_dir,
            )

    write_lock = threading.Lock()
    stop_event = threading.Event()
    rate_errors: list[ProviderRateLimitError] = []

    def _exec(item):
        if stop_event.is_set():
            return None
        idx, t, key = item
        print(f"[run {idx + 1}/{len(schedule)}] {key}", flush=True)
        entry = entries_by_id[t["task_id"]]
        try:
            rec = run_single_trial(entry, repos_lock[t["repo"]], t["arm"], t["seed"], args, root)
        except ProviderRateLimitError as exc:
            with write_lock:
                rate_errors.append(exc)
            stop_event.set()
            return None
        with write_lock, open(checkpoint, "a", encoding="utf-8") as fh:
            fh.write(json.dumps(rec, sort_keys=True) + "\n")
            fh.flush()
            os.fsync(fh.fileno())
        print(
            f"  -> done {key} pass={rec['passed']} dup={rec['duplicates']} "
            f"reg={rec['regressions']} sr={rec['self_repaired']} "
            f"mcp={round(rec['mcp_micros'] / 1000, 1)}ms "
            f"cost=${rec['cost_usd']:.5f} {round(rec['agent_elapsed_ms'] / 1000, 1)}s",
            flush=True,
        )
        return rec

    workers = max(1, int(args.workers))
    if workers == 1:
        for item in pending:
            _exec(item)
            if stop_event.is_set():
                break
    else:
        with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
            futures = [pool.submit(_exec, item) for item in pending]
            for fut in concurrent.futures.as_completed(futures):
                fut.result()

    if rate_errors:
        max_retry = max(e.retry_after_s for e in rate_errors)
        print(f"RATE_LIMITED retry_after_s={max_retry} reason={rate_errors[0].reason}", flush=True)
        return 75
    return 0


def parse_args(argv=None):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--mode", choices=("prevalidate", "dry-run", "run"), required=True)
    p.add_argument("--root", default=str(ROOT))
    p.add_argument("--cache-dir", default=str(DEFAULT_CACHE_DIR))
    p.add_argument("--out", default=str(ROOT / "prevalidation_results.json"))
    p.add_argument("--checkpoint", default=str(ROOT / "trials.jsonl"))
    p.add_argument("--agent-cmd", default=DEFAULT_AGENT_CMD)
    p.add_argument("--model-label", default="")
    p.add_argument("--sci-bin", default=DEFAULT_SCI_BIN)
    p.add_argument("--repos", default="")
    p.add_argument("--categories", default="")
    p.add_argument("--seeds", default="")
    p.add_argument("--tasks-limit", type=int, default=None)
    p.add_argument("--trial-timeout", type=int, default=600)
    p.add_argument("--workers", type=int, default=1)
    p.add_argument("--skip-sci", action="store_true")
    args = p.parse_args(argv)
    if args.workers < 1:
        p.error("--workers must be >= 1")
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
