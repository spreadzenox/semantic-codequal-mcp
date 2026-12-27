//! Small projects, one trap each: the target of the call that ends before `/*?*/`.
use sci_resolve::{read, rules, Project, Target};
use std::collections::HashSet;

/// The part of the framework these projects need, as its own declarations say it.
const SYSTEM: &str = "
namespace System {
    public class Object { public virtual string ToString(); public virtual bool Equals(object obj); }
    public abstract class ValueType { public override string ToString(); }
    public abstract class Enum : ValueType { }
    public abstract class Array { public int Length { get; } }
    public interface IDisposable { void Dispose(); }
    public struct Boolean { } public struct Char { } public struct Int32 { public override string ToString(); public string ToString(string format); public static int Parse(string s); }
    public struct Byte { } public struct UInt32 { } public struct ReadOnlySpan<T> { public Enumerator GetEnumerator(); public struct Enumerator { public T Current { get; } } public static implicit operator ReadOnlySpan<T>(T[] array); } public struct Int64 { } public struct Double { } public struct Single { } public struct Decimal { }
    public class String { public string Trim(); public string Trim(char c); public static bool IsNullOrEmpty(string s); public int Length { get; } }
    public struct Nullable<T> where T : struct { public T Value { get; } public T GetValueOrDefault(); }
    public delegate void Action(); public delegate void Action<in T>(T obj);
    public delegate TResult Func<out TResult>(); public delegate TResult Func<in T, out TResult>(T arg); public delegate TResult Func<in T1, in T2, out TResult>(T1 arg1, T2 arg2);
    public abstract class Delegate { } public abstract class MulticastDelegate : Delegate { }
    public class Lazy<T> { public Lazy(Func<T> make); public T Value { get; } }
}
namespace System.Collections.Generic {
    public interface IEnumerator<out T> { T Current { get; } }
    public interface IEnumerable<out T> { IEnumerator<T> GetEnumerator(); }
    public interface ICollection<T> : IEnumerable<T> { void Add(T item); int Count { get; } }
    public interface IList<T> : ICollection<T> { T this[int index] { get; set; } }
    public class List<T> : IList<T> { public void Add(T item); public int Count { get; } public T this[int index] { get; set; } public T Find(Func<T, bool> match); public Enumerator GetEnumerator(); public struct Enumerator : IEnumerator<T> { public T Current { get; } } }
    public class Dictionary<TKey, TValue> : IEnumerable<KeyValuePair<TKey, TValue>> { public TValue this[TKey key] { get; set; } public bool TryGetValue(TKey key, out TValue value); }
    public struct KeyValuePair<TKey, TValue> { public TKey Key { get; } public TValue Value { get; } }
}
namespace System.Linq {
    using System.Collections.Generic;
    public interface IGrouping<out TKey, out TElement> : IEnumerable<TElement> { TKey Key { get; } }
    public static class Enumerable {
        public static IEnumerable<TResult> Select<TSource, TResult>(this IEnumerable<TSource> source, Func<TSource, TResult> selector);
        public static IEnumerable<TResult> Select<TSource, TResult>(this IEnumerable<TSource> source, Func<TSource, int, TResult> selector);
        public static IEnumerable<TSource> Where<TSource>(this IEnumerable<TSource> source, Func<TSource, bool> predicate);
        public static IEnumerable<IGrouping<TKey, TSource>> GroupBy<TSource, TKey>(this IEnumerable<TSource> source, Func<TSource, TKey> key);
        public static TSource First<TSource>(this IEnumerable<TSource> source);
        public static TSource[] ToArray<TSource>(this IEnumerable<TSource> source);
        public static int Count<TSource>(this IEnumerable<TSource> source);
    }
}
namespace System.Runtime.CompilerServices { public struct TaskAwaiter { public void GetResult(); } public struct TaskAwaiter<TResult> { public TResult GetResult(); } }
namespace System.Threading.Tasks {
    using System.Runtime.CompilerServices;
    public class Task { public TaskAwaiter GetAwaiter(); public static Task Run(Action action); public static Task Run(Func<Task> function); public static Task<TResult> Run<TResult>(Func<TResult> function); public static Task<TResult> Run<TResult>(Func<Task<TResult>> function); }
    public class Task<TResult> : Task { public TaskAwaiter<TResult> GetAwaiter(); }
}
";

const SHAPES: &str = "
namespace Shapes;
public interface IShape { double Area(); }
public class Shape : IShape {
    public virtual double Area() => 0;
    public Shape Twin() => this;
    public void Draw(int n) { }
    public void Draw(string s) { }
    public void Draw(object o) { }
    public static Shape Make() => new Square(1);
}
public struct Percent { public static explicit operator Percent(int n) => default; }
public class Square : Shape {
    public Square(int side) { }
    public Square(string side) : this(3) { }
    public override double Area() => 1;
    public int Side { get; set; }
    public void Only() { }
}
public static class More {
    public static void Paint(this Shape s) { }
    public static T Same<T>(this T s) where T : Shape => s;
}
";

fn said(files: &[(&str, &str)]) -> String {
    let all: HashSet<&str> = files.iter().map(|f| f.0).collect();
    let units = files
        .iter()
        .map(|(path, source)| {
            let tree = sci_langs::read(path, source).expect("an adapter");
            let module = (rules::of(tree.lang).module_of)(path, &all);
            read(&tree, source, path, &module, path.starts_with("lib/"))
        })
        .collect();
    let mut p = Project::new(units);
    let answers = p.resolve();
    let (unit, end) = files
        .iter()
        .enumerate()
        .find_map(|(i, f)| Some((i, f.1.find("/*?*/")?)))
        .expect("a mark");
    let site = p.units[unit]
        .calls
        .iter()
        .position(|c| {
            files[unit]
                .1
                .get(c.span.1 as usize..end)
                .is_some_and(|s| s.trim().is_empty())
        })
        .expect("a call before the mark");
    let target = &answers[unit][site].target;
    let Target::Function(id) = target else {
        return p.name(target);
    };
    // The parameters, as written.
    let span = p.units[id.unit as usize].functions[id.item as usize].span;
    let text = &files[id.unit as usize].1[span.0 as usize..span.1 as usize];
    let text = text.rsplit(")] ").next().expect("a declaration");
    let text = &text[text.find('(').expect("parameters")..];
    let mut depth = 0;
    let end = text
        .find(|c| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            depth == 0
        })
        .expect("a closing parenthesis");
    format!("{}{}", p.name(target), &text[..=end])
}

/// `body` stands in a method of a class of its own; what comes before `//` next
/// to that method.
fn check(cases: &[(&str, &str)]) {
    for (body, expected) in cases {
        let (members, body) = body.split_once(" // ").unwrap_or(("", body));
        let main = format!(
            "using System; using System.Collections.Generic; using System.Linq; using System.Threading.Tasks; using Shapes;\n\
             namespace App;\nclass Main {{\n    {members}\n    async Task Run(Shape shape, Square square, List<Square> many, int? maybe) {{\n{body}\n    }}\n}}"
        );
        let files = [
            ("lib/system.cs", SYSTEM),
            ("shapes.cs", SHAPES),
            ("main.cs", &main),
        ];
        assert_eq!(said(&files), *expected, "{body}");
    }
}

#[test]
fn members_by_type() {
    check(&[
        ("Shape.Make()/*?*/;", "Shapes.Shape.Make()"),
        ("shape.Twin()/*?*/;", "Shapes.Shape.Twin()"),
        // The nearest override, from what the variable is declared as.
        ("square.Area()/*?*/;", "Shapes.Square.Area()"),
        ("Shape s = square; s.Area()/*?*/;", "Shapes.Shape.Area()"),
        ("var s = square; s.Area()/*?*/;", "Shapes.Square.Area()"),
        ("IShape s = square; s.Area()/*?*/;", "Shapes.IShape.Area()"),
        ("square.Twin().Area()/*?*/;", "Shapes.Shape.Area()"),
        ("((Square)shape).Only()/*?*/;", "Shapes.Square.Only()"),
        ("(shape as Square)?.Only()/*?*/;", "Shapes.Square.Only()"),
        ("square.Side.ToString()/*?*/;", "System.Int32.ToString()"),
        ("many[0].Only()/*?*/;", "Shapes.Square.Only()"),
        (
            "maybe.GetValueOrDefault()/*?*/;",
            "System.Nullable.GetValueOrDefault()",
        ),
        ("maybe?.ToString()/*?*/;", "System.Int32.ToString()"),
        (
            "maybe.Value.ToString(\"x\")/*?*/;",
            "System.Int32.ToString(string format)",
        ),
        (
            "string.IsNullOrEmpty(\"\")/*?*/;",
            "System.String.IsNullOrEmpty(string s)",
        ),
        ("$\"{square}\".Trim()/*?*/;", "System.String.Trim()"),
        ("square.Missing()/*?*/;", "? Member"),
    ]);
}

#[test]
fn variables_from_where_they_stand() {
    check(&[
        ("foreach (var s in many) s.Only()/*?*/;", "Shapes.Square.Only()"),
        ("foreach (Shape s in many) s.Area()/*?*/;", "Shapes.Shape.Area()"),
        ("if (shape is Square q) q.Only()/*?*/;", "Shapes.Square.Only()"),
        ("switch (shape) { case Square q: q.Only()/*?*/; break; }", "Shapes.Square.Only()"),
        ("var d = new Dictionary<string, Square>(); if (d.TryGetValue(\"a\", out var q)) q.Only()/*?*/;", "Shapes.Square.Only()"),
        ("var d = new Dictionary<string, Square>(); foreach (var (k, v) in d) v.Only()/*?*/;", "Shapes.Square.Only()"),
        ("var (a, b) = (1, square); b.Only()/*?*/;", "Shapes.Square.Only()"),
        ("(int n, Square q) t = (1, square); t.q.Only()/*?*/;", "Shapes.Square.Only()"),
        ("var t = new { Q = square }; t.Q.Only()/*?*/;", "Shapes.Square.Only()"),
        ("var q = maybe > 1 ? square : null; q.Only()/*?*/;", "Shapes.Square.Only()"),
        ("Square q = new(\"a\")/*?*/;", "Shapes.Square.Square(string side)"),
        ("Square Square = square; Square.Only()/*?*/;", "Shapes.Square.Only()"),
    ]);
}

#[test]
fn overloads() {
    check(&[
        ("shape.Draw(1)/*?*/;", "Shapes.Shape.Draw(int n)"),
        ("shape.Draw(\"a\")/*?*/;", "Shapes.Shape.Draw(string s)"),
        ("shape.Draw(2.5)/*?*/;", "Shapes.Shape.Draw(object o)"),
        ("shape.Draw(s: null)/*?*/;", "Shapes.Shape.Draw(string s)"),
        ("new Square(1)/*?*/;", "Shapes.Square.Square(int side)"),
        // `[…]` is whatever collection holds it.
        ("void P(Square s) { } void P(IEnumerable<string> s) { } void P(IEnumerable<Shape> s) { } // P([square])/*?*/;", "App.Main.P(IEnumerable<Shape> s)"),
        ("void P(Delegate d) { } void P(Func<Shape> d) { } // P(() => square)/*?*/;", "App.Main.P(Func<Shape> d)"),
        ("void P(string s) { } [System.Runtime.CompilerServices.OverloadResolutionPriority(1)] void P(object s) { } // P(\"\")/*?*/;", "App.Main.P(object s)"),
        ("void P(string s) { } [System.Runtime.CompilerServices.OverloadResolutionPriority(1)] void P(Square s) { } // P(Missing.X)/*?*/;", "App.Main.P | App.Main.P"),
        ("void P(byte[] s) { } void P(ReadOnlySpan<byte> s) { } // P([1, 2])/*?*/;", "App.Main.P(ReadOnlySpan<byte> s)"),
        // A call that gives nothing is no value.
        ("void P(Action<Square> a) { } void P<T>(Func<Square, T> f) { } // P(s => s.Only())/*?*/;", "App.Main.P(Action<Square> a)"),
        ("void P(Action a) { } void P(Func<Square> f) { } // P(() => { throw null; })/*?*/;", "App.Main.P(Func<Square> f)"),
        // An explicit conversion is not used to pass an argument.
        ("void P(uint n) { } void P(Percent n) { } // P(3)/*?*/;", "App.Main.P(uint n)"),
        // `T` is what the invariant argument says.
        ("void P<T>(List<T> a, T b) { } void P(object a, object b) { } // P(new List<int?>(), 1)/*?*/;", "App.Main.P(List<T> a, T b)"),
        // A list of anything is no sequence of squares, the reverse holds.
        ("void P(IEnumerable<Square> s) { } void Q(IEnumerable<Shape> s) { } // Q(many)/*?*/;", "App.Main.Q(IEnumerable<Shape> s)"),
        // A block that gives nothing, a task, a value.
        ("Task.Run(() => { })/*?*/;", "System.Threading.Tasks.Task.Run(Action action)"),
        ("Task.Run(async () => { })/*?*/;", "System.Threading.Tasks.Task.Run(Func<Task> function)"),
        ("Task.Run(() => square)/*?*/;", "System.Threading.Tasks.Task.Run(Func<TResult> function)"),
        ("Task.Run(async () => square)/*?*/;", "System.Threading.Tasks.Task.Run(Func<Task<TResult>> function)"),
        ("(await Task.Run(async () => square)).Only()/*?*/;", "Shapes.Square.Only()"),
    ]);
}

#[test]
fn queries() {
    check(&[
        ("many.Select(s => s.Twin()).First().Area()/*?*/;", "Shapes.Shape.Area()"),
        ("many.Where(s => s.Side > 1).ToArray()[0].Only()/*?*/;", "Shapes.Square.Only()"),
        ("many.Select(s => s.Only()/*?*/);", "Shapes.Square.Only()"),
        ("many.Select((s, i) => s)/*?*/;", "System.Linq.Enumerable.Select(this IEnumerable<TSource> source, Func<TSource, int, TResult> selector)"),
        ("(from s in many where s.Side > 1 select s).First().Only()/*?*/;", "Shapes.Square.Only()"),
        ("many.GroupBy(s => s.Side).First().First().Only()/*?*/;", "Shapes.Square.Only()"),
        // A property of that name does not take the call.
        ("many.Count()/*?*/;", "System.Linq.Enumerable.Count(this IEnumerable<TSource> source)"),
        ("new[] { \"1\" }.Select(int.Parse).First().ToString(\"x\")/*?*/;", "System.Int32.ToString(string format)"),
    ]);
}

#[test]
fn extensions() {
    check(&[
        ("square.Paint()/*?*/;", "Shapes.More.Paint(this Shape s)"),
        ("square.Same().Only()/*?*/;", "Shapes.Square.Only()"),
        (
            "More.Paint(square)/*?*/;",
            "Shapes.More.Paint(this Shape s)",
        ),
    ]);
    // Out of reach without its namespace.
    let main = "class A { void F(Shapes.Shape s) { s.Paint()/*?*/; } }";
    assert_eq!(
        said(&[("lib/s.cs", SYSTEM), ("shapes.cs", SHAPES), ("a.cs", main)]),
        "? Member"
    );
}

#[test]
fn functions_held_in_values() {
    check(&[
        ("Func<Square> make = () => square; make()/*?*/;", "? Value"),
        (
            "Func<Square> make = () => square; make().Only()/*?*/;",
            "Shapes.Square.Only()",
        ),
        (
            "new Lazy<Square>(() => square).Value.Only()/*?*/;",
            "Shapes.Square.Only()",
        ),
        (
            "void Local(int n) { } Local(2)/*?*/;",
            "App.Main.Run.Local(int n)",
        ),
    ]);
}

#[test]
fn names_across_files() {
    let system = ("lib/system.cs", SYSTEM);
    let shapes = ("shapes.cs", SHAPES);
    for (files, expected) in [
        // Aliases, and what one file opens for all.
        (vec![("a.cs", "using S = Shapes.Square; class A { void F(S s) { s.Only()/*?*/; } }")], "Shapes.Square.Only()"),
        (vec![("a.cs", "using static Shapes.Shape; class A { void F() { Make()/*?*/; } }")], "Shapes.Shape.Make()"),
        (vec![("p/u.cs", "global using Shapes;"), ("p/a.cs", "class A { void F(Square s) { s.Only()/*?*/; } }")], "Shapes.Square.Only()"),
        (vec![("p/u.cs", "global using Shapes;"), ("q/a.cs", "class A { void F(Square s) { s.Only()/*?*/; } }")], "? Name"),
        // One class in two files.
        (
            vec![("a1.cs", "partial class A { Shapes.Square s; void F() { G()/*?*/; } }"), ("a2.cs", "partial class A { void G() { } }")],
            "A.G()",
        ),
        // The argument decides through a base constructor and through `this`.
        (vec![("a.cs", "class A : Shapes.Square { A() : base(\"x\")/*?*/ { } }")], "Shapes.Square.Square(string side)"),
        (vec![("a.cs", "class A { A(int n) { } A() : this(1)/*?*/ { } }")], "A.A(int n)"),
        (vec![("a.cs", "class A : Shapes.Square { void F() { base.Area()/*?*/; } }")], "Shapes.Square.Area()"),
        // The inner class first, then what the outer one inherits.
        (vec![("a.cs", "class B { protected class In { public void Go() { } } } class A : B { void F() { new In().Go()/*?*/; } } class In { public void Go() { } }")], "B.In.Go()"),
        (vec![("a.cs", "record P(Shapes.Square S); class A { void F(P p) { p.S.Only()/*?*/; } }")], "Shapes.Square.Only()"),
        (vec![("a.cs", "class A(Shapes.Square s) { void F() { s.Only()/*?*/; } }")], "Shapes.Square.Only()"),
        // An override is weighed where the method was first declared.
        (
            vec![("a.cs", "class B { public virtual void W(object o) { } public void W<T>(T o) { } } class C : B { public override void W(object o) { } } class A { void F(C c) { c.W(1)/*?*/; } }")],
            "B.W(T o)",
        ),
        // Reached through the interface alone.
        (vec![("a.cs", "interface I { void Go(); } class C : I { void I.Go() { } } class A { void F(C c) { c.Go()/*?*/; } }")], "? Member"),
        // Two conditions of one file.
        (vec![("a.cs", "class A {\n#if NEW\n void G() { }\n#else\n void G() { }\n#endif\n void F() { G()/*?*/; } }")], "A.G | A.G"),
        // Two projects declare the same helper: nothing says which one is meant.
        (
            vec![
                ("x/h.cs", "namespace H; static class Ext { public static void Go(this string s) { } }"),
                ("y/h.cs", "namespace H; static class Ext { public static void Go(this string s) { } }"),
                ("z/a.cs", "using H; class A { void F() { \"\".Go()/*?*/; } }"),
            ],
            "H.Ext.Go | H.Ext.Go",
        ),
        (
            vec![
                ("x/h.cs", "namespace H; static class Ext { public static void Go(this string s) { } }"),
                ("y/h.cs", "namespace H; static class Ext { public static void Go(this string s, int n = 0) { } }"),
                ("x/a.cs", "using H; class A { void F() { \"\".Go()/*?*/; } }"),
            ],
            "H.Ext.Go(this string s)",
        ),
        // A type nobody declares is of the one namespace all its files import.
        (
            vec![
                ("a.cs", "using Foo.Bar; using Other; class A { void F() { new Client()/*?*/; } }"),
                ("b.cs", "using Foo.Bar; class B { Client c; }"),
            ],
            "Foo.Bar.Client",
        ),
        (vec![("a.cs", "using Foo.Bar; using Other; class A { void F() { new Client()/*?*/; } }")], "? Name"),
        (vec![("a.cs", "using Foo.Bar; class A { void F(Client c) { c.Go()/*?*/; } }")], "? LibraryResult"),
        (vec![("a.cs", "class A { void F() { global::Shapes.Shape.Make()/*?*/; } }")], "Shapes.Shape.Make()"),
        (vec![("a.cs", "class A { void F() { new global::Shapes.Square(1)/*?*/; } }")], "Shapes.Square.Square(int side)"),
        // One name, two numbers of arguments.
        (
            vec![("a.cs", "class P { public static void Go() { } } class P<T> { public static void Go() { } public static T Get() => default; } class A { void F() { P<Shapes.Square>.Get().Only()/*?*/; } }")],
            "Shapes.Square.Only()",
        ),
        // An override of a generic method among its overloads.
        (
            vec![("a.cs", "class L<T> { } class M<T> { } class B { public virtual void V<T>(L<T> l) { } public virtual void V<T>(M<T> m) { } } class C : B { public override void V<T>(L<T> l) { } void F(L<int> l) { V(l)/*?*/; } }")],
            "C.V(L<T> l)",
        ),
        (vec![("a.cs", "struct S { public S(params int[] n) { } } class A { void F() { new S()/*?*/; } }")], "S"),
        // The receiver of an `extension` block is no type.
        (
            vec![("a.cs", "using Shapes; static class E { extension(Square s) { public void Go() { new Square(1)/*?*/; } } }")],
            "Shapes.Square.Square(int side)",
        ),
        (
            vec![("a.cs", "using Shapes; static class E { extension(Square) { public static void Zero(int n) { } } } class A { void F() { Square.Zero(1)/*?*/; } }")],
            "E.Square.Zero(int n)",
        ),
        // Nobody says what `Texts.Hello` is; nobody writes `Rare` either.
        (
            vec![
                ("lib/r.cs", "public class Rare { } public static class Print { public static void Line(string s); public static void Line(Rare r); }"),
                ("a.cs", "class A { void F() { Print.Line(Texts.Hello)/*?*/; } }"),
            ],
            "Print.Line(string s)",
        ),
        // The project file opens the namespace of the tests.
        (
            vec![
                ("lib/x.cs", "namespace Xunit { public static class Assert { public static void Equal(int a, int b); } }"),
                ("lib/n.cs", "namespace NUnit.Framework { public static class Assert { public static void That(bool b); } }"),
                ("a.cs", "class A { void F() { Assert.Equal(1, 1)/*?*/; } }"),
            ],
            "Xunit.Assert.Equal(int a, int b)",
        ),
    ] {
        let mut all = vec![system, shapes];
        all.extend(files.iter().copied());
        assert_eq!(said(&all), expected, "{files:?}");
    }
}

#[test]
fn definitions_that_need_themselves_end() {
    for main in [
        "class A : A { void F() { G()/*?*/; } }",
        "class Foo { Foo Foo; void F() { Foo.G()/*?*/; } }",
        "class A { void F() { var x = x.G()/*?*/; } }",
        "class A<T> : A<A<T>> { void F() { this.G()/*?*/; } }",
    ] {
        said(&[("a.cs", main)]);
    }
    // Trees of controls written as one expression.
    let deep = format!(
        "{}new B(){}",
        "new B { Kids = { ".repeat(40),
        " } }".repeat(40)
    );
    let lists = (0..12).fold("new()".to_string(), |s, _| {
        format!("[{s}, o ? new() : {s}]")
    });
    said(&[("a.cs", &format!("class B {{ public B[] Kids; void F(object o) {{ F({deep}); F({lists}); G()/*?*/; }} }}"))]);
}
