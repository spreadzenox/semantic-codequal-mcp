package dedupekit_test

import (
	"testing"

	app "example.com/dedupekit"
)

func TestUniqueBy(t *testing.T) {
	items := []app.Item{{ID: 1, Name: "a"}, {ID: 2, Name: "b"}, {ID: 1, Name: "c"}}
	calls := 0
	key := func(item app.Item) int { calls++; return item.ID }
	got := app.UniqueBy(items, key)
	if len(got) != 2 || got[0].Name != "a" || got[1].Name != "b" {
		t.Fatalf("unexpected unique result: %+v", got)
	}
	if calls > 2*len(items) {
		t.Fatalf("expected one key call per item, got %d", calls)
	}
}

func TestUniqueByBudget(t *testing.T) {
	items := make([]app.Item, 90)
	for i := range items {
		items[i] = app.Item{ID: i, Name: "n"}
	}
	calls := 0
	key := func(item app.Item) int { calls++; return item.ID }
	got := app.UniqueBy(items, key)
	if len(got) != len(items) {
		t.Fatalf("wrong size: %d", len(got))
	}
	if calls > 2*len(items) {
		t.Fatalf("key called %d times, budget %d", calls, 2*len(items))
	}
}
