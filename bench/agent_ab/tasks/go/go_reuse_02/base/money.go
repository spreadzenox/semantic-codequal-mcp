package billing

import (
	"errors"
	"strconv"
	"strings"
)

// ParseCents parses a decimal money string into integer cents.
func ParseCents(raw string) (int64, error) {
	trimmed := strings.TrimSpace(raw)
	if trimmed == "" {
		return 0, errors.New("amount is empty")
	}
	negative := strings.HasPrefix(trimmed, "-")
	if negative {
		trimmed = strings.TrimPrefix(trimmed, "-")
	}
	trimmed = strings.ReplaceAll(trimmed, ",", "")
	parts := strings.Split(trimmed, ".")
	if len(parts) > 2 {
		return 0, errors.New("invalid decimal amount")
	}
	whole, err := strconv.ParseInt(parts[0], 10, 64)
	if err != nil || whole < 0 {
		return 0, errors.New("invalid whole amount")
	}
	var frac int64
	if len(parts) == 2 {
		digits := parts[1]
		if len(digits) > 2 {
			return 0, errors.New("too many decimal places")
		}
		for len(digits) < 2 {
			digits += "0"
		}
		frac, err = strconv.ParseInt(digits, 10, 64)
		if err != nil {
			return 0, errors.New("invalid fraction")
		}
	}
	total := whole*100 + frac
	if negative {
		total = -total
	}
	return total, nil
}
