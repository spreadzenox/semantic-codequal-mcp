Add `playhouse/page_bounds.py` implementing `build_limit_offset(page: int, per_page: int, max_per_page: int = 100) -> tuple[int, int]`.

Requirements:
- Clamp `page` to at least 1 and `per_page` to `[1, max_per_page]`.
- Return `(limit, offset)` where `offset = (page - 1) * limit`.
- Keep the change minimal and scoped to `playhouse/page_bounds.py`.
