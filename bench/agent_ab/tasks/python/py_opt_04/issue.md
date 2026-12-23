`count_by_category` recomputes categories with repeated full scans and is too slow for high-volume metric batches.

Replace it with a single-pass hash-counting implementation returning `{category: count}`. The test suite's operation-budget contract must still pass.
