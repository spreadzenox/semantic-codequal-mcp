Add `serde_core/src/private/alloc_hint.rs` exposing `pub fn safe_vec_capacity<T>(hint: Option<usize>) -> usize`.

Requirements:
- Cap initial preallocation bytes at 1 MiB (`1024 * 1024`).
- Return `0` for zero-sized types `T` or when `hint` is `None`.
- Otherwise return `min(hint, (1024 * 1024) / size_of::<T>())`.
- Keep the change minimal and scoped to `serde_core/src/private/alloc_hint.rs`.
