package catalog

import (
	"errors"
	"strings"
	"unicode"
)

// CanonicalizeSKU normalizes a product identifier for indexing and lookup.
func CanonicalizeSKU(raw string) (string, error) {
	cleaned := strings.ToLower(strings.TrimSpace(raw))
	if cleaned == "" {
		return "", errors.New("sku is empty")
	}
	var out strings.Builder
	lastDash := false
	for _, r := range cleaned {
		if unicode.IsLetter(r) || unicode.IsDigit(r) {
			out.WriteRune(r)
			lastDash = false
		} else if r == '-' || r == '_' || r == '/' || r == '.' || unicode.IsSpace(r) {
			if !lastDash && out.Len() > 0 {
				out.WriteByte('-')
				lastDash = true
			}
		}
	}
	result := strings.Trim(out.String(), "-")
	if result == "" {
		return "", errors.New("sku has no usable characters")
	}
	return strings.ToUpper(result), nil
}
