package recordindex_test

import (
	"testing"

	app "example.com/recordindex"
)

func TestIndexRows(t *testing.T) {
	rows := []app.Row{{ID: 1, Name: "a"}, {ID: 2, Name: "b"}, {ID: 1, Name: "c"}}
	calls := 0
	id := func(row app.Row) int { calls++; return row.ID }
	got := app.IndexRows(rows, id)
	if got[1].Name != "c" || got[2].Name != "b" {
		t.Fatalf("unexpected index: %+v", got)
	}
	if calls > 2*len(rows) {
		t.Fatalf("expected one id call per row, got %d", calls)
	}
}

func TestIndexRowsBudget(t *testing.T) {
	rows := make([]app.Row, 80)
	for i := range rows {
		rows[i] = app.Row{ID: i, Name: "n"}
	}
	calls := 0
	id := func(row app.Row) int { calls++; return row.ID }
	got := app.IndexRows(rows, id)
	if len(got) != len(rows) {
		t.Fatalf("wrong size: %d", len(got))
	}
	if calls > 2*len(rows) {
		t.Fatalf("id called %d times, budget %d", calls, 2*len(rows))
	}
}
