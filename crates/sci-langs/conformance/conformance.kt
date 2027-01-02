fun sum_positive(values: List<Int>): Int {
    var total = 0
    for (value in values) {
        if (value > 0) {
            total += value
        }
    }
    return total
}

fun find_index(values: List<Int>, wanted: Int): Int {
    var index = 0
    while (index < values.size) {
        if (values[index] == wanted) {
            return index
        }
        index += 1
    }
    return -1
}

fun classify(score: Int): String {
    if (score >= 90) {
        return "high"
    } else if (score >= 50) {
        return "middle"
    } else {
        return "low"
    }
}

fun has_duplicate(values: List<Item>): Boolean {
    for (left in values) {
        for (right in values) {
            if (left !== right && left == right) {
                return true
            }
        }
    }
    return false
}

fun join_names(users: List<User>, separator: String): String {
    val names = mutableListOf<String>()
    for (user in users) {
        names.add(user.name)
    }
    return names.joinToString(separator)
}

fun read_or_default(path: String, fallback: String): String {
    try {
        return load(path)
    } catch (e: IOException) {
        return fallback
    }
}

fun clamp(value: Int, low: Int, high: Int): Int {
    return if (value < low) low else if (value > high) high else value
}

fun apply_twice(callback: (Int) -> Int, value: Int): Int {
    val first = callback(value)
    val second = callback(first)
    return second
}
