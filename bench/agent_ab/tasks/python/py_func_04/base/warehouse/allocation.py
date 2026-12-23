"""Warehouse stock allocation helpers."""


def allocate_stock(orders, available):
    """Allocate available units across orders in FIFO order.

    orders: list of dicts with order_id and qty.
    Returns allocations mapping order_id -> granted qty and total shortfall.
    """
    allocations = {}
    remaining = available
    shortfall = 0
    for order in orders:
        wanted = order["qty"]
        granted = min(wanted, remaining)
        allocations[order["order_id"]] = granted
        remaining -= granted
        shortfall += wanted - granted
    return {"allocations": allocations, "shortfall": shortfall}
