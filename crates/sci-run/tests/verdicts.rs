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
