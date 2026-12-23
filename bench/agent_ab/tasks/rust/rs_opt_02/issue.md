`index_rows` calls the id closure quadratically while resolving the last index for duplicate rows.

Replace it with a single pass that calls `id` once per row and maps each id to its last index. The key-call budget tests must pass.
