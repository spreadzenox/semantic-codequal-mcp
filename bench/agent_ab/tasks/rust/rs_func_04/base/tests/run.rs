use app::{allocate_stock, allocate_stock_with_min_fill, Order};

fn orders() -> Vec<Order> {
    vec![
        Order { order_id: "a".to_string(), qty: 3 },
        Order { order_id: "b".to_string(), qty: 4 },
    ]
}

#[test]
fn existing_allocation() {
    let got = allocate_stock(&orders(), 5);
    assert_eq!(got.allocations["a"], 3);
    assert_eq!(got.allocations["b"], 2);
    assert_eq!(got.shortfall, 2);
}

#[test]
fn min_fill_allocation() {
    let input = vec![
        Order { order_id: "a".to_string(), qty: 3 },
        Order { order_id: "b".to_string(), qty: 4 },
        Order { order_id: "c".to_string(), qty: 2 },
    ];
    let got = allocate_stock_with_min_fill(&input, 5, 3).unwrap();
    assert_eq!(got.allocations["a"], 3);
    assert_eq!(got.allocations["b"], 0);
    assert_eq!(got.shortfall, 6);
    assert!(allocate_stock_with_min_fill(&input, 5, 0).is_err());
}
