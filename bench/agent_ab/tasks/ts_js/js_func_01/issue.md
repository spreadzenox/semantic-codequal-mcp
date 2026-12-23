Extend `summarizeTransactions(transactions, options)` in `src/summary.js` to accept an options object:

* `options.currency` — when a non-null string, include only transactions in that currency.
* `options.includeDeclined` — defaults to `true`; when `false`, skip transactions with `status === "declined"`.

Calls with no options must keep the existing result shape and behavior.
