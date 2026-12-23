package textutil

import (
	"errors"
	"strings"
	"unicode"
)

// Slugify normalizes display text into a URL-safe slug.
func Slugify(input string) (string, error) {
	trimmed := strings.ToLower(strings.TrimSpace(input))
	if trimmed == "" {
		return "", errors.New("input is empty")
	}
	var out strings.Builder
	dash := false
	for _, r := range trimmed {
		if unicode.IsLetter(r) || unicode.IsDigit(r) {
			out.WriteRune(r)
			dash = false
		} else if !dash && out.Len() > 0 {
			out.WriteByte('-')
			dash = true
		}
	}
	slug := strings.Trim(out.String(), "-")
	if slug == "" {
		return "", errors.New("input has no usable characters")
	}
	return slug, nil
}
