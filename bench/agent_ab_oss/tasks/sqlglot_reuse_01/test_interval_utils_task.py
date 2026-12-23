import unittest

from sqlglot.optimizer.interval_utils import coalesce_intervals


class TestIntervalUtils(unittest.TestCase):
    def test_empty(self):
        self.assertEqual(coalesce_intervals([]), [])

    def test_overlap_and_touch(self):
        raw = [(5, 8), (1, 3), (3, 6), (10, 12)]
        self.assertEqual(coalesce_intervals(raw), [(1, 8), (10, 12)])
        self.assertEqual(raw, [(5, 8), (1, 3), (3, 6), (10, 12)])

    def test_contained(self):
        self.assertEqual(coalesce_intervals([(1, 10), (2, 4), (3, 9)]), [(1, 10)])
