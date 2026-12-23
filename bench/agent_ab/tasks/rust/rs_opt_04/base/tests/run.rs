use std::cell::Cell;
use app::count_by_category;
use app::Row;

#[test]
fn category_counts_and_budget() {
    let rows = vec![
        Row { category: 1, value: 0 },
        Row { category: 2, value: 0 },
        Row { category: 1, value: 0 },
    ];
    let calls = Cell::new(0u32);
    let result = count_by_category(&rows, |row| {
        calls.set(calls.get() + 1);
        row.category
    });
    assert_eq!(result.get(&1), Some(&2));
    assert_eq!(result.get(&2), Some(&1));
    assert!(calls.get() <= 2 * rows.len() as u32);
}

#[test]
fn category_budget() {
    let rows: Vec<Row> = (0..80).map(|i| Row { category: (i % 26) as u32, value: 0 }).collect();
    let calls = Cell::new(0u32);
    let result = count_by_category(&rows, |row| {
        calls.set(calls.get() + 1);
        row.category
    });
    assert_eq!(result.len(), 26);
    assert!(calls.get() <= 2 * rows.len() as u32);
}
