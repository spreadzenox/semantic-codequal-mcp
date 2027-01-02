package shop

import java.io.File
import java.util.regex.Pattern

class Cases(private val orderRepository: OrderRepository) {
    fun yesText(rows: List<String>): String {
        var text = ""
        for (row in rows) {
            text += "$row;"
        }
        return text
    }

    fun yesContains(orders: List<Order>, blockedIds: List<String>): List<Order> {
        val kept = mutableListOf<Order>()
        for (order in orders) {
            if (order.userId !in blockedIds) {
                kept.add(order)
            }
        }
        return kept
    }

    fun yesFilter(orders: List<Order>, blockedIds: List<String>): List<Order> {
        return orders.filter { blockedIds.contains(it.userId) }
    }

    fun yesJoin(orders: List<Order>, users: List<User>): List<String?> {
        val names = mutableListOf<String?>()
        for (order in orders) {
            val user = users.find { it.id == order.userId }
            names.add(user?.name)
        }
        return names
    }

    fun yesNested(orders: List<Order>, users: List<User>): Int {
        var n = 0
        for (order in orders) {
            for (user in users) {
                if (user.id == order.userId) {
                    n += user.name.length
                }
            }
        }
        return n
    }

    fun yesSeen(ids: List<String>): List<String> {
        val seen = mutableListOf<String>()
        for (id in ids) {
            if (id !in seen) {
                seen.add(id)
            }
        }
        return seen
    }

    fun yesCopied(orders: List<Order>): List<String> {
        var names: List<String> = emptyList()
        for (order in orders) {
            if (order.userId.isNotEmpty()) {
                names += order.userId
            }
        }
        return names
    }

    fun yesCopiedAgain(orders: List<Order>): Set<String> {
        var names = setOf<String>()
        for (order in orders) {
            names = names + order.userId
        }
        return names
    }

    // It grows itself.
    fun noGrown(orders: List<Order>): List<String> {
        val names = mutableListOf<String>()
        for (order in orders) {
            names += order.userId
        }
        return names
    }

    // A set answers directly.
    fun noSet(orders: List<Order>, blockedIds: Set<String>): Int {
        var n = 0
        for (order in orders) {
            if (order.userId in blockedIds) n++
        }
        return n
    }

    // A range is not walked.
    fun noRange(rows: List<Int>): Int {
        var n = 0
        for (row in rows) {
            if (row in 1..10) n++
        }
        return n
    }

    fun noSum(rows: List<Int>): Int {
        var total = 0
        for (row in rows) {
            total += row
        }
        return total
    }

    fun noBuilder(rows: List<String>): String = buildString {
        for (row in rows) append(row)
    }

    // The first `loader` is the one of the class: the walk back to its value has to end.
    fun noLoader(names: List<String>) {
        val loader = loader as UrlLoader
        for (name in names) {
            files.get(loader)
        }
    }

    fun yesQuery(users: List<User>): List<Order> {
        val found = mutableListOf<Order>()
        for (user in users) {
            found.add(orderRepository.findById(user.orderId))
        }
        return found
    }

    fun noOptionalMap(x: Int?): Int? {
        return x?.map { Pattern.compile("^a$").matcher(it.toString()).matches().compareTo(it) }
    }

    fun yesNullableMap(x: List<Int>?): List<Boolean>? {
        return x?.map { Pattern.compile("^a$").matcher(it.toString()).matches() }
    }

    fun yesPlainMap(xs: List<Int>): List<Boolean> {
        return xs.map { Pattern.compile("^a$").matcher(it.toString()).matches() }
    }

    fun job(path: String) {
        val lines = File(path).readLines()
        val orders = lines.map { Order(it) }
        val users = lines.map { User(it) }
        yesText(lines)
        yesContains(orders, lines)
        yesFilter(orders, lines)
        yesJoin(orders, users)
        yesNested(orders, users)
        yesSeen(lines)
        noSet(orders, lines.toSet())
        noRange(lines.map { it.length })
        noSum(lines.map { it.length })
        noBuilder(lines)
        yesQuery(users)
    }
}
