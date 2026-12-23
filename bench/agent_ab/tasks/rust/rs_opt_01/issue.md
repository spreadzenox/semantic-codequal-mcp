`unique_by` in `src/dedupe.rs` calls the key closure inside a quadratic nested loop.

Optimize it to call `key` once per item using hash-based deduplication while returning unique items in first-seen order. The key-call budget test must pass.
