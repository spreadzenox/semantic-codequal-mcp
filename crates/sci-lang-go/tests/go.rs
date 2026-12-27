use sci_lang_go::Go;
use sci_uast::{flag, Adapter, Kind, Tree};

fn read(source: &str) -> Tree {
    let tree = Go.read(source);
    assert_eq!(tree.check(), Ok(()), "{}", tree.dump(0));
    tree
}

fn body(source: &str) -> String {
    let tree = read(source);
    tree.children(0)
        .map(|c| tree.dump(c))
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn statements_speak_the_shared_words() {
    for (source, expected) in [
        (
            "i++",
            r#"(assign + target:(name "i") value:(literal int "1"))"#,
        ),
        (
            "x := 1",
            r#"(let target:(name "x") value:(literal int "1"))"#,
        ),
        (
            "a, b := f()",
            r#"(let target:(name "a") target:(name "b") value:(call callee:(name "f")))"#,
        ),
        (
            "a, b = b, a",
            r#"(assign target:(name "a") target:(name "b") value:(name "b") value:(name "a"))"#,
        ),
        (
            "var x, y int",
            r#"(let target:(name "x") target:(name "y") type:(type "int"))"#,
        ),
        (
            "const (\nA K = iota\nB\n)",
            r#"(let target:(name "A") type:(type "K") value:(name "iota")) (let target:(name "B"))"#,
        ),
        (
            "import j \"encoding/json\"",
            r#"(import "encoding.json" (import-name "" target:(name "j")))"#,
        ),
        (
            "import . \"./near\"",
            r#"(import "./near" (import-name "*"))"#,
        ),
        ("for {}", r#"(loop infinite body:(block))"#),
        ("for a {}", r#"(loop while cond:(name "a") body:(block))"#),
        (
            "for i := 0; i < n; i++ {}",
            r#"(loop for-c init:(let target:(name "i") value:(literal int "0")) cond:(binary < left:(name "i") right:(name "n")) step:(assign + target:(name "i") value:(literal int "1")) body:(block))"#,
        ),
        (
            "for k, v := range m {}",
            r#"(loop for-each target:(name "k") target:(name "v") iter:(name "m") body:(block))"#,
        ),
        (
            "for range 3 {}",
            r#"(loop for-each iter:(literal int "3") body:(block))"#,
        ),
        (
            "out:\nfor { break out }",
            r#"(label "out" body:(block (loop infinite body:(block (break "out")))))"#,
        ),
        (
            "if a {} else if b {} else {}",
            r#"(if cond:(name "a") then:(block) else:(if cond:(name "b") then:(block) else:(block)))"#,
        ),
        (
            "if e := f(); e != nil {}",
            r#"(block (let target:(name "e") value:(call callee:(name "f"))) (if cond:(binary != left:(name "e") right:(literal null "nil")) then:(block)))"#,
        ),
        (
            "switch v := x.(type) {\ncase int, *T:\ndefault:\n}",
            r#"(switch subject:(let target:(name "v") value:(name "x")) case:(case pattern:(type "int") pattern:(type "*T") body:(block)) case:(case body:(block)))"#,
        ),
        (
            "select {\ncase v := <-c:\ncase c <- 1:\n}",
            r#"(switch receive case:(case pattern:(let target:(name "v") value:(unary receive value:(name "c"))) body:(block)) case:(case pattern:(binary send left:(name "c") right:(literal int "1")) body:(block)))"#,
        ),
        ("go f()", r#"(spawn value:(call callee:(name "f")))"#),
        (
            "v, ok := x.(T)",
            r#"(let target:(name "v") target:(name "ok") value:(cast type:(type "T") value:(name "x")))"#,
        ),
        (
            "_, ok := x.(T)",
            r#"(let target:(name "_") target:(name "ok") value:(binary instance-of left:(name "x") right:(type "T")))"#,
        ),
        (
            "x[1:n]",
            r#"(index object:(name "x") index:(slice lo:(literal int "1") hi:(name "n")))"#,
        ),
        (
            "a.b(c...)",
            r#"(call callee:(member "b" object:(name "a")) arg:(spread value:(name "c")))"#,
        ),
        (
            "x = p.Of[int](1)",
            r#"(assign target:(name "x") value:(call callee:(member "Of" object:(name "p")) type:(type "int") arg:(literal int "1")))"#,
        ),
        (
            "x = fs[i](1)",
            r#"(assign target:(name "x") value:(call callee:(index object:(name "fs") index:(name "i")) arg:(literal int "1")))"#,
        ),
        (
            "x = float64(y)",
            r#"(assign target:(name "x") value:(cast type:(type "float64") value:(name "y")))"#,
        ),
        (
            "x = &T{A: 1}",
            r#"(assign target:(name "x") value:(unary ref value:(composite type:(type "T") (entry "A" value:(literal int "1")))))"#,
        ),
        (
            "x = map[K]V{a: {1}}",
            r#"(assign target:(name "x") value:(composite type:(type "map[K]V" (type "K") (type "V")) (entry key:(name "a") value:(composite (literal int "1")))))"#,
        ),
        (
            "x = new(p.T)",
            r#"(assign target:(name "x") value:(call callee:(member "T" object:(name "p"))))"#,
        ),
        (
            "x = new(f(1))",
            r#"(assign target:(name "x") value:(call callee:(name "new") arg:(call callee:(name "f") arg:(literal int "1"))))"#,
        ),
        (
            "x = func(a int) int { return a }",
            r#"(assign target:(name "x") value:(function param:(param "a" type:(type "int")) type:(type "int") body:(block (return value:(name "a")))))"#,
        ),
    ] {
        assert_eq!(body(&format!("{source}\n")), expected, "{source}");
    }
}

#[test]
fn declarations_speak_the_shared_words() {
    for (source, expected) in [
        (
            "func (s *S[T]) M(a, b int) (int, error) {}",
            r#"(function "S.M" param:(param "s" type:(type "*S[T]" (type "T"))) param:(param "a" type:(type "int")) param:(param "b" type:(type "int")) type:(type "(int,error)" (type "int") (type "error")) body:(block))"#,
        ),
        (
            "func f() (err error) { return }",
            r#"(function "f" type:(type "error") body:(block (let target:(name "err") type:(type "error")) (return)))"#,
        ),
        (
            "type S struct {\n*p.B\nID int `json:\"id\"`\n}",
            r#"(class struct "S" base:(type "*p.B") body:(block (let decorator:(decorator "json" callee:(name "json") arg:(literal str "\"id\"")) target:(name "ID") type:(type "int"))))"#,
        ),
        (
            "type I interface {\nio.Reader\nM(int) error\n}",
            r#"(class interface "I" base:(type "io.Reader") body:(block (function "M" param:(param type:(type "int")) type:(type "error"))))"#,
        ),
        (
            "type N interface { ~int | string }",
            r#"(class interface "N" base:(type "~int|string" (type "~int") (type "string")) body:(block))"#,
        ),
        (
            "func f[K comparable, V ~int](k K) {}",
            r#"(function "f" type-param:(type "K" (type "comparable")) type-param:(type "V" (type "~int")) param:(param "k" type:(type "K")) body:(block))"#,
        ),
        (
            "type L[T any] []T",
            r#"(class alias "L" type-param:(type "T" (type "any")) type:(type "[]T" (type "T")))"#,
        ),
        (
            "type A = []B",
            r#"(class alias "A" type:(type "[]B" (type "B")))"#,
        ),
    ] {
        assert_eq!(body(&format!("{source}\n")), expected, "{source}");
    }
}

#[test]
fn flags_and_package_are_kept() {
    let tree = read("package shop\nconst A = 1\nfunc (T) m(xs ...int)\nvar p = new(T)\n");
    assert_eq!(tree.name(0), "shop");
    let has = |kind, flags| tree.nodes.iter().any(|n| n.kind == kind && n.is(flags));
    assert!(has(Kind::Let, flag::VALUED));
    assert!(has(Kind::Function, flag::METHOD) && has(Kind::Function, flag::DECLARATION));
    assert!(has(Kind::Param, flag::VARIADIC));
    assert!(has(Kind::Call, flag::NEW));
}

#[test]
fn comments_are_not_part_of_a_type() {
    let tree = read("var x struct {\n\tA int // one\n\t/* two */ B int\n}\n");
    assert!(
        tree.strings.contains(&"struct{AintBint}".to_owned()),
        "{:?}",
        tree.strings
    );
}

#[test]
fn values_given_to_new_do_not_disturb_their_neighbours() {
    let source = "package p\nvar a, b, c = new([]int), new(f(new(3))), new(T)\nvar s = \"new(\"\n";
    let tree = read(source);
    assert_eq!(tree.coverage().unread, 0);
    for node in tree.nodes.iter().filter(|n| n.kind == Kind::Name) {
        assert_eq!(
            &source[node.start as usize..node.end as usize],
            tree.text(node.sym)
        );
    }
    let new = tree
        .nodes
        .iter()
        .filter(|n| n.kind == Kind::Call && n.is(flag::NEW));
    assert_eq!(new.count(), 2);
}

#[test]
fn a_broken_file_keeps_its_healthy_functions() {
    let tree = read("package p\n\nfunc ok(x int) int {\n\treturn x\n}\n\nfunc broken( {\n\tif = = (\n}\n\nfunc fine(y int) int {\n\treturn y\n}\n");
    let names: Vec<_> = tree.functions().map(|f| tree.name(f).to_owned()).collect();
    assert!(names.contains(&"ok".to_owned()), "{names:?}");
    assert!(names.contains(&"fine".to_owned()), "{names:?}");
    assert!(tree.coverage().unread > 0);
}

#[test]
fn extreme_nesting_does_not_overflow() {
    let deep = |open: &str, close: &str| open.repeat(20_000) + "1" + &close.repeat(20_000);
    read(&format!("var x = {}", deep("(", ")")));
    read(&format!("var x = {}", deep("f(", ")")));
    read(&format!("var x = {}", vec!["1"; 20_000].join(" + ")));
    read(&format!("var x {}int", "[]".repeat(5_000)));
    read(&format!("var x {}int", "*".repeat(5_000)));
    read(&format!("func f() {{ {} }}", deep("if a { ", " }")));
    read(&format!("var x = {}", "new(".repeat(5_000)));
}

#[test]
fn nothing_common_is_opaque() {
    let tree = read(include_str!("everything.go"));
    assert_eq!(tree.coverage().unread, 0, "{:?}", tree.unread);
    let opaque: Vec<_> = tree
        .nodes
        .iter()
        .filter(|n| matches!(n.kind, Kind::Opaque | Kind::Unread))
        .map(|n| tree.text(n.sym).to_owned())
        .collect();
    assert!(opaque.is_empty(), "{opaque:?}");
}
