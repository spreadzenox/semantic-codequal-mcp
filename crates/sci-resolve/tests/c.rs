//! Small projects in C and C++, one trap each.
use sci_resolve::{read, Project, Target};

/// The target of the last call of the first file; files named `lib/…` are a library.
fn last_call(files: &[(&str, &str)]) -> String {
    let units = files
        .iter()
        .map(|(path, source)| {
            let tree = sci_langs::read(path, source).expect("a tree");
            assert!(tree.check().is_ok());
            read(&tree, source, path, "", path.starts_with("lib/"))
        })
        .collect();
    let mut p = Project::new(units);
    let answers = p.resolve();
    let calls = &p.units[0].calls;
    let last = (0..calls.len())
        .max_by_key(|i| calls[*i].span)
        .expect("a call");
    let answer = &answers[0][last];
    let file = match &answer.target {
        Target::Function(id) | Target::Class(id) => format!("{}:", p.units[id.unit as usize].path),
        _ => String::new(),
    };
    file + &p.name(&answer.target)
}

fn alone(source: &str) -> String {
    last_call(&[("a.cpp", source)])
        .trim_start_matches("a.cpp:")
        .to_owned()
}

#[test]
fn a_prototype_leads_to_its_body() {
    let files = [
        (
            "src/a.c",
            "#include \"b.h\"\nint main(void) { return add(1); }",
        ),
        ("include/b.h", "int add(int);"),
        ("src/b.c", "#include <b.h>\nint add(int a) { return a; }"),
        ("src/c.c", "static int add(int a) { return 2; }"),
    ];
    assert_eq!(last_call(&files), "src/b.c:add");
}

#[test]
fn a_static_function_stays_in_its_file() {
    let files = [
        ("a.c", "static void f(void) {}\nvoid g(void) { f(); }"),
        ("0.c", "static void f(void) {}\nvoid f2(void) { f(); }"),
    ];
    assert_eq!(last_call(&files), "a.c:f");
}

#[test]
fn a_function_in_a_field_is_a_value() {
    let source = "struct ops { int (*open)(int); };\nint g(struct ops *o) { return o->open(1); }";
    assert_eq!(last_call(&[("a.c", source)]), "? Value");
}

#[test]
fn macros_lead_to_their_define() {
    let files = [
        ("a.c", "#include \"m.h\"\nint g(int a) { return TWICE(a); }"),
        ("m.h", "#define TWICE(x) ((x) * 2)"),
    ];
    assert_eq!(last_call(&files), "m.h:TWICE");
    let renamed = "int f_impl(int a);\n#define f f_impl\nint g(void) { return f(1); }";
    assert_eq!(last_call(&[("a.c", renamed)]), "a.c:f_impl");
}

#[test]
fn a_macro_gives_the_type_of_its_value() {
    let source = "struct A { int a; void run(); };\n#define CAST(p, type) ((type*)(p))\nvoid g(void* p) { CAST(p, A)->run(); }";
    assert_eq!(alone(source), "A.run");
}

#[test]
fn macros_write_functions() {
    let source = "#define LIST(name) static int name##_push(int a) { return a; }\nLIST(ints)\nint g(void) { return ints_push(1); }";
    assert_eq!(last_call(&[("a.c", source)]), "ints_push");
}

#[test]
fn names_of_nobody_belong_to_a_library() {
    let source = "#include <zlib.h>\nint g(void) { return inflate(0); }";
    assert_eq!(last_call(&[("a.c", source)]), "inflate");
}

#[test]
fn overloads_by_count_and_by_type() {
    let source =
        "struct A {}; void f(int); void f(int, int); void f(const A&); void g(A a) { f(a); }";
    assert_eq!(alone(source), "f");
    let of = |call: &str| {
        let source = format!("struct A {{ void f(int) {{}} void f(const char*) {{}} void f(int, int) {{}} }}; struct B {{ A a; }}; void g(B* b) {{ {call}; }}");
        let tree = sci_langs::read("a.cpp", &source).unwrap();
        let mut p = Project::new(vec![read(&tree, &source, "a.cpp", "", false)]);
        match &p.resolve()[0].last().unwrap().target {
            Target::Function(id) => {
                let span = p.function(*id).span;
                source[span.0 as usize..span.1 as usize].to_owned()
            }
            other => format!("{other:?}"),
        }
    };
    assert_eq!(of("b->a.f(1)"), "void f(int) {}");
    assert_eq!(of("b->a.f(\"x\")"), "void f(const char*) {}");
    assert_eq!(of("b->a.f(1, 2)"), "void f(int, int) {}");
}

#[test]
fn overloads_in_a_namespace_reach_their_bodies() {
    let header = "#pragma once\n#include <string>\n#include <vector>\nnamespace Demo {\ntemplate <typename T>\nvoid writeVec(const std::vector<T>& data, const std::string& name, int tag) {}\nvoid writeVec(const std::vector<double>& data, const std::string& name);\nvoid writeVec(const std::vector<int>& data, const std::string& name);\nstruct Bundle { std::vector<double> doubles; void flush(); };\n}\n";
    let bodies = "#include \"writer.hpp\"\nvoid Demo::writeVec(const std::vector<double>& data, const std::string& name) { writeVec(data, name, 1); }\nvoid Demo::writeVec(const std::vector<int>& data, const std::string& name) { writeVec(data, name, 2); }\nvoid Demo::Bundle::flush() { writeVec(doubles, \"d\"); }\n";
    let main = "#include \"writer.hpp\"\nint main() {\n    std::vector<double> xs;\n    std::vector<int> ys;\n    Demo::writeVec(xs, \"x\");\n    Demo::writeVec(ys, \"y\");\n    Demo::writeVec(xs, \"x4\", 99);\n    Demo::writeVec(xs, \"x\", 1, 2);\n}\n";
    let files = [("main.cpp", main), ("writer.hpp", header), ("writer.cpp", bodies)];
    let ask = |unit: usize, needle: &str| {
        let units = files
            .iter()
            .map(|(path, source)| {
                let tree = sci_langs::read(path, source).expect("a tree");
                read(&tree, source, path, "", false)
            })
            .collect();
        let mut p = Project::new(units);
        let answers = p.resolve();
        let source = files[unit].1;
        let site = p.units[unit]
            .calls
            .iter()
            .position(|c| source[c.span.0 as usize..c.span.1 as usize].contains(needle))
            .expect("a call");
        match &answers[unit][site].target {
            Target::Function(id) => {
                let span = p.function(*id).span;
                files[id.unit as usize].1[span.0 as usize..span.1 as usize].to_owned()
            }
            other => p.name(other),
        }
    };
    let double = ask(0, "Demo::writeVec(xs, \"x\")");
    assert!(double.contains("vector<double>") && double.contains("name, 1"), "{double}");
    let int = ask(0, "Demo::writeVec(ys, \"y\")");
    assert!(int.contains("vector<int>") && int.contains("name, 2"), "{int}");
    let three = ask(0, "\"x4\", 99");
    assert!(three.contains("int tag"), "{three}");
    let inside = ask(2, "writeVec(data, name, 1)");
    assert!(inside.contains("int tag"), "{inside}");
    let flush = ask(2, "writeVec(doubles, \"d\")");
    assert!(flush.contains("vector<double>"), "{flush}");
    let none = ask(0, "\"x\", 1, 2");
    assert!(none.starts_with('?'), "{none}");
}

#[test]
fn members_through_bases_and_namespaces() {
    let files = [
        (
            "a.cpp",
            "#include \"b.h\"\nusing namespace n;\nvoid D::go() { run(); }",
        ),
        (
            "b.h",
            "namespace n { struct B { void run(); }; struct D : B { void go(); }; }",
        ),
        ("b.cpp", "#include \"b.h\"\nvoid n::B::run() {}"),
    ];
    assert_eq!(last_call(&files), "b.cpp:n.B.run");
}

#[test]
fn templates_and_auto() {
    let source = "struct A { void run(); };
        template <class T> struct Box { T* operator->(); T& get(); T items[3]; };
        void g(Box<A> b) { auto& a = b.get(); a.run(); }";
    assert_eq!(alone(source), "A.run");
    let arrow = source.replace("auto& a = b.get(); a.run();", "b->run();");
    assert_eq!(alone(&arrow), "A.run");
    let each = source.replace(
        "auto& a = b.get(); a.run();",
        "for (auto& x : b.items) x.run();",
    );
    assert_eq!(alone(&each), "A.run");
    let deduced =
        "struct A { void run(); }; template <class T> T* own(T& t); void g(A a) { own(a)->run(); }";
    assert_eq!(alone(deduced), "A.run");
}

#[test]
fn a_lambda_and_a_constructor() {
    assert_eq!(
        alone("void g() { auto f = [](int a) { return a; }; f(1); }"),
        ""
    );
    assert_eq!(alone("struct A { A(int); }; void g() { A a(1); }"), "A.A");
    assert_eq!(
        alone("struct A { int x; }; A* g() { return new A(); }"),
        "A"
    );
}

#[test]
fn what_nobody_knows_stays_unknown() {
    assert_eq!(
        alone("template <class T> void g(T t) { t.run(); }"),
        "? Parameter"
    );
    let twice = "struct A { void f(long); void f(double); }; void g(A a) { a.f(x.y); }";
    assert_eq!(alone(twice), "A.f | A.f");
}

#[test]
fn a_library_is_followed() {
    let vector = "namespace std { template <class T> class vector { public: T& at(int i); __pointee<T*> x(); T* begin(); }; }";
    let body = |code: &str| {
        format!(
            "#include <vector>\nstruct A {{ void run(); }};\nvoid g(std::vector<A> v) {{ {code} }}"
        )
    };
    let ask = |code: &str| last_call(&[("a.cpp", &body(code)), ("lib/cxx/vector.hpp", vector)]);
    assert_eq!(ask("v.at(1);"), "lib/cxx/vector.hpp:std.vector.at");
    assert_eq!(ask("v.at(1).run();"), "a.cpp:A.run");
    assert_eq!(ask("for (auto& a : v) a.run();"), "a.cpp:A.run");
    assert_eq!(ask("v.x().run();"), "a.cpp:A.run");
}

/// The text of the function the last call of `source` names.
fn chosen(source: &str) -> String {
    let tree = sci_langs::read("a.cpp", source).unwrap();
    let mut p = Project::new(vec![read(&tree, source, "a.cpp", "", false)]);
    let answers = p.resolve();
    let calls = &p.units[0].calls;
    let last = (0..calls.len())
        .max_by_key(|i| (calls[*i].span.1, std::cmp::Reverse(calls[*i].span.0)))
        .expect("a call");
    match &answers[0][last].target {
        Target::Function(id) => {
            let span = p.function(*id).span;
            source[span.0 as usize..span.1 as usize].to_owned()
        }
        other => p.name(other),
    }
}

#[test]
fn overloads_c_would_not_know() {
    let list = "void f(const char* m, va_list args) {} void f(const char* m, ...) {} void g() { f(\"%d\", 1); }";
    assert_eq!(chosen(list), "void f(const char* m, ...) {}");
    let given = "typedef void F(int); void f(F* fn) {} template <class L> void f(L&& fn) {} void g() { f([&](int a) {}); }";
    assert!(chosen(given).contains("L&&"), "{}", chosen(given));
    let refs = "template <class T> void f(const T& a) {} template <class T> void f(T&& a) {} void g(int a) { f(a); }";
    assert!(chosen(refs).contains("&&"), "{}", chosen(refs));
    let held = "template <class T, class = on<T>> void f(T& a) {} template <class T, class U = off<T>> void f(T& a) {} void g(int a) { f(a); }";
    assert_eq!(chosen(held), "f | f");
    let moved = "struct S {}; struct A { void f(const S& s); void f(S&& s); };\nvoid A::f(const S& s) {}\nvoid A::f(S&& s) {}\nvoid g(A a) { a.f(S()); }";
    assert_eq!(chosen(moved), "void A::f(S&& s) {}");
}

#[test]
fn a_macro_hides_the_library() {
    let library = (
        "lib/posix/stdio.h",
        "int dprintf(int, const char *, ...); int printf(const char *, ...);",
    );
    let ask = |define: &str| {
        let source = format!("#include <stdio.h>\n{define}\nvoid g(void) {{ dprintf(1, \"a\"); }}");
        last_call(&[("a.c", &source), library])
    };
    assert_eq!(ask(""), "lib/posix/stdio.h:dprintf");
    assert_eq!(
        ask("#ifdef QUIET\n#define dprintf(...)\n#else\n#define dprintf printf\n#endif"),
        "lib/posix/stdio.h:printf"
    );
    assert_eq!(ask("#define dprintf(n, m) puts(m)"), "a.c:dprintf");
}

#[test]
fn a_function_held_by_a_name_is_a_value() {
    let source = "namespace n { void (*help)();\nnamespace { void g() { help(); } } }";
    assert_eq!(alone(source), "? Value");
}

#[test]
fn a_class_of_the_library_sees_what_is_around_it() {
    let library = "namespace std { template <class T> using same_t = T; template <class T> class shared_ptr { typedef same_t<T> element_type; public: element_type* operator->() const; }; }";
    let source =
        "#include <memory>\nstruct A { void run(); };\nvoid g(std::shared_ptr<A> p) { p->run(); }";
    assert_eq!(
        last_call(&[("a.cpp", source), ("lib/cxx/memory.hpp", library)]),
        "a.cpp:A.run"
    );
}

#[test]
fn the_project_tells_what_a_library_returns() {
    let kept =
        "void f(QLabel* l) { QString s = l->text(); }\nvoid g(QLabel* l) { l->text().trimmed(); }";
    assert_eq!(alone(kept), "QString.trimmed");
    let item = "struct A { void run(); };\nvoid f(QMap<int, A*> m) { A* a = m.value(1); }\nstruct B { void run(); };\nvoid g(QMap<int, B*> m) { m.value(1)->run(); }";
    assert_eq!(alone(item), "B.run");
    let cast = "struct A {}; struct B { void run(); };\nvoid f(Q* q) { A* a = q_cast<A*>(q); q_cast<B*>(q)->run(); }";
    assert_eq!(alone(cast), "B.run");
    assert_eq!(alone("void f(QUrl u) { QUrl(\"a\").host(); }"), "QUrl.host");
}

#[test]
fn a_name_of_the_library_may_be_a_chance() {
    let source = "void f(QObject* o) { o->connect(1); }\nclass W : public QWidget { void go() { connect(this, 1, this, 2); } };";
    assert_eq!(
        last_call(&[
            ("a.cpp", source),
            (
                "lib/posix/sys/socket.h",
                "int connect(int, const void*, int);"
            )
        ]),
        "QWidget.connect"
    );
}

#[test]
fn a_macro_knows_no_namespace() {
    let source = "namespace n {\n#define SAME(a, b) ((a) == (b))\n}\nvoid g() { SAME(1, 2); }";
    assert_eq!(alone(source), "SAME");
    let made = "struct A { A* run(); };\nA* make();\n#define NEW(n) DECLARE(n) = make()\n#define DECLARE(n) static A* n\nNEW(x)->run();";
    assert_eq!(alone(made), "A.run");
}

#[test]
fn a_word_before_a_global_name_is_no_part_of_it() {
    let source = "#define API\nnamespace n { struct A { void run(); }; API ::n::A* get(); }\nvoid g() { n::get()->run(); }";
    assert_eq!(alone(source), "n.A.run");
}

#[test]
fn a_class_only_announced_is_a_library() {
    let source = "class Base;\nclass A : public Base {};\nvoid g(A* a) { a->run(); }";
    assert_eq!(alone(source), "Base.run");
}

#[test]
fn a_condition_of_the_preprocessor_is_no_block() {
    let source = "void g() {\n#ifdef P\n  Unit t(1);\n#else\n  Unit t(2);\n#endif\n  t.ok(1); }";
    assert_eq!(alone(source), "Unit.ok");
}

#[test]
fn a_base_nobody_described_holds_no_free_name() {
    let source =
        "void f() { qDebug(1); }\nclass W : public QWidget { void go() { NAME(1); qDebug(2); } };";
    assert_eq!(alone(source), "qDebug");
    assert_eq!(alone(&source.replace(" qDebug(2);", "")), "NAME");
    assert_eq!(alone(&source.replace("qDebug(2)", "update()")), "update");
    let held = source
        .replace("qDebug(1)", "QWidget w; w.update()")
        .replace("qDebug(2)", "update()");
    assert_eq!(alone(&held), "QWidget.update");
    let base = "namespace n { struct Base { virtual void run(); }; }\nstruct A : public n::Base { void run() { Base::run(); } };";
    assert_eq!(alone(base), "n.Base.run");
}

#[test]
fn a_method_named_in_a_macro_belongs_to_what_stands_beside_it() {
    let source = "struct Handler { virtual void on(int); };\nstruct Mock : public Handler {};\ntemplate <class T> struct Nice : public T {};\nvoid g() { Nice<Mock> m; EXPECT_CALL(m, on(1)); }";
    let files = [("a.cpp", source)];
    let tree = sci_langs::read(files[0].0, source).unwrap();
    let mut p = Project::new(vec![read(&tree, source, "a.cpp", "", false)]);
    let answers = p.resolve();
    let names: Vec<_> = answers[0].iter().map(|a| p.name(&a.target)).collect();
    assert_eq!(names, ["EXPECT_CALL", "Handler.on"]);
}

#[test]
fn a_text_and_a_string_make_a_string() {
    let source = "struct S { S(const char*); void run(); };\nS operator+(const char* a, const S& b);\nvoid g(S s) { (\"/\" + s).run(); }";
    assert_eq!(alone(source), "S.run");
    let scope = "class W : public QWidget { void go() { Ops::run(1); } };";
    assert_eq!(alone(scope), "Ops.run");
}

#[test]
fn a_class_becomes_only_what_it_can() {
    let head =
        "struct S { S(const char*); }; struct V { operator S() const; }; struct T { int a; };\n";
    let with = |call: &str, more: &str| {
        chosen(&format!("{head}void f(const char* a, const S& b) {{}} void f(const S& a, const S& b) {{}} {more}\nvoid g(S s, V v, T t) {{ {call}; }}"))
    };
    assert_eq!(with("f(s, \"b\")", ""), "void f(const S& a, const S& b) {}");
    assert_eq!(
        with("f(\"a\", \"b\")", ""),
        "void f(const char* a, const S& b) {}"
    );
    assert_eq!(
        with("m(t)", "void m(const S& a) {} void m(T& a) {}"),
        "void m(T& a) {}"
    );
    let lib = "struct Q { Q(const std::string&); Q(rust::Box<int>); };\nvoid g() { Q q(\"a\"); }";
    assert_eq!(chosen(lib), "Q(const std::string&);");
    let cast = "struct T { int a; }; struct C { operator T() const; operator double const&() const; };\nvoid f(const T& a) {} void f(const char* a) {}\nvoid h(int a) {} void h(double a) {}\nvoid g(C c) { CALL; }";
    assert_eq!(
        chosen(&cast.replace("CALL", "f(c)")),
        "void f(const T& a) {}"
    );
    assert_eq!(chosen(&cast.replace("CALL", "h(c)")), "void h(double a) {}");
    let copy = "struct K { K(const char*); K(int); }; K make(); void g(K k) { K other(k); }";
    assert_eq!(alone(copy), "K");
}

#[test]
fn what_is_said_to_the_compiler_calls_nobody() {
    let source = "int f(void);\nint g(void) { return f(); }\n#pragma omp parallel\n#line 3 \"b.y\"\n#error no\n";
    assert_eq!(last_call(&[("a.c", source)]), "a.c:f");
}

#[test]
fn a_number_says_its_type() {
    let source = "void f(float v) {} void f(double v) {} void f(long double v) {} void f(int v) {} void f(unsigned v) {} void f(long v) {} void f(const wchar_t* v) {}\nvoid g(short s) { f(X); }";
    for (number, ty) in [
        ("1.5", "double"),
        ("1.5f", "float"),
        ("1.5L", "long double"),
        ("0x1f", "int"),
        ("7u", "unsigned"),
        ("7L", "long"),
        ("s", "int"),
        ("L\"a\"", "const wchar_t*"),
    ] {
        assert_eq!(
            chosen(&source.replace('X', number)),
            format!("void f({ty} v) {{}}"),
            "{number}"
        );
    }
}

#[test]
fn an_enumerator_is_a_value() {
    let source = "enum E { A } e;\nvoid f(const E& v) {} void f(E&& v) {}\nvoid g() { f(X); }";
    assert_eq!(chosen(&source.replace('X', "A")), "void f(E&& v) {}");
    assert_eq!(chosen(&source.replace('X', "e")), "void f(const E& v) {}");
}

#[test]
fn an_array_held_by_a_pointer() {
    let head = "template <class T> struct Own { typedef T* pointer; Own(pointer p); Own(Own&& o); T& operator[](int i) const; };\nstruct S { void run(); };\nvoid g(int n) { ";
    assert_eq!(
        chosen(&format!("{head}Own<S[]>(new S[n]); }}")),
        "Own(pointer p);"
    );
    assert_eq!(
        alone(&format!("{head}Own<S[]> all(new S[n]); all[0].run(); }}")),
        "S.run"
    );
}
