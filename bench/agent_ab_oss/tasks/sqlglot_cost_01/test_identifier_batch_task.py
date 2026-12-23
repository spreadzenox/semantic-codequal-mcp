import unittest

from sqlglot.optimizer.identifier_batch import filter_unique_identifiers


class TestIdentifierBatch(unittest.TestCase):
    def test_basic(self):
        self.assertEqual(
            filter_unique_identifiers(["a", "b", "a", "c", "b", "d"], ["b"]),
            ["a", "c", "d"],
        )

    def test_empty(self):
        self.assertEqual(filter_unique_identifiers([], ["x"]), [])
