export function allocateStock(orders, available) {
  let remaining = available;
  const allocations = {};
  let shortfall = 0;
  for (const order of orders) {
    const granted = Math.min(order.qty, remaining);
    allocations[order.orderId] = granted;
    remaining -= granted;
    shortfall += order.qty - granted;
  }
  return { allocations, shortfall };
}
