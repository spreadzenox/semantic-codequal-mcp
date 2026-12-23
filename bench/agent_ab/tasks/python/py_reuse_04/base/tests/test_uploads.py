import unittest

from vault import safe_relative_path, upload_key


class UploadKeyTests(unittest.TestCase):
    def test_existing_safe_path(self):
        self.assertEqual(safe_relative_path(" ./reports/./2024.csv "), "reports/2024.csv")
        with self.assertRaises(ValueError):
            safe_relative_path("../secret")

    def test_upload_key_normalizes_and_rejects(self):
        self.assertEqual(upload_key(" ./2024/receipts ", " invoice-01.pdf "), "uploads/2024/receipts/invoice-01.pdf")
        with self.assertRaises(ValueError):
            upload_key("2024", "../evil.txt")
        with self.assertRaises(ValueError):
            upload_key("2024", "sub/file.txt")
        with self.assertRaises(ValueError):
            upload_key("/abs", "file.txt")
        with self.assertRaises(ValueError):
            upload_key("bad folder", "file.txt")


if __name__ == "__main__":
    unittest.main()
