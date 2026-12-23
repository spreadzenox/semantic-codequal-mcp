"""In-memory contact indexing helpers."""


def index_by_key(rows):
    """Map key -> row, keeping the last row for duplicate keys."""
    pairs = []
    for row in rows:
        replaced = False
        for index, (key, _) in enumerate(pairs):
            if key == row["key"]:
                pairs[index] = (key, row)
                replaced = True
                break
        if not replaced:
            pairs.append((row["key"], row))
    return {key: row for key, row in pairs}
