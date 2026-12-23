"""Pagination helpers for audit queries."""


def normalize_page_bounds(page, page_size, max_page_size=100):
    if not isinstance(page, int) or isinstance(page, bool):
        raise ValueError("page must be an integer")
    if not isinstance(page_size, int) or isinstance(page_size, bool):
        raise ValueError("page_size must be an integer")
    if page < 1:
        raise ValueError("page must be at least 1")
    if page_size < 1 or page_size > max_page_size:
        raise ValueError("page_size must be between 1 and max_page_size")
    limit = page_size
    offset = (page - 1) * page_size
    return limit, offset
