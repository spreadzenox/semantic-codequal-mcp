use sci_lang_php::Php;
use sci_uast::{flag, Adapter, Kind, NodeId, Tree};

const EVERYTHING: &str = include_str!("everything.php");

fn read(source: &str) -> Tree {
    let tree = Php.read(source);
    assert_eq!(tree.check(), Ok(()), "{}", tree.dump(0));
    tree
}

fn body(source: &str) -> String {
    let tree = read(&format!("<?php {source}"));
    assert_eq!(tree.unread, [], "{source}");
    tree.children(0)
        .map(|c| tree.dump(c))
        .collect::<Vec<_>>()
        .join(" ")
}

fn find(tree: &Tree, kind: Kind, name: &str) -> NodeId {
    (0..tree.nodes.len() as NodeId)
        .find(|n| tree.node(*n).kind == kind && tree.name(*n) == name)
        .unwrap_or_else(|| panic!("no {kind:?} {name} in {}", tree.dump(0)))
}

#[test]
fn statements_speak_the_shared_words() {
    for (source, expected) in [
        (
            "$i++;",
            r#"(assign + target:(name "i") value:(literal int "1"))"#,
        ),
        (
            "--$i;",
            r#"(assign - target:(name "i") value:(literal int "1"))"#,
        ),
        (
            "$a = $b = 0;",
            r#"(assign target:(name "a") value:(assign target:(name "b") value:(literal int "0")))"#,
        ),
        (
            "[$a, $b] = $c = f();",
            r#"(assign target:(name "a") target:(name "b") value:(assign target:(name "c") value:(call callee:(name "f"))))"#,
        ),
        (
            "[$a, $b] = f();",
            r#"(assign target:(name "a") target:(name "b") value:(call callee:(name "f")))"#,
        ),
        (
            "list(, $b) = f();",
            r#"(assign target:(name "_") target:(name "b") value:(call callee:(name "f")))"#,
        ),
        (
            "[$a] = f();",
            r#"(assign target:(list (name "a")) value:(call callee:(name "f")))"#,
        ),
        (
            "['k' => $a] = $b;",
            r#"(assign target:(map (entry key:(literal str "'k'") value:(name "a"))) value:(name "b"))"#,
        ),
        (
            "$a = &$b;",
            r#"(assign target:(name "a") value:(unary ref value:(name "b")))"#,
        ),
        (
            "$s .= 'x';",
            r#"(assign concat target:(name "s") value:(literal str "'x'"))"#,
        ),
        (
            "$a . $b;",
            r#"(binary concat left:(name "a") right:(name "b"))"#,
        ),
        (
            "$a !== $b;",
            r#"(binary is-not left:(name "a") right:(name "b"))"#,
        ),
        (
            "$a ? $b : $c;",
            r#"(if cond:(name "a") then:(name "b") else:(name "c"))"#,
        ),
        (
            "$a ?: $b;",
            r#"(binary or left:(name "a") right:(name "b"))"#,
        ),
        (
            "$o->m($a, k: 1);",
            r#"(call callee:(member "m" object:(name "o")) arg:(name "a") arg:(named-arg "k" value:(literal int "1")))"#,
        ),
        ("$this?->a;", r#"(member "a" object:(this))"#),
        (
            "self::A; static::$b; parent::c();",
            r#"(member "A" object:(this)) (member "b" object:(this)) (call callee:(member "c" object:(super)))"#,
        ),
        (
            "$f(1);",
            r#"(call callee:(name "f") arg:(literal int "1"))"#,
        ),
        (
            "$o->$m();",
            r#"(call callee:(index object:(name "o") index:(name "m")))"#,
        ),
        (
            "new A\\B(1);",
            r#"(call callee:(member "B" object:(name "A")) arg:(literal int "1"))"#,
        ),
        (
            "map(trim(...), $xs);",
            r#"(call callee:(name "map") arg:(name "trim") arg:(name "xs"))"#,
        ),
        ("[1, 2];", r#"(list (literal int "1") (literal int "2"))"#),
        (
            "['a' => 1, 2];",
            r#"(map (entry key:(literal str "'a'") value:(literal int "1")) (entry value:(literal int "2")))"#,
        ),
        ("\"a $b\";", r#"(template "\"a $b\"" part:(name "b"))"#),
        (
            "\"$a[k] {$a[K]} ${b}\";",
            r#"(template "\"$a[k] {$a[K]} ${b}\"" part:(index object:(name "a") index:(literal str "k")) part:(index object:(name "a") index:(name "K")) part:(name "b"))"#,
        ),
        (
            "fn($x) => $x;",
            r#"(function param:(param "x") body:(block (return value:(name "x"))))"#,
        ),
        (
            "function() use ($a, &$b) {};",
            r#"(function body:(block (scope-decl using (name "a") (unary ref value:(name "b")))))"#,
        ),
        (
            "while ($a) f();",
            r#"(loop while cond:(name "a") body:(block (call callee:(name "f"))))"#,
        ),
        (
            "for ($i = 0; $i < 3; $i++);",
            r#"(loop for-c init:(assign target:(name "i") value:(literal int "0")) cond:(binary < left:(name "i") right:(literal int "3")) step:(assign + target:(name "i") value:(literal int "1")) body:(block))"#,
        ),
        (
            "foreach ($xs as $k => $v) {}",
            r#"(loop for-each target:(name "k") target:(name "v") iter:(name "xs") body:(block))"#,
        ),
        (
            "switch ($a) { case 1: case 2: f(); break; default: }",
            r#"(switch subject:(name "a") case:(case pattern:(literal int "1") pattern:(literal int "2") body:(block (call callee:(name "f")) (break))) case:(case body:(block)))"#,
        ),
        (
            "match ($a) { 1, 2 => 'x', default => 'y' };",
            r#"(switch subject:(name "a") case:(case pattern:(literal int "1") pattern:(literal int "2") body:(literal str "'x'")) case:(case body:(literal str "'y'")))"#,
        ),
        ("use A\\B;", r#"(import "A" (import-name "B"))"#),
        (
            "use A\\B\\C as D, E;",
            r#"(import "A.B" (import-name "C" target:(name "D"))) (import "E")"#,
        ),
        (
            "use A\\{B, C\\D as E, F};",
            r#"(import "A" (import-name "B") (import-name "F")) (import "A.C" (import-name "D" target:(name "E")))"#,
        ),
        ("require 'a/b.php';", r#"(import "a/b.php")"#),
        (
            "require __DIR__ . '/b.php';",
            r#"(import "./b.php" (binary concat left:(name "__DIR__") right:(literal str "'/b.php'")))"#,
        ),
        (
            "$x or die;",
            r#"(binary or left:(name "x") right:(call callee:(name "die")))"#,
        ),
        (
            "?><b><?= $x ?></b>",
            r#"(call callee:(name "echo") arg:(name "x"))"#,
        ),
        (
            "namespace A\\B; f(); namespace C; g();",
            r#"(class namespace "A.B" body:(block (call callee:(name "f")))) (class namespace "C" body:(block (call callee:(name "g"))))"#,
        ),
    ] {
        assert_eq!(body(source), expected, "{source}");
    }
}

#[test]
fn only_an_assignment_used_as_a_value_is_flagged() {
    let tree = read("<?php $a = $b = 0; for ($i = 0; ; $i++) {} f($j++);");
    let flagged: Vec<_> = (0..tree.nodes.len() as NodeId)
        .filter(|n| tree.node(*n).kind == Kind::Assign)
        .map(|n| tree.node(n).is(flag::VALUED))
        .collect();
    assert_eq!(flagged, [false, true, false, false, true]);
}

#[test]
fn every_spelling_of_else_if_gives_the_same_tree() {
    let expected = r#"(if cond:(name "a") then:(block (call callee:(name "f"))) else:(if cond:(name "b") then:(block (call callee:(name "g"))) else:(block (call callee:(name "h")))))"#;
    for source in [
        "if ($a) { f(); } elseif ($b) { g(); } else { h(); }",
        "if ($a) f(); else if ($b) g(); else h();",
        "if ($a): f(); elseif ($b): g(); else: h(); endif;",
        "if ($a): ?><i><?php f(); elseif ($b): g(); ?></i><?php else: h(); endif;",
    ] {
        assert_eq!(body(source), expected, "{source}");
    }
}

#[test]
fn a_class_keeps_its_traits_and_flags() {
    let tree = read(EVERYTHING);
    let is = |kind, name: &str, flags| {
        let id = find(&tree, kind, name);
        assert!(tree.node(id).is(flags), "{name}");
    };
    is(Kind::Function, "__construct", flag::METHOD);
    is(Kind::Function, "__construct", flag::CONSTRUCTOR);
    is(Kind::Function, "volume", flag::DECLARATION);
    is(Kind::Function, "make", flag::STATIC);
    is(Kind::Function, "shout", flag::PRIVATE);
    is(Kind::Function, "hooked", flag::ACCESSOR);
    is(Kind::Param, "path", flag::PRIVATE);
    is(Kind::Param, "args", flag::VARIADIC);
    let base = find(&tree, Kind::Class, "Base");
    let bases: Vec<_> = tree
        .with_role(base, sci_uast::Role::Base)
        .map(|b| tree.name(b))
        .collect();
    // Traits first: their methods stand before those of the parent.
    assert_eq!(bases, ["Loud", "Quiet", "Plain", "Shape", "Stringable"]);
    let tree = read("<?php class A { function f() { return new self(new static); } }");
    let builds: Vec<_> = tree.nodes.iter().filter(|n| n.kind == Kind::This).collect();
    assert_eq!(builds.len(), 2);
}

#[test]
fn what_php_itself_ignores_is_no_error() {
    let call = r#"(call callee:(name "f"))"#;
    for source in [
        "<?xml version=\"1.0\"?>\n<a><?php f(); ?></a>",
        "<?php f(); ?>\n<?xml version='1.0'?><b/>",
        "\u{feff}<?php\r\nf(); // why ?\r\n",
        "#!/usr/bin/env php\n<?php f();",
    ] {
        let tree = read(source);
        assert_eq!(tree.unread, [], "{source}");
        assert_eq!(tree.dump(1), call, "{source}");
    }
    let tree = read("<?php f(); __halt_compiler(); é data ((( {{{ '");
    assert_eq!(tree.unread, []);
    assert_eq!(tree.functions().count(), 0);
}

#[test]
fn a_broken_file_keeps_its_healthy_functions() {
    for broken in [
        "function broken($a) { foreach ($a as $b) { ",
        "function broken($a) { if ($a { f(; }",
        "class C { function a() {} public function ( { } function b() {} }",
        "function broken() { if ($x { } }",
        "$x = [1, 2;",
    ] {
        let source = format!(
            "<?php\nfunction ok($x) {{ return $x; }}\n{broken}\nfunction fine($y) {{ return $y; }}\n"
        );
        let tree = read(&source);
        let names: Vec<_> = tree.functions().map(|f| tree.name(f)).collect();
        assert!(names.contains(&"ok"), "{broken}: {names:?}");
        assert!(names.contains(&"fine"), "{broken}: {names:?}");
        assert!(tree.coverage().unread > 0, "{broken}");
    }
}

/// Cut anywhere, or with a piece missing, a file still honours the contract.
#[test]
fn damage_never_breaks_the_contract() {
    let cuts: Vec<usize> = (0..EVERYTHING.len())
        .step_by(61)
        .filter(|i| EVERYTHING.is_char_boundary(*i))
        .collect();
    for pair in cuts.windows(2) {
        read(&EVERYTHING[..pair[0]]);
        read(&[&EVERYTHING[..pair[0]], &EVERYTHING[pair[1]..]].concat());
    }
}

#[test]
fn extreme_nesting_does_not_overflow() {
    for (open, middle, close) in [
        ("$x = ", "(", ")"),
        ("$x = ", "[", "]"),
        ("$x = ", "f(", ")"),
        ("", "if ($a) {", "}"),
        ("", "if ($a) {} else ", ""),
        ("$x = ", "!", ""),
        ("$x = ", "$a = ", ""),
    ] {
        let source = format!(
            "<?php {open}{}1{};",
            middle.repeat(20_000),
            close.repeat(20_000)
        );
        read(&source);
    }
    read(&format!("<?php $x = {};", vec!["$a"; 20_000].join(" . ")));
    read(&format!("<?php f(){};", "->g()".repeat(20_000)));
    read(&format!("<?php A{}::f();", "\\A".repeat(20_000)));
    read(&format!(
        "<?php if ($a) {{}} {}",
        "elseif ($b) {} ".repeat(20_000)
    ));
}

#[test]
fn nothing_common_is_opaque() {
    let tree = read(EVERYTHING);
    let opaque: Vec<_> = tree
        .nodes
        .iter()
        .filter(|n| matches!(n.kind, Kind::Opaque | Kind::Unread))
        .map(|n| (tree.text(n.sym), n.start))
        .collect();
    assert!(opaque.is_empty(), "{opaque:?}");
    assert_eq!(tree.unread, []);
}
