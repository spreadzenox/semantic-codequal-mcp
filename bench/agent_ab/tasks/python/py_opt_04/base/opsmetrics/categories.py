"""Metrics aggregation helpers."""


def count_by_category(rows):
    """Return category -> count for rows with a 'category' field."""
    categories = []
    for row in rows:
        if row["category"] not in categories:
            categories.append(row["category"])
    result = {}
    for category in categories:
        total = 0
        for row in rows:
            if row["category"] == category:
                total += 1
        result[category] = total
    return result
