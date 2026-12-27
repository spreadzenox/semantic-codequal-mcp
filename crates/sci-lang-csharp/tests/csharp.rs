use sci_lang_csharp::CSharp;
use sci_uast::{flag, Adapter, Kind, Tree};

const EVERYTHING: &str = include_str!("everything.cs");

fn read(source: &str) -> Tree {
    let tree = CSharp.read(source);
    if let Err(faults) = tree.check() {
        let at = tree.node(faults[0].node);
        panic!(
            "{faults:?}: {}",
            &source[at.start as usize..at.end as usize]
        );
    }
    tree
}

fn body(source: &str) -> String {
    let tree = read(source);
    assert_eq!(tree.coverage().unread, 0, "{source}");
    tree.children(0)
        .map(|c| tree.dump(c))
        .collect::<Vec<_>>()
        .join(" ")
}

fn check(table: &[(&str, &str)]) {
    for (source, expected) in table {
        assert_eq!(body(source), *expected, "{source}");
    }
}

#[test]
fn statements_speak_the_shared_words() {
    check(&[
        (
            "i++;",
            r#"(assign + target:(name "i") value:(literal int "1"))"#,
        ),
        (
            "a = b = 0;",
            r#"(assign target:(name "a") value:(assign target:(name "b") value:(literal int "0")))"#,
        ),
        (
            "int a = 1, b;",
            r#"(let target:(name "a") type:(type "int") value:(literal int "1")) (let target:(name "b") type:(type "int"))"#,
        ),
        (
            "var (a, b) = f();",
            r#"(let target:(name "a") target:(name "b") value:(call callee:(name "f")))"#,
        ),
        (
            "(a, b) = (b, a);",
            r#"(assign target:(name "a") target:(name "b") value:(tuple (name "b") (name "a")))"#,
        ),
        (
            "Foo x = new(1);",
            r#"(let target:(name "x") type:(type "Foo") value:(call callee:(name "Foo") arg:(literal int "1")))"#,
        ),
        (
            "if (a) f(); else if (b) g(); else h();",
            r#"(if cond:(name "a") then:(block (call callee:(name "f"))) else:(if cond:(name "b") then:(block (call callee:(name "g"))) else:(block (call callee:(name "h")))))"#,
        ),
        (
            "foreach (var x in xs) f(x);",
            r#"(loop for-each target:(name "x") iter:(name "xs") body:(block (call callee:(name "f") arg:(name "x"))))"#,
        ),
        (
            "foreach (Foo x in xs) f(x);",
            r#"(loop for-each type:(type "Foo") target:(name "x") iter:(name "xs") body:(block (call callee:(name "f") arg:(name "x"))))"#,
        ),
        (
            "using (Foo a = f()) { g(); }",
            r#"(with using item:(item type:(type "Foo") value:(call callee:(name "f")) target:(name "a")) body:(block (call callee:(name "g"))))"#,
        ),
        (
            "using var a = f(); g();",
            r#"(with using item:(item value:(call callee:(name "f")) target:(name "a")) body:(block (call callee:(name "g"))))"#,
        ),
        (
            "using (var a = f()) { g(); }",
            r#"(with using item:(item value:(call callee:(name "f")) target:(name "a")) body:(block (call callee:(name "g"))))"#,
        ),
        (
            "lock (a) f();",
            r#"(with lock item:(item value:(name "a")) body:(block (call callee:(name "f"))))"#,
        ),
        (
            "switch (x) { case 1: case 2: f(); break; default: g(); break; }",
            r#"(switch subject:(name "x") case:(case pattern:(literal int "1") pattern:(literal int "2") body:(block (call callee:(name "f")) (break))) case:(case body:(block (call callee:(name "g")) (break))))"#,
        ),
        (
            "using A.B; using C = D.E; using static F.G;",
            r#"(import "A.B" (import-name "*")) (import "D.E" (import-name "" target:(name "C"))) (import "F.G" (import-name "*"))"#,
        ),
    ]);
}

#[test]
fn expressions_speak_the_shared_words() {
    check(&[
        (
            "f(a, k: 1);",
            r#"(call callee:(name "f") arg:(name "a") arg:(named-arg "k" value:(literal int "1")))"#,
        ),
        (
            "a?.b.c();",
            r#"(call callee:(member "c" object:(member "b" object:(name "a"))))"#,
        ),
        (
            "a?.b?[0]?.c();",
            r#"(call callee:(member "c" object:(index object:(member "b" object:(name "a")) index:(literal int "0"))))"#,
        ),
        (
            "a.F<int>(b);",
            r#"(call callee:(member "F" object:(name "a")) type:(type "int") arg:(name "b"))"#,
        ),
        (
            "f(x => x);",
            r#"(call callee:(name "f") arg:(function param:(param "x") body:(block (return value:(name "x")))))"#,
        ),
        (
            "x = a ? b : c;",
            r#"(assign target:(name "x") value:(if cond:(name "a") then:(name "b") else:(name "c")))"#,
        ),
        (
            "x = $\"n {a} {b:x}\";",
            r#"(assign target:(name "x") value:(template "$\"n {a} {b:x}\"" part:(name "a") part:(name "b")))"#,
        ),
        (
            "x = a[1..n];",
            r#"(assign target:(name "x") value:(index object:(name "a") index:(slice lo:(literal int "1") hi:(name "n"))))"#,
        ),
        (
            "x = new A { B = 1 };",
            r#"(assign target:(name "x") value:(composite type:(type "A") (entry "B" value:(literal int "1"))))"#,
        ),
        (
            "x = a is not null;",
            r#"(assign target:(name "x") value:(binary is-not left:(name "a") right:(literal null "null")))"#,
        ),
        (
            "x = a is B b;",
            r#"(assign target:(name "x") value:(binary instance-of left:(name "a") right:(item value:(type "B") target:(name "b"))))"#,
        ),
        (
            "x = a switch { 1 => b, _ => c };",
            r#"(assign target:(name "x") value:(switch subject:(name "a") case:(case pattern:(literal int "1") body:(name "b")) case:(case pattern:(name "_") body:(name "c"))))"#,
        ),
        (
            "x = from a in b where a.c select f(a);",
            r#"(assign target:(name "x") value:(comp generator (clause target:(name "a") iter:(name "b") guard:(member "c" object:(name "a"))) value:(call callee:(name "f") arg:(name "a"))))"#,
        ),
        (
            "x = [1, .. a];",
            r#"(assign target:(name "x") value:(list (literal int "1") (spread value:(name "a"))))"#,
        ),
    ]);
}

#[test]
fn members_speak_the_shared_words() {
    check(&[
        (
            "namespace A.B; class C;",
            r#"(class namespace "A.B" body:(block (class struct "C")))"#,
        ),
        (
            "record P(int X) : B(X);",
            r#"(class record "P" base:(type "B") body:(block (function "P" param:(param "X" type:(type "int")) body:(block (call callee:(super) arg:(name "X"))))))"#,
        ),
        (
            "class A { int P { get; set; } = 1; }",
            r#"(class struct "A" body:(block (let target:(name "P") type:(type "int") value:(literal int "1"))))"#,
        ),
        (
            "class A { int P => 1; }",
            r#"(class struct "A" body:(block (function "P" type:(type "int") body:(block (return value:(literal int "1"))))))"#,
        ),
        (
            "class A { int P { get => p; set => p = value; } }",
            r#"(class struct "A" body:(block (function "P" type:(type "int") body:(block (return value:(name "p")))) (function "P" param:(param "value" type:(type "int")) body:(block (assign target:(name "p") value:(name "value"))))))"#,
        ),
        (
            "class A { void F() => g(); }",
            r#"(class struct "A" body:(block (function "F" type:(type "void") body:(block (call callee:(name "g"))))))"#,
        ),
        (
            "[X(1)] class A<T> : B<T> where T : C, new() { }",
            r#"(class struct "A" decorator:(decorator "X" callee:(name "X") arg:(literal int "1")) type-param:(type "T" (type "C") (type "new()")) base:(type "B<T>" (type "T")) body:(block))"#,
        ),
    ]);
}

#[test]
fn flags_follow_the_modifiers() {
    let tree = read(
        "static class A { public static async Task F(this string s) { } void G() { } \
         public abstract void H(); IEnumerable<int> I() { yield return 1; } A(params int[] a) { } }",
    );
    let flags: Vec<_> = tree
        .functions()
        .map(|f| (tree.name(f), tree.node(f).flags))
        .collect();
    let hidden = flag::METHOD | flag::PRIVATE;
    assert_eq!(
        flags,
        [
            ("F", flag::METHOD | flag::STATIC | flag::ASYNC),
            ("G", hidden),
            ("H", flag::METHOD | flag::DECLARATION),
            ("I", hidden | flag::GENERATOR),
            ("A", hidden | flag::CONSTRUCTOR),
        ]
    );
}

#[test]
fn every_preprocessor_branch_is_read_where_it_stands() {
    let source = "class A {\n#if X\n int F() => x();\n#elif Y && Z\n int F() => y();\n#else\n \
                  #if W\n int F() => w();\n #else\n int F() => v();\n #endif\n#endif\n}";
    let tree = read(source);
    let calls: Vec<_> = (0..tree.nodes.len() as u32)
        .filter(|n| tree.node(*n).kind == Kind::Call)
        .map(|n| &source[tree.node(n).start as usize..tree.node(n).end as usize])
        .collect();
    assert_eq!(calls, ["x()", "y()", "w()", "v()"]);
    assert_eq!(tree.coverage().unread, 0);

    // One body, two signatures: the second is a declaration.
    assert_eq!(
        body("class A {\n#if X\n int F()\n#else\n long F()\n#endif\n { return 1; }\n}"),
        r#"(class struct "A" body:(block (function "F" type:(type "int") body:(block (return value:(literal int "1")))) (if preproc cond:(literal symbol "X") then:(block) else:(block (function "F" type:(type "long"))))))"#
    );
}

#[test]
fn a_broken_file_keeps_its_healthy_functions() {
    let tree = read(
        "class A {\n int Ok(int x) { return x; }\n void Broken( { if ( ) ; }\n int Fine(int y) { return y; }\n}\n",
    );
    let names: Vec<_> = tree.functions().map(|f| tree.name(f)).collect();
    assert!(
        names.contains(&"Ok") && names.contains(&"Fine"),
        "{names:?}"
    );
    assert!(tree.coverage().unread > 0);
}

/// Cut and glued anywhere, the file still gives a tree that keeps the contract.
#[test]
fn a_damaged_file_keeps_the_contract() {
    let n = EVERYTHING.len();
    for i in 0..60 {
        let (a, b) = (i * 7919 % n, i * 104_729 % n);
        let (a, b) = (a.min(b), a.max(b).min(a.min(b) + 1 + i * 31));
        let (Some(head), Some(tail)) = (EVERYTHING.get(..a), EVERYTHING.get(b..)) else {
            continue;
        };
        read(&format!("{head}{tail}"));
        read(head);
    }
}

#[test]
fn extreme_nesting_does_not_overflow() {
    let deep = |open: &str, close: &str| {
        read(&format!(
            "x = {}1{};",
            open.repeat(5_000),
            close.repeat(5_000)
        ));
    };
    deep("(", ")");
    deep("f(", ")");
    deep("new A { B = ", "}");
    deep("a?.b(", ")");
    read(&format!("x = {};", vec!["1"; 20_000].join(" + ")));
    read(&format!("x = a{};", "?.b".repeat(5_000)));
    read(&format!(
        "{}f();{}",
        "if (a) {".repeat(5_000),
        "}".repeat(5_000)
    ));
    read(&format!(
        "{} x;",
        "A<".repeat(3_000) + "B" + &">".repeat(3_000)
    ));
    read(&format!(
        "{}f();\n{}",
        "#if A\n".repeat(3_000),
        "#else\n#endif\n".repeat(3_000)
    ));
    read(&format!(
        "#if A\nf();\n{}#endif\n",
        "#elif B\ng();\n".repeat(500)
    ));
}

#[test]
fn nothing_common_is_opaque() {
    let tree = read(EVERYTHING);
    let opaque: Vec<_> = tree
        .nodes
        .iter()
        .filter(|n| matches!(n.kind, Kind::Opaque | Kind::Unread))
        .map(|n| tree.text(n.sym))
        .collect();
    assert!(opaque.is_empty(), "{opaque:?}");
    assert_eq!(tree.coverage().unread, 0);
}
