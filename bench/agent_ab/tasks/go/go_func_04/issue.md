Implement `AllocateStockWithMinFill(orders, available, minFill)` in `allocation.go`.

`minFill` must be at least 1 (otherwise return an error). Allocate FIFO as before, but if an order would receive fewer than `minFill` units give it 0 and count its full qty as shortfall. Existing `AllocateStock` behavior must remain unchanged.
