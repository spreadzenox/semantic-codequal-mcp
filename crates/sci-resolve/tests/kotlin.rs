//! Small projects, one trap each: the target of the call that ends before `/*?*/`.
mod jvm;
use jvm::said;

/// The part of the libraries these projects need, as their own declarations say it.
const OBJECT: &str = "
package java.lang;
public class Object { public String toString(); }
public final class String implements Comparable<String>, CharSequence { public int length(); }
public interface CharSequence { int length(); }
public interface Comparable<T> { int compareTo(T o); }
public interface Runnable { void run(); }
public interface Iterable<T> { java.util.Iterator<T> iterator(); }
public class Throwable { public String getMessage(); }
public class Thread { public Thread(Runnable r); public void start(); public static Thread currentThread(); public final String getName(); }
";
const UTIL: &str = "
package java.util;
public interface Iterator<E> { E next(); }
public interface Collection<E> extends Iterable<E> { boolean add(E e); }
public interface List<E> extends Collection<E> { E get(int i); }
public interface Map<K, V> { V get(Object k); interface Entry<K, V> { K getKey(); V getValue(); } }
public class HashMap<K, V> implements Map<K, V> { public V put(K k, V v); }
";
const KOTLIN: &str = "
package kotlin
public open class Any { public open fun toString(): String; public open fun hashCode(): Int; public open operator fun equals(other: Any?): Boolean }
public class Nothing private constructor()
public object Unit
public interface CharSequence { public val length: Int }
public interface Comparable<in T> { public operator fun compareTo(other: T): Int }
public class String : Comparable<String>, CharSequence { public override val length: Int; public override fun compareTo(other: String): Int; public operator fun plus(other: Any?): String }
public class Int : Comparable<Int> { public operator fun plus(other: Int): Int; public fun toLong(): Long; public override fun compareTo(other: Int): Int }
public class Long { public fun toInt(): Int }
public class Boolean
public class Char
public open class Throwable(public open val message: String?)
public data class Pair<out A, out B>(public val first: A, public val second: B)
public infix fun <A, B> A.to(that: B): Pair<A, B> = Pair(this, that)
public inline fun <T, R> T.let(block: (T) -> R): R
public inline fun <T> T.also(block: (T) -> Unit): T
public inline fun <T> T.apply(block: T.() -> Unit): T
public inline fun <T, R> T.run(block: T.() -> R): R
public inline fun <R> run(block: () -> R): R
public inline fun <T, R> with(receiver: T, block: T.() -> R): R
public interface Lazy<out T> { public val value: T }
public fun <T> lazy(initializer: () -> T): Lazy<T>
public inline fun require(value: Boolean, lazyMessage: () -> Any)
";
const COLLECTIONS: &str = "
package kotlin.collections
public interface Iterable<out T> { public operator fun iterator(): Iterator<T> }
public interface Iterator<out T> { public operator fun next(): T }
public interface Collection<out E> : Iterable<E> { public val size: Int; public fun isEmpty(): Boolean }
public interface List<out E> : Collection<E> { public operator fun get(index: Int): E }
public interface MutableList<E> : List<E> { public fun add(element: E): Boolean }
public interface Map<K, out V> { public operator fun get(key: K): V?; public val entries: Set<Map.Entry<K, V>>; public interface Entry<out K, out V> { public val key: K; public val value: V } }
public interface MutableMap<K, V> : Map<K, V> { public fun put(key: K, value: V): V? }
public interface Set<out E> : Collection<E>
public fun <T> listOf(vararg elements: T): List<T>
public fun <T> mutableListOf(vararg elements: T): MutableList<T>
public fun <K, V> mapOf(vararg pairs: Pair<K, V>): Map<K, V>
public inline fun <T, R> Iterable<T>.map(transform: (T) -> R): List<R>
public inline fun <T> Iterable<T>.filter(predicate: (T) -> Boolean): List<T>
public inline fun <T> Iterable<T>.forEach(action: (T) -> Unit): Unit
public inline fun <T, K> Iterable<T>.groupBy(keySelector: (T) -> K): Map<K, List<T>>
public inline fun <T, K> Iterable<T>.associateBy(keySelector: (T) -> K): Map<K, T>
public fun <T> List<T>.first(): T
public inline fun <T> Iterable<T>.firstOrNull(predicate: (T) -> Boolean): T?
public inline fun <K, V> MutableMap<K, V>.getOrPut(key: K, defaultValue: () -> V): V
public inline fun <K, V, R> Map<out K, V>.map(transform: (Map.Entry<K, V>) -> R): List<R>
public operator fun <K, V> Map.Entry<K, V>.component1(): K
public operator fun <K, V> Map.Entry<K, V>.component2(): V
";
const TEXT: &str = "
package kotlin.text
public fun String.trim(): String
public inline fun CharSequence.isNotEmpty(): Boolean
public fun String.uppercase(): String
";
const SHAPES: &str = "
package shapes
interface Drawable { fun show() { } }
open class Shape : Drawable {
    val label: String = \"\"
    open fun area(): Double = 0.0
    open fun twin(): Shape = this
    open fun turn(by: Int = 90) { }
    fun draw(n: Int) { }
    fun draw(s: String) { }
    fun draw(n: Int, color: String = \"\", more: Int = 1) { }
    fun build(block: Builder.() -> Unit) { }
    protected fun hidden() { }
    inner class Corner { fun cut() { } }
    class Builder { fun side(n: Int): Builder = this }
    companion object { fun make(): Shape = Square(1); const val EDGE = 1 }
}
class Square(val side: Int) : Shape() {
    constructor(text: String) : this(1)
    override fun area(): Double = 1.0
    override fun twin() = this
    override fun turn(by: Int) { }
    fun only() { }
    operator fun plus(other: Square): Square = this
    operator fun get(at: Int): Point = Point(at, this)
    operator fun invoke(n: Int): Point = Point(n, this)
}
data class Point(val x: Int, val at: Square) { fun norm() = x }
enum class Color(val code: Int) { RED(1), GREEN(2) { override fun mix() { } }; open fun mix() { } }
object Registry { fun find(name: String): Square? = null }
class Shut
sealed class Result { data class Done(val at: Square) : Result(); object Failed : Result() }
fun Shape.grow(n: Int): Shape = this
fun Square.grow(n: Int): Square = this
fun <T : Shape> T.same(): T = this
val Shape.near: Square get() = Square(1)
fun topLevel(): Square = Square(1)
fun <R> single(maker: () -> R): R = maker()
fun <A, R> single(maker: (A) -> R): R = TODO()
fun <A, B, R> single(maker: (A, B) -> R): R = TODO()
typealias Box = Square
";

/// `body` stands in a method of a class of its own; what comes before `//` next
/// to that method.
fn check(cases: &[(&str, &str)]) {
    for (body, expected) in cases {
        let (members, body) = body.split_once(" // ").unwrap_or(("", body));
        let main = format!(
            "package app\nimport shapes.*\nimport shapes.topLevel as made\nimport com.other.Widget\nimport com.other.verify\nimport java.util.HashMap\n\
             class Main {{\n    {members}\n    fun go(shape: Shape, square: Square, many: List<Square>, map: Map<String, Square>, maybe: Square?) {{\n{body}\n    }}\n}}"
        );
        let files = [
            ("lib/Object.java", OBJECT),
            ("lib/util.java", UTIL),
            ("lib/kotlin.kt", KOTLIN),
            ("lib/collections.kt", COLLECTIONS),
            ("lib/text.kt", TEXT),
            ("shapes/Shapes.kt", SHAPES),
            ("app/Main.kt", &main),
        ];
        assert_eq!(said(&files), *expected, "{body}");
    }
}

#[test]
fn members_by_type() {
    check(&[
        ("Shape.make()/*?*/", "shapes.Shape.Companion.make()"),
        ("Registry.find(\"\")/*?*/", "shapes.Registry.find(name: String)"),
        ("Registry.find(\"\")?.only()/*?*/", "shapes.Square.only()"),
        ("maybe!!.only()/*?*/", "shapes.Square.only()"),
        ("(maybe ?: square).only()/*?*/", "shapes.Square.only()"),
        ("square.twin().only()/*?*/", "shapes.Square.only()"),
        ("val s: Shape = square; s.area()/*?*/", "shapes.Shape.area()"),
        ("square.show()/*?*/", "shapes.Drawable.show()"),
        ("square.label.trim()/*?*/", "kotlin.text.trim()"),
        ("many[0].only()/*?*/", "shapes.Square.only()"),
        ("map[\"\"]?.only()/*?*/", "shapes.Square.only()"),
        ("square[1].norm()/*?*/", "shapes.Point.norm()"),
        ("square(1).norm()/*?*/", "shapes.Point.norm()"),
        ("(square + square).only()/*?*/", "shapes.Square.only()"),
        ("Color.RED.mix()/*?*/", "shapes.Color.mix()"),
        ("shape.Corner().cut()/*?*/", "shapes.Shape.Corner.cut()"),
        ("Shape.Builder().side(1)/*?*/", "shapes.Shape.Builder.side(n: Int)"),
        ("Point(1, square).at.only()/*?*/", "shapes.Square.only()"),
        ("Point(1, square).copy(x = 2).at.only()/*?*/", "shapes.Square.only()"),
        ("val (n, at) = Point(1, square); at.only()/*?*/", "shapes.Square.only()"),
        ("Box(1).only()/*?*/", "shapes.Square.only()"),
        ("Thread.currentThread().name.trim()/*?*/", "kotlin.text.trim()"),
        ("square.missing()/*?*/", "? Member"),
    ]);
}

#[test]
fn names_from_where_they_stand() {
    check(&[
        ("fun helper() {} // helper()/*?*/", "app.Main.helper()"),
        ("fun helper() {} // many.forEach { helper()/*?*/ }", "app.Main.helper()"),
        ("companion object { fun helper() {} } // helper()/*?*/", "app.Main.Companion.helper()"),
        ("fun helper() { } // fun helper(n: Int) { }; helper(1)/*?*/", "app.Main.go.helper(n: Int)"),
        ("topLevel()/*?*/", "shapes.topLevel()"),
        ("made().only()/*?*/", "shapes.Square.only()"),
        ("inner class In : Shape() { fun f() { hidden()/*?*/ } } // ", "shapes.Shape.hidden()"),
        ("class In : Shape() { override fun area(): Double { return super.area()/*?*/ } } // ", "shapes.Shape.area()"),
        ("val lazySquare by lazy { square() }; fun square() = Square(1) // lazySquare.only()/*?*/", "shapes.Square.only()"),
        ("private val held = Square(1) // held.only()/*?*/", "shapes.Square.only()"),
        ("Widget().show()/*?*/", "com.other.Widget.show"),
        ("Widget()/*?*/", "com.other.Widget"),
        ("verify(1)/*?*/", "com.other.verify"),
        ("shapes.topLevel()/*?*/", "shapes.topLevel()"),
        ("HashMap<String, Square>().put(\"\", square)/*?*/", "java.util.HashMap.put(K k, V v)"),
        ("Thread { square.only()/*?*/ }", "shapes.Square.only()"),
    ]);
}

#[test]
fn extensions_and_receivers() {
    check(&[
        ("shape.grow(1)/*?*/", "shapes.grow(n: Int)"),
        ("square.grow(1).only()/*?*/", "shapes.Square.only()"),
        ("square.same().only()/*?*/", "shapes.Square.only()"),
        ("shape.near.only()/*?*/", "shapes.Square.only()"),
        ("square.let { it.only()/*?*/ }", "shapes.Square.only()"),
        ("maybe?.let { s -> s.only()/*?*/ }", "shapes.Square.only()"),
        ("square.apply { only()/*?*/ }", "shapes.Square.only()"),
        ("square.apply { side.toLong()/*?*/ }", "kotlin.Int.toLong()"),
        ("with(square) { only()/*?*/ }", "shapes.Square.only()"),
        ("square.also { }.only()/*?*/", "shapes.Square.only()"),
        ("square.let { it.side }.toLong()/*?*/", "kotlin.Int.toLong()"),
        ("shape.build { side(1)/*?*/ }", "shapes.Shape.Builder.side(n: Int)"),
        ("fun Square.own() { only()/*?*/ } // ", "shapes.Square.only()"),
        ("fun Square.own() { this.only()/*?*/ } // ", "shapes.Square.only()"),
        ("(\"\" to square).second.only()/*?*/", "shapes.Square.only()"),
    ]);
}

#[test]
fn flow() {
    check(&[
        ("if (shape is Square) shape.only()/*?*/", "shapes.Square.only()"),
        ("if (shape !is Square) return; shape.only()/*?*/", "shapes.Square.only()"),
        ("when (shape) { is Square -> shape.only()/*?*/ }", "shapes.Square.only()"),
        ("val r: Result = Result.Failed; when (r) { is Result.Done -> r.at.only()/*?*/; else -> {} }", "shapes.Square.only()"),
        ("(shape as? Square)?.only()/*?*/", "shapes.Square.only()"),
        ("val s = if (maybe == null) square else maybe; s.only()/*?*/", "shapes.Square.only()"),
        ("val s = when { maybe == null -> square; else -> square }; s.only()/*?*/", "shapes.Square.only()"),
        ("val s = try { square } catch (e: Throwable) { return }; s.only()/*?*/", "shapes.Square.only()"),
        ("val s = maybe ?: return; s.only()/*?*/", "shapes.Square.only()"),
        ("for (s in many) s.only()/*?*/", "shapes.Square.only()"),
        ("for ((name, s) in map) s.only()/*?*/", "shapes.Square.only()"),
    ]);
}

#[test]
fn overloads() {
    check(&[
        ("shape.draw(1)/*?*/", "shapes.Shape.draw(n: Int)"),
        ("shape.draw(\"a\")/*?*/", "shapes.Shape.draw(s: String)"),
        ("shape.draw(1, \"a\")/*?*/", "shapes.Shape.draw(n: Int, color: String = \"\", more: Int = 1)"),
        ("shape.draw(1, more = 2)/*?*/", "shapes.Shape.draw(n: Int, color: String = \"\", more: Int = 1)"),
        ("Square(1)/*?*/", "shapes.Square.Square(val side: Int)"),
        ("Square(\"\")/*?*/", "shapes.Square.Square(text: String)"),
        ("square.turn()/*?*/", "shapes.Square.turn(by: Int)"),
        // By how many values the function that is given takes.
        ("single(::Shut)/*?*/", "shapes.single(maker: ()"),
        ("single(::Point)/*?*/", "shapes.single(maker: (A, B)"),
        ("single(::Point).norm()/*?*/", "shapes.Point.norm()"),
        ("single(::made)/*?*/", "shapes.single(maker: ()"),
        ("single(Square::only)/*?*/", "shapes.single(maker: (A)"),
        ("single(square::only)/*?*/", "shapes.single(maker: ()"),
    ]);
}

#[test]
fn inference() {
    check(&[
        ("many.map { it.twin() }.first().only()/*?*/", "shapes.Square.only()"),
        ("many.map(Square::twin).first().only()/*?*/", "shapes.Square.only()"),
        ("many.filter { it.side > 1 }.forEach { it.only()/*?*/ }", "shapes.Square.only()"),
        ("many.firstOrNull { it.side == 1 }?.only()/*?*/", "shapes.Square.only()"),
        ("many.groupBy { it.side }[1]?.first()?.only()/*?*/", "shapes.Square.only()"),
        ("many.associateBy { it.label }.map { (name, s) -> s.only()/*?*/ }", "shapes.Square.only()"),
        ("map.map { it.value.only()/*?*/ }", "shapes.Square.only()"),
        ("mapOf(\"\" to square)[\"\"]?.only()/*?*/", "shapes.Square.only()"),
        ("mutableListOf<Square>().first().only()/*?*/", "shapes.Square.only()"),
        ("listOf(square, square)[0].only()/*?*/", "shapes.Square.only()"),
        ("val f: (Square) -> Point = { Point(1, it) }; f(square).norm()/*?*/", "shapes.Point.norm()"),
        ("val f = { square }; f().only()/*?*/", "shapes.Square.only()"),
        ("fun <T : Square> f(t: T) { t.only()/*?*/ } // ", "shapes.Square.only()"),
        ("run { square }.only()/*?*/", "shapes.Square.only()"),
    ]);
}
