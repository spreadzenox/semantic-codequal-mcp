`uniquePreserveOrder` currently uses repeated linear `includes` scans and is too slow for large event streams.

Optimize it with hash-based membership while preserving first-seen order. The test suite checks both correctness and the absence of linear includes scans.
