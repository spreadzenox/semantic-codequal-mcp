use sci_lang_kotlin::Kotlin;
use sci_uast::{flag, Adapter, Kind, Tree};

const EVERYTHING: &str = include_str!("everything.kt");
const ANNOTATED: &str = include_str!("annotated.kt");

fn read(source: &str) -> Tree {
    sci_uast::fuel::start(source.len());
    let tree = Kotlin.read(source);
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
        ("i++\n", r#"(assign + target:(name "i") value:(literal int "1"))"#),
        ("a.b += 2\n", r#"(assign + target:(member "b" object:(name "a")) value:(literal int "2"))"#),
        ("val a: Int = 1\n", r#"(let target:(name "a") type:(type "Int") value:(literal int "1"))"#),
        ("val (a, b) = f()\n", r#"(let target:(name "a") target:(name "b") value:(call callee:(name "f")))"#),
        ("fun a() {\n    if (b) for (c in d) e.f(c)\n    g()\n}\n", r#"(function "a" body:(block (if cond:(name "b") then:(block (loop for-each target:(name "c") iter:(name "d") body:(block (call callee:(member "f" object:(name "e")) arg:(name "c")))))) (call callee:(name "g"))))"#),
        ("val a = suspend { b: Int -> f(b) }\n", r#"(let target:(name "a") value:(function param:(param "b" type:(type "Int")) body:(block (return value:(call callee:(name "f") arg:(name "b"))))))"#),
        ("val a by lazy { 1 }\n", r#"(let target:(name "a") value:(unary deref value:(call callee:(name "lazy") arg:(function body:(block (return value:(literal int "1")))))))"#),
        (
            "if (a) f() else if (b) { g() } else h()\n",
            r#"(if cond:(name "a") then:(block (call callee:(name "f"))) else:(if cond:(name "b") then:(block (call callee:(name "g"))) else:(block (call callee:(name "h")))))"#,
        ),
        (
            "for (x in xs) f(x)\n",
            r#"(loop for-each target:(name "x") iter:(name "xs") body:(block (call callee:(name "f") arg:(name "x"))))"#,
        ),
        (
            "for (x: Foo in 0 until n) { break }\n",
            r#"(loop for-each type:(type "Foo") target:(name "x") iter:(range lo:(literal int "0") hi:(name "n")) body:(block (break)))"#,
        ),
        (
            "a@ while (b) { continue@a }\n",
            r#"(label "a" body:(block (loop while cond:(name "b") body:(block (continue "a")))))"#,
        ),
        (
            "try { f() } catch (e: A) { g() } finally { h() }\n",
            r#"(try body:(block (call callee:(name "f"))) catch:(catch type:(type "A") target:(name "e") body:(block (call callee:(name "g")))) finally:(block (call callee:(name "h"))))"#,
        ),
        (
            "when (x) { 1, 2 -> f(); is A -> g(); !in b -> h(); else -> {} }\n",
            r#"(switch subject:(name "x") case:(case pattern:(literal int "1") pattern:(literal int "2") body:(block (call callee:(name "f")))) case:(case pattern:(type "A") body:(block (call callee:(name "g")))) case:(case pattern:(unary not-in value:(name "b")) body:(block (call callee:(name "h")))) case:(case body:(block)))"#,
        ),
        (
            "import a.b.C\nimport a.b.*\nimport a.b.f as g\n",
            r#"(import "a.b" (import-name "C")) (import "a.b" (import-name "*")) (import "a.b" (import-name "f" target:(name "g")))"#,
        ),
    ]);
}

#[test]
fn expressions_speak_the_shared_words() {
    check(&[
        ("a?.b.c()\n", r#"(call callee:(member "c" object:(member "b" object:(name "a"))))"#),
        ("f<A>(b, c = 1, *d)\n", r#"(call callee:(name "f") type:(type "A") arg:(name "b") arg:(named-arg "c" value:(literal int "1")) arg:(spread value:(name "d")))"#),
        (
            "xs.map { it.a }\n",
            r#"(call callee:(member "map" object:(name "xs")) arg:(function param:(param "it") body:(block (return value:(member "a" object:(name "it"))))))"#,
        ),
        (
            "f(1) { (a, b), c -> g(a) }\n",
            r#"(call callee:(name "f") arg:(literal int "1") arg:(function param:(param "" pattern:(tuple (name "a") (name "b"))) param:(param "c") body:(block (return value:(call callee:(name "g") arg:(name "a"))))))"#,
        ),
        ("x = if (a) b else { c }\n", r#"(assign target:(name "x") value:(if cond:(name "a") then:(name "b") else:(name "c")))"#),
        (
            "x = when (a) { 1 -> b; else -> c }\n",
            r#"(assign target:(name "x") value:(switch subject:(name "a") case:(case pattern:(literal int "1") body:(name "b")) case:(case body:(name "c"))))"#,
        ),
        ("x = a !is B\n", r#"(assign target:(name "x") value:(unary not value:(binary instance-of left:(name "a") right:(type "B"))))"#),
        ("x = a ?: b!!\n", r#"(assign target:(name "x") value:(binary ?? left:(name "a") right:(unary non-null value:(name "b"))))"#),
        ("x = a as? B<C>\n", r#"(assign target:(name "x") value:(cast type:(type "B<C>" (type "C")) value:(name "a")))"#),
        ("x = a shl 2\n", r#"(assign target:(name "x") value:(binary << left:(name "a") right:(literal int "2")))"#),
        ("x = a to b\n", r#"(assign target:(name "x") value:(call callee:(member "to" object:(name "a")) arg:(name "b")))"#),
        ("x = a.f<A.B> { b }.c()\n", r#"(assign target:(name "x") value:(call callee:(member "c" object:(call callee:(member "f" object:(name "a")) type:(type "A.B") arg:(function body:(block (return value:(name "b"))))))))"#),
        ("x = A::class\n", r#"(assign target:(name "x") value:(unary typeof value:(name "A")))"#),
        ("f(A::b, ::c)\n", r#"(call callee:(name "f") arg:(member "b" object:(name "A")) arg:(member "c"))"#),
        ("x = \"a $b ${c.d}\"\n", r#"(assign target:(name "x") value:(template "\"a $b ${c.d}\"" part:(name "b") part:(member "d" object:(name "c"))))"#),
        ("x = \"\\$a$b\\\\$c/${d}\"\n", r#"(assign target:(name "x") value:(template "\"\\$a$b\\\\$c/${d}\"" part:(name "b") part:(name "c") part:(name "d")))"#),
        ("x = true\n", r#"(assign target:(name "x") value:(literal bool "true"))"#),
        (
            "x = object : A(1), B { val c = 2 }\n",
            r#"(assign target:(name "x") value:(call callee:(class struct "" base:(type "A") base:(type "B") body:(block (let target:(name "c") value:(literal int "2")))) arg:(literal int "1")))"#,
        ),
        ("x = a[1, b]\n", r#"(assign target:(name "x") value:(index object:(name "a") index:(literal int "1") index:(name "b")))"#),
    ]);
}

#[test]
fn declarations_speak_the_shared_words() {
    check(&[
        (
            "package a.b\nclass A<T : B>(val b: Int = 1) : C<T>(b), D { @X(y = 1) fun f(@Z a: Int): Int = a }\n",
            concat!(
                r#"(class namespace "a.b" body:(block (class struct "A" type-param:(type "T" (type "B")) base:(type "C<T>" (type "T")) base:(type "D") body:(block "#,
                r#"(function "A" param:(param "b" type:(type "Int") default:(literal int "1")) body:(block (call callee:(super) arg:(name "b")))) "#,
                r#"(function "f" decorator:(decorator "X" callee:(name "X") arg:(named-arg "y" value:(literal int "1"))) "#,
                r#"param:(param "a" decorator:(decorator "Z" callee:(name "Z")) type:(type "Int")) type:(type "Int") body:(block (return value:(name "a"))))))))"#
            ),
        ),
        (
            "enum class A { B, C(1) { fun d() {} }; val e: Int = 1 }\n",
            r#"(class enum "A" body:(block (let target:(name "B")) (let target:(name "C") value:(call callee:(class struct "" base:(type "A") body:(block (function "d" body:(block)))) arg:(literal int "1"))) (let target:(name "e") type:(type "Int") value:(literal int "1"))))"#,
        ),
        ("object A { }\n", r#"(class struct "A" body:(block))"#),
        ("typealias A = (B) -> C?\n", r#"(class alias "A" type:(type "(B)->C?" (type "B") (type "C")))"#),
        (
            "fun <T> List<T>.f() { return }\n",
            r#"(function "f" type-param:(type "T") param:(param "this" type:(type "List<T>" (type "T"))) body:(block (return)))"#,
        ),
        (
            "val A.b: Int get() = c\n",
            r#"(function "b" param:(param "this" type:(type "A")) type:(type "Int") body:(block (return value:(name "c"))))"#,
        ),
    ]);
}

/// Kotlin takes them, and the grammar does not: `easier.rs`.
#[test]
fn what_the_grammar_trips_on_is_read() {
    let sources = [
        "class A { fun a() {} }",
        "enum class A { B, C(1) { override fun a() {} } }",
        "fun f() {\n    open(a)\n    open.b()\n    override()\n}",
        "class A {\n    private var set: Int = 0\n    val a: Int\n        get() {\n            return if (b and set != 0) 1 else 2\n        }\n    operator fun set(a: Int, b: Int) = 1\n}",
        "class A\n    @B(1)\n    internal constructor(c: Int) : D {\n}",
        "class A {\n    var a: B?\n        @C get() = b\n\n        @C set(value) {\n            b = value\n        }\n}",
        "fun f() {\n    val in1 = g()\n    in1.skip(1)\n}",
        "annotation class A(val b: Array<B<*>> = [], val c: Int = 1)",
        "val a = b[\n    c(\n        1,\n    ),\n]",
        "fun <T> suspend(a: suspend () -> T) = f(A?::b)",
        "val a = $$\"{\\\"$foo\\\": $${c.d} $$e\"",
    ];
    let mut wrong = Vec::new();
    for source in sources {
        let tree = read(source);
        let whole = tree.unread.is_empty() && tree.coverage().opaque == 0;
        let names = tree.nodes.iter().filter(|n| matches!(n.kind, Kind::Name | Kind::Member | Kind::Function | Kind::Param)).map(|n| tree.text(n.sym));
        // No name is what the grammar was shown.
        if !whole || names.into_iter().any(|n| n.len() > 1 && !source.contains(n) || n.ends_with('_')) {
            wrong.push(format!("{source}\n  {}", tree.children(0).map(|c| tree.dump(c)).collect::<Vec<_>>().join(" ")));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let tree = read(sources[10]);
    let names: Vec<&str> = tree.nodes.iter().filter(|n| matches!(n.kind, Kind::Name | Kind::Member)).map(|n| tree.text(n.sym)).collect();
    assert_eq!(names, ["a", "d", "c", "e"]);
}

/// The grammar reads `@A private fun f() {}` as a call of `fun` on `private`.
#[test]
fn a_comment_between_an_annotation_and_a_class() {
    let tree = read("val a = 1\n\n/** b */\n@S\n/**\n * c\n * d\n */\ndata class A(val b: Int)\n\nclass P @I constructor(val c: Int) {\n    fun f() = 1\n}\n");
    assert_eq!((tree.coverage().unread, tree.functions().count()), (0, 3));
}

#[test]
fn what_follows_an_annotation_is_a_declaration() {
    let body = "{\n    val x = 1\n}";
    for (source, wants) in [
        (format!("@A\n@B(1)\nannotation class C"), r#"(class interface "C" decorator"#),
        (format!("@A\n@B\nabstract class C {body}"), r#"(class struct "C" decorator"#),
        (format!("@A @B(C::class) open class C {body}"), r#"(class struct "C" decorator"#),
        (format!("@A\npublic annotation class C {body}"), r#"(class interface "C" decorator"#),
        (format!("@A\ndata class C {body}"), r#"(class record "C" decorator"#),
        (format!("@a.b.C\nvalue class C {body}"), r#"(class struct "C" decorator"#),
        (format!("@A\nexpect object C {body}"), r#"(class struct "C" decorator"#),
        (format!("@A\nenum class C {{ B; fun a() = 1 }}"), r#"(class enum "C" body"#),
        (format!("@A\nenum class C {{ B, D; fun a() = 1 }}"), r#"(class enum "C" decorator"#),
        (format!("@A\n@B\nprivate fun c() {body}"), r#"(function "c" decorator"#),
        (format!("@A\nsuspend fun c() {body}"), r#"(function "c" decorator"#),
        (format!("@A\nconst val c = 1"), r#"(let decorator"#),
        (format!("class C(@A private val c: Int, @B vararg val d: Int)"), r#"(class struct "C" body"#),
        (format!("class C {{\n    @A\n    override fun c() {body}\n}}"), r#"(class struct "C" body:(block (function "c" decorator"#),
    ] {
        for source in [
            source.clone(),
            format!("package a\n\nval y = 1\n{source}\n"),
            format!("package a\n\nfun y() {{\n    x()\n}}\n\n/**\n * d\n */\n{source}\n"),
            format!("package a\n\nfun y() {{\n    x()\n}}\n\n/** d */\n// d\n{source}\n\n/** d */\n@A(1)\npublic fun Z() {body}\n"),
            format!("package a\n\n// d\n{source}\n@A\nprotected class Z {body}\n"),
            format!("package a\n\nimport b.c\n\n/** d */\n{source}\n\n@A\nprivate fun z() {body}\n"),
        ] {
            let tree = read(&source);
            let all = tree.children(0).map(|c| tree.dump(c)).collect::<Vec<_>>().join(" ");
            // Right after code there is no room for a bracket: the annotation is lost.
            let bare = (source.contains("val y") || source.starts_with('@')).then(|| wants.replace(" decorator", " "));
            let wants = bare.as_deref().unwrap_or(wants).trim_end();
            assert!(all.contains(wants) && tree.coverage().opaque == 0 && tree.unread.is_empty(), "{source}\n  {all}");
        }
    }
    let tree = read("@A\nsuspend fun c() {\n    val x = 1\n}\n@A\nprivate val d = 1\n");
    let flags: Vec<u16> = tree.nodes.iter().map(|n| n.flags & (flag::ASYNC | flag::PRIVATE)).filter(|f| *f != 0).collect();
    assert_eq!(flags, [flag::ASYNC, flag::PRIVATE]);
    // It starts where its annotations do.
    let source = "\n\n@A @B(1)\nprivate class C";
    let tree = read(source);
    let class = tree.nodes.iter().find(|n| n.kind == Kind::Class).expect("a class");
    assert_eq!((&source[class.start as usize..class.end as usize], class.flags & flag::PRIVATE != 0), ("@A @B(1)\nprivate class C", true));
}

/// What is shown to the grammar in the place of annotations costs nothing else.
#[test]
fn an_annotated_file_is_read_whole() {
    let tree = read(ANNOTATED);
    assert!(tree.unread.is_empty() && tree.coverage().opaque == 0, "{:?}", tree.unread.iter().map(|(a, b)| &ANNOTATED[*a as usize..*b as usize]).collect::<Vec<_>>());
    let named = |kind: Kind| -> Vec<&str> { tree.nodes.iter().filter(|n| n.kind == kind && !tree.text(n.sym).is_empty()).map(|n| tree.text(n.sym)).collect() };
    let functions = named(Kind::Function);
    for name in ["start", "properties", "view", "Row", "toString", "next", "draw", "redraw", "make"] {
        assert!(functions.contains(&name), "{name}: {functions:?}");
    }
    assert_eq!(named(Kind::Class)[1..], ["Shown", "Pair", "Kind", "Screen", "Companion", "`-Reader`"]);
    // Every `name(` and `name {` of the bodies is a call, and nothing else is.
    let calls: Vec<&str> = tree.nodes.iter().filter(|n| n.kind == Kind::Call).map(|n| &ANNOTATED[n.start as usize..n.end as usize]).collect();
    for call in [
        "load(", "listOf(", "module {", "single {", "context()", "build()", "open(name)", "stream.use {", "read(it)", "factory(null, make)", "Surface {", "Text(", "pad(1)", "first()", "second(one)", "join(a, b)",
        "after(this)", "lazy {", "third()", "draw()", "flush()", "create()", "push(root)",
    ] {
        assert!(calls.iter().any(|c| c.starts_with(call)), "{call}: {calls:#?}");
    }
    assert!(!calls.iter().any(|c| ["private", "annotation", "class", "fun", "data", "abstract"].iter().any(|w| c.starts_with(w))), "{calls:#?}");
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
    let tree = read("class A(val b: Int, c: Int) { private suspend fun f() { g { return }; g { return@g }; return } companion object }\nval d get() = 1\n");
    let of = |name: &str| *tree.nodes.iter().find(|n| matches!(n.kind, Kind::Function | Kind::Param) && tree.text(n.sym) == name).unwrap();
    assert!(of("b").is(flag::HELD) && !of("c").is(flag::HELD));
    assert!(of("A").is(flag::CONSTRUCTOR) && of("f").is(flag::METHOD | flag::PRIVATE) && of("f").is(flag::ASYNC));
    assert!(of("d").is(flag::ACCESSOR));
    let class = tree.nodes.iter().rfind(|n| n.kind == Kind::Class).unwrap();
    assert!(class.is(flag::STATIC) && tree.text(class.sym) == "Companion");
    let returns: Vec<&str> = tree.nodes.iter().filter(|n| n.kind == Kind::Return).map(|n| tree.text(n.sym)).collect();
    assert_eq!(returns, ["^", "g", "", ""]);
}

#[test]
fn conformance_functions_are_read() {
    let tree = read(include_str!("../../sci-langs/conformance/conformance.kt"));
    assert_eq!((tree.coverage().unread, tree.functions().count()), (0, 8));
}

#[test]
fn a_broken_file_keeps_its_healthy_functions() {
    let tree = read("class A { fun good(): Int { return 1 }\n fun bad( { x. }\n fun also(): Int { return f(2) } }\nfun last() = 3\n");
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
    for (open, close) in [("(", ")"), ("f(", ")"), ("!", ""), ("listOf(", ")"), ("{ ", " }"), ("a + ", "")] {
        read(&format!("val a = {}1{}\n", open.repeat(2000), close.repeat(2000)));
    }
    let blocks = format!("fun f() {{ {} {} }}\n", "if (a) {".repeat(1000), "}".repeat(1000));
    assert!(read(&blocks).nodes.len() > 500);
}

#[test]
fn words_of_the_language_that_are_names() {
    for word in ["where", "by", "final", "open", "sealed", "inline", "external", "dynamic", "set", "get"] {
        for line in [".b()", " = 1", "?.b()", " += 1"].map(|end| format!("{word}{end}")).into_iter().chain([format!("f({word})"), format!("if ({word} != null) f()"), format!("val x = {word}")]) {
            let tree = read(&format!("fun a() {{\n    val y = c()\n    {line}\n    d()\n}}\n"));
            assert_eq!(tree.coverage().unread, 0, "{line}");
        }
    }
    for code in [
        "fun a() {\n    val y = c()\n    set { it.d = y }\n}\n",
        "fun a() = go {\n    try {\n        b()\n    }\n    catch (c: C) { throw c }\n    catch (e: E) { b { it.copy(e = e) } }\n    finally { d() }\n}\n",
        "class A(\n    private val a: Lazy<\n        b.C,\n        >,\n) : D {\n    fun e() = 1\n}\n",
        "class A {\n    val f: S<M<I, F>> get() = n.f\n    fun l(final: File) {\n        final.delete()\n    }\n}\n",
        "class T {\n    var a: I? = null; private set\n    val b = 1\n}\n",
        "fun <T> get(a: T) = a\nfun b(by: Int) {\n    when {\n        a != null -> p = n\n        by > 0 -> r.n()\n    }\n}\n",
        "val a: Int by b\nfun <T> f(a: T): Int where T : A = 1\nval c: dynamic = 1\n",
    ] {
        assert_eq!(read(code).coverage().unread, 0, "{code}");
    }
}
