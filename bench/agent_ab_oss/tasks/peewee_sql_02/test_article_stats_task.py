import sqlite3
import unittest

from playhouse.article_stats import articles_with_tag_counts


class TestArticleStats(unittest.TestCase):
    def test_counts(self):
        conn = sqlite3.connect(":memory:")
        conn.execute("CREATE TABLE articles (id INTEGER PRIMARY KEY, title TEXT NOT NULL)")
        conn.execute("CREATE TABLE article_tags (article_id INTEGER NOT NULL, tag TEXT NOT NULL)")
        conn.executemany("INSERT INTO articles VALUES (?, ?)", [(1, "One"), (2, "Two")])
        conn.executemany("INSERT INTO article_tags VALUES (?, ?)", [(1, "sql"), (1, "py")])
        self.assertEqual(
            articles_with_tag_counts(conn),
            [{"id": 1, "title": "One", "tag_count": 2}, {"id": 2, "title": "Two", "tag_count": 0}],
        )
