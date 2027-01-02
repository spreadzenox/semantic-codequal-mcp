//! The guarantees a caller leans on: always an answer, the rules of each
//! language, one world for both functions, and no equality out of nothing.
use sci_run::{compare, run, Budget, Outcome, Value, Verdict};

fn verdict(a: (&str, &str), b: (&str, &str)) -> Verdict {
    let trees = [a, b].map(|(file, source)| sci_langs::read(file, source).expect("known language"));
    let f = trees.each_ref().map(|t| t.functions().next().expect("a function"));
    compare((&trees[0], f[0]), (&trees[1], f[1]), &Budget::default())
}

fn python(a: &str, b: &str) -> Verdict {
    verdict(("a.py", a), ("b.py", b))
}

fn answer(file: &str, source: &str, args: &[Value]) -> Outcome {
    let tree = sci_langs::read(file, source).expect("known language");
    let f = tree.functions().next().expect("a function");
    run((&tree, f), args, &Budget::default())
}

#[test]
fn a_program_without_end_gets_an_answer() {
    let endless = [
        "def f(x):\n    while True:\n        x = x + 1\n",
        "def f(x):\n    return f(x + 1)\n",
        "def f(x):\n    x = 'ab'\n    while True:\n        x = x + x\n",
        "def f(x):\n    x = 7\n    while True:\n        x = x ** x\n",
        "def f(x):\n    a = []\n    while True:\n        a = [a]\n",
        "def f(x):\n    a = []\n    a.append(a)\n    return a\n",
        "def f(x):\n    a = {}\n    a['a'] = a\n    return a == a, str(a)\n",
        "def f(x):\n    for i in range(10 ** 30):\n        x = i\n    return x\n",
        "def f(x):\n    return 'a' * 10 ** 12\n",
        "import re\ndef f(x):\n    return re.match('(a+)+$', 'a' * 60 + 'b')\n",
    ];
    for source in endless {
        let v = python(source, source);
        assert!(!format!("{v:?}").contains("internal error"), "{source}: {v:?}");
        let o = answer("a.py", source, &[Value::Int(1)]);
        assert!(!format!("{o:?}").contains("internal error"), "{source}: {o:?}");
    }
    // So many that their size in bytes does not fit in a number.
    for n in ["4611686018427387904", "1152921504606846976", "9223372036854775807"] {
        for (file, source) in [("a.swift", format!("func f(_ a: Int) -> Int {{\n    let all = Array(repeating: 0, count: {n})\n    return all.count + a\n}}\n")), ("a.go", format!("package a\n\nfunc f(a int) int {{\n\tall := make([]int, {n})\n\treturn len(all) + a\n}}\n"))] {
            assert!(!matches!(answer(file, &source, &[Value::Int(1)]), Outcome::Returned(_)), "{source}");
        }
    }
    let deep = format!("def f(x):\n    return {}x{}\n", "(-".repeat(3_000), ")".repeat(3_000));
    python(&deep, &deep);
}

#[test]
fn text_outside_ascii_is_cut_between_characters() {
    let source = "def f(s, n):\n    return f'{s:,}' + s[:n] + s[n:]\n";
    assert!(!format!("{:?}", python(source, source)).contains("internal error"));
    let cut = answer("a.py", "def f(s, n):\n    return s[:n]\n", &[Value::Str("éàü".into()), Value::Int(2)]);
    assert_eq!(cut, Outcome::Returned(Value::Str("éà".into())));
}

/// Calls the trial could not run are no parameter when the signatures differ.
#[test]
fn unknown_calls_do_not_merge_under_other_signatures() {
    let monitor = "protocol Monitor {\n    func recommendedContextLength() async -> Int?\n    func availableMemory() async throws -> UInt64?\n    func totalMemory() async -> UInt64?\n}\n";
    let first = format!("func first(m: Monitor) async -> Int? {{\n    return await m.recommendedContextLength()\n}}\n{monitor}");
    let second = format!("func second(m: Monitor) async throws -> UInt64? {{\n    return try await m.availableMemory()\n}}\n{monitor}");
    let v = verdict(("a.swift", &first), ("b.swift", &second));
    assert!(matches!(v, Verdict::Hollow { worlds: 0, .. }), "{v:?}");
    // The same return type and effects: the claim stands.
    let plain = format!("func second(m: Monitor) async -> UInt64? {{\n    return await m.totalMemory()\n}}\n{monitor}");
    let first64 = format!("func first(m: Monitor) async -> UInt64? {{\n    return await m.recommendedContextLength()\n}}\n{monitor}");
    let v = verdict(("a.swift", &first64), ("b.swift", &plain));
    assert!(matches!(v, Verdict::Mergeable { worlds: 1.., .. } | Verdict::Equal { .. } | Verdict::Same), "{v:?}");
}

/// JavaScript counts units of UTF-16; half of a character cannot be shown, so nothing is.
#[test]
fn a_character_of_two_units_is_never_undefined() {
    let text = |s: &str| Value::Str(s.into());
    let js = |body: &str, s: &str| answer("a.js", &format!("function f(s) {{ {body} }}"), &[text(s)]);
    let is = |v| Outcome::Returned(v);
    
    assert_eq!(js("return s.length", "a😀"), is(Value::Int(3)));
    assert_eq!(js("return s[0]", "a😀"), is(text("a")));
    for half in ["return s[1]", "return s[2]", "return s.charAt(1)", "return s.slice(0, 2)", "return s.substring(2)", "return s.split('')"] {
        let out = js(half, "a😀");
        assert!(matches!(out, Outcome::Stopped(_)), "{half}: {out:?}");
    }
    assert_eq!(js("return s.slice(1, 3)", "a😀b"), is(text("😀")));
    assert_eq!(js("return s[3]", "a😀b"), is(text("b")));
    assert_eq!(js("return s.indexOf('b')", "a😀b"), is(Value::Int(3)));
    assert_eq!(js("return s.charCodeAt(1)", "a😀"), is(Value::Int(0xd83d)));
    assert_eq!(js("return s.codePointAt(1)", "a😀"), is(Value::Int(0x1f600)));
    assert_eq!(js("let n = 0; for (const c of s) n++; return n", "a😀"), is(Value::Int(2)));
    assert_eq!(answer("a.py", "def f(s):\n    return s[1], len(s)\n", &[text("a😀")]), answer("b.py", "def f(s):\n    return '😀', 2\n", &[text("")]));
}

#[test]
fn the_same_text_follows_the_rules_of_its_language() {
    let two = [Value::Int(-7), Value::Int(2)];
    assert_eq!(answer("a.swift", "func f(_ a: Int, _ b: Int) -> Int { a / b }", &two), Outcome::Returned(Value::Int(-3)));
    let int = |i| Outcome::Returned(Value::Int(i));
    assert_eq!(answer("a.py", "def f(a, b):\n    return a // b\n", &two), int(-4));
    assert_eq!(answer("a.rb", "def f(a, b)\n  a / b\nend\n", &two), int(-4));
    assert_eq!(answer("a.go", "package p\nfunc f(a int, b int) int { return a / b }\n", &two), int(-3));
    assert_eq!(answer("a.c", "int f(int a, int b) { return a % b; }\n", &two), int(-1));
    assert_eq!(answer("a.js", "function f(a, b) { return a / b }\n", &two), Outcome::Returned(Value::Float(-3.5)));

    let empty = [Value::List(vec![])];
    assert_eq!(answer("a.py", "def f(a):\n    return 1 if a else 2\n", &empty), int(2));
    assert_eq!(answer("a.js", "function f(a) { return a ? 1 : 2 }\n", &empty), int(1));
    assert_eq!(answer("a.rb", "def f(a)\n  a ? 1 : 2\nend\n", &[Value::Int(0)]), int(1));

    let top = [Value::Int(i32::MAX.into())];
    assert_eq!(answer("a.cs", "class A { static int f(int a) { return a + 1; } }\n", &top), int(i32::MIN.into()));
    assert_eq!(answer("a.py", "def f(a):\n    return a + 1\n", &top), int(1 << 31));
}

#[test]
fn both_functions_live_in_one_world() {
    // An unknown value is the same whatever the order of the reads.
    let a = "def f(o):\n    x = o.width * 2\n    y = o.height + 1\n    return (x - y) % 7\n";
    let b = "def g(shape):\n    h = shape.height\n    return (shape.width * 2 - (h + 1)) % 7\n";
    assert!(matches!(python(a, b), Verdict::Equal { .. }), "{:?}", python(a, b));
    let c = "def g(shape):\n    return (shape.height * 2 - (shape.width + 1)) % 7\n";
    assert!(matches!(python(a, c), Verdict::Different { .. }));

    // So is the answer of an unknown function, and only for the same question.
    let a = "def f(x, y):\n    n = size(x)\n    return n + 2 * size(y) if n > 3 else 0\n";
    let b = "def g(x, y):\n    if size(x) <= 3:\n        return 0\n    return size(y) * 2 + size(x)\n";
    assert!(matches!(python(a, b), Verdict::Equal { .. }), "{:?}", python(a, b));
    let c = "def g(x, y):\n    if size(y) <= 3:\n        return 0\n    return size(y) * 2 + size(x)\n";
    assert!(matches!(python(a, c), Verdict::Different { .. }));
}

/// What a reader is told must be true of the code, not of a world made up.
#[test]
fn a_difference_is_proved_by_the_inputs_alone() {
    let proved = |lang: &str, a: &str, b: &str| match verdict((&format!("a.{lang}"), a), (&format!("b.{lang}"), b)) {
        Verdict::Different { proved, .. } => proved,
        v => panic!("{a} {b} {v:?}"),
    };
    assert!(proved("py", "def f(x):\n    return x + 1\n", "def f(x):\n    y = x * x\n    return y - 3 if y > 2 else x\n"));
    assert!(proved("go", "package a\nfunc f(n int) int {\n\tif n > 3 {\n\t\treturn n\n\t}\n\treturn 0\n}\n", "package a\nfunc f(n int) int {\n\tm := n * 2\n\tif m < 3 {\n\t\treturn m\n\t}\n\treturn 1\n}\n"));
    // Two folders: that one is there and the other is not was made up.
    let list = |folder: &str, more: &str| format!("def f():\n    out = []\n    if not exists({folder}):\n        return out\n    for name in files({folder}):\n        out.append(name{more})\n    return out\n");
    assert!(!proved("py", &list("TABS", ""), &list("RECORDS", ".lower()")));
    let home = |rest: &str| format!("package a\nimport \"os\"\nfunc f(p string) (string, error) {{\n\tif p == \"~\" {{\n\t\t{rest}\n\t}}\n\treturn p, nil\n}}\n");
    assert!(!proved("go", &home("return os.UserHomeDir()"), &home("h, err := os.UserHomeDir()\n\t\tif err != nil {\n\t\t\treturn \"\", err\n\t\t}\n\t\treturn h + \"/\", nil")));
}

#[test]
fn parameters_may_come_in_another_order_and_another_language() {
    let a = "def f(items, limit):\n    n = 0\n    for x in items:\n        if x > limit:\n            n += x\n    return n\n";
    let b = "function g(max, list) { return list.filter(v => v > max).reduce((s, v) => s + v, 0) }\n";
    let v = verdict(("a.py", a), ("b.js", b));
    assert!(matches!(v, Verdict::Equal { .. }), "{v:?}");
}

#[test]
fn an_equality_out_of_nothing_is_hollow() {
    let v = python("def f(x):\n    a = load(x)\n    return save(a)\n", "def g(y):\n    return save(load(y))\n");
    assert!(matches!(v, Verdict::Hollow { .. }), "{v:?}");
}

#[test]
fn one_function_with_a_parameter_does_the_work_of_two() {
    let text = |field: &str, n: u32| {
        format!("def f(rows):\n    out = []\n    for r in rows:\n        if r.{field} > {n}:\n            out.append(r.{field} * 2)\n    return out\n")
    };
    let v = python(&text("age", 3), &text("age", 9));
    let Verdict::Mergeable { parameters, shared, places, .. } = v else { panic!("{v:?}") };
    assert_eq!((parameters.len(), places), (1, 1));
    assert!(shared > 5, "{shared}");
}

#[test]
fn a_statement_only_one_does_is_an_option() {
    let a = "def f(rows, low):\n    out = []\n    for r in rows:\n        if r.age > low:\n            out.append(r.age * 2)\n    return out\n";
    let b = "def g(people, low):\n    seen = []\n    for p in people:\n        if p.age > low:\n            seen.append(p.age * 2)\n    seen.append(low + 1)\n    return seen\n";
    let trees = [a, b].map(|source| sci_langs::read("a.py", source).expect("python"));
    let of = |x: usize, y: usize, options: usize| {
        let f = |i: usize| (&trees[i], trees[i].functions().next().expect("a function"));
        compare(f(x), f(y), &Budget { options, ..Budget::default() })
    };
    assert!(matches!(of(0, 1, 0), Verdict::Different { .. }));
    for (x, y) in [(0, 1), (1, 0)] {
        let Verdict::Mergeable { parameters, .. } = of(x, y, 1) else { panic!("{:?}", of(x, y, 1)) };
        assert!(parameters.len() == 1 && parameters[0].option, "{parameters:?}");
    }
}

#[test]
fn an_option_hides_no_other_difference() {
    let a = "def f(rows, low):\n    out = []\n    for r in rows:\n        if r.age > low:\n            out.append(r.age * 2)\n    return out\n";
    let extra = "def g(rows, low):\n    out = []\n    for r in rows:\n        if r.age OP low:\n            out.append(r.age * 2)\n    out.append(low + 1)\n    return out\n";
    let budget = Budget { options: 1, ..Budget::default() };
    for (op, same) in [(">", true), (">=", false), ("<", false)] {
        let trees = [a.to_owned(), extra.replace("OP", op)].map(|source| sci_langs::read("a.py", &source).expect("python"));
        let f = |i: usize| (&trees[i], trees[i].functions().next().expect("a function"));
        let v = compare(f(0), f(1), &budget);
        assert_eq!(matches!(v, Verdict::Mergeable { .. }), same, "{op}: {v:?}");
    }
}

#[test]
fn the_text_of_an_error_is_said_to_be_left_aside() {
    let source = |text: &str| format!("def f(x):\n    if x > 3:\n        raise ValueError('{text}')\n    return x + 1\n");
    let assumed = |a: &str, b: &str| match python(&source(a), &source(b)) {
        Verdict::Equal { assuming, .. } => assuming,
        v => panic!("{v:?}"),
    };
    assert!(assumed("too big", "too big").is_empty());
    assert_eq!(assumed("too big", "too small"), ["the text of an error does not matter"]);
}

/// Two functions that both refuse a value, each in its own way, do not differ
/// on it: no caller could give a value they both refuse like that. One that
/// refuses where the other answers still differs.
#[test]
fn two_refusals_do_not_differ() {
    let raise = |ty: &str| format!("def f(x):\n    if x > 3:\n        raise {ty}('too big')\n    return x + 1\n");
    let v = python(&raise("ValueError"), &raise("TypeError"));
    assert!(!matches!(v, Verdict::Different { .. }), "{v:?}");
    let trees = [raise("ValueError"), raise("TypeError")].map(|source| sci_langs::read("a.py", &source).expect("python"));
    let f = trees.each_ref().map(|t| t.functions().next().expect("a function"));
    let alike = sci_run::alike((&trees[0], f[0]), (&trees[1], f[1]), &Budget::default(), 40);
    assert_eq!(alike.differ, 0, "{alike:?}");
    assert!(alike.same > 0, "{alike:?}");
    let answers = "def f(x):\n    return x + 1\n";
    let v = python(&raise("ValueError"), answers);
    assert!(matches!(v, Verdict::Different { .. } | Verdict::Mergeable { .. }), "{v:?}");
    // And one counted difference is kept, to show.
    let trees = ["def f(n):\n    return n * 2\n", "def g(n):\n    return n * 3\n"].map(|source| sci_langs::read("a.py", source).expect("python"));
    let f = trees.each_ref().map(|t| t.functions().next().expect("a function"));
    let alike = sci_run::alike((&trees[0], f[0]), (&trees[1], f[1]), &Budget::default(), 40);
    assert!(alike.differ > 0 && alike.example.is_some(), "{alike:?}");
    let (input, left, right, _) = alike.example.unwrap();
    assert!(!input.is_empty() && left != right, "{input}: {left} / {right}");
}

#[test]
fn what_is_written_to_a_stream_counts() {
    let source = |text: &str| format!("void f(int x) {{\n    if (x > 3) {{\n        std::cout << \"{text}\" << x;\n    }}\n}}\n");
    let said = |a: &str, b: &str| verdict(("a.cpp", &source(a)), ("b.cpp", &source(b)));
    assert!(matches!(said("big ", "big "), Verdict::Equal { .. }), "{:?}", said("big ", "big "));
    assert!(matches!(said("big ", "small "), Verdict::Mergeable { .. }), "{:?}", said("big ", "small "));
}

#[test]
fn a_variable_filled_by_the_function_called_has_a_value() {
    let source = |least: &str| {
        format!("int f(int x) {{\n    Filter filter;\n    std::vector<Task> kept;\n    filter.subset(kept);\n    if (kept.size() > {least}) {{\n        return x + 1;\n    }}\n    return x;\n}}\n")
    };
    let said = |a: &str, b: &str| verdict(("a.cpp", &source(a)), ("b.cpp", &source(b)));
    assert!(matches!(said("1", "1"), Verdict::Equal { .. }), "{:?}", said("1", "1"));
    assert!(!matches!(said("1", "0"), Verdict::Equal { .. }), "{:?}", said("1", "0"));
    // Two variables of a type nobody knows are two values.
    let first = "int f(int x) {\n    Clock a;\n    Clock b;\n    return a.read(x) - b.read(1);\n}\n";
    let swapped = first.replace("a.read(x) - b.read(1)", "b.read(x) - a.read(1)");
    assert!(!matches!(verdict(("a.cpp", first), ("b.cpp", &swapped)), Verdict::Equal { .. }));
}

#[test]
fn a_method_called_iter_with_an_argument_is_any_method() {
    let source = |n: &str| format!("fn f(b: &mut Bencher, x: u32) {{\n    b.iter(|| run(x + {n}));\n}}\n");
    let said = |a: &str, b: &str| verdict(("a.rs", &source(a)), ("b.rs", &source(b)));
    assert!(matches!(said("1", "1"), Verdict::Equal { .. }), "{:?}", said("1", "1"));
    assert!(!matches!(said("1", "2"), Verdict::Equal { .. }), "{:?}", said("1", "2"));
}

#[test]
fn a_call_under_a_condition_without_if_counts() {
    let source = |body: &str| format!("function f(x) {{\n    {body}\n    return x + 1;\n}}\n");
    let said = |a: &str, b: &str| verdict(("a.js", &source(a)), ("b.js", &source(b)));
    assert!(matches!(said("x > 3 && send(x);", "if (x > 3) { send(x); }"), Verdict::Equal { .. }), "{:?}", said("x > 3 && send(x);", "if (x > 3) { send(x); }"));
    assert!(!matches!(said("x > 3 && send(x);", ""), Verdict::Equal { .. }), "{:?}", said("x > 3 && send(x);", ""));
}

#[test]
fn what_no_valid_world_reached_is_not_counted() {
    // Every list that is not empty breaks a type in both, before they differ.
    let source = |last: &str| format!("def f(xs: list[int], n: int):\n    for x in xs:\n        y = x.name + 1\n        z = (y + n) * 2\n        send({last})\n    return n > 3\n");
    let v = python(&source("z, y"), &source("y, z"));
    assert!(!matches!(v, Verdict::Equal { .. }), "{v:?}");
}

#[test]
fn a_value_that_differs_is_said_even_when_no_world_shows_it() {
    let source = |n: &str, args: &str| format!("def put(out, a, b):\n    if out is None:\n        out.add(a)\n    return 1\n\ndef f(out, xs, k):\n    for x in xs:\n        if x.kind == {n} and x.name == k:\n            put(out, {args})\n    return len(xs) + 1\n");
    let report = Budget { values: true, ..Budget::default() };
    let said = |a: &str, b: &str| {
        let trees = [a, b].map(|s| sci_langs::read("a.py", s).expect("python"));
        let f = trees.each_ref().map(|t| t.functions().find(|f| t.name(*f) == "f").expect("f"));
        compare((&trees[0], f[0]), (&trees[1], f[1]), &report)
    };
    let plain = source("1", "x, k");
    assert!(matches!(said(&plain, &plain), Verdict::Equal { .. }), "{:?}", said(&plain, &plain));
    for other in [source("2", "x, k"), source("1", "k, x")] {
        assert!(!matches!(said(&plain, &other), Verdict::Equal { .. }), "{:?}", said(&plain, &other));
    }
}

/// Pairs of real repositories that were said equal and are not.
#[test]
fn what_was_wrongly_said_equal() {
    let pairs = [
        // The same function is asked something else.
        ("asked", "a.py",
         "def f(self, y):\n    z = y\n    scale = 1.0\n    for t in self.transforms:\n        z = t.inverse(z)\n        scale *= t.scale\n    return self.base.crps(z) * scale\n",
         "def f(self, y):\n    z = y\n    scale = 1.0\n    for t in self.transforms:\n        z = t.inverse(y)\n        scale *= t.scale\n    return self.base.crps(z) * scale\n"),
        ("asked for nothing", "a.go",
         "package p\nfunc (p *P) f(xs []byte, last bool) []byte {\n\tpos := 0\n\tfor pos < len(xs) {\n\t\tpos++\n\t}\n\tif last {\n\t\t_ = p.c.In(\"http\", pos, xs)\n\t\txs = xs[:0]\n\t}\n\treturn xs\n}\n",
         "package p\nfunc (p *P) f(xs []byte, last bool) []byte {\n\tpos := 0\n\tfor pos < len(xs) {\n\t\tpos++\n\t}\n\tif last {\n\t\t_ = p.c.In(\"socket\", pos, xs)\n\t\txs = xs[:0]\n\t}\n\treturn xs\n}\n"),
        ("a unit less", "a.js",
         "function f(mem) {\n  if (typeof mem === 'number') return mem;\n  const units = { Ki: 1024, Mi: 1024 ** 2, Gi: 1024 ** 3, Ti: 1024 ** 4 };\n  for (const [suffix, by] of Object.entries(units)) {\n    if (mem.endsWith(suffix)) return parseInt(mem) * by;\n  }\n  return parseInt(mem);\n}\n",
         "function f(mem) {\n  if (typeof mem === 'number') return mem;\n  const units = { Ki: 1024, Mi: 1024 ** 2, Gi: 1024 ** 3 };\n  for (const [suffix, by] of Object.entries(units)) {\n    if (mem.endsWith(suffix)) return parseInt(mem) * by;\n  }\n  return parseInt(mem);\n}\n"),
        ("the end of a range", "a.rs",
         "fn f(loc: &Loc, line: u32, column: u32) -> bool {\n    (loc.begin().unwrap_or(0)..=loc.end().unwrap_or(0)).contains(&line) && (loc.from().unwrap_or(0)..loc.to().unwrap_or(0)).contains(&column)\n}\n",
         "fn f(loc: &Loc, line: u32, column: u32) -> bool {\n    (loc.begin().unwrap_or(0)..=loc.end().unwrap_or(0)).contains(&line) && (loc.from().unwrap_or(0)..=loc.to().unwrap_or(0)).contains(&column)\n}\n"),
        ("the end of a range, as it was found", "a.rs",
         "fn f<L: Locational>(loc: &L, pos: Position) -> bool {\n    (loc.ln_begin().unwrap_or(0)..=loc.ln_end().unwrap_or(0)).contains(&(pos.line + 1))\n        && (loc.col_begin().unwrap_or(0)..loc.col_end().unwrap_or(0)).contains(&pos.character)\n}\n",
         "fn f<L: Locational>(loc: &L, pos: Position) -> bool {\n    (loc.ln_begin().unwrap_or(0)..=loc.ln_end().unwrap_or(0)).contains(&(pos.line + 1))\n        && (loc.col_begin().unwrap_or(0)..=loc.col_end().unwrap_or(0)).contains(&pos.character)\n}\n"),
        ("through a pointer", "a.c",
         "void f(struct q *q, const int8_t *mat, const uint8_t *query, int qlen, int slen, int p, int m) {\n    int a;\n    int8_t *t = (int8_t*)q->qp;\n    for (a = 0; a < m; ++a) {\n        int i, k, nlen = slen * p;\n        const int8_t *ma = mat + a * m;\n        for (i = 0; i < slen; ++i)\n            for (k = i; k < nlen; k += slen)\n                *t++ = (k >= qlen? 0 : ma[query[k]]) + q->shift;\n    }\n}\n",
         "void f(struct q *q, const int8_t *mat, const uint8_t *query, int qlen, int slen, int p, int m) {\n    int a;\n    int16_t *t = (int16_t*)q->qp;\n    for (a = 0; a < m; ++a) {\n        int i, k, nlen = slen * p;\n        const int8_t *ma = mat + a * m;\n        for (i = 0; i < slen; ++i)\n            for (k = i; k < nlen; k += slen)\n                *t++ = (k >= qlen? 0 : ma[query[k]]);\n    }\n}\n"),
        ("m(k, j) = v", "a.cpp",
         "void f(M& out, M& rank, int rows, int cols) {\n    for (int k = 0; k < rows; k++) {\n        for (int j = 0; j < cols; j++) {\n            out(k, j) = pow(2, rank(k, j) * (-1));\n        }\n    }\n}\n",
         "void f(M& out, M& rank, int rows, int cols) {\n    for (int k = 0; k < rows; k++) {\n        for (int j = 0; j < cols; j++) {\n            out(k, j) = 2 * rank(k, j);\n        }\n    }\n}\n"),
        ("given to the caller", "a.cs",
         "class A { static bool F(Item a, out Item b) { b = a.Argument; if (a.Omitted) { return true; } return a.Size > 3; } }\n",
         "class A { static bool F(Item a, out Item b) { b = a.Other; if (a.Omitted) { return true; } return a.Size > 3; } }\n"),
        ("only failures", "a.py",
         "def pick(x):\n    if x.kind == 3:\n        raise TypeError()\n    raise ValueError()\n\ndef f(x, g):\n    a = x * 2 + 1\n    b = pick(x)\n    return a * g + b\n",
         "def pick(x):\n    if x.kind == 3:\n        raise TypeError()\n    raise ValueError()\n\ndef f(x, g):\n    a = x * 2 + 1\n    b = pick(x)\n    return a + b\n"),
        ("a part no world reaches", "a.py",
         "def f(path, urls, n):\n    text = open(path).read()\n    done = text\n    for old, new in urls.items():\n        done = done.replace(f'\"{old}\"', new)\n    if done != text:\n        open(path, 'w').write(done)\n        print(n)\n    return n + 1\n",
         "def f(path, urls, n):\n    text = open(path).read()\n    done = text\n    for old, new in urls.items():\n        done = done.replace(f'\"{old}\"', new)\n    if done != text:\n        open(path, 'w').write(done)\n    return n + 1\n"),
        ("spaces around", "a.py",
         "def f(val):\n    val = val.lower()\n    if val in ('y', 'yes', 't'):\n        return True\n    if val in ('n', 'no', 'f'):\n        return False\n    raise ValueError(val)\n",
         "def f(val):\n    val = val.strip().lower()\n    if val in ('y', 'yes', 't'):\n        return True\n    if val in ('n', 'no', 'f'):\n        return False\n    raise ValueError(val)\n"),
        ("what is said to the user", "a.go",
         "package p\nfunc (t *T) f(w W, r *R) {\n\tuser := context.User(r.Context())\n\tif user == nil {\n\t\thandle(w, r, \"none\", t.IndexView, views.Data{})\n\t\treturn\n\t}\n\tvar form F\n\tif err := parse(r, &form); err != nil {\n\t\thandle(w, r, \"parsing\", t.IndexView, views.Data{})\n\t\treturn\n\t}\n}\n",
         "package p\nfunc (t *T) f(w W, r *R) {\n\tuser := context.User(r.Context())\n\tif user == nil {\n\t\thandle(w, r, \"none\", t.SettingView, views.Data{})\n\t\treturn\n\t}\n\tvar form F\n\tif err := parse(r, &form); err != nil {\n\t\thandle(w, r, \"parsing\", t.LoginView, views.Data{})\n\t\treturn\n\t}\n}\n"),
    ];
    let mut wrong = Vec::new();
    for (what, file, a, b) in pairs {
        let trees = [a, b].map(|s| sci_langs::read(file, s).expect("known language"));
        let f = trees.each_ref().map(|t| t.functions().last().expect("a function"));
        let said = |x: usize, y: usize| compare((&trees[x], f[x]), (&trees[y], f[y]), &Budget::default());
        if let v @ Verdict::Equal { .. } = said(0, 1) {
            wrong.push(format!("{what}: {v:?}"));
        }
        // The rules that tell them apart do not reject the same text.
        if !matches!(said(0, 0), Verdict::Equal { .. } | Verdict::Same) {
            wrong.push(format!("{what}, against itself: {:?}", said(0, 0)));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn what_nobody_would_have_seen_is_not_equal() {
    let cases = [
        // No input had spaces around it, or they went unseen.
        ("a.py",
         "def f(val):\n    val = val.lower()\n    if val in ('y', 'yes', 'on'):\n        return True\n    if val in ('n', 'no', 'off'):\n        return False\n    raise ValueError(f'no truth in {val}')\n",
         "def f(val):\n    val = val.strip().lower()\n    if val in ('y', 'yes', 'on'):\n        return True\n    if val in ('n', 'no', 'off'):\n        return False\n    raise ValueError(f'no truth in {val}')\n"),
        // The items of the loop are the items of the list.
        ("a.cpp",
         "Ring f(const std::vector<double>& d) {\n  auto ds = d;\n  if (!this->isClockwise()) {\n    for (auto&& v : ds) {\n      v *= -1.0;\n    }\n  }\n  return this->parallel(ds);\n}\n",
         "Ring f(const std::vector<double>& d) {\n  auto ds = d;\n  if (this->isClockwise()) {\n    for (auto&& v : ds) {\n      v *= -1.0;\n    }\n  }\n  return this->parallel(ds);\n}\n"),
        ("a.php",
         "<?php\nfunction f($xs, $n) {\n    foreach ($xs as &$x) {\n        $x = $x + $n;\n    }\n    return $xs;\n}\n",
         "<?php\nfunction f($xs, $n) {\n    foreach ($xs as &$x) {\n        $x = $x - $n;\n    }\n    return $xs;\n}\n"),
        // The function called was only run on what is not a list.
        ("a.ts",
         "const same = (a: any, b: any): boolean => {\n  if (a === b) {\n    return true;\n  }\n  if (a && b && typeof a === \"object\" && typeof b === \"object\") {\n    if (a.length !== b.length) {\n      return false;\n    }\n    for (let i = 0; i < a.length; i++) {\n      if (!same(a[i], b[i])) {\n        return false;\n      }\n    }\n    return true;\n  }\n  return false;\n};\n",
         ""),
        // One statement more.
        ("a.c",
         "int f(int a, int b, int yes, int no) {\n    no |= (a < HIGH) & ~yes;\n    no |= (b < LOW) & ~yes;\n    return yes;\n}\n",
         "int f(int a, int b, int yes, int no) {\n    no |= (a < HIGH);\n    no |= (b < LOW) & ~yes;\n    return yes;\n}\n"),
        // Waited for or not.
        ("a.js",
         "async function f(a, b) {\n  const x = await load(a);\n  if (x > b) return x;\n  return b;\n}\n",
         "function f(a, b) {\n  const x = load(a);\n  if (x > b) return x;\n  return b;\n}\n"),
        // In a type or not.
        ("a.rs",
         "fn f(s: &str, n: usize) -> Option<usize> {\n    if n > 3 {\n        return None;\n    }\n    Some(n * 2)\n}\n",
         "fn f(s: &str, n: usize) -> usize {\n    if n > 3 {\n        return None;\n    }\n    n * 2\n}\n"),
        ("a.rs",
         "fn f(s: Words, n: usize) -> OsString {\n    let mut t = s.join(n);\n    if n > 3 {\n        t.push(n);\n    }\n    t.into()\n}\n",
         "fn f(s: Words, n: usize) -> Arg {\n    let mut t = s.join(n);\n    if n > 3 {\n        t.push(n);\n    }\n    Ok(t)\n}\n"),
    ];
    for (file, a, b) in cases.iter().filter(|c| !c.2.is_empty()) {
        let v = verdict((file, a), (file, b));
        assert!(!matches!(v, Verdict::Equal { .. } | Verdict::Same), "{b} {v:?}");
    }
    // A helper of the file that only one of the two calls, never run to its end.
    let helper = cases.iter().find(|c| c.0 == "a.ts").expect("a helper").1;
    let of = |test: &str| format!("{helper}function f(a: any[], b: any[]): boolean {{\n  for (let i = 0; i < a.length; i++) {{\n    if ({test}) {{\n      return false;\n    }}\n  }}\n  return true;\n}}\n");
    let trees = ["!same(a[i], b[i])", "a[i] !== b[i]"].map(|t| sci_langs::read("a.ts", &of(t)).expect("typescript"));
    let last = trees.each_ref().map(|t| t.functions().find(|f| t.name(*f) == "f").expect("a function"));
    let v = compare((&trees[0], last[0]), (&trees[1], last[1]), &Budget::default());
    assert!(!matches!(v, Verdict::Equal { .. } | Verdict::Same), "{v:?}");
}

#[test]
fn what_would_have_been_seen_is_equal() {
    let cases = [
        ("a.py",
         "def f(rows, n):\n    out = []\n    for row in rows:\n        if row > n:\n            out.append(row * 2)\n    return out\n",
         "def f(rows, n):\n    return [row * 2 for row in rows if row > n]\n"),
        ("a.rs",
         "fn f(i: usize) -> usize {\n    let mut k = i * 3;\n    if i > 0 {\n        k += 1;\n    }\n    k % 7\n}\n",
         "fn f(i: usize) -> usize {\n    let mut k = i * 3;\n    if i != 0 {\n        k += 1;\n    }\n    k % 7\n}\n"),
    ];
    for (file, a, b) in cases {
        let v = verdict((file, a), (file, b));
        assert!(matches!(v, Verdict::Equal { .. }), "{b} {v:?}");
    }
    let read = |text: &str| format!("package a\n\nfunc f(v int, w int) (int, error) {{\n\tif v > w {{\n\t\treturn 0, fmt.Errorf(\"{text}: %d\", v)\n\t}}\n\treturn v*2 + w, nil\n}}\n");
    let v = verdict(("a.go", &read("too big")), ("a.go", &read("over the limit")));
    assert!(matches!(&v, Verdict::Equal { assuming, .. } if assuming.join("").contains("text of an error")), "{v:?}");
    let sum = |ty: &str| format!("{ty} f({ty} a, {ty} b) {{\n    if (a > b) return a - b;\n    return a + b;\n}}\n");
    let v = verdict(("a.c", &sum("uint64_t")), ("a.c", &sum("int")));
    let Verdict::Equal { assuming, .. } = &v else { panic!("{v:?}") };
    assert_eq!(assuming.join(""), "every number fits in the types of both");
}

#[test]
fn what_a_class_holds_keeps_its_name() {
    let php = "<?php\nfunction f($a) {\n    note($a);\n    $f = new class {\n        public function read(int $n) {\n            return $n + 1;\n        }\n    };\n    return $f;\n}\n";
    let of = |b: &str| verdict(("a.php", php), ("a.php", b));
    assert!(matches!(of(&php.replace("$n", "$m")), Verdict::Same | Verdict::Equal { .. }));
    let v = of(&php.replace("read", "__invoke"));
    assert!(!matches!(v, Verdict::Same | Verdict::Equal { .. }), "{v:?}");
}

#[test]
fn a_cast_that_one_side_makes_is_said() {
    let c = |cast: &str| format!("int f(long *out, int n) {{ int i; for (i = 0; i < n; i++) {{ out[i] = {cast}(n * i); }} return i; }}");
    let cs = |a: &str, b: &str| format!("class A {{ long F(long n, long m) {{ if (n > m) {{ return {a}(n * 2); }} else {{ return {b}(m * 3); }} }} }}");
    for (file, a, b, fits) in [
        ("a.c", c(""), c("(short) "), true),
        ("a.c", c("(short) "), c("(short) "), false),
        ("a.cs", cs("", "(int)"), cs("(int)", ""), true),
    ] {
        let v = verdict((file, &a), (file, &b));
        assert!(matches!(&v, Verdict::Equal { assuming, .. } if assuming.iter().any(|a| a.contains("number fits")) == fits) || !fits && matches!(v, Verdict::Same), "{b} {v:?}");
    }
}

#[test]
fn what_the_worlds_do_not_show_is_undecided() {
    let c = |ty: &str| format!("int f({ty} *out, const char *s, int n) {{ int i; for (i = 0; i < n; i++) {{ out[i] = s[i]; }} out[i] = 0; return i; }}");
    let slot = |of: &str| format!("struct e *f(struct t *t, int i) {{ if (i < 0 || i >= t->n) return 0; return {of}t->tab[i]; }}");
    let copy = |of: &str| format!("int f(std::vector<int>& o, std::vector<int>& v, int n) {{ v = {of}; if (n > 3) return n * 2; return o.size() + n; }}");
    let go = |ty: &str| format!("package p\nfunc f(b []byte, n int) (int, error) {{\n\tx := {ty}{{}}\n\tif err := json.Unmarshal(b, &x); err != nil {{\n\t\treturn 0, err\n\t}}\n\tif n > 2 {{\n\t\treturn x.Size + n, nil\n\t}}\n\treturn x.Size, nil\n}}\n");
    let php = |a: &str, b: &str, how: &str| format!("<?php class A {{ public function __construct({how}int ${a}, {how}int ${b}) {{ if (${a} > ${b}) {{ throw new E('x'); }} $this->c = ${a} + ${b}; }} }}");
    let ts = |a: &str, how: &str| format!("class A {{ constructor({how}{a}: number, n: number) {{ if ({a} > n) {{ throw new E('x'); }} this.c = {a} + n; }} }}");
    let cases = [
        // How wide a slot is.
        ("a.c", c("uint16_t"), c("wchar_t")),
        ("a.c", c("uint16_t"), c("uint32_t")),
        // A value and where it is.
        ("a.c", slot(""), slot("&")),
        // A move empties what it takes.
        ("a.cpp", copy("o"), copy("std::move(o)")),
        // What is decoded depends on the type it is put in.
        ("a.go", go("Alpha"), go("Beta")),
        // Properties of the class, whose names others read.
        ("a.php", php("a", "b", "private "), php("x", "y", "private ")),
        ("a.php", php("a", "b", "public "), php("b", "a", "public ")),
        ("a.php", php("a", "b", ""), php("a", "b", "public ")),
        ("a.ts", ts("a", "public "), ts("b", "public ")),
    ];
    for (file, a, b) in &cases {
        for options in [0, 2] {
            let trees = [a, b].map(|source| sci_langs::read(file, source).expect("known language"));
            let f = trees.each_ref().map(|t| t.functions().next().expect("a function"));
            let v = compare((&trees[0], f[0]), (&trees[1], f[1]), &Budget { values: true, options, ..Budget::default() });
            assert!(!matches!(v, Verdict::Equal { .. } | Verdict::Same | Verdict::Mergeable { .. }), "{b} {v:?}");
        }
    }
    // The names of what no class holds stay free.
    for (file, a, b) in [("a.php", php("a", "b", ""), php("x", "y", "")), ("a.ts", ts("a", ""), ts("b", ""))] {
        let v = verdict((file, &a), (file, &b));
        assert!(matches!(v, Verdict::Equal { .. }), "{b} {v:?}");
    }
}

/// Without a branch all of it is run, and it always ends one way: a value seen to matter is a
/// parameter. With a branch, one way to end means that little was looked at.
#[test]
fn code_without_a_branch_is_shown_by_its_calls() {
    let add = |kind: &str, last: &str| format!("void add(Item *item, Tree *tree) {{\n  item->setData(0, {kind});\n  tree->addChild(item);\n  tree->select(item);\n  {last}\n}}\n");
    let of = |x: &str, y: &str| {
        let trees = [x, y].map(|s| sci_langs::read("a.cpp", s).expect("known language"));
        let f = trees.each_ref().map(|t| t.functions().next().expect("a function"));
        compare((&trees[0], f[0]), (&trees[1], f[1]), &Budget { values: true, options: 2, ..Budget::default() })
    };
    let v = of(&add("1", "tree->save();"), &add("2", "tree->save();"));
    assert!(matches!(v, Verdict::Mergeable { .. }), "{v:?}");
    for other in ["", "tree->save(); tree->save();", "tree->save(); return; tree->clear();"] {
        let v = of(&add("1", "tree->save();"), &add("2", other));
        assert!(!matches!(v, Verdict::Mergeable { .. } | Verdict::Equal { .. }), "{other}: {v:?}");
    }
    let v = of(&add("1", "a(); b();"), &add("2", "b(); a();"));
    assert!(!matches!(&v, Verdict::Equal { .. }) && !matches!(&v, Verdict::Mergeable { parameters, .. } if parameters.len() < 3), "{v:?}");
    let rare = "if (item == 0 && tree != 0 && item->size() == 123456789) tree->save();";
    let v = of(&add("1", rare), &add("2", rare));
    assert!(!matches!(&v, Verdict::Mergeable { coverage, .. } if coverage.outcomes < 2), "{v:?}");
}

/// What one side checks and the other does not is said, even when no world made it fail.
#[test]
fn a_check_of_one_side_alone_is_said() {
    let rust = |check: &str| format!("fn f(x: &T, i: usize) -> usize {{\n    {check}(x.holds(i));\n    x.at(i) + 1\n}}\n");
    let said = |a: &str, b: &str| verdict(("a.rs", &rust(a)), ("b.rs", &rust(b)));
    let granted = |v: &Verdict| matches!(v, Verdict::Equal { assuming, .. } if assuming.iter().any(|a| a.contains("release build")));
    for (a, b) in [("assert!", "debug_assert!"), ("debug_assert!", "assert!")] {
        let v = said(a, b);
        assert!(granted(&v) || matches!(v, Verdict::Different { .. }), "{a} {b} {v:?}");
    }
    let v = said("assert!", "assert!");
    assert!(!granted(&v), "{v:?}");
}

/// A variable given by reference shows what is written in it.
#[test]
fn a_parameter_given_back_is_said() {
    let cs = |by: &str| format!("class A {{ static int F({by}int x, int y) {{ if (y > 3) {{ x = x + y; }} return x * 2; }} }}");
    let v = verdict(("a.cs", &cs("")), ("b.cs", &cs("ref ")));
    assert!(matches!(&v, Verdict::Equal { assuming, .. } if assuming.join("").contains("by reference")) || !matches!(v, Verdict::Equal { .. }), "{v:?}");
    let v = verdict(("a.cs", &cs("ref ")), ("b.cs", &cs("ref ")));
    assert!(!format!("{v:?}").contains("by reference"), "{v:?}");
}

#[test]
fn swift_is_run_as_it_is_written() {
    let v = |a: &str, b: &str| verdict(("a.swift", a), ("b.swift", b));
    let within = |body: &str| format!("final class Shelf {{\n    var items: [String] = []\n    var limit = 3\n    func add(_ item: String?, more: Item?) -> Int {{\n{body}\n    }}\n}}\n");
    let equal = [
        // One writes `self.`, the other does not; one unwraps with `guard`.
        (
            within("        guard let item = item, !item.isEmpty else { return -1 }\n        if self.items.count >= self.limit { self.items.removeAll() }\n        self.items.append(item)\n        return self.items.count"),
            within("        if let item, item.isEmpty == false {\n            if items.count >= limit { items.removeAll() }\n            items.append(item)\n            return items.count\n        }\n        return -1"),
        ),
        (
            within("        return (more?.size.width ?? limit) * 2 + 1"),
            within("        guard let more else { return limit * 2 + 1 }\n        return more.size.width * 2 + 1"),
        ),
        (
            "func f(_ xs: [Int], by n: Int) -> [Int] {\n    var out: [Int] = []\n    for x in xs where x > n { out.append(x * 2) }\n    return out\n}\n".to_owned(),
            "func f(_ xs: [Int], by n: Int) -> [Int] {\n    xs.filter { $0 > n }.map { $0 * 2 }\n}\n".to_owned(),
        ),
        (
            "func f(_ s: Step, n: Int) -> Int {\n    switch s {\n    case .wait(let t) where t > n: return t + 1\n    case .wait: return n\n    case .stop: return 0\n    }\n}\n".to_owned(),
            "func f(_ s: Step, n: Int) -> Int {\n    switch s {\n    case let .wait(time) where time > n:\n        return time + 1\n    case .wait:\n        return n\n    case .stop:\n        return 0\n    }\n}\n".to_owned(),
        ),
    ];
    let mut wrong = Vec::new();
    for (a, b) in &equal {
        let v = v(a, b);
        if !matches!(v, Verdict::Same | Verdict::Equal { .. }) {
            wrong.push(format!("{b}\n{v:?}"));
        }
    }
    let other = [
        // The words of the arguments are part of the name.
        ("func f(_ a: Int, _ b: Int) -> Int {\n    let n = a * 2\n    return make(width: n, height: b)\n}\n", "func f(_ a: Int, _ b: Int) -> Int {\n    let n = a * 2\n    return make(width: n, depth: b)\n}\n"),
        // The copy of a list is another list.
        (
            "func f(_ xs: [Int]) -> [Int] {\n    var out = xs\n    var kept = out\n    out.append(1)\n    kept.append(2)\n    return out\n}\n",
            "func f(_ xs: [Int]) -> [Int] {\n    var out = xs\n    var kept = out\n    out.append(1)\n    kept.append(2)\n    return kept\n}\n",
        ),
        ("func f(_ a: Item?, n: Int) -> Int {\n    return a?.size ?? n\n}\n", "func f(_ a: Item?, n: Int) -> Int {\n    return a!.size\n}\n"),
        (
            "func f(_ r: Answer) -> Int {\n    if case .ok(let n) = r { return n }\n    return 0\n}\n",
            "func f(_ r: Answer) -> Int {\n    if case .failed(let n) = r { return n }\n    return 0\n}\n",
        ),
        // The braces gather what stands alone in them.
        (
            "func f(_ n: Int) {\n    validate {\n        \"abc|\"\n        $0.inputs[0].throttle(n)\n        \"abc|\"\n    }\n}\n",
            "func f(_ n: Int) {\n    validate {\n        \"-a-b-c-|\"\n        $0.inputs[0].throttle(n)\n        \"-a-b-c-|\"\n    }\n}\n",
        ),
    ];
    for (a, b) in other {
        let v = v(a, b);
        if matches!(v, Verdict::Same | Verdict::Equal { .. }) {
            wrong.push(format!("not the same: {b}\n{v:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// `users.stream()…findFirst().orElse(null)` is the loop that returns the first one.
#[test]
fn an_optional_is_its_value_or_null() {
    let java = |body: &str| format!("class A {{ User f(Order order, List<User> users) {{ {body} }} }}");
    let stream = java("return users.stream().filter(u -> u.id.equals(order.userId)).findFirst().orElse(null);");
    let turns = java("for (User u : users) { if (u.id.equals(order.userId)) { return u; } } return null;");
    let v = verdict(("A.java", &stream), ("B.java", &turns));
    assert!(!matches!(v, Verdict::Different { .. }), "{v:?}");
}

/// What `load` gives is a list because the variable says so, not a text that contains another.
#[test]
fn the_written_type_of_a_variable_is_believed() {
    let java = |set: &str, name: &str| {
        format!("class A {{ void f(List<String> rows) {{ List<String> known = load(); {set} for (String each : rows) {{ if (!{name}.contains(each)) {{ show(each); }} }} }} }}")
    };
    let v = verdict(("A.java", &java("", "known")), ("B.java", &java("Set<String> s = new HashSet<>(known);", "s")));
    assert!(!matches!(v, Verdict::Different { .. }), "{v:?}");
    let kotlin = |set: &str, name: &str| format!("fun f(rows: List<String>) {{ val known: List<String> = load()\n {set}\n for (each in rows) {{ if (each !in {name}) show(each) }} }}");
    let v = verdict(("a.kt", &kotlin("", "known")), ("b.kt", &kotlin("val s = known.toHashSet()", "s")));
    assert!(!matches!(v, Verdict::Different { .. }), "{v:?}");
}

/// A changed global is said with both values, or with neither when a value
/// cannot be written: never as one value and another value.
#[test]
fn a_changed_global_says_both_values_or_neither() {
    let a = "let out = 0;\nfunction f(x) { const a = 1; const b = 2; const c = 3; const d = 4; const e = 5; out = 3; return x; }\n";
    let b = "let out = 0;\nfunction g(x) { out = 4; return x; }\n";
    let v = verdict(("a.js", a), ("b.js", b));
    assert!(matches!(&v, Verdict::Different { left, right, .. } if left == "leaves 3 in out" && right == "leaves 4 in out"), "{v:?}");
    let draft = "let rendered = null;\nfunction place(block, next) {\n  if (block == null) return true;\n  const placed = block.children.some((c) => c === next);\n  if (placed) return true;\n  rendered = next;\n  return false;\n}\n";
    let kept = "let rendered = null;\nfunction place(block, next) {\n  if (block == null) return true;\n  const placed = block.children.some((c) => c === next);\n  if (placed) return true;\n  return false;\n}\n";
    let v = verdict(("a.js", draft), ("b.js", kept));
    assert!(matches!(&v, Verdict::Different { left, right, .. } if left == "changes `rendered`" && right == "changes `rendered`"), "{v:?}");
}

/// A function that calls itself and its copy that calls itself under its own
/// name are the same: the recursive call is no difference and no parameter.
#[test]
fn a_recursive_call_by_its_own_name_is_the_same() {
    let draft = "func checkGone(_ e: Error) -> Bool {\n    switch e {\n    case .partial(let kids):\n        return kids.contains { checkGone($0) }\n    default:\n        return true\n    }\n}\n";
    let kept = "enum ZonePolicy {\n    static func isZoneMissing(_ error: Error) -> Bool {\n        switch error {\n        case .partial(let children):\n            return children.contains { isZoneMissing($0) }\n        default:\n            return true\n        }\n    }\n}\n";
    let v = verdict(("a.swift", draft), ("b.swift", kept));
    assert!(matches!(v, Verdict::Equal { .. } | Verdict::Same), "{v:?}");
    // Without the recursive call in both, they do differ.
    let other = kept.replace("children.contains { isZoneMissing($0) }", "!children.isEmpty");
    let v = verdict(("a.swift", draft), ("b.swift", &other));
    assert!(!matches!(v, Verdict::Equal { .. } | Verdict::Same), "{v:?}");
}

/// A parameter like a path is given paths with a leading `..` among the
/// situations tried: there the two normalisations differ.
#[test]
fn a_path_parameter_is_given_leading_dot_dot() {
    let kept = "using System;\nusing System.Collections.Generic;\n\npublic static class PathFix\n{\n    public static string NormalizeLexically(string path)\n    {\n        var parts = new List<string>();\n        foreach (var segment in path.Split('/', StringSplitOptions.RemoveEmptyEntries))\n        {\n            if (segment == \".\") { continue; }\n            if (segment == \"..\")\n            {\n                if (parts.Count > 0 && parts[^1] != \"..\") { parts.RemoveAt(parts.Count - 1); }\n                else { parts.Add(segment); }\n                continue;\n            }\n            parts.Add(segment);\n        }\n        return string.Join(\"/\", parts);\n    }\n}\n";
    let draft = kept.replace("NormalizeLexically", "Normalize").replace(" && parts[^1] != \"..\"", "");
    let trees = [draft.as_str(), kept].map(|source| sci_langs::read("a.cs", source).expect("known language"));
    let f = trees.each_ref().map(|t| t.functions().next().expect("a function"));
    let budget = Budget { worlds: 2_000, total: 100_000_000, ..Budget::default() };
    let alike = sci_run::alike((&trees[0], f[0]), (&trees[1], f[1]), &budget, 10_000);
    assert!(alike.differ > 0, "{alike:?}");
    let (input, left, right, _) = alike.example.expect("one differing world");
    assert!(input.contains("../../foo") && left != right, "{input}: {left} / {right}");
}

/// `+=` on a `val` changes the list, on a `var` it makes another one.
#[test]
fn a_collection_of_kotlin_grows() {
    let f = |start: &str, add: &str| format!("fun f(rows: List<String>): Any {{ {start}\n for (row in rows) {{ {add} }}\n return out }}");
    let equal = |a: &str, b: &str| {
        let v = verdict(("a.kt", a), ("b.kt", b));
        assert!(matches!(v, Verdict::Equal { .. }), "{a}\n{b}\n{v:?}");
    };
    equal(&f("val out = mutableListOf<String>()", "out += row"), &f("var out = listOf<String>()", "out += row"));
    equal(&f("val out = mutableListOf<String>()", "out += row"), &f("val out = mutableListOf<String>()", "out.add(row)"));
    equal(&f("val out = mutableMapOf<String, Int>()", "out += row to row.length"), &f("var out = mapOf<String, Int>()", "out = out + (row to row.length)"));
    let kept = |held: &str| f(&format!("{held}\n val first = out"), "out += row").replace("return out", "return first");
    let v = verdict(("a.kt", &kept("val out = mutableListOf<String>()")), ("b.kt", &kept("var out = listOf<String>()")));
    assert!(matches!(v, Verdict::Different { .. }), "{v:?}");
}

/// A set keeps no order in Python: what it gives may stand for what keeps
/// one, never the other way round, and sorted is sorted on both sides.
#[test]
fn a_set_order_is_no_order_kept() {
    let draft = "def f(items):\n    return list(set(items))\n";
    let kept = "def g(items):\n    seen = []\n    for it in items:\n        if it not in seen:\n            seen.append(it)\n    return seen\n";
    let budget = Budget { values: true, ..Budget::default() };
    let trees = [draft, kept].map(|source| sci_langs::read("a.py", source).expect("known language"));
    let f = trees.each_ref().map(|t| t.functions().next().expect("a function"));
    let v = compare((&trees[0], f[0]), (&trees[1], f[1]), &budget);
    assert!(matches!(&v, Verdict::Equal { assuming, .. } if assuming.iter().any(|s| s == "the order of the results does not matter")), "{v:?}");
    let alike = sci_run::alike((&trees[1], f[1]), (&trees[0], f[0]), &budget, 10_000);
    assert!(alike.differ > 0 && alike.lonely == 0, "{alike:?}");
    let sorted = "def g(items):\n    seen = []\n    for it in items:\n        if it not in seen:\n            seen.append(it)\n    return sorted(seen)\n";
    let trees = ["def f(items):\n    return sorted(set(items))\n", sorted].map(|source| sci_langs::read("a.py", source).expect("known language"));
    let f = trees.each_ref().map(|t| t.functions().next().expect("a function"));
    let v = compare((&trees[0], f[0]), (&trees[1], f[1]), &budget);
    assert!(matches!(&v, Verdict::Equal { assuming, .. } if assuming.is_empty()), "{v:?}");
}

/// A call lands on the definition its receiver or argument types name:
/// another receiver is another method, another argument another overload.
/// The same types stay the same call, and a name with one definition is
/// that one whatever the types around it are.
#[test]
fn a_call_lands_on_the_definition_its_types_name() {
    let cpp = "struct Base { virtual ~Base() {} virtual int val(int x) { return x + 1; } };\nstruct D1 : Base { int val(int x) override { return x + 100; } };\nstruct D2 : Base { int val(int x) override { return x + 200; } };\nint viaD1(D1& d, int x) { return d.val(x); }\nint viaD2(D2& d, int x) { return d.val(x); }\nint viaBase(Base& b, int x) { return b.val(x); }\nint againD1(D1& d, int x) { return d.val(x); }\n";
    let tree = sci_langs::read("a.cpp", cpp).expect("c++");
    let of = |name: &str| (&tree, tree.functions().find(|f| tree.name(*f) == name).expect(name));
    let said = |x: &str, y: &str| compare(of(x), of(y), &Budget::default());
    assert!(matches!(said("viaD1", "viaD2"), Verdict::Different { .. }), "{:?}", said("viaD1", "viaD2"));
    assert!(!matches!(said("viaD1", "viaBase"), Verdict::Equal { .. } | Verdict::Same | Verdict::Mergeable { .. }), "{:?}", said("viaD1", "viaBase"));
    assert!(matches!(said("viaD1", "againD1"), Verdict::Equal { .. } | Verdict::Same), "{:?}", said("viaD1", "againD1"));

    let cpp = "int ov(int x) { return x + 1; }\ndouble ov(double x) { return x + 1000.0; }\nint overInt(int x) { return ov(x); }\ndouble overDouble(double x) { return ov(x); }\nint overInt2(int x) { return ov(x); }\nint one(int x) { return x + 1; }\nstruct D1 {};\nstruct D2 {};\nint useOneD1(D1& d, int x) { return one(x); }\nint useOneD2(D2& d, int x) { return one(x); }\n";
    let tree = sci_langs::read("a.cpp", cpp).expect("c++");
    let of = |name: &str| (&tree, tree.functions().find(|f| tree.name(*f) == name).expect(name));
    let said = |x: &str, y: &str| compare(of(x), of(y), &Budget::default());
    assert!(matches!(said("overInt", "overDouble"), Verdict::Different { .. }), "{:?}", said("overInt", "overDouble"));
    assert!(matches!(said("overInt", "overInt2"), Verdict::Equal { .. } | Verdict::Same), "{:?}", said("overInt", "overInt2"));
    // One definition only: the types around the call may differ.
    assert!(matches!(said("useOneD1", "useOneD2"), Verdict::Equal { .. } | Verdict::Same), "{:?}", said("useOneD1", "useOneD2"));

    let cs = "public class A {\n    public int Ov(int x) { return x + 1; }\n    public double Ov(double x) { return x + 1000.0; }\n    public int ViaInt(int x) { return Ov(x); }\n    public double ViaDouble(double x) { return Ov(x); }\n    public int ViaInt2(int x) { return Ov(x); }\n}\n";
    let tree = sci_langs::read("A.cs", cs).expect("c#");
    let of = |name: &str| (&tree, tree.functions().find(|f| tree.name(*f) == name).expect(name));
    let said = |x: &str, y: &str| compare(of(x), of(y), &Budget::default());
    assert!(matches!(said("ViaInt", "ViaDouble"), Verdict::Different { .. }), "{:?}", said("ViaInt", "ViaDouble"));
    assert!(matches!(said("ViaInt", "ViaInt2"), Verdict::Equal { .. } | Verdict::Same), "{:?}", said("ViaInt", "ViaInt2"));
}

/// `float` against `double`: where a division or a literal a `float`
/// cannot hold lets the rounding differ, the two are not the same.
#[test]
fn float_against_double_differs_where_rounding_counts() {
    let said = |a: &str, b: &str| verdict(("a.cpp", a), ("b.cpp", b));
    let divided = |ty: &str, lit: &str| format!("{ty} f({ty} x) {{ return x / {lit}; }}");
    let v = said(&divided("float", "3.0f"), &divided("double", "3.0"));
    assert!(!matches!(v, Verdict::Equal { .. } | Verdict::Same | Verdict::Mergeable { .. }), "{v:?}");
    let added = |ty: &str, lit: &str| format!("{ty} f({ty} x) {{ return x + {lit}; }}");
    let v = said(&added("float", "0.1f"), &added("double", "0.1"));
    assert!(!matches!(v, Verdict::Equal { .. } | Verdict::Same | Verdict::Mergeable { .. }), "{v:?}");
    // Exact in both: nothing here separates them.
    let doubled = |ty: &str, lit: &str| format!("{ty} f({ty} x) {{ return x * {lit}; }}");
    let v = said(&doubled("float", "2.0f"), &doubled("double", "2.0f"));
    assert!(matches!(v, Verdict::Equal { .. } | Verdict::Mergeable { .. }), "{v:?}");
}

/// Python sets refuse what cannot be held in them.
#[test]
fn a_set_refuses_what_it_cannot_hold() {
    let items = vec![Value::List(vec![Value::Int(1)]), Value::List(vec![Value::Int(1)])];
    let draft = "def f(items):\n    return list(set(items))\n";
    assert_eq!(answer("a.py", draft, &[Value::List(items.clone())]), Outcome::Raised("TypeError".into()));
    let kept = "def g(items):\n    seen = []\n    for it in items:\n        if it not in seen:\n            seen.append(it)\n    return seen\n";
    assert_eq!(answer("a.py", kept, &[Value::List(items)]), Outcome::Returned(Value::List(vec![Value::List(vec![Value::Int(1)])])));
}

/// A counter-example says the value, or another object: never a hash.
#[test]
fn a_counter_example_has_no_hash() {
    let a = "def f(o):\n    x = o.width * 2\n    y = o.height + 1\n    return (x - y) % 7\n";
    let c = "def g(shape):\n    return (shape.height * 2 - (shape.width + 1)) % 7\n";
    let v = python(a, c);
    let Verdict::Different { left, right, .. } = v else { panic!("{v:?}") };
    assert!(!left.contains('@') && !right.contains('@'), "{left} / {right}");
    // A plain value keeps its writing. Five differing values are more than
    // one merged function may take as parameters, so this differs outright.
    let v = python("def f(x):\n    return (1, 2, 3, 4, 5)\n", "def g(x):\n    return (6, 7, 8, 9, 10)\n");
    let Verdict::Different { left, right, .. } = v else { panic!("{v:?}") };
    assert_eq!((left.as_str(), right.as_str()), ("returns (1,2,3,4,5)", "returns (6,7,8,9,10)"));
}

/// `Count` read on a list of C# is its length.
#[test]
fn the_count_of_a_csharp_list_is_its_length() {
    let f = |body: &str| format!("using System.Collections.Generic;\npublic static class P {{ public static string N(List<string> rows) {{ {body} }} }}\n");
    let equal = verdict(("a.cs", &f("if (rows.Count > 1) { rows.RemoveAt(rows.Count - 1); } return string.Join(\"/\", rows);")), ("b.cs", &f("var n = rows.Count; if (n > 1) { rows.RemoveAt(n - 1); } return string.Join(\"/\", rows);")));
    assert!(matches!(equal, Verdict::Equal { .. } | Verdict::Same), "{equal:?}");
    let other = verdict(("a.cs", &f("return rows.Count > 1 ? \"a\" : \"b\";")), ("b.cs", &f("return rows.Count > 2 ? \"a\" : \"b\";")));
    assert!(!matches!(other, Verdict::Equal { .. } | Verdict::Same), "{other:?}");
}

/// A text built with capacity is a text: what grows it stays a text.
#[test]
fn a_text_built_with_capacity_is_a_text() {
    let push = |init: &str, step: &str| format!("fn f(s: &str) -> String {{\n    let mut r = {init};\n    for c in s.chars() {{\n        {step}\n    }}\n    r\n}}\n");
    let plain = push("String::new()", "r.push(c);");
    let same = |other: &str| {
        let v = verdict(("a.rs", &plain), ("b.rs", other));
        // So short that nothing may be claimed of it, but no difference either.
        assert!(matches!(v, Verdict::Equal { .. } | Verdict::Mergeable { .. } | Verdict::Hollow { .. }), "{other}: {v:?}");
    };
    same(&push("String::with_capacity(s.len())", "r.push(c);"));
    same(&push("String::from(\"\")", "r.push(c);"));
    same(&push("\"\".to_string()", "r.push(c);"));
    same(&push("String::new()", "r.insert(r.len(), c);"));
    same("fn f(s: &str) -> String {\n    let mut r = String::new();\n    r.extend(s.chars());\n    r\n}\n");
    same(&push("String::new()", "r.push_str(&c.to_string());"));
    // A list of the letters is another result, and is said.
    let list = "fn f(s: &str) -> Vec<String> {\n    let mut r = Vec::new();\n    for c in s.chars() {\n        r.push(c.to_string());\n    }\n    r\n}\n";
    assert!(matches!(verdict(("a.rs", &plain), ("b.rs", list)), Verdict::Different { .. }));
}

/// `strings.Builder` writes bytes and runes, not only strings.
#[test]
fn a_go_builder_writes_bytes_and_runes() {
    let string = "package a\n\nimport \"strings\"\n\nfunc f(s string) string {\n\tvar b strings.Builder\n\tfor _, c := range s {\n\t\tif c == '.' {\n\t\t\tb.WriteString(\"\\\\\")\n\t\t}\n\t\tb.WriteString(string(c))\n\t}\n\treturn b.String()\n}\n";
    let runes = string.replace("b.WriteString(\"\\\\\")", "b.WriteByte('\\\\')").replace("b.WriteString(string(c))", "b.WriteRune(c)");
    let v = verdict(("a.go", string), ("b.go", &runes));
    assert!(matches!(v, Verdict::Equal { .. } | Verdict::Mergeable { .. }), "{v:?}");
    let wrong = runes.replace("b.WriteByte('\\\\')", "b.WriteByte('y')");
    assert!(matches!(verdict(("a.go", string), ("b.go", &wrong)), Verdict::Different { .. }));
}

/// Go `net/url` escapes are run as they are written: a space is a `+` in a
/// query and `%20` in a path segment, so the two differ on it, readably.
#[test]
fn go_url_escapes_are_run_as_they_are_written() {
    let query = "package a\n\nimport \"net/url\"\n\nfunc f(s string) string {\n\treturn url.QueryEscape(s)\n}\n";
    let path = query.replace("QueryEscape", "PathEscape");
    assert_eq!(answer("a.go", query, &[Value::Str("a b".into())]), Outcome::Returned(Value::Str("a+b".into())));
    assert_eq!(answer("a.go", &path, &[Value::Str("a b".into())]), Outcome::Returned(Value::Str("a%20b".into())));
    let v = verdict(("a.go", query), ("b.go", &path));
    assert!(!matches!(v, Verdict::Equal { .. } | Verdict::Same), "{v:?}");
    // The same escape on both sides is no difference.
    assert!(matches!(verdict(("a.go", query), ("b.go", query)), Verdict::Equal { .. } | Verdict::Same | Verdict::Mergeable { .. } | Verdict::Hollow { .. }));
}

/// `append` on a Swift string grows the text, like `+=`.
#[test]
fn a_swift_string_append_grows_the_text() {
    let plus = "func f(_ s: String) -> String {\n    var r = \"\"\n    r += s\n    return r\n}\n";
    let append = "func f(_ s: String) -> String {\n    var r = \"\"\n    r.append(s)\n    return r\n}\n";
    let v = verdict(("a.swift", plus), ("b.swift", append));
    // So short that nothing is claimed of it, but no difference either.
    assert!(matches!(v, Verdict::Equal { .. } | Verdict::Mergeable { .. } | Verdict::Hollow { .. }), "{v:?}");
    let extra = "func f(_ s: String) -> String {\n    var r = \"\"\n    r.append(\"x\")\n    r.append(s)\n    return r\n}\n";
    assert!(matches!(verdict(("a.swift", plus), ("b.swift", extra)), Verdict::Different { .. }));
}

/// A format whose value has another type in each copy is no parameter, and
/// the sentence of one parameter is not said of it. The same type still is.
#[test]
fn a_format_with_another_type_is_no_parameter() {
    let f = |ty: &str, fmt: &str| format!("#include <stdio.h>\nint f(FILE *out, {ty} val) {{\n    if (!out) return -1;\n    fprintf(out, \"{fmt}\", val);\n    return 0;\n}}\n");
    let v = verdict(("a.c", &f("long long", "%lld")), ("b.c", &f("int", "%d")));
    let Verdict::Mergeable { parameters, .. } = &v else { panic!("{v:?}") };
    assert!(parameters.iter().any(|p| p.types && p.left == "long long" && p.right == "int"), "{parameters:?}");
    let v = verdict(("a.c", &f("long long", "%lld")), ("b.c", &f("long long", "%ld")));
    let Verdict::Mergeable { parameters, .. } = &v else { panic!("{v:?}") };
    assert!(parameters.iter().any(|p| !p.types && p.left == "\"%lld\"" && p.right == "\"%ld\""), "{parameters:?}");
}

/// In C a case is given with values of the types the parameters declare.
#[test]
fn a_case_in_c_is_of_the_parameter_types() {
    let v = verdict(("a.c", "int f(size_t n, char *s) { return n > 3; }\n"), ("b.c", "int g(size_t m, char *t) { return m % 2; }\n"));
    let Verdict::Different { input, .. } = &v else { panic!("{v:?}") };
    assert!(input.contains("n=") && !input.contains("n=\""), "{input}");
}

/// A local the world invented on the way is not among the inputs.
#[test]
fn a_case_does_not_list_a_local() {
    let trees = [("a.c", "int f(int n) { int m = ext(n); if (m > 3) return 1; return 0; }\n"), ("b.c", "int g(int n) { int m = ext(n); if (m > 5) return 1; return 0; }\n")].map(|(file, source)| sci_langs::read(file, source).expect("known language"));
    let f = trees.each_ref().map(|t| t.functions().next().expect("a function"));
    let alike = sci_run::alike((&trees[0], f[0]), (&trees[1], f[1]), &Budget::default(), 40);
    let (input, _, _, _) = alike.example.clone().expect("one differing world");
    assert!(input.contains("n=") && !input.contains("ext("), "{input}");
}

/// In C a stop is not called a panic.
#[test]
fn in_c_a_stop_is_not_a_panic() {
    let v = verdict(("a.c", "int f(int n) { return 1 / n; }\n"), ("b.c", "int g(int n) { if (n == 0) return 0; return 1 / n; }\n"));
    let Verdict::Different { left, right, .. } = &v else { panic!("{v:?}") };
    assert!(left.contains("stops the program") || right.contains("stops the program"), "{left} / {right}");
    assert!(!left.contains("panic") && !right.contains("panic"), "{left} / {right}");
}
