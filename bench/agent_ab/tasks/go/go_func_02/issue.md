Implement `ApplyDiscountsCapped(cart, maxDiscountCents)` in `pricing.go`.

A negative cap returns an error. Otherwise apply the existing discount tiers and cap `DiscountCents` at `maxDiscountCents` when lower, keeping `TotalCents = SubtotalCents - DiscountCents`. Existing `ApplyDiscounts` behavior must stay unchanged.
