"""Taxonomy code comparison helpers."""


def common_codes(left, right):
    """Return unique codes from left present in right, preserving left order."""
    result = []
    for code in left:
        if code in right and code not in result:
            result.append(code)
    return result
