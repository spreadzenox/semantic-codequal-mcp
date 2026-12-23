`unique_preserve_order` has become a hot path when de-duplicating event IDs, and the current nested membership scan is too slow for large streams.

Optimize it to use hash-based membership while preserving the first occurrence order. The input contains hashable items. Existing tests and the operation-budget contract in `tests/test_sequences.py` must pass.
