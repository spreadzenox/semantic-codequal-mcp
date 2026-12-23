package billing_test

import (
	"testing"

	app "example.com/billing"
)

func TestExistingParseCents(t *testing.T) {
	got, err := app.ParseCents(" 1,234.5 ")
	if err != nil || got != 123450 {
		t.Fatalf("unexpected cents: %d err=%v", got, err)
	}
	if _, err := app.ParseCents("1.234"); err == nil {
		t.Fatal("expected decimal error")
	}
}

func TestParseRefundCents(t *testing.T) {
	cases := map[string]int64{
		"-12.50": -1250,
		"12.50":  -1250,
		"0":      0,
	}
	for raw, want := range cases {
		got, err := app.ParseRefundCents(raw)
		if err != nil || got != want {
			t.Fatalf("ParseRefundCents(%q) = %d, %v; want %d", raw, got, err, want)
		}
	}
	if _, err := app.ParseRefundCents("abc"); err == nil {
		t.Fatal("expected invalid refund error")
	}
}
