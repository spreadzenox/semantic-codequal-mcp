import unittest

from billing import clamp_report_range, export_window


class ExportWindowTests(unittest.TestCase):
    def test_existing_clamp(self):
        self.assertEqual(
            clamp_report_range("2021-01-01", "2021-03-01", "2020-01-01", "2030-12-31"),
            ("2021-01-01", "2021-03-01"),
        )

    def test_export_window_clamps_to_export_bounds(self):
        self.assertEqual(export_window("2018-05-01", "2032-02-01"), ("2020-01-01", "2030-12-31"))
        self.assertEqual(export_window("2024-02-01", "2024-02-29"), ("2024-02-01", "2024-02-29"))
        with self.assertRaises(ValueError):
            export_window("2024-03-01", "2024-02-01")
        with self.assertRaises(ValueError):
            export_window("2031-01-01", "2031-02-01")


if __name__ == "__main__":
    unittest.main()
