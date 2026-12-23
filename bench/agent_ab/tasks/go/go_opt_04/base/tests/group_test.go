package groupkit_test

import (
	"testing"

	app "example.com/groupkit"
)

func TestCountByCategory(t *testing.T) {
	rows := []app.Row{{Category: "a"}, {Category: "b"}, {Category: "a"}}
	calls := 0
	category := func(row app.Row) string { calls++; return row.Category }
	got := app.CountByCategory(rows, category)
	if got["a"] != 2 || got["b"] != 1 {
		t.Fatalf("unexpected counts: %+v", got)
	}
	if calls > 2*len(rows) {
		t.Fatalf("category called %d times", calls)
	}
}

func TestCountByCategoryBudget(t *testing.T) {
	rows := make([]app.Row, 80)
	for i := range rows {
		rows[i] = app.Row{Category: string(rune('a' + i%26))}
	}
	calls := 0
	category := func(row app.Row) string { calls++; return row.Category }
	got := app.CountByCategory(rows, category)
	if len(got) != 26 {
		t.Fatalf("wrong keys: %d", len(got))
	}
	if calls > 2*len(rows) {
		t.Fatalf("category called %d times, budget %d", calls, 2*len(rows))
	}
}
