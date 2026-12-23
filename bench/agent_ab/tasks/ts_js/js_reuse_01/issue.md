Implement `formatRefundMinorUnits(minorUnits, currency = "USD")` in `src/refunds.js`.

It must validate that `minorUnits` is an integer, format the absolute amount using the storefront's existing money formatting rules, and wrap the result in parentheses, e.g. `($12.34)`. Unsupported currencies and non-integer inputs must keep throwing the same error types. Existing money formatting behavior must stay unchanged.
