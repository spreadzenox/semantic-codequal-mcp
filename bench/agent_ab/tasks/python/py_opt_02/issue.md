`index_by_key` in `contactbook/indexer.py` currently scans an accumulating pair list for every row and is O(n^2) for large contact exports.

Replace the quadratic comparison loop with a single-pass hash lookup, keeping the last row for duplicate keys. The test suite includes an operation-budget contract that must pass.
