func sum_positive(values: [Int]) -> Int {
    var total = 0
    for value in values {
        if value > 0 {
            total += value
        }
    }
    return total
}

func find_index(values: [Int], wanted: Int) -> Int {
    var index = 0
    while index < values.count {
        if values[index] == wanted {
            return index
        }
        index += 1
    }
    return -1
}

func classify(score: Int) -> String {
    if score >= 90 {
        return "high"
    } else if score >= 50 {
        return "middle"
    } else {
        return "low"
    }
}

func has_duplicate(values: [Item]) -> Bool {
    for left in values {
        for right in values {
            if left !== right && left == right {
                return true
            }
        }
    }
    return false
}

func join_names(users: [User], separator: String) -> String {
    var names: [String] = []
    for user in users {
        names.append(user.name)
    }
    return names.joined(separator: separator)
}

func read_or_default(path: String, default: String) -> String {
    do {
        return try load(path)
    } catch is IOError {
        return `default`
    }
}

func clamp(value: Int, low: Int, high: Int) -> Int {
    return value < low ? low : value > high ? high : value
}

func apply_twice(callback: (Int) -> Int, value: Int) -> Int {
    let first = callback(value)
    let second = callback(first)
    return second
}
