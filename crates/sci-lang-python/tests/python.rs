use sci_lang_python::Python;
use sci_uast::{Adapter, Kind, Tree};

fn read(source: &str) -> Tree {
    let tree = Python.read(source);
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
        ("i += 1", r#"(assign + target:(name "i") value:(literal int "1"))"#),
        ("a = b = 0", r#"(assign target:(name "a") value:(assign target:(name "b") value:(literal int "0")))"#),
        ("x: int = 3", r#"(let target:(name "x") type:(type "int") value:(literal int "3"))"#),
        ("type A[T] = list[T]", r#"(let target:(name "A") type-param:(type "T") value:(type "list[T]"))"#),
        ("a < b < c", r#"(binary and left:(binary < left:(name "a") right:(name "b")) right:(binary < left:(name "b") right:(name "c")))"#),
        ("a.b(c, k=1)", r#"(call callee:(member "b" object:(name "a")) arg:(name "c") arg:(named-arg "k" value:(literal int "1")))"#),
        ("[f(x) for x in xs if x]", r#"(comp list (clause target:(name "x") iter:(name "xs") guard:(name "x")) value:(call callee:(name "f") arg:(name "x")))"#),
        ("x[1:n]", r#"(index object:(name "x") index:(slice lo:(literal int "1") hi:(name "n")))"#),
        ("from a.b import c as d", r#"(import "a.b" (import-name "c" target:(name "d")))"#),
    ] {
        assert_eq!(body(source), expected, "{source}");
    }
}

#[test]
fn elif_nests_and_else_belongs_to_the_last_test() {
    assert_eq!(
        body("if a:\n  f()\nelif b:\n  g()\nelse:\n  h()\n"),
        r#"(if cond:(name "a") then:(block (call callee:(name "f"))) else:(if cond:(name "b") then:(block (call callee:(name "g"))) else:(block (call callee:(name "h")))))"#
    );
}

#[test]
fn a_broken_file_keeps_its_healthy_functions() {
    let tree = read("def ok(x):\n    return x\n\ndef broken(:\n    pass pass (\n\ndef fine(y):\n    return y\n");
    let names: Vec<_> = tree.functions().map(|f| tree.name(f).to_owned()).collect();
    assert!(names.contains(&"ok".to_owned()), "{names:?}");
    assert!(tree.coverage().unread > 0);
}

#[test]
fn comments_after_a_function_do_not_stop_the_read() {
    let source = format!("def f(x):\n    return '# not a comment' # one\n{}", "# pad line\n".repeat(10_000));
    let tree = read(&source);
    let names: Vec<_> = tree.functions().map(|f| tree.name(f).to_owned()).collect();
    assert_eq!(names, ["f"], "{names:?}");
    assert_eq!(tree.coverage().unread, 0, "{}", tree.dump(0));
    let literal = tree.subtree(0).map(|n| tree.node(n)).find(|n| n.kind == Kind::Literal).unwrap();
    assert_eq!(tree.text(literal.sym), "'# not a comment'");
    // The opposite: a fault after the comments is still told apart.
    let broken = read(&format!("def f(x):\n    return x\n{}def g(:\n", "# pad line\n".repeat(100)));
    assert!(broken.coverage().unread > 0);
}

#[test]
fn extreme_nesting_does_not_overflow() {
    let deep = format!("x = {}1{}", "(".repeat(20_000), ")".repeat(20_000));
    read(&deep);
    let chain = format!("x = {}", vec!["1"; 20_000].join(" + "));
    read(&chain);
}

#[test]
fn nothing_common_is_opaque() {
    let tree = read(include_str!("everything.py"));
    let opaque: Vec<_> = tree
        .nodes
        .iter()
        .filter(|n| matches!(n.kind, Kind::Opaque | Kind::Unread))
        .map(|n| tree.text(n.sym).to_owned())
        .collect();
    assert!(opaque.is_empty(), "{opaque:?}");
}
