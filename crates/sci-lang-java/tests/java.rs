use sci_lang_java::Java;
use sci_uast::{flag, Adapter, Kind, Op, Tree};

const EVERYTHING: &str = include_str!("everything.java");

fn read(source: &str) -> Tree {
    sci_uast::fuel::start(source.len());
    let tree = Java.read(source);
    if let Err(faults) = tree.check() {
        let at = tree.node(faults[0].node);
        panic!("{faults:?}: {}", &source[at.start as usize..at.end as usize]);
    }
    tree
}

fn check(table: &[(&str, &str)]) {
    for (source, expected) in table {
        let tree = read(source);
        assert_eq!(tree.coverage().unread, 0, "{source}");
        let said: Vec<_> = tree.children(0).map(|c| tree.dump(c)).collect();
        assert_eq!(said.join(" "), *expected, "{source}");
    }
}

#[test]
fn statements_speak_the_shared_words() {
    check(&[
        ("i++;", r#"(assign + target:(name "i") value:(literal int "1"))"#),
        ("a = b = 0;", r#"(assign target:(name "a") value:(assign target:(name "b") value:(literal int "0")))"#),
        (
            "int a = 1, b[];",
            r#"(let target:(name "a") type:(type "int") value:(literal int "1")) (let target:(name "b") type:(type "int[]" (type "int")))"#,
        ),
        ("var a = f();", r#"(let target:(name "a") value:(call callee:(name "f")))"#),
        (
            "if (a) f(); else if (b) g(); else h();",
            r#"(if cond:(name "a") then:(block (call callee:(name "f"))) else:(if cond:(name "b") then:(block (call callee:(name "g"))) else:(block (call callee:(name "h")))))"#,
        ),
        (
            "for (var x : xs) f(x);",
            r#"(loop for-each target:(name "x") iter:(name "xs") body:(block (call callee:(name "f") arg:(name "x"))))"#,
        ),
        (
            "for (Foo x : xs) f(x);",
            r#"(loop for-each type:(type "Foo") target:(name "x") iter:(name "xs") body:(block (call callee:(name "f") arg:(name "x"))))"#,
        ),
        (
            "try (Foo a = f()) { g(); }",
            r#"(with using item:(item type:(type "Foo") value:(call callee:(name "f")) target:(name "a")) body:(block (call callee:(name "g"))))"#,
        ),
        (
            "try (a) { g(); } catch (A | b.C e) { h(); }",
            r#"(try body:(block (with using item:(item value:(name "a")) body:(block (call callee:(name "g"))))) catch:(catch type:(type "A") type:(type "b.C") target:(name "e") body:(block (call callee:(name "h")))))"#,
        ),
        (
            "synchronized (a) { f(); }",
            r#"(with lock item:(item value:(name "a")) body:(block (call callee:(name "f"))))"#,
        ),
        (
            "switch (x) { case 1: case 2: f(); break; default: g(); }",
            r#"(switch subject:(name "x") case:(case pattern:(literal int "1") body:(block)) case:(case pattern:(literal int "2") body:(block (call callee:(name "f")) (break))) case:(case body:(block (call callee:(name "g")))))"#,
        ),
        (
            "switch (x) { case 1, 2 -> f(); default -> g(); }",
            r#"(switch subject:(name "x") case:(case pattern:(literal int "1") pattern:(literal int "2") body:(block (call callee:(name "f")))) case:(case body:(block (call callee:(name "g")))))"#,
        ),
        (
            "import a.b.C; import a.b.*; import static a.B.f;",
            r#"(import "a.b" (import-name "C")) (import "a.b" (import-name "*")) (import "a.B" (import-name "f"))"#,
        ),
        ("a: for (;;) break a;", r#"(label "a" body:(block (loop for-c body:(block (break "a")))))"#),
        ("assert a : b;", r#"(assert cond:(name "a") value:(name "b"))"#),
    ]);
}

#[test]
fn expressions_speak_the_shared_words() {
    check(&[
        ("a.b.c();", r#"(call callee:(member "c" object:(member "b" object:(name "a"))))"#),
        ("a.<B>f(c);", r#"(call callee:(member "f" object:(name "a")) type:(type "B") arg:(name "c"))"#),
        (
            "x = new a.B<C>(1);",
            r#"(assign target:(name "x") value:(call callee:(member "B" object:(name "a")) type:(type "C") arg:(literal int "1")))"#,
        ),
        (
            "x = new A(1) { int b; };",
            r#"(assign target:(name "x") value:(call callee:(class struct "" base:(type "A") body:(block (let target:(name "b") type:(type "int")))) arg:(literal int "1")))"#,
        ),
        (
            "f(x -> x);",
            r#"(call callee:(name "f") arg:(function param:(param "x") body:(block (return value:(name "x")))))"#,
        ),
        ("f(A::b, C::new);", r#"(call callee:(name "f") arg:(member "b" object:(name "A")) arg:(member "new" object:(name "C")))"#),
        ("x = a ? b : c;", r#"(assign target:(name "x") value:(if cond:(name "a") then:(name "b") else:(name "c")))"#),
        (
            "x = a instanceof B b;",
            r#"(assign target:(name "x") value:(binary instance-of left:(name "a") right:(item value:(type "B") target:(name "b"))))"#,
        ),
        (
            "x = switch (a) { case 1 -> b; default -> { yield c; } };",
            r#"(assign target:(name "x") value:(switch subject:(name "a") case:(case pattern:(literal int "1") body:(name "b")) case:(case body:(block (break value:(name "c"))))))"#,
        ),
        ("x = new int[n];", r#"(assign target:(name "x") value:(call callee:(name "int[]") arg:(name "n")))"#),
        (
            "x = new int[] {1};",
            r#"(assign target:(name "x") value:(composite type:(type "int[]" (type "int")) (literal int "1")))"#,
        ),
        ("x = (A) b;", r#"(assign target:(name "x") value:(cast type:(type "A") value:(name "b")))"#),
        ("x = A.class;", r#"(assign target:(name "x") value:(unary typeof value:(type "A")))"#),
        ("x = a[1];", r#"(assign target:(name "x") value:(index object:(name "a") index:(literal int "1")))"#),
    ]);
}

#[test]
fn declarations_speak_the_shared_words() {
    check(&[
        (
            "package a.b; class A<T extends B> extends C<T> implements D { @X(y = 1) int f(@Z int a, String... b) { return a; } }",
            concat!(
                r#"(class namespace "a.b" body:(block (class struct "A" type-param:(type "T" (type "B")) base:(type "C<T>" (type "T")) base:(type "D") body:(block "#,
                r#"(function "f" decorator:(decorator "X" callee:(name "X") arg:(named-arg "y" value:(literal int "1"))) "#,
                r#"param:(param "a" decorator:(decorator "Z" callee:(name "Z")) type:(type "int")) param:(param "b" type:(type "String")) type:(type "int") body:(block (return value:(name "a"))))))))"#
            ),
        ),
        (
            "enum A { B, C(1) { }; int d; }",
            r#"(class enum "A" body:(block (let target:(name "B")) (let target:(name "C") value:(call callee:(class struct "" base:(type "A") body:(block)) arg:(literal int "1"))) (let target:(name "d") type:(type "int"))))"#,
        ),
        (
            "record A(int b) { }",
            r#"(class record "A" body:(block (function "A" param:(param "b" type:(type "int")))))"#,
        ),
        (
            "record A(int b) { A { f(); } }",
            r#"(class record "A" body:(block (function "A" param:(param "b" type:(type "int")) body:(block (call callee:(name "f"))))))"#,
        ),
        ("class A { List<? extends B> c; }", r#"(class struct "A" body:(block (let target:(name "c") type:(type "List<? extends B>" (type "? extends B" (type "B"))))))"#),
    ]);
}

#[test]
fn everything_is_understood() {
    let tree = read(EVERYTHING);
    assert_eq!(tree.unread, vec![], "{:?}", tree.unread.iter().map(|(a, b)| &EVERYTHING[*a as usize..*b as usize]).collect::<Vec<_>>());
    let opaque: Vec<_> = tree.nodes.iter().filter(|n| n.kind == Kind::Opaque).map(|n| tree.text(n.sym)).collect();
    assert_eq!(opaque, [""; 0]);
}

#[test]
fn flags_say_what_the_words_do_not() {
    let tree = read("class A { private static final int B = 1; private A() {} abstract void f(); static void g(int... x) {} }\nrecord R(int x) {}");
    let of = |name: &str| *tree.nodes.iter().find(|n| matches!(n.kind, Kind::Function | Kind::Param) && tree.text(n.sym) == name).unwrap();
    let constant = tree.nodes.iter().find(|n| n.kind == Kind::Let).unwrap();
    assert!(constant.is(flag::PRIVATE) && constant.is(flag::STATIC) && constant.is(flag::VALUED));
    assert!(of("A").is(flag::CONSTRUCTOR) && of("A").is(flag::PRIVATE));
    assert!(of("f").is(flag::DECLARATION) && of("f").is(flag::METHOD) && !of("f").is(flag::STATIC));
    assert!(of("g").is(flag::STATIC));
    assert!(tree.nodes.iter().any(|n| n.kind == Kind::Param && n.is(flag::VARIADIC)));
    assert!(tree.nodes.iter().any(|n| n.kind == Kind::Param && n.is(flag::HELD)));
    let tree = read("a = B::c; a = B.c;");
    let members: Vec<bool> = tree.nodes.iter().filter(|n| n.kind == Kind::Member).map(|n| n.is(flag::LAMBDA)).collect();
    assert_eq!(members, [true, false]);
}

#[test]
fn conformance_functions_are_read() {
    let tree = read(include_str!("../../sci-langs/conformance/conformance.java"));
    assert_eq!((tree.coverage().unread, tree.functions().count()), (0, 8));
}

#[test]
fn a_broken_file_keeps_its_healthy_functions() {
    let tree = read("class A { int good() { return 1; } void bad( { x. } int also() { return f(2); } }");
    let names: Vec<_> = tree.functions().map(|f| tree.name(f)).collect();
    assert!(names.contains(&"good"), "{names:?}");
    assert!(tree.coverage().unread > 0);
    for end in (0..EVERYTHING.len()).filter(|i| EVERYTHING.is_char_boundary(*i)).step_by(7) {
        read(&EVERYTHING[..end]);
        read(&EVERYTHING[end..]);
    }
}

#[test]
fn deep_nesting_ends() {
    for (open, close) in [("(", ")"), ("f(", ")"), ("!", ""), ("new int[]{", "}"), ("x -> ", ""), ("a + ", "")] {
        read(&format!("class A {{ Object a = {}1{}; }}", open.repeat(3000), close.repeat(3000)));
    }
    let blocks = format!("class A {{ void f() {{ {} {} }} }}", "if (a) {".repeat(2000), "}".repeat(2000));
    assert!(read(&blocks).nodes.iter().any(|n| n.op == Op::Struct));
}
