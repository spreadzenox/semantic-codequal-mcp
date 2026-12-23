`IndexRows` calls the id extractor quadratically while resolving duplicate rows.

Replace it with a single pass calling `id` once per row and keeping the last row for duplicate IDs. The key-call budget tests must pass.
