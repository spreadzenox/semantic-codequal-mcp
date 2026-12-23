package intersectkit_test

import (
	"testing"

	app "example.com/intersectkit"
)

func TestCommonCodes(t *testing.T) {
	left := []app.Code{{Value: 2}, {Value: 1}, {Value: 2}, {Value: 3}}
	right := []app.Code{{Value: 1}, {Value: 3}}
	calls := 0
	key := func(code app.Code) int { calls++; return code.Value }
	got := app.CommonCodes(left, right, key)
	if len(got) != 2 || got[0].Value != 1 || got[1].Value != 3 {
		t.Fatalf("unexpected common codes: %+v", got)
	}
	if calls > 2*(len(left)+len(right)) {
		t.Fatalf("too many key calls: %d", calls)
	}
}

func TestCommonCodesBudget(t *testing.T) {
	left := make([]app.Code, 90)
	right := make([]app.Code, 90)
	for i := 0; i < 90; i++ {
		left[i] = app.Code{Value: i}
		right[i] = app.Code{Value: i}
	}
	calls := 0
	key := func(code app.Code) int { calls++; return code.Value }
	got := app.CommonCodes(left, right, key)
	if len(got) != len(left) {
		t.Fatalf("wrong size: %d", len(got))
	}
	if calls > 2*(len(left)+len(right)) {
		t.Fatalf("key called %d times", calls)
	}
}
