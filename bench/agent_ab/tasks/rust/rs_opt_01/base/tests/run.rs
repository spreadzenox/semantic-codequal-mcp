use std::cell::Cell;
use app::unique_by;
use app::Item;

#[test]
fn unique_correctness_and_budget() {
    let items: Vec<Item> = (0..90)
        .map(|i| Item { id: i % 30, label: format!("item-{}", i) })
        .collect();
    let calls = Cell::new(0u32);
    let result = unique_by(&items, |item| {
        calls.set(calls.get() + 1);
        item.id
    });
    assert_eq!(result.len(), 30);
    assert_eq!(result[0].label, "item-0");
    assert!(calls.get() <= 2 * items.len() as u32, "key calls {}", calls.get());
}

#[test]
fn unique_preserves_first_order() {
    let items: Vec<Item> = (0..30)
        .map(|i| Item { id: i % 10, label: format!("item-{}", i) })
        .collect();
    let result = unique_by(&items, |item| item.id);
    let labels: Vec<&str> = result.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(labels, vec!["item-0", "item-1", "item-2", "item-3", "item-4", "item-5", "item-6", "item-7", "item-8", "item-9"]);
}
