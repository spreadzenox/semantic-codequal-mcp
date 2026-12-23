`CountByCategory` calls the category extractor in nested repeated scans.

Optimize it to call `category` once per row and build counts in one pass with a map. The key-call budget tests must pass.
