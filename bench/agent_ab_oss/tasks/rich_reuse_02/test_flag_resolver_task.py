import unittest

from rich.flag_resolver import resolve_flag


class TestFlagResolver(unittest.TestCase):
    def test_first_non_none(self):
        self.assertTrue(resolve_flag(None, True, False))
        self.assertFalse(resolve_flag(None, False, True))
        self.assertFalse(resolve_flag(None, None))

    def test_empty_raises(self):
        with self.assertRaises(AssertionError):
            resolve_flag()
