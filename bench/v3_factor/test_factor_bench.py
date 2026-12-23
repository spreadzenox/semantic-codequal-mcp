import ast
import copy
import hashlib
import json
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import build_factor_bench as build
import eval_factor


def perfect_predictions(candidates, negative_diffs, positive_diffs,
                        warm_ms=4.0, cand_ms=1.0):
    preds = {}
    for rec in candidates:
        preds[rec["id"]] = {
            "id": rec["id"],
            "predicted": rec["expected_factorizable"],
            "latency_ms": cand_ms,
        }
    for rec in negative_diffs:
        preds[rec["id"]] = {
            "id": rec["id"],
            "blocked": False,
            "latency_ms": warm_ms,
            "mode": "warm",
            "timed_out": False,
        }
    for rec in positive_diffs:
        preds[rec["id"]] = {
            "id": rec["id"],
            "blocked": True,
            "latency_ms": warm_ms + 1.0,
            "mode": "warm",
            "timed_out": False,
        }
    return preds


class TestFactorCorpus(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.seal = eval_factor.verify_seal(HERE)
        cls.candidates, cls.negatives, cls.positives = eval_factor.load_corpus(HERE)

    def test_counts_and_categories(self):
        self.assertGreaterEqual(len(self.candidates), 320)
        self.assertEqual(len({r["id"] for r in self.candidates}), len(self.candidates))
        self.assertEqual(len(self.negatives), 1000)
        self.assertGreaterEqual(len(self.positives), 100)
        self.assertEqual(len(self.positives), 120)
        expected_categories = {
            "factorizable_single", "factorizable_tuple_output",
            "near_miss_lines", "near_miss_branches", "excluded_path",
            "impure_mutation", "impure_aliasing", "impure_opaque",
            "impure_nonlocal_global", "multi_output_return_trap",
        }
        self.assertEqual({r["category"] for r in self.candidates}, expected_categories)
        self.assertGreaterEqual(sum(r["expected_factorizable"] for r in self.candidates), 100)
        self.assertEqual(len(self.negatives), 1000)
        self.assertEqual(len({r["id"] for r in self.negatives}), 1000)
        self.assertEqual(len({r["id"] for r in self.positives}), len(self.positives))
        self.assertEqual({r["kind"] for r in self.negatives}, {"negative"})
        self.assertEqual({r["kind"] for r in self.positives}, {"positive"})
        self.assertTrue(all(r["expected_blocked"] is False for r in self.negatives))
        self.assertTrue(all(r["expected_blocked"] is True for r in self.positives))
        self.assertEqual(
            {r["positive_kind"] for r in self.positives},
            {"add_clone_same_file", "two_new_clones_in_one_diff", "modify_function_to_clone"},
        )
        self.assertEqual(
            {r["category"] for r in self.negatives},
            {"comment_docstring_edit", "whitespace_formatting", "rename_local_single",
             "small_helper_below_threshold", "bug_fix_operator", "excluded_path_clone",
             "test_file_small_change", "imports_only", "delete_dead_code",
             "threshold_boundary_near_miss"},
        )
        # Seal metadata matches the actual loaded corpus.
        self.assertEqual(self.seal["counts"]["candidates"], len(self.candidates))
        self.assertEqual(self.seal["counts"]["negative_diffs"], 1000)
        self.assertEqual(self.seal["counts"]["positive_diffs"], len(self.positives))
        self.assertEqual(self.seal["schema"], build.SCHEMA)

    def test_candidate_features_and_labels(self):
        for rec in self.candidates:
            lf = build.count_features(rec["left_source"])
            rf = build.count_features(rec["right_source"])
            self.assertEqual(lf, rec["left_features"], rec["id"])
            self.assertEqual(rf, rec["right_features"], rec["id"])
            self.assertEqual(rec["left_logic_lines"], lf["logic_lines"])
            self.assertEqual(rec["left_branches"], lf["branches"])
            self.assertEqual(rec["right_logic_lines"], rf["logic_lines"])
            self.assertEqual(rec["right_branches"], rf["branches"])
            self.assertEqual(
                rec["expected_verdict"],
                "factorizable" if rec["expected_factorizable"] else "not_factorizable",
            )
            ast.parse(rec["left_source"])
            ast.parse(rec["right_source"])
            if rec["expected_factorizable"]:
                self.assertGreaterEqual(lf["logic_lines"], 8, rec["id"])
                self.assertGreaterEqual(lf["branches"], 6, rec["id"])
                self.assertGreaterEqual(rf["logic_lines"], 8, rec["id"])
                self.assertGreaterEqual(rf["branches"], 6, rec["id"])
                # Factorizable pair bodies are textually identical (function
                # names differ only on the def line).
                self.assertEqual(rec["left_source"].split("\n", 1)[1],
                                 rec["right_source"].split("\n", 1)[1])
                self.assertNotIn("opaque_hook", rec["left_source"])
                self.assertNotIn("global ", rec["left_source"])
            if rec["category"] == "near_miss_lines":
                self.assertLess(lf["logic_lines"], 8)
                self.assertLess(rf["logic_lines"], 8)
                self.assertGreaterEqual(lf["branches"], 6)
            if rec["category"] == "near_miss_branches":
                self.assertGreaterEqual(lf["logic_lines"], 8)
                self.assertLess(lf["branches"], 6)
                self.assertLess(rf["branches"], 6)
            if rec["category"] == "excluded_path":
                joined = rec["left_path"] + " " + rec["right_path"]
                self.assertTrue(any(tok + "/" in joined for tok in build.EXCLUDED_TOKENS))
            if rec["category"].startswith("impure_") or rec["category"] == "multi_output_return_trap":
                self.assertIsNotNone(rec["trap_kind"])
            if rec["category"] == "factorizable_tuple_output":
                self.assertTrue(rec["tuple_output"])
        # Structural traps really contain mutation/alias/opaque/global.
        by_cat = {}
        for rec in self.candidates:
            by_cat.setdefault(rec["category"], []).append(rec)
        for rec in by_cat["impure_mutation"]:
            self.assertIn(".append(", rec["left_source"])
        for rec in by_cat["impure_aliasing"]:
            self.assertIn("alias = shared", rec["left_source"])
            self.assertIn("alias[0] = ", rec["left_source"])
        for rec in by_cat["impure_opaque"]:
            self.assertIn("opaque_hook(", rec["left_source"])
        for rec in by_cat["impure_nonlocal_global"]:
            self.assertIn("global ", rec["left_source"])
        for rec in by_cat["multi_output_return_trap"]:
            self.assertGreaterEqual(rec["left_source"].count("return "), 2)

    def test_excluded_path_coverage(self):
        self.assertEqual(
            build.EXCLUDED_TOKENS,
            ("examples", "samples", "demos", "fixtures", "migrations", "vendor", "generated"),
        )
        excluded = [r for r in self.candidates if r["category"] == "excluded_path"]
        self.assertGreaterEqual(len(excluded), 49)
        for token in build.EXCLUDED_TOKENS:
            needle = token + "/"
            self.assertTrue(any(needle in (r["left_path"] + " " + r["right_path"])
                                for r in excluded), token)
            self.assertTrue(any(needle in r["left_path"] for r in excluded), token)
            self.assertTrue(any(needle in r["right_path"] for r in excluded), token)
        # Excluded negative diffs cover every excluded token too.
        neg_excl = [r for r in self.negatives if r["category"] == "excluded_path_clone"]
        for token in build.EXCLUDED_TOKENS:
            self.assertTrue(any(token + "/" in r["path"] for r in neg_excl), token)

    def test_diffs_are_clean_and_positive_diffs_introduce_clones(self):
        for rec in self.negatives + self.positives:
            ast.parse(rec["before_source"])
            ast.parse(rec["after_source"])
            self.assertNotEqual(rec["before_source"], rec["after_source"])
            self.assertIn("--- a/", rec["diff"])
            self.assertIn("+++ b/", rec["diff"])
            self.assertIn("@@", rec["diff"])
            self.assertEqual(hashlib.sha256(rec["before_source"].encode()).hexdigest(),
                             rec["before_sha256"])
            self.assertEqual(hashlib.sha256(rec["after_source"].encode()).hexdigest(),
                             rec["after_sha256"])

        def body_dumps(source):
            tree = ast.parse(source)
            out = []
            for node in tree.body:
                if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
                    out.append(ast.dump(ast.Module(body=node.body, type_ignores=[]),
                                        include_attributes=False))
            return out

        for rec in self.positives:
            before_bodies = body_dumps(rec["before_source"])
            after_bodies = body_dumps(rec["after_source"])
            self.assertEqual(len(after_bodies), len(set(after_bodies)) + 1, rec["id"])
            self.assertEqual(len(before_bodies), len(set(before_bodies)), rec["id"])

        # Specific clean-negative boundary checks.
        for rec in self.negatives:
            if rec["category"] == "threshold_boundary_near_miss":
                tree = ast.parse(rec["after_source"])
                funcs = [n for n in tree.body if isinstance(n, ast.FunctionDef)]
                self.assertEqual(len(funcs), 2)
                for fn in funcs:
                    src = ast.get_source_segment(rec["after_source"], fn)
                    feats = build.count_features(src)
                    self.assertLess(feats["logic_lines"], 8)
            if rec["category"] == "small_helper_below_threshold":
                tree = ast.parse(rec["after_source"])
                funcs = [n for n in tree.body if isinstance(n, ast.FunctionDef)]
                self.assertEqual(len(funcs), 2)
                helper_src = ast.get_source_segment(rec["after_source"], funcs[-1])
                feats = build.count_features(helper_src)
                self.assertLess(feats["logic_lines"], 8)
                self.assertLess(feats["branches"], 6)

    def test_seal_sha256_verification_and_tamper(self):
        seal = self.seal
        for name, meta in seal["files"].items():
            path = HERE / name
            self.assertEqual(hashlib.sha256(path.read_bytes()).hexdigest(), meta["sha256"])
            self.assertEqual(path.stat().st_size, meta["bytes"])
        self.assertEqual(seal["candidates_sha256"], seal["files"]["candidates.jsonl.gz"]["sha256"])
        self.assertEqual(seal["negative_diffs_sha256"],
                         seal["files"]["negative_diffs.jsonl.gz"]["sha256"])
        self.assertEqual(seal["positive_diffs_sha256"],
                         seal["files"]["positive_diffs.jsonl.gz"]["sha256"])
        verified = eval_factor.verify_seal(HERE)
        self.assertEqual(verified["schema"], build.SCHEMA)
        with tempfile.TemporaryDirectory() as td:
            dst = Path(td)
            for name in ("manifest_sha256.json", "candidates.jsonl.gz",
                         "negative_diffs.jsonl.gz", "positive_diffs.jsonl.gz"):
                shutil.copy(HERE / name, dst / name)
            self.assertEqual(eval_factor.verify_seal(dst)["schema"], build.SCHEMA)
            target = dst / "candidates.jsonl.gz"
            data = bytearray(target.read_bytes())
            data[-1] ^= 0x01
            target.write_bytes(bytes(data))
            with self.assertRaises(eval_factor.SealError):
                eval_factor.verify_seal(dst)
            (dst / "manifest_sha256.json").write_text("{not json", encoding="utf-8")
            with self.assertRaises(eval_factor.SealError):
                eval_factor.verify_seal(dst)


class TestFactorEvaluator(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.seal = eval_factor.verify_seal(HERE)
        cls.candidates, cls.negatives, cls.positives = eval_factor.load_corpus(HERE)

    def evaluate(self, preds, **kwargs):
        return eval_factor.evaluate_predictions(
            preds, self.candidates, self.negatives, self.positives, **kwargs)

    def test_wilson_and_component_ci(self):
        lo, hi = eval_factor.wilson_interval(95, 100)
        self.assertTrue(0.0 <= lo < 0.95 < hi <= 1.0)
        self.assertAlmostEqual(lo, 0.888, places=2)
        self.assertAlmostEqual(hi, 0.978, places=2)
        self.assertEqual(eval_factor.wilson_interval(0, 1000)[0], 0.0)
        self.assertLess(eval_factor.wilson_interval(0, 1000)[1], 0.01)
        self.assertEqual(eval_factor.wilson_interval(0, 0), [0.0, 1.0])
        comp_counts = {f"c{i}": (9, 10) for i in range(5)}
        ci1 = eval_factor.component_bootstrap_ci(comp_counts, n_bootstrap=200, seed=3)
        self.assertEqual(ci1["point"], 0.9)
        self.assertEqual(ci1["resamples"], 200)
        self.assertEqual(ci1["components"], 5)
        self.assertEqual(len(ci1["ci"]), 2)
        self.assertTrue(0.0 <= ci1["ci"][0] <= ci1["point"] <= ci1["ci"][1] <= 1.0)
        ci2 = eval_factor.component_bootstrap_ci(comp_counts, n_bootstrap=200, seed=3)
        self.assertEqual(ci1, ci2)

    def test_perfect_predictions_pass_all_gates(self):
        preds = perfect_predictions(self.candidates, self.negatives, self.positives)
        report = self.evaluate(preds)
        self.assertTrue(report["passed"], report["gate"])
        self.assertEqual(report["gate"]["failures"], [])
        self.assertEqual(report["precision"], 1.0)
        self.assertEqual(report["recall"], 1.0)
        self.assertEqual(report["negative_diffs"]["false_blocks"], 0)
        self.assertEqual(report["negative_diffs"]["n"], 1000)
        self.assertEqual(report["positive_diffs"]["blocked"], 120)
        self.assertEqual(report["positive_diffs"]["recall"], 1.0)
        self.assertLess(report["warm_check_diff"]["p95_ms"], 300.0)
        self.assertEqual(report["timeouts"]["total"], 0)
        self.assertEqual(report["abstentions"]["total"], 0)
        # Wilson and component CIs are published.
        intervals = report["intervals"]
        self.assertEqual(len(intervals["wilson"]["precision"]), 2)
        self.assertEqual(len(intervals["wilson"]["recall"]), 2)
        self.assertEqual(len(intervals["wilson"]["false_block_rate"]), 2)
        comp = intervals["component"]
        self.assertEqual(comp["unit"], "component")
        self.assertEqual(comp["resamples"], eval_factor.DEFAULT_BOOTSTRAP)
        for key in ("precision", "recall", "false_block_rate"):
            self.assertEqual(len(comp[key]["ci"]), 2)
            self.assertTrue(0.0 <= comp[key]["ci"][0] <= comp[key]["ci"][1] <= 1.0)
        # Per-project counts and recall are reported for all 12 projects.
        self.assertEqual(len(report["per_project"]), 12)
        for ps in report["per_project"].values():
            self.assertGreater(ps["candidates"]["n"], 0)
            self.assertEqual(ps["negative_diffs"]["false_blocks"], 0)
            self.assertGreater(ps["positive_diffs"]["n"], 0)

    def test_one_false_block_fails_gate(self):
        preds = perfect_predictions(self.candidates, self.negatives, self.positives)
        self.assertTrue(self.evaluate(preds)["passed"])
        preds[self.negatives[0]["id"]]["blocked"] = True
        report = self.evaluate(preds, n_bootstrap=200)
        self.assertFalse(report["passed"])
        self.assertIn("zero_false_blocks", report["gate"]["failures"])
        self.assertEqual(report["negative_diffs"]["false_blocks"], 1)
        self.assertEqual(report["precision"], 1.0)

    def test_precision_below_95_fails_gate(self):
        preds = perfect_predictions(self.candidates, self.negatives, self.positives)
        false_pos = [r for r in self.candidates if not r["expected_factorizable"]][:10]
        for rec in false_pos:
            preds[rec["id"]]["predicted"] = True
        report = self.evaluate(preds, n_bootstrap=200)
        self.assertFalse(report["passed"])
        self.assertIn("precision_ge_95pct", report["gate"]["failures"])
        self.assertLess(report["precision"], 0.95)
        self.assertEqual(report["negative_diffs"]["false_blocks"], 0)

    def test_latency_timeouts_and_cold_reporting(self):
        preds = perfect_predictions(self.candidates, self.negatives, self.positives)
        # Cold sample is reported and does not enter warm p95.
        preds[self.negatives[0]["id"]]["mode"] = "cold"
        preds[self.negatives[0]["id"]]["latency_ms"] = 42.0
        report = self.evaluate(preds, n_bootstrap=100)
        self.assertTrue(report["passed"])
        self.assertEqual(report["cold_check_diff"]["count"], 1)
        self.assertEqual(report["cold_check_diff"]["p50_ms"], 42.0)
        # Warm p95 >= 300 ms fails the strict < 300 ms gate.
        slow = copy.deepcopy(preds)
        for rid, row in slow.items():
            if rid.startswith("negdiff-") or rid.startswith("posdiff-"):
                row["mode"] = "warm"
                row["latency_ms"] = 300.0
        report_slow = self.evaluate(slow, n_bootstrap=100)
        self.assertFalse(report_slow["passed"])
        self.assertIn("warm_check_diff_p95_lt_300ms", report_slow["gate"]["failures"])
        self.assertEqual(report_slow["warm_check_diff"]["p95_ms"], 300.0)
        # Warm timeout fails and is counted; cold timeout is reported separately.
        timed = copy.deepcopy(preds)
        timed[self.negatives[1]["id"]]["timed_out"] = True
        timed[self.negatives[1]["id"]]["mode"] = "warm"
        timed[self.negatives[0]["id"]]["timed_out"] = True  # cold sample
        report_to = self.evaluate(timed, n_bootstrap=100)
        self.assertFalse(report_to["passed"])
        self.assertIn("warm_timeouts_zero", report_to["gate"]["failures"])
        self.assertEqual(report_to["timeouts"], {"warm": 1, "cold": 1, "total": 2})
        # Missing records count as abstentions, not blocks.
        partial = {k: v for k, v in preds.items()
                   if not k.startswith("negdiff-") or int(k.split("-")[1]) > 10}
        report_abst = self.evaluate(partial, n_bootstrap=100)
        self.assertTrue(report_abst["passed"])
        self.assertEqual(report_abst["abstentions"]["diffs"], 10)
        self.assertEqual(report_abst["negative_diffs"]["false_blocks"], 0)

    def test_positive_recall_and_candidate_missing_abstention(self):
        preds = perfect_predictions(self.candidates, self.negatives, self.positives)
        for rec in self.positives[:12]:
            preds[rec["id"]]["blocked"] = False
        # Drop one expected-factorizable candidate prediction -> abstention/FN.
        expected_pos = next(r for r in self.candidates if r["expected_factorizable"])
        del preds[expected_pos["id"]]
        report = self.evaluate(preds, n_bootstrap=100)
        self.assertEqual(report["positive_diffs"]["blocked"], 108)
        self.assertAlmostEqual(report["positive_diffs"]["recall"], 108 / 120)
        self.assertEqual(report["candidate_counts"]["abstentions"], 1)
        self.assertLess(report["recall"], 1.0)
        self.assertTrue(report["passed"])  # recall is reported, not a gate
        with self.assertRaises(ValueError):
            self.evaluate({"cand-9999": {"id": "cand-9999", "predicted": True}})
        with self.assertRaises(ValueError):
            self.evaluate({"cand-0001": {"id": "cand-0001", "predicted": "yes"}})


if __name__ == "__main__":
    unittest.main()
