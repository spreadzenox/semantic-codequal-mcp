import unittest

from textkit import reading_time_seconds, tokenize_words


class ReadingTimeTests(unittest.TestCase):
    def test_existing_tokenizer(self):
        self.assertEqual(tokenize_words("Don't stop, it's a test!"), ["don't", "stop", "it's", "test"])

    def test_reading_time_uses_word_rules(self):
        self.assertEqual(reading_time_seconds(""), 1)
        self.assertEqual(reading_time_seconds("too short"), 1)
        text = " ".join(f"word{i}" for i in range(600))
        self.assertEqual(reading_time_seconds(text), 3)
        with self.assertRaises(ValueError):
            reading_time_seconds(None)


if __name__ == "__main__":
    unittest.main()
