package stockalloc_test

import (
	"testing"

	app "example.com/stockalloc"
)

func TestExistingAllocateStock(t *testing.T) {
	orders := []app.Order{{OrderID: "a", Qty: 3}, {OrderID: "b", Qty: 4}}
	got := app.AllocateStock(orders, 5)
	if got.Allocations["a"] != 3 || got.Allocations["b"] != 2 || got.Shortfall != 2 {
		t.Fatalf("unexpected allocation: %+v", got)
	}
}

func TestAllocateStockWithMinFill(t *testing.T) {
	orders := []app.Order{{OrderID: "a", Qty: 3}, {OrderID: "b", Qty: 4}, {OrderID: "c", Qty: 2}}
	got, err := app.AllocateStockWithMinFill(orders, 5, 3)
	if err != nil || got.Allocations["a"] != 3 || got.Allocations["b"] != 0 || got.Shortfall != 6 {
		t.Fatalf("unexpected min-fill allocation: %+v err=%v", got, err)
	}
	if _, err := app.AllocateStockWithMinFill(orders, 5, 0); err == nil {
		t.Fatal("expected minFill error")
	}
}
