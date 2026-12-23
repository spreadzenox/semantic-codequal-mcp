Add `sqlglot/optimizer/identifier_batch.py` implementing `filter_unique_identifiers(candidates: list[str], blocked: list[str]) -> list[str]`.

Requirements:
- Return the strings from `candidates` that are not present in `blocked`, preserving first-seen order and removing duplicates.
- Keep the change minimal and scoped to `sqlglot/optimizer/identifier_batch.py`.
