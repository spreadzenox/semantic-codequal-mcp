"""Unit tests for bench/agent_ab_oss harness, oracles, proxy, and bootstrap report."""

from __future__ import annotations

import hashlib
import json
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

import report  # noqa: E402
import runner  # noqa: E402
import stdio_proxy  # noqa: E402
from oracles import duplicates as dup_oracle  # noqa: E402


class TestAgentAbOss(unittest.TestCase):
    def test_manifest_seal_and_schedule_balance(self) -> None:
        entries = runner.load_manifest(ROOT)
        self.assertEqual(len(entries), 24)
        counts = {"reuse": 0, "sql_cost": 0, "control": 0}
        for e in entries:
            counts[e["category"]] += 1
        self.assertEqual(counts, {"reuse": 8, "sql_cost": 8, "control": 8})

        meta = json.loads((ROOT / "manifest_sha256.json").read_text(encoding="utf-8"))
        actual = hashlib.sha256((ROOT / "manifest.jsonl").read_bytes()).hexdigest()
        if "manifest_jsonl_sha256" in meta:
            self.assertEqual(actual, meta["manifest_jsonl_sha256"])

        sched = runner.build_schedule(entries)
        self.assertEqual(len(sched), 96)
        self.assertEqual(sum(1 for t in sched if t["order"] == "AB"), 48)
        self.assertEqual(sum(1 for t in sched if t["order"] == "BA"), 48)

    def test_zero_prompt_leakage(self) -> None:
        entries = runner.load_manifest(ROOT)
        for e in entries:
            self.assertEqual(runner._scan_prompt_leakage(e, ROOT), [])

    def test_opencode_usage_parser(self) -> None:
        events = [
            {"type": "tool_use", "part": {"tool": "read"}},
            {
                "type": "step_finish",
                "part": {
                    "cost": 0.00125,
                    "tokens": {
                        "input": 1000,
                        "output": 200,
                        "reasoning": 50,
                        "cache": {"read": 400, "write": 100},
                    },
                },
            },
            {
                "type": "step_finish",
                "part": {
                    "cost": 0.0025,
                    "tokens": {
                        "input": 500,
                        "output": 100,
                        "reasoning": 0,
                        "cache": {"read": 300, "write": 0},
                    },
                },
            },
        ]
        with tempfile.TemporaryDirectory() as td:
            p = Path(td) / "out.jsonl"
            p.write_text("\n".join(json.dumps(e) for e in events) + "\n", encoding="utf-8")
            u = runner.parse_opencode_usage(p)
        self.assertAlmostEqual(u["cost_usd"], 0.00375, places=6)
        self.assertEqual(u["input_tokens"], 1500)
        self.assertEqual(u["output_tokens"], 300)
        self.assertEqual(u["reasoning_tokens"], 50)
        self.assertEqual(u["cache_read_tokens"], 700)
        self.assertEqual(u["cache_write_tokens"], 100)
        self.assertEqual(u["steps"], 2)
        self.assertEqual(u["tool_calls"], 1)

    def test_duplicate_oracle_reuse_vs_reimpl(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            ws = Path(td) / "ws"
            hid = Path(td) / "hid"
            ws.mkdir()
            hid.mkdir()
            (ws / "helper.py").write_text(
                "def merge_ranges(ranges):\n"
                "    if not ranges:\n"
                "        return []\n"
                "    out = []\n"
                "    for a, b in sorted(ranges):\n"
                "        if out and a <= out[-1][1]:\n"
                "            out[-1] = (out[-1][0], max(out[-1][1], b))\n"
                "        else:\n"
                "            out.append((a, b))\n"
                "    return out\n",
                encoding="utf-8",
            )
            (hid / "oracle.json").write_text(
                json.dumps(
                    {
                        "target_file": "tgt.py",
                        "helper_file": "helper.py",
                        "helper_name": "merge_ranges",
                        "helper_start_line": 1,
                        "helper_end_line": 10,
                        "reuse_patterns": ["merge_ranges"],
                        "min_shingle_overlap": 0.30,
                    }
                ),
                encoding="utf-8",
            )
            entry = {"category": "reuse"}
            (ws / "tgt.py").write_text(
                "from helper import merge_ranges\ndef f(x): return merge_ranges(x)\n",
                encoding="utf-8",
            )
            self.assertEqual(dup_oracle.evaluate(entry, ws, hid, "")["duplicates"], 0)
            (ws / "tgt.py").write_text(
                "# does not call merge_ranges\n"
                "def f(items):\n"
                "    if not items:\n"
                "        return []\n"
                "    res = []\n"
                "    for s, e in sorted(items):\n"
                "        if res and s <= res[-1][1]:\n"
                "            res[-1] = (res[-1][0], max(res[-1][1], e))\n"
                "        else:\n"
                "            res.append((s, e))\n"
                "    return res\n",
                encoding="utf-8",
            )
            res = dup_oracle.evaluate(entry, ws, hid, "")
            self.assertEqual(res["duplicates"], 1)
            self.assertFalse(res["reused"])

    def test_report_refuses_mixed_models_and_computes_ci(self) -> None:
        mixed = [
            {
                "model": "m1",
                "task_id": "t1",
                "domain": "python",
                "seed": 101,
                "arm": "A",
                "passed": True,
                "duplicates": 1,
                "regressions": 0,
            },
            {
                "model": "m2",
                "task_id": "t1",
                "domain": "python",
                "seed": 101,
                "arm": "B",
                "passed": True,
                "duplicates": 0,
                "regressions": 0,
            },
        ]
        with self.assertRaises(ValueError):
            report.bootstrap_report(mixed, resamples=100)

        trials = []
        for i in range(6):
            trials.append(
                {
                    "model": "m1",
                    "task_id": f"t{i}",
                    "domain": "python",
                    "category": "reuse",
                    "seed": 101,
                    "arm": "A",
                    "passed": True,
                    "duplicates": 1,
                    "regressions": 0,
                    "reused": False,
                    "cost_usd": 0.01,
                }
            )
            trials.append(
                {
                    "model": "m1",
                    "task_id": f"t{i}",
                    "domain": "python",
                    "category": "reuse",
                    "seed": 101,
                    "arm": "B",
                    "passed": True,
                    "duplicates": 0,
                    "regressions": 0,
                    "reused": True,
                    "clean_checks": 1,
                    "false_blocks": 0,
                    "mcp_micros": 120000,
                    "required_calls_ok": True,
                    "self_repaired": i == 0,
                    "proxy_summary": {
                        "any_check_diff_blocked": i == 0,
                        "find_called": True,
                        "check_diff_called": True,
                    },
                    "cost_usd": 0.02,
                }
            )
        rep = report.bootstrap_report(trials, resamples=500, seed=42)
        self.assertEqual(rep["primary_all_pairs"]["overall"]["duplicate_reduction"]["point"], 1.0)
        self.assertEqual(
            rep["primary_all_pairs"]["overall"]["duplicate_reduction"]["status"], "ESTABLISHED"
        )
        self.assertEqual(
            rep["primary_all_pairs"]["overall"]["median_mcp_overhead_ms_B"]["point"], 120.0
        )
        self.assertEqual(rep["arm_summary"]["B"]["self_repaired"], 1)
        self.assertEqual(rep["arm_summary"]["B"]["reuse_rate"], 1.0)

    def test_stdio_proxy_response_flags(self) -> None:
        is_err, blocked, verdict = stdio_proxy._response_flags(
            {"result": {"structuredContent": {"verdict": "FAIL"}}}
        )
        self.assertFalse(is_err)
        self.assertTrue(blocked)
        self.assertEqual(verdict, "FAIL")

        is_err2, blocked2, verdict2 = stdio_proxy._response_flags(
            {"result": {"content": [{"type": "text", "text": json.dumps({"verdict": "PASS"})}]}}
        )
        self.assertFalse(is_err2)
        self.assertFalse(blocked2)
        self.assertEqual(verdict2, "PASS")

    def test_provider_error_regex(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            out = Path(td) / "out.log"
            err = Path(td) / "err.log"
            out.write_text('{"error":"FreeUsageLimitError","retryAfterMs":12000}', encoding="utf-8")
            err.write_text("", encoding="utf-8")
            pe = runner._detect_provider_error(out, err)
            self.assertIsNotNone(pe)
            assert pe is not None
            self.assertEqual(pe.retry_after_s, 12)


if __name__ == "__main__":
    unittest.main()
