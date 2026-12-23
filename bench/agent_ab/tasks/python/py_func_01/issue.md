Extend `summarize_transactions` in `ledgerlite/summary.py` with two keyword-only options:

* `currency: str | None = None` — when provided, include only transactions in that currency.
* `include_declined: bool = True` — when `False`, skip transactions whose `status` is `"declined"`.

Default behavior with no keyword arguments must stay identical to today. Add coverage for both options while keeping existing tests passing.
