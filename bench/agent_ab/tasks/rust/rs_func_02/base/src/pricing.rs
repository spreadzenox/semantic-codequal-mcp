#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub sku: String,
    pub unit_cents: i64,
    pub quantity: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Totals {
    pub subtotal_cents: i64,
    pub discount_cents: i64,
    pub total_cents: i64,
}

pub fn apply_discounts(cart: &[Line]) -> Totals {
    let subtotal: i64 = cart.iter().map(|line| line.unit_cents * line.quantity).sum();
    let rate = if subtotal >= 20000 {
        10
    } else if subtotal >= 10000 {
        5
    } else {
        0
    };
    let discount = subtotal * rate / 100;
    Totals {
        subtotal_cents: subtotal,
        discount_cents: discount,
        total_cents: subtotal - discount,
    }
}

pub fn apply_discounts_capped(cart: &[Line], max_discount_cents: Option<i64>) -> Result<Totals, String> {
    let _ = (cart, max_discount_cents);
    Err("apply_discounts_capped not implemented".to_string())
}
