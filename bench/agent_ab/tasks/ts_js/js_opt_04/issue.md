`countByCategory` repeatedly scans arrays to find categories and then rescans rows per category.

Replace it with a single pass using an object/map accumulator returning `{category: count}`. The test suite includes a scan-budget contract.
