package pricingengine_test

import (
	"testing"

	app "example.com/pricingengine"
)

func TestExistingDiscounts(t *testing.T) {
	cart := []app.Line{{SKU: "a", UnitCents: 6000, Quantity: 2}}
	got := app.ApplyDiscounts(cart)
	if got.SubtotalCents != 12000 || got.DiscountCents != 600 || got.TotalCents != 11400 {
		t.Fatalf("unexpected totals: %+v", got)
	}
}

func TestApplyDiscountsCapped(t *testing.T) {
	cart := []app.Line{{SKU: "a", UnitCents: 10000, Quantity: 3}}
	got, err := app.ApplyDiscountsCapped(cart, 500)
	if err != nil || got.DiscountCents != 500 || got.TotalCents != 29500 {
		t.Fatalf("unexpected capped totals: %+v err=%v", got, err)
	}
	if _, err := app.ApplyDiscountsCapped(cart, -1); err == nil {
		t.Fatal("expected negative cap error")
	}
}
