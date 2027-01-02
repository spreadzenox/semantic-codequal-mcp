import Foundation

struct User {
    let name: String
}

enum LoadError: Error {
    case missing(path: String)
    case refused
}

func load(_ path: String) throws -> String {
    guard !path.isEmpty, !path.hasPrefix("x") else {
        throw LoadError.missing(path: path)
    }
    return "<\(path)>"
}

func sum_positive(_ values: [Int]) -> Int {
    return values.filter { $0 > 0 }.reduce(0, +)
}

func find_index(_ values: [Int], _ wanted: Int) -> Int {
    return values.firstIndex(of: wanted) ?? -1
}

func classify(_ score: Int) -> String {
    switch score {
    case 90...:
        return "high"
    case 50..<90:
        return "middle"
    default:
        return "low"
    }
}

func has_duplicate_of(_ numbers: [Int]) -> Bool {
    var seen = Set<Int>()
    for number in numbers where !seen.insert(number).inserted {
        return true
    }
    return false
}

func join_names(_ users: [User], separator: String = "?") -> String {
    var names: [String] = []
    for user in users {
        names.append(user.name)
    }
    return names.joined(separator: separator)
}

func join_names_of(_ names: [String], _ separator: String) -> String {
    let copy = names
    var other = copy
    other.removeAll()
    return copy.enumerated().map { index, name in index == 0 ? name : separator + name }.joined()
}

func read_or_default(_ path: String, _ fallback: String) -> String {
    do {
        return try load(path)
    } catch LoadError.refused {
        return "refused"
    } catch let error as LoadError {
        if case .missing = error { return fallback }
        return fallback
    } catch {
        return "other"
    }
}

func clamp(_ value: Int, _ low: Int, _ high: Int) -> Int {
    return value < low ? low : value > high ? high : value
}

func apply_twice(_ callback: (Int) -> Int, to value: Int, more: Int = 0) -> Int {
    let first = callback(value)
    return callback(first) + more
}

func twice_of(_ value: Int) -> Int {
    return apply_twice({ n in n * 3 + 1 }, to: value)
}

func div_mod(_ a: Int, _ b: Int) -> Int {
    guard b != 0 else { return -1 }
    return a / b * 1000 + a % b
}

func bits(_ a: Int, _ b: Int) -> Int {
    return ((a ^ b) + (a & 7) * 2 - (b | 3)) + (a >> 1) + (b << 2) + ~a
}

func reverse_text(_ text: String) -> String {
    return String(text.reversed())
}

func unique_sorted(_ values: [Int]) -> String {
    return Set(values).sorted(by: <).map { "\($0)" }.joined(separator: ",")
}

func tally(_ words: [String]) -> String {
    var counts: [String: Int] = [:]
    for word in words {
        counts[word, default: 0] += 1
    }
    return counts.sorted { $0.key < $1.key }.map { "\($0.key):\($0.value)" }.joined(separator: ",")
}

func collatz(_ start: Int) -> Int {
    var n = start, steps = 0
    while true {
        if n <= 1 || steps > 50 { break }
        n = n.isMultiple(of: 2) ? n / 2 : 3 * n + 1
        steps += 1
    }
    return steps
}

func initials(_ words: [String]) -> String {
    return words.compactMap { $0.first?.description }.map { $0.uppercased() }.joined()
}

func around(_ text: String, _ sub: String) -> String {
    if sub.isEmpty { return "|" + text.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }
    let parts = text.components(separatedBy: sub)
    guard let head = parts.first, parts.count > 1 else { return "?" }
    let tail = parts.dropFirst().joined(separator: sub)
    return "\(head)|\(tail.trimmingCharacters(in: .whitespacesAndNewlines).lowercased())"
}

func pair_sum(_ values: [Int], _ wanted: Int) -> Int {
    outer: for i in values.indices {
        for j in stride(from: i + 1, to: values.count, by: 1) {
            if values[i] < 0 { continue outer }
            if values[i] + values[j] == wanted { return i * 10 + j }
        }
    }
    return -1
}

func counter(_ n: Int) -> Int {
    var count = 0
    func add(_ by: Int) -> Int {
        count += by
        return count
    }
    var i = 0
    while i < n {
        defer { i += 1 }
        _ = add(i)
    }
    return add(1)
}

func last_three(_ values: [Int]) -> String {
    var tail = Array(values.suffix(3))
    tail.reverse()
    return tail.map(String.init).joined(separator: ";")
}

func grade(_ n: Int) -> String {
    var out = ""
    switch n {
    case 1:
        out += "a"
        fallthrough
    case 2:
        out.append("b")
    case 3:
        return "c"
    default:
        out += "d"
    }
    return out
}
