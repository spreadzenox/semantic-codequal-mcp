@file:JvmName("Named")
@file:JvmMultifileClass
package shop

fun String.short(): String = this
fun <T> (() -> T).twice(): T = this()
