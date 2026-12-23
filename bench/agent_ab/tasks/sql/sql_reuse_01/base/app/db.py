"""Database query helpers for the support desk."""


def escape_like_term(term: str) -> str:
    """Return a safe contains-pattern for SQLite LIKE ... ESCAPE '\\'."""
    if not isinstance(term, str):
        raise ValueError("term must be a string")
    cleaned = term.strip()
    if not cleaned:
        raise ValueError("term is empty")
    escaped = []
    for char in cleaned:
        if char in ("\\", "%", "_"):
            escaped.append("\\")
        escaped.append(char)
    return "%" + "".join(escaped) + "%"
