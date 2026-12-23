"""Query filter parser."""


def parse_filters(expression: str) -> dict[str, str]:
    """Parse comma-separated key=value filters.

    Values are trimmed; an empty expression returns {}. Rejects entries
    without '=' and empty keys.
    """
    result = {}
    if expression.strip() == "":
        return result
    for entry in expression.split(","):
        part = entry.strip()
        if "=" not in part:
            raise ValueError(f"invalid filter entry: {entry!r}")
        key, value = part.split("=", 1)
        key = key.strip()
        value = value.strip()
        if not key:
            raise ValueError("empty filter key")
        result[key] = value
    return result
