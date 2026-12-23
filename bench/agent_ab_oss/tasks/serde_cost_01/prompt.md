Add `serde_core/src/private/key_dedup.rs` exposing `pub fn dedup_keys<'a>(keys: &[&'a str]) -> Vec<&'a str>`.

Requirements:
- Return unique string slices preserving first-seen order.
- Keep the change minimal and scoped to `serde_core/src/private/key_dedup.rs`.
