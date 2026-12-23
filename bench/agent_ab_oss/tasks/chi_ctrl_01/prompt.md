Add `middleware/retry_after.go` in package `middleware` implementing `FormatRetryAfter(seconds int) string`.

Requirements:
- Clamp negative values to `0` and return the decimal integer string.
- Keep the change minimal and scoped to `middleware/retry_after.go`.
