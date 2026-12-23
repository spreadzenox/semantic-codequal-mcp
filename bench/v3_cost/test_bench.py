import ast
import copy
import sys
import tempfile
import unittest
from collections import Counter
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import build_manifest as build
import oracle
import report
import run


class Corpus(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.cases, cls.results = oracle.verify()

    def test_integrity(self):
        self.assertEqual(self.cases, build.corpus())
        self.assertEqual(len({r["id"] for r in self.cases}), 1000)
        self.assertEqual(
            len({frozenset([r["before_source"], r["after_source"]]) for r in self.cases}), 1000
        )
        counts = Counter((c["stratum"], c["expected_verdict"]) for c in self.cases)
        self.assertEqual(
            counts, {(s, v): 100 for s in oracle.GROUPS for v in ("regression", "control")}
        )
        labels = {tag for c in self.cases for tag in c["edge_tags"]}
        self.assertTrue(
            {"n=0", "31/32/33", "cache", "composite_index", "extreme_selectivity"} <= labels
        )
        self.assertEqual(
            {c["primary_unit"] for c in self.cases},
            {
                "cpu_ops",
                "peak_ram_bytes",
                "alloc_volume_bytes",
                "db_roundtrips",
                "http_roundtrips",
                "sql_rows_scanned",
            },
        )
        self.assertTrue(all("expected_verdict" not in c for c in run.inputs()))

    def test_depths_and_sizes(self):
        depths = Counter()
        for c in self.cases:
            self.assertIn(c["contract"]["sizes"], [build.SIZES, build.SIZES[:-1]])
            for side in ("before", "after"):
                tree = ast.parse(c[side + "_source"])
                if c["stratum"] == "io_chains":
                    hops = [fn.name for fn in tree.body if fn.name.startswith("hop")]
                    self.assertEqual(hops, [f"hop{i + 1}" for i in range(c["hop_depth"])])
            if c["stratum"] == "io_chains":
                depths[c["hop_depth"]] += 1
        self.assertEqual(depths, {d: 40 for d in (1, 2, 5, 20, 100)})

    def test_primary_direction(self):
        for c in self.cases:
            unit = c["primary_unit"]
            cells = self.results[c["id"]]["cells"]
            maxima = {
                v["side"]: max(s[unit] for s in v["samples"])
                for v in cells
                if v["n"] == max(c["contract"]["sizes"])
            }
            if c["expected_verdict"] == "regression":
                self.assertGreater(maxima["after"], maxima["before"], c["id"])
            else:
                self.assertLessEqual(maxima["after"], maxima["before"], c["id"])

    def test_instrumented_visits(self):
        # Independent check on the frozen fixture. Each matching id joins once.
        from functools import lru_cache

        @lru_cache(None)
        def matches(n, family):
            predicates = {
                "primary": lambda x: x == 1,
                "single": lambda x: x % 64 == 2,
                "composite": lambda x: x % 64 == 1 and x * 3 == 3,
                "range": lambda x: x % 64 == 2 and 5 <= x * 3 <= 800,
                "partial": lambda x: x % 64 < 3 and x * 3 == 0,
                "expression": lambda x: x == 0,
                "absent": lambda x: x == 100001,
                "disjunction": lambda x: x % 64 in (1, 5, 8),
                "prefix": lambda x: x < 8,
                "tail": lambda x: x >= 9990,
            }
            return sum(map(predicates[family], range(n)))

        access = {
            (r["id"], r["side"]): r["plan"][0][3].split()[0]
            for r in oracle.read(build.ROOT / "plans/sqlite.jsonl")
        }
        self.assertEqual(Counter(access.values()), {"SEARCH": 200, "SCAN": 200})
        for c in self.cases:
            if c["stratum"] != "sql":
                continue
            for cell in self.results[c["id"]]["cells"]:
                n = cell["n"]
                hits = matches(n, c["family"])
                visits = n if access[c["id"], cell["side"]] == "SCAN" else hits
                if "join" in c["edge_tags"]:
                    visits += hits
                for sample in cell["samples"]:
                    self.assertEqual(sample["sql_rows_scanned"], visits, c["id"])

    def test_driver_roundtrips(self):
        for c in self.cases:
            if c["family"] not in ("n_plus_one_http", "n_plus_one_db"):
                continue
            for cell in self.results[c["id"]]["cells"]:
                repeated = (cell["side"] == "after") == (c["expected_verdict"] == "regression")
                expected = 1 + cell["n"] if repeated else 1
                for sample in cell["samples"]:
                    self.assertEqual(sample[c["primary_unit"]], expected)

    def test_digest_and_cell_corruption(self):
        with tempfile.TemporaryDirectory(dir=build.ROOT) as folder:
            root = Path(folder)
            (root / "plans").mkdir()
            for f in oracle.FILES + ["oracle_manifest.json"]:
                (root / f).write_bytes((build.ROOT / f).read_bytes())
            with (root / oracle.FILES[1]).open("a") as f:
                f.write(" ")
            with self.assertRaisesRegex(ValueError, "digests"):
                oracle.verify(root)
        rows = list(self.results.values())
        rows[0] = copy.deepcopy(rows[0])
        rows[0]["cells"][0]["samples"].pop()
        with self.assertRaises(ValueError):
            oracle.validate(self.cases, rows)

    def predictions(self, miss=0, alerts=0):
        for c in self.cases:
            p = run.dummy(c)
            p["verdict"] = c["expected_verdict"]
            if p["verdict"] == "regression" and miss:
                p["verdict"] = "control"
                miss -= 1
            elif p["verdict"] == "control" and alerts:
                p["verdict"] = "regression"
                alerts -= 1
            for v in self.results[c["id"]]["cells"]:
                p["predicted_bounds"][v["side"]][str(v["n"])] = {
                    u: max(s[u] for s in v["samples"]) for u in c["contract"]["units"]
                }
            yield p

    def test_thresholds(self):
        for missed, alerts, gate in [(25, 5, "PASS"), (26, 0, "FAIL"), (0, 6, "FAIL")]:
            result = report.evaluate(self.cases, self.results, self.predictions(missed, alerts))
            self.assertEqual(result["gate"], gate)
            self.assertEqual(result["overall"]["tp"], 500 - missed)
            self.assertEqual(result["overall"]["fp"], alerts)

    def test_underestimate_and_unknowns(self):
        predictions = list(self.predictions())
        c = next(c for c in self.cases if c["stratum"] == "sql")
        p = next(p for p in predictions if p["id"] == c["id"])
        cell = p["predicted_bounds"]["before"]["0"]
        cell["db_roundtrips"] -= 1
        result = report.evaluate(self.cases, self.results, predictions)
        self.assertEqual(result["gate"], "FAIL")
        self.assertEqual(result["underestimations"], 1)
        self.assertEqual(result["counterexamples"][0]["n"], 0)
        del cell["db_roundtrips"]
        self.assertEqual(
            report.evaluate(self.cases, self.results, predictions)["missing_bounds"], 1
        )
        cell["db_roundtrips"] = 1
        for rows in [
            predictions[:-1],
            predictions + [p],
            [dict(p, verdict="unknown") if x is p else x for x in predictions],
        ]:
            self.assertEqual(report.evaluate(self.cases, self.results, rows)["gate"], "FAIL")


if __name__ == "__main__":
    unittest.main()
