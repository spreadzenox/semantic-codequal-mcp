#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub id: u32,
    pub label: String,
}

pub fn unique_by<'a, F: Fn(&Item) -> u32>(items: &'a [Item], key: F) -> Vec<&'a Item> {
    let mut result: Vec<&'a Item> = Vec::new();
    for item in items {
        let mut duplicate = false;
        for existing in &result {
            if key(item) == key(existing) {
                duplicate = true;
                break;
            }
        }
        if !duplicate {
            result.push(item);
        }
    }
    result
}
