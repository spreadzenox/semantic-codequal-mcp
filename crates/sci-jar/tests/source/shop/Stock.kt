package shop

val stock: Shelf<Item> = emptyMap()
var Item.count: Int
    get() = 0
    set(value) {}

fun <T : Item> List<T>.cheapest(most: Int = 1, by: (T) -> Int): T? = null
operator fun Item.plus(other: Item): Item = this
suspend fun fetch(name: String, then: Then, block: Item.() -> Unit): List<Item> = emptyList()
infix fun <K, V> K.with(value: V): Map<K, V> where K : Any, K : Comparable<K> = emptyMap()
fun late(call: ((String) -> Unit)?, all: Array<out Item>, ints: IntArray, any: List<*>) {}
