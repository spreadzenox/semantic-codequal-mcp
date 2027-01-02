@Deprecated
package a.b;

import java.util.*;
import java.util.List;
import static java.lang.Math.max;
import static java.lang.Math.*;

/** A class. */
@SuppressWarnings({"unchecked", "rawtypes"})
@Named(value = "x", inner = @Other(1), kinds = {A.class, int[].class})
public abstract sealed class Everything<T extends Comparable<T> & Runnable, U> extends Base<T> implements One, a.b.Two<U> permits Sub {
    private static final int MAX = 1_000, MIN = -0x1F;
    int[] a[] = {{1, 2}, {}}, b = new int[]{3}, c = new int[MAX][];
    protected transient volatile @Nullable String name;
    static { System.out.println("static"); }
    { name = "instance"; }

    public Everything() { this(1); }
    <V> Everything(final int x) throws IOException, a.Bad { super(x); this.name = "" + x; }
    Everything(Outer outer) { outer.super(); }

    @Override public abstract <R extends T> R go(R r, @NonNull List<? super T>[] all, String... rest) throws IOException;
    native int old(int x[])[];
    synchronized void self(Everything<T, U> this, int y) {}

    int statements(int n, Object o) {
        int i = 0, j;
        final var k = 'c';
        long big = 10L; double d = 1.5e3, f = .5f, h = 0x1p3;
        int bits = 0b1010 | 017 & ~i ^ 3 << 2 >> 1 >>> 4;
        i++; --i; i += 2; i -= 1; i *= 2; i /= 2; i %= 2; i &= 1; i |= 1; i ^= 1; i <<= 1; i >>= 1; i >>>= 1;
        i = j = 0;
        boolean yes = true && !false || i == 1 && i != 2 && i < 3 && i <= 4 && i > 5 && i >= 6;
        if (yes) i = +1; else if (i == 2) { i = -1; } else j = n % 2;
        for (int p = 0, q = 1; p < q; p++, q--) { continue; }
        for (i = 0, j = 1; ; ) break;
        for (;;) { break; }
        for (final String s : rest()) System.out.println(s);
        for (int x[] : grid) ;
        outer:
        while (true) { do { break outer; } while (i > 0); }
        switch (i) {
            case 1: case 2: i = 3;
            case 3, 4: { break; }
            default: i = 4;
        }
        switch (o) {
            case null -> i = 0;
            case String s when s.isEmpty() -> { i = 1; }
            case Point(int x, var y) -> throw new IllegalStateException();
            case Line(Point(var x, _), Point p) -> i = 2;
            case Kind.A -> i = 3;
            default -> i = 4;
        }
        int v = switch (n) { case 1 -> 2; case 3 -> { yield 4; } default -> throw new Error("x"); };
        String w = switch (n) { case 1: yield "a"; default: yield "b"; };
        try { risky(); } catch (IOException | a.Bad e) { throw new RuntimeException(e); } finally { close(); }
        try (var in = open(); Reader r = new Reader(in); shared) { r.read(); }
        try (Reader r = open()) { r.read(); } catch (Exception e) { }
        synchronized (this) { notifyAll(); }
        assert i > 0 : "positive";
        assert yes;
        ;
        class Local { int x; }
        record Pair(int a, int b) {}
        return yes ? i : j;
    }

    Object expressions(Object o) throws Exception {
        List<String> xs = new ArrayList<>();
        Map.Entry<String, int[]> e = new AbstractMap.SimpleEntry<String, int[]>("k", null);
        Runnable r = () -> {};
        Function<Integer, Integer> inc = x -> x + 1;
        BiFunction<Integer, Integer, Integer> add = (x, y) -> { return x + y; };
        Comparator<String> cmp = (final String a, var b) -> a.compareTo(b);
        Supplier<List<String>> make = ArrayList<String>::new;
        IntFunction<int[]> ints = int[]::new;
        Function<Object, String> show = Object::toString, up = this::up, sup = super::up, own = xs.get(0)::concat;
        Inner inner = this.new Inner(1), plain = new Everything.Inner(2);
        Object any = new Object() { int n = 1; @Override public String toString() { return "x" + n; } };
        if (o instanceof String s && !(o instanceof Integer)) return s.length();
        if (o instanceof final Point p) return p;
        if (o instanceof Point(int x, int y)) return x;
        if (o instanceof int[]) return null;
        int cast = (int) 1.5; Object both = (Runnable & java.io.Serializable) () -> {};
        String t = """
            a "text" block
            """;
        xs.<String>toArray(new String[0])[0].trim();
        Everything.this.name = Everything.super.toString() + One.super.hello() + super.name + super.toString();
        Class<?> k = String.class, l = int.class, m = java.util.Map.Entry.class;
        return (xs).stream().map(String::trim).toArray(String[]::new);
    }

    class Inner { Inner(int n) {} }
}

interface Shape extends One, Two { int SIDES = 4; double area(); default String hi() { return "hi"; } static Shape of() { return null; } private void own() {} }

enum Color implements One { RED, @Old GREEN(1), BLUE(2) { @Override int code() { return 3; } }; private final int n; Color() { this(0); } Color(int n) { this.n = n; } int code() { return n; } }

record Point(@Min(0) int x, int... y) implements One { static int count; Point { count++; } double norm() { return x; } }
record Empty<T>(T t) {}

@interface Named { String value() default ""; int[] sizes() default {1, 2}; Other inner() default @Other(0); int X = 1; }
