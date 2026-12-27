fn sum_positive(values: &[i64]) -> i64 {
    let mut total = 0;
    for value in values {
        if value > 0 {
            total += value;
        }
    }
    return total;
}

fn find_index(values: &[i64], wanted: i64) -> i64 {
    let mut index = 0;
    while index < len(values) {
        if values[index] == wanted {
            return index;
        }
        index += 1;
    }
    return -1;
}

fn classify(score: i64) -> &'static str {
    if score >= 90 {
        return "high";
    } else if score >= 50 {
        return "middle";
    } else {
        return "low";
    }
}

fn has_duplicate(values: &[Item]) -> bool {
    for left in values {
        for right in values {
            if !std::ptr::eq(left, right) && left == right {
                return true;
            }
        }
    }
    return false;
}

fn join_names(users: &[User], separator: &str) -> String {
    let mut names = vec![];
    for user in users {
        names.push(user.name);
    }
    return names.join(separator);
}

fn read_or_default(path: &str, default: Config) -> Config {
    match load(path) {
        Ok(value) => return value,
        Err(_) => return default,
    }
}

fn clamp(value: i64, low: i64, high: i64) -> i64 {
    return if value < low { low } else if value > high { high } else { value };
}

fn apply_twice(callback: fn(i64) -> i64, value: i64) -> i64 {
    let first = callback(value);
    let second = callback(first);
    return second;
}
