import unittest

from rich.layout_clip import partition_line


class TestLayoutClip(unittest.TestCase):
    def test_ascii(self):
        self.assertEqual(partition_line("abcdef", 3), ("abc", "def"))

    def test_wide_char_boundary(self):
        left, right = partition_line("a界b", 2)
        self.assertEqual(left, "a ")
        self.assertEqual(right, " b")
