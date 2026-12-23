package middleware

import "testing"

func TestFormatRetryAfterTask(t *testing.T) {
	if got := FormatRetryAfter(-5); got != "0" {
		t.Fatalf("got %q", got)
	}
	if got := FormatRetryAfter(42); got != "42" {
		t.Fatalf("got %q", got)
	}
}
