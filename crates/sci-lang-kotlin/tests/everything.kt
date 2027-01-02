@file:JvmName("Everything")
@file:Suppress("unused", "UNUSED_VARIABLE")

package sample.everything

import kotlin.math.max
import kotlin.collections.*
import kotlin.io.path.Path as FilePath

typealias Handler<T> = (T, Int) -> Unit

const val LIMIT = 10
private val names: List<String> = listOf("a", "b")
var counter: Int = 0
    private set
val String.last: Char
    get() = this[length - 1]
val lazyText by lazy { "text" }

annotation class Marked(val why: String = "", vararg val tags: String)

enum class Color(val code: Int) {
    RED(1),
    GREEN(2) {
        override fun label() = "g"
    };

    open fun label(): String = name.lowercase()

    companion object {
        fun of(code: Int): Color? = values().firstOrNull { it.code == code }
    }
}

sealed interface Shape {
    val area: Double
    fun describe(): String
}

data class Circle(val radius: Double) : Shape {
    override val area get() = Math.PI * radius * radius
    override fun describe() = "circle of $radius"
}

fun interface Check<in T> {
    fun check(value: T): Boolean
}

abstract class Base(protected val id: Long, label: String) {
    init {
        require(id > 0) { "bad id: ${id + 1}" }
    }

    abstract fun run()
}

@Marked("because", "x", "y")
class Child<T : Any>(id: Long, private var held: T, val more: List<T> = emptyList()) : Base(id, "child"), Comparable<Child<T>>, Collection<T> by more
    where T : CharSequence {
    @Volatile
    lateinit var later: String
    var size2: Int = 0
        get() = field + 1
        set(value) {
            field = value
        }

    constructor(held: T) : this(1L, held) {
        later = "x"
    }

    override fun run() {
        super.run()
        super<Base>.toString()
        this@Child.held = held
    }

    override operator fun compareTo(other: Child<T>): Int = id.compareTo(other.id)
}

object Registry : HashMap<String, Int>() {
    @JvmStatic
    fun add(name: String) {
        this[name] = size
    }
}

suspend fun <T> List<T>.each(vararg extra: T, crossinline block: suspend (T) -> Unit): Int where T : Any {
    for (item in this) block(item)
    return size
}

inline fun <reified T> cast(value: Any?): T? = value as? T

fun statements(input: Any?, items: List<Pair<String, Int>>): Int {
    var total = 0
    val (first, second) = items[0]
    total += second
    total++
    --total
    outer@ for ((name, count) in items) {
        for (i in 0 until count step 2) {
            if (i == 3) continue@outer
            if (i > 5) break
        }
        while (total < 3) total *= 2
        do {
            total -= 1
        } while (total > 100)
    }
    for (i in 10 downTo 1) total += i
    for (c in 'a'..'z') counter = max(counter, c.code)
    val text = when (input) {
        null -> "null"
        is String, is Char -> "text"
        !is Number -> "other"
        in 1..10 -> "small"
        !in setOf(1, 2) -> "out"
        LIMIT -> "limit"
        else -> {
            val copy = input
            "number $copy"
        }
    }
    when {
        total > 1 -> println(text)
        total < 0 && input != null -> return -1
    }
    when (val size = items.size) {
        0 -> println(size)
    }
    val value = try {
        text.toInt()
    } catch (e: NumberFormatException) {
        0
    } finally {
        println("done")
    }
    val sign = if (value > 0) 1 else if (value < 0) -1 else 0
    val length = (input as String?)?.length ?: return total
    val sure = input!!.toString()
    val same = input === sure || input !== text
    val bits = (total shl 2) or (total and 0xFF) xor 0b11
    val listed = arrayOf(1, 2, *intArrayOf(3).toTypedArray())
    val listener = object : Check<String> {
        override fun check(value: String): Boolean = value.isEmpty()
    }
    val empty = object {
        val x = 1
    }
    items.map { (name, count) -> name to count }.filter { it.second > 1 }.forEach { pair ->
        if (pair.second == 7) return@forEach
        println(pair)
    }
    run loop@{
        if (total == 1) return@loop
    }
    val add = fun(a: Int, b: Int): Int { return a + b }
    val typed: (Int, Int) -> Int = { a, b -> add(a, b) }
    val refs = listOf(String::length, ::statements, items::size)
    val kind = String::class.java
    val raw = """
        a ${total}
        "b"
    """.trimIndent()
    val numbers = listOf(1_000L, 0x1F, 1.5f, 2e3, .5, 7u)
    val c = '\n'
    statements(input = text, items = items)
    check(listener.check("a")) { "no" }
    if (!same) throw IllegalStateException("bad")
    @Suppress("UNCHECKED_CAST")
    val list = input as List<String>
    return total + length + sign + bits
}
