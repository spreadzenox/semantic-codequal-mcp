`UniqueBy` in `dedupe.go` calls the key function inside a quadratic nested scan.

Optimize it to call `key` once per input item and use hash-based deduplication while returning unique items in first-seen order. The key-call budget test must pass.
