use sci_lang_swift::Swift;
use sci_uast::{flag, Adapter, Kind, Tree};

const EVERYTHING: &str = include_str!("everything.swift");

fn read(source: &str) -> Tree {
    sci_uast::fuel::start(source.len());
    let tree = Swift.read(source);
    if let Err(faults) = tree.check() {
        let at = tree.node(faults[0].node);
        panic!("{faults:?}: {}", &source[at.start as usize..at.end as usize]);
    }
    tree
}

fn check(table: &[(&str, &str)]) {
    let mut wrong = Vec::new();
    for (source, expected) in table {
        let tree = read(source);
        let said: Vec<_> = tree.children(0).map(|c| tree.dump(c)).collect();
        if tree.coverage().unread > 0 || said.join(" ") != *expected {
            wrong.push(format!("{source}\n  {}\n  {expected}", said.join(" ")));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn statements_speak_the_shared_words() {
    check(&[
        ("a.b += 2\n", r#"(assign + target:(member "b" object:(name "a")) value:(literal int "2"))"#),
        ("a &+= 2\n", r#"(assign + "&+" target:(name "a") value:(literal int "2"))"#),
        ("let a: Int = 1\n", r#"(let target:(name "a") type:(type "Int") value:(literal int "1"))"#),
        ("let (a, b) = f()\n", r#"(let target:(name "a") target:(name "b") value:(call callee:(name "f")))"#),
        (
            "if a { f() } else if b { g() } else { h() }\n",
            r#"(if cond:(name "a") then:(block (call callee:(name "f"))) else:(if cond:(name "b") then:(block (call callee:(name "g"))) else:(block (call callee:(name "h")))))"#,
        ),
        (
            "if let a = b, c { f(a) }\n",
            r#"(if cond:(binary and left:(let target:(name "a") value:(name "b")) right:(name "c")) then:(block (call callee:(name "f") arg:(name "a"))))"#,
        ),
        (
            "guard let a else { return }\n",
            r#"(if cond:(unary not value:(let target:(name "a") value:(name "a"))) then:(block (return)))"#,
        ),
        (
            "for x in xs where x { f(x) }\n",
            r#"(loop for-each target:(name "x") iter:(name "xs") body:(block (if cond:(name "x") then:(block (call callee:(name "f") arg:(name "x"))))))"#,
        ),
        (
            "for (i, x) in 0..<n { break }\n",
            r#"(loop for-each target:(name "i") target:(name "x") iter:(range lo:(literal int "0") hi:(name "n")) body:(block (break)))"#,
        ),
        ("a: while b { continue a }\n", r#"(label "a" body:(block (loop while cond:(name "b") body:(block (continue "a")))))"#),
        ("repeat { f() } while a\n", r#"(loop do-while cond:(name "a") body:(block (call callee:(name "f"))))"#),
        (
            "do { try f() } catch let e as A { g() } catch { h() }\n",
            r#"(try body:(block (call callee:(name "f"))) catch:(catch type:(type "A") target:(name "e") body:(block (call callee:(name "g")))) catch:(catch target:(name "error") body:(block (call callee:(name "h")))))"#,
        ),
        (
            "switch x { case 1, 2: f(); case .a(let b, c: _): g(b); case let d where d: h(); default: break }\n",
            concat!(
                r#"(switch subject:(name "x") case:(case pattern:(literal int "1") pattern:(literal int "2") body:(block (call callee:(name "f")))) "#,
                r#"case:(case pattern:(composite type:(type ".a") (item value:(name "_") target:(name "b")) (named-arg "c" value:(name "_"))) body:(block (call callee:(name "g") arg:(name "b")))) "#,
                r#"case:(case pattern:(item value:(name "_") target:(name "d")) guard:(name "d") body:(block (call callee:(name "h")))) case:(case body:(block (break))))"#
            ),
        ),
        ("defer { f() }\n", r#"(defer value:(block (call callee:(name "f"))))"#),
        ("import A.B\nimport class C.D\n", r#"(import "A.B" (import-name "*")) (import "C" (import-name "D"))"#),
        (
            "#if os(iOS)\nf()\n#else\ng()\n#endif\n",
            r#"(if preproc cond:(name "os(iOS)") then:(block (call callee:(name "f"))) else:(block (call callee:(name "g"))))"#,
        ),
    ]);
}

#[test]
fn expressions_speak_the_shared_words() {
    check(&[
        ("a?.b.c()\n", r#"(call callee:(member "c" object:(member "b" object:(name "a"))))"#),
        ("f<A>(b, c: 1, &d)\n", r#"(call callee:(name "f") type:(type "A") arg:(name "b") arg:(named-arg "c" value:(literal int "1")) arg:(unary ref-mut value:(name "d")))"#),
        (
            "xs.map { $0.a }\n",
            r#"(call callee:(member "map" object:(name "xs")) arg:(function param:(param "$0") body:(block (return value:(member "a" object:(name "$0"))))))"#,
        ),
        (
            "xs.map(\\.a)\n",
            r#"(call callee:(member "map" object:(name "xs")) arg:(function param:(param "$0") body:(block (return value:(member "a" object:(name "$0"))))))"#,
        ),
        (
            "f(1) { (a: Int, b) -> C in g(); h() } d: { }\n",
            concat!(
                r#"(call callee:(name "f") arg:(literal int "1") arg:(function param:(param "a" type:(type "Int")) param:(param "b") type:(type "C") "#,
                r#"body:(block (call callee:(name "g")) (call callee:(name "h")))) arg:(named-arg "d" value:(function body:(block))))"#
            ),
        ),
        ("x = a ? b : c\n", r#"(assign target:(name "x") value:(if cond:(name "a") then:(name "b") else:(name "c")))"#),
        ("x = if a { b } else { c }\n", r#"(assign target:(name "x") value:(if cond:(name "a") then:(name "b") else:(name "c")))"#),
        ("x = a is B\n", r#"(assign target:(name "x") value:(binary instance-of left:(name "a") right:(type "B")))"#),
        ("x = a ?? b!\n", r#"(assign target:(name "x") value:(binary ?? left:(name "a") right:(unary non-null value:(name "b"))))"#),
        ("x = a as? B<C>\n", r#"(assign target:(name "x") value:(cast type:(type "B<C>" (type "C")) value:(name "a")))"#),
        ("x = try? f()\n", r#"(assign target:(name "x") value:(try body:(block (call callee:(name "f"))) catch:(catch body:(block (literal null "nil")))))"#),
        ("x = [Int]()\n", r#"(assign target:(name "x") value:(call callee:(name "Array") type:(type "Int")))"#),
        ("x = [a, 1]\ny = [a: 1]\n", r#"(assign target:(name "x") value:(list (name "a") (literal int "1"))) (assign target:(name "y") value:(map (entry key:(name "a") value:(literal int "1"))))"#),
        ("x = A.self\n", r#"(assign target:(name "x") value:(unary typeof value:(name "A")))"#),
        ("x = [Int].self\n", r#"(assign target:(name "x") value:(unary typeof value:(type "[Int]" (type "Int"))))"#),
        ("x = [String: Int].self\n", r#"(assign target:(name "x") value:(unary typeof value:(type "[String:Int]" (type "String") (type "Int"))))"#),
        // A variable with the name of a word of the language.
        ("copy.a.b(copy.c, consume.d)\n", r#"(call callee:(member "b" object:(member "a" object:(name "copy"))) arg:(member "c" object:(name "copy")) arg:(member "d" object:(name "consume")))"#),
        ("f(consume a)\n", r#"(call callee:(name "f") arg:(name "a"))"#),
        ("f(.a.b(c))\n", r#"(call callee:(name "f") arg:(call callee:(member "b" object:(member "a")) arg:(name "c")))"#),
        ("x = .a\n", r#"(assign target:(name "x") value:(member "a"))"#),
        ("x = \"a \\(b) \\(c.d)\"\n", r#"(assign target:(name "x") value:(template "\"a \\(b) \\(c.d)\"" part:(name "b") part:(member "d" object:(name "c"))))"#),
        ("x = a[1, b: c]\n", r#"(assign target:(name "x") value:(index object:(name "a") index:(literal int "1") index:(named-arg "b" value:(name "c"))))"#),
        ("x = (a, b: 1)\n", r#"(assign target:(name "x") value:(tuple (name "a") (entry "b" value:(literal int "1"))))"#),
        ("x = a <> b\n", r#"(assign target:(name "x") value:(call callee:(name "<>") arg:(name "a") arg:(name "b")))"#),
        ("#expect(a == b)\n", r#"(call callee:(name "expect") arg:(binary == left:(name "a") right:(name "b")))"#),
    ]);
}

#[test]
fn declarations_speak_the_shared_words() {
    check(&[
        (
            "struct A<T: B>: C where T.D == Int { @X(y: 1) func f(_ a: Int = 1, for b: inout T, c: Int...) -> Int { a } }\n",
            concat!(
                r#"(class struct "A" type-param:(type "T" (type "B") (type ".D==Int" (type "Int"))) base:(type "C") body:(block "#,
                r#"(function "f" decorator:(decorator "X" callee:(name "X") arg:(named-arg "y" value:(literal int "1"))) "#,
                r#"param:(param "a" key:(literal symbol "_") type:(type "Int") default:(literal int "1")) "#,
                r#"param:(param ref-mut "b" key:(literal symbol "for") type:(type "T")) param:(param "c" type:(type "Int")) "#,
                r#"type:(type "Int") body:(block (return value:(name "a"))))))"#
            ),
        ),
        (
            "enum A: Int { case b = 1, c; case d(Int, e: C) }\n",
            concat!(
                r#"(class enum "A" base:(type "Int") body:(block (let target:(name "b") value:(literal int "1")) (let target:(name "c")) "#,
                r#"(function "d" param:(param "" key:(literal symbol "_") type:(type "Int")) param:(param "e" type:(type "C")))))"#
            ),
        ),
        (
            "extension A where Self: B { init(a: Int) { self.a = a } }\n",
            r#"(class impl "A" type-param:(type "Self" (type "B")) body:(block (function "init" param:(param "a" type:(type "Int")) body:(block (assign target:(member "a" object:(this)) value:(name "a"))))))"#,
        ),
        (
            "protocol A: B { associatedtype C: D; var e: Int { get }; func f() }\n",
            r#"(class interface "A" base:(type "B") body:(block (class alias "C" base:(type "D")) (let target:(name "e") type:(type "Int")) (function "f")))"#,
        ),
        ("typealias A = (B) -> C?\n", r#"(class alias "A" type:(type "(B)->C?" (type "B") (type "C?" (type "C"))))"#),
        (
            "struct A { var b: Int { c }; var d: Int { get { 1 } set { e = newValue } }\n subscript(i: Int) -> Int { i } }\n",
            concat!(
                r#"(class struct "A" body:(block (function "b" type:(type "Int") body:(block (return value:(name "c")))) "#,
                r#"(function "d" type:(type "Int") body:(block (return value:(literal int "1")))) "#,
                r#"(function "d" param:(param "newValue" type:(type "Int")) body:(block (assign target:(name "e") value:(name "newValue")))) "#,
                r#"(function "subscript" param:(param "i" type:(type "Int")) type:(type "Int") body:(block (return value:(name "i"))))))"#
            ),
        ),
    ]);
}

/// Swift takes them, and the grammar does not: `easier.rs`.
#[test]
fn what_the_grammar_trips_on_is_read() {
    let sources = [
        "func f(a: nonisolated(nonsending) () async -> Void) { g(a) }\n",
        "@_silgen_name(\"a\") func f() { g() }\n",
        "#if A\n@_unavailable_runtime(_multithreaded)\n#endif\nfunc f() { g() }\n",
        "struct A { __consuming public func f(_ a: __owned Int) { g(a) } }\n",
        "struct A { @abi(func f(_ a: Int) throws -> Int)\n@export(implementation) public func f(_ a: Int) throws(E) -> Int { a } }\n",
        "func f() { Swift::print(1) }\n",
        "func f(l: L = #Testing::sourceLocation) { g(l) }\n",
        "func f(at: L = #_sourceLocation, of line: Int = #line) { g(at) }\n",
        "func f<T: ~Copyable & ~Escapable, M>(a: T) -> M { g(a) }\n",
        "let a = xs.map(\\.b!)\nlet c = xs.map(\\A.b?.c!)\nlet d = xs.map(\\.b.c())\nlet e = xs.map(\\.b!.c!)\n",
    ];
    for source in sources {
        let tree = read(source);
        assert!(tree.unread.is_empty() && tree.coverage().opaque == 0, "{source}\n  {}", tree.dump(0));
        assert!(!tree.dump(0).contains('#') || source.contains("#line"), "{source}\n  {}", tree.dump(0));
    }
}

#[test]
fn everything_is_understood() {
    let tree = read(EVERYTHING);
    assert_eq!(tree.unread, vec![], "{:?}", tree.unread.iter().map(|(a, b)| &EVERYTHING[*a as usize..*b as usize]).collect::<Vec<_>>());
    let opaque: Vec<_> = tree.nodes.iter().filter(|n| n.kind == Kind::Opaque).map(|n| (tree.text(n.sym), &EVERYTHING[n.start as usize..n.end as usize])).collect();
    assert_eq!(opaque, []);
}

#[test]
fn flags_say_what_the_words_do_not() {
    let tree = read("class A { private static func f() async { }\n init() { }\n var d: Int { 1 }\n let e: Int\n var g: Int }\n");
    let of = |name: &str| *tree.nodes.iter().find(|n| n.kind == Kind::Function && tree.text(n.sym) == name).unwrap();
    assert!(of("f").is(flag::METHOD | flag::PRIVATE | flag::STATIC) && of("f").is(flag::ASYNC));
    assert!(of("init").is(flag::CONSTRUCTOR) && of("d").is(flag::ACCESSOR));
    let fixed: Vec<bool> = tree.nodes.iter().filter(|n| n.kind == Kind::Let).map(|n| n.is(flag::VALUED)).collect();
    assert_eq!(fixed, [true, false]);
}

#[test]
fn conformance_functions_are_read() {
    let tree = read(include_str!("../../sci-langs/conformance/conformance.swift"));
    assert_eq!((tree.coverage().unread, tree.functions().count()), (0, 8));
}

#[test]
fn a_broken_file_keeps_its_healthy_functions() {
    let tree = read("class A { func good() -> Int { return 1 }\n func bad( { x. }\n func also() -> Int { return f(2) } }\nfunc last() { 3 }\n");
    let names: Vec<_> = tree.functions().map(|f| tree.name(f)).collect();
    assert!(names.contains(&"good"), "{names:?}");
    assert!(tree.coverage().unread > 0);
    for end in (0..EVERYTHING.len()).filter(|i| EVERYTHING.is_char_boundary(*i)).step_by(23) {
        read(&EVERYTHING[..end]);
        read(&EVERYTHING[end..]);
    }
}

#[test]
fn deep_nesting_ends() {
    for (open, close) in [("(", ")"), ("f(", ")"), ("!", ""), ("[", "]"), ("{ ", " }"), ("a + ", ""), ("a.b { ", " }"), ("a ? b : ", ""), (".c(", ")")] {
        read(&format!("let a = {}1{}\n", open.repeat(1000), close.repeat(1000)));
    }
    let blocks = format!("func f() {{ {} {} }}\n", "if a {".repeat(1000), "}".repeat(1000));
    assert!(read(&blocks).nodes.len() > 500);
    read(&format!("switch a {{ case {}b{}: c }}\n", ".d(".repeat(1000), ")".repeat(1000)));
    read(&format!("func f(a: {}Int{}) {{}}\n", "[".repeat(1000), "]".repeat(1000)));
    read(&format!("let a: Int\n{}\n", "#if A\n".repeat(1000)));
}
