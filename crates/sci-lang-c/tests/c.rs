use sci_lang_c::{Cpp, C};
use sci_uast::{flag, Adapter, Kind, Role, Tree};

fn read(adapter: &dyn Adapter, source: &str) -> Tree {
    let tree = adapter.read(source);
    assert_eq!(tree.check(), Ok(()), "{}", tree.dump(0));
    tree
}

fn body(adapter: &dyn Adapter, source: &str) -> String {
    let tree = read(adapter, source);
    assert_eq!(tree.coverage().unread, 0, "{source}: {}", tree.dump(0));
    let tops: Vec<_> = tree.children(0).map(|c| tree.dump(c)).collect();
    tops.join(" ")
}

fn inner(adapter: &dyn Adapter, source: &str) -> String {
    let all = body(adapter, &format!("void f() {{\n{source}\n}}"));
    let start = all.find("body:(block").expect("a body") + "body:(block".len();
    all[start..all.len() - 2].trim().to_owned()
}

#[test]
fn c_statements_speak_the_shared_words() {
    for (source, expected) in [
        (
            "i++;",
            r#"(assign + target:(name "i") value:(literal int "1"))"#,
        ),
        (
            "x += 2;",
            r#"(assign + target:(name "x") value:(literal int "2"))"#,
        ),
        (
            "a = b = 0;",
            r#"(assign target:(name "a") value:(assign target:(name "b") value:(literal int "0")))"#,
        ),
        (
            "int a = 1, *b = &a;",
            r#"(let target:(name "a") type:(type "int") value:(literal int "1")) (let target:(name "b") type:(type "int*") value:(unary ref value:(name "a")))"#,
        ),
        (
            "int xs[3] = {1, 2, 3};",
            r#"(let target:(name "xs") type:(type "int[3]" (literal int "3")) value:(list (literal int "1") (literal int "2") (literal int "3")))"#,
        ),
        (
            "struct point p = {.x = 1, [2] = 3};",
            r#"(let target:(name "p") type:(type "point") value:(composite (entry "x" value:(literal int "1")) (entry key:(literal int "2") value:(literal int "3"))))"#,
        ),
        (
            "p->x = (*q).y;",
            r#"(assign target:(member "x" object:(name "p")) value:(member "y" object:(unary deref value:(name "q"))))"#,
        ),
        (
            "y = (long)n * sizeof(int);",
            r#"(assign target:(name "y") value:(binary * left:(cast type:(type "long") value:(name "n")) right:(unary sizeof value:(type "int"))))"#,
        ),
        (
            "fp = (int (*)(char))g;",
            r#"(assign target:(name "fp") value:(cast type:(type "int(*)(char)") value:(name "g")))"#,
        ),
        (
            "if (!p) return; else if (q) g(); else { h(); }",
            r#"(if cond:(unary not value:(name "p")) then:(block (return)) else:(if cond:(name "q") then:(block (call callee:(name "g"))) else:(block (call callee:(name "h")))))"#,
        ),
        (
            "for (int i = 0; i < n; i++) g(i);",
            r#"(loop for-c init:(let target:(name "i") type:(type "int") value:(literal int "0")) cond:(binary < left:(name "i") right:(name "n")) step:(assign + target:(name "i") value:(literal int "1")) body:(block (call callee:(name "g") arg:(name "i"))))"#,
        ),
        ("for (;;) break;", r#"(loop infinite body:(block (break)))"#),
        (
            "do { x--; } while (x > 0);",
            r#"(loop do-while body:(block (assign - target:(name "x") value:(literal int "1"))) cond:(binary > left:(name "x") right:(literal int "0")))"#,
        ),
        (
            "switch (c) { case 'a': case 'b': g(); break; default: h(); }",
            r#"(switch subject:(name "c") case:(case pattern:(literal char "'a'") pattern:(literal char "'b'") body:(block (call callee:(name "g")) (break))) case:(case body:(block (call callee:(name "h")))))"#,
        ),
        (
            "goto end; end: g();",
            r#"(goto "end") (label "end" body:(block (call callee:(name "g"))))"#,
        ),
        (
            "x = a ? b : c;",
            r#"(assign target:(name "x") value:(if cond:(name "a") then:(name "b") else:(name "c")))"#,
        ),
        (
            r#"s = "a" "b";"#,
            r#"(assign target:(name "s") value:(literal str "\"a\" \"b\""))"#,
        ),
        (
            "void (*hook)() = f;",
            r#"(let target:(name "hook") type:(type "void(*)()") value:(name "f"))"#,
        ),
        (
            "(*fp)(1);",
            r#"(call callee:(unary deref value:(name "fp")) arg:(literal int "1"))"#,
        ),
        (
            "x = (struct point){1, 2};",
            r#"(assign target:(name "x") value:(composite type:(type "point") (literal int "1") (literal int "2")))"#,
        ),
        (
            "UNUSED(x)\ng();",
            r#"(call callee:(name "UNUSED") arg:(name "x")) (call callee:(name "g"))"#,
        ),
        (
            "list_for_each(p, list) { g(p); }",
            r#"(loop for-each iter:(call callee:(name "list_for_each") arg:(name "p") arg:(name "list")) body:(block (call callee:(name "g") arg:(name "p"))))"#,
        ),
    ] {
        assert_eq!(inner(&C, source), expected, "{source}");
    }
}

#[test]
fn c_declarations_speak_the_shared_words() {
    for (source, expected) in [
        ("static int add(int a, const char *b, ...) { return a; }", r#"(function "add" param:(param "a" type:(type "int")) param:(param "b" type:(type "const char*")) type:(type "int") body:(block (return value:(name "a"))))"#),
        ("int main(void);", r#"(function "main" type:(type "int"))"#),
        ("int f(a, b) int a; char *b; { return a; }", r#"(function "f" param:(param "a" type:(type "int")) param:(param "b" type:(type "char*")) type:(type "int") body:(block (return value:(name "a"))))"#),
        ("T *x[3];", r#"(let target:(name "x") type:(type "T*[3]" (literal int "3")))"#),
        ("int (*handler)(int, char *);", r#"(let target:(name "handler") type:(type "int(*)(int,char*)"))"#),
        ("typedef struct node { int v; struct node *next; } node_t;", r#"(class struct "node" body:(block (let target:(name "v") type:(type "int")) (let target:(name "next") type:(type "node*")))) (class alias "node_t" type:(type "node"))"#),
        ("typedef int (*cmp)(const void *, const void *);", r#"(class alias "cmp" type:(type "int(*)(const void*,const void*)"))"#),
        ("enum color { RED = 1, GREEN };", r#"(class enum "color" body:(block (let target:(name "RED") value:(literal int "1")) (let target:(name "GREEN"))))"#),
        ("#include <stdio.h>\n#include \"a/b.h\"", r#"(import "stdio.h") (import "a/b.h")"#),
        ("#define N 10", r#"(let target:(name "N") value:(literal int "10"))"#),
        ("#define MAX(a, b) ((a) > (b) ? (a) : (b))", r#"(function "MAX" param:(param "a") param:(param "b") body:(block (return value:(if cond:(binary > left:(name "a") right:(name "b")) then:(name "a") else:(name "b")))))"#),
        ("#define U8 unsigned char", r#"(class alias "U8" type:(type "unsigned char"))"#),
        ("#define SWAP(a, b) do { t = a; a = b; } while (0)", r#"(function "SWAP" param:(param "a") param:(param "b") body:(block (loop do-while body:(block (assign target:(name "t") value:(name "a")) (assign target:(name "a") value:(name "b"))) cond:(literal int "0"))))"#),
        ("#if DEBUG\nint a;\n#else\nint b;\n#endif", r#"(if preproc cond:(name "DEBUG") then:(block (let target:(name "a") type:(type "int"))) else:(block (let target:(name "b") type:(type "int"))))"#),
        ("API_EXPORT int f(int a) NOEXCEPT_API { return a; }", r#"(function "f" param:(param "a" type:(type "int")) type:(type "int") body:(block (return value:(name "a"))))"#),
        ("int f(int a)\n{\n#ifdef X\n  if (a) {\n#else\n  if (!a) {\n#endif\n    return 1;\n  }\n}", r#"(function "f" param:(param "a" type:(type "int")) type:(type "int") body:(block (if cond:(name "a") then:(block (return value:(literal int "1"))))))"#),
        ("TEST(suite, name) { g(); }", r#"(function "TEST(suite,name)" decorator:(decorator "TEST" callee:(name "TEST") arg:(name "suite") arg:(name "name")) body:(block (call callee:(name "g"))))"#),
        ("__attribute__((noreturn)) void die(void);", r#"(function "die" decorator:(decorator "noreturn" callee:(name "noreturn")) type:(type "void"))"#),
        ("int f(void) NORETURN;", r#"(function "f" type:(type "int"))"#),
        ("#ifndef A_H\n#define A_H\nint a;\n#endif", r#"(let target:(name "a") type:(type "int"))"#),
    ] {
        assert_eq!(body(&C, source), expected, "{source}");
    }
}

#[test]
fn cpp_statements_speak_the_shared_words() {
    for (source, expected) in [
        (
            "auto [a, b] = f();",
            r#"(let target:(name "a") target:(name "b") type:(type "auto") value:(call callee:(name "f")))"#,
        ),
        (
            "for (const auto& x : xs) g(x);",
            r#"(loop for-each type:(type "const auto&") target:(name "x") iter:(name "xs") body:(block (call callee:(name "g") arg:(name "x"))))"#,
        ),
        (
            "x = static_cast<int>(y);",
            r#"(assign target:(name "x") value:(cast type:(type "int") value:(name "y")))"#,
        ),
        (
            "auto f = [&](int x) { return x + n; };",
            r#"(let target:(name "f") type:(type "auto") value:(function param:(param "x" type:(type "int")) body:(block (return value:(binary + left:(name "x") right:(name "n"))))))"#,
        ),
        (
            "std::vector<int> v{1, 2};",
            r#"(let target:(name "v") type:(type "std::vector<int>" (type "int")) value:(composite type:(type "std::vector<int>" (type "int")) (literal int "1") (literal int "2")))"#,
        ),
        (
            "auto p = new Node(1); delete p;",
            r#"(let target:(name "p") type:(type "auto") value:(call callee:(name "Node") arg:(literal int "1"))) (delete value:(name "p"))"#,
        ),
        (
            "std::cout << x << std::endl;",
            r#"(binary << left:(binary << left:(member "cout" object:(name "std")) right:(name "x")) right:(member "endl" object:(name "std")))"#,
        ),
        (
            "try { g(); } catch (const std::exception& e) { throw; }",
            r#"(try body:(block (call callee:(name "g"))) catch:(catch type:(type "const std::exception&") target:(name "e") body:(block (throw))))"#,
        ),
        (
            "if (auto it = m.find(k); it != m.end()) g();",
            r#"(block (let target:(name "it") type:(type "auto") value:(call callee:(member "find" object:(name "m")) arg:(name "k"))) (if cond:(binary != left:(name "it") right:(call callee:(member "end" object:(name "m")))) then:(block (call callee:(name "g")))))"#,
        ),
        (
            "Lock guard(mutex);",
            r#"(let target:(name "guard") type:(type "Lock") value:(call callee:(name "Lock") arg:(name "mutex")))"#,
        ),
        (
            "Lock guard(A::b, f(), m[1]);",
            r#"(let target:(name "guard") type:(type "Lock") value:(call callee:(name "Lock") arg:(member "b" object:(name "A")) arg:(call callee:(name "f")) arg:(index object:(name "m") index:(literal int "1"))))"#,
        ),
        (
            "int a(b);",
            r#"(let target:(name "a") type:(type "int") value:(name "b"))"#,
        ),
        (
            "A::operator int() const { return 1; }",
            r#"(function "A.operator int" body:(block (return value:(literal int "1"))))"#,
        ),
        (
            "auto a(f(1));",
            r#"(let target:(name "a") type:(type "auto") value:(call callee:(name "f") arg:(literal int "1")))"#,
        ),
        (
            "x = nullptr;",
            r#"(assign target:(name "x") value:(literal null "nullptr"))"#,
        ),
        (
            "std::sort(a.begin(), a.end());",
            r#"(call callee:(member "sort" object:(name "std")) arg:(call callee:(member "begin" object:(name "a"))) arg:(call callee:(member "end" object:(name "a"))))"#,
        ),
        (
            "x = max<int>(1, 2);",
            r#"(assign target:(name "x") value:(call callee:(name "max") type:(type "int") arg:(literal int "1") arg:(literal int "2")))"#,
        ),
        (
            "xs[i]->run();",
            r#"(call callee:(member "run" object:(index object:(name "xs") index:(name "i"))))"#,
        ),
        (
            "y = p->*m;",
            r#"(assign target:(name "y") value:(index object:(name "p") index:(name "m")))"#,
        ),
        (
            "foreach (int x, xs) g(x);",
            r#"(loop for-each type:(type "int") target:(name "x") iter:(name "xs") body:(block (call callee:(name "g") arg:(name "x"))))"#,
        ),
    ] {
        assert_eq!(inner(&Cpp, source), expected, "{source}");
    }
}

#[test]
fn cpp_declarations_speak_the_shared_words() {
    for (source, expected) in [
        ("using namespace std::chrono;", r#"(import "std.chrono" (import-name "*"))"#),
        ("using std::cout;", r#"(import "std" (import-name "cout"))"#),
        ("using Map = std::map<int, T>;", r#"(class alias "Map" type:(type "std::map<int,T>" (type "int") (type "T")))"#),
        ("namespace a::b { int x; }", r#"(class namespace "a.b" body:(block (let target:(name "x") type:(type "int"))))"#),
        ("template <class T, int N = 3, typename... Ts> T sum(T a, Ts... rest) { return a; }", r#"(function "sum" type-param:(type "T") type-param:(type "N" (type "int")) type-param:(type "Ts") param:(param "a" type:(type "T")) param:(param "rest" type:(type "Ts")) type:(type "T") body:(block (return value:(name "a"))))"#),
        ("template <std::integral T> struct Box : Base<T> { T value; };", r#"(class struct "Box" type-param:(type "T" (type "std::integral")) base:(type "Base<T>" (type "T")) body:(block (let target:(name "value") type:(type "T"))))"#),
        ("template <typename T, typename = std::enable_if_t<is_int<T>>> using Id = T;", r#"(class alias "Id" type-param:(type "T") type-param:(type "" (type "std::enable_if_t<is_int<T>>" (type "is_int<T>" (type "T")))) type:(type "T"))"#),
        ("struct A : public B { A(int x) : B(x), x_(x) {} ~A(); int x_; };", r#"(class struct "A" base:(type "B") body:(block (function "A" param:(param "x" type:(type "int")) body:(block (call callee:(name "B") arg:(name "x")) (assign target:(member "x_" object:(this)) value:(name "x")))) (function "~A") (let target:(name "x_") type:(type "int"))))"#),
        ("class V { int n; public: V operator+(const V& o) const { return o; } explicit operator bool() const; virtual void f() = 0; static int count; };", r#"(class struct "V" body:(block (let target:(name "n") type:(type "int")) (function "operator+" param:(param "o" type:(type "const V&")) type:(type "V") body:(block (return value:(name "o")))) (function "operator bool") (function "f" type:(type "void")) (let target:(name "count") type:(type "int"))))"#),
        ("int A::get() const { return x_; }", r#"(function "A.get" type:(type "int") body:(block (return value:(name "x_"))))"#),
        ("enum class E : int { X, Y };", r#"(class enum "E" base:(type "int") body:(block (let target:(name "X")) (let target:(name "Y"))))"#),
        ("class API_EXPORT W final : public Q { Q_OBJECT\npublic slots:\n  void go();\n};", r#"(class struct "W" base:(type "Q") body:(block (name "Q_OBJECT") (function "go" type:(type "void"))))"#),
    ] {
        assert_eq!(body(&Cpp, source), expected, "{source}");
    }
}

#[test]
fn flags_say_what_the_words_do_not() {
    let source = "class V { int n; public: V(); static int m(); }; static int f() { return 1; }";
    let tree = read(&Cpp, source);
    let has = |name: &str, flag: u16| {
        tree.nodes
            .iter()
            .any(|n| tree.text(n.sym) == name && n.is(flag))
    };
    assert!(has("V", flag::CONSTRUCTOR) && has("m", flag::STATIC) && has("f", flag::PRIVATE));
    assert!(has("m", flag::METHOD | flag::DECLARATION) && !has("f", flag::DECLARATION));
}

#[test]
fn a_condition_has_one_answer_in_the_whole_file() {
    let half =
        "int f(int a)\n{\n#ifdef X\n  if (a) {\n#else\n  while (a) {\n#endif\n    g();\n  }\n}\n";
    let source = format!(
        "{half}{}",
        half.replace("#ifdef X", "#if !defined(X)")
            .replace("f(", "h(")
    );
    let tree = read(&C, &source);
    assert_eq!(tree.coverage().unread, 0);
    let count = |kind: Kind| tree.nodes.iter().filter(|n| n.kind == kind).count();
    // `X` holds: the first branch of `f`, the second of `h`.
    assert_eq!(
        (count(Kind::If), count(Kind::Loop)),
        (1, 1),
        "{}",
        tree.dump(0)
    );
}

#[test]
fn a_broken_file_keeps_its_healthy_functions() {
    for adapter in [&C as &dyn Adapter, &Cpp] {
        let tree = read(
            adapter,
            "int ok(int x) { return x; }\n\nint broken(int { return + ; ]\n\nint fine(int y) {\n  return y;\n}\n",
        );
        let names: Vec<_> = tree.functions().map(|f| tree.name(f).to_owned()).collect();
        assert!(names.contains(&"ok".to_owned()), "{names:?}");
        assert!(tree.coverage().unread > 0);
    }
}

/// `void *MACRO(copy)(void *dst, size_t n)`: `copy` is the name, and `dst`
/// and `n` are the parameters, in the second pair of parentheses.
#[test]
fn a_name_given_by_a_macro_keeps_its_parameters() {
    for adapter in [&C as &dyn Adapter, &Cpp] {
        let tree = read(adapter, "void *__not_in_flash_func(copy)(void *dst, size_t n) { return dst; }\n");
        let f = tree.functions().next().unwrap();
        let params: Vec<_> = tree.with_role(f, Role::Param).map(|p| tree.name(p).to_owned()).collect();
        assert_eq!(tree.name(f), "copy");
        assert_eq!(params, ["dst", "n"]);
    }
}

#[test]
fn extreme_nesting_does_not_overflow() {
    for adapter in [&C as &dyn Adapter, &Cpp] {
        let many =
            |open: &str, close: &str| format!("{}1{}", open.repeat(20_000), close.repeat(20_000));
        read(adapter, &format!("int x = {};", many("(", ")")));
        read(
            adapter,
            &format!("int x = {};", vec!["1"; 20_000].join(" + ")),
        );
        read(adapter, &format!("void f() {{ {} }}", many("{", "}")));
        read(
            adapter,
            &format!("int {}x{};", "(".repeat(20_000), ")".repeat(20_000)),
        );
        read(adapter, &format!("int {}x;", "*".repeat(20_000)));
        read(adapter, &"#if A\n".repeat(20_000));
        read(adapter, &format!("#define A {}\n", many("(", ")")));
    }
}

#[test]
fn nothing_common_is_opaque() {
    for (adapter, source) in [
        (&C as &dyn Adapter, include_str!("everything.c")),
        (&Cpp, include_str!("everything.cpp")),
    ] {
        let tree = read(adapter, source);
        let opaque: Vec<_> = tree
            .nodes
            .iter()
            .filter(|n| matches!(n.kind, Kind::Opaque | Kind::Unread))
            .map(|n| {
                (
                    tree.text(n.sym).to_owned(),
                    &source[n.start as usize..n.end as usize],
                )
            })
            .collect();
        assert!(
            opaque.is_empty() && tree.unread.is_empty(),
            "{opaque:?} {:?}",
            tree.unread
        );
    }
}

#[test]
fn a_pasted_name_is_no_function_name() {
    let source = "#define POOL(Item) \\\nstatic Item *acquire_##Item(void) { return &pool_##Item[0]; } \\\nstatic void release_##Item(Item *p) { (void)p; }\nPOOL(Item)\nItem *take_item(void) { return acquire_Item(); }\nint get_9(void) { return 9; }\n#define ONE() int helper9(void) { return 1; }\n";
    let tree = read(&C, source);
    let names: Vec<&str> = tree.strings.iter().map(String::as_str).collect();
    assert!(!names.iter().any(|n| n.contains("_9Item") || n.contains("acquire_") && n.contains("Item") && !matches!(*n, "acquire_Item")), "{names:?} {}", tree.dump(0));
    let functions: Vec<&str> = tree.functions().map(|f| tree.name(f)).collect();
    assert!(functions.contains(&"POOL") && functions.contains(&"take_item") && functions.contains(&"get_9") && functions.contains(&"helper9"), "{functions:?}");
    assert!(!functions.iter().any(|n| n.contains("_9Item")), "{functions:?}");
}

#[test]
fn flags_and_offsets_survive_a_macro_body() {
    let source = "#define TWICE(x) ((x) * two(x))\n";
    let tree = read(&C, source);
    let call = tree
        .nodes
        .iter()
        .find(|n| n.kind == Kind::Call)
        .expect("a call");
    assert_eq!(&source[call.start as usize..call.end as usize], "two(x)");
    assert!(tree.node(1).is(flag::MACRO));
}
