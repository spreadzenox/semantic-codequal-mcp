Implement `SummarizeFiltered(txns, currency, includeDeclined)` in `summary.go`.

Return an error when `currency` is empty. Otherwise aggregate only transactions in that currency, optionally skipping `status == "declined"` when `includeDeclined` is false. Existing `Summarize` behavior must remain unchanged.
