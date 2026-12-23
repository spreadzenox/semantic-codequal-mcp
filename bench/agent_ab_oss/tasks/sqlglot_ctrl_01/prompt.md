Add `sqlglot/dialects/quote_summary.py` implementing `summarize_quoted_spans(text: str, quote: str = '"') -> dict[str, int]`.

Requirements:
- Count non-overlapping pairs of `quote` characters in `text` (ignore escaped `\\` + quote).
- Return `{"pairs": count, "unclosed": 0 or 1}`.
- Keep the change minimal and scoped to `sqlglot/dialects/quote_summary.py`.
