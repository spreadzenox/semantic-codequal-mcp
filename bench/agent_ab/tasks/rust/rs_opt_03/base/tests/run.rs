use std::cell::Cell;
use app::common_codes;
use app::Code;

#[test]
fn common_codes_order_and_budget() {
    let left: Vec<Code> = vec![2, 1, 2, 3]
        .into_iter()
        .map(|value| Code { value, label: String::new() })
        .collect();
    let right: Vec<Code> = vec![1, 3]
        .into_iter()
        .map(|value| Code { value, label: String::new() })
        .collect();
    let calls = Cell::new(0u32);
    let result = common_codes(&left, &right, |code| {
        calls.set(calls.get() + 1);
        code.value
    });
    let values: Vec<u32> = result.iter().map(|code| code.value).collect();
    assert_eq!(values, vec![1, 3]);
    assert!(calls.get() <= 2 * (left.len() + right.len()) as u32);
}

#[test]
fn common_codes_budget() {
    let left: Vec<Code> = (0..80)
        .map(|value| Code { value, label: String::new() })
        .collect();
    let right = left.clone();
    let calls = Cell::new(0u32);
    let result = common_codes(&left, &right, |code| {
        calls.set(calls.get() + 1);
        code.value
    });
    assert_eq!(result.len(), left.len());
    assert!(calls.get() <= 2 * (left.len() + right.len()) as u32);
}
