import unittest

from playhouse.report_fmt import format_elapsed


class TestReportFmt(unittest.TestCase):
    def test_zero(self):
        self.assertEqual(format_elapsed(0), "0 seconds")

    def test_composite(self):
        self.assertEqual(format_elapsed(3665), "1 hour, 1 minute, 5 seconds")
        self.assertEqual(format_elapsed(172800 + 120, " "), "2 days 2 minutes")
