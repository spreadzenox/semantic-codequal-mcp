class User(val name: String)

fun load(path: String): String {
    if (path == "" || path.startsWith("x")) {
        throw IOException(path)
    }
    return "<$path>"
}

fun sum_positive(values: List<Int>): Int = values.filter { it > 0 }.sum()

fun find_index(values: List<Int>, wanted: Int): Int {
    for ((index, value) in values.withIndex()) {
        if (value == wanted) return index
    }
    return -1
}

fun classify(score: Int): String = when {
    score >= 90 -> "high"
    score >= 50 -> "middle"
    else -> "low"
}

fun join_names_of(names: List<String>, separator: String): String {
    val all = mutableListOf<String>()
    names.forEach { all.add(it) }
    return all.joinToString(separator)
}

fun read_or_default(path: String, other: String): String = try {
    load(path)
} catch (e: IOException) {
    other
}

fun clamp(value: Int, low: Int, high: Int): Int = if (value < low) low else if (value > high) high else value

fun div_mod(a: Int, b: Int): Int {
    if (b == 0) return -1
    return a / b * 1000 + a % b
}

fun bits(a: Int, b: Int): Int = ((a xor b) + (a and 7) * 2 - (b or 3)) + (a shr 1) + (b shl 2) + a.inv()

fun reverse_text(text: String): String {
    val result = StringBuilder()
    for (i in text.length - 1 downTo 0) {
        result.append(text[i])
    }
    return result.toString()
}

fun unique_sorted(values: List<Int>): String = values.distinct().sorted().joinToString(",")

fun tally(words: List<String>): String {
    val counts = mutableMapOf<String, Int>()
    for (word in words) {
        counts[word] = (counts[word] ?: 0) + 1
    }
    return counts.entries.sortedBy { it.key }.joinToString(",") { (word, count) -> "$word:$count" }
}

fun collatz(start: Int): Int {
    var n = start
    var steps = 0
    while (true) {
        if (n <= 1 || steps > 50) break
        n = if (n % 2 == 0) n / 2 else 3 * n + 1
        steps++
    }
    return steps
}

fun around(text: String, sub: String): String {
    val at = text.indexOf(sub)
    if (at < 0) return "?"
    return text.substring(0, at) + "|" + text.substring(at + sub.length).trim().lowercase()
}

fun pair_sum(values: List<Int>, wanted: Int): Int {
    for (i in values.indices) {
        for (j in i + 1 until values.size) {
            if (values[i] < 0) break
            if (values[i] + values[j] == wanted) return i * 10 + j
        }
    }
    return -1
}

fun counter(n: Int): Int {
    var count = 0
    val tick = { count += 1 }
    repeat(n) { count += it }
    tick()
    return count
}

fun grade(n: Int): String {
    listOf(1, 2, 3).forEach {
        if (it == n) return listOf("ab", "b", "c")[it - 1]
    }
    return "d"
}

fun count_letter(text: String, letter: String): Int = text.count { letter.isNotEmpty() && it == letter[0] }

fun text_length(text: String): Int = text.length
