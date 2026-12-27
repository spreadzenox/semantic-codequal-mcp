use sci_lang_ruby::Ruby;
use sci_uast::{flag, ts, Adapter, Kind, Tree};
use std::collections::HashMap;

fn read(source: &str) -> Tree {
    let tree = Ruby.read(source);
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
            "i += 1",
            r#"(assign + target:(name "i") value:(literal int "1"))"#,
        ),
        (
            "a = b = 0",
            r#"(assign target:(name "a") value:(assign target:(name "b") value:(literal int "0")))"#,
        ),
        (
            "a, *b = f()",
            r#"(assign target:(name "a") target:(spread value:(name "b")) value:(call callee:(name "f")))"#,
        ),
        (
            "a = *b",
            r#"(assign target:(name "a") value:(tuple (spread value:(name "b"))))"#,
        ),
        (
            "a ||= 1",
            r#"(assign or target:(name "a") value:(literal int "1"))"#,
        ),
        (
            "a &&= 1",
            r#"(assign and target:(name "a") value:(literal int "1"))"#,
        ),
        ("@x", r#"(member "x" object:(this))"#),
        ("a.b", r#"(member "b" object:(name "a"))"#),
        ("A::B", r#"(member "B" object:(name "A"))"#),
        (
            "a.b c, k: 1",
            r#"(call callee:(member "b" object:(name "a")) arg:(name "c") arg:(named-arg "k" value:(literal int "1")))"#,
        ),
        ("f", r#"(name "f")"#),
        ("f 1", r#"(call callee:(name "f") arg:(literal int "1"))"#),
        ("f?", r#"(call callee:(name "f?"))"#),
        ("f.(1)", r#"(call callee:(name "f") arg:(literal int "1"))"#),
        (
            "T.new(a)",
            r#"(call callee:(member "new" object:(name "T")) arg:(name "a"))"#,
        ),
        (
            "f(&:a)",
            r#"(call callee:(name "f") arg:(unary ref value:(literal symbol ":a")))"#,
        ),
        (
            "f(&b)",
            r#"(call callee:(name "f") arg:(unary ref value:(name "b")))"#,
        ),
        (
            "f(1) { |x| x }",
            r#"(call callee:(name "f") arg:(literal int "1") arg:(function param:(param "x") body:(block (return value:(name "x")))))"#,
        ),
        (
            "f { _2 }",
            r#"(call callee:(name "f") arg:(function param:(param "_1") param:(param "_2") body:(block (return value:(name "_2")))))"#,
        ),
        (
            "f { it }",
            r#"(call callee:(name "f") arg:(function param:(param "it") body:(block (return value:(name "it")))))"#,
        ),
        (
            "a ? b : c",
            r#"(if cond:(name "a") then:(name "b") else:(name "c"))"#,
        ),
        (
            "x = if a then b else c end",
            r#"(assign target:(name "x") value:(if cond:(name "a") then:(name "b") else:(name "c")))"#,
        ),
        (
            "f() if a",
            r#"(if cond:(name "a") then:(block (call callee:(name "f"))))"#,
        ),
        (
            "f() unless a",
            r#"(if cond:(unary not value:(name "a")) then:(block (call callee:(name "f"))))"#,
        ),
        (
            "f() until a",
            r#"(loop while cond:(unary not value:(name "a")) body:(block (call callee:(name "f"))))"#,
        ),
        (
            "begin; f(); end while a",
            r#"(loop do-while cond:(name "a") body:(block (call callee:(name "f"))))"#,
        ),
        (
            "a = b rescue c",
            r#"(assign target:(name "a") value:(try body:(block (name "b")) catch:(catch body:(block (name "c")))))"#,
        ),
        (
            "for a, b in c; end",
            r#"(loop for-each target:(name "a") target:(name "b") iter:(name "c") body:(block))"#,
        ),
        (
            "raise A, 'b'",
            r#"(throw value:(name "A") value:(literal str "'b'"))"#,
        ),
        ("\"a#{b}\"", r##"(template "\"a#{b}\"" part:(name "b"))"##),
        (
            "f(<<~A)\n  x #{y}\nA\n",
            r##"(call callee:(name "f") arg:(template "<<~A\n  x #{y}\nA" part:(name "y")))"##,
        ),
        (
            "x => {a:}",
            r#"(assign target:(map (entry "a" value:(name "a"))) value:(name "x"))"#,
        ),
        ("require 'a/b'", r#"(import "a.b")"#),
        ("require_relative '../a'", r#"(import "../a")"#),
        ("require_relative 'a/b'", r#"(import "./a/b")"#),
        (
            "module A::B; end",
            r#"(class namespace "A.B" body:(block))"#,
        ),
    ] {
        assert_eq!(body(source), expected, "{source}");
    }
}

#[test]
fn a_chained_assignment_is_a_value() {
    let tree = read("a = b = 0");
    let flags: Vec<_> = tree
        .nodes
        .iter()
        .filter(|n| n.kind == Kind::Assign)
        .map(|n| n.is(flag::VALUED))
        .collect();
    assert_eq!(flags, [false, true]);
}

#[test]
fn the_last_value_returns_from_every_branch() {
    for (source, expected) in [
        ("a", r#"(return value:(name "a"))"#),
        (
            "a ? 1 : 2",
            r#"(return value:(if cond:(name "a") then:(literal int "1") else:(literal int "2")))"#,
        ),
        (
            "return 1 if a",
            r#"(if cond:(name "a") then:(block (return value:(literal int "1"))))"#,
        ),
        (
            "if a then 1 elsif b then 2 else 3 end",
            r#"(if cond:(name "a") then:(block (return value:(literal int "1"))) else:(if cond:(name "b") then:(block (return value:(literal int "2"))) else:(block (return value:(literal int "3")))))"#,
        ),
        (
            "1\nrescue A => e\n2\nensure\n3",
            r#"(try body:(block (return value:(literal int "1"))) catch:(catch type:(type "A") target:(name "e") body:(block (return value:(literal int "2")))) finally:(block (literal int "3")))"#,
        ),
        (
            "case a\nwhen 1 then 2\nelse 3 end",
            r#"(switch subject:(name "a") case:(case pattern:(literal int "1") body:(block (return value:(literal int "2")))) case:(case body:(block (return value:(literal int "3")))))"#,
        ),
        (
            "@a = 1",
            r#"(assign target:(member "a" object:(this)) value:(literal int "1"))"#,
        ),
        (
            "@a ||= 1",
            r#"(return value:(assign or target:(member "a" object:(this)) value:(literal int "1")))"#,
        ),
    ] {
        let expected = format!(r#"(function "f" body:(block {expected}))"#);
        assert_eq!(body(&format!("def f\n{source}\nend")), expected, "{source}");
    }
    assert_eq!(body("def f = a"), body("def f; a; end"));
}

#[test]
fn definitions_carry_their_flags() {
    let tree = read(
        "def top; end
        class A
          def initialize; end
          def x=(v); end
          def late; end
          def self.make; end
          private :late
          private def inline; end
          def open; end
          private
          def hidden; end
          class << self
            def build; end
          end
          public
          def shown; end
        end
        def A.far; end",
    );
    let found: Vec<_> = tree
        .functions()
        .map(|f| (tree.name(f), tree.node(f).flags))
        .collect();
    use flag::*;
    assert_eq!(
        found,
        [
            ("top", 0),
            ("initialize", METHOD | CONSTRUCTOR),
            ("x=", METHOD | ACCESSOR),
            ("late", METHOD | PRIVATE),
            ("make", METHOD | STATIC),
            ("inline", METHOD | PRIVATE),
            ("open", METHOD),
            ("hidden", METHOD | PRIVATE),
            ("build", METHOD | STATIC),
            ("shown", METHOD),
            ("A.far", METHOD | STATIC),
        ]
    );
}

#[test]
fn a_broken_file_keeps_its_healthy_functions() {
    let tree = read("class A\n  def ok(x)\n    x\n  end\n\n  def broken(\n    ) ) => 1 +\n  end\n\n  def fine(y)\n    y\n  end\nend\n");
    let names: Vec<_> = tree.functions().map(|f| tree.name(f)).collect();
    assert!(
        names.contains(&"ok") && names.contains(&"fine"),
        "{names:?}"
    );
    assert!(tree.coverage().unread > 0);
}

#[test]
fn extreme_nesting_does_not_overflow() {
    for (open, close) in [
        ("(", ")"),
        ("[", "]"),
        ("f { ", " }"),
        ("if a\n", "\nend"),
        ("->{", "}"),
    ] {
        read(&format!(
            "x = {}1{}",
            open.repeat(5_000),
            close.repeat(5_000)
        ));
    }
    read(&format!("x = {}", vec!["1"; 20_000].join(" + ")));
    read(&format!("x{}", ".y(1)".repeat(20_000)));
}

#[test]
fn nothing_common_is_opaque() {
    let tree = read(include_str!("everything.rb"));
    let opaque: Vec<_> = tree
        .nodes
        .iter()
        .filter(|n| matches!(n.kind, Kind::Opaque | Kind::Unread))
        .map(|n| (tree.text(n.sym), n.start))
        .collect();
    assert!(opaque.is_empty(), "{opaque:?}");
    assert_eq!(tree.unread, []);
}

/// Names and numbers of the grammar tree that the universal tree lacks.
fn lost(source: &str) -> Vec<String> {
    let mut parser = ts::Parser::new();
    parser.set_language(&Ruby.grammar()).unwrap();
    let parsed = parser.parse(source, None).unwrap();
    let tree = Ruby.read(source);
    let mut count: HashMap<&str, i32> = HashMap::new();
    let word = |c: char| !(c.is_alphanumeric() || "_?!@$".contains(c));
    for node in &tree.nodes {
        let text = tree.text(node.sym);
        match node.kind {
            Kind::Template | Kind::Literal if text.contains(['"', '\'', '#']) => {}
            _ => text
                .split(word)
                .for_each(|w| *count.entry(w.trim_start_matches('@')).or_default() += 1),
        }
        match node.kind {
            Kind::Throw => ["raise", "fail"]
                .iter()
                .for_each(|w| *count.entry(w).or_default() += 1),
            Kind::Import => ["require", "require_relative"]
                .iter()
                .for_each(|w| *count.entry(w).or_default() += 1),
            _ => {}
        }
    }
    let mut out = Vec::new();
    let mut stack = vec![parsed.root_node()];
    while let Some(node) = stack.pop() {
        if matches!(
            node.kind(),
            "identifier"
                | "constant"
                | "instance_variable"
                | "class_variable"
                | "global_variable"
                | "hash_key_symbol"
                | "integer"
                | "float"
        ) {
            let text = source[node.byte_range()].trim_start_matches('@');
            let left = count.entry(text).or_default();
            *left -= 1;
            if *left < 0 && !text.contains(['.', '-']) {
                out.push(format!("{text}:{}", node.start_position().row + 1));
            }
        }
        if matches!(node.kind(), "rational" | "complex") {
            continue;
        }
        let mut cursor = node.walk();
        stack.extend(node.children(&mut cursor));
    }
    out
}

#[test]
fn no_name_is_lost() {
    assert_eq!(lost(include_str!("everything.rb")), [""; 0]);
}
