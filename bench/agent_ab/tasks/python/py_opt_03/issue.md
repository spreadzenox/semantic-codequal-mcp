`common_codes` compares taxonomies by repeatedly scanning lists and is slow on large catalogs.

Optimize it to use hashed membership while returning unique codes from `left` that exist in `right`, preserving their first-seen order from `left`. The operation-budget test in `tests/test_codes.py` must pass.
