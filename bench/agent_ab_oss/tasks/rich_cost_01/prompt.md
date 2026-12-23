Add `rich/markup_join.py` implementing `render_plain_lines(chunks: list[str], sep: str = '\n') -> str`.

Requirements:
- Concatenate all strings in `chunks` separated by `sep` (skip empty strings).
- Return `""` if no non-empty chunks are present.
- Keep the change minimal and scoped to `rich/markup_join.py`.
