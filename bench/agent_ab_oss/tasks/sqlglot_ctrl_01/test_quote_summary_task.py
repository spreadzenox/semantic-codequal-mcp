import unittest

from sqlglot.dialects.quote_summary import summarize_quoted_spans


class TestQuoteSummary(unittest.TestCase):
    def test_balanced_and_unclosed(self):
        self.assertEqual(summarize_quoted_spans('a "b" c "d"'), {"pairs": 2, "unclosed": 0})
        self.assertEqual(summarize_quoted_spans('a "b'), {"pairs": 0, "unclosed": 1})
        self.assertEqual(summarize_quoted_spans(r'a "b\"c"'), {"pairs": 1, "unclosed": 0})
