use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Order {
    pub order_id: String,
    pub qty: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Allocation {
    pub allocations: BTreeMap<String, i64>,
    pub shortfall: i64,
}

pub fn allocate_stock(orders: &[Order], available: i64) -> Allocation {
    let mut remaining = available;
    let mut allocations: BTreeMap<String, i64> = BTreeMap::new();
    let mut shortfall = 0i64;
    for order in orders {
        let granted = order.qty.min(remaining);
        allocations.insert(order.order_id.clone(), granted);
        remaining -= granted;
        shortfall += order.qty - granted;
    }
    Allocation { allocations, shortfall }
}

pub fn allocate_stock_with_min_fill(
    orders: &[Order],
    available: i64,
    min_fill: i64,
) -> Result<Allocation, String> {
    let _ = (orders, available, min_fill);
    Err("min fill allocation not implemented".to_string())
}
