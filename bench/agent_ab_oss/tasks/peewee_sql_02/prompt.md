Add `playhouse/article_stats.py` implementing `articles_with_tag_counts(conn: sqlite3.Connection) -> list[dict]`.

Schema:
- `articles(id INTEGER PRIMARY KEY, title TEXT NOT NULL)`
- `article_tags(article_id INTEGER NOT NULL, tag TEXT NOT NULL)`

Requirements:
- Return one dict per article ordered by `articles.id ASC`: `{"id": int, "title": str, "tag_count": int}` (articles without tags have `tag_count: 0`).
- Keep the change minimal and scoped to `playhouse/article_stats.py`.
