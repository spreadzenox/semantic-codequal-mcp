#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Code {
    pub value: u32,
    pub label: String,
}

pub fn common_codes<F: Fn(&Code) -> u32>(left: &[Code], right: &[Code], key: F) -> Vec<Code> {
    let mut result: Vec<Code> = Vec::new();
    for code in left {
        let mut present = false;
        for other in right {
            if key(code) == key(other) {
                present = true;
                break;
            }
        }
        if !present {
            continue;
        }
        let mut duplicate = false;
        for existing in &result {
            if key(existing) == key(code) {
                duplicate = true;
                break;
            }
        }
        if !duplicate {
            result.push(code.clone());
        }
    }
    result
}
