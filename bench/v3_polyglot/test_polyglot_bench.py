"""Integrity and contract tests for the sealed V3-3 polyglot bench.

Run from the repository root:
    python3 -m unittest discover -s bench/v3_polyglot -p 'test_*.py' -v
"""
from __future__ import annotations

import ast
import collections
import datetime as dt
import gzip
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import build_corpus  # noqa: E402
import draft_gen  # noqa: E402
import eval_polyglot  # noqa: E402
import pair_templates as pt  # noqa: E402
import syntax_tools as st  # noqa: E402

LOCK = json.loads((HERE / "repos.lock").read_text(encoding="utf-8"))
MANIFEST = json.loads((HERE / "manifest_sha256.json").read_text(encoding="utf-8"))
P58 = json.loads((HERE / "p58_p59_manifest.json").read_text(encoding="utf-8"))

LANGS = ["python", "typescript", "javascript", "go", "rust"]
EXTS = {
    ".py": "python", ".ts": "typescript", ".tsx": "typescript",
    ".mts": "typescript", ".cts": "typescript", ".js": "javascript",
    ".jsx": "javascript", ".mjs": "javascript", ".cjs": "javascript",
    ".go": "go", ".rs": "rust",
}
REQUIRED_EXCLUSION_TOKENS = [
    "node_modules", "dist", "build", "vendor", "*.min.js", "*.bundle.js",
    "migrations", "examples", "samples", "demos", "fixtures",
]
REPO_SLUGS = {
    "click", "flask", "httpx", "rich", "sqlalchemy", "zod", "hono", "chi",
    "clap", "full-stack-fastapi-template",
}
PERMISSIVE_LICENSES = {"MIT", "BSD-3-Clause", "MIT OR Apache-2.0"}
REPOS_CACHE = Path(os.environ.get("E3_REPOS_DIR", str(Path.home() / ".cache" / "k3_repos")))


def _sha(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def _jsonl(path: Path):
    with gzip.open(path, "rt", encoding="utf-8") as fh:
        for line in fh:
            line = line.strip()
            if line:
                yield json.loads(line)


class PolyglotBenchTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.lock = LOCK
        cls.manifest = MANIFEST
        cls.p58 = P58
        cls.retrieval = list(_jsonl(HERE / "retrieval_queries.jsonl.gz"))
        cls.positives = list(_jsonl(HERE / "cross_lang_positives.jsonl.gz"))
        cls._neg_cache = None

    def negative_summary(self):
        if self._neg_cache is not None:
            return self._neg_cache
        path = HERE / "cross_lang_negatives.jsonl.gz"
        ids = set()
        keys = set()
        pair_counts = collections.Counter()
        family_counts = collections.Counter()
        family_pair = collections.Counter()
        templates = collections.Counter()
        required_probe = set(pt.PROBE_FAMILIES)
        seen_probe = set()
        rows = 0
        with gzip.open(path, "rt", encoding="utf-8") as fh:
            for line in fh:
                row = json.loads(line)
                rows += 1
                pid = row.get("pair_id")
                self.assertIsInstance(pid, str)
                self.assertNotIn(pid, ids, "duplicate pair_id")
                ids.add(pid)
                ll, rl = row.get("left_lang"), row.get("right_lang")
                self.assertIn(ll, LANGS)
                self.assertIn(rl, LANGS)
                self.assertNotEqual(ll, rl)
                ls, rs = row.get("left_source"), row.get("right_source")
                self.assertIsInstance(ls, str)
                self.assertIsInstance(rs, str)
                self.assertTrue(ls.strip() and rs.strip())
                fam = row.get("family")
                self.assertIn(fam, pt.NEG_FAMILIES)
                self.assertTrue(isinstance(row.get("template_id"), str) and row["template_id"])
                key = (ll, rl, ls, rs)
                self.assertNotIn(key, keys, "duplicate canonical negative pair")
                keys.add(key)
                witness = row.get("witness")
                self.assertIsInstance(witness, dict)
                for field in ("inputs", "left_outcome", "right_outcome", "divergence_reason"):
                    self.assertIn(field, witness)
                inputs = witness["inputs"]
                lo, ro = witness["left_outcome"], witness["right_outcome"]
                self.assertIsInstance(inputs, list)
                self.assertTrue(inputs)
                self.assertIsInstance(lo, list)
                self.assertIsInstance(ro, list)
                self.assertEqual(len(lo), len(inputs))
                self.assertEqual(len(ro), len(inputs))
                self.assertTrue(all(isinstance(x, str) and x for x in lo + ro))
                self.assertTrue(any(a != b for a, b in zip(lo, ro)),
                                f"non-divergent witness {pid}")
                self.assertTrue(isinstance(witness["divergence_reason"], str)
                                and witness["divergence_reason"].strip())
                pair_counts[(ll, rl)] += 1
                family_counts[fam] += 1
                family_pair[(fam, ll, rl)] += 1
                templates[row["template_id"]] += 1
                if fam in required_probe:
                    seen_probe.add(fam)
                if rows > 200000:
                    self.fail("negatives file has more than 200,000 rows")
        self.assertGreaterEqual(rows, 200000)
        self.assertEqual(rows, len(keys))
        self.assertEqual(seen_probe, required_probe)
        self._neg_cache = {
            "rows": rows, "ids": ids, "keys": keys, "pair_counts": pair_counts,
            "family_counts": family_counts, "family_pair": family_pair,
            "templates": templates,
        }
        return self._neg_cache

    # -- repos.lock --------------------------------------------------------
    def test_repos_lock_pins_ten_repositories(self):
        repos = self.lock.get("repos", {})
        self.assertEqual(set(repos), REPO_SLUGS)
        for slug, info in repos.items():
            with self.subTest(repo=slug):
                self.assertTrue(info["url"].startswith("https://github.com/"))
                self.assertTrue(info["clone_url"].startswith("https://github.com/"))
                self.assertRegex(info["head_commit"], r"^[0-9a-f]{40}$")
                # ISO-8601 commit date
                date_s = info["commit_date"].replace("Z", "+00:00")
                dt.datetime.fromisoformat(date_s)
                self.assertIn(info["license"], PERMISSIVE_LICENSES)
                self.assertTrue(info["license_verified_permissive"])
                self.assertRegex(info["license_sha256"], r"^[0-9a-f]{64}$")
                self.assertTrue(info["primary_languages"])
                self.assertGreater(info["indexed_files_total"], 0)
                self.assertGreater(info["indexed_candidate_functions_total"], 0)
                self.assertGreater(info["nontrivial_candidate_functions_total"], 0)
                self.assertEqual(info["retrieval_targets"], 100)
                # required exclusion patterns present
                ex = " ".join(info["exclusions"])
                for token in REQUIRED_EXCLUSION_TOKENS:
                    self.assertIn(token, ex, f"missing exclusion {token} in {slug}")
                parts = info["partitions"]
                self.assertEqual(set(parts), {"retrieval", "p58_p59", "general"})
                sets = {name: set(files) for name, files in parts.items()}
                for name, files in parts.items():
                    self.assertIsInstance(files, list)
                    self.assertTrue(files, f"empty partition {name} in {slug}")
                    self.assertGreaterEqual(info["partition_stats"][name]["files"], len(files))
                self.assertFalse(sets["retrieval"] & sets["p58_p59"])
                self.assertFalse(sets["retrieval"] & sets["general"])
                self.assertFalse(sets["p58_p59"] & sets["general"])
                extra = info.get("extra_exclusions", [])
                for name, files in parts.items():
                    self.assertEqual(info["partition_stats"][name]["files"], len(files))
                    for rel in files:
                        self.assertFalse(st.is_excluded_path(rel, extra),
                                         f"excluded path in {slug}/{name}: {rel}")
                self.assertGreaterEqual(info["partition_stats"]["retrieval"]["nontrivial_candidates"], 100)
                self.assertGreaterEqual(info["partition_stats"]["p58_p59"]["files"], 2)

    # -- retrieval ---------------------------------------------------------
    def test_retrieval_queries_count_schema_and_partitions(self):
        rows = self.retrieval
        self.assertEqual(len(rows), 1000)
        per_repo = collections.Counter(r["repo"] for r in rows)
        self.assertEqual(set(per_repo), REPO_SLUGS)
        self.assertTrue(all(v == 100 for v in per_repo.values()))
        ids = set()
        shas = set()
        qids = set()
        for r in rows:
            with self.subTest(qid=r.get("query_id")):
                for field in ("query_id", "repo", "target_language", "target_path",
                              "target_span_lines", "target_symbol_sha256",
                              "acceptable_targets", "draft_language", "draft_source",
                              "mask_verified"):
                    self.assertIn(field, r)
                qid = r["query_id"]
                self.assertRegex(qid, r"^q\d{3}$")
                self.assertNotIn(qid, qids)
                qids.add(qid)
                self.assertIn(r["target_language"], LANGS)
                self.assertIn(r["draft_language"], LANGS)
                self.assertNotEqual(r["draft_language"], r["target_language"])
                self.assertRegex(r["target_symbol_sha256"], r"^[0-9a-f]{64}$")
                self.assertNotIn(r["target_symbol_sha256"], shas)
                shas.add(r["target_symbol_sha256"])
                span = r["target_span_lines"]
                self.assertIsInstance(span, list)
                self.assertEqual(len(span), 2)
                self.assertTrue(all(isinstance(x, int) for x in span))
                self.assertGreaterEqual(span[0], 1)
                self.assertLessEqual(span[0], span[1])
                ext = Path(r["target_path"]).suffix.lower()
                self.assertIn(ext, EXTS)
                self.assertEqual(EXTS[ext], r["target_language"])
                lock = self.lock["repos"][r["repo"]]
                self.assertIn(r["target_path"], lock["partitions"]["retrieval"])
                acc = r["acceptable_targets"]
                self.assertIsInstance(acc, list)
                self.assertTrue(acc)
                for a in acc:
                    self.assertEqual(set(a), {"path", "span_lines", "symbol"})
                    self.assertEqual(a["path"], r["target_path"])
                    self.assertEqual(a["span_lines"], span)
                    self.assertTrue(isinstance(a["symbol"], str) and a["symbol"])
                self.assertIs(r["mask_verified"], True)
                self.assertIsInstance(r["draft_source"], str)
                self.assertGreaterEqual(len(r["draft_source"]), 100)
                self.assertNotIn(r["target_path"], r["draft_source"])

    def test_retrieval_mask_and_direction_balance(self):
        matrix = collections.Counter()
        target_langs = set()
        draft_by_target = collections.defaultdict(collections.Counter)
        for r in self.retrieval:
            acc = r["acceptable_targets"][0]
            ok, bad = build_corpus.mask_ok(
                r["draft_source"], acc["symbol"], r["target_path"], r["repo"])
            self.assertTrue(ok, f"mask failure {r['query_id']}: {bad}")
            low = r["draft_source"].lower()
            for part in acc["symbol"].lower().split("."):
                if len(part) >= 3:
                    self.assertNotIn(part, low, f"target symbol leaked in {r['query_id']}")
            for tok in build_corpus.path_forbidden_tokens(
                    r["target_path"], acc["symbol"], r["repo"]):
                self.assertNotIn(tok, low, f"path token {tok} leaked in {r['query_id']}")
            matrix[(r["draft_language"], r["target_language"])] += 1
            target_langs.add(r["target_language"])
            draft_by_target[r["target_language"]][r["draft_language"]] += 1
        # All 20 directed pairs among the five languages are represented, and
        # within each target language drafts are balanced over the other four
        # languages (differ by at most one).
        for d in LANGS:
            for t in LANGS:
                if d == t:
                    continue
                self.assertGreater(matrix[(d, t)], 0, f"missing direction {d}->{t}")
        for t in LANGS:
            counts = [draft_by_target[t][d] for d in LANGS if d != t]
            self.assertLessEqual(max(counts) - min(counts), 1,
                                 f"unbalanced draft languages for target {t}: {counts}")
            self.assertEqual(sum(counts), sum(1 for r in self.retrieval if r["target_language"] == t))

    def test_retrieval_draft_syntax_validity(self):
        errors, ok = st.validate_drafts_syntax(self.retrieval)
        self.assertTrue(ok, f"draft syntax errors: {list(errors.items())[:5]}")
        # Independently confirm Go/Rust structural validity for every row.
        for r in self.retrieval:
            lang = r["draft_language"]
            if lang in ("go", "rust"):
                ok2, msg = st.structural_validate(r["draft_source"], lang)
                self.assertTrue(ok2, f"{r['query_id']} {lang}: {msg}")

    # -- cross-language negatives -----------------------------------------
    def test_negatives_counts_matrix_families_and_witnesses(self):
        summary = self.negative_summary()
        self.assertGreaterEqual(summary["rows"], 200000)
        # All 20 directed ordered pairs, >=10,000 distinct pairs each.
        for l in LANGS:
            for r in LANGS:
                if l == r:
                    continue
                self.assertEqual(summary["pair_counts"][(l, r)], 10000,
                                 f"unbalanced negative direction {l}->{r}")
        # All 10 probe families plus structural/control-flow/boundary traps.
        self.assertEqual(set(summary["family_counts"]), set(pt.NEG_FAMILIES))
        for fam in pt.PROBE_FAMILIES:
            self.assertIn(fam, summary["family_counts"])
        for fam in ("off_by_one", "short_circuit", "mutation_order", "loop_exit"):
            self.assertIn(fam, summary["family_counts"])
        # Each directed pair covers every family.
        for l in LANGS:
            for r in LANGS:
                if l == r:
                    continue
                for fam in pt.NEG_FAMILIES:
                    self.assertEqual(summary["family_pair"][(fam, l, r)], 625,
                                     f"missing {fam} in {l}->{r}")
        self.assertEqual(len(summary["keys"]), summary["rows"])

    # -- cross-language positives -----------------------------------------
    def test_positives_counts_matrix_unique_and_equal(self):
        rows = self.positives
        self.assertGreaterEqual(len(rows), 2000)
        pair_counts = collections.Counter()
        family_counts = collections.Counter()
        ids = set()
        keys = set()
        for r in rows:
            with self.subTest(pair_id=r.get("pair_id")):
                for field in ("pair_id", "left_lang", "right_lang", "left_source",
                              "right_source", "family", "template_id", "inputs",
                              "left_outcome", "right_outcome"):
                    self.assertIn(field, r)
                pid = r["pair_id"]
                self.assertNotIn(pid, ids)
                ids.add(pid)
                ll, rl = r["left_lang"], r["right_lang"]
                self.assertIn(ll, LANGS)
                self.assertIn(rl, LANGS)
                self.assertNotEqual(ll, rl)
                self.assertIn(r["family"], pt.POS_FAMILIES)
                self.assertTrue(r["template_id"])
                self.assertIsInstance(r["left_source"], str)
                self.assertIsInstance(r["right_source"], str)
                self.assertTrue(r["left_source"].strip() and r["right_source"].strip())
                inputs = r["inputs"]
                self.assertIsInstance(inputs, list)
                self.assertTrue(inputs)
                self.assertEqual(len(r["left_outcome"]), len(inputs))
                self.assertEqual(len(r["right_outcome"]), len(inputs))
                self.assertEqual(r["left_outcome"], r["right_outcome"],
                                 f"positive outcomes differ for {pid}")
                self.assertTrue(all(isinstance(x, str) and x for x in r["left_outcome"]))
                key = (ll, rl, r["left_source"], r["right_source"])
                self.assertNotIn(key, keys, "duplicate canonical positive pair")
                keys.add(key)
                pair_counts[(ll, rl)] += 1
                family_counts[r["family"]] += 1
        for l in LANGS:
            for r in LANGS:
                if l == r:
                    continue
                self.assertGreaterEqual(pair_counts[(l, r)], 100,
                                        f"positive direction {l}->{r}")
        self.assertEqual(set(family_counts), set(pt.POS_FAMILIES))
        self.assertGreaterEqual(len(rows), 2000)

    # -- v3.1 repair tests: guarded positive_div_floor ---------------------
    def test_positive_div_floor_has_negative_guard_in_all_languages(self):
        # Every template side must guard x < 0 and return 0 before division.
        for lang in LANGS:
            for variant in ("A", "B"):
                for t in range(pt.POS_T_COUNT):
                    with self.subTest(lang=lang, variant=variant, t=t):
                        src = pt.pos_source(lang, "positive_div_floor", variant, t)
                        if lang == "python":
                            tree = ast.parse(src)
                            fn = tree.body[0]
                            self.assertIsInstance(fn.body[0], ast.If)
                            guard = fn.body[0]
                            self.assertIsInstance(guard.test, ast.Compare)
                            self.assertIsInstance(guard.test.left, ast.Name)
                            self.assertEqual(guard.test.left.id, "x")
                            self.assertEqual(len(guard.test.ops), 1)
                            self.assertIsInstance(guard.test.ops[0], ast.Lt)
                            self.assertEqual(ast.literal_eval(guard.test.comparators[0]), 0)
                            self.assertEqual(len(guard.body), 1)
                            self.assertIsInstance(guard.body[0], ast.Return)
                            self.assertEqual(ast.literal_eval(guard.body[0].value), 0)
                        elif lang in ("javascript", "typescript"):
                            self.assertRegex(
                                src,
                                r"if\s*\(\s*x\s*<\s*0\s*\)\s*\{\s*return\s+0\s*;\s*\}")
                            self.assertLess(src.index("x < 0"), src.index("Math.floor"))
                        elif lang == "go":
                            self.assertRegex(src, r"if\s+x\s*<\s*0\s*\{\s*return\s+0\s*\}")
                            div = re.search(r"/\s*3", src)
                            self.assertIsNotNone(div)
                            self.assertLess(src.index("x < 0"), div.start())
                        else:  # rust
                            self.assertRegex(src, r"if\s+x\s*<\s*0\s*\{\s*return\s+0\s*;\s*\}")
                            self.assertLess(src.index("x < 0"), src.index("/ 3"))
                        # Representative negative inputs are present and all expect 0.
                        for t2 in range(pt.POS_T_COUNT):
                            inputs = pt.pos_inputs("positive_div_floor", t2)
                            vals = [args[0] for args in inputs]
                            for neg in (-5, -2, -1):
                                self.assertIn(neg, vals)
                            self.assertIn(0, vals)
                            self.assertIn(1, vals)
                            self.assertIn(pt.pos_k("positive_div_floor", t2), vals)
                            self.assertIn(pt.pos_k("positive_div_floor", t2) + 2, vals)
                            outs = pt.expected_pos_outcomes("positive_div_floor", t2)
                            for args, outcome in zip(inputs, outs):
                                if args[0] < 0:
                                    self.assertEqual(outcome, "num:0")

    def test_sealed_positive_div_floor_rows_include_negative_witnesses(self):
        rows = [r for r in self.positives if r["family"] == "positive_div_floor"]
        self.assertEqual(len(rows), 300)
        for r in rows:
            with self.subTest(pair_id=r["pair_id"]):
                for lang_key, src_key in (("left_lang", "left_source"), ("right_lang", "right_source")):
                    lang = r[lang_key]
                    src = r[src_key]
                    if lang == "python":
                        self.assertRegex(src, r"if x < 0:\n\s+return 0")
                    elif lang in ("javascript", "typescript"):
                        self.assertRegex(src, r"if \(x < 0\) \{\n\s+return 0;")
                    elif lang == "go":
                        self.assertRegex(src, r"if x < 0 \{\n\t\treturn 0")
                    else:
                        self.assertRegex(src, r"if x < 0 \{\n\s+return 0;")
                inputs = r["inputs"]
                vals = [args[0] for args in inputs]
                for neg in (-5, -2, -1):
                    self.assertIn(neg, vals)
                self.assertEqual(r["left_outcome"], r["right_outcome"])
                for args, outcome in zip(inputs, r["left_outcome"]):
                    if args[0] < 0:
                        self.assertEqual(outcome, "num:0")

    # -- v3.1 repair tests: structural cross-language drafts ----------------
    def test_retrieval_drafts_are_structural_and_not_cookie_cutter_stubs(self):
        drafts = [r["draft_source"] for r in self.retrieval]
        self.assertEqual(len(drafts), 1000)
        # Exact and skeleton-normalised distinctness: far above the old 8 stubs.
        self.assertEqual(len(set(drafts)), 1000)
        self.assertTrue(all(len(d) >= 100 for d in drafts))

        def skeleton(d: str) -> str:
            d = re.sub(r"#[^\n]*|//[^\n]*", "", d)
            d = re.sub(r'"[^"]*"', '"S"', d)
            d = re.sub(r"\b[A-Za-z_][A-Za-z0-9_]*\b", "I", d)
            d = re.sub(r"\b\d+\b", "N", d)
            return re.sub(r"\s+", " ", d)

        shapes = {skeleton(d) for d in drafts}
        self.assertGreater(len(shapes), 100,
                           f"retrieval drafts collapsed to {len(shapes)} shapes")
        # Every draft is named uniquely and non-empty when parsed.
        for r in self.retrieval:
            self.assertTrue(r["draft_source"].lstrip().startswith(
                ("def fn_", "function fn_", "func fn_", "fn fn_")),
                f"missing function header for {r['query_id']}")
        # Compare target vs draft branch/loop control-flow structure when the
        # pinned read-only repos are available to re-read target spans.
        if REPOS_CACHE.is_dir():
            keys = ("if", "else", "for", "while", "switch", "match")
            ratios = []
            exact = 0
            for r in self.retrieval:
                src_path = REPOS_CACHE / r["repo"] / r["target_path"]
                if not src_path.exists():
                    continue
                lines = src_path.read_text(encoding="utf-8", errors="replace").splitlines()
                a, b = r["target_span_lines"]
                target_src = "\n".join(lines[a - 1:b])
                tp = draft_gen.profile_ir(draft_gen.parse_source_to_translation(
                    target_src, r["target_language"], set())["stmts"])["counts"]
                dp = draft_gen.profile_ir(draft_gen.parse_source_to_translation(
                    r["draft_source"], r["draft_language"], set())["stmts"])["counts"]
                tk = sum(tp[k] for k in keys)
                dk = sum(dp[k] for k in keys)
                ratio = 1.0 if max(tk, dk) == 0 else min(tk, dk) / max(tk, dk)
                ratios.append(ratio)
                if all(tp[k] == dp[k] for k in keys):
                    exact += 1
            self.assertGreater(len(ratios), 950)
            ratios.sort()
            median = ratios[len(ratios) // 2]
            self.assertGreaterEqual(median, 0.95,
                                    f"median branch/loop match {median:.3f}")
            self.assertGreaterEqual(sum(1 for x in ratios if x >= 0.8), 900)
            self.assertGreaterEqual(exact, 850)

    # -- P58/P59 -----------------------------------------------------------
    def test_p58_p59_manifest_completeness(self):
        m = self.p58
        self.assertEqual(m["schema"], 1)
        neg = m["negative_diffs"]
        pos = m["positive_diffs"]
        self.assertEqual(len(neg), 1000)
        self.assertGreaterEqual(len(pos), 100)
        counts = m["counts"]
        self.assertEqual(counts["repos"], 10)
        self.assertEqual(counts["negative_diffs"], len(neg))
        self.assertEqual(counts["positive_diffs"], len(pos))
        self.assertEqual(counts["total_diffs"], len(neg) + len(pos))
        neg_per_repo = collections.Counter(d["repo"] for d in neg)
        pos_per_repo = collections.Counter(d["repo"] for d in pos)
        for slug in REPO_SLUGS:
            self.assertEqual(neg_per_repo[slug], 100)
            self.assertGreaterEqual(pos_per_repo[slug], 10)
        # protocol completeness
        proto = m["protocol"]
        for key in ("sealed_before_thresholds", "negative_sampling",
                    "positive_injection", "blinding", "acceptance_gates", "measurement"):
            self.assertIn(key, proto)
        self.assertTrue(proto["sealed_before_thresholds"])
        ns = proto["negative_sampling"]
        self.assertEqual(ns["per_repo"], 100)
        self.assertEqual(ns["total"], 1000)
        self.assertIn("inclusion_probabilities", ns)
        self.assertEqual(len(ns["inclusion_probabilities"]), 10)
        self.assertIn("anchor_pool_sizes", ns)
        pi = proto["positive_injection"]
        self.assertGreaterEqual(pi["min_logic_lines_per_side"], 8)
        self.assertGreaterEqual(pi["min_branches_per_side"], 6)
        bl = proto["blinding"]
        self.assertGreaterEqual(bl["independent_evaluators"], 2)
        self.assertTrue(bl["third_party_adjudication"])
        self.assertIn("shuffle", bl["evaluator_inputs"].lower())
        self.assertIn("stripped", bl["evaluator_inputs"].lower())
        gates = proto["acceptance_gates"]
        self.assertGreaterEqual(gates["precision_min"], 0.95)
        self.assertEqual(gates["false_blocks_max"], 0)
        self.assertLessEqual(gates["check_diff_p95_ms_max"], 300.0)
        self.assertGreaterEqual(gates["warm_query_warmups"], 20)
        # negative diffs
        neg_ids = set()
        for d in neg:
            with self.subTest(diff_id=d.get("diff_id")):
                did = d["diff_id"]
                self.assertNotIn(did, neg_ids)
                neg_ids.add(did)
                slug = d["repo"]
                self.assertIn(slug, REPO_SLUGS)
                lock = self.lock["repos"][slug]
                self.assertEqual(d["base_commit"], lock["head_commit"])
                self.assertEqual(d["partition"], "p58_p59")
                self.assertIn(d["path"], lock["partitions"]["p58_p59"])
                self.assertFalse(st.is_excluded_path(
                    d["path"], lock.get("extra_exclusions", [])))
                self.assertEqual(d["language"], EXTS[Path(d["path"]).suffix.lower()])
                self.assertRegex(d["base_sha256"], r"^[0-9a-f]{64}$")
                self.assertRegex(d["patched_sha256"], r"^[0-9a-f]{64}$")
                self.assertNotEqual(d["base_sha256"], d["patched_sha256"])
                self.assertGreaterEqual(d["anchor_line"], 1)
                self.assertEqual(d["expected_label"], "clean_negative")
                self.assertIn("safe", d["edit_kind"])
                diff = d["diff"]
                self.assertIn(f"--- a/{d['path']}", diff)
                self.assertIn(f"+++ b/{d['path']}", diff)
                added = [ln[1:] for ln in diff.splitlines() if ln.startswith("+") and not ln.startswith("+++")]
                removed = [ln[1:] for ln in diff.splitlines() if ln.startswith("-") and not ln.startswith("---")]
                self.assertEqual(len(added), 1)
                self.assertEqual(len(removed), 0)
                self.assertIn("bench clean safe edit", added[0])
        # positive duplicate injection diffs
        pos_ids = set()
        all_diff_ids = set(neg_ids)
        for d in pos:
            with self.subTest(diff_id=d.get("diff_id")):
                did = d["diff_id"]
                self.assertNotIn(did, pos_ids)
                self.assertNotIn(did, all_diff_ids)
                pos_ids.add(did)
                all_diff_ids.add(did)
                slug = d["repo"]
                lock = self.lock["repos"][slug]
                self.assertEqual(d["base_commit"], lock["head_commit"])
                self.assertEqual(d["partition"], "p58_p59")
                self.assertEqual(d["expected_label"], "duplicate_positive")
                self.assertEqual(d["kind"], "synthetic_duplicate_injection")
                langs = {EXTS[Path(p).suffix.lower()] for p in (d["left_path"], d["right_path"])}
                self.assertEqual(langs, {d["language"]})
                self.assertNotEqual(d["left_path"], d["right_path"])
                blocks = d["blocks"]
                self.assertEqual(len(blocks), 2)
                self.assertEqual([b["path"] for b in blocks], [d["left_path"], d["right_path"]])
                self.assertEqual(blocks[0]["added_code"], blocks[1]["added_code"])
                for b in blocks:
                    self.assertIn(b["path"], lock["partitions"]["p58_p59"])
                    self.assertFalse(st.is_excluded_path(
                        b["path"], lock.get("extra_exclusions", [])))
                    logic, branches = st.count_logical_lines_and_branches(
                        b["added_code"], d["language"])
                    self.assertGreaterEqual(logic, 8, f"{did} logic lines {logic}")
                    self.assertGreaterEqual(branches, 6, f"{did} branches {branches}")
                    self.assertEqual(b["logic_lines"], logic)
                    self.assertEqual(b["branches"], branches)
                    self.assertRegex(b["base_sha256"], r"^[0-9a-f]{64}$")
                    self.assertRegex(b["patched_sha256"], r"^[0-9a-f]{64}$")
                self.assertEqual(d["left_logic_lines"], blocks[0]["logic_lines"])
                self.assertEqual(d["left_branches"], blocks[0]["branches"])
                self.assertEqual(d["right_logic_lines"], blocks[1]["logic_lines"])
                self.assertEqual(d["right_branches"], blocks[1]["branches"])
                self.assertGreaterEqual(d["left_logic_lines"], 8)
                self.assertGreaterEqual(d["left_branches"], 6)
                self.assertGreaterEqual(d["right_logic_lines"], 8)
                self.assertGreaterEqual(d["right_branches"], 6)
                self.assertIn(f"--- a/{d['left_path']}", d["diff"])
                self.assertIn(f"--- a/{d['right_path']}", d["diff"])

    # -- manifest / size ---------------------------------------------------
    def test_manifest_sha256_digests_bytes_rows_and_size(self):
        files = self.manifest["files"]
        expected = {
            "repos.lock": (10, len(self.lock["repos"])),
            "retrieval_queries.jsonl.gz": (1000, 1000),
            "cross_lang_negatives.jsonl.gz": (200000, self.negative_summary()["rows"]),
            "cross_lang_positives.jsonl.gz": (2400, len(self.positives)),
            "p58_p59_manifest.json": (1120, len(self.p58["negative_diffs"]) + len(self.p58["positive_diffs"])),
        }
        for name, (min_or_exact_rows, actual_rows) in expected.items():
            with self.subTest(artifact=name):
                entry = files[name]
                path = HERE / name
                self.assertTrue(path.exists())
                self.assertEqual(entry["bytes"], path.stat().st_size)
                self.assertEqual(entry["sha256"], _sha(path))
                self.assertEqual(entry["rows"], actual_rows)
                self.assertGreaterEqual(entry["rows"], 1000 if "retrieval" in name else 1)
        self.assertEqual(files["cross_lang_negatives.jsonl.gz"]["rows"], 200000)
        self.assertGreaterEqual(files["cross_lang_positives.jsonl.gz"]["rows"], 2000)
        # total compressed artifact/script footprint <= 25 MiB
        total = sum(p.stat().st_size for p in HERE.rglob("*") if p.is_file() and "__pycache__" not in p.parts)
        self.assertLessEqual(total, 25 * 1024 * 1024)

    def test_representative_execution_verification_is_honest_and_complete(self):
        verification = self.manifest["verification"]
        self.assertEqual(verification["method"],
                         "representative-per-(template_id,language)-with-parameter-extrapolation")
        selection = verification["representative_selection"]
        self.assertEqual(len(selection["neg_t_values"]), 8)
        self.assertEqual(len(selection["pos_t_values"]), 8)
        self.assertEqual(selection["neg_t_total"], 625)
        self.assertEqual(selection["pos_t_total"], 15)
        self.assertTrue(all(0 <= t < 625 for t in selection["neg_t_values"]))
        self.assertTrue(all(0 <= t < 15 for t in selection["pos_t_values"]))
        self.assertEqual(len(set(selection["neg_t_values"])), 8)
        self.assertEqual(len(set(selection["pos_t_values"])), 8)
        self.assertIn("rationale", selection)
        self.assertIn(selection["neg_t_values"][0], (0,))
        self.assertIn(selection["neg_t_values"][-1], (624,))
        self.assertIn(selection["pos_t_values"][-1], (14,))
        docker = verification["docker"]
        for lang in ("python", "javascript", "typescript", "go"):
            with self.subTest(lang=lang):
                info = docker[lang]
                self.assertEqual(info["instances"], 384)
                self.assertEqual(info["template_sides"], 48)
                self.assertEqual(info["calls"], 704)
                self.assertEqual(info["mismatches"], 0)
                self.assertRegex(info["image_id"], r"^sha256:[0-9a-f]{64}$")
                for flag in ("--network none", "--read-only", "--cap-drop ALL",
                             "--security-opt no-new-privileges", "--pids-limit 128",
                             "--memory 2g", "--cpus 2", "--tmpfs /tmp:rw,size=256m",
                             "--user 65534:65534"):
                    self.assertIn(flag, info["flags"])
        self.assertEqual(docker["python"]["image"], "python:3.13-alpine")
        self.assertEqual(docker["javascript"]["image"], "node:22-bookworm")
        self.assertEqual(docker["typescript"]["image"], "node:22-bookworm")
        self.assertEqual(docker["go"]["image"], "golang:1.24-alpine")
        self.assertIn("--tmpfs /work:rw,exec,nosuid,nodev,size=512m", docker["go"]["flags"])
        rust = verification["rust_host"]
        self.assertEqual(rust["compiler"], "rustc")
        self.assertRegex(rust["version"], r"^rustc \d+\.\d+\.\d+")
        self.assertEqual(rust["instances"], 384)
        self.assertEqual(rust["template_sides"], 48)
        self.assertEqual(rust["calls"], 704)
        self.assertEqual(rust["mismatches"], 0)
        self.assertEqual(rust["shard_size"], 48)
        self.assertLessEqual(rust["shards"], 8)
        self.assertIn("-C opt-level=0", rust["flags"])
        go_struct = verification["go_structural_validation"]
        self.assertEqual(go_struct["instances"], 20240)
        self.assertEqual(go_struct["structural_validated"], 20240)
        self.assertEqual(verification["neg_instances"], 100000)
        self.assertEqual(verification["pos_instances"], 1200)
        cov = verification["coverage"]
        self.assertEqual(cov["total_unique_sources"], 101200)
        self.assertEqual(cov["executed_representative_instances"], 1920)
        self.assertEqual(cov["executed_representative_calls"], 3520)
        self.assertEqual(cov["template_sides_total"], 240)
        self.assertEqual(cov["template_sides_executed"], 240)
        self.assertEqual(cov["extrapolated_parameter_instances"], 99280)
        self.assertEqual(set(cov["executed_representative_by_language"]), set(LANGS))
        self.assertTrue(all(v == 384 for v in cov["executed_representative_by_language"].values()))
        self.assertEqual(cov["rows_covered_by_verified_or_extrapolated_sources"], 202400)
        self.assertIn("extrapolated", cov["honesty_note"])
        self.assertIn("reference oracle", cov["honesty_note"])

    def test_readme_documents_provenance_partitions_and_caveats(self):
        readme = (HERE / "README.md").read_text(encoding="utf-8")
        for token in (
            "repos.lock", "retrieval_queries.jsonl.gz",
            "cross_lang_negatives.jsonl.gz", "cross_lang_positives.jsonl.gz",
            "p58_p59_manifest.json", "manifest_sha256.json",
            "200,000", "2,400", "1,000", "1,120",
            "1,920", "3,280", "3,520", "99,280", "240",
            "v3.0 -> v3.1", "positive_div_floor", "1,000/1,000", "992",
            "python:3.13-alpine", "node:22-bookworm", "golang:1.24-alpine",
            "rustc", "-C opt-level=0", "extrapolat", "Caveat",
        ):
            self.assertIn(token, readme)

    # -- evaluator smoke test ---------------------------------------------
    def test_eval_polyglot_smoke_with_dummy_output(self):
        base = Path("/tmp/opencode")
        base.mkdir(parents=True, exist_ok=True)
        tmpdir = Path(tempfile.mkdtemp(prefix="polyglot_dummy_", dir=str(base)))
        try:
            emit = subprocess.run(
                [sys.executable, str(HERE / "eval_polyglot.py"), "--emit-dummy", str(tmpdir)],
                capture_output=True, text=True, timeout=300)
            self.assertEqual(emit.returncode, 0, emit.stderr)
            score = subprocess.run(
                [sys.executable, str(HERE / "eval_polyglot.py"),
                 "--verify-corpus",
                 "--retrieval", str(tmpdir / "retrieval_predictions.jsonl"),
                 "--cross-lang", str(tmpdir / "cross_lang_predictions.jsonl"),
                 "--p58p59", str(tmpdir / "p58p59_predictions.jsonl")],
                capture_output=True, text=True, timeout=600)
            self.assertEqual(score.returncode, 0, score.stderr)
            report = json.loads(score.stdout)
            self.assertTrue(report["verify_corpus"]["verified"])
            self.assertTrue(report["retrieval"]["passed"])
            self.assertGreaterEqual(report["retrieval"]["recall_at_10"], 0.90)
            self.assertLess(report["retrieval"]["p95_ms"], 150.0)
            self.assertTrue(report["cross_lang"]["passed"])
            self.assertEqual(report["cross_lang"]["negatives"]["false_proofs"], 0)
            self.assertGreaterEqual(report["cross_lang"]["positives"]["recall"], 0.90)
            self.assertTrue(report["p58p59"]["passed"])
            self.assertEqual(report["p58p59"]["false_blocks"], 0)
            self.assertGreaterEqual(report["p58p59"]["precision"], 0.95)
            self.assertLess(report["p58p59"]["p95_ms"], 300.0)
        finally:
            shutil.rmtree(tmpdir, ignore_errors=True)


if __name__ == "__main__":
    unittest.main()
