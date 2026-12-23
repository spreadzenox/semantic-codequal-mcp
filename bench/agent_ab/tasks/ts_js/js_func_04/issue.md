Extend `allocateStock(orders, available, options)` in `src/allocation.js` with a `minFill` option (default `1`).

Orders keep FIFO allocation, but if an order would receive fewer than `minFill` units it receives `0` and its full requested qty counts as shortfall. `minFill` must be a positive integer, otherwise throw `RangeError`. Default behavior with no options must remain unchanged.
