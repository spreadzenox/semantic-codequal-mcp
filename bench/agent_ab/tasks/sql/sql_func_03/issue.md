Extend `list_invoices(conn, customer_id)` in `currencydb/invoices.py` with a keyword-only `currency=None` option.

When provided, return only invoices in that currency; default calls must return the unchanged result ordered by id.
