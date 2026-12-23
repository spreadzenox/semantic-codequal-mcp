Add an optional keyword-only `min_fill` parameter (default `1`) to `allocate_stock(orders, available)` in `warehouse/allocation.py`.

When an order would receive fewer than `min_fill` units, allocate 0 to it instead and count its full requested quantity as shortfall. Values below 1 must raise `ValueError`. Default behavior must remain unchanged.
