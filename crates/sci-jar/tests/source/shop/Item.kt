package shop

import java.io.Closeable

open class Item(val name: String, vararg tags: String, var price: Int = 3) : Closeable {
    constructor(name: String) : this(name, price = 1)
    override fun close() {}
    protected open fun check(strict: Boolean = true): Boolean = strict
    private fun secret() {}
    internal fun ours() {}
    val `is`: Boolean get() = true

    companion object {
        fun of(name: String): Item = Item(name)
        const val NONE = ""
    }

    inner class Label<L : CharSequence>(val text: L) {
        fun on(): Pair<L, Item>? = null
    }
}

data class Price(val amount: Long, val currency: String = "EUR")

enum class Kind { FRUIT, BREAD; fun next(): Kind = this }

sealed interface Event<out T> {
    fun value(): T
    fun said(): String = ""
    object Empty : Event<Nothing> { override fun value(): Nothing = throw IllegalStateException() }
}

fun interface Taker<in T> { fun take(it: T) }

typealias Shelf<T> = Map<String, MutableList<T>>
typealias Then = suspend Item.(Int) -> String?
