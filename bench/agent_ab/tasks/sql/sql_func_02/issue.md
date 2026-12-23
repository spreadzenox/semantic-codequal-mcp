Extend `list_stock_levels(conn, warehouse_id)` in `stockdb/levels.py` with a keyword-only `min_quantity=0` option.

Only items with `quantity >= min_quantity` should be returned, ordered by sku. Default calls must keep the existing behavior.
