Add `middleware/qvalue_check.go` in package `middleware` implementing `CheckQValue(param string) (positive, valid bool)`.

Requirements:
- Parse an RFC-style HTTP quality parameter `q=<value>` (case-insensitive `q`/`Q`, optional spaces/tabs around key and value).
- Accept `0` or `1` with up to 3 decimal digits (`1` may only have zero fractional digits).
- Return `(positive, valid)` where `positive` is true iff the parsed weight is `> 0`.
- Keep the change minimal and scoped to `middleware/qvalue_check.go`.
