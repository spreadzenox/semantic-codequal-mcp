import unittest

from rich.padding_util import clamp_padding


class TestPaddingUtil(unittest.TestCase):
    def test_bounds(self):
        self.assertEqual(clamp_padding(-3, 10), 0)
        self.assertEqual(clamp_padding(4, 10), 4)
        self.assertEqual(clamp_padding(25, 10), 10)
        self.assertEqual(clamp_padding(5, -2), 0)
