def squares(items, limit):
    v = limit
    result = [v * v for v in items if v <= limit]
    return v, result
