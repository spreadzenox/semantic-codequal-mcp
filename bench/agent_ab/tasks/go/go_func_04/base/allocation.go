package stockalloc

type Order struct {
	OrderID string
	Qty     int
}

type Allocation struct {
	Allocations map[string]int
	Shortfall   int
}

// AllocateStock allocates available units across orders in FIFO order.
func AllocateStock(orders []Order, available int) Allocation {
	remaining := available
	allocations := make(map[string]int, len(orders))
	shortfall := 0
	for _, order := range orders {
		granted := order.Qty
		if granted > remaining {
			granted = remaining
		}
		allocations[order.OrderID] = granted
		remaining -= granted
		shortfall += order.Qty - granted
	}
	return Allocation{Allocations: allocations, Shortfall: shortfall}
}

func AllocateStockWithMinFill(orders []Order, available int, minFill int) (Allocation, error) {
	return Allocation{}, nil
}
