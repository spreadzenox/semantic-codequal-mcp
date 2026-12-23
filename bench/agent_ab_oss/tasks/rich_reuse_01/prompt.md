Add `rich/layout_clip.py` implementing `partition_line(line: str, column: int) -> tuple[str, str]`.

Requirements:
- Split `line` at terminal cell column `column` (double-width characters split across the boundary become two spaces).
- Return `(left_part, right_part)`.
- Keep the change minimal and scoped to `rich/layout_clip.py`.
