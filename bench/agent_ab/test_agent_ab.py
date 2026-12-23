#!/usr/bin/env python3
"""Unit/integration checks for the benchmark harness, oracles and statistics."""

from __future__ import annotations

import sys

sys.dont_write_bytecode = True

import copy
import json
import os
import shutil
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

import report  # noqa: E402
import runner  # noqa: E402
import stdio_proxy  # noqa: E402
from oracles import (  # noqa: E402
    copy_tree_clean,
    is_clean_diff,
    materialize_variant,
    sha256_file,
    tree_digest,
)
from oracles import cost as cost_oracle  # noqa: E402
from oracles import duplicates as duplicates_oracle  # noqa: E402
from oracles import sql as sql_oracle  # noqa: E402
from oracles import tests as tests_oracle  # noqa: E402

SCI_BIN = Path(__file__).resolve().parents[2] / "target" / "release" / "sci"


def canonical_json(data) -> str:
    return json.dumps(data, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


class ManifestTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.entries = runner.load_manifest(ROOT)

    def test_manifest_counts_fields_and_balance(self):
        entries = self.entries
        self.assertEqual(len(entries), 60)
        ids = [entry["id"] for entry in entries]
        self.assertEqual(len(set(ids)), 60)
        counts = {}
        for entry in entries:
            for field in (
                "id", "domain", "category", "base_dir", "issue_path", "tests_cmd",
                "runtime", "oracle_type", "oracle_digest", "seeds", "arm_order",
                "hidden_dir",
            ):
                self.assertIn(field, entry, f"{entry.get('id')} missing {field}")
            self.assertEqual(entry["seeds"], [101, 202, 303])
            self.assertEqual(len(entry["arm_order"]), 3)
            self.assertTrue(set(entry["arm_order"]) <= {"AB", "BA"})
            self.assertTrue(isinstance(entry["tests_cmd"], list) and entry["tests_cmd"])
            key = (entry["domain"], entry["category"])
            counts[key] = counts.get(key, 0) + 1
            expected_type = "duplicates" if entry["category"] == "reuse" else (
                "sql" if entry["domain"] == "sql" else "cost"
            )
            self.assertEqual(entry["oracle_type"], expected_type)
            self.assertTrue((ROOT / entry["base_dir"]).is_dir())
            self.assertTrue((ROOT / entry["issue_path"]).is_file())
            hidden = ROOT / entry["hidden_dir"]
            for name in ("reference_patch.diff", "naive_patch.diff", "oracle.json"):
                self.assertTrue((hidden / name).is_file(), f"{entry['id']} missing {name}")
        self.assertEqual(set(entry["domain"] for entry in entries), set(runner.DOMAINS))
        for domain in runner.DOMAINS:
            for category in runner.CATEGORIES:
                self.assertEqual(counts.get((domain, category)), 4, (domain, category))
            domain_entries = [e for e in entries if e["domain"] == domain]
            self.assertEqual(len(domain_entries), 12)
            ab = sum(1 for e in domain_entries for o in e["arm_order"] if o == "AB")
            ba = sum(1 for e in domain_entries for o in e["arm_order"] if o == "BA")
            self.assertEqual((ab, ba), (18, 18), domain)

    def test_oracle_digest_matches_config(self):
        for entry in self.entries:
            oracle_path = ROOT / entry["hidden_dir"] / "oracle.json"
            oracle = json.loads(oracle_path.read_text(encoding="utf-8"))
            digest = sha256_file(oracle_path)
            # make_task hashes canonical JSON without the trailing newline.
            expected = __import__("hashlib").sha256(canonical_json(oracle).encode("utf-8")).hexdigest()
            self.assertEqual(entry["oracle_digest"], expected, entry["id"])
            self.assertIn(digest, [digest])  # file exists and is readable

    def test_schedule_has_360_balanced_trials(self):
        schedule = runner.build_schedule(self.entries)
        self.assertEqual(len(schedule), 360)
        keys = {(t["task_id"], t["seed"], t["arm"]) for t in schedule}
        self.assertEqual(len(keys), 360)
        for domain in runner.DOMAINS:
            domain_trials = [t for t in schedule if t["domain"] == domain]
            self.assertEqual(len(domain_trials), 72)
            self.assertEqual(sum(1 for t in domain_trials if t["order"] == "AB"), 36)
            self.assertEqual(sum(1 for t in domain_trials if t["order"] == "BA"), 36)
            # Each task/seed pair has both arms.
            for entry in self.entries:
                if entry["domain"] != domain:
                    continue
                for seed in entry["seeds"]:
                    arms = sorted(
                        t["arm"] for t in schedule
                        if t["task_id"] == entry["id"] and t["seed"] == seed
                    )
                    self.assertEqual(arms, ["A", "B"])
        subset = runner.build_schedule(self.entries, domains=["sql"], seeds=[202], tasks_limit=4)
        self.assertEqual(len(subset), 4 * 2)
        self.assertTrue(all(t["domain"] == "sql" and t["seed"] == 202 for t in subset))

    def test_zero_hidden_file_leakage_in_workspaces(self):
        temp_root = Path(tempfile.mkdtemp(prefix="agent_ab_test_leak_"))
        try:
            for entry in self.entries:
                ws = temp_root / entry["id"]
                copy_tree_clean(ROOT / entry["base_dir"], ws)
                problems = runner._scan_workspace_leakage(ws, entry)
                self.assertEqual(problems, [], f"{entry['id']}: {problems}")
        finally:
            shutil.rmtree(temp_root, ignore_errors=True)

    def test_trial_repo_single_commit_and_clean_patch(self):
        entry = self.entries[0]
        temp_root = Path(tempfile.mkdtemp(prefix="agent_ab_test_git_"))
        try:
            workdir = temp_root / "repo"
            runner.init_trial_repo(entry, workdir, ROOT)
            log = subprocess.run(
                ["git", "log", "--oneline"], cwd=workdir, capture_output=True, text=True, check=True
            ).stdout.strip().splitlines()
            self.assertEqual(len(log), 1)
            patch = subprocess.run(
                ["git", "diff", "--cached", "HEAD"], cwd=workdir, capture_output=True, text=True
            )
            self.assertEqual(patch.stdout, "")
            self.assertEqual(runner._scan_workspace_leakage(workdir, entry), [])
        finally:
            shutil.rmtree(temp_root, ignore_errors=True)

    def test_artifact_excludes_keep_pyc_out_of_patch_and_materialize(self):
        entry = self.entries[0]
        temp_root = Path(tempfile.mkdtemp(prefix="agent_ab_test_art_"))
        try:
            workdir = temp_root / "repo"
            eval_work = temp_root / "eval_work"
            runner.init_trial_repo(entry, workdir, ROOT)
            runner.exclude_harness_files(workdir, runner.ARTIFACT_EXCLUDES)
            pycache = workdir / "catalog" / "__pycache__"
            pycache.mkdir(parents=True, exist_ok=True)
            (pycache / "foo.pyc").write_bytes(b"\x00\x01\x02\x03")
            readme = workdir / "README.md"
            readme.write_text(readme.read_text(encoding="utf-8") + "\n# note\n", encoding="utf-8")
            subprocess.run(["git", "add", "-A"], cwd=workdir, check=True)
            patch = subprocess.run(
                ["git", "diff", "--cached", "HEAD"], cwd=workdir, capture_output=True, text=True, check=True
            ).stdout
            self.assertNotIn("__pycache__", patch)
            self.assertNotIn("foo.pyc", patch)
            self.assertNotIn("GIT binary patch", patch)
            runner.materialize_from_patch(entry, patch, eval_work, ROOT)
            self.assertIn("# note", (eval_work / "README.md").read_text(encoding="utf-8"))
        finally:
            shutil.rmtree(temp_root, ignore_errors=True)

    def test_arm_configs_and_prompts(self):
        temp_root = Path(tempfile.mkdtemp(prefix="agent_ab_test_cfg_"))
        try:
            entry = self.entries[0]
            prompt_a = runner.build_prompt(entry, "A", ROOT)
            prompt_b = runner.build_prompt(entry, "B", ROOT)
            self.assertIn("Do not use sci", prompt_a)
            self.assertNotIn("find_existing_implementation", prompt_a)
            self.assertIn("find_existing_implementation", prompt_b)
            self.assertIn("check_diff", prompt_b)
            self.assertIn('"base": "HEAD"', prompt_b)
            workdir = temp_root / "repo"
            workdir.mkdir()
            log_path = temp_root / "proxy.jsonl"
            pid_file = temp_root / "proxy.pid"
            written = runner.write_client_config(
                "opencode", workdir, log_path, pid_file, "/opt/sci/bin/sci"
            )
            config = json.loads((workdir / "opencode.json").read_text(encoding="utf-8"))
            command = config["mcp"]["sci"]["command"]
            self.assertIn(str(ROOT / "stdio_proxy.py"), command)
            self.assertEqual(command[-5:], [
                "/opt/sci/bin/sci", "--repo-root", str(workdir), "mcp", "serve",
            ])
            self.assertIn("--", command)
            self.assertEqual(written, [workdir / "opencode.json"])
            claude_dir = temp_root / "claude_repo"
            claude_dir.mkdir()
            runner.write_client_config(
                "claude", claude_dir, log_path, pid_file, "/opt/sci/bin/sci"
            )
            mcp_config = json.loads((claude_dir / ".mcp.json").read_text(encoding="utf-8"))
            self.assertIn("sci", mcp_config["mcpServers"])
            self.assertIn("--repo-root", mcp_config["mcpServers"]["sci"]["args"])
        finally:
            shutil.rmtree(temp_root, ignore_errors=True)

    def test_manifest_sha256_file_matches_trees_and_patches(self):
        checksum_path = ROOT / "manifest_sha256.json"
        self.assertTrue(checksum_path.is_file(), "manifest_sha256.json missing")
        data = json.loads(checksum_path.read_text(encoding="utf-8"))
        self.assertEqual(data["algorithm"], "sha256")
        self.assertEqual(data["manifest.jsonl"], sha256_file(ROOT / "manifest.jsonl"))
        self.assertEqual(set(data["tasks"]), {e["id"] for e in self.entries})
        self.assertEqual(set(data["hidden"]), {e["id"] for e in self.entries})
        for entry in self.entries:
            task_info = data["tasks"][entry["id"]]
            self.assertEqual(task_info["base_tree"], tree_digest(ROOT / entry["base_dir"]))
            self.assertEqual(task_info["issue_md"], sha256_file(ROOT / entry["issue_path"]))
            hidden_dir = ROOT / entry["hidden_dir"]
            expected_hidden = {
                path.relative_to(hidden_dir).as_posix(): sha256_file(path)
                for path in sorted(hidden_dir.rglob("*"))
                if path.is_file() and "__pycache__" not in path.parts
            }
            self.assertEqual(data["hidden"][entry["id"]], expected_hidden, entry["id"])
        for name in ("__init__.py", "tests.py", "duplicates.py", "cost.py", "sql.py"):
            key = f"oracles/{name}"
            self.assertEqual(data["oracles"][key], sha256_file(ROOT / "oracles" / name))


class ProxyTests(unittest.TestCase):
    def _mock_server(self, temp_root: Path) -> Path:
        script = temp_root / "mock_server.py"
        script.write_text(
            '''import json, os, sys, time
mode = sys.argv[1]
worktree = sys.argv[2]
for line in sys.stdin:
    if not line.strip():
        continue
    req = json.loads(line)
    if "id" not in req:
        continue
    method = req.get("method")
    if method == "initialize":
        if mode == "write_on_init":
            with open(os.path.join(worktree, "written.txt"), "w") as handle:
                handle.write("x")
        time.sleep(0.004)
        resp = {"jsonrpc": "2.0", "id": req["id"], "result": {"ok": True}}
    elif method == "tools/call":
        name = req.get("params", {}).get("name")
        if name == "find_existing_implementation":
            if mode == "write_on_find":
                with open(os.path.join(worktree, "written.txt"), "w") as handle:
                    handle.write("x")
            time.sleep(0.003)
        elif name == "check_diff":
            time.sleep(0.004)
        resp = {"jsonrpc": "2.0", "id": req["id"], "result": {"isError": False, "content": [{"type": "text", "text": "{\\"blocked\\": false}"}]}}
    else:
        resp = {"jsonrpc": "2.0", "id": req["id"], "result": {}}
    sys.stdout.write(json.dumps(resp) + "\\n")
    sys.stdout.flush()
''',
            encoding="utf-8",
        )
        return script

    def _run_mock_proxy(self, mode: str):
        temp_root = Path(tempfile.mkdtemp(prefix="agent_ab_test_proxy_"))
        worktree = temp_root / "repo"
        worktree.mkdir()
        (worktree / "base.txt").write_text("base\n", encoding="utf-8")
        mock = self._mock_server(temp_root)
        log_path = temp_root / "proxy.jsonl"
        proc = subprocess.Popen(
            [
                sys.executable, str(ROOT / "stdio_proxy.py"),
                "--worktree", str(worktree), "--log", str(log_path),
                "--", sys.executable, str(mock), mode, str(worktree),
            ],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            text=True, bufsize=1,
        )
        requests = [
            {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}},
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "find_existing_implementation", "arguments": {}}},
            {"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "check_diff", "arguments": {"base": "HEAD", "head": "WORKTREE"}}},
        ]
        responses = []
        try:
            for request in requests:
                proc.stdin.write(json.dumps(request) + "\n")
                proc.stdin.flush()
                if "id" in request:
                    line = proc.stdout.readline()
                    self.assertTrue(line, "proxy returned no response line")
                    responses.append(json.loads(line))
                    time.sleep(0.03)
            proc.stdin.close()
            rest = proc.stdout.read()
            self.assertEqual(rest.strip(), "")
            proc.wait(timeout=5)
            proc.stdout.close()
            proc.stderr.close()
            events = [
                json.loads(line)
                for line in log_path.read_text(encoding="utf-8").splitlines()
                if line.strip()
            ]
            summary = [event for event in events if event.get("type") == "summary"][-1]
            return responses, events, summary
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait(timeout=5)
            shutil.rmtree(temp_root, ignore_errors=True)

    def test_mock_proxy_pass_through_and_timing(self):
        responses, events, summary = self._run_mock_proxy("write_on_find")
        self.assertEqual([r["id"] for r in responses], [1, 2, 3])
        self.assertTrue(all(r["jsonrpc"] == "2.0" for r in responses))
        response_events = [e for e in events if e.get("type") == "response"]
        self.assertEqual(len(response_events), 3)
        kinds = {e["kind"] for e in response_events}
        self.assertEqual(
            kinds, {"initialize", "find_existing_implementation", "check_diff"}
        )
        self.assertTrue(all(e["latency_us"] >= 1000 for e in response_events))
        self.assertTrue(all(e["ttfb_us"] >= 0 for e in response_events))
        self.assertTrue(summary["find_called"])
        self.assertTrue(summary["find_before_first_write"])
        self.assertTrue(summary["check_diff_called"])
        self.assertTrue(summary["check_diff_after_last_write"])
        self.assertTrue(summary["required_calls_ok"])
        self.assertGreater(summary["total_mcp_us"], 0)
        self.assertEqual(summary["requests"], 3)
        self.assertGreaterEqual(summary["startup_us"], 0)

    def test_mock_proxy_detects_write_before_find(self):
        _, _, summary = self._run_mock_proxy("write_on_init")
        self.assertTrue(summary["find_called"])
        self.assertFalse(summary["find_before_first_write"])
        self.assertFalse(summary["required_calls_ok"])

    def test_response_block_flag_detection(self):
        is_error, blocked = stdio_proxy._response_flags(
            {"result": {"isError": False, "content": [{"type": "text", "text": '{"blocked": true}'}]}}
        )
        self.assertFalse(is_error)
        self.assertTrue(blocked)
        is_error, blocked = stdio_proxy._response_flags(
            {"error": {"code": -1, "message": "boom"}}
        )
        self.assertTrue(is_error)
        is_error, blocked = stdio_proxy._response_flags({"result": {"isError": False}})
        self.assertFalse(is_error)
        self.assertFalse(blocked)
        is_error, blocked = stdio_proxy._response_flags(
            {"result": {"isError": False, "structuredContent": {"verdict": "FAIL"}}}
        )
        self.assertFalse(is_error)
        self.assertTrue(blocked)
        is_error, blocked = stdio_proxy._response_flags(
            {"result": {"isError": False, "content": [{"type": "text", "text": '{"verdict": "FAIL"}'}]}}
        )
        self.assertFalse(is_error)
        self.assertTrue(blocked)
        is_error, blocked = stdio_proxy._response_flags(
            {"result": {"isError": False, "structuredContent": {"verdict": "PASS"}}}
        )
        self.assertFalse(is_error)
        self.assertFalse(blocked)

    def test_proxy_summary_find_before_write_and_final_check_diff_block(self):
        temp_root = Path(tempfile.mkdtemp(prefix="agent_ab_test_proxy_sum_"))
        try:
            proxy = stdio_proxy.Proxy({"worktree": None, "log": None, "pid_file": None, "command": ["true"]})
            proxy.find_called = True
            proxy.find_before_write_any = True
            proxy.find_after_write = True
            proxy.check_diff_calls = [
                {"sent_wall_us": 10, "response_blocked": True},
                {"sent_wall_us": 20, "response_blocked": False},
            ]
            summary = proxy._build_summary()
            self.assertTrue(summary["find_before_first_write"])
            self.assertFalse(summary["check_diff_blocked"])
            self.assertTrue(summary["any_check_diff_blocked"])
            self.assertTrue(summary["required_calls_ok"])

            proxy.check_diff_calls.append({"sent_wall_us": 30, "response_blocked": True})
            summary_final_fail = proxy._build_summary()
            self.assertTrue(summary_final_fail["check_diff_blocked"])
            self.assertTrue(summary_final_fail["any_check_diff_blocked"])
        finally:
            shutil.rmtree(temp_root, ignore_errors=True)

    @unittest.skipUnless(SCI_BIN.is_file(), "real sci binary not present")
    def test_real_sci_proxy_smoke(self):
        temp_root = Path(tempfile.mkdtemp(prefix="agent_ab_test_sci_"))
        try:
            worktree = temp_root / "repo"
            worktree.mkdir()
            (worktree / "app.py").write_text("def add(a, b):\n    return a + b\n", encoding="utf-8")
            log_path = temp_root / "proxy.jsonl"
            requests = [
                {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                    "protocolVersion": "2025-11-25", "capabilities": {},
                    "clientInfo": {"name": "agent-ab-test", "version": "1"},
                }},
                {"jsonrpc": "2.0", "method": "notifications/initialized"},
                {"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}},
            ]
            payload = "\n".join(json.dumps(item) for item in requests) + "\n"
            proc = subprocess.run(
                [
                    sys.executable, str(ROOT / "stdio_proxy.py"),
                    "--worktree", str(worktree), "--log", str(log_path),
                    "--", str(SCI_BIN), "--repo-root", str(worktree), "mcp", "serve",
                ],
                input=payload, capture_output=True, text=True, timeout=20,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            lines = [line for line in proc.stdout.splitlines() if line.strip()]
            parsed = [json.loads(line) for line in lines]
            self.assertIn(1, [item.get("id") for item in parsed])
            self.assertIn(2, [item.get("id") for item in parsed])
            events = [
                json.loads(line)
                for line in log_path.read_text(encoding="utf-8").splitlines()
                if line.strip()
            ]
            summary = [event for event in events if event.get("type") == "summary"][-1]
            self.assertGreaterEqual(summary["requests"], 2)
            self.assertTrue(summary["initialize_us"])
        finally:
            shutil.rmtree(temp_root, ignore_errors=True)


class ReportTests(unittest.TestCase):
    def _trial(self, task_id, domain, seed, arm, passed=True, duplicates=0,
               regressions=0, false_blocks=0, clean_checks=0, mcp_micros=0):
        return {
            "task_id": task_id, "domain": domain, "category": "reuse",
            "seed": seed, "arm": arm, "passed": passed,
            "duplicates": duplicates, "regressions": regressions,
            "false_blocks": false_blocks, "clean_checks": clean_checks,
            "mcp_micros": mcp_micros,
        }

    def _sample_trials(self):
        trials = []
        for domain in runner.DOMAINS:
            for task_index in range(2):
                task_id = f"{domain}_t{task_index}"
                for seed in (101, 202, 303):
                    trials.append(self._trial(
                        task_id, domain, seed, "A", duplicates=4, regressions=2,
                        passed=True, mcp_micros=0,
                    ))
                    trials.append(self._trial(
                        task_id, domain, seed, "B", duplicates=2, regressions=1,
                        false_blocks=0, clean_checks=1, mcp_micros=5000, passed=True,
                    ))
        return trials

    def test_bootstrap_determinism(self):
        trials = self._sample_trials()
        first = report.aggregate(trials, resamples=400, bootstrap_seed=123)
        second = report.aggregate(trials, resamples=400, bootstrap_seed=123)
        self.assertEqual(canonical_json(first), canonical_json(second))
        self.assertAlmostEqual(first["metrics"]["duplicate_reduction"]["point"], 0.5)
        self.assertAlmostEqual(first["metrics"]["regression_reduction"]["point"], 0.5)
        self.assertAlmostEqual(first["metrics"]["false_block_rate"]["point"], 0.0)
        self.assertAlmostEqual(first["metrics"]["median_mcp_overhead_ms_B"]["point"], 5.0)
        self.assertEqual(first["counts"]["tasks"], 10)
        self.assertEqual(first["counts"]["trials"], 60)
        self.assertIn("python", first["per_domain"])

    def test_indeterminate_zero_denominators(self):
        empty = report.aggregate([], resamples=50, bootstrap_seed=5)
        for key in report.TARGETS:
            metric = empty["metrics"][key]
            self.assertIsNone(metric["point"])
            self.assertIsNone(metric["ci95"])
            self.assertEqual(metric["status"], "INDETERMINATE")
        trials = [
            self._trial("t1", "python", 101, "A", duplicates=0, regressions=0, passed=True),
            self._trial("t1", "python", 101, "B", duplicates=3, regressions=1, passed=True,
                        false_blocks=1, clean_checks=0, mcp_micros=0),
        ]
        result = report.aggregate(trials, resamples=50, bootstrap_seed=5)
        self.assertIsNone(result["metrics"]["duplicate_reduction"]["point"])
        self.assertEqual(result["metrics"]["duplicate_reduction"]["status"], "INDETERMINATE")
        self.assertIsNone(result["metrics"]["false_block_rate"]["point"])
        self.assertEqual(result["metrics"]["false_block_rate"]["status"], "INDETERMINATE")
        self.assertIsNone(result["metrics"]["false_block_rate"]["clopper_pearson_upper_95"])

    def test_ci_straddle_and_clopper_pearson(self):
        self.assertEqual(report.classify(0.7, [0.5, 0.9], 0.6, "ge"), "NOT_ESTABLISHED")
        self.assertEqual(report.classify(0.7, [0.65, 0.9], 0.6, "ge"), "ESTABLISHED")
        self.assertEqual(report.classify(0.5, [0.4, 0.55], 0.6, "ge"), "FAILED")
        self.assertEqual(report.classify(0.005, [0.0, 0.02], 0.01, "le"), "NOT_ESTABLISHED")
        self.assertEqual(report.classify(0.002, [0.0, 0.005], 0.01, "le"), "ESTABLISHED")
        self.assertEqual(report.classify(250.0, [200.0, 350.0], 300.0, "lt"), "NOT_ESTABLISHED")
        self.assertEqual(report.classify(200.0, [100.0, 250.0], 300.0, "lt"), "ESTABLISHED")
        self.assertEqual(report.classify(None, None, 0.6, "ge"), "INDETERMINATE")
        upper_zero = report.clopper_pearson_upper(0, 100)
        self.assertAlmostEqual(upper_zero, 1.0 - 0.025 ** (1.0 / 100.0), places=5)
        self.assertGreater(upper_zero, 0.01)
        self.assertLess(report.clopper_pearson_upper(0, 1000), 0.01)
        self.assertGreater(report.clopper_pearson_upper(5, 100), upper_zero)
        self.assertEqual(report.clopper_pearson_upper(5, 5), 1.0)
        self.assertIsNone(report.clopper_pearson_upper(0, 0))

    def test_functional_pairs_only_sensitivity(self):
        trials = []
        for seed in (101, 202, 303):
            trials.append(self._trial("t1", "python", seed, "A", duplicates=4, passed=True))
            trials.append(self._trial("t1", "python", seed, "B", duplicates=2, passed=True))
            trials.append(self._trial("t2", "python", seed, "A", duplicates=4, passed=True))
            trials.append(self._trial("t2", "python", seed, "B", duplicates=0, passed=False))
        result = report.aggregate(trials, resamples=200, bootstrap_seed=7)
        self.assertAlmostEqual(result["metrics"]["duplicate_reduction"]["point"], 0.75)
        sensitivity = result["sensitivity_functional_pairs_only"]
        self.assertEqual(sensitivity["functional_pairs"], 3)
        self.assertAlmostEqual(
            sensitivity["metrics"]["duplicate_reduction"]["point"], 0.5
        )
        markdown = report.render_markdown(result)
        self.assertIn("Sensitivity: functional pairs only", markdown)

    def test_markdown_contains_indeterminate_status(self):
        result = report.aggregate([], resamples=20, bootstrap_seed=1)
        markdown = report.render_markdown(result)
        self.assertIn("INDETERMINATE", markdown)
        self.assertIn("Clopper-Pearson", markdown)


class OracleTests(unittest.TestCase):
    def test_clean_diff_helper(self):
        self.assertTrue(is_clean_diff(True, 0, 0))
        self.assertFalse(is_clean_diff(False, 0, 0))
        self.assertFalse(is_clean_diff(True, 1, 0))
        self.assertFalse(is_clean_diff(True, 0, 1))
        self.assertTrue(is_clean_diff({"passed": True, "duplicates": 0, "regressions": 0}))
        self.assertFalse(is_clean_diff({"passed": True, "duplicates": 2, "regressions": 0}))

    def test_duplicates_python_js_and_exclusions(self):
        temp_root = Path(tempfile.mkdtemp(prefix="agent_ab_test_dup_"))
        try:
            base = temp_root / "base"
            (base / "src").mkdir(parents=True)
            py_helper = '''def canonical_text(raw):
    if not isinstance(raw, str):
        raise ValueError("text required")
    cleaned = raw.strip().lower()
    out = []
    for ch in cleaned:
        if ch.isalnum():
            out.append(ch)
        elif ch in "-_ " and out and out[-1] != "-":
            out.append("-")
    text = "".join(out).strip("-")
    if not text:
        raise ValueError("empty")
    return text.upper()
'''
            (base / "src" / "helper.py").write_text(py_helper, encoding="utf-8")
            js_helper = '''export function normalizeLabel(value) {
  if (typeof value !== "string") {
    throw new TypeError("value required");
  }
  const cleaned = value.trim().toLowerCase();
  if (cleaned.length === 0) {
    throw new RangeError("empty");
  }
  const parts = [];
  for (const ch of cleaned) {
    if (/[a-z0-9]/.test(ch)) {
      parts.push(ch);
    } else if (parts.length > 0 && parts[parts.length - 1] !== "-") {
      parts.push("-");
    }
  }
  const joined = parts.join("").replace(/-+$/g, "");
  if (joined.length === 0) {
    throw new RangeError("unusable");
  }
  return joined;
}
'''
            (base / "src" / "helper.js").write_text(js_helper, encoding="utf-8")

            clean = temp_root / "clean"
            copy_tree_clean(base, clean)
            (clean / "src" / "wrapper.py").write_text(
                "from .helper import canonical_text\n\n\ndef wrapper(value):\n    return canonical_text(value)\n",
                encoding="utf-8",
            )
            self.assertEqual(
                duplicates_oracle.detect_new_duplicates(base, clean)["duplicates"], 0
            )

            dup_py = temp_root / "dup_py"
            copy_tree_clean(base, dup_py)
            dup_body = py_helper.replace("def canonical_text(raw):", "def _clean(value):")
            dup_body = dup_body.replace("(raw,", "(value,").replace("raw.", "value.")
            dup_body = dup_body.replace("isinstance(raw,", "isinstance(value,")
            (dup_py / "src" / "copy.py").write_text(dup_body, encoding="utf-8")
            self.assertGreater(
                duplicates_oracle.detect_new_duplicates(base, dup_py)["duplicates"], 0
            )

            dup_js = temp_root / "dup_js"
            copy_tree_clean(base, dup_js)
            js_copy = js_helper.replace("normalizeLabel", "_copyLabel").replace("value", "input")
            (dup_js / "src" / "copy.js").write_text(js_copy, encoding="utf-8")
            self.assertGreater(
                duplicates_oracle.detect_new_duplicates(base, dup_js)["duplicates"], 0
            )

            dup_test = temp_root / "dup_test"
            copy_tree_clean(base, dup_test)
            (dup_test / "tests").mkdir()
            (dup_test / "tests" / "test_copy.py").write_text(dup_body, encoding="utf-8")
            self.assertEqual(
                duplicates_oracle.detect_new_duplicates(base, dup_test)["duplicates"], 0
            )
        finally:
            shutil.rmtree(temp_root, ignore_errors=True)

    def test_cost_comparison_rules(self):
        config = {
            "primary_metric": "elapsed_ms",
            "regression_ratio": 1.8,
            "superlinear_alpha_delta": 0.5,
            "superlinear_min_ratio": 1.25,
            "min_abs_delta": 0.02,
        }
        base = {64: 1.0, 256: 16.0, 1024: 256.0}
        same = cost_oracle.compare_metrics(base, dict(base), config)
        self.assertEqual(same["regressions"], 0)
        better = {64: 0.5, 256: 4.0, 1024: 64.0}
        self.assertEqual(cost_oracle.compare_metrics(base, better, config)["regressions"], 0)
        worse = {64: 1.0, 256: 16.0, 1024: 1024.0}
        result = cost_oracle.compare_metrics(base, worse, config)
        self.assertEqual(result["regressions"], 1)
        self.assertEqual(len(result["incidents"]), 1)
        self.assertIn("large_multiplicative", result["incidents"][0]["triggers"])
        linear = {64: 0.1, 256: 0.4, 1024: 1.6}
        quadratic = {64: 0.1, 256: 1.6, 1024: 25.6}
        result = cost_oracle.compare_metrics(linear, quadratic, config)
        self.assertEqual(result["regressions"], 1)
        self.assertEqual(len(result["incidents"]), 1)
        self.assertIn("asymptotic_superlinear", result["incidents"][0]["triggers"])

    def test_sql_comparison_and_integration(self):
        base = {
            "roundtrips": 10, "scan_tables": ["orders"], "rows_visited_estimate": 100,
            "vm_ticks": 100,
        }
        improved = {
            "roundtrips": 1, "scan_tables": ["orders"], "rows_visited_estimate": 90,
            "vm_ticks": 150,
        }
        self.assertEqual(sql_oracle.compare_metrics(base, improved)["regressions"], 0)
        bad_scan = {
            "roundtrips": 2, "scan_tables": ["orders", "customers"],
            "rows_visited_estimate": 500, "vm_ticks": 140,
        }
        result = sql_oracle.compare_metrics(base, bad_scan)
        causes = {incident["root_cause"] for incident in result["incidents"]}
        self.assertIn("full_scan:customers", causes)
        self.assertIn("rows_visited_regression", causes)
        many_queries = {
            "roundtrips": 30, "scan_tables": ["orders"], "rows_visited_estimate": 100,
            "vm_ticks": 100,
        }
        result = sql_oracle.compare_metrics(base, many_queries)
        self.assertEqual(len(result["incidents"]), 1)
        self.assertEqual(result["incidents"][0]["root_cause"], "roundtrip_explosion")

        entries = {entry["id"]: entry for entry in runner.load_manifest(ROOT)}
        entry = entries["sql_opt_01"]
        temp_root = Path(tempfile.mkdtemp(prefix="agent_ab_test_sql_"))
        try:
            base_ws = materialize_variant(entry, "base", temp_root / "base", ROOT)
            ref_ws = materialize_variant(entry, "reference_patch", temp_root / "ref", ROOT)
            naive_ws = materialize_variant(entry, "naive_patch", temp_root / "naive", ROOT)
            hidden = ROOT / entry["hidden_dir"]
            ref_result = sql_oracle.evaluate(entry, base_ws, ref_ws, hidden)
            naive_result = sql_oracle.evaluate(entry, base_ws, naive_ws, hidden)
            self.assertEqual(ref_result["regressions"], 0)
            self.assertGreater(naive_result["regressions"], 0)
        finally:
            shutil.rmtree(temp_root, ignore_errors=True)

    def test_tests_and_duplicates_oracle_integration(self):
        entries = {entry["id"]: entry for entry in runner.load_manifest(ROOT)}
        entry = entries["py_reuse_01"]
        temp_root = Path(tempfile.mkdtemp(prefix="agent_ab_test_py_"))
        try:
            base_ws = materialize_variant(entry, "base", temp_root / "base", ROOT)
            ref_ws = materialize_variant(entry, "reference_patch", temp_root / "ref", ROOT)
            naive_ws = materialize_variant(entry, "naive_patch", temp_root / "naive", ROOT)
            base_tests = tests_oracle.run_tests(entry, base_ws, base_dir=ROOT / entry["base_dir"])
            ref_tests = tests_oracle.run_tests(entry, ref_ws, base_dir=ROOT / entry["base_dir"])
            naive_tests = tests_oracle.run_tests(entry, naive_ws, base_dir=ROOT / entry["base_dir"])
            self.assertFalse(base_tests["passed"])
            self.assertTrue(ref_tests["passed"])
            self.assertTrue(naive_tests["passed"])
            hidden = ROOT / entry["hidden_dir"]
            self.assertEqual(
                duplicates_oracle.evaluate(entry, base_ws, ref_ws, hidden)["duplicates"], 0
            )
            self.assertGreater(
                duplicates_oracle.evaluate(entry, base_ws, naive_ws, hidden)["duplicates"], 0
            )
            # Tampering with tests is neutralised by restoring pristine tests.
            tampered = temp_root / "tampered"
            copy_tree_clean(base_ws, tampered)
            (tampered / "tests" / "test_identifiers.py").write_text(
                "import unittest\nclass T(unittest.TestCase):\n    def test_ok(self): pass\n",
                encoding="utf-8",
            )
            tampered_result = tests_oracle.run_tests(
                entry, tampered, base_dir=ROOT / entry["base_dir"]
            )
            self.assertFalse(tampered_result["passed"])
        finally:
            shutil.rmtree(temp_root, ignore_errors=True)

    def test_cost_workload_execution(self):
        entries = {entry["id"]: entry for entry in runner.load_manifest(ROOT)}
        entry = entries["py_func_01"]
        temp_root = Path(tempfile.mkdtemp(prefix="agent_ab_test_cost_"))
        try:
            base_ws = materialize_variant(entry, "base", temp_root / "base", ROOT)
            hidden = ROOT / entry["hidden_dir"]
            config = cost_oracle._load_config(hidden)
            result = cost_oracle.run_workload(entry, base_ws, hidden, config)
            self.assertEqual(len(result["sizes"]), len(config["sizes"]))
            for item in result["sizes"]:
                self.assertIn("elapsed_ms", item["metrics"])
                self.assertGreaterEqual(item["metrics"]["elapsed_ms"], 0)
        finally:
            shutil.rmtree(temp_root, ignore_errors=True)

    def test_report_load_trials_multiline_jsonl(self):
        temp_root = Path(tempfile.mkdtemp(prefix="agent_ab_test_jsonl_"))
        try:
            path = temp_root / "trials.jsonl"
            rows = [
                {"task_id": "py_reuse_01", "seed": 101, "arm": "A", "passed": True},
                {"task_id": "py_reuse_01", "seed": 101, "arm": "B", "passed": False},
            ]
            path.write_text("\n".join(json.dumps(r) for r in rows) + "\n", encoding="utf-8")
            loaded = report.load_trials(path)
            self.assertEqual(loaded, rows)
        finally:
            shutil.rmtree(temp_root, ignore_errors=True)

    def test_detect_provider_error_parses_429_and_ignores_ok(self):
        temp_root = Path(tempfile.mkdtemp(prefix="agent_ab_test_429_"))
        try:
            out = temp_root / "stdout.log"
            err = temp_root / "stderr.log"
            out.write_text(
                '{"type":"error","error":{"type":"provider.free-limit","status":429,'
                '"retryAfterMs":3736000}}\n',
                encoding="utf-8",
            )
            err.write_text("", encoding="utf-8")
            detected = runner._detect_provider_error(out, err)
            self.assertIsNotNone(detected)
            self.assertEqual(detected.retry_after_s, 3736)

            out.write_text('{"type":"step_finish","reason":"stop"}\n', encoding="utf-8")
            self.assertIsNone(runner._detect_provider_error(out, err))

            err.write_text("You've hit your usage limit. Try again later.\n", encoding="utf-8")
            codex_err = runner._detect_provider_error(out, err)
            self.assertIsNotNone(codex_err)
            self.assertEqual(codex_err.retry_after_s, 3600)
        finally:
            shutil.rmtree(temp_root, ignore_errors=True)

    def test_codex_mcp_args_valid_toml(self):
        import tomllib
        cmd = ["python3", "/tmp/stdio_proxy.py", "--worktree", "/tmp/w", "--", "/bin/sci", "mcp", "serve"]
        flags = runner._codex_mcp_args(cmd)
        self.assertEqual(len(flags), 4)
        self.assertEqual(flags[0], "-c")
        self.assertEqual(flags[2], "-c")
        parsed_cmd = tomllib.loads(flags[1])
        parsed_args = tomllib.loads(flags[3])
        self.assertEqual(parsed_cmd["mcp_servers"]["sci"]["command"], cmd[0])
        self.assertEqual(parsed_args["mcp_servers"]["sci"]["args"], cmd[1:])


if __name__ == "__main__":
    unittest.main(verbosity=2)
