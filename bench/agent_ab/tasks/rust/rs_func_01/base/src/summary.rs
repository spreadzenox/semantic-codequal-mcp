use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transaction {
    pub id: u32,
    pub currency: String,
    pub amount_cents: i64,
    pub status: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub count: usize,
    pub total_cents: i64,
}

pub fn summarize(txns: &[Transaction]) -> BTreeMap<String, Summary> {
    let mut result: BTreeMap<String, Summary> = BTreeMap::new();
    for txn in txns {
        let entry = result
            .entry(txn.currency.clone())
            .or_insert(Summary { count: 0, total_cents: 0 });
        entry.count += 1;
        entry.total_cents += txn.amount_cents;
    }
    result
}

pub fn summarize_filtered(
    txns: &[Transaction],
    currency: &str,
    include_declined: bool,
) -> Result<BTreeMap<String, Summary>, String> {
    let _ = (txns, currency, include_declined);
    Err("summarize_filtered not implemented".to_string())
}
