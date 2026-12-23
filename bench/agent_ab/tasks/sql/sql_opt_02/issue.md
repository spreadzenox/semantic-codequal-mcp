`list_invoice_totals` in `billingdb/totals.py` runs invoice, item and product queries in nested loops.

Optimize it to return the same ordered list of invoice totals with at most three SQL queries. Correctness and the query-budget test must pass.
