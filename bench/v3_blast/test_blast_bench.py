import ast
import copy
import gzip
import hashlib
import json
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import ablate
import build_corpus


def perfect_preds(records, latency_ms=5.0, memory_bytes=1024):
    out = {}
    for rec in records:
        if rec["label"] == "positive":
            out[rec["id"]] = {
                "id": rec["id"],
                "match": True,
                "left": rec["gold_spans"][0],
                "right": rec["gold_spans"][1],
                "latency_ms": latency_ms,
                "memory_bytes": memory_bytes,
                "saturated": False,
                "truncated": False,
                "timeout": False,
            }
        else:
            out[rec["id"]] = {
                "id": rec["id"],
                "match": False,
                "latency_ms": latency_ms,
                "memory_bytes": memory_bytes,
                "saturated": False,
                "truncated": False,
                "timeout": False,
            }
    return out


class TestBlastCorpus(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.records = build_corpus.load_manifest()
        cls.seal = build_corpus.verify_seal(HERE)
        cls.test_records = [r for r in cls.records if r["split"] == "test"]
        cls.dev_records = [r for r in cls.records if r["split"] == "dev"]

    def test_counts_and_components(self):
        records = self.records
        self.assertGreaterEqual(len(records), 1000)
        components = {r["component"] for r in records}
        self.assertGreaterEqual(len(components), 220)
        self.assertEqual(len(components), 240)
        test_components = {r["component"] for r in self.test_records}
        dev_components = {r["component"] for r in self.dev_records}
        self.assertGreaterEqual(len(test_components), 200)
        self.assertEqual(len(test_components), 200)
        self.assertEqual(len(dev_components), 40)
        self.assertTrue(test_components.isdisjoint(dev_components))
        # Every derivative/variant/pair sharing a function is one component.
        self.assertEqual(len({r["source_file"] + ":" + r["source_qualname"] for r in records}),
                         len(components))
        by_comp = {}
        for r in records:
            by_comp.setdefault(r["component"], set()).add(r["split"])
            self.assertEqual(r["split"], "test" if r["component"] in test_components else "dev")
        self.assertTrue(all(len(s) == 1 for s in by_comp.values()))
        counts = {r["family"] for r in records}
        self.assertTrue({"type1", "type2", "type3", "type4", "hard_negative"} <= counts)
        self.assertEqual(sum(r["label"] == "negative" for r in records), 240)
        self.assertEqual(sum(r["label"] == "positive" for r in records), 960)
        traps = {r["trap"] for r in records if r["label"] == "negative"}
        self.assertEqual(traps, {"external_api", "operator"})
        motifs = {r["noise_motif"] for r in records if r["noise_motif"]}
        self.assertEqual(motifs, {"repetitive", "palindrome"})
        # Seal metadata agrees with actual split counts.
        self.assertEqual(self.seal["counts"]["components"], 240)
        self.assertEqual(self.seal["counts"]["test_components"], 200)
        self.assertEqual(self.seal["counts"]["dev_components"], 40)

    def test_seal_sha256_and_tamper_detection(self):
        manifest = HERE / "manifest.jsonl.gz"
        actual = hashlib.sha256(manifest.read_bytes()).hexdigest()
        self.assertEqual(actual, self.seal["manifest_sha256"])
        self.assertEqual(actual, self.seal["files"]["manifest.jsonl.gz"]["sha256"])
        self.assertEqual(manifest.stat().st_size, self.seal["files"]["manifest.jsonl.gz"]["bytes"])
        with tempfile.TemporaryDirectory() as td:
            dst = Path(td)
            shutil.copy(HERE / "manifest_sha256.json", dst / "manifest_sha256.json")
            tampered = bytearray(manifest.read_bytes())
            tampered[-1] ^= 0x01
            (dst / "manifest.jsonl.gz").write_bytes(bytes(tampered))
            with self.assertRaises(ValueError):
                build_corpus.verify_seal(dst)

    def test_gold_spans_exact_and_sources_valid(self):
        self.assertTrue(self.records)
        for rec in self.records:
            left_bytes = rec["left_source"].encode("utf-8")
            right_bytes = rec["right_source"].encode("utf-8")
            self.assertEqual(hashlib.sha256(left_bytes).hexdigest(), rec["left_sha256"])
            self.assertEqual(hashlib.sha256(right_bytes).hexdigest(), rec["right_sha256"])
            ast.parse(rec["left_source"])
            ast.parse(rec["right_source"])
            if rec["label"] == "positive":
                spans = rec["gold_spans"]
                self.assertIsInstance(spans, list)
                self.assertEqual(len(spans), 2)
                for span, blob in zip(spans, (left_bytes, right_bytes)):
                    self.assertIsInstance(span, list)
                    self.assertEqual(len(span), 2)
                    lo, hi = span
                    self.assertIsInstance(lo, int)
                    self.assertIsInstance(hi, int)
                    self.assertGreaterEqual(lo, 0)
                    self.assertLess(lo, hi)
                    self.assertLessEqual(hi, len(blob))
                    # Ensure spans are not trivially the whole source wrapper.
                    self.assertGreater(lo, 0)
                self.assertEqual(ablate.iou(spans[0], spans[0]), 1.0)
                self.assertEqual(ablate.iou(spans[1], spans[1]), 1.0)
                pred = {"match": True, "left": spans[0], "right": spans[1]}
                self.assertTrue(ablate.exact_match(pred, spans))
            else:
                self.assertIsNone(rec["gold_spans"])
                self.assertEqual(rec["family"], "hard_negative")
                self.assertIn(rec["trap"], ("external_api", "operator"))
                self.assertNotEqual(rec["left_source"], rec["right_source"])
        # Type-1 gold fragment bytes are identical; other types are transformed.
        for rec in self.records:
            if rec["label"] != "positive":
                continue
            a0, a1 = rec["gold_spans"][0]
            b0, b1 = rec["gold_spans"][1]
            lf = rec["left_source"].encode("utf-8")[a0:a1]
            rf = rec["right_source"].encode("utf-8")[b0:b1]
            if rec["family"] == "type1":
                self.assertEqual(lf, rf)
            else:
                self.assertNotEqual(lf, rf)
        self.assertTrue(any(r.get("deleted_line") for r in self.records if r["family"] == "type3"))


class TestBlastEvaluator(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.records = build_corpus.load_manifest()
        cls.test_records = [r for r in cls.records if r["split"] == "test"]

    def test_component_leakage_zero(self):
        dev = {r["component"] for r in self.records if r["split"] == "dev"}
        test = {r["component"] for r in self.records if r["split"] == "test"}
        self.assertEqual(dev & test, set())
        self.assertEqual(len(dev), 40)
        self.assertGreaterEqual(len(test), 200)
        # No function identity appears under two components/splits.
        owner = {}
        for r in self.records:
            key = (r["source_file"], r["source_qualname"])
            self.assertEqual(owner.setdefault(key, r["component"]), r["component"])

    def test_iou_threshold_070_exact(self):
        self.assertEqual(ablate.iou([0, 100], [0, 100]), 1.0)
        self.assertAlmostEqual(ablate.iou([0, 70], [0, 100]), 0.70)
        self.assertAlmostEqual(ablate.iou([30, 100], [0, 100]), 0.70)
        self.assertLess(ablate.iou([0, 69], [0, 100]), 0.70)
        self.assertEqual(ablate.iou([10, 10], [20, 20]), 0.0)
        self.assertEqual(ablate.iou([5, 4], [0, 10]), 0.0)
        gold = [[0, 100], [0, 200]]
        ok = {"match": True, "left": [0, 70], "right": [60, 200]}
        self.assertTrue(ablate.exact_match(ok, gold))
        bad_right = {"match": True, "left": [0, 70], "right": [61, 200]}
        self.assertFalse(ablate.exact_match(bad_right, gold))
        no_match = {"match": False, "left": [0, 100], "right": [0, 200]}
        self.assertFalse(ablate.exact_match(no_match, gold))
        self.assertFalse(ablate.exact_match({"match": True, "left": None, "right": None}, gold))
        # Real corpus spans: small perturbation stays >=0.70 only within bound.
        rec = next(r for r in self.test_records if r["label"] == "positive")
        span_l, span_r = rec["gold_spans"]
        length = span_l[1] - span_l[0]
        self.assertGreaterEqual(length, 5)
        shift = max(1, int(length * 0.25))
        # Shifting one edge by 25% of length yields IoU >= 0.70 for length>=4.
        self.assertTrue(ablate.exact_match(
            {"match": True, "left": [span_l[0] + shift, span_l[1]],
             "right": span_r}, rec["gold_spans"]))

    def test_metrics_and_perfect_predictions(self):
        sel = self.test_records
        preds = perfect_preds(sel)
        metrics, stats = ablate.score_predictions(preds, sel)
        self.assertEqual(metrics["records"], 1000)
        self.assertEqual(metrics["gold_positives"], 800)
        self.assertEqual(metrics["exact_localizations"], 800)
        self.assertEqual(metrics["precision"], 1.0)
        self.assertEqual(metrics["recall"], 1.0)
        self.assertEqual(metrics["span_f1"], 1.0)
        self.assertEqual(metrics["top1_match_rate"], 1.0)
        self.assertEqual(metrics["saturation_rate"], 0.0)
        self.assertEqual(metrics["truncation_rate"], 0.0)
        self.assertEqual(len(stats), 200)
        # One negative hard match -> false positive lowers precision/Span-F1.
        neg = next(r for r in sel if r["label"] == "negative")
        bad = copy.deepcopy(preds)
        bad[neg["id"]]["match"] = True
        bad[neg["id"]]["left"] = [0, 1]
        bad[neg["id"]]["right"] = [0, 1]
        m2, _ = ablate.score_predictions(bad, sel)
        self.assertEqual(m2["predicted_positives"], 801)
        self.assertAlmostEqual(m2["precision"], 800 / 801)
        self.assertAlmostEqual(m2["span_f1"], 1600 / 1601)
        self.assertAlmostEqual(m2["top1_match_rate"], 999 / 1000)
        # Missing prediction id is rejected.
        incomplete = dict(preds)
        incomplete.pop(neg["id"])
        with self.assertRaises(ValueError):
            ablate.score_predictions(incomplete, sel)

    def test_bootstrap_10000_draws_default(self):
        self.assertEqual(ablate.DEFAULT_BOOTSTRAP, 10000)
        base_stats = {
            "c0": {"n": 5, "gold_pos": 4, "pred_pos": 3, "exact": 3, "top1_correct": 4},
            "c1": {"n": 5, "gold_pos": 4, "pred_pos": 4, "exact": 4, "top1_correct": 5},
            "c2": {"n": 5, "gold_pos": 4, "pred_pos": 2, "exact": 2, "top1_correct": 3},
        }
        con_stats = {
            "c0": {"n": 5, "gold_pos": 4, "pred_pos": 4, "exact": 4, "top1_correct": 5},
            "c1": {"n": 5, "gold_pos": 4, "pred_pos": 4, "exact": 4, "top1_correct": 5},
            "c2": {"n": 5, "gold_pos": 4, "pred_pos": 4, "exact": 4, "top1_correct": 5},
        }
        # Use direct point metric values for the helper signatures.
        b0 = ablate._span_f1(9, 9, 12)
        c0 = ablate._span_f1(12, 12, 12)
        res1 = ablate.paired_component_bootstrap(
            {"span_f1": b0}, base_stats, {"span_f1": c0}, con_stats)
        self.assertEqual(res1["resamples"], 10000)
        self.assertTrue(res1["paired"])
        self.assertEqual(res1["unit"], "component")
        self.assertGreater(res1["span_f1_delta"], 0.0)
        self.assertLessEqual(res1["delta_ci"][0], res1["span_f1_delta"])
        self.assertGreaterEqual(res1["delta_ci"][1], res1["span_f1_delta"])
        self.assertEqual(len(res1["delta_ci"]), 2)
        self.assertEqual(len(res1["ratio_ci"]), 2)
        self.assertGreater(res1["ratio_ci"][1], 1.0)
        res2 = ablate.paired_component_bootstrap(
            {"span_f1": b0}, base_stats, {"span_f1": c0}, con_stats, seed=res1["seed"])
        self.assertEqual(res1, res2)
        # Identical profiles: delta CI is exactly zero and ratio CI is [1, 1].
        same = ablate.paired_component_bootstrap(
            {"span_f1": b0}, base_stats, {"span_f1": b0}, base_stats)
        self.assertEqual(same["delta_ci"], [0.0, 0.0])
        self.assertEqual(same["ratio_ci"], [1.0, 1.0])

    def test_holm_step_down_and_permutation(self):
        pvals = {
            "two_hit": 0.004,
            "nul_inverse": 0.009,
            "weighted_seeds": 0.02,
            "maximal_repeats": 0.03,
            "combined": 0.04,
        }
        holm = ablate.holm_step_down(pvals, alpha=0.05)
        self.assertEqual(holm["order"], [
            "two_hit", "nul_inverse", "weighted_seeds", "maximal_repeats", "combined"])
        d = holm["decisions"]
        self.assertAlmostEqual(d["two_hit"]["threshold"], 0.05 / 5)
        self.assertAlmostEqual(d["nul_inverse"]["threshold"], 0.05 / 4)
        self.assertAlmostEqual(d["weighted_seeds"]["threshold"], 0.05 / 3)
        self.assertTrue(d["two_hit"]["rejected"])
        self.assertTrue(d["nul_inverse"]["rejected"])
        self.assertFalse(d["weighted_seeds"]["rejected"])
        # Stopped at rank 3: later p-values are NOT rejected even if small.
        self.assertFalse(d["maximal_repeats"]["rejected"])
        self.assertFalse(d["combined"]["rejected"])
        self.assertEqual(holm["stopped_rank"], 3)
        self.assertEqual(holm["rejected"], ["two_hit", "nul_inverse"])
        # Permutation test on identical stats is pure noise (p = 1).
        base_stats = {"c0": {"n": 5, "gold_pos": 4, "pred_pos": 4, "exact": 4, "top1_correct": 5},
                      "c1": {"n": 5, "gold_pos": 4, "pred_pos": 3, "exact": 3, "top1_correct": 4}}
        perm_noise = ablate.paired_component_permutation(
            {}, base_stats, {}, base_stats, n_permutations=200, seed=7)
        self.assertEqual(perm_noise["p_value"], 1.0)
        # A uniformly better contrast across many components gives a tiny p-value.
        uniform_base = {f"c{i}": {"n": 5, "gold_pos": 4, "pred_pos": 2, "exact": 2, "top1_correct": 3}
                        for i in range(20)}
        uniform_better = {f"c{i}": {"n": 5, "gold_pos": 4, "pred_pos": 4, "exact": 4, "top1_correct": 5}
                          for i in range(20)}
        perm_better = ablate.paired_component_permutation(
            {}, uniform_base, {}, uniform_better, n_permutations=200, seed=7)
        self.assertLessEqual(perm_better["p_value"], 1.0 / 201 + 1e-12)
        self.assertGreater(perm_better["p_value"], 0.0)
        self.assertGreater(perm_better["statistic"], 0.0)

    def test_noise_contrast_rejected_and_improved_kept(self):
        sel = self.test_records
        perfect = perfect_preds(sel)
        # Baseline misses 2 of 4 positives per component (all components affected).
        baseline = perfect_preds(sel)
        seen = {}
        for rec in sel:
            if rec["label"] == "positive":
                n = seen.get(rec["component"], 0)
                if n < 2:
                    baseline[rec["id"]] = {
                        "id": rec["id"], "match": False, "left": None, "right": None,
                        "latency_ms": 5.0, "memory_bytes": 1024,
                        "saturated": False, "truncated": False, "timeout": False,
                    }
                seen[rec["component"]] = n + 1
        noise = {k: dict(v) for k, v in baseline.items()}
        contrasts = {
            "two_hit": noise,
            "nul_inverse": {k: dict(v) for k, v in baseline.items()},
            "weighted_seeds": {k: dict(v) for k, v in baseline.items()},
            "maximal_repeats": {k: dict(v) for k, v in baseline.items()},
            "combined": perfect,
        }
        report = ablate.evaluate_contrasts(
            baseline, contrasts, sel, split="test",
            n_bootstrap=10000, n_permutations=300, seed=11,
        )
        self.assertEqual(report["bootstrap"]["resamples"], 10000)
        self.assertEqual(report["kept"], ["combined"])
        self.assertEqual(set(report["dropped"]), {
            "two_hit", "nul_inverse", "weighted_seeds", "maximal_repeats"})
        comb = report["contrasts"]["combined"]
        self.assertTrue(comb["kept"])
        self.assertTrue(comb["checks"]["holm_significant"])
        self.assertTrue(comb["checks"]["ci_lower_positive"])
        self.assertTrue(comb["checks"]["precision_non_degraded"])
        self.assertTrue(comb["checks"]["budgets_met"])
        self.assertGreater(comb["bootstrap"]["delta_ci"][0], 0.0)
        self.assertGreater(comb["bootstrap"]["span_f1_ratio"], 1.0)
        noise_c = report["contrasts"]["two_hit"]
        self.assertFalse(noise_c["kept"])
        self.assertEqual(noise_c["permutation"]["p_value"], 1.0)
        self.assertIn("holm_not_significant", noise_c["drop_reasons"])
        self.assertIn("bootstrap_delta_ci_lower_not_positive", noise_c["drop_reasons"])
        self.assertEqual(report["holm"]["stopped_rank"], 2)

    def test_precision_degrade_and_budget_drop(self):
        sel = self.test_records
        # Baseline: 1 exact positive per component, no false positives -> precision 1.
        baseline = perfect_preds(sel)
        seen = {}
        for rec in sel:
            if rec["label"] == "positive":
                n = seen.get(rec["component"], 0)
                baseline[rec["id"]]["match"] = (n == 0)
                seen[rec["component"]] = n + 1
        # Contrast: all positives exact plus the 1 negative per component as FP.
        contrast = perfect_preds(sel)
        for rec in sel:
            if rec["label"] == "negative":
                contrast[rec["id"]]["match"] = True
                contrast[rec["id"]]["left"] = [0, 1]
                contrast[rec["id"]]["right"] = [0, 1]
        report = ablate.evaluate_contrasts(
            baseline, {"combined": contrast}, sel, split="test",
            n_bootstrap=400, n_permutations=200, seed=13,
        )
        comb = report["contrasts"]["combined"]
        self.assertFalse(comb["kept"])
        self.assertTrue(comb["checks"]["holm_significant"])
        self.assertTrue(comb["checks"]["ci_lower_positive"])
        self.assertFalse(comb["checks"]["precision_non_degraded"])
        self.assertIn("precision_degraded", comb["drop_reasons"])

        # Budget drop: improved contrast with 250 ms p95 (> 100 ms default).
        slow = perfect_preds(sel, latency_ms=250.0)
        base_slow = {k: dict(v, latency_ms=5.0) for k, v in baseline.items()}
        report2 = ablate.evaluate_contrasts(
            base_slow, {"combined": slow}, sel, split="test",
            n_bootstrap=400, n_permutations=200, seed=13,
        )
        comb2 = report2["contrasts"]["combined"]
        self.assertFalse(comb2["kept"])
        self.assertTrue(comb2["checks"]["holm_significant"])
        self.assertTrue(comb2["checks"]["ci_lower_positive"])
        self.assertFalse(comb2["checks"]["budgets_met"])
        self.assertIn("p95_latency_ms", comb2["checks"]["budget_failures"])
        self.assertTrue(any("budgets_exceeded" in r for r in comb2["drop_reasons"]))


if __name__ == "__main__":
    unittest.main()
