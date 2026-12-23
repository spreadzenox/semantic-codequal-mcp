`common_codes` scans slices linearly inside nested loops.

Optimize it to use hash-based membership with bounded key calls and return unique codes from `left` present in `right`, preserving left order. The key-call budget tests must pass.
