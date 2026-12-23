Add an optional keyword-only `max_discount_cents` parameter to `apply_discounts(cart)` in `shopcart/pricing.py`.

* `None` keeps the current behavior.
* A non-negative integer caps `discount_cents` at that value while keeping subtotal and total consistent.
* Negative values raise `ValueError`.

Default calls must continue to work exactly as before, and the tier behavior must be preserved.
