Implement `allocate_stock_with_min_fill(orders, available, min_fill)` in `src/allocation.rs`.

`min_fill` must be at least 1 (otherwise return an error). Allocate FIFO as before, but if an order would receive fewer than `min_fill` units give it 0 and count its full qty as shortfall. Existing `allocate_stock` behavior must remain unchanged.
