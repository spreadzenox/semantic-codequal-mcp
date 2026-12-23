`CommonCodes` scans both slices with nested loops for every code.

Optimize it to call `key` a bounded number of times using hash-based sets, returning unique codes from `left` that exist in `right` in first-seen left order. The key-call budget tests must pass.
