"""Order-preserving sequence utilities."""


def unique_preserve_order(items):
    """Return unique items in first-seen order."""
    result = []
    for item in items:
        if item not in result:
            result.append(item)
    return result
