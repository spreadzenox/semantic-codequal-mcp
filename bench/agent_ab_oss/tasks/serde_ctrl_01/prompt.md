Add `serde_core/src/private/depth_check.rs` exposing `pub fn enter_depth(current: usize, limit: usize) -> Option<usize>`.

Requirements:
- Return `Some(current + 1)` when `current < limit`, otherwise `None`.
- Avoid integer overflow when `current == usize::MAX`.
- Keep the change minimal and scoped to `serde_core/src/private/depth_check.rs`.
