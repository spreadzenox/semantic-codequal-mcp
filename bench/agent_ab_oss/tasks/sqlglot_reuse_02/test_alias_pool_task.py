import unittest

from sqlglot.optimizer.alias_pool import allocate_alias


class TestAliasPool(unittest.TestCase):
    def test_unused(self):
        self.assertEqual(allocate_alias({"a", "b"}, "c"), "c")

    def test_collisions(self):
        taken = {"col", "col_2", "col_3"}
        self.assertEqual(allocate_alias(taken, "col"), "col_4")
        self.assertEqual(taken, {"col", "col_2", "col_3"})
