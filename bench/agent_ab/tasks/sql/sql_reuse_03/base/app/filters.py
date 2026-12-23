"""SQL filter builders for inventory reports."""

_ALLOWED_COLUMNS = {"created_at", "updated_at", "issued_on"}


def build_date_range_clause(column, start, end):
    if column not in _ALLOWED_COLUMNS:
        raise ValueError("unsupported column")
    if not isinstance(start, str) or not isinstance(end, str):
        raise ValueError("dates must be strings")
    if len(start) != 10 or len(end) != 10:
        raise ValueError("dates must be ISO days")
    if start > end:
        raise ValueError("start must not be after end")
    clauses = []
    params = []
    clauses.append(f"{column} >= ?")
    params.append(start)
    clauses.append(f"{column} <= ?")
    params.append(end)
    return " AND ".join(clauses), params
