package ledgersummary_test

import (
	"testing"

	app "example.com/ledgersummary"
)

func TestExistingSummarize(t *testing.T) {
	txns := []app.Transaction{
		{ID: 1, Currency: "USD", AmountCents: 1200, Status: "posted"},
		{ID: 2, Currency: "USD", AmountCents: 800, Status: "declined"},
		{ID: 3, Currency: "EUR", AmountCents: 500, Status: "posted"},
	}
	got := app.Summarize(txns)
	if got["USD"].Count != 2 || got["USD"].TotalCents != 2000 || got["EUR"].Count != 1 {
		t.Fatalf("unexpected summary: %+v", got)
	}
}

func TestSummarizeFiltered(t *testing.T) {
	txns := []app.Transaction{
		{ID: 1, Currency: "USD", AmountCents: 1200, Status: "posted"},
		{ID: 2, Currency: "USD", AmountCents: 800, Status: "declined"},
		{ID: 3, Currency: "EUR", AmountCents: 500, Status: "posted"},
	}
	got, err := app.SummarizeFiltered(txns, "USD", false)
	if err != nil {
		t.Fatal(err)
	}
	if len(got) != 1 || got["USD"].Count != 1 || got["USD"].TotalCents != 1200 {
		t.Fatalf("unexpected filtered summary: %+v", got)
	}
	if _, err := app.SummarizeFiltered(txns, "", true); err == nil {
		t.Fatal("expected currency error")
	}
}
