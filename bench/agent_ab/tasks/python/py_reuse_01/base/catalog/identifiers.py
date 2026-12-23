"""Identifier normalization helpers for catalog records."""


def canonicalize_sku(raw: str) -> str:
    """Return the canonical SKU form shared by imports and search."""
    if not isinstance(raw, str):
        raise ValueError("sku must be text")
    cleaned = raw.strip().lower()
    if not cleaned:
        raise ValueError("sku is empty")
    out = []
    previous_dash = False
    for ch in cleaned:
        if ch.isalnum():
            out.append(ch)
            previous_dash = False
        elif ch in "-_/ .":
            if not previous_dash:
                out.append("-")
                previous_dash = True
    normalized = "".join(out).strip("-")
    if not normalized:
        raise ValueError("sku has no usable characters")
    return normalized.upper()
