"""Tokenization helpers for the content pipeline."""

import re

_WORD_RE = re.compile(r"[A-Za-z0-9']+")


def tokenize_words(text: str) -> list[str]:
    """Split text into normalized lowercase word tokens."""
    if not isinstance(text, str):
        raise ValueError("text must be a string")
    words = []
    for match in _WORD_RE.finditer(text.lower()):
        token = match.group(0).strip("'")
        if len(token) >= 2:
            words.append(token)
    return words
