Add `sqlglot/optimizer/interval_utils.py` implementing `coalesce_intervals(intervals: list[tuple[int, int]]) -> list[tuple[int, int]]`.

Requirements:
- Return `[]` when `intervals` is empty.
- Sort intervals by `(start, end)` and combine any intervals that overlap or touch (`start <= prev_end`) into `(prev_start, max(prev_end, end))`.
- Do not mutate the caller's list.
- Keep the change minimal and scoped to `sqlglot/optimizer/interval_utils.py`.
