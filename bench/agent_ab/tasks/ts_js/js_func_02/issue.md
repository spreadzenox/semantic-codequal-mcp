Extend `applyDiscounts(cart, options)` in `src/discounts.js` with a `maxDiscountCents` option.

`null` or omitted keeps today's behavior. A non-negative integer caps `discountCents`; non-integers or negative values throw `RangeError`. Subtotal and total must remain consistent. Existing tier behavior must be preserved.
