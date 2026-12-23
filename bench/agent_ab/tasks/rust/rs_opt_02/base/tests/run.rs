use std::cell::Cell;
use app::index_rows;
use app::Row;

#[test]
fn index_rows_last_wins_and_budget() {
    let rows = vec![
        Row { id: 1, score: 1 },
        Row { id: 2, score: 2 },
        Row { id: 1, score: 3 },
    ];
    let calls = Cell::new(0u32);
    let result = index_rows(&rows, |row| {
        calls.set(calls.get() + 1);
        row.id
    });
    assert_eq!(result.get(&1), Some(&2));
    assert_eq!(result.get(&2), Some(&1));
    assert!(calls.get() <= 2 * rows.len() as u32);
}

#[test]
fn index_rows_budget() {
    let rows: Vec<Row> = (0..80).map(|i| Row { id: i, score: i as i32 }).collect();
    let calls = Cell::new(0u32);
    let result = index_rows(&rows, |row| {
        calls.set(calls.get() + 1);
        row.id
    });
    assert_eq!(result.len(), rows.len());
    assert!(calls.get() <= 2 * rows.len() as u32);
}
