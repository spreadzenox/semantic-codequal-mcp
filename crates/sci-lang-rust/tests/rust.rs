use sci_lang_rust::Rust;
use sci_uast::{flag, Adapter, Kind, Tree};

fn read(source: &str) -> Tree {
    let tree = Rust.read(source);
    assert_eq!(tree.check(), Ok(()), "{}", tree.dump(0));
    tree
}

/// The statements of `source`, read inside a function.
fn body(source: &str) -> String {
    let tree = read(&format!("fn f() {{ {source}\n}}"));
    let block = tree.child(1, sci_uast::Role::Body).unwrap();
    joined(&tree, block)
}

fn items(source: &str) -> String {
    joined(&read(source), 0)
}

fn joined(tree: &Tree, id: u32) -> String {
    let all: Vec<_> = tree.children(id).map(|c| tree.dump(c)).collect();
    all.join(" ")
}

#[test]
fn statements_speak_the_shared_words() {
    for (source, expected) in [
        (
            "i += 1;",
            r#"(assign + target:(name "i") value:(literal int "1"))"#,
        ),
        (
            "let (a, b) = f();",
            r#"(let target:(name "a") target:(name "b") value:(call callee:(name "f")))"#,
        ),
        (
            "let mut x: Vec<u8> = y?;",
            r#"(let target:(name "x") type:(type "Vec<u8>" (type "u8")) value:(unary try value:(name "y")))"#,
        ),
        (
            "x[1..n];",
            r#"(index object:(name "x") index:(slice lo:(literal int "1") hi:(name "n")))"#,
        ),
        (
            "a.b(c.0).await;",
            r#"(unary await value:(call callee:(member "b" object:(name "a")) arg:(member "0" object:(name "c"))))"#,
        ),
        (
            "Vec::<u8>::new();",
            r#"(call callee:(member "new" object:(name "Vec") type:(type "u8")))"#,
        ),
        (
            "<T as D>::f();",
            r#"(call callee:(member "f" object:(type "T") type:(type "D")))"#,
        ),
        (
            "x.parse::<u8>();",
            r#"(call callee:(member "parse" object:(name "x")) type:(type "u8"))"#,
        ),
        (
            "if let Some(x) = y && x > 1 {}",
            r#"(if cond:(binary and left:(let target:(composite type:(type "Some") (name "x")) value:(name "y")) right:(binary > left:(name "x") right:(literal int "1"))) then:(block))"#,
        ),
        (
            "let Some(x) = y else { return };",
            r#"(if cond:(unary not value:(let target:(composite type:(type "Some") (name "x")) value:(name "y"))) then:(block (return)))"#,
        ),
        (
            "let z = if a { 1 } else { 2 };",
            r#"(let target:(name "z") value:(if cond:(name "a") then:(literal int "1") else:(literal int "2")))"#,
        ),
        (
            "for (i, x) in xs {}",
            r#"(loop for-each target:(name "i") target:(name "x") iter:(name "xs") body:(block))"#,
        ),
        (
            "'a: loop { break 'a; }",
            r#"(label "a" body:(loop infinite body:(block (break "a"))))"#,
        ),
        (
            "match x { 1 | 2 => f(), _ if g => {} }",
            r#"(switch subject:(name "x") case:(case pattern:(literal int "1") pattern:(literal int "2") body:(block (call callee:(name "f")))) case:(case pattern:(name "_") guard:(name "g") body:(block)))"#,
        ),
        (
            "xs.map(|x| x);",
            r#"(call callee:(member "map" object:(name "xs")) arg:(function param:(param "x") body:(block (return value:(name "x")))))"#,
        ),
        (
            "P { x: 1, y, ..p };",
            r#"(composite type:(type "P") (entry "x" value:(literal int "1")) (entry "y" value:(name "y")) (spread value:(name "p")))"#,
        ),
        (
            "unsafe { *p };",
            r#"(with unsafe body:(block (unary deref value:(name "p"))))"#,
        ),
    ] {
        assert_eq!(body(source), expected, "{source}");
    }
}

#[test]
fn macros_are_read_as_what_they_say() {
    for (source, expected) in [
        ("vec![a, 1];", r#"(list (name "a") (literal int "1"))"#),
        (
            "vec![0; n];",
            r#"(binary * left:(list (literal int "0")) right:(name "n"))"#,
        ),
        (
            "println!(\"{x} {}\", y.z);",
            r#"(call callee:(name "println") arg:(template "\"{x} {}\"" part:(name "x")) arg:(member "z" object:(name "y")))"#,
        ),
        (
            "format!(\"{x:>w$}\", x = 1);",
            r#"(call callee:(name "format") arg:(template "\"{x:>w$}\"" part:(name "w")) arg:(named-arg "x" value:(literal int "1")))"#,
        ),
        (
            "assert!(a, \"m\");",
            r#"(assert "assert" cond:(name "a") value:(literal str "\"m\""))"#,
        ),
        (
            "assert_eq!(a, b);",
            r#"(assert "assert" cond:(binary == left:(name "a") right:(name "b")))"#,
        ),
        (
            "matches!(x, A | B if c);",
            r#"(binary and left:(let target:(set (name "A") (name "B")) value:(name "x")) right:(name "c"))"#,
        ),
        (
            "info!(id = %a.b, ?c, \"m\");",
            r#"(call callee:(name "info") arg:(named-arg "id" value:(member "b" object:(name "a"))) arg:(name "c") arg:(literal str "\"m\""))"#,
        ),
        (
            "json!({\"a\": [b]});",
            r#"(call callee:(name "json") arg:(map (entry key:(literal str "\"a\"") value:(list (name "b")))))"#,
        ),
        (
            "select! { v = rx.recv() => f(v), else => {} }",
            r#"(switch case:(case pattern:(let target:(name "v") value:(call callee:(member "recv" object:(name "rx")))) body:(block (call callee:(name "f") arg:(name "v")))) case:(case body:(block)))"#,
        ),
    ] {
        assert_eq!(body(source), expected, "{source}");
    }
}

#[test]
fn items_speak_the_shared_words() {
    for (source, expected) in [
        (
            "use a::b::{c, d as e, f::*};",
            r#"(import "a.b" (import-name "c") (import-name "d" target:(name "e"))) (import "a.b.f" (import-name "*"))"#,
        ),
        ("use crate::x;", r#"(import "crate" (import-name "x"))"#),
        ("mod x;", r#"(import "self" (import-name "x"))"#),
        (
            "fn f<'a, T: A + 'a, const N: usize>(x: T) where T: B<u8>, Vec<T>: C {}",
            r#"(function "f" type-param:(type "T" (type "A") (type "B<u8>" (type "u8"))) type-param:(type "N" (type "usize")) param:(param "x" type:(type "T")) body:(block))"#,
        ),
        (
            "impl<T: A> B<T> for C { fn new() {} }",
            r#"(class impl "C" type-param:(type "T" (type "A")) type:(type "C") base:(type "B<T>" (type "T")) body:(block (function "new" body:(block))))"#,
        ),
        (
            "#[derive(Debug)] struct P(u8);",
            r#"(class struct "P" decorator:(decorator "derive" callee:(name "derive") arg:(name "Debug")) body:(block (let target:(name "0") type:(type "u8"))))"#,
        ),
        (
            "#[cfg(unix)] use a;",
            r#"(if preproc cond:(name "unix") then:(block (import "a")))"#,
        ),
        (
            "fn f(&self) -> u8 { 1 }",
            r#"(function "f" param:(param ref "self") type:(type "u8") body:(block (return value:(literal int "1"))))"#,
        ),
        (
            "macro_rules! m { ($x:expr) => { f($x) }; }",
            r#"(function "m" param:(param "$x" type:(type "expr")) body:(block (call callee:(name "f") arg:(name "$x"))))"#,
        ),
        (
            "cfg_if! { if #[cfg(unix)] { fn a() {} } else { fn b() {} } }",
            r#"(if preproc cond:(name "unix") then:(block (function "a" body:(block))) else:(block (function "b" body:(block))))"#,
        ),
    ] {
        assert_eq!(items(source), expected, "{source}");
    }
}

#[test]
fn a_tail_is_returned_only_when_it_is_a_value() {
    let returns = |source: &str| {
        let tree = read(source);
        tree.nodes.iter().filter(|n| n.kind == Kind::Return).count()
    };
    assert_eq!(returns("fn f() -> u8 { g() }"), 1);
    assert_eq!(returns("fn f() { g() }"), 0);
    assert_eq!(returns("fn f() -> u8 { return g() }"), 1);
    assert_eq!(
        returns("fn f() -> u8 { if a { return 1; } else { return 2; } }"),
        2
    );
    assert_eq!(returns("fn f() -> u8 { if a { 1 } else { 2 } }"), 1);
}

/// Names inside macros point at the very bytes of the file.
#[test]
fn macro_arguments_keep_their_offsets() {
    let source = "fn f() { /* é */ g!(format!(\"é{abc}\", déf), vec![abc; h!{ déf }]); }";
    let tree = read(source);
    let names: Vec<_> = tree.nodes.iter().filter(|n| n.kind == Kind::Name).collect();
    assert!(names.len() >= 7, "{}", tree.dump(0));
    for node in names {
        assert_eq!(
            &source[node.start as usize..node.end as usize],
            tree.text(node.sym)
        );
    }
}

#[test]
fn visibility_and_receivers_are_flags() {
    let tree = read("impl A { pub fn new() {} fn m(&mut self) {} } trait T { fn d(&self); }");
    let flags: Vec<_> = tree.functions().map(|f| tree.node(f).flags).collect();
    assert_eq!(
        flags,
        [
            flag::STATIC | flag::CONSTRUCTOR,
            flag::METHOD | flag::PRIVATE,
            flag::METHOD | flag::DECLARATION
        ]
    );
}

/// What the grammar of tree-sitter does not know, read all the same.
#[test]
fn the_grammar_is_helped_in_place() {
    for source in [
        "fn f() { g(&raw, h); }",
        "unsafe extern \"C\" { safe fn f(); pub type T; }",
        "fn f() { let A { b, #[cfg(x)] c, .. } = a; }",
        "fn f() { let a = str![[\"x\"]]; }",
        "fn f() -> R { let a = try!(g()); }",
    ] {
        let tree = read(source);
        assert_eq!(tree.coverage().unread, 0, "{source} {}", tree.dump(0));
        assert!(
            tree.strings.iter().all(|s| s.is_ascii()),
            "{:?}",
            tree.strings
        );
    }
}

#[test]
fn a_broken_file_keeps_its_healthy_functions() {
    let tree = read(
        "fn ok(x: u8) -> u8 { x }\n\nfn broken(: { let = ; \n}\n\nfn fine(y: u8) -> u8 { y }\n",
    );
    let names: Vec<_> = tree.functions().map(|f| tree.name(f).to_owned()).collect();
    assert!(names.contains(&"ok".to_owned()), "{names:?}");
    assert!(names.contains(&"fine".to_owned()), "{names:?}");
    assert!(tree.coverage().unread > 0);
}

#[test]
fn extreme_nesting_does_not_overflow() {
    for (open, close) in [
        ("(", ")"),
        ("[", "]"),
        ("{", "}"),
        ("&", ""),
        ("m!(", ")"),
        ("|x| ", ""),
    ] {
        let n = if open == "m!(" { 300 } else { 20_000 };
        read(&format!(
            "fn f() {{ x = {}1{}; }}",
            open.repeat(n),
            close.repeat(n)
        ));
    }
    read(&format!(
        "fn f() {{ m!{}1{}; }}",
        "(".repeat(5_000),
        ")".repeat(5_000)
    ));
    read(&format!(
        "fn f() {{ x = {}; }}",
        vec!["1"; 20_000].join(" + ")
    ));
    read(&format!(
        "fn f() {{ {} }}",
        "if a {} else ".repeat(5_000) + "{}"
    ));
    read(&format!(
        "type A = {}u8{};",
        "Vec<".repeat(5_000),
        ">".repeat(5_000)
    ));
    read(&format!("type A = {}u8;", "&".repeat(20_000)));
}

#[test]
fn nothing_common_is_opaque() {
    let tree = read(include_str!("everything.rs"));
    let opaque: Vec<_> = tree
        .nodes
        .iter()
        .filter(|n| matches!(n.kind, Kind::Opaque | Kind::Unread))
        .map(|n| (n.start, tree.text(n.sym).to_owned()))
        .collect();
    assert!(opaque.is_empty(), "{opaque:?}");
}

#[test]
fn a_macro_before_a_cut_file_is_read() {
    // The grammar puts the missing `)` after the last byte.
    sci_uast::Adapter::read(&sci_lang_rust::Rust, "quote!()fn w(e->o");
}
