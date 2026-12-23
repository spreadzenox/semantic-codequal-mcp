"""Safe relative path handling for vault uploads."""

import re

_ALLOWED = re.compile(r"^[A-Za-z0-9._-]+$")


def safe_relative_path(name: str) -> str:
    if not isinstance(name, str) or not name.strip():
        raise ValueError("path is empty")
    candidate = name.strip().replace("\\", "/")
    if candidate.startswith("/"):
        raise ValueError("absolute paths are not allowed")
    parts = []
    for part in candidate.split("/"):
        if part in ("", "."):
            continue
        if part == "..":
            raise ValueError("parent traversal is not allowed")
        if not _ALLOWED.match(part):
            raise ValueError("path contains unsupported characters")
        parts.append(part)
    if not parts:
        raise ValueError("path is empty")
    return "/".join(parts)
