//! Small projects, one trap each: the target of the call that ends before `/*?*/`.
mod jvm;
use jvm::said;

/// The part of the JDK these projects need, as its own declarations say it.
const LANG: &str = "
package java.lang;
public class Object { public String toString(); public boolean equals(Object o); public final Class<?> getClass(); }
public final class String implements Comparable<String>, CharSequence { public String trim(); public int length(); public boolean isEmpty(); public static String valueOf(Object o); public static String valueOf(char[] c); public static String valueOf(char c); public static String valueOf(int i); public static String format(String f, Object... args); public int compareTo(String o); }
public interface CharSequence { int length(); }
public interface Comparable<T> { int compareTo(T o); }
public interface Runnable { void run(); }
public interface Iterable<T> { java.util.Iterator<T> iterator(); }
public abstract class Number { public abstract int intValue(); }
public final class Integer extends Number implements Comparable<Integer> { public static int parseInt(String s); public static Integer valueOf(int i); public int compareTo(Integer o); public int intValue(); }
public final class Long extends Number { public int intValue(); }
public final class Boolean { }
public final class Character { }
public final class Double extends Number { public int intValue(); }
public abstract class Enum<E extends Enum<E>> implements Comparable<E> { public final String name(); public final int ordinal(); }
public abstract class Record { }
public final class Class<T> { public String getName(); public T cast(Object o); }
public class Throwable { public String getMessage(); }
public class Exception extends Throwable { public Exception(String m) {} }
public final class Math { public static int max(int a, int b); public static long max(long a, long b); public static double max(double a, double b); }
public class StringBuilder { public StringBuilder append(String s); public StringBuilder append(Object s); public StringBuilder append(char s); public StringBuilder append(int s); }
";
const UTIL: &str = "
package java.util;
import java.util.function.*;
import java.util.stream.*;
public interface Iterator<E> { E next(); }
public interface Collection<E> extends Iterable<E> { boolean add(E e); default Stream<E> stream(); <T> T[] toArray(T[] a); }
public interface List<E> extends Collection<E> { E get(int i); E remove(int i); boolean remove(Object o); static <E> List<E> of(E... e); void sort(Comparator<? super E> c); }
public class ArrayList<E> implements List<E> { public ArrayList() {} public ArrayList(int n) {} public ArrayList(Collection<? extends E> c) {} public E get(int i); public boolean add(E e); }
public interface Map<K, V> { V get(Object k); Set<Map.Entry<K, V>> entrySet(); V computeIfAbsent(K k, Function<? super K, ? extends V> f); interface Entry<K, V> { K getKey(); V getValue(); static <K extends Comparable<? super K>, V> Comparator<Map.Entry<K, V>> comparingByKey(); } }
public interface Set<E> extends Collection<E> { }
public interface Comparator<T> { int compare(T a, T b); boolean equals(Object o); static <T, U extends Comparable<? super U>> Comparator<T> comparing(Function<? super T, ? extends U> f); default Comparator<T> reversed(); }
public final class Optional<T> { public static <T> Optional<T> of(T t); public T get(); public <U> Optional<U> map(Function<? super T, ? extends U> f); public T orElse(T t); }
";
const FUNCTION: &str = "
package java.util.function;
public interface Function<T, R> { R apply(T t); default <V> Function<T, V> andThen(Function<? super R, ? extends V> f); static <T> Function<T, T> identity(); }
public interface BiFunction<T, U, R> { R apply(T t, U u); }
public interface Supplier<T> { T get(); }
public interface Consumer<T> { void accept(T t); }
public interface Predicate<T> { boolean test(T t); }
public interface ToIntFunction<T> { int applyAsInt(T t); }
";
const STREAM: &str = "
package java.util.stream;
import java.util.*;
import java.util.function.*;
public interface Stream<T> { <R> Stream<R> map(Function<? super T, ? extends R> f); Stream<T> filter(Predicate<? super T> p); <R, A> R collect(Collector<? super T, A, R> c); Optional<T> findFirst(); <R> Stream<R> flatMap(Function<? super T, ? extends Stream<? extends R>> f); static <T> Stream<T> of(T... t); }
public interface Collector<T, A, R> { }
public final class Collectors { public static <T> Collector<T, ?, List<T>> toList(); public static <T, K, U> Collector<T, ?, Map<K, U>> toMap(Function<? super T, ? extends K> k, Function<? super T, ? extends U> v); public static <T, K> Collector<T, ?, Map<K, List<T>>> groupingBy(Function<? super T, ? extends K> k); }
";
const SHAPES: &str = "
package shapes;
import java.util.function.*;
public class Shape implements Drawable {
    public String label = \"\";
    public double area() { return 0; }
    public Shape twin() { return this; }
    public void draw(int n) { }
    public void draw(String s) { }
    public void draw(Object o) { }
    public void draw(int n, String... more) { }
    public void run(Runnable r) { }
    public void run(Supplier<Shape> r) { }
    public static Shape make() { return new Square(1); }
    public static <T extends Shape> T same(T s) { return s; }
    public class Corner { public void cut() { } }
    public static class Builder { public Builder side(int n) { return this; } public Square build() { return null; } }
    protected void hidden() { }
}
interface Drawable { default void show() { } int EDGE = 1; }
";
const SQUARE: &str = "
package shapes;
public class Square extends Shape {
    public Square(int side) { this(\"\"); }
    public Square(String side) { super(); }
    @Override public double area() { return 1; }
    public Square twin() { return this; }
    public void only() { }
    public String name() { return \"\"; }
    public Integer side() { return 1; }
}
";
const COLOR: &str = "
package shapes;
public enum Color { RED, GREEN(1) { public String code() { return \"\"; } }; Color() { } Color(int n) { } public String code() { return \"\"; } public static Color best() { return RED; } }
";
const POINT: &str = "package shapes; public record Point(int x, Square at) { public double norm() { return x; } }";

/// `body` stands in a method of a class of its own; what comes before `//` next
/// to that method.
fn check(cases: &[(&str, &str)]) {
    for (body, expected) in cases {
        let (members, body) = body.split_once(" // ").unwrap_or(("", body));
        let main = format!(
            "package app;\nimport java.util.*; import java.util.function.*; import java.util.stream.*; import shapes.*; import static shapes.Shape.make; import com.other.Widget; import static com.other.Checks.verify;\n\
             class Main {{\n    {members}\n    void go(Shape shape, Square square, List<Square> many, Map<String, Square> map) {{\n{body}\n    }}\n}}"
        );
        let files = [
            ("lib/lang.java", LANG),
            ("lib/util.java", UTIL),
            ("lib/function.java", FUNCTION),
            ("lib/stream.java", STREAM),
            ("shapes/Shape.java", SHAPES),
            ("shapes/Square.java", SQUARE),
            ("shapes/Color.java", COLOR),
            ("shapes/Point.java", POINT),
            ("app/Main.java", &main),
        ];
        assert_eq!(said(&files), *expected, "{body}");
    }
}

#[test]
fn members_by_type() {
    check(&[
        ("Shape.make()/*?*/;", "shapes.Shape.make()"),
        ("make()/*?*/;", "shapes.Shape.make()"),
        ("shape.twin()/*?*/;", "shapes.Shape.twin()"),
        ("square.twin().only()/*?*/;", "shapes.Square.only()"),
        ("square.area()/*?*/;", "shapes.Square.area()"),
        ("Shape s = square; s.area()/*?*/;", "shapes.Shape.area()"),
        ("var s = square; s.area()/*?*/;", "shapes.Square.area()"),
        ("square.show()/*?*/;", "shapes.Drawable.show()"),
        ("((Square) shape).only()/*?*/;", "shapes.Square.only()"),
        ("square.label.trim()/*?*/;", "java.lang.String.trim()"),
        ("(\"a\" + square).trim()/*?*/;", "java.lang.String.trim()"),
        ("many.get(0).only()/*?*/;", "shapes.Square.only()"),
        ("new Square[1][0].only()/*?*/;", "? Member"),
        ("Square[] all = new Square[1]; all[0].only()/*?*/;", "shapes.Square.only()"),
        ("Color.RED.code()/*?*/;", "shapes.Color.code()"),
        ("Color.best().name()/*?*/;", "java.lang.Enum.name()"),
        ("Color.values()/*?*/;", "shapes.Color.values()"),
        ("for (var c : Color.values()) c.code()/*?*/;", "shapes.Color.code()"),
        ("new Point(1, square)/*?*/;", "shapes.Point.Point(int x, Square at)"),
        ("new Point(1, square).at().only()/*?*/;", "shapes.Square.only()"),
        ("new Point(1, square).at()/*?*/;", "shapes.Point.at()"),
        ("new shapes.Shape.Builder().side(1).build().only()/*?*/;", "shapes.Square.only()"),
        ("shape.new Corner().cut()/*?*/;", "shapes.Shape.Corner.cut()"),
        ("square.getClass().getName()/*?*/;", "java.lang.Class.getName()"),
        ("Square.class.cast(shape).only()/*?*/;", "shapes.Square.only()"),
        ("int n = square.side(); square.side().intValue()/*?*/;", "java.lang.Integer.intValue()"),
        ("square.missing()/*?*/;", "? Member"),
    ]);
}

#[test]
fn names_from_where_they_stand() {
    check(&[
        ("void helper() {} // helper()/*?*/;", "app.Main.helper()"),
        ("void helper() {} // Runnable r = () -> helper()/*?*/;", "app.Main.helper()"),
        ("void helper() {} // new Runnable() { public void run() { helper()/*?*/; } };", "app.Main.helper()"),
        ("void helper() {} // new Runnable() { void helper(int n) {} public void run() { helper(1)/*?*/; } };", "app.Main.go.helper(int n)"),
        ("class In extends Shape { void f() { hidden()/*?*/; } } // ", "shapes.Shape.hidden()"),
        ("class In extends Square { public double area() { return super.area()/*?*/; } } // ", "shapes.Square.area()"),
        ("class In extends Square { In() { super(1);/*?*/ } } // ", "shapes.Square.Square(int side)"),
        ("static class In { In() { this(1);/*?*/ } In(int n) {} } // ", "app.Main.In.In(int n)"),
        ("class Local { void f() {} } new Local().f()/*?*/;", "app.Main.go.Local.f()"),
        ("static class Square { void own() {} } // new Square().own()/*?*/;", "app.Main.Square.own()"),
        ("Square s; { String s = \"\"; } // s.only()/*?*/;", "shapes.Square.only()"),
        ("new Widget().show()/*?*/;", "com.other.Widget.show"),
        ("new Widget()/*?*/;", "com.other.Widget"),
        ("Widget.of(1).show()/*?*/;", "? LibraryResult"),
        ("verify(1)/*?*/;", "com.other.Checks.verify"),
        ("class In extends Widget { void f() { paint()/*?*/; } } // ", "com.other.Widget.paint"),
        ("class In extends Widget { } // new In().paint()/*?*/;", "com.other.Widget.paint"),
        ("java.util.List.of(square).get(0).only()/*?*/;", "shapes.Square.only()"),
        ("org.acme.Tool.run(1)/*?*/;", "org.acme.Tool.run"),
    ]);
}

#[test]
fn variables_and_patterns() {
    check(&[
        ("for (Square s : many) s.only()/*?*/;", "shapes.Square.only()"),
        ("for (var s : many) s.only()/*?*/;", "shapes.Square.only()"),
        ("for (var e : map.entrySet()) e.getValue().only()/*?*/;", "shapes.Square.only()"),
        ("if (shape instanceof Square q) q.only()/*?*/;", "shapes.Square.only()"),
        ("if (!(shape instanceof Square q)) return; q.only()/*?*/;", "shapes.Square.only()"),
        ("switch (shape) { case Square q -> q.only()/*?*/; default -> {} }", "shapes.Square.only()"),
        ("Object o = 1; if (o instanceof Point(var x, var at)) at.only()/*?*/;", "shapes.Square.only()"),
        ("try { } catch (Exception e) { e.getMessage()/*?*/; }", "java.lang.Throwable.getMessage()"),
        ("var q = shape == null ? square : null; q.only()/*?*/;", "shapes.Square.only()"),
        ("var q = switch (1) { case 1 -> square; default -> throw new Exception(\"\"); }; q.only()/*?*/;", "shapes.Square.only()"),
    ]);
}

#[test]
fn overloads() {
    check(&[
        ("shape.draw(1)/*?*/;", "shapes.Shape.draw(int n)"),
        ("shape.draw(\"a\")/*?*/;", "shapes.Shape.draw(String s)"),
        ("shape.draw(2.5)/*?*/;", "shapes.Shape.draw(Object o)"),
        ("shape.draw(null)/*?*/;", "shapes.Shape.draw(String s)"),
        ("shape.draw(1, \"a\", \"b\")/*?*/;", "shapes.Shape.draw(int n, String... more)"),
        ("shape.draw(square.side())/*?*/;", "shapes.Shape.draw(Object o)"),
        ("new Square(1)/*?*/;", "shapes.Square.Square(int side)"),
        ("static <C extends Comparable<C>> void same(C c) {} static void same(Object o) {} static void same(String s) {} // same(\"\")/*?*/;", "app.Main.same(String s)"),
        ("static <C extends Comparable<C>> void same(C c) {} static void same(Object o) {} // same(square)/*?*/;", "app.Main.same(Object o)"),
        ("new Square(\"\")/*?*/;", "shapes.Square.Square(String side)"),
        ("Math.max(1, 2L)/*?*/;", "java.lang.Math.max(long a, long b)"),
        ("Math.max('a', 1)/*?*/;", "java.lang.Math.max(int a, int b)"),
        ("many.remove(1)/*?*/;", "java.util.List.remove(int i)"),
        ("many.remove(square)/*?*/;", "java.util.List.remove(Object o)"),
        ("String.valueOf('c')/*?*/;", "java.lang.String.valueOf(char c)"),
        ("String.valueOf(square)/*?*/;", "java.lang.String.valueOf(Object o)"),
        ("new StringBuilder().append(\"\").append(1)/*?*/;", "java.lang.StringBuilder.append(int s)"),
        ("shape.run(() -> square)/*?*/;", "shapes.Shape.run(Supplier<Shape> r)"),
        ("shape.run(() -> { square.only(); })/*?*/;", "shapes.Shape.run(Runnable r)"),
        ("new ArrayList<>(many)/*?*/;", "java.util.ArrayList.ArrayList(Collection<? extends E> c)"),
        ("new ArrayList<Square>(3)/*?*/;", "java.util.ArrayList.ArrayList(int n)"),
    ]);
}

#[test]
fn inference() {
    check(&[
        ("Shape.same(square).only()/*?*/;", "shapes.Square.only()"),
        ("many.stream().map(s -> s.name()).findFirst().get().trim()/*?*/;", "java.lang.String.trim()"),
        ("many.stream().map(Square::name).findFirst().get().trim()/*?*/;", "java.lang.String.trim()"),
        ("many.stream().filter(s -> true).map(s -> s.twin()).findFirst().get().only()/*?*/;", "shapes.Square.only()"),
        ("many.stream().map(s -> s.only()/*?*/);", "shapes.Square.only()"),
        ("many.stream().map(s -> { return new Point(1, s); }).map(p -> p.at().only()/*?*/);", "shapes.Square.only()"),
        ("many.stream().collect(Collectors.toList()).get(0).only()/*?*/;", "shapes.Square.only()"),
        ("many.stream().collect(Collectors.groupingBy(s -> s.name()/*?*/));", "shapes.Square.name()"),
        ("many.stream().collect(Collectors.groupingBy(s -> s.name())).get(\"\").get(0).only()/*?*/;", "shapes.Square.only()"),
        ("many.stream().collect(Collectors.toMap(s -> s.name(), s -> s)).get(\"\").only()/*?*/;", "shapes.Square.only()"),
        ("many.sort((a, b) -> a.side().compareTo(b.side())/*?*/);", "java.lang.Integer.compareTo(Integer o)"),
        ("many.sort(Comparator.comparing(s -> s.name()/*?*/));", "shapes.Square.name()"),
        ("Function<Square, String> f = s -> s.name()/*?*/;", "shapes.Square.name()"),
        ("Function<Square, String> f = s -> s.name(); f.apply(square).trim()/*?*/;", "java.lang.String.trim()"),
        ("Function<Square, String> g() { return s -> s.name()/*?*/; } // ", "shapes.Square.name()"),
        ("map.computeIfAbsent(\"\", k -> new Square(k)/*?*/);", "shapes.Square.Square(String side)"),
        ("Optional.of(square).map(s -> s.side()).get().compareTo(1)/*?*/;", "java.lang.Integer.compareTo(Integer o)"),
        ("Map<String, List<Square>> m = null; for (var e : m.entrySet()) for (var s : e.getValue()) s.only()/*?*/;", "shapes.Square.only()"),
        ("<T extends Square> void f(T t) { t.only()/*?*/; } // ", "shapes.Square.only()"),
        ("Stream.of(square, square).findFirst().get().only()/*?*/;", "shapes.Square.only()"),
        ("List<Square> l = new ArrayList<>(); l.get(0).only()/*?*/;", "shapes.Square.only()"),
        ("Supplier<Square> s = () -> square; s.get().only()/*?*/;", "shapes.Square.only()"),
    ]);
}
