`customer_totals` in `analyticsdb/margins.py` runs one aggregate query per customer.

Optimize it to avoid the N+1 query pattern while returning the same ordered list of `{customer_id, name, total_cents}` rows. The query-budget test must pass.
