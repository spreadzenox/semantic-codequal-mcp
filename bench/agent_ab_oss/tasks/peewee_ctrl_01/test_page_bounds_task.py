import unittest

from playhouse.page_bounds import build_limit_offset


class TestPageBounds(unittest.TestCase):
    def test_bounds(self):
        self.assertEqual(build_limit_offset(1, 20), (20, 0))
        self.assertEqual(build_limit_offset(3, 25), (25, 50))
        self.assertEqual(build_limit_offset(0, 500, 100), (100, 0))
        self.assertEqual(build_limit_offset(2, -5, 100), (1, 1))
