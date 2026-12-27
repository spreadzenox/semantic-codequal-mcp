use std::collections::{BTreeMap, BTreeSet};

struct User {
    name: String,
}

fn load(path: &str) -> Result<String, String> {
    if path.is_empty() || path.starts_with("x") {
        return Err(path.to_string());
    }
    Ok(format!("<{}>", path))
}

pub fn sum_positive(values: &[i64]) -> i64 {
    let mut total = 0;
    for value in values {
        if *value > 0 {
            total += value;
        }
    }
    return total;
}

pub fn find_index(values: &[i64], wanted: i64) -> i64 {
    let mut index = 0;
    while index < values.len() {
        if values[index] == wanted {
            return index as i64;
        }
        index += 1;
    }
    return -1;
}

pub fn classify(score: i64) -> &'static str {
    if score >= 90 {
        "high"
    } else if score >= 50 {
        "middle"
    } else {
        "low"
    }
}

fn join_names(users: &[User], separator: &str) -> String {
    let mut names = vec![];
    for user in users {
        names.push(user.name.clone());
    }
    return names.join(separator);
}

pub fn join_names_of(names: &[&str], separator: &str) -> String {
    let users: Vec<User> = names.iter().map(|n| User { name: n.to_string() }).collect();
    join_names(&users, separator)
}

pub fn read_or_default(path: &str, default: &str) -> String {
    match load(path) {
        Ok(value) => return value,
        Err(_) => return default.to_string(),
    }
}

pub fn clamp(value: i64, low: i64, high: i64) -> i64 {
    return if value < low { low } else if value > high { high } else { value };
}

fn apply_twice(callback: fn(i64) -> i64, value: i64) -> i64 {
    let first = callback(value);
    let second = callback(first);
    return second;
}

pub fn twice_of(value: i64) -> i64 {
    apply_twice(|n| n * 3 + 1, value)
}

pub fn div_mod(a: i64, b: i64) -> i64 {
    if b == 0 {
        return -1;
    }
    a / b * 1000 + a % b
}

pub fn bits(a: i64, b: i64) -> i64 {
    ((a ^ b) + (a & 7) * 2 - (b | 3)) + (a >> 1) + (b << 2) + !a
}

pub fn reverse_text(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars().rev() {
        out.push(c);
    }
    out
}

pub fn unique_sorted(values: &[i64]) -> String {
    let seen: BTreeSet<i64> = values.iter().copied().collect();
    let parts: Vec<String> = seen.iter().map(|v| v.to_string()).collect();
    parts.join(",")
}

pub fn tally(words: &[&str]) -> String {
    let mut counts: BTreeMap<String, i64> = BTreeMap::new();
    for word in words {
        *counts.entry(word.to_string()).or_insert(0) += 1;
    }
    let parts: Vec<String> = counts.iter().map(|(w, n)| format!("{}:{}", w, n)).collect();
    parts.join(",")
}

pub fn collatz(start: i64) -> i64 {
    let mut n = start;
    let mut steps = 0;
    loop {
        if n <= 1 || steps > 50 {
            break;
        }
        n = if n % 2 == 0 { n / 2 } else { 3 * n + 1 };
        steps += 1;
    }
    steps
}

pub fn around(text: &str, sub: &str) -> String {
    match text.find(sub) {
        None => "?".to_string(),
        Some(at) => format!("{}|{}", &text[..at], text[at + sub.len()..].trim().to_lowercase()),
    }
}

pub fn pair_sum(values: &[i64], wanted: i64) -> i64 {
    'outer: for i in 0..values.len() {
        for j in i + 1..values.len() {
            if values[i] < 0 {
                continue 'outer;
            }
            if values[i] + values[j] == wanted {
                return (i * 10 + j) as i64;
            }
        }
    }
    -1
}

pub fn counter(n: i64) -> i64 {
    let mut count = 0;
    let mut add = |by: i64| {
        count += by;
        count
    };
    for i in 0..n {
        add(i);
    }
    add(1)
}

pub fn grade(n: i64) -> String {
    match n {
        1 => "ab".to_string(),
        2 => "b".to_string(),
        3 => "c".to_string(),
        _ => "d".to_string(),
    }
}
