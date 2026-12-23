`list_order_summaries` in `shopdb/reports.py` issues one customer query per order.

Optimize it to avoid the N+1 query pattern while returning the same ordered list of `{order_id, customer_name, total_cents}` dicts. The query-budget test in `tests/test_reports.py` must pass.
