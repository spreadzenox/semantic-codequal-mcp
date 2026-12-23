Add `serde_core/src/private/preview_esc.rs` exposing `pub fn escape_control_preview(s: &str, max_chars: usize) -> String`.

Requirements:
- Take at most `max_chars` characters from `s`.
- Replace ASCII control characters (`ch.is_ascii_control()`) with `'?'`.
- Keep the change minimal and scoped to `serde_core/src/private/preview_esc.rs`.
