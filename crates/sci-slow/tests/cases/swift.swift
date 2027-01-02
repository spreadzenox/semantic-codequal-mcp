import Foundation

func yesContains(_ rows: [Int], _ blocked: [Int]) -> [Int] {
    var kept: [Int] = []
    for row in rows {
        if !blocked.contains(row) {
            kept.append(row)
        }
    }
    return kept
}

func noContains(_ rows: [Int], _ blocked: Set<Int>) -> [Int] {
    var kept: [Int] = []
    for row in rows {
        if !blocked.contains(row) {
            kept.append(row)
        }
    }
    return kept
}

struct User {
    let id: Int
    let name: String
}

struct Order {
    let userID: Int
    var author: String?
}

final class Report {
    private var users: [User] = []

    func yesJoin(_ orders: [Order], _ users: [User]) -> [String] {
        orders.map { order in
            users.first(where: { $0.id == order.userID })?.name ?? "nobody"
        }
    }

    func yesGroups(_ orders: [Order], _ users: [User]) -> [Int] {
        var counts: [Int] = []
        for user in users {
            counts.append(orders.filter { order in order.userID == user.id }.count)
        }
        return counts
    }

    func yesWhere(_ orders: [Order], _ users: [User]) -> [Order] {
        return orders.filter { order in users.contains(where: { $0.id == order.userID }) }
    }

    // One search is not a loop.
    func noLoop(_ id: Int) -> User? {
        return users.first { $0.id == id }
    }

    func yesFormatter(_ dates: [Date]) -> [String] {
        var out: [String] = []
        for date in dates {
            let formatter = DateFormatter()
            formatter.dateFormat = "yyyy-MM-dd"
            out.append(formatter.string(from: date))
        }
        return out
    }

    func noFormatter(_ dates: [Date]) -> [String] {
        let formatter = DateFormatter()
        return dates.map { formatter.string(from: $0) }
    }

    func yesQueue(_ start: [User]) -> Int {
        var queue = start
        var seen = 0
        while !queue.isEmpty {
            let next = queue.removeFirst()
            if next.id > seen {
                seen = next.id
            }
        }
        return seen
    }

    func yesCopied(_ rows: [String]) -> String {
        var out = ""
        for row in rows {
            out = out + row + "\n"
        }
        return out
    }

    // `+=` adds in place.
    func noText(_ rows: [String]) -> String {
        var out = ""
        for row in rows {
            out += "- " + row
        }
        return out
    }

    // An optional: there is one at most.
    func noOptional(_ names: [String], _ user: User?) -> [String] {
        return names.filter { name in user.map { $0.name == name } ?? false }
    }

    // An optional from a call: there is one at most.
    func noOptionalCall(_ dict: [String: String]) -> Date? {
        func value(_ key: String) -> String? { dict[key] }
        return value("buildDate").flatMap { ISO8601DateFormatter().date(from: $0) }
    }

    // No type in sight, and a name of several things.
    func yesPluralMember(_ spec: Spec) -> [String] {
        return spec.shots.map { DateFormatter().string(from: $0.date) }
    }

    // A filter before it: a collection.
    func yesFilterChain(_ xs: [String]) -> [String] {
        return xs.filter { !$0.isEmpty }.map { DateFormatter().string(from: Date(timeIntervalSince1970: 0)) }
    }
}

final class Index {
    func ids() throws -> Set<String> { return [] }
    func plainIds() -> Set<String> { return [] }
    func listed(_ xs: [String]) throws -> [String] { return xs }
    func asyncIds() async throws -> Set<String> { return [] }

    // Already a set, from a call that declares it.
    func noTrySet(_ rows: [String]) -> [String] {
        let existing = (try? ids()) ?? []
        var kept: [String] = []
        for row in rows {
            if !existing.contains(row) {
                kept.append(row)
            }
        }
        return kept
    }

    // The same, without the parentheses.
    func noTryNoParenSet(_ rows: [String]) -> [String] {
        let existing = try? ids() ?? []
        var kept: [String] = []
        for row in rows {
            if !existing.contains(row) {
                kept.append(row)
            }
        }
        return kept
    }

    func noTrySelfSet(_ rows: [String]) -> [String] {
        let existing = (try? self.ids()) ?? []
        var kept: [String] = []
        for row in rows {
            if !existing.contains(row) {
                kept.append(row)
            }
        }
        return kept
    }

    func noTryAwaitSet(_ rows: [String]) async -> [String] {
        let existing = (try? await asyncIds()) ?? []
        var kept: [String] = []
        for row in rows {
            if !existing.contains(row) {
                kept.append(row)
            }
        }
        return kept
    }

    func noBangSet(_ rows: [String]) -> [String] {
        let existing = try! ids()
        var kept: [String] = []
        for row in rows {
            if !existing.contains(row) {
                kept.append(row)
            }
        }
        return kept
    }

    func noPlainSet(_ rows: [String]) -> [String] {
        let existing = plainIds()
        var kept: [String] = []
        for row in rows {
            if !existing.contains(row) {
                kept.append(row)
            }
        }
        return kept
    }

    // The keys of a dictionary answer in place.
    func noDictKeys(_ rows: [String], _ counts: [String: Int]) -> [String] {
        var kept: [String] = []
        for row in rows {
            if !counts.keys.contains(row) {
                kept.append(row)
            }
        }
        return kept
    }

    // A list through `try?` is still a list.
    func yesTryList(_ rows: [String], _ blocked: [String]) -> [String] {
        let existing = (try? listed(blocked)) ?? []
        var kept: [String] = []
        for row in rows {
            if !existing.contains(row) {
                kept.append(row)
            }
        }
        return kept
    }

}

func yesFromList(_ rows: [String], _ existing: [String]) -> [String] {
    var kept: [String] = []
    for row in rows {
        if !existing.contains(row) {
            kept.append(row)
        }
    }
    return kept
}
