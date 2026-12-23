Add `middleware/accept_lang.go` in package `middleware` implementing `PrimaryAcceptLanguage(header string) string`.

Requirements:
- Return the first non-empty language tag from a comma-separated `Accept-Language` header, stripping any `;q=...` parameter and surrounding spaces, lowercased.
- Return `""` if empty.
- Keep the change minimal and scoped to `middleware/accept_lang.go`.
