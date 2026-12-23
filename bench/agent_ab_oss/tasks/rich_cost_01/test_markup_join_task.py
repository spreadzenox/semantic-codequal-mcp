import unittest

from rich.markup_join import render_plain_lines


class TestMarkupJoin(unittest.TestCase):
    def test_basic(self):
        self.assertEqual(render_plain_lines(["a", "", "b", "c"], "|"), "a|b|c")
        self.assertEqual(render_plain_lines(["", ""]), "")
