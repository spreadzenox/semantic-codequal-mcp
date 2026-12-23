Implement `summarize_filtered(txns, currency, include_declined)` in `src/summary.rs`.

Return an error when `currency` is empty. Otherwise summarize only transactions in that currency, skipping `status == "declined"` when `include_declined` is false. Existing `summarize` behavior must remain unchanged.
