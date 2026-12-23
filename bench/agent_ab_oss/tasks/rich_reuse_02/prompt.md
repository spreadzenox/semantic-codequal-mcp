Add `rich/flag_resolver.py` implementing `resolve_flag(*candidates: bool | None) -> bool`.

Requirements:
- Require at least one candidate (raise AssertionError if empty).
- Return the first non-`None` boolean value, or `False` if every candidate is `None`.
- Keep the change minimal and scoped to `rich/flag_resolver.py`.
