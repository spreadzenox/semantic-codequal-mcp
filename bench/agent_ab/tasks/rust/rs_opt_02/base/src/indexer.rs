use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: u32,
    pub score: i32,
}

pub fn index_rows<F: Fn(&Row) -> u32>(rows: &[Row], id: F) -> HashMap<u32, usize> {
    let mut result: HashMap<u32, usize> = HashMap::new();
    for i in 0..rows.len() {
        let mut last = i;
        for j in (i + 1)..rows.len() {
            if id(&rows[j]) == id(&rows[i]) {
                last = j;
            }
        }
        result.insert(id(&rows[i]), last);
    }
    result
}
