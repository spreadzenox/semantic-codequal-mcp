Implement `apply_discounts_capped(cart, max_discount_cents)` in `src/pricing.rs`.

`None` preserves today's result; `Some(cap)` with negative cap returns an error; otherwise apply the existing discount tiers and cap `discount_cents` at the cap while keeping `total_cents = subtotal_cents - discount_cents`. Existing `apply_discounts` behavior must remain unchanged.
