Add `parsePageNumber(raw)` in `src/pagination.js`.

It must parse a page number using the existing strict integer parsing rules (string input, trim, decimal integer syntax, safe integer range, typed errors) with bounds `min: 1` and `max: 10000`. Keep the existing parser behavior unchanged.
