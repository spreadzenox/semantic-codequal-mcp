`count_by_category` calls the category closure in repeated scans over rows and categories.

Optimize it to call `category` once per row and count categories in one pass with a hash map. The key-call budget tests must pass.
