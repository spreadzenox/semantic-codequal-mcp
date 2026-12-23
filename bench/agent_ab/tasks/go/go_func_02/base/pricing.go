package pricingengine

type Line struct {
	SKU       string
	UnitCents int
	Quantity  int
}

type Totals struct {
	SubtotalCents int
	DiscountCents int
	TotalCents    int
}

// ApplyDiscounts applies percentage discount tiers to cart lines.
func ApplyDiscounts(cart []Line) Totals {
	subtotal := 0
	for _, line := range cart {
		subtotal += line.UnitCents * line.Quantity
	}
	rate := 0
	if subtotal >= 20000 {
		rate = 10
	} else if subtotal >= 10000 {
		rate = 5
	}
	discount := subtotal * rate / 100
	return Totals{SubtotalCents: subtotal, DiscountCents: discount, TotalCents: subtotal - discount}
}

func ApplyDiscountsCapped(cart []Line, maxDiscountCents int) (Totals, error) {
	return Totals{}, nil
}
