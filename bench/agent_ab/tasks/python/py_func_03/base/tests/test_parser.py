import unittest

from querylang.parser import parse_filters


class FilterParserTests(unittest.TestCase):
    def test_existing_simple_filters(self):
        self.assertEqual(parse_filters("a=1, b = two"), {"a": "1", "b": "two"})
        self.assertEqual(parse_filters("  "), {})
        with self.assertRaises(ValueError):
            parse_filters("broken")

    def test_quoted_values(self):
        self.assertEqual(
            parse_filters('name="Doe, Jane", tag="x=y", plain=ok'),
            {"name": "Doe, Jane", "tag": "x=y", "plain": "ok"},
        )
        self.assertEqual(parse_filters('note="say \\"hi\\""'), {"note": 'say "hi"'})
        with self.assertRaises(ValueError):
            parse_filters('name="unterminated')


if __name__ == "__main__":
    unittest.main()
