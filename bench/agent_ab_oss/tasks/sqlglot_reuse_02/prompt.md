Add `sqlglot/optimizer/alias_pool.py` implementing `allocate_alias(existing: set[str] | list[str], desired: str) -> str`.

Requirements:
- If `desired` is not already in `existing`, return `desired` unchanged.
- Otherwise append `_2`, `_3`, ... until an unused name is found and return it.
- Do not mutate `existing`.
- Keep the change minimal and scoped to `sqlglot/optimizer/alias_pool.py`.
