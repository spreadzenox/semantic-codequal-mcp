use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub category: u32,
    pub value: i32,
}

pub fn count_by_category<F: Fn(&Row) -> u32>(rows: &[Row], category: F) -> HashMap<u32, usize> {
    let mut categories: Vec<u32> = Vec::new();
    for row in rows {
        let value = category(row);
        if !categories.contains(&value) {
            categories.push(value);
        }
    }
    let mut counts: HashMap<u32, usize> = HashMap::new();
    for cat in categories {
        let mut total = 0usize;
        for row in rows {
            if category(row) == cat {
                total += 1;
            }
        }
        counts.insert(cat, total);
    }
    counts
}
