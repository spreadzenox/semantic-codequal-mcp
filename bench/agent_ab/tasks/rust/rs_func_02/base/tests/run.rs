use app::{apply_discounts, apply_discounts_capped, Line};

fn cart() -> Vec<Line> {
    vec![Line { sku: "a".to_string(), unit_cents: 10000, quantity: 3 }]
}

#[test]
fn existing_tiers() {
    let lines = cart();
    let got = apply_discounts(&lines);
    assert_eq!(got.subtotal_cents, 30000);
    assert_eq!(got.discount_cents, 3000);
    assert_eq!(got.total_cents, 27000);
}

#[test]
fn capped_discounts() {
    let lines = cart();
    let got = apply_discounts_capped(&lines, Some(500)).unwrap();
    assert_eq!(got.discount_cents, 500);
    assert_eq!(got.total_cents, 29500);
    assert!(apply_discounts_capped(&lines, Some(-1)).is_err());
}
