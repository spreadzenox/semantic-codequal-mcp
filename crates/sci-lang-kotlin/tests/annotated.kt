@file:JvmName("Ext")
@file:Suppress("unused")

package shop.dsl

import shop.core.Inject
import shop.core.*

fun start(): Module {
    load(listOf(
        module {
            single { context() } bind Context::class
        }
    ))

    return build()
}

/**
 * Loads the properties of a file.
 * @param name its name
 */
@OptIn(Internal::class)
fun Module.properties(name: String = "shop.properties"): Module {
    val stream = open(name)
    stream.use { read(it) }
    return this
}

//TODO say it once

/**
 * One line, then a comment.
 */
@Deprecated("no", ReplaceWith("other()"))
@OptIn(Internal::class) // for now
inline fun <reified T : Any> Module.view(noinline make: () -> T): Definition<T> = factory(null, make)
/** Right after code. */
@Shown
@Drawn(1)
private fun Row() {
    Surface {
        Text("a", modifier = pad(1))
    }
}

val one = first()
@Internal
private val two = second(one)

@Target(CLASS, FUNCTION)
@Retention(RUNTIME)
annotation class Shown

@Drawn(2) @Shown data class Pair(@Shown val a: Int, @Drawn(3) private val b: Int) {
    @Shown
    override fun toString(): String = join(a, b)
}

@Shown enum class Kind { ONE; fun next() = after(this) }

@get:Shown
internal val three by lazy { third() }

@Drawn(4)
@Shown
abstract class Screen {
    @Shown protected abstract fun draw()

    @Drawn(5)
    private fun redraw() { draw(); flush() }

    companion object { @JvmStatic fun make(): Screen = create() }
}

@Suppress("naming") // Hide this from callers of Java.
internal class `-Reader` : Reader {
    constructor(root: Any?) {
        push(root)
    }
}
