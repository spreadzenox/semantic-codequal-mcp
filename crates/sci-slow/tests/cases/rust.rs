use regex::Regex;

pub fn yes_seen(records: &[String]) -> usize {
    let mut seen: Vec<String> = Vec::new();
    for record in records {
        if !seen.contains(record) {
            seen.push(record.clone());
        }
    }
    seen.len()
}

pub fn yes_compile(lines: &[String]) -> usize {
    let mut n = 0;
    for line in lines {
        let digits = Regex::new(r"^\d+$").unwrap();
        if digits.is_match(line) {
            n += 1;
        }
    }
    n
}

pub fn yes_front(jobs: Vec<String>) -> Vec<String> {
    let mut queue: Vec<String> = jobs.clone();
    let mut done = Vec::new();
    while !queue.is_empty() {
        let job = queue.remove(0);
        done.push(job);
    }
    done
}

// The pattern depends on the element.
pub fn no_pattern_of_element(lines: &[String]) -> usize {
    let mut n = 0;
    for line in lines {
        let re = Regex::new(line).unwrap();
        if re.is_match("x") {
            n += 1;
        }
    }
    n
}

// A range answers directly.
pub fn no_range(numbers: &[u32]) -> usize {
    let mut n = 0;
    for x in numbers {
        if (1..10).contains(x) {
            n += 1;
        }
    }
    n
}

/// Compiled for each line, by the function the loop calls.
fn yes_hoist(line: &str) -> bool {
    let re = Regex::new(r"^[a-z]+$").unwrap();
    re.is_match(line)
}

pub fn count_names(lines: &[String]) -> usize {
    let mut n = 0;
    for line in lines {
        if yes_hoist(line) {
            n += 1;
        }
    }
    n
}

pub fn no_optional_map(x: Option<i64>) -> Option<bool> {
    x.map(|_| Regex::new(r"^a$").unwrap().is_match("a"))
}

pub fn yes_iter_map(xs: Vec<i64>) -> Vec<bool> {
    xs.iter().map(|_| Regex::new(r"^a$").unwrap().is_match("a")).collect()
}

pub fn job(text: &str) {
    let lines: Vec<String> = text.lines().map(String::from).collect();
    yes_seen(&lines);
    yes_compile(&lines);
    yes_front(lines.clone());
    no_pattern_of_element(&lines);
    count_names(&lines);
}
