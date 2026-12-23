Extend `list_customer_orders(conn, customer_id)` in `orderdb/history.py` with a keyword-only `include_cancelled=True` option.

When `False`, exclude orders whose status is `"cancelled"`; default calls must return the unchanged result ordered by id.
