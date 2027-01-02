"""What would teach the judge of families the wrong thing, on made-up rows."""
import json
import tempfile
import unittest
from pathlib import Path

import numpy as np

import train_settle as t


def row(name, **more):
    return dict(id=name, repo="r", kind="region", numbers=[0.0] * len(t.names()), before=0.5, weight=1.0, said=[["a", 1, "useful"]]) | more


class Settle(unittest.TestCase):
    def rows(self, *rows):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder, "rows.jsonl")
            path.write_text("".join(json.dumps(r) + "\n" for r in rows))
            return t.read(path)

    def test_one_id_is_one_family(self):
        with self.assertRaises(ValueError):
            self.rows(row("x"), row("x", repo="s"))

    def test_an_answer_is_that_of_its_family(self):
        d = t.Data(self.rows(row("b", said=[["s", 2, "minor"], ["r", 1, "useful"]]), row("a", said=[["s", 1, "useful"]])))
        self.assertEqual(d.true.tolist(), [1.0, 0.5])
        self.assertEqual(d.sessions, ["r", "s"])

    def test_the_limit_is_the_lowest_that_holds(self):
        rows = [row(f"{n:02}", said=[["s", n, "useful" if n < 8 else "minor"]]) for n in range(20)]
        d, p = t.Data(self.rows(*rows)), np.linspace(0.9, 0.1, 20)
        self.assertAlmostEqual(t.limit(d, p), p[9])
        self.assertIsNone(t.limit(d, p[::-1]))


if __name__ == "__main__":
    unittest.main()
