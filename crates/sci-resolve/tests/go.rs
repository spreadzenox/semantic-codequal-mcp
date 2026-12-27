//! Small Go projects, one trap each: the target of the last call of `main.go`.
use sci_resolve::{read, rules, Project};
use std::collections::HashSet;

const LIB: &[(&str, &str)] = &[
    ("builtin/builtin.go", "package builtin\ntype error interface { Error() string }\ntype int int\ntype string string\ntype any = interface{}\nfunc append[S ~[]E, E any](slice S, elems ...E) S\nfunc len(v any) int\nfunc panic(v any)\n"),
    ("log/log.go", "package log\nfunc Print(v ...any)\ntype Logger struct {}\nfunc (l *Logger) Print(v ...any)\n"),
    ("ctx/ctx.go", "package ctx\ntype Stop func()\nfunc With() (int, Stop)\n"),
    ("iter/iter.go", "package iter\ntype Seq2[K, V any] func(yield func(K, V) bool)\n"),
];

fn last_call(files: &[(&str, &str)]) -> String {
    let own = files.iter().map(|f| (*f, false));
    let all: Vec<_> = own.chain(LIB.iter().map(|f| (*f, true))).collect();
    let paths: HashSet<&str> = files.iter().map(|f| f.0).collect();
    let mut units = vec![];
    for ((path, source), library) in &all {
        let tree = sci_langs::read(path, source).expect("an adapter");
        let module = (rules::of(tree.lang).module_of)(path, &paths);
        units.push(read(&tree, source, path, &module, *library));
    }
    units.push(sci_resolve::manifest("go.mod", "module example.com/app\n"));
    let mut p = Project::new(units);
    let answers = p.resolve();
    let main = files.iter().position(|f| f.0.ends_with("main.go")).expect("main.go");
    let calls = &p.units[main].calls;
    let last = (0..calls.len()).max_by_key(|i| calls[*i].span).expect("a call");
    p.name(&answers[main][last].target).replace("example.com.app", "app")
}

/// `main.go` holds `head` and a function made of `body`, next to the package `shapes`.
fn target(head: &str, body: &str) -> String {
    let shapes = (
        "lib/go-shapes/shapes.go",
        "package shapes\ntype Shape interface { Area() int }\ntype Square struct { Side Side; Name string; On func() }\ntype Side int\nfunc (s Side) Half() Side { return s }\nfunc (s *Square) Area() int { return 0 }\nfunc New() (*Square, error) { return nil, nil }\ntype List []Square\nfunc (l List) Len() int { return 0 }\ntype Kind int\nconst (\n\tA Kind = iota\n\tB\n)\nfunc (k Kind) String() string { return \"\" }\n",
    );
    let main = format!("package main\nimport \"ctx\"\nimport \"example.com/app/lib/go-shapes\"\n{head}\nfunc run() {{\n{body}\n}}\nvar _ shapes.Shape\nvar _ ctx.Stop\n");
    last_call(&[shapes, ("main.go", &main)]).replace("app.lib.go-shapes.", "")
}

#[test]
fn values_know_their_methods() {
    for (body, expected) in [
        ("shapes.New()", "New"),
        ("s, err := shapes.New()\n_ = err\ns.Area()", "Square.Area"),
        ("_, err := shapes.New()\nerr.Error()", "builtin.error.Error"),
        ("var s shapes.Shape\ns.Area()", "Shape.Area"),
        ("s := &shapes.Square{}\ns.Side.Half().Half()", "Side.Half"),
        ("shapes.Side(3).Half()", "Side.Half"),
        ("shapes.B.String()", "Kind.String"),
        ("new(shapes.Square).Area()", "Square.Area"),
        // Containers.
        ("m := map[string]*shapes.Square{}\nif s, ok := m[\"\"]; ok {\ns.Area()\n}", "Square.Area"),
        ("m := make(map[shapes.Side]shapes.List)\nfor k, v := range m {\nk.Half()\n_ = v\n}", "Side.Half"),
        ("m := make(map[shapes.Side]shapes.List)\nfor _, v := range m {\nv.Len()\n}", "List.Len"),
        ("var l shapes.List\nfor _, s := range l {\ns.Area()\n}", "Square.Area"),
        ("var l shapes.List\nl[0].Area()", "Square.Area"),
        ("var l shapes.List\nappend(l, l[0]).Len()", "List.Len"),
        ("c := make(chan *shapes.Square)\n(<-c).Area()", "Square.Area"),
        ("c := make(chan *shapes.Square)\nfor s := range c {\ns.Area()\n}", "Square.Area"),
        ("rows := []struct { s shapes.Square }{}\nfor _, r := range rows {\nr.s.Area()\n}", "Square.Area"),
        // A test of the type.
        ("var x any\nif s, ok := x.(*shapes.Square); ok {\ns.Area()\n}", "Square.Area"),
        ("var x any\nswitch v := x.(type) {\ncase shapes.Side:\nv.Half()\n}", "Side.Half"),
        ("var x shapes.Shape\nswitch v := x.(type) {\ncase shapes.Side, *shapes.Square:\nv.Area()\n}", "Shape.Area"),
        // The variable keeps the type of its declaration, and starts there.
        ("var s shapes.Shape\ns = &shapes.Square{}\ns.Area()", "Shape.Area"),
        ("s := shapes.Side(1)\n{\ns := s.Half()\ns.Half()\n}", "Side.Half"),
        ("shapes := shapes.List{}\nshapes.Len()", "List.Len"),
        // Functions held by something.
        ("f := func() {}\nf()", "app.run"),
        ("var s shapes.Square\ns.On()", "? Value"),
        ("var f func() *shapes.Square\nf().Area()", "Square.Area"),
        ("var f func()\nf = func() { f() }", "app.run"),
        ("f := func() {}\nf = other\nf()", "? Expression"),
        ("_, stop := ctx.With()\nstop()", "? Value"),
        ("var f ctx.Stop\nf()", "? Value"),
    ] {
        assert_eq!(target("", body), expected, "{body}");
    }
}

#[test]
fn types_give_what_they_hold() {
    for (head, body, expected) in [
        ("type T struct { *shapes.Square }", "var t T\nt.Area()", "Square.Area"),
        ("type T struct { *shapes.Square }", "var t T\nt.Square.Side.Half()", "Side.Half"),
        ("type T struct { shapes.Shape }", "t := T{}\nt.Area()", "Shape.Area"),
        ("type I interface { shapes.Shape; M() }", "var i I\ni.Area()", "Shape.Area"),
        ("type T = shapes.Square", "var t T\nt.Area()", "Square.Area"),
        ("type T struct { shapes shapes.Side }", "t := T{}\nt.shapes.Half()", "Side.Half"),
        ("type F func() shapes.Side", "var f F\nf().Half()", "Side.Half"),
        ("type F func()", "var f F\nf()", "? Value"),
        ("type F[T any] func() T", "var f F[shapes.Side]\nf().Half()", "Side.Half"),
        // Generics.
        ("type Box[T any] struct { v T }\nfunc (b Box[E]) Get() E { return b.v }", "Box[shapes.Side]{}.Get().Half()", "Side.Half"),
        ("func first[T any](xs []T) T { return xs[0] }", "first([]shapes.Side{}).Half()", "Side.Half"),
        ("func first[T any](xs ...T) T { return xs[0] }", "first[shapes.Side]().Half()", "Side.Half"),
        ("func keys[M ~map[K]V, K comparable, V any](m M) []K { return nil }", "keys(map[shapes.Side]int{})[0].Half()", "Side.Half"),
        ("func apply[T, R any](x T, f func(T) R) R { return f(x) }", "apply(1, func(int) shapes.Side { return 0 }).Half()", "Side.Half"),
        ("import \"iter\"\nfunc all() iter.Seq2[int, shapes.Side] { return nil }", "for _, s := range all() {\ns.Half()\n}", "Side.Half"),
    ] {
        assert_eq!(target(head, body), expected, "{head}\n{body}");
    }
    let bound = "package main\ntype S interface { M() }\nfunc f[T S](x T) { x.M() }\n";
    assert_eq!(last_call(&[("main.go", bound)]), "app.S.M");
    let shadow = "package main\ntype A struct{}\nfunc (a A) M() {}\ntype B struct{}\nfunc (b B) M() {}\nfunc (x A) f(bs []B) { for _, x := range bs { x.M() } }\n";
    assert_eq!(last_call(&[("main.go", shadow)]), "app.B.M");
}

#[test]
fn packages() {
    let log = ("log/log.go", "package log\nfunc Print() {}\n");
    for (main, expected) in [
        ("package main\nimport \"log\"\nfunc f() { log.Print() }", "log.Print"),
        ("package main\nimport \"example.com/app/log\"\nfunc f() { log.Print() }", "app.log.Print"),
        ("package main\nimport \"github.com/x/log\"\nfunc f() { log.Print() }", "github.com.x.log.Print"),
        ("package main\nimport \"github.com/x/go-y/v2\"\nfunc f() { y.Print() }", "github.com.x.go-y.v2.Print"),
        ("package main\nimport \"github.com/x/client\"\nfunc f() { odd.Print() }", "github.com.x.client.Print"),
        ("package main\nimport \"github.com/x/client\"\nfunc f() { client.New().Do() }", "? LibraryResult"),
        // The users of a library say what it does not: `Open` gives a `*DB`.
        ("package main\nimport \"github.com/x/db\"\nfunc g(d *db.DB) {}\nfunc f() {\nx, err := db.Open()\n_ = err\ng(x)\nx.Close()\n}", "github.com.x.db.DB.Close"),
        ("package main\nimport \"github.com/x/db\"\nfunc f() { db.Get[int]() }", "github.com.x.db.Get"),
        ("package main\nimport \"github.com/x/db\"\nfunc f() {\nvar h db.Hook\nh()\n}", "? Value"),
        ("package main\nimport . \"github.com/x/expect\"\nfunc f() { Expect() }", "github.com.x.expect.Expect"),
    ] {
        assert_eq!(last_call(&[log, ("main.go", main)]), expected, "{main}");
    }
    // One name per system: the usual build wins.
    let files = [
        ("a_windows.go", "package main\ntype T struct{}\nfunc (T) M() {}\nfunc g() int { return 0 }\n"),
        ("b.go", "//go:build !windows\n\npackage main\ntype T struct{}\nfunc (T) M() {}\nfunc g() T { return T{} }\n"),
        ("main.go", "package main\nfunc f() { g().M() }\n"),
    ];
    assert_eq!(last_call(&files), "app.T.M");
}

#[test]
fn definitions_that_need_themselves_end() {
    for main in [
        "type A B\ntype B A\nfunc f() { var a A\na.M() }",
        "type A struct { A }\nfunc f() { var a A\na.M() }",
        "type A[T any] []A[A[T]]\nfunc f() { var a A[int]\na[0][0].M() }",
        "func f[T T](x T) { x.M() }",
        "var x = y()\nfunc y() T { return x }\nfunc f() { x.M() }",
    ] {
        last_call(&[("main.go", &format!("package main\n{main}\n"))]);
    }
}
