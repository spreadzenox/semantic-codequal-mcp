//! Small projects, one duplicate each: what is written, and what is refused.
use sci_engine::Engine;
use std::collections::BTreeMap;

/// The files once everything that is proposed is applied, one family at a
/// time, or the reasons when nothing is.
fn fixed(files: &[(&str, &str)]) -> Result<BTreeMap<String, String>, String> {
    let dir = tempfile::tempdir().unwrap();
    for (path, source) in files {
        let at = dir.path().join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, source).unwrap();
    }
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    let mut why = Vec::new();
    for family in engine.copies(&state, &functions, true) {
        match sci_fix::propose(&engine, &state, &functions, &family) {
            Ok(fix) => {
                let mut out: BTreeMap<String, String> = files.iter().map(|(p, s)| ((*p).into(), (*s).into())).collect();
                for edit in &fix.edits {
                    out.entry(edit.path.clone()).or_default();
                }
                for (path, source) in &mut out {
                    *source = sci_fix::apply(source, fix.edits.iter().filter(|e| e.path == *path).collect()).unwrap();
                }
                println!("{}", fix.diff);
                return Ok(out);
            }
            Err(reason) => why.push(reason),
        }
    }
    println!("{why:?}");
    Err(why.join("; "))
}

/// Why what is proposed for these files is only shown when all is asked for.
fn doubts(files: &[(&str, &str)]) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    for (path, source) in files {
        std::fs::create_dir_all(dir.path().join(path).parent().unwrap()).unwrap();
        std::fs::write(dir.path().join(path), source).unwrap();
    }
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    let all = engine.copies(&state, &functions, true);
    all.iter().map(|f| sci_fix::propose(&engine, &state, &functions, f).map_or_else(|e| e, |fix| fix.doubt.unwrap_or_else(|| format!("none: {}", fix.diff)))).collect()
}

fn one(path: &str, source: &str) -> String {
    fixed(&[(path, source)]).unwrap_or_else(|why| panic!("{why}")).remove(path).unwrap()
}

const TOTAL: &str = "
    total = 0
    for item in items:
        if item.price > limit:
            total += item.price * item.count
    return round(total, 2)
";

/// A byte that is not UTF-8 would be lost by writing the file again.
#[test]
fn a_file_that_is_not_whole_text_is_not_written() {
    let source = format!("# caf~\ndef cost(items, limit):{TOTAL}\n\ndef _cost_again(items, limit):{}\n\ndef show(items):\n    return _cost_again(items, 3)\n", TOTAL.replace("total", "result"));
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.py"), source.bytes().map(|b| if b == b'~' { 0xe9 } else { b }).collect::<Vec<u8>>()).unwrap();
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    let why: Vec<String> = engine.copies(&state, &functions, true).iter().map(|f| sci_fix::propose(&engine, &state, &functions, f).err().unwrap()).collect();
    assert!(why.iter().any(|w| w.contains("not UTF-8")), "{why:?}");
}

#[test]
fn a_private_copy_goes_and_its_callers_follow() {
    let copy = TOTAL.replace("total", "result");
    let source = format!("def cost(items, limit):{TOTAL}\n\ndef _cost_again(items, limit):{copy}\n\ndef show(items):\n    return _cost_again(items, 3)\n");
    let new = one("a.py", &source);
    assert!(!new.contains("_cost_again"), "{new}");
    assert!(new.contains("return cost(items, 3)"), "{new}");
}

#[test]
fn a_copy_called_by_its_parameter_names_stays_as_a_call() {
    let kept = "\ndef chunk_values(xs, n):\n    out = []\n    for i in range(0, len(xs), n):\n        out.append(xs[i:i + n])\n    return out\n";
    let copy = "from a import chunk_values\n\ndef chunk_values_copy(items, count):\n    out = []\n    for i in range(0, len(items), count):\n        out.append(items[i:i + count])\n    return out\n\ndef use_copy():\n    return chunk_values_copy(items=[1, 2, 3], count=2)\n";
    let new = fixed(&[("a.py", kept), ("b.py", copy)]).unwrap();
    assert!(new["b.py"].contains("def chunk_values_copy(items, count):\n    return chunk_values(items, count)"), "{}", new["b.py"]);
    assert!(new["b.py"].contains("chunk_values_copy(items=[1, 2, 3], count=2)"), "{}", new["b.py"]);
    assert!(!new["b.py"].contains("as chunk_values_copy"), "{}", new["b.py"]);
    // With the names of the kept function, the alias itself is enough.
    let same = copy.replace("chunk_values_copy(items, count)", "chunk_values_copy(xs, n)").replace("len(items)", "len(xs)").replace("items[i:i + count]", "xs[i:i + n]").replace("range(0, len(xs), count)", "range(0, len(xs), n)").replace("chunk_values_copy(items=[1, 2, 3], count=2)", "chunk_values_copy(xs=[1, 2, 3], n=2)");
    let new = fixed(&[("a.py", kept), ("b.py", &same)]).unwrap();
    assert!(new["b.py"].contains("chunk_values as chunk_values_copy"), "{}", new["b.py"]);
    assert!(!new["b.py"].contains("def chunk_values_copy"), "{}", new["b.py"]);
}

#[test]
fn a_private_copy_called_by_name_takes_the_kept_names() {
    let kept = "\ndef chunk_values(xs, n):\n    out = []\n    for i in range(0, len(xs), n):\n        out.append(xs[i:i + n])\n    return out\n\ndef keep():\n    return chunk_values([4, 5], 1)\n\ndef keep_too():\n    return chunk_values([6], 1)\n";
    let copy = "def _chunk_values_copy(items, count):\n    out = []\n    for i in range(0, len(items), count):\n        out.append(items[i:i + count])\n    return out\n\ndef use_copy():\n    return _chunk_values_copy(items=[1, 2, 3], count=2)\n";
    let new = fixed(&[("a.py", kept), ("b.py", copy)]).unwrap();
    assert!(!new["b.py"].contains("_chunk_values_copy"), "{}", new["b.py"]);
    assert!(new["b.py"].contains("chunk_values(xs=[1, 2, 3], n=2)"), "{}", new["b.py"]);
}

#[test]
fn a_private_copy_with_more_callers_takes_the_kept_names() {
    let kept = "\ndef split_items(parts, size):\n    out = []\n    for i in range(0, len(parts), size):\n        out.append(parts[i:i + size])\n    return out\n\ndef keep():\n    return split_items([4, 5], 1)\n\ndef keep_too():\n    return split_items([6], 1)\n\ndef keep_more():\n    return split_items([7], 1)\n";
    let copy = "def _split_copy(items, n):\n    out = []\n    for i in range(0, len(items), n):\n        out.append(items[i:i + n])\n    return out\n\ndef first():\n    return _split_copy(items=[1, 2, 3], n=2)\n\ndef second():\n    return _split_copy(items=[9], n=1)\n";
    let new = fixed(&[("a.py", kept), ("b.py", copy)]).unwrap();
    assert!(!new["b.py"].contains("_split_copy"), "{}", new["b.py"]);
    assert!(new["b.py"].contains("split_items(parts=[1, 2, 3], size=2)"), "{}", new["b.py"]);
    assert!(new["b.py"].contains("split_items(parts=[9], size=1)"), "{}", new["b.py"]);
}

/// `_`, and what a loop of the cut declares for itself, are not read after it.
#[test]
fn what_a_loop_of_the_cut_declares_ends_with_it() {
    let cut = "\tu, _ := url.Parse(srv)\n\tport, _ := strconv.Atoi(u.Port())\n\tfor i := 0; i < 3; i++ {\n\t\titem := port + i\n\t\tfmt.Println(item)\n\t}\n\tfmt.Println(u.Host, port)\n";
    let one = |name: &str, n: u32| format!("func {name}(srv string) {{\n{cut}\t_, item := pair(port + {n})\n\tfmt.Println(item)\n}}\n\n");
    let source = format!("package a\n\nimport (\n\t\"fmt\"\n\t\"net/url\"\n\t\"strconv\"\n)\n\nfunc pair(n int) (int, int) {{ return n, n }}\n\n{}{}{}", one("First", 1), one("Second", 2), one("Third", 3));
    let new = fixed(&[("a.go", source.as_str())]).unwrap();
    assert_eq!(new["a.go"].matches("strconv.Atoi(").count(), 1, "{}", new["a.go"]);
}

/// A comment in a body that goes is named, and the correction stands.
#[test]
fn a_comment_that_goes_with_a_body_is_named() {
    let body = "    total = 0\n    for it in items:\n        total += it\n    out.append(total){note}\n    out.append(total * 2)\n    out.append(len(items))\n    return total\n";
    let propose = |note: &str| {
        let source = format!("def first(items, out):\n{}\n\ndef second(items, out):\n{}", body.replace("{note}", ""), body.replace("{note}", note));
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.py"), &source).unwrap();
        let cache = tempfile::tempdir().unwrap();
        let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
        let state = engine.refresh(|_, _| {}).unwrap();
        let functions = engine.functions(&state);
        let fix = engine.copies(&state, &functions, true).iter().find_map(|f| sci_fix::propose(&engine, &state, &functions, f).ok()).expect("a correction");
        let new = sci_fix::apply(&source, fix.edits.iter().collect()).unwrap();
        (fix.comments, new)
    };
    let (comments, new) = propose("  # keep the running total visible in the log");
    assert_eq!(comments, ["a.py:15 \"keep the running total visible in the log\""], "{new}");
    assert!(new.contains("return first(items, out)"), "{new}");
    let (comments, _) = propose("");
    assert!(comments.is_empty(), "{comments:?}");
}

/// The same in a file whose lines end `\r\n`, or only some of them: the
/// comment is named at its line on disk, and nothing panics.
#[test]
fn a_comment_lost_in_a_windows_file_is_named_at_its_line() {
    let body = "    total = 0\n    for it in items:\n        total += it\n    out.append(total)  # keep the running total visible in the log\n    out.append(total * 2)\n    out.append(len(items))\n    return total\n";
    let plain = format!("def first(items, out):\n{}\n\ndef second(items, out):\n{}", body.replace("  # keep the running total visible in the log", ""), body);
    for source in [plain.replace('\n', "\r\n"), plain.replacen('\n', "\r\n", 3)] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.py"), &source).unwrap();
        let cache = tempfile::tempdir().unwrap();
        let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
        let state = engine.refresh(|_, _| {}).unwrap();
        let functions = engine.functions(&state);
        let fix = engine.copies(&state, &functions, true).iter().find_map(|f| sci_fix::propose(&engine, &state, &functions, f).ok()).expect("a correction");
        assert_eq!(fix.comments, ["a.py:15 \"keep the running total visible in the log\""], "{source:?}");
        let new = sci_fix::apply(&source, fix.edits.iter().collect()).unwrap();
        assert!(new.contains("return first(items, out)"), "{new:?}");
    }
}

#[test]
fn a_public_copy_delegates() {
    let source = format!("def cost(items, limit):{TOTAL}\n\ndef price(items, limit):{TOTAL}");
    let new = one("a.py", &source);
    assert!(new.contains("def price(items, limit):\n    return cost(items, limit)") || new.contains("def cost(items, limit):\n    return price(items, limit)"), "{new}");
}

#[test]
fn another_file_imports_it() {
    let new = fixed(&[
        ("p/__init__.py", ""),
        ("p/a.py", &format!("import os\n\n\ndef cost(items, limit):{TOTAL}")),
        ("p/b.py", &format!("import sys\n\n\ndef cost(items, limit):{TOTAL}\n\ndef show(items):\n    return cost(items, sys.maxsize)\n")),
    ])
    .unwrap();
    let all = format!("{}{}", new["p/a.py"], new["p/b.py"]);
    assert_eq!(all.matches("def cost").count(), 1, "{all}");
    assert_eq!(all.matches("import cost\n").count(), 1, "{all}");
}

#[test]
fn never_an_import_cycle() {
    let why = fixed(&[
        ("p/__init__.py", ""),
        ("p/a.py", &format!("from p.b import show\n\n\ndef cost(items, limit):{TOTAL}\nshow(1)\n")),
        ("p/b.py", &format!("from p.c import other\n\n\ndef cost(items, limit):{TOTAL}\n\ndef show(items):\n    return cost(items, other)\n")),
        ("p/c.py", "from p.a import cost\n\nother = 1\n"),
    ]);
    if let Ok(new) = why {
        assert!(!new["p/b.py"].contains("import cost"), "{new:?}");
    }
}

#[test]
fn values_that_differ_become_parameters() {
    let body = |n: &str, end: &str| format!("func {n}(t *testing.T) {{\n\tsrv := NewServer(\"a\")\n\tsrv.Start()\n\tsrv.Wait(3)\n\tsrv.Set(\"mode\", 1)\n\tsrv.Set(\"level\", 2)\n\tgot := srv.Get(\"/x\")\n\tcheck(t, got, \"{end}\")\n\tsrv.Close()\n}}\n\n");
    let source = format!(
        "package a\n\nimport \"testing\"\n\ntype Server struct{{}}\n\nfunc NewServer(name string) *Server {{\n\treturn &Server{{}}\n}}\n\n{}{}",
        body("TestOne", "one"),
        body("TestTwo", "two")
    );
    let new = one("a_test.go", &source);
    assert_eq!(new.matches("srv.Start()").count(), 1, "{new}");
    assert!(new.contains("\"one\")") && new.contains("\"two\")"), "{new}");
}

#[test]
fn go_gives_what_follows_needs_and_drops_idle_imports() {
    let body = |n: &str, last: &str| format!("func {n}(t *testing.T) {{\n\tdir := t.TempDir()\n\tcfg := Load(dir)\n\tcfg.Name = \"x\"\n\tcfg.Size = 3\n\tcfg.Set(\"mode\", 1)\n\tcfg.Set(\"level\", 2)\n\tcfg.Set(\"depth\", 3)\n\tcfg.Set(\"width\", 4)\n\tcfg.Check()\n\t{last}\n}}\n\n");
    let source = format!("package a\n\nimport \"testing\"\n\nfunc Load(dir string) *Config {{\n\treturn nil\n}}\n\n{}{}", body("TestA", "use(cfg)"), body("TestB", "drop(cfg, 1)"));
    let new = one("a_test.go", &source);
    assert!(new.contains(") *Config {\n"), "{new}");
    assert_eq!(new.matches("cfg.Size = 3").count(), 1, "{new}");
}

#[test]
fn a_block_waits_where_it_waited() {
    // Each ends its own way: what they share is a part of the function that waits.
    let test = |n: &str, end: &str| format!("  it('{n}', async () => {{\n    const page = await open('/home')\n    await page.click('button')\n    await page.wait(3)\n    await page.fill('name', 'x')\n    await page.fill('mail', 'y')\n    await page.fill('city', 'z')\n    await page.click('send')\n    await page.wait(1)\n    expect(page.title).toBe('{n}')\n    {end}\n  }})\n\n");
    let new = one("a.test.js", &format!("import {{ open }} from './open'\n\ndescribe('home page', () => {{\n{}{}}})\n", test("one", "page.close()"), test("two", "for (const line of page.log) console.log(line)")));
    assert!(new.contains("async function"), "{new}");
    assert_eq!(new.matches("page.wait(3)").count(), 1, "{new}");
    assert_eq!(new.lines().filter(|l| l.contains("await") && l.contains("('one')")).count(), 1, "{new}");
}

#[test]
fn what_a_nested_function_declares_stays_there() {
    let part = |n: &str| format!("  describe('{n}', () => {{\n    it('works', () => {{\n      const input = 'a{n}'\n      const seen = parse(input)\n      expect(seen.length).toBe(3)\n      expect(seen[0]).toBe(1)\n    }})\n    it('stops {n}', () => {{\n      const input = '{n}'\n      expect(input).toBe(4)\n    }})\n  }})\n");
    let source = format!("import {{ parse }} from './parse'\n\ndescribe('all', () => {{\n{}{}}})\n", part("one"), part("two"));
    if let Ok(new) = fixed(&[("a.test.js", &source)]) {
        assert!(!new["a.test.js"].contains("[input"), "{new:?}");
    }
}

#[test]
fn the_class_above_gets_it() {
    let class = |n: &str| format!("class {n}(Base):\n    kind = '{n}'\n\n    def label(self, sep):\n        parts = []\n        for part in self.parts():\n            if part:\n                parts.append(part.strip())\n        return sep.join(parts)\n\n");
    let source = format!("class Base:\n    def parts(self):\n        return ['a', 'b']\n\n\n{}\n{}", class("One"), class("Two"));
    let new = one("a.py", &source);
    assert_eq!(new.matches("def label").count(), 1, "{new}");
    assert!(new.find("def label").unwrap() < new.find("class One").unwrap(), "{new}");
}

#[test]
fn php_and_csharp_keep_their_braces() {
    let method = |n: &str, v: &str| format!("    public static function {n}($items)\n    {{\n        $out = [];\n        foreach ($items as $item) {{\n            $out[] = trim($item) . '{v}';\n        }}\n        sort($out);\n        array_shift($out);\n        array_pop($out);\n\n        return implode(',', $out);\n    }}\n\n");
    let new = one("A.php", &format!("<?php\n\nclass A\n{{\n{}{}}}\n", method("commas", "x"), method("dots", "y")));
    assert_eq!(new.matches("sort($out)").count(), 1, "{new}");
    assert!(!new.contains("$this"), "{new}");
}

#[test]
fn a_macro_of_c_may_return() {
    let body = |n: &str| format!("int {n}(int a) {{\n  int r = a;\n  r = open_it(r);\n  CHECK(r);\n  r = r + read_it(r);\n  close_it(r);\n  mark_{n}(r);\n  return r;\n}}\n\n");
    let new = fixed(&[("a.c", &format!("#define CHECK(x) if (x < 0) return x\n\n{}{}", body("one"), body("two")))]);
    if let Ok(new) = new {
        let source = &new["a.c"];
        assert!(source.matches("CHECK(r)").count() == 2, "{source}");
    }
}

#[test]
fn a_body_that_calls_something_else_is_not_the_same() {
    let body = |n: &str| format!("int {n}(int id, const char *buf) {{\n  int rv;\n  ctx *c;\n  if ((rv = find(&c, id)) != 0) {{\n    return rv;\n  }}\n  if (ops(c)->init != sub_init) {{\n    release(c);\n    return -1;\n  }}\n  rv = do_{n}(c, buf);\n  release(c);\n  return rv;\n}}\n\n");
    if let Ok(new) = fixed(&[("a.c", &format!("{}{}", body("start"), body("stop")))]) {
        let source = &new["a.c"];
        assert!(source.contains("do_start(c, buf)") && source.contains("do_stop(c, buf)"), "{source}");
    }
}

#[test]
fn what_runs_around_a_function_is_part_of_it() {
    let source = format!("@cached\ndef cost(items, limit):{TOTAL}\n\n@timed\ndef price(items, limit):{TOTAL}");
    let new = fixed(&[("a.py", &source)]);
    if let Ok(new) = new {
        assert!(new["a.py"].contains("@cached\ndef cost") && new["a.py"].contains("@timed\ndef price"), "{new:?}");
    }
}

/// One copy runs under a decorator the other has not: replacing it by the plain one
/// would lose what runs around it, whichever is kept. Both under the same one, the
/// correction stands.
#[test]
fn a_copy_under_a_decorator_the_other_has_not_is_not_the_same() {
    let helpers = "def shout(fn):\n    def inner(*args):\n        return fn(*args)\n    return inner\n";
    let plain = format!("from helpers import shout\n\ndef cost(items, limit):{TOTAL}");
    let marked = format!("from helpers import shout\n\n@shout\ndef price(items, limit):{TOTAL}");
    let why = fixed(&[("helpers.py", helpers), ("a.py", &plain), ("b.py", &marked)]);
    assert!(why.as_ref().is_err_and(|w| w.contains("only one runs under `@shout`")), "{why:?}");
    let both = format!("from helpers import shout\n\n@shout\ndef cost(items, limit):{TOTAL}");
    let new = fixed(&[("helpers.py", helpers), ("a.py", &both), ("b.py", &marked)]).unwrap();
    let all = format!("{}{}{}", new["helpers.py"], new["a.py"], new["b.py"]);
    assert_eq!(all.matches("total += item.price").count(), 1, "{all}");
}

#[test]
fn a_place_takes_only_what_it_reads() {
    let body = |n: &str, last: &str| format!("func {n}(t *testing.T) {{\n\tcfg := Load(\"a\")\n\tcfg.Name = \"x\"\n\tcfg.Size = 3\n\tcfg.Set(\"mode\", 1)\n\tcfg.Set(\"level\", 2)\n\tcfg.Set(\"depth\", 3)\n\tcfg.Set(\"width\", 4)\n\tcfg.Check()\n\tgot := cfg.Run()\n\t{last}\n}}\n\n");
    let source = format!("package a\n\nimport \"testing\"\n\ntype Config struct{{ Name string }}\n\nfunc (c *Config) Run() string {{ return c.Name }}\n\nfunc Load(dir string) *Config {{\n\treturn nil\n}}\n\n{}{}", body("TestA", "use(cfg, got)"), body("TestB", "drop(1, got)"));
    let new = one("a_test.go", &source);
    assert!(new.contains("cfg, got := ") && new.contains("_, got := "), "{new}");
}

#[test]
fn an_array_of_php_is_a_copy() {
    let body = |n: &str, last: &str| format!("    public function {n}(array $args, string $name)\n    {{\n        if ($name === 'a') {{\n            $this->skip($name);\n        }}\n        $this->start($name);\n        $this->follow($name, 2);\n        $this->follow($name, 3);\n        $arg = array_shift($args);\n        $this->{last}($arg, $args);\n    }}\n");
    let source = format!("<?php\nclass A\n{{\n{}\n{}}}\n", body("one", "run"), body("two", "walk"));
    if let Ok(new) = fixed(&[("a.php", &source)]) {
        let new = &new["a.php"];
        assert_eq!(new.matches("array_shift").count(), 2, "{new}");
    }
}

#[test]
fn a_class_of_php_is_never_given_as_a_constant() {
    let body = |n: &str, c: &str| format!("    public function get{n}(): array\n    {{\n        $found = [];\n        foreach ($this->parts as $part) {{\n            if ($part instanceof {c}) {{\n                $found[] = $part;\n            }}\n        }}\n        return $found;\n    }}\n");
    let source = format!("<?php\nclass A\n{{\n{}\n{}\n{}}}\n", body("Uses", "TraitUse"), body("Methods", "Method"), body("Constants", "Constant"));
    // The execution does not know `instanceof $class` yet: it is refused today.
    if let Ok(new) = fixed(&[("a.php", &source)]) {
        assert!(new["a.php"].contains("instanceof $class") && new["a.php"].contains("(Method::class)"), "{new:?}");
    }
}

#[test]
fn two_classes_of_one_name_are_not_one() {
    let get = "    public function getAttributes(): array\n    {\n        $all = $this->attributes;\n        ksort($all);\n        return $all;\n    }\n";
    let why = fixed(&[
        ("a/Node.php", &format!("<?php\nnamespace P;\nabstract class Node\n{{\n{get}}}\n")),
        ("a/Expr/Error.php", "<?php\nnamespace P\\Expr;\nuse P\\Node;\nclass Error extends Node\n{\n}\n"),
        ("a/Error.php", &format!("<?php\nnamespace P;\nclass Error extends \\RuntimeException\n{{\n{get}}}\n")),
    ]);
    assert!(why.is_err(), "{why:?}");
}

#[test]
fn a_method_stays_when_another_class_would_get_it() {
    let method = "  def index\n    total = 0\n    @items.each do |item|\n      total += item.price * item.count\n    end\n    total.round(2)\n  end\n";
    let class = |n: &str| format!("class {n} < Base\n  def initialize(items)\n    @items = items\n  end\n\n{method}end\n\n");
    let both = format!("class Base\n  def initialize(items)\n    @items = items\n  end\nend\n\n{}{}", class("One"), class("Two"));
    let up = one("a.rb", &both);
    assert_eq!(up.matches("def index").count(), 1, "{up}");
    let why = fixed(&[("a.rb", &format!("{both}class Three < Base\nend\n"))]);
    assert!(why.is_err(), "{why:?}");
}

#[test]
fn a_number_of_go_has_the_type_that_receives_it() {
    let body = |n: &str, size: u32| format!("func {n}(t *testing.T) {{\n\ts := Open(t)\n\ts.Begin()\n\ts.Insert(\"dir\", {size})\n\ts.Commit()\n\ts.Check(t)\n\ts.Sync()\n\ts.Flush()\n\ts.Set(\"mode\", true)\n\ts.Set(\"level\", false)\n\ts.Close()\n}}\n\n");
    let store = "package a\n\nimport \"testing\"\n\ntype Store struct{ n int64 }\n\nfunc Open(t *testing.T) *Store {\n\treturn nil\n}\n\nfunc (s *Store) Insert(name string, size int64) {\n\ts.n += size\n}\n\n";
    let new = one("a_test.go", &format!("{store}{}{}", body("TestA", 10), body("TestB", 20)));
    assert!(new.contains("size int64)") && !new.contains(" int)"), "{new}");
}

#[test]
fn what_a_select_waits_for_is_read() {
    let body = |n: &str, last: &str| format!("func {n}(t *testing.T) {{\n\tstarted := make(chan struct{{}})\n\ts := Open(started)\n\ts.Begin()\n\ts.Set(\"mode\", true)\n\ts.Set(\"level\", false)\n\ts.Check(t)\n\ts.Sync()\n\tselect {{\n\tcase <-started:\n\t\t{last}\n\t}}\n}}\n\n");
    let source = format!("package a\n\nimport \"testing\"\n\nfunc Open(c chan struct{{}}) *Store {{\n\treturn nil\n}}\n\n{}{}", body("TestA", "one(t)"), body("TestB", "two(t, 2)"));
    if let Ok(new) = fixed(&[("a_test.go", &source)]) {
        let new = &new["a_test.go"];
        for test in ["TestA", "TestB"] {
            let body = new.split(&format!("func {test}(")).nth(1).unwrap();
            assert!(body.split("select {").next().unwrap().contains("started := "), "{new}");
        }
    }
}

const DARK: &str = "export function computeDarkMode(hass?: Hass): boolean {\n  if (!hass) return false;\n  return (hass.themes as any).darkMode as boolean;\n}\n";

/// The copies are in `card.ts` and `element.ts`: the first loads the second.
fn dark(import: &str, element: &str, folder: &str) -> BTreeMap<String, String> {
    fixed(&[
        ("src/hass.ts", "export interface Hass {\n  themes: string;\n}\n"),
        ("src/utils/card.ts", &format!("import {{ Hass }} from \"../hass\";\nimport {{ Base }} from \"{import}\";\n\n{DARK}export class Card extends Base {{}}\n")),
        (element, &format!("import {{ Hass }} from \"{folder}hass\";\n\n{DARK}export class Base {{}}\n")),
    ])
    .unwrap()
}

#[test]
fn a_script_takes_it_from_the_file_it_loads() {
    for (import, element, folder) in [
        ("./element", "src/utils/element.ts", "../"),
        ("./element.js", "src/utils/element.ts", "../"),
        ("../base", "src/base/index.ts", "../"),
        ("@/base/element", "src/base/element.ts", "../"),
    ] {
        let new = dark(import, element, folder);
        assert!(!new[element].contains("computeDarkMode }") && new[element].contains("darkMode as boolean"), "{import}: {new:?}");
        assert!(!new["src/utils/card.ts"].contains("darkMode as boolean"), "{import}: {new:?}");
    }
}

#[test]
fn a_closure_of_php_does_not_see_the_parameters() {
    let body = |n: &str, c: &str| format!("    public function test{n}(): void\n    {{\n        $walk = new Walker();\n        $walk->start();\n        $walk->add(function ($node) {{\n            return $node instanceof Expr\\\\{c};\n        }});\n        $walk->run(1);\n        $walk->run(2);\n        $walk->stop();\n        $this->check($walk);\n    }}\n");
    let source = format!("<?php\nclass ATest\n{{\n{}\n{}}}\n", body("One", "Variable"), body("Two", "Constant"));
    if let Ok(new) = fixed(&[("a.php", &source)]) {
        let new = &new["a.php"];
        assert!(new.contains("instanceof Expr\\Variable") && new.contains("instanceof Expr\\Constant"), "{new}");
    }
}

#[test]
fn a_buffer_something_else_fills_is_not_copied() {
    let body = |n: &str, last: &str| format!("func {n}(t *testing.T) {{\n\tvar out bytes.Buffer\n\tui := Open(&out)\n\terr := ui.Run(\"dir\")\n\tcheck(t, err)\n\tui.Set(\"mode\", true)\n\tui.Set(\"level\", false)\n\terr = ui.Loop()\n\tcheck(t, err)\n\tcheck(t, out.String())\n\t{last}\n}}\n\n");
    let source = format!("package a\n\nimport (\n\t\"bytes\"\n\t\"testing\"\n)\n\nfunc Open(out *bytes.Buffer) *UI {{\n\treturn nil\n}}\n\n{}{}", body("TestA", "one(ui, out.Len())"), body("TestB", "two(ui, 2, out.Len())"));
    if let Ok(new) = fixed(&[("a_test.go", &source)]) {
        assert!(!new["a_test.go"].contains("out bytes.Buffer)") && !new["a_test.go"].contains("out bytes.Buffer,"), "{new:?}");
    }
}

#[test]
fn a_constructor_keeps_its_fields_and_a_file_its_line_ends() {
    let set = "        this.count = 4;\n        this.first = first;\n        Adjust(first);\n        this.name = name;\n        Adjust(name);\n        this.rest = rest;\n        Adjust(rest);\n        this.last = rest;\n        Adjust(name, rest);\n        this.next = first;\n        Adjust(first, rest);\n        this.open = name;\n        Adjust(first, name);\n";
    let class = |a: &str, b: &str| format!("class Green : Base\n{{\n    readonly Node first;\n    readonly Node name;\n    readonly Node rest;\n    int count;\n\n    {a}\n    {{\n{set}    }}\n\n    {b}\n    {{\n{set}        Finish(name);\n    }}\n}}\n").replace('\n', "\r\n");
    let args = "Node first, Node name, Node rest";
    let why = fixed(&[("a.cs", &class(&format!("internal Green({args}) : base(1)"), &format!("internal Green({args}, int more) : base(1, more)")))]);
    assert!(why.as_ref().is_err_and(|w| w.contains("a constructor sets its fields")), "{why:?}");
    let new = one("a.cs", &class(&format!("internal void Fill({args})"), &format!("internal void Refill({args}, int more)")));
    assert!(!new.replace("\r\n", "").contains('\n'), "{new:?}");
}

#[test]
fn a_parameter_is_never_a_word_of_the_language() {
    let body = |n: &str, v: &str| format!("export function {n}(t) {{\n  const c = open(t);\n  c.start();\n  c.load({{ extends: '{v}' }});\n  c.set('mode', 1);\n  c.set('level', 2);\n  c.check(t);\n  c.stop();\n}}\n\n");
    let new = one("a.js", &format!("{}{}", body("one", "first"), body("two", "second")));
    assert!(!new.contains("(t, extends)") && !new.contains("extends: extends }"), "{new}");
}

#[test]
fn a_type_of_the_function_stays_with_what_uses_it() {
    let body = |n: &str, more: &str| format!("void {n}(const Log& log) {{\n  start({more});\n  typedef lib::Reporter::Run Run;\n  int seen = 0;\n  int bad = 0;\n  for (Run const& run : log.all) {{\n    seen += 1;\n    if (run.failed) {{\n      bad += run.count;\n    }}\n  }}\n  check(seen, bad);\n  finish(seen);\n}}\n\n");
    if let Ok(new) = fixed(&[("a.cc", &format!("{}{}", body("one", "1"), body("two", "2, 3")))]) {
        let new = &new["a.cc"];
        assert!(new.matches("typedef").count() == new.matches("Run const& run").count(), "{new}");
    }
}

#[test]
fn a_pair_of_typescript_keeps_its_types() {
    let body = |n: &str, last: &str| format!("export function {n}(dir: string): void {{\n  const path: string = join(dir, 'a');\n  const spy: Spy = watch(path);\n  spy.on('add');\n  spy.on('change');\n  spy.on('error');\n  spy.on('ready');\n  spy.set('mode', true);\n  spy.set('level', false);\n  spy.set('depth', 3);\n  spy.wait();\n  {last}\n}}\n\n");
    let source = format!("interface Spy {{\n  on(name: string): void;\n}}\n\n{}{}", body("one", "check(path, spy);"), body("two", "drop(spy, 1);"));
    let new = one("a.ts", &source);
    assert!(new.contains("return [path, spy] as const;") && new.contains("const [, spy] = "), "{new}");
}

/// Where the functions around say what they return, so does the one that is added.
#[test]
fn a_helper_of_typescript_says_what_it_returns() {
    let class = |stop: &str, next: &str| format!("export class Tracker {{\n  private index = 0;\n\n  constructor(private readonly steps: string[], private readonly log: (line: string) => void) {{}}\n\n  size(): number {{\n    return this.steps.length;\n  }}\n\n  {stop}\n\n  {next}\n}}\n");
    let clear = |name: &str, last: &str| format!("{name}(): void {{\n    if (this.timer !== null) {{\n      clearTimeout(this.timer);\n      this.timer = null;\n    }}\n    if (this.retry !== null) {{\n      clearTimeout(this.retry);\n      this.retry = null;\n    }}\n    this.log({last});\n    this.index = {last}.length;\n  }}");
    let new = one("a.ts", &class(&clear("start", "'start'"), &clear("stop", "'stop it'")));
    let head = new.lines().find(|l| l.contains("private ") && l.ends_with('{')).unwrap_or_else(|| panic!("{new}"));
    assert!(head.ends_with("): void {"), "{new}");
    let go = |name: &str, step: &str, last: &str| format!("{name}(): string {{\n    const target = this.index {step} 1;\n    if (target < 0 || target >= this.steps.length) {{\n      this.log('out of range');\n      return '';\n    }}\n    this.index = target;\n    this.last = Date.now();\n    this.log(this.steps[target]);\n    this.log('moved');\n    return {last};\n  }}");
    if let Ok(new) = fixed(&[("a.ts", &class(&go("next", "+", "'next'"), &go("previous", "-", "'previous'")))]) {
        let head = new["a.ts"].lines().find(|l| l.contains("private ") && l.ends_with('{')).unwrap_or_default().to_owned();
        assert!(head.is_empty() || head.contains("): "), "{}", new["a.ts"]);
    }
    // Where they do not, it does not either.
    let plain = class(&clear("start", "'start'"), &clear("stop", "'stop it'")).replace("): void {", ") {").replace("): number {", ") {");
    let new = one("a.ts", &plain);
    assert!(new.lines().any(|l| l.contains("private ") && l.ends_with(") {")) && !new.contains(": void {"), "{new}");
}

/// What is written, or nothing: never something else.
fn refused(path: &str, source: &str, word: &str) {
    let why = fixed(&[(path, source)]);
    assert!(why.as_ref().is_err_and(|w| w.contains(word)), "{why:?}");
}

#[test]
fn a_type_of_c_keeps_its_tag() {
    let body = |n: &str, last: &str| format!("static int {n}(struct allocator *alloc, const struct point *from) {{\n    int seen = first({last});\n    use(seen);\n    struct point *made = point_new(alloc, from);\n    point_check(made);\n    point_move(made, 1, 2);\n    point_check(made);\n    point_move(made, 3, 4);\n    point_check(made);\n    point_print(alloc, made);\n    point_print(alloc, from);\n    point_free(alloc, made);\n    return {last};\n}}\n\n");
    let new = one("a.c", &format!("{}{}", body("one", "1"), body("two", "2")));
    assert!(new.contains("(struct allocator *alloc, const struct point *from)") && new.matches("point_new").count() == 1, "{new}");
}

#[test]
fn a_macro_of_c_may_return_through_another() {
    let head = "#define FAIL(m) do { print(m); return -1; } while (0)\n#define CHECK_THAT(c) if (!(c)) FAIL(#c)\n\n";
    let same = "    CHECK_THAT(a > 1);\n    CHECK_THAT(b > 1);\n    CHECK_THAT(a > b);\n    use(a, 1);\n    use(b, 2);\n    use(a, 3);\n    use(b, 4);\n    CHECK_THAT(a != 7);\n    use(a, b);\n";
    let body = |n: &str, last: &str| format!("int {n}(int a, int b) {{\n    start({last});\n{same}    finish({last});\n    return 0;\n}}\n\n");
    refused("a.c", &format!("{head}{}{}", body("one", "1"), body("two", "2, 3")), "may leave the function");
}

#[test]
fn a_macro_of_c_may_end_a_case() {
    // Its `break` leaves a `switch` that is not in the macro.
    let source = "#define COUNT_CASE(kind, code) \\\n  { \\\n    if (packed) { \\\n      do { \\\n      } while (at != start); \\\n      int number = number_of(f); \\\n      do { \\\n        ptr = put_tag(ptr, e, number, WIRE_COUNT); \\\n      } while (at != start); \\\n    } \\\n  } \\\n  break;\n\nchar *put(char *ptr, struct state *e, const struct field *f) {\n  ptr = put_tag(ptr, e, TYPE_ID, WIRE_COUNT);\n  return put_field(ptr, e, msg, f);\n}\n";
    refused("a.c", source, "");
}

#[test]
fn a_text_does_not_fill_an_array_twice() {
    let body = |n: &str, v: &str| format!("static void {n}(void)\n{{\n    const char given[] = \"{v}\";\n    char *small = (char *) malloc(sizeof(given));\n    check(small);\n    strcpy(small, given);\n    minify(small);\n    check(small);\n    same(small, \"a\");\n    free(small);\n}}\n\n");
    refused("a.c", &format!("{}{}", body("one", "a b"), body("two", "c d")), "fills an array");
}

#[test]
fn a_type_of_what_is_around_stays_there() {
    let count = "    let mut low = 0;\n    let mut high = 0;\n    while let Some(x) = it.next() {\n        low += 1;\n        if low > 3 {\n            high += 2;\n        }\n        note(low);\n        note(high);\n    }\n    low == high\n";
    refused("src/a.rs", &format!("pub fn one<I: Exact>(mut it: I) -> bool {{\n{count}}}\n\npub fn two<I: Iterator>(mut it: I) -> bool {{\n{count}}}\n"), "around it");
    let local = |n: &str, more: &str| format!("#[test]\nfn {n}() {{\n    #[derive(Debug)]\n    struct Bad {{\n        {more}: u32,\n    }}\n    let err = Bad {{ {more}: 1 }};\n    let out = show(&err);\n    note(&out, 1);\n    note(&out, 2);\n    note(&out, 3);\n    note(&out, 4);\n    note(&out, 5);\n    note(&out, 6);\n}}\n\n");
    if let Ok(new) = fixed(&[("tests/a.rs", &format!("{}{}", local("one", "a"), local("two", "b")))]) {
        assert!(!new["tests/a.rs"].contains(": Bad") && !new["tests/a.rs"].contains("&Bad"), "{new:?}");
    }
    let cpp = "  for (int j = i; j != *count; j++) {\n    list[j] = list[j + 1];\n  }\n  (*count)--;\n  note(*count);\n  note(i);\n  note(1);\n  note(2);\n";
    refused("a.cc", &format!("template <typename Letter>\nvoid one(int i, int *count, Letter **list) {{\n  open(1);\n{cpp}}}\n\ntemplate <typename Letter>\nvoid two(int i, int *count, Letter **list) {{\n  shut(2, 3);\n{cpp}}}\n"), "around it");
}

#[test]
fn what_is_set_there_is_declared_there() {
    let set = "            rest = Read(1);\n            Note(rest, 1);\n            Note(rest, 2);\n            Note(rest, 3);\n            Note(rest, 4);\n            Note(rest, 5);\n            Note(rest, 6);\n            Note(rest, 7);\n            Note(rest, 8);\n            Note(rest, 9);\n            Note(rest, 10);\n            Note(rest, 11);\n            Note(rest, 12);\n";
    let other = "Keep(a, rest);\n        while (More(a) < 3 && !Shut(a)) { a = Next(a, 2) * 7 - Rest(a); Log(a % 4, Name(a)); }\n        foreach_(Rows(a), Sum(a) + Rate(a) / 5);\n        Send(Pack(a, 9), Host(a), Port(a) + 1);\n        Keep(Trim(a), rest)";
    let cs = |n: &str, test: &str, last: &str| format!("    void {n}(int a)\n    {{\n        string rest = null;\n        {last};\n        if ({test})\n        {{\n{set}        }}\n        {last};\n    }}\n\n");
    let new = one("a.cs", &format!("class Reader\n{{\n{}{}}}\n", cs("One", "a > 1", "Use(rest)"), cs("Two", "Open(a, 1) && Seen(a)", other)));
    assert!(new.contains("string rest = Read(1);") && new.contains(" rest = ReadRest("), "{new}");
    let js = |n: &str, test: &str, last: &str| format!("export function {n}(a) {{\n  let rest;\n  {last};\n  if ({test}) {{\n{set}  }}\n  {last};\n}}\n\n");
    let new = one("a.js", &format!("{}{}", js("one", "a > 1", "use(rest)"), js("two", "Open(a, 1) && Seen(a)", other)));
    assert!(new.contains("let rest = Read(1);") && new.contains(" rest = readRest("), "{new}");
}

#[test]
fn typescript_receives_the_words_it_knows() {
    let body = |n: &str, v: &str| format!("export function {n}(dir: string): void {{\n  watch(dir, {{ backend: '{v}' }});\n  note(dir, 1);\n  note(dir, 2);\n  note(dir, 3);\n  note(dir, 4);\n  note(dir, 5);\n  note(dir, 6);\n  note(dir, 7);\n}}\n\n");
    let new = one("a.ts", &format!("{}{}", body("one", "poll"), body("two", "native")));
    assert!(new.contains(": 'native' | 'poll'") , "{new}");
}

#[test]
fn a_file_that_exports_one_thing_keeps_it_so() {
    let has = "function has(item, list) {\n  let i = 0;\n  while (i < list.length) {\n    if (list[i] === item) {\n      return true;\n    }\n    i += 1;\n  }\n  return false;\n}\n\n";
    let file = |n: &str| format!("import other from './other.js';\n\n{has}export default function {n}(x) {{\n  return has(x, other(x, '{n}'));\n}}\n");
    let new = fixed(&[("a.js", &file("one")), ("b.js", &file("two")), ("other.js", "export default function other(x) {\n  return [x];\n}\n")]);
    // What they share goes beside them.
    let new = new.unwrap();
    assert!(new["a.js"].contains("export default function one") && !new["a.js"].contains("export function"), "{new:?}");
    assert!(new["has.js"].starts_with("export function has(item, list)"), "{new:?}");
}

#[test]
fn what_a_parameter_is_taken_apart_into_is_given() {
    let body = |n: &str, last: &str| format!("  test('{n}', within(async ({{ write, run, expect }}) => {{\n    await run('{n}');\n    await write('a.txt', 1);\n    await run('add');\n    expect(await run('status')).toEqual('ok');\n    await run('commit');\n    expect(await run('log')).toEqual('one');\n    await run('checkout');\n    await run('merge');\n    {last};\n  }}));\n\n");
    let new = one("a.test.js", &format!("import {{ test }} from 'vitest';\nimport {{ within }} from './within.js';\n\ndescribe('steps', () => {{\n{}{}}});\n", body("first", "await run('end')"), body("second", "expect(run).toBe(1, 2)")));
    let head = new.lines().find(|l| l.contains("async function")).unwrap_or_else(|| panic!("{new}"));
    assert!(["write", "run", "expect"].iter().all(|n| head.contains(n)), "{new}");
}

#[test]
fn a_key_written_once_stays_a_key() {
    let body = |n: &str, dir: &str| format!("export function {n}(files) {{\n  note(files, 1);\n  note(files, 2);\n  note(files, 3);\n  note(files, 4);\n  const line = plan({{ files, {dir} }});\n  note(line, 5);\n  note(line, 6);\n  note(line, 7);\n  note(line, 8);\n  return line;\n}}\n\n");
    let new = one("a.js", &format!("const cwd = '/repo';\n\n{}{}", body("one", "cwd"), body("two", "cwd: '/test'")));
    assert_eq!(new.matches("plan(").count(), 1, "{new}");
    assert!(new.contains("plan({ files, cwd: "), "{new}");
}

/// Two functions around the same statements, `{n}` and `{last}` replaced.
fn twice(whole: &str, lasts: [&str; 2]) -> String {
    let fill = (1..=9).map(|i| format!("    note({i}, a);\n")).collect::<String>();
    ["one", "two"].iter().zip(lasts).map(|(n, l)| whole.replace("{n}", n).replace("{fill}", &fill).replace("{last}", l)).collect()
}

/// What differs in the text and not in the tree.
#[test]
fn all_that_the_copies_say_is_kept() {
    // Each time the two would compile, and one of them would do something else.
    for (path, source) in [
        ("src/a.rs", twice("pub fn {n}(a: &str) -> usize {\n{fill}    let got = parse::<{last}>(a);\n    note(10, a);\n    got.len()\n}\n\n", ["f32", "f64"])),
        ("src/a.rs", twice("pub fn {n}(a: &str) -> usize {\n{fill}    {last}\n    note(10, a);\n    note(11, a);\n    a.len()\n}\n\n", ["#[cfg(unix)]", "#[cfg(windows)]"])),
        ("a.ts", twice("export function {n}(a: string): number {\n{fill}    const got = pick<{last}>(a);\n    return got.length;\n}\n\n", ["Left", "Right"])),
        ("a.cs", format!("class A\n{{\n{}}}\n", twice("public int {n}(string a)\n{\n{fill}    var got = Pick<{last}>(a);\n    return got.Length;\n}\n\n", ["Left", "Right"]))),
        ("a.cs", format!("class A\n{{\n{}}}\n", twice("public int {n}(int a)\n{\n{fill}    var got = {last}(a * 7 + 1);\n    return got;\n}\n\n", ["checked", "unchecked"]))),
        ("a.cc", twice("int {n}(int a) {\n{fill}    auto got = static_cast<{last}>(a);\n    return use(got);\n}\n\n", ["short", "float"])),
        ("a.c", twice("float {n}(float a) {\n{fill}    float got = use(a, {last});\n    note(10, a);\n    return got;\n}\n\n", ["1.5f", "2.5f"])),
        ("a.c", twice("long {n}(long a) {\n{fill}    long got = use(a, {last});\n    note(10, a);\n    return got;\n}\n\n", ["70000", "5000000000"])),
        ("a.go", format!("package a\n\n{}", twice("func {n}(a string) int {\n{fill}    got := pick[{last}](a)\n    return got.Len()\n}\n\n", ["Left", "Right"]))),
        ("src/a.rs", twice("pub fn {n}(a: {last}) -> usize {\n{fill}    note(10, a);\n    note(11, a);\n    a.len()\n}\n\n", ["&[u8]", "&mut [u8]"])),
        ("a.php", format!("<?php\n{}", twice("function {n}($a) {\n{fill}    $f = {last};\n    use_it($f);\n    return $f;\n}\n\n", ["strlen(...)", "strrev(...)"]))),
        ("a.php", format!("<?php\n{}", twice("function {n}($a) {\n{fill}    $f = new class {\n        public function {last}(int $n) {\n            return $n + 1;\n        }\n    };\n    return $f;\n}\n\n", ["read", "__invoke"]))),
        ("a.cs", format!("class A\n{{\n{}}}\n", twice("public double {n}(int a)\n{\n{fill}    {last} got = a;\n    got = got * 7 / 3;\n    return got;\n}\n\n", ["double", "int"]))),
    ] {
        match fixed(&[(path, &source)]) {
            Err(why) => println!("{path}: {why}"),
            Ok(new) => {
                let new = &new[path];
                let marks = ["f32", "f64", "cfg(unix)", "cfg(windows)", "<Left>", "<Right>", "[Left]", "[Right]", "checked(", "unchecked(", "<short>", "<float>", "&[u8]", "&mut [u8]", "strlen(...)", "strrev(...)", "double got", "int got", "function read(", "function __invoke("];
                assert!(!new.contains("int number") && !new.contains("double number"), "{new}");
                for m in marks.iter().filter(|m| source.contains(**m)) {
                    assert!(new.contains(m), "{m} is lost: {new}");
                }
            }
        }
    }
}

#[test]
fn what_the_function_around_holds_stays_there() {
    let mid = "  {last};\n{fill}";
    for (path, source, word) in [
        ("src/a.rs", twice("bench!({n}(b) {\n    let sizes = make({last});\n    b.iter(|| {\n        let mut a = open();\n    {fill}        for s in &sizes {\n            note(s, a);\n        }\n    })\n});\n\n", ["1", "2, 3"]), "for a macro"),
        ("a.py", twice("def {n}(a):\n    import json\n    {last}\n{fill}    note(json.dumps(a), 1)\n    {last}\n", ["start(1)", "begin(2, 3)"]), "around it"),
        ("a.py", twice("def {n}(a):\n    {last}\n{fill}    note(sys._getframe(1), 1)\n    {last}\n", ["start(1)", "begin(2, 3)"]), "who calls it"),
        ("a.py", twice("def {n}(a):\n    b = 1\n    # {last}\n{fill}    check(a, b)\n\n\n", ["Left as it was.", "Never empty."]), "would be lost"),
        ("a.js", twice(&format!("export function {{n}}(a) {{\n  let count = 0;\n  a.on(() => {{ count = count + 1; }});\n{mid}    check(count);\n  {{last}};\n}}\n\n"), ["start(1)", "begin(2, 3)"]), "meanwhile"),
        ("a.php", format!("<?php\n{}", twice("function {n}($a) {\n    $seen = [];\n    {last};\n    on(function ($a) use (&$seen) {\n{fill}        $seen[] = $a;\n        return true;\n    });\n    {last};\n    return $seen;\n}\n\n", ["start(1)", "begin(2, 3)"])), "is a reference"),
        ("a.test.js", format!("describe('all', () => {{\n{}}});\n", twice("  for (const kind of ['{n}']) {\n    it(`{n} ${kind}`, () => {\n      const a = {last};\n{fill}      check(kind, a);\n    });\n  }\n\n", ["1", "2"])), "of the block around"),
        ("a.rb", format!("class Outer < Test\n{}  class Inner < Test\n{}  end\nend\n", twice("  def test_{n}\n    a = {last}\n{fill}  end\n\n", ["1", "2"]).split_inclusive("end\n\n").next().unwrap(), twice("  def test_{n}\n    a = {last}\n{fill}  end\n\n", ["3", "4"]).split_inclusive("end\n\n").next().unwrap()), "two classes"),
        ("a.cs", format!("struct Slice\n{{\n    public int Start;\n    public int Next() {{ Start = Start + 1; return Start; }}\n}}\n\nclass A\n{{\n{}}}\n", twice("public void {n}()\n{\n    var a = new Slice();\n    {last};\n{fill}    Check(a.Next(), 2);\n    {last};\n    Use(a);\n}\n\n", ["Start(1)", "Begin(2, 3)"])), "a copy of `a`"),
        ("a.h", twice("static void {n}(int a)\n{\n    {last};\n{fill}    {last};\n}\n\n", ["start(1)", "begin(2, 3)"]), "more than once"),
        ("a.c", twice("static void {n}(int a)\n{\n    {last};\n    line(__LINE__);\n{fill}    {last};\n}\n\n", ["start(1)", "begin(2, 3)"]), "who calls it"),
        ("a.go", format!("package a\n\n{}", twice("func {n}(a *Mock) {\n{fill}    a.On({last}, 1)\n    a.Called(1)\n}\n\n", ["\"one\"", "\"two\""])), "the name of its function"),
        ("a.cc", twice("void {n}(int a) {\n    {last};\n    Installer installer;\n{fill}    {last};\n}\n\n", ["start(1)", "begin(2, 3)"]), "acts until the end"),
        ("a.cc", format!("TEST_GROUP(Box)\n{{\n    Box* box;\n    void setup() {{ box = open(); }}\n}};\n\n{}", twice("TEST(Box, {n})\n{\n    int a = 1;\n    {last};\n{fill}    box->add(a);\n    {last};\n}\n\n", ["start(1)", "begin(2, 3)"])), "belong to its object"),
        ("a.cc", twice("void {n}(const Log& a) {\n  {last};\n  Document made;\n{fill}    made.load(a);\n  made.save(a);\n  {last};\n  use(made);\n}\n\n", ["start(1)", "begin(2, 3)"]), "copied"),
        ("a.c", format!("#define WIDE(t) L ## t\n#define SAME(t, v) check(WIDE(t), v)\n\n{}", twice("static void {n}(int a)\n{\n{fill}    SAME(\"{last}\", a);\n    note(10, a);\n}\n\n", ["x", "y"])), "joins"),
    ] {
        let why = fixed(&[(path, &source)]);
        assert!(why.as_ref().is_err_and(|w| w.contains(word)), "{path} {word}: {why:?}");
    }
}

#[test]
fn what_a_test_starts_from_is_given_under_its_name() {
    for (path, whole, head) in [
        ("a_test.py", "def test_{n}():\n    text = {last}\n    a = 1\n{fill}    check(text, a)\n\n\n", "(text):"),
        ("a.c", "static void {n}(int a)\n{\n    const char *text = {last};\n    int b = 0;\n{fill}    check(text, a, b);\n}\n\n", "const char *text)"),
        ("a.test.js", "test('{n}', () => {\n    const text = {last};\n    const a = 1;\n{fill}    check(text, a);\n});\n\n", "(text) {"),
    ] {
        let new = one(path, &twice(whole, ["\"x y\"", "\"z\""]));
        assert!(new.contains(head) && !new.contains("text2") && !new.contains("text ="), "{new}");
    }
}

#[test]
fn a_turn_of_a_loop_gets_what_the_one_before_left() {
    let ruby = "  def {n}(a)\n    {last}\n    name = ''\n    while a.more?\n      kind = a.pull\n      name = kind.name if kind.start?\n      note(1, name)\n      note(2, kind)\n      note(3, kind)\n      note(4, name)\n    end\n    {last}\n  end\n\n";
    let new = one("a.rb", &format!("class Reader\n{}end\n", twice(ruby, ["start(1)", "begin_with(2, 3)"])));
    assert_eq!(new.matches("a.pull").count(), 1, "{new}");
    // Either the whole loop moved, or each turn gives the name back.
    assert!(new.matches("while a.more?").count() == 1 || new.matches("name = ").count() > 3, "{new}");
    let go = "func {n}(a *Reader) int {\n\t{last}\n\tb := 1\n{fill}\tgot, _ := a.Read(b)\n\treturn got\n}\n\n";
    let new = one("a.go", &format!("package a\n\n{}", twice(go, ["start(1)", "begin(2, 3)"])));
    assert!(!new.contains(", _\n") && !new.contains("return got, _"), "{new}");
}

#[test]
fn a_function_that_waits_returns_a_task() {
    let new = one("a.cs", &format!("class A\n{{\n{}}}\n", twice("    public async Task {n}()\n    {\n        var a = 1;\n{fill}        await Fire(a, {last});\n    }\n\n", ["\"x\"", "\"y\""])));
    assert!(!new.contains("async void"), "{new}");
}

#[test]
fn a_function_of_c_goes_below_the_end_of_the_test_before() {
    let body = twice("START_TEST({n}) {\n    int a = 1;\n    {last};\n{fill}    {last};\n}\nEND_TEST\n\n", ["start(1)", "begin(2, 3)"]);
    if let Ok(new) = fixed(&[("a.c", &format!("#include <check.h>\n\n{body}"))]) {
        let new = &new["a.c"];
        assert!(new.find("#include") < new.find("static ") && !new.contains("END_TEST\nstatic") || new.find("static ") < new.find("START_TEST"), "{new}");
    }
}

/// Two scripts that nothing links, and one module that both take something from.
#[test]
fn a_function_of_two_scripts_goes_where_both_already_look() {
    let page = |n: &str| format!("import {{ el }} from './components.js';\n\nfunction tile(label, value) {{\n  const box = el('div', 'tile');\n  box.append(el('b', 'n', String(value)));\n  box.append(el('span', 'l', label));\n  box.title = `${{label}} ${{value}}`;\n  return box;\n}}\n\nexport function {n}(root) {{\n  root.append(tile('{n}', 1));\n}}\n");
    let new = fixed(&[
        ("web/components.js", "export function el(tag, name, text) {\n  const e = document.createElement(tag);\n  e.className = name;\n  e.textContent = text ?? '';\n  return e;\n}\n\nexport function clear(root) {\n  root.replaceChildren();\n}\n"),
        ("web/orders.js", &page("orders")),
        ("web/money.js", &page("money")),
    ])
    .unwrap();
    assert!(new["web/components.js"].contains("export function tile(label, value)"), "{new:?}");
    assert!(new["web/orders.js"].starts_with("import { el, tile } from './components.js';") || new["web/orders.js"].starts_with("import { tile } from './components.js';"), "{new:?}");
    assert!(!new["web/money.js"].contains("function tile"), "{new:?}");
}

/// A page is not where another one looks for a function.
#[test]
fn a_page_does_not_give_functions_to_another_one() {
    let page = |n: &str| format!("import {{ restore, LABEL }} from '../services/billing'\n\nasync function restored(say, busy) {{\n  busy(true)\n  say('')\n  try {{\n    const found = await restore()\n    if (!found) say(`nothing for ${{LABEL}}`)\n  }} catch {{\n    say('try again')\n  }} finally {{\n    busy(false)\n  }}\n}}\n\nexport default function {n}({{ say, busy }}) {{\n  return <button className=\"{n}\" onClick={{() => restored(say, busy)}}>{{LABEL}}</button>\n}}\n");
    let new = fixed(&[
        ("src/services/billing.js", "export const LABEL = 'shop'\n\nexport async function restore() {\n  const got = await fetch('/restore')\n  return got.ok\n}\n"),
        ("src/pages/Plans.jsx", &page("Plans")),
        ("src/pages/Settings.jsx", &page("Settings")),
    ])
    .unwrap();
    assert!(!new["src/pages/Plans.jsx"].contains("export async function") && !new["src/pages/Settings.jsx"].contains("export async function"), "{new:?}");
}

#[test]
fn what_scripts_declare_alike_at_their_top_moves_to_one_file() {
    let script = |n: &str| format!("import {{ execFileSync }} from 'node:child_process'\n\nconst OUT = '{n}'\nconst adb = (...args) => execFileSync('adb', args, {{ encoding: 'utf8' }}).trim()\nconst shell = (cmd) => {{\n  try {{\n    return adb('shell', cmd)\n  }} catch (e) {{\n    return String(e.stdout || '')\n  }}\n}}\n\nconsole.log(shell('{n}'), OUT)\n");
    let new = fixed(&[("tools/one.mjs", &script("one")), ("tools/two.mjs", &script("two"))]).unwrap();
    assert_eq!(new.len(), 3, "{new:?}");
    assert!(new["tools/one.mjs"].contains("console.log(shell('one'), OUT)") && !new["tools/one.mjs"].contains("execFileSync"), "{new:?}");
    let made = new.iter().find(|(p, _)| !p.contains("one") && !p.contains("two")).unwrap().1;
    assert!(made.starts_with("import { execFileSync } from 'node:child_process'\n") && made.contains("export const shell =") && made.contains("\nconst adb ="), "{made}");
}

/// Two scripts of one folder, that repeat how they add up times by hour.
fn hours(own: &str, more: &str) -> BTreeMap<String, String> {
    let script = |n: &str, more: &str| format!("import {{ label }} from './labels.mjs'\n\n{own}export function {n}(rows, day) {{\n  const kept = rows.filter((r) => r.{n} === day)\n  const byHour = {{}}\n  for (const row of kept) {{\n    const minutes = near(row.ms / MINUTE)\n    if (minutes <= 0) continue\n    const hour = label(row.at)\n    byHour[hour] = (byHour[hour] || 0) + minutes\n  }}\n  return {{ day, byHour, name: '{n}' }}\n}}\n{more}");
    let labels = "export function label(at) {\n  return new Date(at).toISOString().slice(11, 13)\n}\n";
    fixed(&[("day/labels.mjs", labels), ("day/calls.mjs", &script("calls", more)), ("day/walks.mjs", &script("walks", ""))]).unwrap()
}

#[test]
fn what_a_function_needs_of_its_file_goes_with_it() {
    let new = hours("/** One minute. */\nconst MINUTE = 60_000\nconst HALF = 0.5\nconst near = (x) => Math.floor(x + HALF)\n\n", "\nexport const least = 5 * MINUTE\n");
    let all: String = new.values().map(String::as_str).collect();
    for once in ["const MINUTE = 60_000", "const HALF = 0.5", "const near =", "byHour[hour] ="] {
        assert_eq!(all.matches(once).count(), 1, "{once} {new:?}");
    }
    // Used there still: it comes back from where it is now. Nobody else gets the rest.
    let head = new["day/calls.mjs"].lines().take_while(|l| l.starts_with("import")).collect::<String>();
    assert!(head.contains("MINUTE") || new["day/calls.mjs"].contains("const MINUTE"), "{new:?}");
    assert!(!new["day/walks.mjs"].contains("MINUTE") && !all.contains("export const HALF"), "{new:?}");
}

#[test]
fn what_each_file_changes_for_itself_is_not_shared() {
    let script = |n: &str| format!("let last = 0\n\nfunction wait(ms) {{\n  const now = Date.now()\n  const left = last + ms - now\n  last = now\n  if (left > 0) {{\n    console.log('too soon', left)\n    return left\n  }}\n  console.log('fine', now)\n  return 0\n}}\n\nexport const {n} = () => wait(10)\n");
    let why = fixed(&[("a/one.mjs", &script("one")), ("a/two.mjs", &script("two"))]).unwrap_err();
    assert!(why.contains("own") || why.contains("not the same") || why.contains("only its file"), "{why}");
}

/// One copy calls the other: what only the copy needed is of no use any more.
#[test]
fn what_only_the_copy_needed_goes_with_it() {
    let page = |n: &str| format!("RATE = 3\n\n\ndef _near(x):\n    return round(x * RATE, 2)\n\n\ndef {n}(items, limit):\n    total = 0\n    for item in items:\n        if item.price > limit:\n            total += _near(item.price * item.count)\n    return total\n");
    let new = fixed(&[("p/__init__.py", ""), ("p/a.py", &page("cost")), ("p/b.py", &format!("{}\n\ndef show(items):\n    return cost(items, 2)\n", page("cost")))]).unwrap();
    let all: String = new.values().map(String::as_str).collect();
    assert_eq!((all.matches("def _near").count(), all.matches("RATE = 3").count()), (1, 1), "{new:?}");
}

#[test]
fn a_guard_that_returns_goes_with_what_it_guards() {
    let read = "        try:\n            length = int(self.headers.get('Content-Length') or '0')\n        except ValueError:\n            length = 0\n        if length <= 0 or length > LIMIT:\n            self.answer(400, 'bad length')\n            return\n";
    let post = |n: &str, end: &str| format!("    def {n}(self):\n        if self.closed:\n            self.answer(404, '{n}')\n            return\n{read}{end}\n\n");
    let source = format!("LIMIT = 100\n\n\nclass Door:\n{}{}", post("orders", "        self.answer(200, self.rfile.read(length))"), post("money", "        body = self.rfile.read(length)\n        self.answer(201, body.strip())"));
    let new = one("a.py", &source);
    assert_eq!((new.matches("bad length").count(), new.matches(" is None:\n            return\n").count()), (1, 2), "{new}");
    assert!(new.contains("            self.answer(400, 'bad length')\n            return None\n        return length\n"), "{new}");
}

#[test]
fn a_guard_that_skips_a_turn_goes_with_what_it_guards() {
    let said: String = ["row.id", "shops.length", "rows.length", "row.day", "row.town", "row.owner", "row.until", "row.since", "row.by"].iter().map(|w| format!("      log('no shop', {w})\n")).collect();
    let same = format!("    const shop = shops.find((s) => s.id === row.shop)\n    if (!shop) {{\n{said}      continue\n    }}\n");
    let source = format!("import {{ log }} from './log.mjs'\n\nexport function names(rows, shops) {{\n  const out = []\n  for (const row of rows) {{\n{same}    out.push(shop.name)\n  }}\n  return out\n}}\n\nexport function towns(rows, shops) {{\n  const seen = new Set()\n  for (const row of rows) {{\n{same}    seen.add(shop.town)\n  }}\n  return [...seen]\n}}\n");
    let new = one("a.mjs", &source);
    assert_eq!((new.matches("'no shop', row.id").count(), new.matches("if (!shop) {\n      continue\n    }\n").count(), new.matches("return null").count()), (1, 2, 1), "{new}");
}

#[test]
fn a_guard_that_gives_what_may_be_nothing_stays() {
    let same = "    row = table.get(key)\n    if key in closed:\n        note('closed', key)\n        note('left', len(table))\n        return ''\n    note('open', key)\n";
    let new = fixed(&[("a.py", &format!("def first(table, key, closed):\n{same}    return str(row)\n\n\ndef second(table, key, closed):\n{same}    return repr(row).upper()\n"))]);
    assert!(new.as_ref().map_or(true, |n| !n["a.py"].contains(" is None")), "{new:?}");
}

#[test]
fn a_new_function_of_python_says_its_types() {
    let part = |n: &str, end: &str| format!("def {n}(base: Path, key: str) -> dict:\n    folder = base / key\n    folder.mkdir(parents=True)\n    found = []\n    for child in folder.iterdir():\n        if child.name.endswith('.json'):\n            found.append(child.name.strip())\n    found.sort()\n    return {{'{end}': found, 'n': len(found)}}\n\n\n");
    let new = one("a.py", &format!("from pathlib import Path\n\n\n{}{}", part("first", "a"), part("second", "b")));
    let head = new.lines().find(|l| l.starts_with("def _")).unwrap();
    assert!(head.contains("(base: Path, key: str) -> list[str]:"), "{new}");
}

#[test]
fn what_the_rest_starts_from_stays_there() {
    let part = |n: &str, list: &str, more: &str| format!("def {n}(run, names):\n    done = call_unit(run, 'reload')\n    if done.code != 0:\n        detail = (done.err or done.out or '')[-300:]\n        note(detail, 1)\n        note(detail, 2)\n        raise ValueError(f'reload failed: {{detail}}')\n    {list} = []\n    for name in names:\n{more}        {list}.append(call_unit(run, '{n}', name))\n    return {list}\n\n\n");
    let new = one("a.py", &format!("{}{}", part("enable", "on", ""), part("restart", "again", "        if not is_active(run, name):\n            continue\n")));
    assert!(new.contains("    on = []\n") && new.contains("    again = []\n") && !new.contains("on = _"), "{new}");
}

#[test]
fn a_test_keeps_the_copy_it_checks_with() {
    let new = fixed(&[
        ("p/__init__.py", ""),
        ("p/a.py", &format!("import os\n\nROOT = os.sep\n\n\ndef cost(items, limit):{TOTAL}")),
        ("p/test_a.py", &format!("from p.a import ROOT\n\n\ndef expected(items, limit):{TOTAL}\n\ndef test_cost():\n    assert expected([], 1) == 0, ROOT\n")),
    ]);
    assert!(new.as_ref().is_err_and(|w| w.contains("its own copy")), "{new:?}");
}

#[test]
fn a_function_inside_what_holds_it_is_not_called_by_that_name() {
    let body = "  const keyFormats = ['pem-key', 'pkcs12'];\n  if (keyFormats.includes(data.format) && data.encryptPrivateKey && !data.password) {\n    return false;\n  }\n  if (data.format === 'jks-truststore' && !data.password) {\n    return false;\n  }\n  return true;\n";
    let schema = |name: &str, field: &str| format!("export const {name} = z.object({{\n  {field}: z.string(),\n  format: z.enum([\"pem\", \"pkcs12\"]).default(\"pem\"),\n  password: z.string().min(8).optional(),\n  encryptPrivateKey: z.boolean().default(true),\n}}).refine((data) => {{\n{body}}});\n");
    let source = format!("import {{ z }} from \"zod\";\n\n{}{}", schema("downloadCertificateSchema", "id"), schema("bulkDownloadCertificatesSchema", "certificateIds"));
    // The name holds an object and the callback inside it: replacing the
    // other callback by a call to that name would not run.
    match fixed(&[("schemas.ts", &source)]) {
        Ok(out) => assert!(!out["schemas.ts"].contains("return downloadCertificateSchema(data);"), "{out:?}"),
        Err(why) => assert!(why.contains("`downloadCertificateSchema` is what holds it, not the function"), "{why}"),
    }
    // Bound to itself, a call to it is written as before.
    let direct = |name: &str| format!("export const {name} = (data) => {{\n{body}}};\n");
    let new = one("schemas.ts", &format!("{}{}", direct("checkFormat"), direct("checkBulk")));
    assert!(new.contains("return checkFormat(data);"), "{new}");
}

#[test]
fn what_takes_several_lines_is_not_an_argument() {
    let part = |n: &str, what: &str| format!("def {n}(base, key):\n    row = base.read(\n        'SELECT id, {what},'\n        ' FROM all_of_them',\n        key,\n    )\n    base.note(row, 1)\n    base.note(row, 2)\n    base.note(row, 3)\n    if not row:\n        return None\n    return dict(row)\n\n\n");
    if let Ok(new) = fixed(&[("a.py", &format!("{}{}", part("first", "name"), part("second", "size")))]) {
        assert_eq!(new["a.py"].matches("base.read(").count(), 2, "{new:?}");
    }
}

#[test]
fn what_is_set_again_before_it_is_read_is_not_given() {
    let part = |n: &str, end: &str| format!("def {n}(args, log):\n    path = args.root + '/x'\n    log.start(path)\n    log.note(args.name)\n    log.note(args.size)\n    log.note(args.kind)\n    log.stop(path)\n    path = '{end}'\n    return log.close(path)\n\n\n");
    let new = one("a.py", &format!("{}{}", part("first", "a"), part("second", "b")));
    assert!(!new.contains("path = _"), "{new}");
}

#[test]
fn what_a_browser_receives_stays_in_its_function() {
    let part = |n: &str| format!("  await page.evaluate(async () => {{\n    const db = open('{n}');\n    const all = db.read('days');\n    all.sort();\n    all.reverse();\n    window.first = all[0];\n    window.count = all.length;\n    db.close();\n  }});\n");
    let why = fixed(&[("a.js", &format!("export async function one(page) {{\n{}}}\n\nexport async function two(page) {{\n  page.wait();\n{}}}\n", part("a"), part("a")))]);
    if let Ok(new) = why {
        assert_eq!(new["a.js"].matches("evaluate").count(), 1, "{new:?}");
    }
}

#[test]
fn a_new_function_is_named_after_what_it_does() {
    let sums = ["red", "green", "blue", "cyan", "black", "white", "grey"].map(|k| format!("    day.{k} += items.{k};\n")).concat();
    let week = format!("export function week(rows, days) {{\n  const day = days.get('week');\n  for (const items of rows) {{\n{sums}  }}\n  days.keep(day);\n  return days.size;\n}}\n\n");
    let month = format!("export function month(list, log) {{\n  const kept = [];\n  while (list.more()) {{\n    const day = list.next();\n    const items = log.of(day.key, 3);\n    if (!items) continue;\n{sums}    kept.push(day.key);\n  }}\n  return kept.sort().join(', ');\n}}\n");
    let new = one("a.js", &format!("{week}{month}"));
    assert!(new.contains("function addItemsToDay("), "{new}");
}

#[test]
fn swift_keeps_the_external_label_when_delegating() {
    let body = |name: &str| format!("func {name}(value x: Int) -> Int {{\n    var result = x + 1\n    result *= 3\n    result += 5\n    result -= x\n    result /= 2\n    result *= 7\n    return result\n}}\n\n");
    let new = one("a.swift", &(body("one") + &body("two")));
    assert_eq!(new.matches("result *= 7").count(), 1, "{new}");
    assert!(new.contains("(value: x)"), "{new}");
}

/// `var key = key`: the value is the parameter, not the variable that it makes.
#[test]
fn a_variable_made_from_a_parameter_of_its_name_is_given_it() {
    let swift = |name: &str, from: &str, to: &str| format!("    static func {name}(key: [Int], {from}: [Int]) -> [Int] {{\n        var {to} = [Int]()\n        var {from} = {from}\n        var key = key\n        key.append(3)\n        {from}.append(key.count)\n        for one in {from} {{\n            let mixed = one * 2 + key[0]\n            {to}.append(mixed)\n            {to}.append(mixed - key[1])\n        }}\n        return {to}\n    }}\n\n");
    let source = format!("struct Box {{\n{}{}}}\n", swift("seal", "plain", "sealed"), swift("open", "sealed", "plain"));
    // Refused by the execution, or right: never a function that is given nothing.
    let new = fixed(&[("a.swift", &source)]).map_or_else(|_| source.clone(), |mut new| new.remove("a.swift").unwrap());
    let given = new.lines().filter(|l| l.contains("return Self.") && l.contains("(key, ")).count();
    assert_eq!(given, if new.matches("mixed = ").count() == 1 { 2 } else { 0 }, "{new}");
}

const READING: &str = "
    let lines = text.split(separator: \"\\n\")
    var total = 0
    for line in lines {
        guard let price = Int(line) else { throw Broken.line }
        if price > limit { total += price * 2 }
    }
    return total
}
";

#[test]
fn swift_says_that_a_call_may_throw() {
    let new = one("a.swift", &format!("enum Broken: Error {{ case line }}\n\nfunc cost(of text: String, limit: Int) throws -> Int {{{READING}\nfunc price(_ text: String, limit: Int) throws -> Int {{{READING}"));
    let one = new.contains("return try cost(of: text, limit: limit)") || new.contains("return try price(text, limit: limit)");
    assert!(one, "{new}");
}

#[test]
fn swift_files_of_a_module_see_each_other() {
    let of = |head: &str| format!("import Foundation\n\n{head}func cost(_ text: String, limit: Int) throws -> Int {{{READING}\n");
    let files = [
        ("Sources/Shop/Broken.swift", "enum Broken: Error { case line }\n".to_owned()),
        ("Sources/Shop/A.swift", of("")),
        ("Sources/Shop/B.swift", of("private ") + "func show(_ t: String) throws -> Int { try cost(t, limit: 3) }\n"),
    ];
    let new = fixed(&files.iter().map(|(p, s)| (*p, s.as_str())).collect::<Vec<_>>()).unwrap();
    assert!(!new["Sources/Shop/B.swift"].contains("func cost") && new["Sources/Shop/A.swift"].contains("func cost"), "{new:?}");
    let far = [("Package.swift", "// swift-tools-version: 5.9\nimport PackageDescription\nlet package = Package(name: \"Shop\")\n"), (files[0].0, files[0].1.as_str()), (files[1].0, files[1].1.as_str()), ("Sources/Till/B.swift", files[2].1.as_str())];
    let why = fixed(&far).unwrap_err();
    assert!(why.contains("two modules"), "{why}");
}

#[test]
fn swift_files_of_one_folder_see_each_other_without_a_package() {
    let of = |head: &str| format!("import Foundation\n\n{head}func cost(_ text: String, limit: Int) throws -> Int {{{READING}\n");
    let files = [
        ("app/Sources/Broken.swift", "enum Broken: Error { case line }\n".to_owned()),
        ("app/Sources/A.swift", of("")),
        ("app/Sources/B.swift", of("private ") + "func show(_ t: String) throws -> Int { try cost(t, limit: 3) }\n"),
    ];
    let new = fixed(&files.iter().map(|(p, s)| (*p, s.as_str())).collect::<Vec<_>>()).unwrap();
    assert!(!new["app/Sources/B.swift"].contains("func cost") && new["app/Sources/A.swift"].contains("func cost"), "{new:?}");
}

#[test]
fn swift_shares_the_steps_of_two_methods() {
    let steps = "        let url = folder.appendingPathComponent(name)\n        let data = try Data(contentsOf: url)\n        let text = String(decoding: data, as: UTF8.self)\n        let lines = text.split(separator: \"\\n\").map(String.init)\n        log(lines.count)\n        if lines.isEmpty {\n            log(0)\n        }\n        for line in lines {\n            log(line.count)\n        }\n        cache[name] = lines\n";
    let of = |keyword: &str| {
        format!("import Foundation\n\nfinal class Store {{\n    let folder: URL\n    var cache: [String: [String]] = [:]\n    init(folder: URL) {{ self.folder = folder }}\n\n    func log(_ n: Int) {{ print(n) }}\n\n    func first(name: String) throws {{\n{steps}        print(\"first\", name)\n    }}\n\n    {keyword}func second(name: String) throws {{\n{steps}        count(name)\n        print(\"second\")\n    }}\n\n    func count(_ name: String) {{ print(name.count) }}\n}}\n")
    };
    let new = one("a.swift", &of(""));
    assert_eq!(new.matches("appendingPathComponent").count(), 1, "{new}");
    assert_eq!(new.matches("try self.").count(), 2, "{new}");
    assert!(new.contains("(_ name: String) throws {"), "{new}");
}

#[test]
fn swift_leaves_views_where_they_are() {
    let rows = "            Text(\"One\").font(.title).padding(8)\n            Text(\"Two\").font(.body).padding(4)\n            Divider().padding(2)\n            Image(systemName: \"star\").resizable().frame(width: 20, height: 20)\n";
    let of = |name: &str, last: &str| format!("struct {name}: View {{\n    var body: some View {{\n        VStack {{\n{rows}            {last}\n        }}\n    }}\n}}\n\n");
    let source = format!("import SwiftUI\n\n{}{}", of("A", "Spacer()"), of("B", "Text(\"end\")"));
    assert!(fixed(&[("a.swift", &source)]).is_err());
}

#[test]
fn swift_leaves_what_a_version_or_a_type_decides() {
    let steps = "        let flags = Flags(rawValue: rule.rawValue)\n        let access = Access(flags, rule)\n        store.add(access)\n        store.sort()\n        store.save(name: rule.name)\n        print(store.count, access.size)\n        report(access)\n";
    let of = |name: &str| format!("    func {name}(rule: Rule) {{\n        guard #available(iOS 9.0, *) else {{ return }}\n        start(\"{name}\")\n{steps}    }}\n\n");
    let why = fixed(&[("a.swift", &format!("final class Table {{\n{}{}}}\n", of("a"), of("b")))]).unwrap_err();
    assert!(why.contains("versions of the system"), "{why}");
    // `Json` compares with what is written `true`, not with a `Bool`.
    let of = |name: &str, x: &str, y: &str| format!("    func {name}() {{\n        let l: Json = {x}\n        let r = Json({y})\n        check(l > r)\n        check(l > {x})\n        check(r > {y})\n        check(r.size > l.size)\n        check(r.name)\n        check(l.name)\n    }}\n\n");
    let source = format!("final class Tests {{\n{}{}}}\n", of("a", "true", "false"), of("b", "false", "true"));
    if let Ok(new) = fixed(&[("a.swift", &source)]) {
        panic!("{new:?}");
    }
}

#[test]
fn swift_does_not_change_a_copy() {
    let steps = "        for name in names.sorted() {\n            let parts = name.split(separator: \" \")\n            if parts.count > 1 { rows.append(parts.joined(separator: \"-\")) }\n        }\n        rows.append(\"end\")\n        print(rows.count, names.count)\n";
    let of = |name: &str, more: &str| format!("    func {name}(names: [String]) -> [String] {{\n        var rows: [String] = []\n        {more}\n{steps}        {more}\n        return rows\n    }}\n\n");
    let source = format!("struct Table {{\n{}{}}}\n", of("a", "print(1)"), of("b", "print(\"b\", names)"));
    if let Ok(new) = fixed(&[("a.swift", &source)]) {
        let new = &new["a.swift"];
        assert!(!new.contains("_ rows"), "{new}");
    }
}

#[test]
fn java_says_what_may_be_thrown_and_in_which_class() {
    let read = |n: &str, last: &str| format!("    String {n}(Path path, int size) throws IOException {{\n        StringBuilder out = new StringBuilder();\n        for (String line : Files.readAllLines(path)) {{\n            String kept = line.trim();\n            if (kept.length() > size) {{\n                out.append(kept).append(';');\n            }}\n        }}\n        out.append(\"end\");\n        out.append(size);\n        return out.{last};\n    }}\n\n");
    let source = format!("package a;\n\nimport java.io.IOException;\nimport java.nio.file.Files;\nimport java.nio.file.Path;\n\nclass A {{\n{}{}}}\n", read("one", "toString()"), read("two", "reverse().toString()"));
    let new = one("A.java", &source);
    assert_eq!(new.matches("line.trim()").count(), 1, "{new}");
    assert_eq!(new.matches("throws IOException").count(), 3, "{new}");
    assert!(new.contains("private static StringBuilder "), "{new}");
}

#[test]
fn a_private_method_of_java_goes() {
    let sum = |n: &str, v: &str| format!("    private int {n}(java.util.List<Integer> rows, int limit) {{\n        int {v} = 0;\n        for (int row : rows) {{\n            if (row > limit) {{\n                {v} += row * 2;\n            }} else {{\n                {v} -= row;\n            }}\n        }}\n        return {v} / 3;\n    }}\n\n");
    let new = one("A.java", &format!("class A {{\n{}{}    int show(java.util.List<Integer> rows) {{\n        return again(rows, 3);\n    }}\n}}\n", sum("cost", "total"), sum("again", "result")));
    assert!(!new.contains("again"), "{new}");
    assert!(new.contains("return cost(rows, 3);"), "{new}");
}

#[test]
fn a_private_function_of_kotlin_goes() {
    let sum = |n: &str, v: &str| format!("private fun {n}(rows: List<Int>, limit: Int): Int {{\n    var {v} = 0\n    for (row in rows) {{\n        if (row > limit) {{\n            {v} += row * 2\n        }} else {{\n            {v} -= row\n        }}\n    }}\n    return {v} / 3\n}}\n\n");
    let new = one("a.kt", &format!("package a\n\n{}{}fun show(rows: List<Int>): Int = again(rows, 3)\n", sum("cost", "total"), sum("again", "result")));
    assert!(!new.contains("again"), "{new}");
    assert!(new.contains("fun show(rows: List<Int>): Int = cost(rows, 3)"), "{new}");
}

#[test]
fn a_file_of_kotlin_imports_the_one_that_stays() {
    let sum = |v: &str| format!("fun cost(rows: List<Int>, limit: Int): Int {{\n    var {v} = 0\n    for (row in rows) {{\n        if (row > limit) {{\n            {v} += row * 2\n        }} else {{\n            {v} -= row\n        }}\n    }}\n    return {v} / 3\n}}\n");
    let b = format!("package shop.show\n\nimport kotlin.math.max\n\nprivate {}\nfun show(rows: List<Int>): Int = max(1, cost(rows, 3))\n", sum("result"));
    let new = fixed(&[("shop/price/Cost.kt", &format!("package shop.price\n\n{}", sum("total"))), ("shop/show/Show.kt", &b)]).unwrap();
    let new = &new["shop/show/Show.kt"];
    assert!(new.contains("import shop.price.cost\n") && !new.contains("private fun"), "{new}");
}

#[test]
fn values_that_differ_in_kotlin_become_parameters() {
    let read = |n: &str, last: &str| format!("fun {n}(names: List<String>, size: Int): String {{\n    val out = StringBuilder()\n    for (name in names) {{\n        val kept = name.trim()\n        if (kept.length > size) {{\n            out.append(kept).append({last})\n        }}\n    }}\n    out.append(\"end\")\n    out.append(size)\n    return out.toString()\n}}\n\n");
    let new = one("a.kt", &format!("package a\n\n{}{}", read("one", "\";\""), read("two", "\",\"")));
    assert_eq!(new.matches("name.trim()").count(), 1, "{new}");
    assert!(new.contains(": String)") || new.contains(": String,"), "{new}");
}

/// `isSubset(of: Set(other))` in `isSubset(of: some Sequence)` is another function.
#[test]
fn an_overload_is_not_a_recursion() {
    let of = |name: &str| format!("    func {name}(_ other: Bag) -> Bool {{\n        return other.size > size\n    }}\n\n    func {name}(other: [Int], limit: Int) -> Bool {{\n        var bag = Bag()\n        for n in other {{\n            if n < limit {{ bag.insert(n) }}\n        }}\n        bag.sort()\n        bag.trim(limit)\n        return self.{name}(bag)\n    }}\n\n");
    let source = format!("struct Bag {{\n    var size = 0\n{}{}}}\n", of("isSubset"), of("isStrictSubset").replace("> size", ">= size"));
    if let Ok(new) = fixed(&[("a.swift", &source)]) {
        let new = &new["a.swift"];
        assert!(new.contains("self.isSubset(bag)") && new.contains("self.isStrictSubset(bag)"), "{new}");
    }
    let java = |name: &str| format!("    boolean {name}(Bag other) {{\n        return other.size > size;\n    }}\n\n    boolean {name}(int[] other, int limit) {{\n        Bag bag = new Bag();\n        for (int n : other) {{\n            if (n < limit) {{ bag.insert(n); }}\n        }}\n        bag.sort();\n        bag.trim(limit);\n        return {name}(bag);\n    }}\n\n");
    let source = format!("class Bag {{\n    int size = 0;\n{}{}}}\n", java("inside"), java("strictly").replace("> size", ">= size"));
    if let Ok(new) = fixed(&[("Bag.java", &source)]) {
        let new = &new["Bag.java"];
        assert!(new.contains("inside(bag)") && new.contains("strictly(bag)"), "{new}");
    }
}

#[test]
fn swift_leaves_what_says_where_it_is() {
    let of = |name: &str| format!("func {name}(value x: Int) -> Int {{\n    var result = x + 1\n    result *= 3\n    result += 5\n    log(result, #function)\n    result -= x\n    result /= 2\n    result *= 7\n    return result\n}}\n\n");
    let why = fixed(&[("a.swift", &(of("one") + &of("two")))]).unwrap_err();
    assert!(why.contains("#function"), "{why}");
}

const CHECKS: &str = "        let first = read(\"a\", 1)\n        XCTAssertEqual(try first.value(), 12)\n        XCTAssertEqual(try first.other(), 13)\n        let second = read(\"b\", 2)\n        XCTAssertEqual(try second.value(), 14)\n        XCTAssertEqual(try second.other(), 15)\n        print(first, second)\n";

/// What an assertion computes itself does not leave the function around it.
#[test]
fn swift_does_not_throw_what_an_assertion_keeps() {
    let of = |name: &str| format!("    func {name}() {{\n        print(\"{name}\")\n{CHECKS}        done(\"{name}\", 1)\n    }}\n\n");
    let new = one("a.swift", &format!("import XCTest\n\nfinal class Tests: XCTestCase {{\n{}{}}}\n", of("testA"), of("testB")));
    assert_eq!(new.matches("first.other()").count(), 1, "{new}");
    assert!(!new.contains("throws") && !new.contains("try self."), "{new}");
}

/// Written for two types, the function would have neither.
#[test]
fn swift_leaves_what_belongs_to_the_object() {
    let of = |name: &str| format!("final class {name}: Base {{\n    func open(name: String) {{\n        print(\"{name}\")\n        observers.append(name)\n        observers.sort()\n        for one in observers where one.isEmpty {{\n            clear(one)\n            print(one, name)\n        }}\n        print(observers.count, name)\n        print(\"end\", name)\n    }}\n}}\n\n");
    let source = of("A") + &of("B");
    let new = fixed(&[("a.swift", &source)]);
    assert!(new.is_err() || !new.as_ref().unwrap()["a.swift"].contains("\nprivate func"), "{new:?}");
}

#[test]
fn swift_leaves_the_loop_that_has_a_name() {
    let of = |name: &str| format!("func {name}(rows: [[Int]]) -> Int {{\n    var total = 0\n    outer: for row in rows {{\n        print(\"{name}\", row)\n        for n in row {{\n            switch n {{\n            case 0: break outer\n            case 1: total += 1\n            case 2: total += n * 2\n            default: print(n, row.count)\n            }}\n            print(\"seen\", n, total)\n            total += row.count\n        }}\n        print(\"{name}\", total)\n    }}\n    return total\n}}\n\n");
    if let Ok(new) = fixed(&[("a.swift", &(of("one") + &of("two").replace("return total", "return total + 1")))]) {
        let new = &new["a.swift"];
        assert!(new.find("outer: for").is_some_and(|i| i < new.find("break outer").unwrap()), "{new}");
        assert_eq!(new.matches("outer: for").count(), new.matches("break outer").count(), "{new}");
    }
}

/// The compiler only builds what follows for the versions that pass there.
#[test]
fn swift_leaves_a_guard_of_versions_where_it_is() {
    let of = |name: &str| format!("    func {name}() throws {{\n        guard #available(macOS 13.0, iOS 16.0, watchOS 9.0, tvOS 16.0, *) else {{\n            throw XCTSkip(\"Skipped due to Clock/Instant/Duration availability\")\n        }}\n        let {name}{name} = make(\"{name}\", n: 1)\n        {name}{name}.check(\"{name}\")\n    }}\n\n");
    let source = format!("import XCTest\n\nfinal class Tests: XCTestCase {{\n{}{}{}{}{}}}\n", of("a"), of("b"), of("c"), of("d"), of("e"));
    if let Ok(new) = fixed(&[("a.swift", &source)]) {
        assert_eq!(new["a.swift"].matches("guard #available").count(), 5, "{new:?}");
    }
}

/// `= #function` in the head of what is called.
#[test]
fn swift_leaves_what_asks_who_calls_it() {
    let of = |name: &str| format!("    func {name}() throws {{\n        let made = try Shell(name: \"zsh\").script(for: \"base\")\n        try expect(actual: made, kind: \"zsh\")\n        let other = try Shell(name: \"bash\").script(for: \"base\")\n        try expect(actual: other, kind: \"bash\")\n        try expect(actual: made + other, kind: \"both\")\n        print(made, other)\n        {name}()\n    }}\n\n");
    let helper = "func expect(actual: String, kind: String, test: String = #function) throws {\n    try actual.write(toFile: test + kind, atomically: true, encoding: .utf8)\n}\n\n";
    let why = fixed(&[("a.swift", &format!("{helper}final class Tests {{\n{}{}}}\n", of("first"), of("second")))]).unwrap_err();
    assert!(why.contains("looks at who calls it"), "{why}");
}

/// Inferred, `Node` is only `Tree.Node` outside of `Tree`.
#[test]
fn swift_says_no_type_that_is_not_seen_there() {
    let tree = "enum Tree {}\n\nextension Tree {\n    struct Node {\n        let size: Int\n    }\n\n    static func parse(_ bytes: [UInt8]) throws -> Node {\n        return Node(size: bytes.count)\n    }\n}\n\nextension Tree.Node {\n    func half() -> Int { size / 2 }\n}\n\n";
    let of = |name: &str, text: &str| format!("    func {name}() throws {{\n        let text = \"{text}\"\n        let data = Data(base64Encoded: text)!\n        let bytes = Array(data)\n        print(text.count, bytes.count, data.count)\n        let parsed = try Tree.parse(bytes)\n        {name}(parsed)\n        check(\"{name}\", parsed.half())\n    }}\n\n");
    if let Ok(new) = fixed(&[("a.swift", &format!("import Foundation\n\n{tree}final class Tests {{\n{}{}}}\n", of("a", "BgJWhw=="), of("b", "AgkB")))]) {
        assert!(!new["a.swift"].contains("-> Node {\n        let"), "{new:?}");
    }
}

/// A date asked of a page would make who asks load all that the page loads.
#[test]
fn a_file_does_not_load_what_it_has_no_use_for() {
    let day = "export function dayOf(at) {\n  const d = new Date(at)\n  const month = String(d.getMonth() + 1).padStart(2, '0')\n  const day = String(d.getDate()).padStart(2, '0')\n  return `${d.getFullYear()}-${month}-${day}`\n}\n";
    let small = "export const one = (x) => x + 1\n";
    let user = "import { dayOf } from './report.js'\n\nexport const today = () => dayOf(Date.now())\n";
    let report = format!("import {{ draw }} from 'pdf-kit'\nimport {{ one }} from './one.js'\nimport {{ two }} from './two.js'\n\n{day}\nexport const report = (at) => draw(dayOf(at), one(1), two(2))\n");
    let backup = format!("{}\nexport const backup = (at) => ({{ name: dayOf(at) }})\n", day.replace("export ", ""));
    let two = small.replace("one", "two");
    let files = [("src/report.js", report.as_str()), ("src/backup.js", &backup), ("src/one.js", small), ("src/two.js", &two), ("src/today.js", user)];
    if let Ok(new) = fixed(&files) {
        assert!(!new["src/backup.js"].contains("./report.js"), "{new:?}");
    }
}

/// What `out` sets in a call before the statements is given to them.
#[test]
fn csharp_gives_what_a_call_has_set() {
    let one = |name: &str, v: &str| format!("        public object {name}(string text)\n        {{\n            object number;\n            bool ok = Read(text, out decimal {v});\n            if (ok)\n            {{\n                number = Boxed.Get({v});\n            }}\n            else\n            {{\n                throw Error(\"not a decimal\", text);\n            }}\n            Log(number);\n            return number;\n        }}\n");
    let file = format!("namespace A\n{{\n    public class Reader\n    {{\n{}\n{}    }}\n}}\n", one("First", "value"), one("Second", "d").replace("Log", "Trace").replace("Read(text", "Scan(text, 3"));
    if let Ok(new) = fixed(&[("Reader.cs", &file)]) {
        let new = &new["Reader.cs"];
        let given = new.lines().any(|l| l.contains("private") && l.contains("decimal value"));
        assert!(given && new.contains("value);"), "{new}");
    }
}

/// Two classes: the function outside of them takes what it reads of each.
#[test]
fn python_gives_what_is_read_of_the_object() {
    let class = |name: &str, last: &str| format!("class {name}:\n    def matches(self, scope, match):\n        found = match.groupdict()\n        for key, value in found.items():\n            found[key] = self.readers[key].convert(value)\n        path_params = dict(scope.get(\"path_params\", {{}}))\n        path_params.update(found)\n        {last}\n");
    let file = format!("{}\n\n{}", class("Route", "return self.take(path_params)"), class("Mount", "return [path_params, self.name]"));
    let new = fixed(&[("routing.py", &file)]).unwrap();
    assert!(new["routing.py"].contains("self.readers)") && !new["routing.py"].contains("(self, scope, match, "), "{new:?}");
}

/// Two identical functions that read the file beside them read two files.
#[test]
fn what_is_read_beside_the_file_is_not_shared() {
    let cases = [
        ("ts", "import { readFileSync } from 'node:fs';\nimport { fileURLToPath } from 'node:url';\nexport function version(): string {\n  const file = fileURLToPath(new URL('./rules.json', import.meta.url));\n  const data = JSON.parse(readFileSync(file, 'utf8'));\n  if (!data.version) {\n    return '0.0.0';\n  }\n  return String(data.version);\n}\n"),
        ("ts", "import { readFileSync } from 'node:fs';\nconst here = import.meta.url;\nexport function version(): string {\n  const file = new URL('./rules.json', here);\n  const data = JSON.parse(readFileSync(file, 'utf8'));\n  if (!data.version) {\n    return '0.0.0';\n  }\n  return String(data.version);\n}\n"),
        ("js", "const fs = require('node:fs');\nfunction version(name) {\n  const file = require.resolve('./rules.json');\n  const data = JSON.parse(fs.readFileSync(file, 'utf8'));\n  if (!data[name]) {\n    return '0.0.0';\n  }\n  return String(data[name]);\n}\nmodule.exports = { version };\n"),
        ("py", "import json\nfrom pathlib import Path\n\n\ndef version(name):\n    file = Path(__file__).with_name('rules.json')\n    data = json.loads(file.read_text())\n    if name not in data:\n        return '0.0.0'\n    return str(data[name])\n"),
        ("php", "<?php\nfunction version(string $name): string\n{\n    $data = json_decode(file_get_contents(__DIR__ . '/rules.json'), true);\n    if (!isset($data[$name])) {\n        return '0.0.0';\n    }\n    $found = trim($data[$name]);\n    return strtolower($found);\n}\n"),
        ("rb", "def version(name)\n  data = JSON.parse(File.read(File.join(__dir__, 'rules.json')))\n  if !data.key?(name)\n    return '0.0.0'\n  end\n  found = data[name].strip\n  found.downcase\nend\n"),
        ("rs", "pub fn version(name: &str) -> String {\n    let data = include_str!(\"rules.txt\");\n    for line in data.lines() {\n        if line.starts_with(name) {\n            return line.trim().to_string();\n        }\n    }\n    String::from(\"0.0.0\")\n}\n"),
        ("go", "package rules\n\nimport (\n\t\"os\"\n\t\"path/filepath\"\n\t\"runtime\"\n)\n\nfunc Version(name string) string {\n\t_, file, _, ok := runtime.Caller(0)\n\tif !ok {\n\t\treturn \"0.0.0\"\n\t}\n\tdata, err := os.ReadFile(filepath.Join(filepath.Dir(file), name))\n\tif err != nil {\n\t\treturn \"0.0.0\"\n\t}\n\treturn string(data)\n}\n"),
        ("cs", "using System.IO;\nusing System.Reflection;\nnamespace A\n{\n    public static class Rules\n    {\n        public static string Version(string name)\n        {\n            var at = Path.GetDirectoryName(Assembly.GetExecutingAssembly().Location);\n            var data = File.ReadAllText(Path.Combine(at, name));\n            if (data.Length == 0)\n            {\n                return \"0.0.0\";\n            }\n            return data.Trim();\n        }\n    }\n}\n"),
        ("java", "public class Rules {\n    public static String version(String name) throws java.io.IOException {\n        java.io.InputStream in = Rules.class.getResourceAsStream(name);\n        if (in == null) {\n            return \"0.0.0\";\n        }\n        String text = new String(in.readAllBytes());\n        return text.trim();\n    }\n}\n"),
        ("kt", "fun version(name: String): String {\n    val found = Thread.currentThread().contextClassLoader.getResource(name)\n    if (found == null) {\n        return \"0.0.0\"\n    }\n    val text = found.readText()\n    return text.trim()\n}\n"),
        ("swift", "import Foundation\n\nfunc version(name: String) -> String {\n    let at = URL(fileURLWithPath: #file).deletingLastPathComponent()\n    let file = at.appendingPathComponent(name)\n    guard let text = try? String(contentsOf: file) else {\n        return \"0.0.0\"\n    }\n    return text.lowercased()\n}\n"),
    ];
    for (end, code) in &cases {
        let (a, b) = (format!("src/p/v.{end}"), format!("src/q/v.{end}"));
        let done = fixed(&[(&a, code), (&b, code), ("package.json", "{}"), ("go.mod", "module x\n"), ("Cargo.toml", "[package]\nname = \"x\"\n")]);
        // Two classes of C# and Java never share a function, whatever it reads.
        let apart = |why: &str| matches!(*end, "cs" | "java") && why.contains("two classes");
        // Each file may still say where it is.
        let given = |new: &BTreeMap<String, String>| new[&a].contains("(here)") && new[&b].contains("(here)");
        assert!(done.as_ref().is_ok_and(given) || done.as_ref().is_err_and(|why| why.contains("is not the same") || apart(why)), "{end}: {done:?}");
    }
    // What stops it is only that.
    let code = cases[0].1.replace("import.meta.url", "'file:///etc/x'");
    assert!(fixed(&[("src/p/v.ts", &code), ("src/q/v.ts", &code), ("package.json", "{}")]).is_ok());
}

#[test]
fn swift_does_not_take_a_member_out_of_its_class() {
    let class = |name: &str| format!("final class {name} {{\n    var observers = Bag()\n\n    func close() {{ observers.removeAll() }}\n\n    func leave(_ key: Key) -> Bool {{\n        if observers.removeKey(key) == nil {{\n            return false\n        }}\n\n        if observers.count == 0 {{\n            close()\n            return true\n        }}\n\n        return false\n    }}\n}}\n");
    let file = format!("{}\n{}", class("One"), class("Two"));
    let done = fixed(&[("Sources/A/Scope.swift", &file)]);
    assert!(done.is_err(), "{done:?}");
}

#[test]
fn kotlin_keeps_the_value_of_a_branch() {
    let branch = |t: &str| format!("            is {t} -> {{\n                val names = item.names + item.more.mapNotNull {{ it.name }}\n                val values = item.values + item.more.mapNotNull {{ it.value }}\n                names.zip(values)\n            }}\n");
    let file = format!("class Lock {{\n    fun pairs(item: Any): Pair<String, String>? {{\n        val found = when (item) {{\n{}{}            else -> throw IllegalStateException()\n        }}\n        return found.firstOrNull()\n    }}\n}}\n", branch("One"), branch("Two"));
    let done = fixed(&[("src/Lock.kt", &file)]);
    assert!(done.is_err(), "{done:?}");
}

/// The function would close it as it ends, and give it closed.
#[test]
fn what_the_end_of_a_function_closes_stays_there() {
    let ts = |last: &str| format!("test('{last}', async () => {{\n  const router = build();\n  const input = router.input({{ length: 3 }});\n  const wide = input.widen();\n  await using ctx = serve(router, wide);\n\n  expect(await ctx.client.{last}(1)).toBe('{last}');\n}});\n");
    let file = format!("{}\n{}", ts("one"), ts("two"));
    if let Ok(new) = fixed(&[("a.test.ts", &file)]) {
        assert_eq!(new["a.test.ts"].matches("await using ctx = serve").count(), 2, "{new:?}");
    }
    let cs = |name: &str, last: &str| format!("        public string {name}(string path)\n        {{\n            var full = Path.Combine(root, path);\n            var mode = Mode(full);\n            Check(full, mode);\n            using var file = Open(full, mode);\n            return file.{last}();\n        }}\n");
    let file = format!("namespace A\n{{\n    public class Files\n    {{\n        private string root;\n{}\n{}    }}\n}}\n", cs("One", "First"), cs("Two", "Last"));
    if let Ok(new) = fixed(&[("Files.cs", &file)]) {
        assert_eq!(new["Files.cs"].matches("using var file").count(), 2, "{new:?}");
    }
}

/// The same lines a third time in the file, that nobody reported.
#[test]
fn what_is_left_of_the_same_lines_goes_too() {
    let part = "    text = raw.strip()\n    if text.startswith('#'):\n        text = text[1:]\n    words = text.lower().split(',')\n    names = [w.strip() for w in words]\n";
    let far = "    out = []\n    for value in range(9):\n        out.append(value * 2)\n        print(value, out)\n    log(out)\n    out.reverse()\n";
    let file = format!("def one(raw):\n{part}    return names[0]\n\n\ndef two(raw):\n{part}    return len(names)\n\n\ndef three(raw):\n{far}{part}    return (names, out)\n");
    let new = fixed(&[("names.py", &file)]).unwrap();
    assert_eq!(new["names.py"].matches("raw.strip()").count(), 1, "{}", new["names.py"]);
}

/// Only its path is read: it is the path that is given.
#[test]
fn one_thing_of_an_object_is_given_alone() {
    let part = "    path_key = parts.path.strip('/')\n    found = table.get(path_key)\n    if found is None:\n        found = default_for(path_key)\n    log(path_key, found)\n";
    let file = format!("def one(parts, table):\n{part}    return found.first\n\n\ndef two(parts, table):\n{part}    return [found]\n");
    let new = fixed(&[("a.py", &file)]).unwrap();
    assert!(new["a.py"].contains("(parts.path, ") || new["a.py"].contains(", parts.path)"), "{}", new["a.py"]);
}

/// Imports held inside a function, which what follows the piece still reads,
/// stay in the function: the helper does not take them away.
#[test]
fn an_import_inside_a_function_stays_behind() {
    let head = "import logging\n\nlogger = logging.getLogger(__name__)\n\n\ndef load_groups():\n    return {}\n\n\ndef descendants(key, groups):\n    return set(groups.get(key, ()))\n\n\ndef write_index(path, data):\n    return path, data\n\n\n";
    let inside = "    from .store import load_items\n    from .store import make_entry\n    from .store import load_one\n    from .store import INDEX_FILE\n    groups = load_groups()\n    affected = descendants(key, groups)\n    affected.add(key)\n    total = sum(len(name) for name in affected)\n    label = f\"{key}:{total}\"\n    upper = label.upper()\n    result = {\"key\": key, \"label\": upper, \"count\": len(affected), \"names\": sorted(affected)}\n";
    let tail = |write: &str, more: &str| format!("{more}    from .state import _lock\n    with _lock:\n        items = load_items()\n        write_index(INDEX_FILE, {write}(key, result, items))\n");
    let ops = format!("{head}def sync_one(key):\n    \"\"\"Sync one thing.\"\"\"\n{inside}{}\n\ndef sync_two(key):\n    \"\"\"Sync the other thing.\"\"\"\n{inside}{}", tail("make_entry", ""), tail("load_one", "    affected.add(key)\n    logger.info(\"synced %s\", key)\n"));
    let store = "INDEX_FILE = \"index.json\"\n\n\ndef load_items():\n    return []\n\n\ndef make_entry(key, result, items):\n    return key\n\n\ndef load_one(key, result, items):\n    return key\n";
    let state = "from contextlib import nullcontext\n\n_lock = nullcontext()\n";
    let files = [("pkg/ops.py", ops.as_str()), ("pkg/store.py", store), ("pkg/state.py", state)];
    let new = fixed(&files).unwrap_or_else(|why| panic!("{why}"))["pkg/ops.py"].clone();
    // Each function keeps the imports its tail still reads.
    assert_eq!(new.matches("from .store import INDEX_FILE").count(), 2, "{new}");
    assert!(new.contains("write_index(INDEX_FILE, make_entry(") && new.contains("write_index(INDEX_FILE, load_one("), "{new}");
    // The helper, above the first of them, holds none of those imports.
    let helper = &new[..new.find("def sync_one").unwrap()];
    assert!(!helper.contains("from .store"), "{helper}");
    // Imports at the head of the file are untouched, and the piece is still shared.
    let ops = format!("from .store import INDEX_FILE, load_items, make_entry, load_one\n\n\n{head}def sync_one(key):\n{inside}{}\n\ndef sync_two(key):\n{inside}{}", tail("make_entry", ""), tail("load_one", "    affected.add(key)\n    logger.info(\"synced %s\", key)\n"));
    let inside_top = ops.replace("    from .store import load_items\n    from .store import make_entry\n    from .store import load_one\n    from .store import INDEX_FILE\n", "");
    let new = fixed(&[("pkg/ops.py", &inside_top), ("pkg/store.py", &store), ("pkg/state.py", &state)]).unwrap_or_else(|why| panic!("{why}"))["pkg/ops.py"].clone();
    assert_eq!(new.matches("from .store import INDEX_FILE").count(), 1, "{new}");
    assert!(new.contains("sync_one") && new.contains("sync_two"), "{new}");
}

/// Without it, the object has no such field.
#[test]
fn a_field_of_an_object_stays() {
    let field = "  endpoints: (build) => {\n    const all = build.query({ url: '/all', keep: 3 });\n    const one = build.query({ url: '/one', keep: 4 });\n    const last = build.query({ url: '/last', keep: 5 });\n    return { all, one, last };\n  },\n";
    let file = format!("import {{ create }} from './create';\n\nconst first = create({{\n  base: '/a',\n{field}}});\n\nconst second = create({{\n  base: '/b',\n{field}  again: true,\n}});\nrun(first, second);\n");
    if let Ok(new) = fixed(&[("a.js", &file)]) {
        assert!(new["a.js"].matches("endpoints").count() >= 2, "{}", new["a.js"]);
    }
}

/// `Reader` is made for one of the class below, and `Log` is not known above.
#[test]
fn what_the_class_above_cannot_write_stays_below() {
    let base = "namespace A\n{\n    public class Base\n    {\n        protected Reader reader;\n        public int Count() { return 1; }\n    }\n}\n";
    let below = |name: &str, code: &str| format!("using A.Tools;\n\nnamespace A\n{{\n    public class {name} : Base\n    {{\n        protected Reader Open()\n        {{\n            if (reader == null)\n            {{\n                {code}\n                reader.Start();\n                reader.Wait();\n            }}\n\n            return reader;\n        }}\n    }}\n}}\n");
    for code in ["reader = new Reader(this);", "reader = Log.Reader();"] {
        let done = fixed(&[("Base.cs", base), ("One.cs", &below("One", code)), ("Two.cs", &below("Two", code))]);
        assert!(done.as_ref().is_err() || !done.as_ref().unwrap()["Base.cs"].contains("Open()"), "{done:?}");
    }
}

/// Python reads the types of a method before its class is there.
#[test]
fn the_class_around_is_named_between_quotes() {
    let part = "        style: Style = self.__new__(Style)\n        style.color = self.color\n        style.back = self.back\n        style.bold = self.bold\n        style.marks = self.marks\n";
    let file = format!("class Style:\n    def copy(self) -> \"Style\":\n{part}        style.link = self.link\n        return style\n\n    def bare(self) -> \"Style\":\n{part}        style.link = None\n        return style\n");
    let new = one("style.py", &file);
    assert!(!new.contains("-> Style") && new.matches("style.bold = self.bold").count() == 1, "{new}");
}

/// A folder without `__init__.py`, and a program run from above it.
#[test]
fn python_imports_as_the_other_files_do() {
    let file = |n: &str| format!("import os\n\n\ndef cost(items, limit):{TOTAL}\n\ndef {n}(items):\n    return cost(items, len(os.sep))\n");
    let new = fixed(&[("main.py", "from lib.a import one\nfrom lib.b import two\n\nprint(one([]), two([]))\n"), ("lib/a.py", &file("one")), ("lib/b.py", &file("two"))]).unwrap();
    let all = format!("{}{}", new["lib/a.py"], new["lib/b.py"]);
    assert_eq!(all.matches("def cost").count(), 1, "{all}");
    assert!(all.contains("from lib.a import cost") || all.contains("from lib.b import cost"), "{all}");
}

/// `self.next()` in `B.Iterator` is not that of `A.Iterator`.
#[test]
fn swift_two_nested_types_of_one_name_are_two() {
    let of = |name: &str| format!("struct {name} {{\n    struct Iterator {{\n        var inner: Inner\n        mutating func next(_ n: Int) -> Int {{\n            let first = self.inner.next(n)\n            print(first, n)\n            self.inner.log(first)\n            return first + n\n        }}\n    }}\n}}\n\n");
    let new = fixed(&[("a.swift", &(of("A") + &of("B")))]);
    assert!(new.as_ref().is_err() || new.as_ref().unwrap()["a.swift"].matches("self.inner.next(n)").count() == 2, "{new:?}");
}

/// What the compiler of Swift refused in packages never seen before.
#[test]
fn swift_types_are_those_of_the_place() {
    let two = |head: &str, body: &str| {
        let of = |name: &str| format!("    func {name}(_ given: [Int]) {{\n{}\n    }}\n\n", body.replace("NAME", name));
        fixed(&[("a.swift", &format!("import XCTest\n\n{head}final class Tests: XCTestCase {{\n{}{}}}\n", of("testA"), of("testB")))]).map(|all| all["a.swift"].clone())
    };
    // `guard let` leaves no optional.
    let same = "        bag.fill(given)\n        bag.sort()\n        XCTAssertEqual(bag.count, given.count)\n        XCTAssertEqual(bag.first, given.first)\n        bag.log(given)\n";
    let new = two("final class Bag {}\n", &format!("        print(\"NAME\")\n        var maybe: Bag?\n        maybe = make(\"NAME\")\n        guard let bag = maybe else {{ return }}\n{same}        print(\"end NAME\", 1)")).unwrap();
    assert!(new.contains("bag: Bag,") || new.contains("bag: Bag)"), "{new}");
    // `Heap` alone is no type.
    let list = "        let heap: Heap = [\n            Item(value: 1, id: 1),\n            Item(value: 1, id: 2),\n            Item(value: 1, id: 3),\n            Item(value: 1, id: 4),\n        ]\n        print(\"NAME\", heap)";
    let new = two("struct Heap<T> {}\nextension Heap {\n    func one() {}\n}\nstruct Item {}\n", list);
    assert!(new.is_err() || !new.as_ref().unwrap().contains("-> Heap "), "{new:?}");
    // What `#if` declares.
    let new = two("", "        #if os(Linux)\n        let host = \"127.0.0.127\"\n        #else\n        let host = \"127.0.0.1\"\n        #endif\n        print(\"NAME\", host)");
    assert!(new.is_err(), "{new:?}");
    // Not every error is caught.
    let step = |what: &str| format!("        do {{\n            try user.{what}(given)\n        }} catch let error as TestError {{\n            XCTAssertEqual(error.text, \"{what}\")\n        }}\n");
    let of = |name: &str| format!("    func {name}(_ given: [Int]) throws {{\n        print(\"{name}\")\n{}{}{}        print(\"end {name}\", 1)\n    }}\n\n", step("create"), step("update"), step("delete"));
    let new = one("a.swift", &format!("import XCTest\n\nlet user = User()\n\nfinal class Tests: XCTestCase {{\n{}{}}}\n", of("testA"), of("testB")));
    assert!(new.contains("message: String") && new.contains(") throws {") && new.contains("try self."), "{new}");
}

/// Each of these was refused by the compiler in a package of the last measure.
#[test]
fn swift_leaves_what_only_its_place_allows() {
    let none = |head: &str, before: &str, body: &str, after: &str| {
        let of = |name: &str| format!("    {head}func {name}(_ given: [Int], _ message: String?) async throws {{\n        print(\"{name}\")\n        CALL\n{before}{body}{after}        CALL\n        print(\"end {name}\", 1)\n    }}\n\n").replace("CALL", if name == "testA" { "first(given)" } else { "second.run(given, 1)" }).replace("EACH", if name == "testA" { "every" } else { "other.each(1)" });
        let new = fixed(&[("a.swift", &format!("import XCTest\n\nfinal class Tests: XCTestCase {{\n{}{}}}\n", of("testA"), of("testB")))]);
        assert!(new.is_err(), "{new:?}");
    };
    let steps = "        var all = load(given)\n        all.append(contentsOf: given)\n        all.sort()\n        all.removeLast()\n        show(all, given.count)\n";
    none("", "", &format!("{steps}        if let message {{\n            show(message)\n        }}\n"), "");
    none("", "", &format!("{steps}        async let one: Void = send(all)\n"), "        CALL\n        await one\n");
    none("", "        guard CALL else {\n", &format!("{steps}        throw Late.now(given)\n"), "        }\n");
    none("", "        let a = EACH {\n", "        anyOf {\n            Role(\"admin\")\n            allOf {\n                Role(\"editor\")\n                Post(\"posts\")\n            }\n        }\n        Not(Role(\"banned\"))\n", "        }\n");
    none("", "        await EACH(of: Void.self) { all in\n", steps, "        }\n");
}

/// The comment one line above a function is its own, and the last of three equal lines is not left alone.
#[test]
fn c_leaves_a_comment_to_its_function() {
    let part = |n: &str| format!("/*\n * Read the {n} mark.\n */\n\nstatic int read_{n}(struct parser *p)\n{{\n    int start;\n    p->allowed = 1;\n    p->depth = p->depth + 1;\n    p->flags = p->flags | 4;\n    start = p->mark;\n    p->{n} = start;\n    return start + 1;\n}}\n\n");
    let file = format!("struct parser {{ int allowed, depth, flags, mark, open, close; }};\n\n{}{}", part("open"), part("close"));
    if let Ok(new) = fixed(&[("scan.c", &file)]) {
        assert!(new["scan.c"].contains("mark.\n */\n\nstatic int read_open("), "{}", new["scan.c"]);
    }
}

#[test]
fn python_says_what_its_stars_hold() {
    let part = "    if not decls:\n        decls = ('--version',)\n    attrs.setdefault('is_flag', True)\n    attrs.setdefault('eager', True)\n    attrs.setdefault('help', 'Show the version.')\n";
    let file = format!("def option(*decls: str, **attrs: int) -> None:\n    print(decls, attrs)\n\n\ndef one(name: str, *decls: str, **attrs: int) -> None:\n    print(name)\n{part}    option(*decls, **attrs)\n\n\ndef two(*decls: str, **attrs: int) -> None:\n    print(2)\n{part}    option(*decls, **attrs)\n");
    let new = one("a.py", &file);
    assert!(new.contains("decls: tuple[str, ...]") && new.contains("attrs: dict[str, int]"), "{new}");
}

/// `let start = pos` has the type that the class gives to `pos`.
#[test]
fn swift_reads_the_types_of_its_class() {
    let part = "        let start = pos\n        let last = input.count\n        advance(by: 2)\n        advance(by: 3)\n        check(start)\n        check(last)\n";
    let file = format!("final class Reader {{\n    private var pos: Int = 0\n    private var input: [UInt8]\n\n    init(_ input: [UInt8]) {{ self.input = input }}\n\n    func advance(by n: Int) {{ pos += n }}\n\n    func check(_ n: Int) {{ print(n) }}\n\n    func one() -> Int {{\n{part}        return last - start\n    }}\n\n    func two() -> Bool {{\n{part}        return start > last\n    }}\n}}\n");
    let new = fixed(&[("Sources/A/Reader.swift", &file)]).unwrap();
    assert!(new["Sources/A/Reader.swift"].contains("-> (start: Int, last: Int)") || new["Sources/A/Reader.swift"].contains("(Int, Int)"), "{new:?}");
}

/// Built into its callers, a function names only what they may name; and a comment is never opened.
#[test]
fn swift_gives_an_inlinable_function_what_it_may_call() {
    let part = "        let low = key.lowercased()\n        if low == \"class\" {\n            owner.markClass()\n        }\n        if low == \"id\" {\n            owner.markId()\n        }\n";
    let file = format!("public final class Attributes {{\n    @usableFromInline var owner: Owner\n    @usableFromInline var size: Int = 0\n\n    /**\n     Remove it.\n\n     **How:**\n\n     * by its key\n     */\n    @inlinable\n    public func remove(key: String) {{\n        size -= 1\n{part}        owner.markValue(key)\n    }}\n\n    @inlinable\n    public func add(key: String) {{\n        size += 1\n{part}        owner.markSource()\n    }}\n}}\n");
    let new = &fixed(&[("Sources/A/Attributes.swift", &file)]).unwrap()["Sources/A/Attributes.swift"];
    assert!(new.contains("    @usableFromInline\n    internal func "), "{new}");
    assert!(new.contains("     **How:**\n\n     * by its key\n     */\n    @inlinable\n    public func remove"), "{new}");
}

/// The type of a function may be a macro on the line above it.
#[test]
fn c_does_not_come_between_a_function_and_its_type() {
    let part = "    QUEUE_DEL(p, p->tokens);\n    STACK_DEL(p, p->indents);\n    STACK_DEL(p, p->keys);\n    STACK_DEL(p, p->states);\n    STACK_DEL(p, p->marks);\n    p->depth = 0;\n";
    let file = format!("/*\n * Start.\n */\n\nYAML_DECLARE(int)\nparser_start(struct parser *p)\n{{\n    p->open = 1;\n{part}    return p->open;\n}}\n\n/*\n * Stop.\n */\n\nYAML_DECLARE(int)\nparser_stop(struct parser *p)\n{{\n    p->open = 0;\n{part}    return p->last;\n}}\n");
    if let Ok(new) = fixed(&[("api.c", &file)]) {
        assert_eq!(new["api.c"].matches("YAML_DECLARE(int)\nparser_").count(), 2, "{}", new["api.c"]);
    }
}

/// What `#if` leaves out may use what is not there: so may the shared part.
#[test]
fn what_is_built_on_a_condition_stays_under_it() {
    let test = |name: &str, end: &str| format!("        public void {name}()\n        {{\n            var culture = new Culture(\"en\");\n            culture.Am = \"a\";\n            culture.Pm = \"p\";\n            culture.Dates = new Offset(12, 2);\n            culture.Check(3);\n            Show(culture, \"{end}\");\n        }}\n\n");
    let file = format!("namespace A\n{{\n    public class T\n    {{\n        public int First()\n        {{\n            return 1;\n        }}\n\n#if !NET20\n{}{}#endif\n    }}\n}}\n", test("One", "x"), test("Two", "y"));
    if let Ok(new) = fixed(&[("T.cs", &file)]) {
        assert!(new["T.cs"].find("#if").unwrap() < new["T.cs"].find("new Culture").unwrap(), "{}", new["T.cs"]);
    }
}

/// Each has its own answer for a machine: none of them is the value of all.
#[test]
fn what_cfg_chooses_is_not_shared() {
    let part = "    #[cfg(target_arch = \"aarch64\")]\n    {\n        let mut features = vec![];\n        let neon = cfg!(target_feature = \"neon\");\n        features.push(sign(neon, 1));\n        features.push(sign(neon, 2));\n        features.push(sign(neon, 3));\n        features.push(sign(neon, 4));\n        features\n    }\n    #[cfg(not(target_arch = \"aarch64\"))]\n    {\n        vec![]\n    }\n";
    let file = format!("fn sign(on: bool, n: u8) -> String {{\n    format!(\"{{on}}{{n}}\")\n}}\n\npub fn built() -> Vec<String> {{\n    note(1);\n{part}}}\n\npub fn running() -> Vec<String> {{\n    look(2);\n    look(3);\n{part}}}\n");
    assert!(fixed(&[("src/lib.rs", &file)]).is_err());
}

/// The words above the lines go with them; a field that is only read is only lent.
#[test]
fn a_comment_said_twice_goes_with_its_lines() {
    let part = "        // What was not seen yet.\n        let range = Range::new(self.last, upto);\n        let mut steps = Steps::new(self.config.term, range.start(), range.end());\n        steps.skip(self.config.first, 1);\n        steps.skip(self.config.second, 2);\n        steps.skip(self.config.third, 3);\n";
    let file = format!("pub struct Core {{ last: usize, config: Config }}\n\nimpl Core {{\n    pub fn after(&mut self, upto: usize) -> bool {{\n        self.last += 1;\n{part}        steps.any(self.last)\n    }}\n\n    pub fn other(&mut self, upto: usize) -> usize {{\n        self.last += 2;\n{part}        steps.count(7)\n    }}\n}}\n");
    match fixed(&[("src/lib.rs", &file)]) {
        Ok(new) => {
            let new = &new["src/lib.rs"];
            assert_eq!(new.matches("// What was not seen yet.").count(), 1, "{new}");
            assert_eq!(new.matches("(&mut self, upto: usize)").count(), 2, "{new}");
        }
        Err(why) => println!("{why}"),
    }
}

/// `ctx?: Context` may be given nothing, and a file that has all of a module takes no more of it.
#[test]
fn what_may_be_missing_says_so_and_the_whole_module_is_used() {
    let part = "  out.issues.push(code(1), ctx);\n  out.issues.push(code(2), ctx);\n  out.issues.push(code(3), ctx);\n  out.issues.push(code(4), ctx);\n  out.issues.push(code(5), ctx);\n  keep(out, ctx);\n";
    let file = format!("export function one(out: Payload, ctx?: Context) {{\n  first(out);\n{part}  return out;\n}}\n\nexport function two(out: Payload, ctx: Context) {{\n  second(out, 2);\n  third(out);\n{part}}}\n");
    let new = one("a.ts", &file);
    assert!(new.contains("ctx: Context | undefined"), "{new}");

    let rule = "  const count = Math.abs(n);\n  const last = count % 10;\n  const two = count % 100;\n  if (two >= 11 && two <= 19) {\n    return many;\n  }\n  if (last === 1) {\n    return one;\n  }\n  return last < 5 ? few : many;\n}\n";
    let locale = |n: &str| format!("import * as util from \"./util.js\";\n\nfunction {n}(n: number, one: string, few: string, many: string): string {{\n{rule}\nexport function say{n}(n: number) {{\n  return util.join({n}(n, \"a\", \"b\", \"c\"), {n}(n, \"d\", \"e\", \"f\"));\n}}\n");
    let new = fixed(&[("util.ts", "export function join(a: string, b: string): string {\n  return a + b;\n}\n"), ("be.ts", &locale("plural")), ("ru.ts", &locale("plural"))]);
    match new {
        Ok(new) => assert!(!new["ru.ts"].contains("import { "), "{new:?}"),
        Err(why) => println!("{why}"),
    }
}

/// What only tests use does not enter what they test; a declaration does not stay alone.
#[test]
fn what_tests_share_stays_with_them() {
    let part = "  const next = vi.fn();\n  const error = vi.fn();\n  const complete = vi.fn();\n  watch(next, error, complete);\n  watch(error, next, complete);\n  watch(complete, next, error);\n";
    let test = |n: &str| format!("import {{ observe }} from './types';\n\ntest('{n}', () => {{\n{part}  observe(next, '{n}');\n}});\n");
    if let Ok(new) = fixed(&[("src/types.ts", "export function observe(a: unknown, b: string) {\n  return [a, b];\n}\n"), ("src/a.test.ts", &test("a")), ("src/b.test.ts", &test("b"))]) {
        assert!(!new.get("src/types.ts").is_some_and(|t| t.contains("vi.fn")), "{new:?}");
    }
    let read = |n: &str, last: &str| format!("static int\n{n}(struct parser *parser)\n{{\n    token_t *token;\n\n    token = PEEK_TOKEN(parser);\n    if (!token) return 0;\n    return {last};\n}}\n\n");
    let file = ["use(token, 1)", "keep(token)", "drop(token, 2, 3)"].iter().enumerate().map(|(i, l)| read(&format!("read_{i}"), l)).collect::<String>();
    if let Ok(new) = fixed(&[("a.c", &file)]) {
        assert!(!new["a.c"].contains("token_t *token;\n\n    return"), "{}", new["a.c"]);
    }
}

/// The names of the shared lines would say `right` of what is on the left.
#[test]
fn the_other_side_is_not_given_under_this_name() {
    let part = |a: &str, b: &str| format!("    Node {a}Left = {a}.left;\n    Node {a}Right = {a}.right;\n    int {b} = {a}Right != null ? {a}Right.height : 0;\n    int {a}LeftHeight = {a}Left != null ? {a}Left.height : 0;\n    note({b}, 1);\n    note({a}LeftHeight, 2);\n    note({b}, 3);\n");
    let file = format!("class Tree {{\n  void one(Node right) {{\n{}    turn(1);\n  }}\n\n  void two(Node left) {{\n    first();\n{}    spin(2, 3);\n  }}\n}}\n", part("right", "rightRightHeight"), part("left", "leftRightHeight"));
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("Tree.java"), &file).unwrap();
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    for family in engine.copies(&state, &functions, true) {
        if let Ok(fix) = sci_fix::propose(&engine, &state, &functions, &family) {
            assert!(fix.doubt.is_some_and(|d| d.contains("opposite")), "{}", fix.diff);
        }
    }
}

/// What the code does not say is asked with the name, and written as it was told.
#[test]
fn a_type_that_the_code_does_not_say_is_asked() {
    let part = "    let line = input.trim_end_matches('x').split(';').next_back();\n    note(1, line);\n    note(2, line);\n    note(3, line);\n    note(4, line);\n    note(5, line);\n    let total = weigh::all(line, 7);\n";
    let file = format!("use weigh::read;\n\npub fn one(n: usize) -> usize {{\n    let input = read(n, 1);\n{part}    total.first(n)\n}}\n\npub fn two(n: usize) -> usize {{\n    let input = read(n, 2);\n    note(9, n);\n{part}    total.last(n)\n}}\n");
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/lib.rs"), &file).unwrap();
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    let project = sci_fix::Project::new(&engine, &state);
    let family = &engine.copies(&state, &functions, true)[0];
    let asked = project.propose(family).unwrap();
    assert_eq!(asked.open.as_ref().unwrap().types, ["input", "->"], "{}", asked.diff);
    assert!(asked.diff.contains("(input: TYPE_input) -> TYPE_result"), "{}", asked.diff);
    let why = project.propose_as(family, "last_weight").unwrap_err();
    assert!(why.contains("last_weight(input: <type>) -> <type>"), "{why}");
    let done = project.propose_as(family, "last_weight(input: &str) -> weigh::Total<'static, (u8, u8)>").unwrap();
    assert!(done.diff.contains("fn last_weight(input: &str) -> weigh::Total<'static, (u8, u8)> {"), "{}", done.diff);
    assert!(done.open.is_none(), "{done:?}");
    assert!(project.propose_as(family, "last_weight(input &str)").unwrap_err().contains("cannot be the name"));
}

/// Shown with a type to give, it would be refused whatever is given.
#[test]
fn no_type_is_asked_when_none_fits() {
    let part = "    let line = input.trim_end_matches('x').split(';').next_back();\n    note(1, line);\n    note(2, line);\n    note(3, line);\n    note(4, line);\n    note(5, line);\n    let total = weigh::all(line, 7);\n";
    let file = format!("use weigh::read;\n\npub fn one(n: usize) -> usize {{\n    let mut input = read(n, 1);\n{part}    total.first(n)\n}}\n\npub fn two(n: usize) -> usize {{\n    let input = read(n, 2);\n    note(9, n);\n{part}    total.last(n)\n}}\n");
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/lib.rs"), &file).unwrap();
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    let project = sci_fix::Project::new(&engine, &state);
    let why = project.propose(&engine.copies(&state, &functions, true)[0]).unwrap_err();
    assert!(why.contains("`input` is lent in one place and not in another"), "{why}");
}

/// `continue walk` goes on with a loop that a function does not see, and what
/// has no value yet cannot be given.
#[test]
fn a_label_or_a_missing_value_stops_it() {
    let part = "\t\tfor i := len(*skipped); i > 0; i-- {\n\t\t\tlast := (*skipped)[i-1]\n\t\t\t*skipped = (*skipped)[:i-1]\n\t\t\tif has(last.path, path) {\n\t\t\t\tpath = last.path\n\t\t\t\tcount = last.count\n\t\t\t\tcontinue walk\n\t\t\t}\n\t\t}\n";
    let file = format!("package a\n\nfunc find(path string, count int, skipped *[]node) int {{\nwalk:\n\tfor {{\n\t\tif start(path) {{\n{part}\t\t}}\n\t\tif other(path, 2) {{\n\t\t\tnote(path)\n{part}\t\t}}\n\t\treturn count\n\t}}\n}}\n");
    if let Ok(new) = fixed(&[("a.go", &file)]) {
        assert_eq!(new["a.go"].matches("continue walk").count(), 2, "{}", new["a.go"]);
    }
    let part = "                string number = text.ToString();\n                Note(number, 1);\n                Note(number, 2);\n                if (double.TryParse(number, out double d))\n                {\n                    found = Box(d);\n                }\n                else\n                {\n                    throw Fail(number);\n                }\n";
    let file = format!("class A\n{{\n    object Read(int kind, Text text)\n    {{\n        object found;\n        switch (kind)\n        {{\n            case 1:\n                found = 1;\n                break;\n            case 2:\n{part}                break;\n            default:\n                Note(text, 3);\n{part}                break;\n        }}\n        return found;\n    }}\n}}\n");
    if let Ok(new) = fixed(&[("A.cs", &file)]) {
        assert!(!new["A.cs"].contains("(found"), "{}", new["A.cs"]);
    }
}

/// What a class method takes out of itself is given the class too.
#[test]
fn a_part_of_class_methods_is_one() {
    let part = "        line = []\n        for piece in pieces:\n            found = piece.partition('x')\n            line.append(cls(found, 1))\n            line.append(cls(piece, 2))\n        note(line, 3)\n        note(line, 4)\n";
    let file = format!("class Part:\n    @classmethod\n    def split(cls, pieces):\n{part}        return line\n\n    @classmethod\n    def crop(cls, pieces):\n        note(pieces, 9)\n{part}        return line[:3]\n");
    let new = one("a.py", &file);
    assert_eq!(new.matches("@classmethod").count(), 3, "{new}");
}

/// `path` says more than a word of the text that is given.
#[test]
fn what_a_value_is_made_from_has_its_name() {
    let test = |n: &str, at: &str| format!("fn {n}(b: &mut Bench) {{\n    let path = Path::new(\"{at}\");\n    let mut found = build(path, 1);\n    note(&found, 2);\n    note(&found, 3);\n    note(&found, 4);\n    found.push(5);\n    b.iter(found);\n}}\n\n");
    let new = one("src/lib.rs", &format!("use std::path::Path;\n\n{}{}", test("one", ".venv/lib/a.py"), test("two", "b.py")));
    assert!(new.contains("path: &str)") && new.contains("let path = Path::new(path);"), "{new}");
}

/// Set on every way before anything reads it: the function has its own, and is not given it.
#[test]
fn what_is_always_set_is_not_given() {
    let part = "\t\tif r.URL.RawPath != \"\" {\n\t\t\troute = r.URL.RawPath\n\t\t} else {\n\t\t\troute = r.URL.Path\n\t\t}\n\t\tnote(r, 1)\n\t\tnote(r, 2)\n\t\tnote(r, 3)\n\t\tnote(r, 4)\n\t\tnote(r, 5)\n\t\tnote(r, 6)\n\t\tnote(r, 7)\n\t\tnote(r, 8)\n";
    let file = format!("package a\n\ntype URL struct {{\n\tPath string\n\tRawPath string\n}}\n\ntype Request struct {{\n\tURL *URL\n}}\n\nfunc clean(r *Request, table Table) string {{\n\troute := table.Route\n\tif route == \"\" {{\n{part}\t\ttable.Route = clear(route)\n\t}}\n\treturn route\n}}\n\nfunc head(r *Request, table Table) bool {{\n\troute := table.Route\n\tif table.Open(route) {{\n{part}\t}}\n\treturn table.Match(route)\n}}\n");
    let new = one("a.go", &file);
    assert!(new.contains("(r *Request) TYPE_result {\n\tvar route TYPE_route\n\tif r.URL.RawPath"), "{new}");
    assert!(new.contains("route = ") && !new.contains("Request, route"), "{new}");
}

/// What a dictionary given to a function receives there is lost, and what nothing changes is `let`.
#[test]
fn swift_fills_no_parameter() {
    let part = |of: &str| format!("        note(key, 1)\n        note(key, 2)\n        let found = {of}[key]\n        if let found {{\n            return found.name()\n        }} else {{\n            let found = Entry(key: key)\n            {of}[key] = found\n            return found.name()\n        }}\n");
    let file = format!("final class Table {{\n    private var sent: [String: Entry] = [:]\n    private var called: [String: Entry] = [:]\n\n    func one(_ key: String) -> String {{\n{}    }}\n\n    func two(_ key: String) -> String {{\n{}    }}\n}}\n", part("sent"), part("called"));
    if let Ok(new) = fixed(&[("Sources/A/Table.swift", &file)]) {
        assert_eq!(new["Sources/A/Table.swift"].matches("[key] = found").count(), 2, "{new:?}");
    }
    let part = "        var out: [UInt8] = []\n        out.reserveCapacity(size)\n        for part in parts {\n            out.append(contentsOf: part)\n        }\n        note(size, 1)\n        note(size, 2)\n        size = 0\n";
    let file = format!("final class Text {{\n    private var size: Int = 0\n\n    func one(_ parts: [[UInt8]]) -> [UInt8] {{\n{part}        keep(out)\n        return out\n    }}\n\n    func two(_ parts: [[UInt8]]) -> [UInt8] {{\n{part}        out.append(0)\n        return out\n    }}\n}}\n");
    let new = &fixed(&[("Sources/A/Text.swift", &file)]).unwrap()["Sources/A/Text.swift"];
    assert!(new.contains("        let out = ") && new.contains("        var out = "), "{new}");
}

/// The rule for a plural of some languages stays among them.
#[test]
fn what_languages_share_stays_in_their_folder() {
    let rule = "function plural(count: number, one: string, few: string, many: string): string {\n  const last = Math.abs(count) % 10;\n  const two = Math.abs(count) % 100;\n  if (last === 1 && two !== 11) {\n    return one;\n  }\n  if (last >= 2 && last <= 4 && (two < 12 || two > 14)) {\n    return few;\n  }\n  return many;\n}\n";
    let file = |w: &str| format!("import * as util from \"../core/util.js\";\n\n{rule}\nexport function say(n: number): string {{\n  return util.join(\"{w}\", plural(n, \"{w}a\", \"{w}b\", \"{w}c\"));\n}}\n");
    let (ru, uk) = (file("r"), file("u"));
    let util = "export function join(a: string, b: string): string {\n  return a + b;\n}\n\nexport function trim(a: string): string {\n  return a.trim();\n}\n";
    if let Ok(new) = fixed(&[("src/locales/ru.ts", &ru), ("src/locales/uk.ts", &uk), ("src/core/util.ts", util)]) {
        assert!(new.keys().any(|p| p == "src/locales/plural.ts") && new["src/core/util.ts"] == util, "{new:?}");
    }
}

/// An object is given as itself: what is set in it stays. A `struct` is not.
#[test]
fn an_object_may_be_filled_by_the_part() {
    let part = "            if (row.Kind == null)\n            {\n                row.Kind = Find(row.Name);\n            }\n            row.Count = Weigh(row.Kind, 1);\n            row.Size = Weigh(row.Kind, 2);\n            Note(row, 1);\n            Note(row, 2);\n";
    let file = |kind: &str| format!("{kind} Row\n{{\n    public string Name;\n    public string Kind;\n    public int Count;\n    public int Size;\n}}\n\nclass Table\n{{\n    int One(int n)\n    {{\n        Row row = Take(n);\n        if (n > 3)\n        {{\n{part}        }}\n        return row.Count;\n    }}\n\n    int Two(string n)\n    {{\n        Row row = Read(n);\n        Start(n);\n        if (n != null)\n        {{\n{part}        }}\n        return row.Size;\n    }}\n}}\n");
    let new = one("A.cs", &file("class"));
    assert!(new.contains("(Row row)"), "{new}");
    if let Ok(new) = fixed(&[("A.cs", &file("struct"))]) {
        assert_eq!(new["A.cs"].matches("row.Kind = ").count(), 2, "{}", new["A.cs"]);
    }
}

/// `next` that no loop of the file is around: a script, or what cannot be read as one.
#[test]
fn a_jump_out_of_nothing_is_no_crash() {
    let part = "  note(row, 1)\n  note(row, 2)\n  note(row, 3)\n  next if row.empty?\n  note(row, 4)\n";
    for file in [format!("def one(row)\n  begin_it(row)\n{part}  row.first\nend\n\ndef two(row)\n{part}  row.last\nend\n"), format!("{part}\ndef one(row)\n{part}end\n\n{part}")] {
        let _ = fixed(&[("a.rb", &file)]);
    }
}

/// A function that calls itself by the name it is given keeps that name.
#[test]
fn what_calls_itself_keeps_its_name() {
    let part = "  const walk = (nodes: Part[]): Part[] => nodes.flatMap((n) => {\n    if (n.id === id) return groups;\n    note(n, 1);\n    note(n, 2);\n    return [n.children ? { ...n, children: walk(n.children) } : n];\n  });\n";
    let file = format!("type Part = {{ id: string; children?: Part[] }};\n\nexport function two(id: string, groups: Part[], all: Part[]) {{\n  note(all, 2);\n{part}  return {{ parts: walk(all), size: 2 }};\n}}\n\nexport function three(id: string, groups: Part[], all: Part[]) {{\n  note(all, 3);\n  note(all, 4);\n{part}  return walk(walk(all));\n}}\n");
    if let Ok(new) = fixed(&[("src/a.ts", &file)]) {
        assert_eq!(new["src/a.ts"].matches("const walk = (nodes").count(), 1, "{}", new["src/a.ts"]);
    }
    let part = "      const s = this.read(rule.start);\n      const far = date.getMonth() - s.getMonth();\n      note(far, 1);\n      note(far, 2);\n      note(far, 3);\n      if (far < 0 || far % 3 !== 0) return false;\n";
    let file = format!("class A {{\n  static read(a: string): Date {{\n    return new Date(a);\n  }}\n\n  static one(date: Date, rule: Rule): boolean {{\n    if (rule.week) {{\n{part}      return true;\n    }}\n    return this.other(date);\n  }}\n\n  static two(date: Date, rule: Rule): boolean {{\n    note(rule, 1);\n    if (rule.day) {{\n{part}      return rule.last;\n    }}\n    return false;\n  }}\n}}\n");
    if let Ok(new) = fixed(&[("src/a.ts", &file)]) {
        assert_eq!(new["src/a.ts"].matches("this.read(").count(), 2, "{}", new["src/a.ts"]);
    }
}

#[test]
fn cpp_writes_no_auto_as_a_type() {
    let part = "    try {\n        set_all(win->config, 1);\n        note(win, 1);\n        note(win, 2);\n        note(win, 3);\n    } catch (const std::exception& e) {\n        show(win, e.what());\n        return;\n    }\n    refresh(win);\n";
    let file = format!("static void one(Button*, void* data) {{\n    auto* win = static_cast<Window*>(data);\n    start(win);\n{part}}}\n\nstatic void two(Button*, void* data) {{\n    auto* win = static_cast<Window*>(data);\n    begin(win, 2);\n{part}}}\n");
    if let Ok(new) = fixed(&[("a.cpp", &file)]) {
        assert!(!new["a.cpp"].contains("(auto"), "{}", new["a.cpp"]);
    }
}

/// Names of an import that are several on a line stay so.
#[test]
fn an_import_keeps_its_shape() {
    let body = "    try:\n        body = json.loads(event.get('text') or '')\n    except (TypeError, ValueError):\n        body = None\n    note(body, 1)\n    note(body, 2)\n    note(body, 3)\n    note(body, 4)\n    return body if isinstance(body, dict) else {}\n";
    let head = |inside: &str| format!("import json\n\nfrom client import (alpha_of, beta_of, gamma_of, delta_of, epsilon_of, zeta_of,\n                    note{inside}\n\n\n");
    let use_all = "    return alpha_of(beta_of(gamma_of(delta_of(epsilon_of(zeta_of(event))))))\n";
    let file = |n: &str, close: &str| format!("{}def {n}(event):\n{body}\n\ndef all_{n}(event):\n{use_all}", head(close));
    let client = "import json\n\n\ndef note(a, b):\n    print(a, b)\n\n\n".to_owned() + &["alpha", "beta", "gamma", "delta", "epsilon", "zeta"].map(|n| format!("def {n}_of(a):\n    return a\n\n\n")).concat();
    if let Ok(new) = fixed(&[("a.py", &file("body_of", ")")), ("b.py", &file("body_of", ")")), ("client.py", &client)]) {
        for (path, text) in new.iter().filter(|(p, _)| *p != "client.py") {
            let import: Vec<&str> = text.lines().skip_while(|l| !l.starts_with("from client")).take(2).collect();
            assert!(!text.contains("from client") || import[0].contains("(alpha_of, beta_of"), "{path}: {text}");
        }
    }
}

/// A function that two classes share stands above them, inside of the same `#if`.
#[test]
fn swift_shares_between_two_classes_of_a_condition() {
    let of = |class: &str, before: &str| format!("  final class {class}: XCTestCase {{\n    func testAll() async {{\n{before}      let xs = Isolated<[Int]>([])\n      xs.append(1)\n      xs.append(1000)\n      xs.sort()\n      XCTAssertEqual(Array(1...1000), xs.value)\n      XCTAssertEqual(1000, xs.value.count)\n    }}\n  }}\n\n");
    let new = fixed(&[("a.swift", &format!("#if !os(WASI)\n  import XCTest\n\n{}{}#endif\n", of("One", "      flag = true\n"), of("Two", "")))]);
    // What is proved does not look for a function there yet: nothing is written.
    let Ok(new) = new else { return };
    let new = &new["a.swift"];
    let at = new.find("private func").unwrap();
    assert!(at < new.find("final class One").unwrap() && at > new.find("#if").unwrap(), "{new}");
}

/// The diff of the first correction that asks something, as it is shown.
fn asked_diff(files: &[(&str, &str)]) -> String {
    let dir = tempfile::tempdir().unwrap();
    for (path, source) in files {
        let at = dir.path().join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, source).unwrap();
    }
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    let project = sci_fix::Project::new(&engine, &state);
    let found = engine.copies(&state, &functions, true).iter().filter_map(|f| project.propose(f).ok()).find(|f| f.open.is_some());
    found.expect("nothing is asked").diff
}

/// The first correction that asks where it goes, and all files once each of `heads` is given.
fn placed(files: &[(&str, &str)], heads: &[&str]) -> (sci_fix::Open, Vec<Result<BTreeMap<String, String>, String>>) {
    let dir = tempfile::tempdir().unwrap();
    for (path, source) in files {
        let at = dir.path().join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, source).unwrap();
    }
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    let families = engine.copies(&state, &functions, true);
    let said: Vec<_> = families.iter().map(|f| sci_fix::propose(&engine, &state, &functions, f)).collect();
    let nth = said.iter().position(|f| f.as_ref().is_ok_and(|f| f.doubt.is_none() && f.open.as_ref().is_some_and(|o| !o.homes.is_empty())));
    let nth = nth.unwrap_or_else(|| panic!("no home is asked: {:?}", said.iter().map(|f| f.as_ref().map(|f| (f.diff.clone(), f.doubt.clone(), f.open.clone()))).collect::<Vec<_>>()));
    let new = heads.iter().map(|head| sci_fix::Project::new(&engine, &state).propose_as(&families[nth], head).map(|fix| {
        let mut all: BTreeMap<String, String> = files.iter().map(|(p, s)| ((*p).to_owned(), (*s).to_owned())).collect();
        for e in &fix.edits { all.entry(e.path.clone()).or_default(); }
        all.into_iter().map(|(p, s)| (p.clone(), sci_fix::apply(&s, fix.edits.iter().filter(|e| e.path == p).collect()).unwrap())).collect()
    })).collect();
    (said[nth].as_ref().unwrap().open.clone().unwrap(), new)
}

/// What is chosen for the function it adds: `head` is given to the first
/// correction that asks for a name.
fn chosen(files: &[(&str, &str)], head: &str) -> (sci_fix::Open, Result<BTreeMap<String, String>, String>) {
    let dir = tempfile::tempdir().unwrap();
    for (path, source) in files {
        let at = dir.path().join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, source).unwrap();
    }
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    let project = sci_fix::Project::new(&engine, &state);
    let families = engine.copies(&state, &functions, true);
    let said: Vec<_> = families.iter().map(|f| project.propose(f)).collect();
    let nth = said.iter().position(|f| f.as_ref().is_ok_and(|f| f.open.is_some())).unwrap_or_else(|| panic!("nothing is asked: {:?}", said.iter().map(|f| f.as_ref().map(|f| f.diff.clone())).collect::<Vec<_>>()));
    let open = said[nth].as_ref().unwrap().open.clone().unwrap();
    let new = project.propose_as(&families[nth], head).map(|fix| {
        println!("{} {:?}", fix.diff, fix.doubt);
        files.iter().map(|(p, s)| ((*p).to_owned(), sci_fix::apply(s, fix.edits.iter().filter(|e| e.path == *p).collect()).unwrap())).collect()
    });
    (open, new)
}

/// A Ruby method may end in `?` or `!`: the name is taken, and the call written
/// with it; two endings, or one in the middle, are not a name.
#[test]
fn a_ruby_name_may_end_in_a_question_or_bang_mark() {
    let gate = "class Gate\n  def alpha_answer_request?\n    return false if @local_summary\n\n    explicit = explicit_language_request\n    return false if explicit && explicit != 'de'\n\n    AlphaTranslation.applies_to?(\n      brand: resolve_brand(request),\n      service_bypass: @service_bypass\n    )\n  end\n\n  def alpha_question_request?\n    return false if @local_summary\n\n    explicit = explicit_language_request\n    return false if explicit && explicit != 'de'\n\n    QuestionTranslation.applies_to?(\n      brand: resolve_brand(request),\n      service_bypass: @service_bypass\n    )\n  end\nend\n";
    let (open, new) = chosen(&[("gate.rb", gate)], "alpha_request? // Whether an alpha translation applies.");
    assert!(open.types.is_empty(), "{open:?}");
    let applied = &new.expect("the name was refused")["gate.rb"];
    assert!(applied.contains("def alpha_request?") && applied.matches("alpha_request?").count() == 3, "{applied}");
    for bad in ["alpha_request?! // Whether.", "alpha_request?? // Whether.", "alpha?request // Whether."] {
        assert!(chosen(&[("gate.rb", gate)], bad).1.unwrap_err().contains("cannot be the name"), "{bad}");
    }
    let (_, bang) = chosen(&[("gate.rb", gate)], "save_alpha! // Saves the alpha answer.");
    assert!(bang.expect("the name was refused")["gate.rb"].contains("def save_alpha!"));
    let js = "function alphaAnswer(request) {\n  const rows = request.rows;\n  const seen = [];\n  for (const row of rows) {\n    if (row.size > 3) {\n      seen.push(row.name);\n    }\n  }\n  seen.sort();\n  return seen.join(',');\n}\n\nfunction alphaQuestion(request) {\n  const rows = request.rows;\n  const seen = [];\n  for (const row of rows) {\n    if (row.size > 3) {\n      seen.push(row.name);\n    }\n  }\n  seen.sort();\n  return seen.length + 1;\n}\n";
    assert!(chosen(&[("a.js", js)], "alphaRequest? // Whether.").1.unwrap_err().contains("cannot be the name"));
}

/// `def self.x` twice gets a `def self.y`, called bare inside them; plain
/// `def` twice gets a plain one; one of each gets nothing.
#[test]
fn a_helper_of_singleton_methods_is_a_singleton() {
    let pair = |one: &str, two: &str| format!("class M\n  {one}(scope)\n    scope = Item.where(kind: \"a\")\n    scope = scope.where(active: true)\n    scope = scope.joins(:thing)\n    scope = scope.joins(:other)\n    scope = scope.order(:created_at)\n    filtered = scope.where(\"user_id = ?\", scope)\n    filtered = filtered.where(\"created_at > ?\", scope.minimum)\n    total = filtered.count\n    note(total, scope)\n    filtered.exists?\n  end\n\n  {two}(scope)\n    scope = Item.where(kind: \"b\")\n    scope = scope.where(active: true)\n    scope = scope.joins(:thing)\n    scope = scope.joins(:other)\n    scope = scope.order(:created_at)\n    filtered = scope.where(\"user_id = ?\", scope)\n    filtered = filtered.where(\"created_at > ?\", scope.minimum)\n    total = filtered.count\n    note(total, scope)\n    filtered.map_ids\n  end\nend\n");
    let new = one("a.rb", &pair("def self.one", "def self.two"));
    let lines: Vec<&str> = new.lines().collect();
    let at = lines.iter().position(|l| l.starts_with("  def self.") && !l.contains("def self.one(") && !l.contains("def self.two(")).unwrap_or_else(|| panic!("{new}"));
    let helper = lines[at].trim_start().strip_prefix("def self.").unwrap().split('(').next().unwrap();
    assert!(lines.iter().filter(|l| l.starts_with("  def self.")).count() == 3 && new.contains(&format!("{helper}(")) && new.matches(&format!("self.{helper}(")).count() == 1, "{new}");
    let new = one("a.rb", &pair("def one", "def two"));
    assert!(!new.contains("def self.") && new.lines().filter(|l| l.starts_with("  def ") && !l.contains("def one(") && !l.contains("def two(")).count() == 1, "{new}");
    let why = fixed(&[("a.rb", &pair("def self.one", "def two"))]);
    assert!(why.as_ref().is_err_and(|e| e.contains("one has an object, the other not")), "{why:?}");
}

/// A Ruby helper of instance methods goes in the `private` part, or under a
/// new one at the end of the class: never above the public methods.
#[test]
fn a_helper_of_instance_methods_is_private_in_ruby() {
    let pair = |tail: &str, after: &str| format!("class ThingsController\n  def ship\n    note = build_note.where(active: true)\n    note = note.joins(:thing)\n    note = note.joins(:other)\n    note = note.order(:created_at)\n    marked = note.where(\"id = ?\", 1)\n    marked = marked.where(\"x > ?\", 2)\n    total = marked.count\n    note(total, marked)\n    marked = marked.merge(note)\n    deliver(marked)\n  end\n\n  def destroy\n    note = build_note.where(active: true)\n    note = note.joins(:thing)\n    note = note.joins(:other)\n    note = note.order(:created_at)\n    marked = note.where(\"id = ?\", 2)\n    marked = marked.where(\"x > ?\", 3)\n    total = marked.count\n    note(total, marked)\n    marked = marked.merge(note)\n    {tail}\n  end\n{after}end\n");
    let privated = "  private\n\n  def helper_only\n    42\n  end\n";
    let new = one("a.rb", &pair("raise(UnknownThing, marked)", privated));
    let lines: Vec<&str> = new.lines().collect();
    let private_at = lines.iter().position(|l| l.trim() == "private").unwrap();
    let helper_at = lines.iter().position(|l| l.starts_with("  def ") && !l.contains("def ship") && !l.contains("def destroy") && !l.contains("def helper_only")).unwrap_or_else(|| panic!("{new}"));
    assert!(helper_at > private_at, "{new}");
    let new = one("a.rb", &pair("raise(UnknownThing, marked)", ""));
    let lines: Vec<&str> = new.lines().collect();
    let private_at = lines.iter().position(|l| l.trim() == "private").unwrap_or_else(|| panic!("{new}"));
    let helper_at = lines.iter().position(|l| l.starts_with("  def ") && !l.contains("def ship") && !l.contains("def destroy")).unwrap();
    assert!(helper_at > private_at && private_at > lines.iter().position(|l| l.contains("def destroy")).unwrap(), "{new}");
}

/// Values that each place names in its way get the name that is given, and the
/// function says what it does as its neighbours do.
#[test]
fn a_head_names_the_values_and_says_what_it_does() {
    let part = |v: &str| format!("\tkeys := make([]string, 0, len({v}))\n\tfor k := range {v} {{\n\t\tkeys = append(keys, k)\n\t}}\n\tsort.Strings(keys)\n\tfor _, k := range keys {{\n\t\tout = append(out, k+\"=\"+{v}[k])\n\t}}\n");
    let file = format!("package a\n\nimport \"sort\"\n\n// Versions lists them.\nfunc Versions(versions map[string]string, n int) []string {{\n\tout := []string{{\"v\"}}\n\tNote(n)\n{}\tNote(1)\n\treturn out\n}}\n\n// Lenses lists them, the last first.\nfunc Lenses(lenses map[string]string) []string {{\n\tout := []string{{}}\n{}\tNote(2)\n\tNote(3)\n\treturn append(out, \"end\")\n}}\n\n// Note counts.\nfunc Note(n int) {{}}\n", part("versions"), part("lenses"));
    let (open, new) = chosen(&[("a.go", &file)], "appendSorted(versions as pairs) // Adds each pair, in the order of its key.");
    assert!(open.said && open.values.contains(&"versions".to_owned()), "{open:?}");
    let new = &new.unwrap()["a.go"];
    assert!(new.contains("// appendSorted adds each pair, in the order of its key.\nfunc appendSorted(") && new.contains("range pairs {") && new.contains("+pairs[k]"), "{new}");
    assert!(new.contains("(versions, ") || new.contains(", versions)"), "{new}");
    assert_eq!(new.matches("sort.Strings").count(), 1, "{new}");
    let (_, wrong) = chosen(&[("a.go", &file)], "appendSorted(versions as keys)");
    assert!(wrong.unwrap_err().contains("cannot be named"));
    let (_, wrong) = chosen(&[("a.go", &file)], "appendSorted(other as pairs)");
    assert!(wrong.unwrap_err().contains("not a value"));
}

/// A parameter kept under its own name is a parameter, in any order: what is truly not one is still refused.
#[test]
fn a_parameter_kept_under_its_own_name_is_accepted() {
    let head = r##"import tempfile

def speak_a(text):
    f = tempfile.NamedTemporaryFile("w", suffix=".txt", delete=False, encoding="utf-8")
    f.write(text)
    f.close()
    return f.name

def speak_b(text):
    f = tempfile.NamedTemporaryFile("w", suffix=".log", delete=False, encoding="utf-8")
    f.write(text)
    f.close()
    return f.name
"##;
    let (_, kept) = chosen(&[("a.py", head)], "write_tmp(suffix as suffix, text as text)");
    let out = kept.unwrap_or_else(|e| panic!("keeping a name is refused: {e}"));
    let a = &out["a.py"];
    assert!(a.contains("def write_tmp(text, suffix)"), "{a}");
    let (_, bogus) = chosen(&[("a.py", head)], "write_tmp(bogus as bogus)");
    assert!(bogus.unwrap_err().contains("is not a value it receives"));
}

/// What differs gets the name that is given, and so does a value whose new name is only used around:
/// a name of the code it holds stays refused.
#[test]
fn a_name_used_elsewhere_in_the_function_is_free() {
    let file = r##"export function month(rows, day) {
  if (!day) return null
  // The row of the day.
  day.sum = day.sum + rows.length
  day.count = day.count + 1
  day.mean = day.sum / Math.max(1, day.count)
  day.last = rows[rows.length - 1]
  day.kind = rows.map((r) => r.row).join(', ')
  if (day.count > 3) {
    warn('too many days', day.kind)
  }
  const row = first(day)
  return save(row)
}

export function week(rows, today) {
  log(3)
  // The row of the day.
  today.sum = today.sum + rows.length
  today.count = today.count + 1
  today.mean = today.sum / Math.max(1, today.count)
  today.last = rows[rows.length - 1]
  today.kind = rows.map((r) => r.row).join(', ')
  if (today.count > 3) {
    warn('too many hours', today.kind)
  }
  const row = rows.find(second)
  return [row, rows]
}
"##;
    let (_, new) = chosen(&[("a.js", file)], "addRows(day as row, message as text)");
    let new = &new.unwrap()["a.js"];
    assert!(new.contains("row.sum = row.sum + rows.length") && new.contains("warn(text, row.kind)") && new.contains("r.row"), "{new}");
    let (_, wrong) = chosen(&[("a.js", file)], "addRows(day as r, message as text)");
    assert!(wrong.unwrap_err().contains("already has a `r`"));
    let (_, wrong) = chosen(&[("a.js", file)], "addRows(day as text, message as text)");
    assert!(wrong.unwrap_err().contains("already has a `text`"));
}

/// A value that changes is lent, and the question shows it so.
#[test]
fn a_type_that_is_asked_is_shown_as_it_will_be_lent() {
    let file = r##"pub fn one(line: &str) -> usize {
    let mut chars = line.chars().peekable();
    let mut total = 0;
    while let Some(c) = chars.next() {
        if c != '#' {
            note("a");
            continue;
        }
        let mut hashes: usize = 1;
        while chars.peek() == Some(&'#') {
            chars.next();
            hashes += 1;
        }
        let follows = hashes % 2 == 1 && chars.peek() == Some(&'[');
        total += if follows { hashes } else { 0 };
    }
    total
}

pub fn two(line: &str) -> usize {
    let mut chars = line.chars().peekable();
    let mut total = 0;
    while let Some(c) = chars.next() {
        if c != '#' {
            total += 2;
            continue;
        }
        let mut hashes: usize = 1;
        while chars.peek() == Some(&'#') {
            chars.next();
            hashes += 1;
        }
        let follows = hashes % 2 == 1 && chars.peek() == Some(&'[');
        for _ in 0..hashes { total += 1; }
        if follows { break; }
    }
    total
}

fn note(a: &str) {}
"##;
    let head = "read_hashes(chars: std::iter::Peekable<std::str::Chars<'_>>)";
    let (open, new) = chosen(&[("Cargo.toml", "[package]\nname = \"a\"\n"), ("src/lib.rs", file)], head);
    assert_eq!(open.types, ["chars"]);
    let new = &new.unwrap()["src/lib.rs"];
    assert!(new.contains("(chars: &mut std::iter::Peekable<std::str::Chars<'_>>)") && new.matches("(&mut chars)").count() == 2, "{new}");
    let shown = asked_diff(&[("Cargo.toml", "[package]\nname = \"a\"\n"), ("src/lib.rs", file)]);
    assert!(shown.contains("(chars: &mut TYPE_chars)") && shown.matches("(&mut chars)").count() == 2, "{shown}");
}

/// What it changes and gives back goes with it, as `mut`: a reference is no `String`.
#[test]
fn a_value_given_back_is_taken_whole() {
    let file = r##"pub struct Token { head: Text, key: Option<Text> }

impl Token {
    pub fn all(&self) -> String {
        let mut out = self.head.clone();
        out.push('a');
        out.push('~');
        out.push_str(&self.kind);
        out.push('~');
        if let Some(ref key) = self.key {
            out.push_str(key);
            out.push('.');
        }
        out
    }

    pub fn some(&self) -> String {
        let mut out = self.head.clone();
        for r in self.rows() { out.push_str(&r); }
        out.push('~');
        out.push_str(&self.kind);
        out.push('~');
        if let Some(ref key) = self.key {
            out.push_str(key);
            out.push('.');
        }
        out
    }

}
"##;
    let files = [("Cargo.toml", "[package]\nname = \"a\"\n"), ("src/lib.rs", file)];
    let shown = asked_diff(&files);
    assert!(shown.contains("mut out: TYPE_out"), "{shown}");
    let (_, new) = chosen(&files, "close(out: String)");
    let new = &new.unwrap()["src/lib.rs"];
    assert!(new.contains("mut out: String) -> String {") && new.matches("self.close(out)").count() == 2, "{new}");
    // Lent, it gives nothing: who lent it still has it.
    let (_, new) = chosen(&files, "close(out: &mut String)");
    let new = &new.unwrap()["src/lib.rs"];
    assert!(new.contains("out: &mut String) {") && new.matches("self.close(&mut out);\n        out\n").count() == 2, "{new}");
}

/// Declared in one branch, it is not known in the other; around both, it is, unless what it reads is another there.
#[test]
fn a_function_of_one_branch_is_not_called_from_another() {
    let seg = |deep: &str| format!("{deep}func seg(_ path: String, _ text: String) {{\n{deep}    let lead = path.isEmpty ? 0 : 16\n{deep}    print(path, text, x + lead)\n{deep}    print(text, path, my + lead)\n{deep}    x += lead + text.count + 12\n{deep}}}\n");
    let swift = format!("func draw(a: Bool, my: Int) {{\n    if a {{\n        var x = 13\n{0}        seg(\"a\", \"b\")\n    }} else {{\n        var x = 14\n{0}        seg(\"c\", \"d\")\n        seg(\"e\", \"f\")\n    }}\n}}\n", seg("        "));
    let new = fixed(&[("Sources/App/a.swift", &swift)]).unwrap_or_default();
    assert!(new.is_empty() || new["Sources/App/a.swift"].matches("func seg").count() != 1, "{new:?}");
    let js = |first: &str, x: &str| format!("export function draw(a, my) {{\n  let x = 1\n{first}  if (a) {{\n{x}    const seg = (path, text) => {{\n      const lead = path ? 0 : 16\n      note(path, text, x + lead)\n      note(text, path, my + lead)\n      x += lead + text.length + 12\n    }}\n    seg('c', 'd')\n  }}\n  return x\n}}\n");
    let outer = "  const seg = (path, text) => {\n    const lead = path ? 0 : 16\n    note(path, text, x + lead)\n    note(text, path, my + lead)\n    x += lead + text.length + 12\n  }\n  seg('a', 'b')\n";
    let new = fixed(&[("a.js", &js(outer, "    let x = 5\n"))]).unwrap_or_default();
    assert!(new.is_empty() || new["a.js"].matches("const seg").count() != 1, "{new:?}");
}

/// The two halves of an `#if` each need their own.
#[test]
fn a_function_that_if_leaves_out_does_no_work_for_the_other_half() {
    let free = "static inline void argv_free(void* v) {\n    if (!v) return;\n    for (char** p = (char**)v; *p; ++p) sized_free(*p);\n    note(v);\n    sized_free(v);\n}\n";
    let file = format!("#ifndef OS_H\n#define OS_H\n#ifdef _WIN32\nvoid win(void);\n{free}#else\nvoid other(void);\n{free}#endif\n#endif\n");
    let new = fixed(&[("include/os.h", &file)]).unwrap_or_default();
    assert!(new.is_empty(), "{new:?}");
}

/// JavaScript has no types for a file that asks for them.
#[test]
fn a_function_of_scripts_does_not_move_to_typescript() {
    let source = "const rasterSource = (ink, page) => {\n  const found = detect(ink, page)\n  const kept = found.filter((f) => f.size > 2)\n  const names = kept.map((f) => f.name)\n  return { name: 'ink', kept, names, page }\n}\n";
    let user = |n: &str| format!("import {{ detect }} from '../src/raster.ts'\n\n{source}\nexport function {n}(ink) {{\n  return rasterSource(ink, '{n}')\n}}\n");
    let new = fixed(&[("scripts/one.mjs", &user("one")), ("scripts/two.mjs", &user("two")), ("src/raster.ts", "export function detect(ink: number[], page: number): { size: number; name: string }[] {\n  return []\n}\n")]).unwrap_or_default();
    assert!(new.iter().all(|(p, t)| p != "src/raster.ts" || !t.contains("rasterSource")), "{new:?}");
    // Nor to the program, that has no use for it.
    let user = |n: &str| user(n).replace("raster.ts", "raster.js");
    let new = fixed(&[("scripts/one.mjs", &user("one")), ("scripts/two.mjs", &user("two")), ("src/raster.js", "export function detect(ink, page) {\n  return [ink, page]\n}\n")]).unwrap_or_default();
    assert!(new.iter().any(|(p, t)| p.starts_with("scripts/") && t.contains("export const rasterSource")), "{new:?}");
}

/// `Final` says that a name is set once, not what it holds.
#[test]
fn final_is_not_a_type() {
    let part = |n: &str, more: &str| format!("    def {n}(self, key: int, rule: str, now: datetime) -> None:\n        with self.session() as s:\n            role: Final = s.get(Role, key)\n{more}            role.rule = rule\n            role.revision += 1\n            role.updated = now\n            role.kind = 'rule'\n            s.add(role)\n            s.commit()\n\n");
    let file = format!("from datetime import datetime\nfrom typing import Final\n\nfrom a.models import Role\n\n\nclass Store:\n{}{}", part("change", "            if role is None:\n                raise KeyError(key)\n"), part("rename", "            role.name = self.name(rule)\n"));
    let shown = asked_diff(&[("a/store.py", &file), ("a/models.py", "class Role:\n    pass\n"), ("a/__init__.py", "")]);
    assert!(!shown.contains(": Final,") && !shown.contains(": Final)") && shown.contains("role: TYPE_role"), "{shown}");
}

/// Its neighbours say what they give: so does one that may give nothing.
#[test]
fn what_it_gives_or_nothing_has_a_type() {
    let part = |n: &str, last: &str| format!("def {n}(rows: list[dict], out: Path) -> Path | None:\n    if sum(len(r) for r in rows) < 2:\n        return None\n    colors = {{n: palette[n % len(palette)] for n, _ in enumerate(rows)}}\n    shown = pick(colors)\n    if not shown:\n        return None\n    {last}\n    draw(shown, out)\n    return out\n\n\n");
    let file = format!("from pathlib import Path\n\npalette = ['a', 'b']\n\n\n{}{}{}", part("speeds", "axes(out)"), part("times", "for r in rows:\n        axes(r)"), part("sizes", "if out:\n        axes(rows)"));
    let shown = asked_diff(&[("plot.py", &file)]);
    assert!(shown.contains("-> TYPE_result"), "{shown}");
}

/// A program runs in whoever takes something from it, and a file about functions is not there for them.
#[test]
fn no_shared_function_goes_to_a_program() {
    let parse = "def parse_list(entry, key, path):\n    values = entry.get(key)\n    if not isinstance(values, list) or not values:\n        raise ValueError(f'{path}: missing {key}')\n    out = [str(v) for v in values if str(v)]\n    if len(out) != len(set(out)):\n        raise ValueError(f'{path}: twice in {key}')\n    return out\n";
    let user = |n: &str| format!("import json\n\n\n{parse}\n\ndef {n}(path):\n    return parse_list(json.loads(path), '{n}', path)\n");
    let program = format!("#!/usr/bin/env python3\nimport sys\n\n\n{parse}\n\nprint(parse_list({{'a': sys.argv}}, 'a', 'b'))\n");
    let new = fixed(&[("tools/__init__.py", ""), ("tools/one.py", &user("one")), ("tools/run_all.py", &program)]).unwrap_or_default();
    assert!(new.iter().all(|(p, t)| p != "tools/one.py" || !t.contains("run_all")), "{new:?}");
    let other = "def list_functions(rows):\n    return [r.name for r in rows]\n\n\ndef count_functions(rows):\n    return len(rows)\n";
    let said = doubts(&[("tools/__init__.py", ""), ("tools/one.py", &user("one")), ("tools/two.py", &user("two")), ("tools/list_functions.py", other)]);
    assert!(!said.is_empty() && said.iter().all(|d| !d.contains("tools/list_functions.py")), "{said:?}");
}

/// Two programs share a module, never one another; each keeps its first line.
#[test]
fn programs_share_a_module_and_keep_their_first_line() {
    let same = "def sizes_of(root):\n    found = {}\n    for path in sorted(root.rglob('*')):\n        if path.is_file() and not path.name.startswith('.'):\n            found[path.name] = path.stat().st_size\n    total = sum(found.values())\n    note(total)\n    note(len(found))\n    return found, total\n";
    let program = |n: &str| format!("#!/usr/bin/env python3\n\"\"\"Does {n}.\"\"\"\nimport sys\nfrom pathlib import Path\n\nfrom tools.log import note\n\n\n{same}\n\nprint('{n}', sizes_of(Path(sys.argv[1])))\n");
    let log = "def note(text):\n    return text\n";
    let (one, two) = (program("one"), program("two"));
    let new = fixed(&[("tools/__init__.py", ""), ("tools/log.py", log), ("tools/one.py", &one), ("tools/two.py", &two)]).unwrap_or_default();
    println!("{new:#?}");
    for (path, text) in new.iter().filter(|(p, _)| p.ends_with("one.py") || p.ends_with("two.py")) {
        assert!(text.starts_with("#!/usr/bin/env python3\n") && !text.contains("tools.one") && !text.contains("tools.two") && !text.contains("import one"), "{path}: {text}");
    }
    assert!(new.iter().any(|(p, t)| !p.ends_with("one.py") && !p.ends_with("two.py") && t.contains("def sizes_of") && !t.starts_with("#!")), "{new:?}");
}

/// `@MainActor` on every caller is on what they share too.
#[test]
fn a_mark_of_all_the_callers_goes_with_the_code() {
    let part = "    let window = KeyWindow(view.frame)\n    window.look = look\n    window.content = view\n    window.move(1, 2)\n    view.layout()\n    note(window, 3)\n";
    let file = |mark: &str| format!("import AppKit\n\nfunc note(_ w: KeyWindow, _ n: Int) {{\n    print(n)\n}}\n\n@MainActor func one(_ view: NSView, look: Look) -> KeyWindow {{\n    start(view)\n{part}    return window\n}}\n\n{mark}func two(_ view: NSView, look: Look) -> Int {{\n    begin(view)\n    begin(view)\n{part}    return window.size\n}}\n");
    let (_, new) = chosen(&[("Sources/App/a.swift", &file("@MainActor "))], "hold(_ // no");
    assert!(new.is_err());
    let (_, new) = chosen(&[("Sources/App/a.swift", &file("@MainActor "))], "offscreen() -> KeyWindow");
    let new = new.unwrap();
    assert!(new["Sources/App/a.swift"].contains("@MainActor private func offscreen("), "{new:?}");
    let (_, new) = chosen(&[("Sources/App/a.swift", &file(""))], "offscreen() -> KeyWindow");
    assert!(new.unwrap()["Sources/App/a.swift"].contains("\nprivate func offscreen("));
}

/// The type of a value is imported where the function goes.
#[test]
fn a_type_goes_with_the_value() {
    let part = "    const { id: found, chosen } = await resolveTask(services, id, { now });\n    const task = chosen ?? (await services.tasks.find(found));\n    note(found, 1);\n    if (!task) throw new Error(`not found: ${found}`);\n    note(task, 2);\n";
    let user = |n: &str| format!("import type {{ Services }} from '../cli.js';\nimport {{ note, resolveTask }} from '../services/task.js';\n\nexport async function {n}(services: Services, id: string, now: Date) {{\n    note('{n}', 0);\n{part}    return services.{n}(task, found);\n}}\n");
    let files = [
        ("src/cli.ts", "import { edit } from './commands/edit.js';\nimport { remind } from './commands/remind.js';\nexport interface Services { tasks: any; edit: any; remind: any }\nexport const all = [edit, remind];\n".to_owned()),
        ("src/commands/edit.ts", user("edit")),
        ("src/commands/remind.ts", user("remind")),
        ("src/services/task.ts", "export function note(a: unknown, n: number) {\n    console.log(a, n);\n}\n\nexport async function resolveTask(services: unknown, id: string, o: object): Promise<{ id: string; chosen?: object }> {\n    return { id };\n}\n".to_owned()),
    ];
    let files: Vec<(&str, &str)> = files.iter().map(|(p, s)| (*p, s.as_str())).collect();
    if let Ok(new) = fixed(&files) {
        for (path, text) in &new {
            assert!(!text.contains(": Services") || text.contains("interface Services") || text.contains("Services }"), "{path}: {text}");
        }
    }
}

/// What a class has from the one above is not written a second time.
#[test]
fn an_inherited_method_is_called() {
    let body = "        if not target.file:\n            return HIDDEN\n        if not target.name:\n            return self.index.function(target.file, callee)\n        return self.index.method(target.file, target.name, callee)\n";
    let a = format!("HIDDEN = 'hidden'\n\n\nclass Calls:\n    def _symbol(self, target, callee):\n{body}\n    def one(self, t):\n        return self._symbol(t, 1)\n");
    let b = format!("from a import HIDDEN, Calls\n\n\nclass Rust(Calls):\n    def _target_symbol(self, target, callee):\n{body}\n    def two(self, t):\n        return self._target_symbol(t, 2) or HIDDEN\n");
    let new = fixed(&[("a.py", &a), ("b.py", &b)]).unwrap();
    assert!(!new["b.py"].contains("index.method") && new["b.py"].contains("self._symbol("), "{}", new["b.py"]);
    assert_eq!(new["a.py"], a);
}

/// Code of others is not edited.
#[test]
fn what_others_wrote_stays() {
    let of = |n: &str| format!("<?php\nfunction {n}($items, $limit) {{\n    $total = 0;\n    foreach ($items as $item) {{\n        if ($item->price > $limit) {{\n            $total += $item->price * $item->count;\n        }}\n    }}\n    return round($total, 2);\n}}\n");
    assert!(fixed(&[("includes/vendors/kit/a.php", &format!("{}{}", of("cost"), of("price").replace("<?php\n", "")))]).is_err());
}

/// The function that has most of the same lines, and would keep them, is told.
#[test]
fn what_nearly_does_the_same_is_told() {
    let part = "    Ctx ctx;\n    memset(&ctx, 0, sizeof ctx);\n    find_user(&ctx.user);\n    char id[16];\n    snprintf(id, sizeof id, \"%s\", title);\n    int result = start_app(title, id, &ctx);\n";
    let file = format!("#include \"a.h\"\n\nstatic int opened(const char *title)\n{{\n    note(title);\n    Ctx ctx;\n    memset(&ctx, 0, sizeof ctx);\n    find_user(&ctx.user);\n    char id[16];\n    snprintf(id, sizeof id, \"%s\", title);\n    wait_for(title);\n    return start_app(title, id, &ctx) > 0;\n}}\n\nint one(const char *title)\n{{\n    begin();\n{part}    log_line(\"one\", result);\n    return result;\n}}\n\nint two(const char *title)\n{{\n    prepare(1);\n    prepare(2);\n{part}    log_line(\"two\", result);\n    return result + 1;\n}}\n");
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.c"), file).unwrap();
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    for family in engine.copies(&state, &functions, true) {
        if let Ok(fix) = sci_fix::propose(&engine, &state, &functions, &family) {
            assert!(fix.diff.matches("\n-    memset").count() > 2 || fix.doubt.as_ref().is_some_and(|d| d.contains("opened")), "{:?} {}", fix.doubt, fix.diff);
        }
    }
}

/// Between two files of a package, the one that declares what the code handles.
#[test]
fn it_goes_beside_what_it_handles() {
    let part = "\tif a.Port != \"\" {\n\t\targs = append(args, \"-p\", a.Port)\n\t}\n\tif a.User != \"\" {\n\t\targs = append(args, \"-l\", a.User)\n\t}\n\tif a.Key != \"\" {\n\t\targs = append(args, \"-i\", a.Key)\n\t}\n";
    let one = format!("package a\n\nfunc install(a Addr, n int) []string {{\n\targs := []string{{\"x\"}}\n\tstart(n)\n{part}\treturn args\n}}\n\nfunc start(n int) {{}}\n");
    let two = format!("package a\n\n// Addr is where to go.\ntype Addr struct {{\n\tPort, User, Key string\n}}\n\nfunc connect(a Addr) []string {{\n\targs := []string{{}}\n\tstart(1)\n\tstart(2)\n{part}\treturn append(args, \"end\")\n}}\n");
    let new = fixed(&[("a.go", &one), ("b.go", &two)]).unwrap();
    assert!(!new["a.go"].contains("a.User") && new["b.go"].matches("a.User").count() == 2, "{new:?}");
}

/// Rows of `size`, as each file of the small projects below has them.
fn rows(name: &str, params: &str, more: &str) -> String {
    format!("def {name}({params}):\n    out = []\n    row = []\n    for item in items:\n        row.append(item)\n        if len(row) == size:\n            out.append(row)\n            row = []\n    if row:\n        out.append(row)\n{more}    return out\n")
}

fn not_written(files: &[(&str, &str)], says: &str) {
    match fixed(files) {
        Ok(new) => panic!("written, not refused with {says}: {new:?}"),
        Err(why) => assert!(why.contains(says), "{says}: {why}"),
    }
}

/// What each copy keeps between two calls stays its own.
#[test]
fn two_states_do_not_become_one() {
    let body = |n: &str| format!("def collect(items, seen=[]):\n    for item in items:\n        if item not in seen:\n            seen.append(item)\n    size = len(seen)\n    label = \"n=\" + str(size)\n    print(label)\n    return seen\n\n\nprint(collect([{n}]))\n");
    if let Ok(new) = fixed(&[("shop/__init__.py", ""), ("shop/a.py", &body("1")), ("shop/b.py", &body("2"))]) {
        assert_eq!(new.values().map(|s| s.matches("seen=[]").count()).sum::<usize>(), 2, "{new:?}");
    }
    // One that is only read is the same for all.
    let read = format!("{}\n\ndef go():\n    return chunk([1], 2)\n", rows("chunk", "items, size, names=[]", "    out.append(len(names))\n"));
    assert!(fixed(&[("shop/__init__.py", ""), ("shop/a.py", &read), ("shop/b.py", &read)]).is_ok());
    let rust = |f: &str| format!("use std::sync::atomic::{{AtomicU32, Ordering}};\n\nfn {f}(prefix: &str) -> String {{\n    static COUNT: AtomicU32 = AtomicU32::new(0);\n    let n = COUNT.fetch_add(1, Ordering::SeqCst);\n    let mut text = format!(\"{{prefix}}-{{n}}\");\n    text = text.to_uppercase();\n    if text.len() > 10 {{\n        text.truncate(10);\n    }}\n    println!(\"{{text}}\");\n    text\n}}\n\npub fn go() -> String {{ {f}(\"x\") }}\n");
    let manifest = "[package]\nname = \"demo\"\n";
    not_written(&[("Cargo.toml", manifest), ("src/lib.rs", "mod a;\nmod b;\n"), ("src/a.rs", &rust("next_name")), ("src/b.rs", &rust("next_name"))], "its own `static`");
    let c = |f: &str| format!("int {f}(int add)\n{{\n    static int total = 0;\n    if (add > 3) {{\n        add = add * 2;\n        printf(\"%d\", add);\n    }}\n    total += add;\n    printf(\"%d\", total);\n    return total;\n}}\n\n");
    not_written(&[("a.c", &format!("#include <stdio.h>\n\n{}{}", c("first"), c("second")))], "its own `static`");
    let php = |f: &str| format!("function {f}($add)\n{{\n    static $total = 0;\n    if ($add > 3) {{\n        $add = $add * 2;\n        echo $add;\n    }}\n    $total += $add;\n    echo $total;\n    return $total;\n}}\n\n");
    not_written(&[("a.php", &format!("<?php\n{}{}", php("first"), php("second")))], "its own `static`");
}

/// Who calls it, all its variables, and what others set on it.
#[test]
fn what_looks_around_itself_is_not_shared() {
    let who = |f: &str, n: u32| format!("def {f}(items):\n    total = 0\n    for item in items:\n        total += item\n    total = total * {n}\n    caller = sys._getframe(1).f_code.co_name\n    text = caller + str(total)\n    return text\n\n\n");
    not_written(&[("a.py", &format!("import sys\n\n\n{}{}", who("who", 2), who("whom", 3)))], "_getframe");
    let sum = |f: &str, n: u32| format!("export function {f}(first) {{\n  let total = first;\n  for (let i = 1; i < arguments.length; i++) {{\n    total += arguments[i];\n  }}\n  total = total * 2;\n  total = total + {n};\n  console.log(total);\n  return total;\n}}\n\n");
    not_written(&[("a.mjs", &format!("{}{}", sum("sumAll", 1), sum("sumEvery", 7)))], "arguments");
    let set = |l: &str| format!("{}\n\nhandler.label = \"{l}\"\n\n\ndef go():\n    return handler.label, handler([1, 2, 3], 2)\n", rows("handler", "items, size", ""));
    if let Ok(new) = fixed(&[("shop/__init__.py", ""), ("shop/a.py", &set("A")), ("shop/b.py", &set("B"))]) {
        assert_eq!(new.values().map(|s| s.matches("def handler(").count()).sum::<usize>(), 2, "{new:?}");
    }
}

/// Texts of tests name what they replace; it must still be read there.
#[test]
fn what_a_test_replaces_is_still_read_there() {
    let code = |n: u32| format!("from shop.clock import now\n\n\n{}\n\ndef go():\n    return chunk([1, 2, 3], {n})\n", rows("chunk", "items, size", "    out.append(now())\n"));
    let clock = "import time\n\n\ndef now():\n    return time.time()\n";
    let with = |test: &str| fixed(&[("shop/__init__.py", ""), ("shop/a.py", &code(1)), ("shop/b.py", &code(2)), ("shop/clock.py", clock), ("tests/test_b.py", test)]);
    for test in [
        "from unittest.mock import patch\nfrom shop import b\n\n\ndef test_go():\n    with patch(\"shop.b.now\", return_value=0):\n        assert b.go()\n",
        "from shop import b\n\n\ndef test_go(monkeypatch):\n    monkeypatch.setattr(b, \"now\", lambda: 0)\n    assert b.go()\n",
    ] {
        assert!(with(test).map_or_else(|why| why.contains("replaces `now`"), |new| new["shop/b.py"].contains("append(now())")), "{test}");
    }
    let other = with("from shop import b\n\n\ndef test_go():\n    assert b.go()\n");
    assert!(other.is_ok(), "{other:?}");
    let limit = |n: u32| format!("LIMIT = 2\n\n\n{}\n\ndef go():\n    return chunk([1, 2, 3], {n})\n", rows("chunk", "items, size", "").replace("== size", "== LIMIT"));
    let set = "from shop import a, b\n\nb.LIMIT = 3\nprint(a.go(), b.go())\n";
    not_written(&[("shop/__init__.py", ""), ("shop/a.py", &limit(1)), ("shop/b.py", &limit(2)), ("main.py", set)], "`LIMIT`");
}

/// Who imports it from there, or gives its values by the names it has there.
#[test]
fn who_takes_it_still_finds_it() {
    let code = rows("chunk", "items, size", "");
    if let Ok(new) = fixed(&[("a.py", &code), ("b.py", &code), ("main.py", "from a import chunk as ca\nfrom b import chunk as cb\n\nprint(ca([1], 1), cb([2], 1))\n")]) {
        assert!(new["b.py"].contains("chunk") || !new["main.py"].contains("from b"), "{new:?}");
    }
    let one = format!("{}\n\ndef go():\n    return make_rows([1, 2, 3], 2)\n", rows("make_rows", "items, size", ""));
    let two = format!("{}\n\ndef go(given):\n    return make_rows(**given)\n", rows("make_rows", "items, size", "").replace("items", "lines").replace("size", "width"));
    if let Ok(new) = fixed(&[("shop/__init__.py", ""), ("shop/a.py", &one), ("shop/b.py", &two)]) {
        assert!(new["shop/b.py"].contains("def make_rows(lines, width)"), "{new:?}");
    }
}

/// A new file takes the name of nothing that is there.
#[test]
fn a_new_module_hides_nothing() {
    let code = |f: &str, n: u32| format!("{}\n\ndef go():\n    return {f}([1, 2, 3], {n})\n", rows(f, "items, size", ""));
    let c = "def chunk(text):\n    return \"text \" + text\n";
    for first in ["from .c import chunk\n", "from .c import *\n"] {
        let new = fixed(&[("shop/__init__.py", first), ("shop/a.py", &code("chunk", 1)), ("shop/b.py", &code("chunk", 2)), ("shop/c.py", c)]);
        assert!(new.as_ref().map_or(true, |n| !n.contains_key("shop/chunk.py")), "{new:?}");
    }
    for name in ["queue", "test_rows"] {
        let new = fixed(&[("shop/__init__.py", ""), ("shop/a.py", &code(name, 1)), ("shop/b.py", &code(name, 2))]);
        assert!(new.as_ref().map_or(true, |n| !n.contains_key(&format!("shop/{name}.py"))), "{new:?}");
    }
}

/// `#[inline]` stands above `pub(crate)`.
#[test]
fn rust_is_marked_where_it_can_be() {
    let body = "fn chunk(items: &[i32], size: usize) -> Vec<Vec<i32>> {\n    let mut out = Vec::new();\n    let mut row = Vec::new();\n    for item in items {\n        row.push(*item);\n        if row.len() == size {\n            out.push(row);\n            row = Vec::new();\n        }\n    }\n    if !row.is_empty() {\n        out.push(row);\n    }\n    out\n}\n\npub fn go() -> usize { chunk(&[1, 2, 3], 2).len() }\n";
    let manifest = "[package]\nname = \"demo\"\n";
    for marks in ["#[inline]\n", "#[inline] ", "/// Rows.\n#[must_use]\n// Often.\n#[allow(dead_code)]\n"] {
        let one = format!("{marks}{body}");
        let new = fixed(&[("Cargo.toml", manifest), ("src/lib.rs", "mod a;\nmod b;\n"), ("src/a.rs", &one), ("src/b.rs", body)]).unwrap();
        let all = format!("{}{}", new["src/a.rs"], new["src/b.rs"]);
        assert!(!all.contains("pub(crate) #") && !all.contains("pub(crate) //") && all.matches("pub(crate) fn chunk").count() == 1, "{new:?}");
    }
    // Two modules of one file, two traits, two macros, two types.
    let mods = format!("fn main() {{}}\n\nmod web {{\n{body}}}\n\nmod db {{\n{body}}}\n");
    not_written(&[("Cargo.toml", manifest), ("src/main.rs", &mods)], "do not see one another");
    let show = |head: &str, last: &str| format!("{head}\npub fn show(items: &[i32]) -> String {{\n    let mut total = 0;\n    for item in items {{\n        if *item > 0 {{\n            total += item * 2;\n        }}\n    }}\n    total += 1;\n    let text = format!(\"{{}}\", {last});\n    println!(\"{{text}}\");\n    text\n}}\n");
    for (head, last) in [("pub trait Label { fn label(&self) -> String; }\nimpl Label for i32 { fn label(&self) -> String { \"@\".to_string() } }", "total.label()"), ("macro_rules! tag { () => { \"@\" } }", "tag!()")] {
        not_written(&[("Cargo.toml", manifest), ("src/lib.rs", "mod a;\nmod b;\n"), ("src/a.rs", &show(&head.replace('@', "A"), last)), ("src/b.rs", &show(&head.replace('@', "B"), last))], "is not the same in both files");
    }
    let parse = "#[derive(Debug)]\npub struct BadInput { pub place: usize }\n\npub fn parse(text: &str) -> Result<Vec<i32>, BadInput> {\n    let mut out = Vec::new();\n    for (place, part) in text.split(',').enumerate() {\n        if part.trim().is_empty() {\n            return Err(BadInput { place });\n        }\n        out.push(part.trim().parse().unwrap_or(0));\n    }\n    out.sort();\n    Ok(out)\n}\n";
    not_written(&[("Cargo.toml", manifest), ("src/lib.rs", "mod a;\nmod b;\n"), ("src/a.rs", parse), ("src/b.rs", parse)], "BadInput");
}

/// Node guesses no ending; what the project says is followed where the file says nothing.
#[test]
fn a_script_is_named_as_node_reads_it() {
    let code = |f: &str, n: u32| format!("export function {f}(amounts: number[]): number[] {{\n  const out: number[] = [];\n  for (const x of amounts) {{\n    if (x === 0) continue;\n    out.push(Math.round(x / {n}));\n  }}\n  out.sort((p, q) => p - q);\n  return out;\n}}\n");
    let with = |config: &str| {
        let new = fixed(&[("package.json", "{\"name\":\"es\",\"type\":\"module\"}"), ("tsconfig.json", config), ("src/a.ts", &code("toUnits_a", 100)), ("src/b.ts", &code("toUnits_b", 100))]).unwrap();
        new.values().cloned().collect::<String>()
    };
    let new = with("{\n  \"compilerOptions\": {\n    \"module\": \"NodeNext\"\n  }\n}\n");
    assert!(new.contains(".js'"), "{new}");
    let new = with("{\"compilerOptions\":{\"module\":\"esnext\",\"moduleResolution\":\"bundler\"}}");
    assert!(new.contains("from './") && !new.contains(".js'"), "{new}");
}

/// The same function under two names, in each language.
fn pairs() -> Vec<(&'static str, &'static str, String, String)> {
    let c = |ty: &str| (format!("{ty} total(int *items, int count, int limit)\n{{\n    int sum = 0;\n    for (int i = 0; i < count; i++) {{\n        if (items[i] > limit) {{\n            sum += items[i] * 2;\n        }}\n    }}\n    return sum + 1;\n}}\n\nint use_it(int *a)\n{{\n    return total(a, 3, 4);\n}}\n"), String::new());
    let two = |s: &str, from: &str, to: &str| (s.to_owned(), s.replace(from, to));
    let class = |head: &str, tail: &str| format!("{head}int total(int[] items, int limit) {{\n        int sum = 0;\n        for (int i = 0; i < 3; i++) {{\n            if (items[i] > limit) {{\n                sum += items[i] * 2;\n            }}\n        }}\n        return sum + 1;\n    }}\n\n    int other(int[] rows, int most) {{\n        int sum = 0;\n        for (int i = 0; i < 3; i++) {{\n            if (rows[i] > most) {{\n                sum += rows[i] * 2;\n            }}\n        }}\n        return sum + 1;\n    }}\n\n    public int show(int[] a) {{\n        return total(a, 1) + other(a, 2);\n    }}\n{tail}");
    let py = two(&format!("def cost(items, limit):{TOTAL}\n\ndef show(items):\n    print(cost(items, 1))\n"), "cost", "price");
    let js = two("export function cost(items, limit) {\n  let sum = 0;\n  for (const item of items) {\n    if (item.price > limit) {\n      sum += item.price * item.count;\n    }\n  }\n  return Math.round(sum);\n}\n\nexport function show_cost(a) {\n  return cost(a, 1);\n}\n", "cost", "price");
    let ts = two("export function cost(items: number[], limit: number): number {\n  let sum = 0;\n  for (const item of items) {\n    if (item > limit) {\n      sum += item * item;\n    }\n  }\n  return Math.round(sum);\n}\n\nexport function show_cost(a) {\n  return cost(a, 1);\n}\n", "cost", "price");
    let one = |name: &str| (name.to_owned(), String::new());
    let go = "package a\n\nfunc cost(items []int, limit int) int {\n\tsum := 0\n\tfor _, i := range items {\n\t\tif i > limit {\n\t\t\tsum += i * i\n\t\t}\n\t}\n\treturn sum + 1\n}\n\nfunc price(rows []int, most int) int {\n\tsum := 0\n\tfor _, i := range rows {\n\t\tif i > most {\n\t\t\tsum += i * i\n\t\t}\n\t}\n\treturn sum + 1\n}\n\nfunc Show(a []int) int {\n\treturn cost(a, 1) + price(a, 2)\n}\n";
    let rust = "fn cost(items: &[i32], limit: i32) -> i32 {\n    let mut sum = 0;\n    for i in items {\n        if *i > limit {\n            sum += i * i;\n        }\n    }\n    sum + 1\n}\n\nfn price(rows: &[i32], most: i32) -> i32 {\n    let mut sum = 0;\n    for i in rows {\n        if *i > most {\n            sum += i * i;\n        }\n    }\n    sum + 1\n}\n\npub fn show(a: &[i32]) -> i32 {\n    cost(a, 1) + price(a, 2)\n}\n";
    let ruby = "def cost(items, limit)\n  sum = 0\n  items.each do |i|\n    if i.price > limit\n      sum += i.price * i.count\n    end\n  end\n  sum + 1\nend\n\ndef price(rows, most)\n  sum = 0\n  rows.each do |i|\n    if i.price > most\n      sum += i.price * i.count\n    end\n  end\n  sum + 1\nend\n\nputs cost([], 1) + price([], 2)\n";
    let php = "<?php\nfunction cost($items, $limit) {\n    $sum = 0;\n    foreach ($items as $i) {\n        if ($i->price > $limit) {\n            $sum += $i->price * $i->count;\n        }\n    }\n    return $sum + 1;\n}\n\nfunction price($rows, $most) {\n    $sum = 0;\n    foreach ($rows as $i) {\n        if ($i->price > $most) {\n            $sum += $i->price * $i->count;\n        }\n    }\n    return $sum + 1;\n}\n\necho cost([], 1) + price([], 2);\n";
    let swift = "func cost(_ items: [Int], _ limit: Int) -> Int {\n    var sum = 0\n    for i in items {\n        if i > limit {\n            sum += i * i\n        }\n    }\n    return sum + 1\n}\n\nfunc price(_ rows: [Int], _ most: Int) -> Int {\n    var sum = 0\n    for i in rows {\n        if i > most {\n            sum += i * i\n        }\n    }\n    return sum + 1\n}\n\nprint(cost([], 1) + price([], 2))\n";
    let kotlin = "private fun cost(items: List<Int>, limit: Int): Int {\n    var sum = 0\n    for (i in items) {\n        if (i > limit) {\n            sum += i * i\n        }\n    }\n    return sum + 1\n}\n\nprivate fun price(rows: List<Int>, most: Int): Int {\n    var sum = 0\n    for (i in rows) {\n        if (i > most) {\n            sum += i * i\n        }\n    }\n    return sum + 1\n}\n\nfun show(a: List<Int>): Int {\n    return cost(a, 1) + price(a, 2)\n}\n";
    let (cs, java) = (one(&class("class A {\n    private ", "}\n")), one(&class("class A {\n    private ", "}\n")));
    let twin = |s: String| format!("{s}\n{}", s.split("\nint use_it").next().unwrap().replace("total", "other"));
    vec![
        ("a.py", "b.py", py.0, py.1),
        ("a.js", "b.js", js.0, js.1),
        ("a.ts", "b.ts", ts.0, ts.1),
        ("a.go", "", go.to_owned(), String::new()),
        ("a.rs", "", rust.to_owned(), String::new()),
        ("a.c", "", twin(c("static int").0), String::new()),
        ("a.cpp", "", twin(c("static int").0), String::new()),
        ("A.java", "", java.0, String::new()),
        ("A.cs", "", cs.0, String::new()),
        ("a.kt", "", kotlin.to_owned(), String::new()),
        ("Sources/App/a.swift", "", swift.to_owned(), String::new()),
        ("a.rb", "", ruby.to_owned(), String::new()),
        ("a.php", "", php.to_owned(), String::new()),
    ]
}

/// Lines that end with `\r\n` change nothing to the answer, and end so after it.
#[test]
fn lines_of_windows_get_the_same_correction() {
    for (a, b, one, two) in pairs() {
        let files: Vec<(&str, &str)> = [(a, one.as_str()), (b, two.as_str())].into_iter().filter(|f| !f.0.is_empty()).collect();
        let plain = fixed(&files).unwrap_or_else(|why| panic!("{a}: {why}"));
        let returned: Vec<(&str, String)> = files.iter().map(|(p, s)| (*p, s.replace('\n', "\r\n"))).collect();
        let new = fixed(&returned.iter().map(|(p, s)| (*p, s.as_str())).collect::<Vec<_>>()).unwrap_or_else(|why| panic!("{a}, \\r\\n: {why}"));
        let expected: BTreeMap<String, String> = plain.iter().map(|(p, s)| (p.clone(), s.replace('\n', "\r\n"))).collect();
        assert_eq!(new, expected, "{a}");
        // One line that ends as the others do not.
        let mixed: Vec<(&str, String)> = files.iter().map(|(p, s)| (*p, s.replacen('\n', "\r\n", 3))).collect();
        let new = fixed(&mixed.iter().map(|(p, s)| (*p, s.as_str())).collect::<Vec<_>>()).unwrap_or_else(|why| panic!("{a}, mixed: {why}"));
        assert_eq!(new.iter().map(|(p, s)| (p.clone(), s.replace("\r\n", "\n"))).collect::<BTreeMap<_, _>>(), plain, "{a}");
    }
}

/// Two files that keep something each have two, not one: a table, a list or a
/// count of the module never goes to another file with what fills it.
#[test]
fn what_a_module_remembers_stays_its_own() {
    let script = |start: &str, put: &str, take: &str| format!("const cache = {start};\nlet hits = 0;\n\nexport function memo(key, make) {{\n  if ({take}) {{\n    hits += 1;\n    return {take};\n  }}\n  const value = make(key);\n  {put};\n  return value;\n}}\n\nexport function stats() {{\n  return hits;\n}}\n\nexport function all() {{\n  return cache;\n}}\n");
    let python = |start: &str, put: &str, take: &str| format!("CACHE = {start}\n\n\ndef memo(key, make):\n    if {take}:\n        return {take}\n    value = make(key)\n    print(value, key)\n    {put}\n    return value\n\n\ndef again(key):\n    return memo(key, str)\n");
    let count = "let count = 0;\n\nexport function next(prefix, items) {\n  const out = [];\n  for (const item of items) {\n    out.push(`${prefix}-${item}-${count++}`);\n  }\n  return out.join(',');\n}\n";
    let files = [
        ("js", script("new Map()", "cache.set(key, value)", "cache.get(key)")),
        ("mjs", script("new WeakMap()", "cache.set(key, value)", "cache.get(key)")),
        ("js", script("{}", "cache[key] = value", "cache[key]")),
        ("js", script("[]", "cache.unshift(value)", "cache.find((v) => v === key)")),
        ("js", script("[]", "keep(cache, value)", "cache.find((v) => v === key)")),
        ("ts", script("new Set()", "cache.add(value)", "cache.has(key)")),
        ("js", count.to_owned()),
        ("py", python("{}", "CACHE[key] = value", "CACHE.get(key)")),
        ("py", python("[]", "CACHE.insert(0, value)", "CACHE.count(key)")),
        ("py", python("dict()", "CACHE.setdefault(key, value)", "CACHE.get(key)")),
        ("py", python("set()", "CACHE.add(value)", "key in CACHE")),
    ];
    for (end, source) in files {
        let (a, b) = (format!("a.{end}"), format!("b.{end}"));
        let user = if end == "py" { "import a\nimport b\n\n\ndef go():\n    print(a.memo(1, str), b.memo(1, repr))\n".to_owned() } else { format!("import * as a from './a.{end}';\nimport * as b from './b.{end}';\n\nexport const go = () => [a.all(), b.all()];\n") };
        for with in [false, true] {
            let mut files = vec![(a.as_str(), source.as_str()), (b.as_str(), source.as_str())];
            let main = format!("main.{end}");
            if with { files.push((&main, &user)); }
            if let Ok(new) = fixed(&files) {
                for path in [&a, &b] {
                    let own = ["const cache = ", "CACHE = ", "let count = "].iter().any(|k| new[path].contains(k));
                    assert!(own, "{path}: {new:?}");
                }
            }
        }
    }
}

/// A table that is only read is the same for all.
#[test]
fn what_never_changes_is_shared() {
    let source = "const NAMES = { a: 'one', b: 'two' };\n\nexport function label(key, items) {\n  const found = NAMES[key];\n  const out = [];\n  for (const item of items) {\n    out.push(`${found}-${item}`);\n  }\n  return out.join(',');\n}\n";
    let new = fixed(&[("a.js", source), ("b.js", source), ("main.js", "import { label } from './a.js';\nimport { label as other } from './b.js';\n\nexport const go = () => label('a', []) + other('b', []);\n")]).unwrap();
    assert_eq!(new.values().map(|s| s.matches("NAMES = ").count()).sum::<usize>(), 1, "{new:?}");
}

/// A name goes from a file only when nobody asks the file for it: through its
/// module, in the text that a test replaces, or by a call that nothing resolves.
#[test]
fn what_others_ask_a_file_for_stays_there() {
    let body = "    reply = session.get(url)\n    if reply.status != 200:\n        raise ValueError(url)\n    data = reply.json()\n    return data['items']\n";
    let of = |name: &str| format!("def {name}(url, session):\n{body}");
    let script = |name: &str| format!("export function {name}(items, limit) {{\n  let sum = 0;\n  for (const item of items) {{\n    if (item.price > limit) {{\n      sum += item.price * item.count;\n    }}\n  }}\n  return Math.round(sum);\n}}\n");
    let users = [
        "from unittest.mock import patch\nimport y\n\n\ndef test_it():\n    with patch('y.load', return_value=[1]):\n        assert y.load('u', None) == [1]\n",
        "import y\n\n\ndef go():\n    return y.load('u', None)\n",
        "import y\n\nHOOK = y.load\n",
        "import y as other\n\nHOOK = other.load\n",
        "import y\n\n\ndef go():\n    return getattr(y, 'load')('u', None)\n",
        "import importlib\n\n\ndef go(name):\n    module = importlib.import_module(name)\n    return module.load('u', None)\n",
        "from y import *\n\n\ndef go():\n    return load('u', None)\n",
        "import x\nimport y\n\nprint(callable(x.load), callable(y.load))\n",
    ];
    for (first, user) in ["fetch", "load"].into_iter().flat_map(|f| users.map(|u| (f, u))) {
        if let Ok(new) = fixed(&[("x.py", &of(first)), ("y.py", &of("load")), ("test_y.py", user)]) {
            assert!(new["y.py"].contains("def load(") || words_of(&new["y.py"]).contains(&"load"), "{first}: {user}\n{new:?}");
        }
    }
    let users = ["import * as b from './b.js';\n\nexport const go = () => b.load([], 1);\n", "import * as b from './b.js';\n\nexport const hook = b.load;\n", "export * from './b.js';\n", "export const go = async () => (await import('./b.js')).load([], 1);\n"];
    for (first, user) in ["fetch", "load"].into_iter().flat_map(|f| users.map(|u| (f, u))) {
        if let Ok(new) = fixed(&[("a.js", &script(first)), ("b.js", &script("load")), ("main.js", user)]) {
            assert!(words_of(&new["b.js"]).contains(&"load"), "{first}: {user}\n{new:?}");
        }
    }
    // The same method of something else is no reason to keep it.
    let new = fixed(&[("x.py", &of("load")), ("y.py", &format!("{}\n\ndef go():\n    return load('u', None)\n", of("load"))), ("z.py", "import json\n\n\ndef go(f):\n    return json.load(f)\n")]).unwrap();
    assert_eq!(new.values().map(|s| s.matches("def load(").count()).sum::<usize>(), 1, "{new:?}");
}

fn words_of(source: &str) -> Vec<&str> {
    source.split(|c: char| !c.is_alphanumeric() && c != '_').collect()
}

/// What the code around found not to be `null` is given as such; when nothing
/// says so, its type is asked.
#[test]
fn what_is_never_null_there_is_not_said_to_be() {
    let part = |i: &str| "const hit = line.match(/^ +- (.+)$/);\nif (hit) {\n  const value = hit[1].trim();\n  const entry = map.get(key);\n  if (entry?.list) entry.list.push(value);\n  note(value, 1);\n}\n".lines().map(|l| format!("{i}{l}\n")).collect::<String>();
    let file = |first: &str, second: &str| format!("export function note(a: string, n: number): void {{\n  console.log(a, n);\n}}\n\nexport function read(lines: string[]): Map<string, {{ list?: string[] }}> {{\n  const map = new Map<string, {{ list?: string[] }}>();\n  let key: string | null = null;\n  for (const line of lines) {{\n    if (line.startsWith(\"  \")) {{\n      if ({first}) {{\n{}      }}\n      continue;\n    }}\n    if ({second}) {{\n{}      continue;\n    }}\n    key = line.replace(\":\", \"\");\n    map.set(key, {{ list: [] }});\n  }}\n  return map;\n}}\n", part("        "), part("      "));
    let new = one("a.ts", &file("key", "key && line.length > 2"));
    assert!(new.contains("key: string") && !new.contains("key: string | null,") && !new.contains("key: string | null)"), "{new}");
    if let Ok(new) = fixed(&[("a.ts", &file("map.size", "line.length > 2"))]) {
        assert!(!new["a.ts"].contains("key: string | null,") && !new["a.ts"].contains("key: string | null)"), "{new:?}");
    }
}

/// `import type` closes no circle: the function goes beside what it calls.
#[test]
fn a_type_is_imported_as_one() {
    let part = "    const { id: found, chosen } = await resolveTask(services, id, { now });\n    const task = chosen ?? (await services.tasks.find(found));\n    note(found, 1);\n    if (!task) throw new Error(`not found: ${found}`);\n    note(task, 2);\n    note(task, 3);\n    note(task, 4);\n    note(task, 5);\n";
    let user = |n: &str| format!("import type {{ Services }} from '../cli.js';\nimport {{ note, resolveTask }} from '../services/task.js';\n\nexport async function {n}(services: Services, id: string, now: Date) {{\n    note('{n}', 0);\n{part}    return services.{n}(task, found);\n}}\n");
    let (edit, remind, plan) = (user("edit"), user("remind"), user("plan"));
    let files = [
        ("src/cli.ts", "import { edit } from './commands/edit.js';\nimport { plan } from './commands/plan.js';\nimport { remind } from './commands/remind.js';\nexport interface Services { tasks: any; edit: any; remind: any; plan: any }\nexport const all = [edit, plan, remind];\n"),
        ("src/commands/edit.ts", &edit),
        ("src/commands/remind.ts", &remind),
        ("src/commands/plan.ts", &plan),
        ("src/services/task.ts", "export function note(a: unknown, n: number) {\n    console.log(a, n);\n}\n\nexport async function resolveTask(services: unknown, id: string, o: object): Promise<{ id: string; chosen?: object }> {\n    return { id };\n}\n"),
    ];
    let new = fixed(&files).unwrap();
    let home = new.iter().find(|(p, s)| !p.contains("commands") && s.contains("services.tasks.find")).unwrap();
    assert!(home.1.contains("import type { Services } from '"), "{new:?}");
}

/// What a closure fills is the variable, not the copy of it that a function gives.
#[test]
fn swift_gives_no_copy_of_what_a_closure_fills() {
    let part = "        var channels: [Channel] = []\n        let harness = Harness { channel, _ in\n            channels.append(channel)\n            return channel.loop.done {\n                try channel.pipeline.add(Recorder())\n            }\n        }\n        note(harness, 1)\n        note(harness, 2)\n";
    let file = format!("class Tests: XCTestCase {{\n    func testOne() {{\n{part}        harness.open(1)\n        XCTAssertEqual(channels.count, 1)\n    }}\n\n    func testTwo() {{\n        start(2)\n{part}        harness.close(5)\n        XCTAssertEqual(channels.count, 0)\n        stop()\n    }}\n}}\n");
    if let Ok(new) = fixed(&[("a.swift", &file)]) {
        assert_eq!(new["a.swift"].matches("channels.append(").count(), 2, "{}", new["a.swift"]);
    }
    // Held by a function that is already there.
    let part = "        XCTAssertEqual(seen.count, 0)\n        channel.write(1)\n        channel.write(2)\n        channel.flush()\n        channel.read()\n        XCTAssertEqual(seen.count, 2)\n";
    let file = format!("class Tests: XCTestCase {{\n    func testOne() {{\n        var seen: [Int] = []\n        let channel: Channel = Channel {{ seen.append($0) }}\n{part}        channel.close()\n    }}\n\n    func testTwo() {{\n        var seen: [Int] = []\n        start(2)\n        let channel: Channel = Channel {{ seen.append($0 + 1) }}\n        channel.open()\n{part}        stop()\n    }}\n}}\n");
    if let Ok(new) = fixed(&[("a.swift", &file)]) {
        assert_eq!(new["a.swift"].matches("channel.flush()").count(), 2, "{}", new["a.swift"]);
    }
}

#[test]
fn swift_says_that_a_cast_may_give_nothing() {
    let part = "        verify(source: simple, expected: simple)\n        let attributes = try FileManager.default.attributesOfItem(atPath: path)\n        let created = attributes[.creationDate] as? Date\n        let modified = attributes[.modificationDate] as? Date\n        note(1)\n        note(2)\n";
    let file = format!("class Tests: Case {{\n    let path: String = \"a\"\n\n    func testOne() throws {{\n{part}        XCTAssertEqual(created, modified)\n    }}\n\n    func testTwo() throws {{\n        start(2)\n{part}        XCTAssertNotEqual(created, modified)\n        stop()\n    }}\n}}\n");
    let new = one("a.swift", &file);
    assert!(new.contains("-> (Date?, Date?)"), "{new}");
}

/// A text given where a character is asked too has no one type.
#[test]
fn swift_reads_the_type_of_each_place_of_a_text() {
    let of = |name: &str, c: &str| format!("    func test{name}() {{\n        let value = \"{c}\"\n        var bytes = [UInt8]()\n        append(value, to: &bytes)\n        let expected: [UInt8] = [\n            UInt8(ascii: \"a\"),\n            92,\n            UInt8(ascii: \"{c}\"),\n            UInt8(ascii: \"a\"),\n        ]\n        XCTAssertEqual(bytes, expected)\n    }}\n\n");
    let file = format!("class Tests: XCTestCase {{\n{}{}}}\n", of("One", "b"), of("Two", "c"));
    if let Ok(new) = fixed(&[("a.swift", &file)]) {
        assert_eq!(new["a.swift"].matches("UInt8(ascii: \"a\")").count(), 4, "{}", new["a.swift"]);
    }
}

/// Tags of a page are gathered by the braces around them, inside of an `if` too.
#[test]
fn swift_leaves_the_tags_of_a_page() {
    let shown = "                if shown {\n                    SVG.path(.d(\"M0 0\"), .fill(\"red\"))\n                    SVG.path(.d(\"M0 1\"), .fill(\"blue\"))\n                    SVG.path(.d(\"M0 2\"), .fill(\"green\"))\n                } else {\n                    EmptyContent()\n                }\n";
    let of = |name: &str, end: &str| format!("    @Test func {name}() async throws {{\n        let shown = false\n        try await AssertEqual(\n            g {{\n{shown}            }},\n            \"<g><path></g>\"\n        )\n{end}    }}\n\n");
    if let Ok(new) = fixed(&[("a.swift", &format!("import Testing\n\nstruct Tests {{\n{}{}}}\n", of("one", ""), of("two", "        done()\n")))]) {
        assert!(!new["a.swift"].contains("private func"), "{}", new["a.swift"]);
    }
    let some = |from: u32, to: u32| (from..to).map(|i| format!("                p(.class(\"c{i}\"), .title(\"t{i}\")) {{ \"{i}\" }}\n")).collect::<String>();
    let of = |name: &str, tags: String, end: &str| format!("    @Test func {name}() async throws {{\n        try await AssertEqual(\n            Group {{\n{tags}            }},\n            \"{name}\"\n        )\n{end}    }}\n\n");
    let all = [of("one", some(1, 7), ""), of("two", some(1, 7) + "                h1(.hidden) { title }\n", "        done()\n"), of("three", "                h2(.hidden) { title }\n".to_owned() + &some(1, 7), "        stop(3)\n        done()\n")].concat();
    if let Ok(new) = fixed(&[("a.swift", &format!("import Testing\n\nstruct Tests {{\n{all}}}\n"))]) {
        assert!(!new["a.swift"].contains("private func"), "{}", new["a.swift"]);
    }
}

/// `CodingKeys` is what each type calls its own.
#[test]
fn swift_leaves_in_its_type_what_names_a_type_of_it() {
    let of = |name: &str, more: &str| format!("private struct {name}: Encodable, Dynamic {{\n    enum CodingKeys: String, CodingKey {{\n        case message\n    }}\n\n    let message: String\n{more}\n    static func encoding(for key: CodingKey) -> Coder.Encoding {{\n        switch key {{\n        case CodingKeys.message:\n            note(key, 1)\n            note(key, 2)\n            return .attribute\n        default:\n            note(key, 3)\n            return .element\n        }}\n    }}\n}}\n\n");
    if let Ok(new) = fixed(&[("a.swift", &format!("import Foundation\n\n{}{}", of("Skipped", ""), of("Failure", "    let line: Int\n")))]) {
        assert_eq!(new["a.swift"].matches("case CodingKeys.message").count(), 2, "{}", new["a.swift"]);
    }
}

#[test]
fn swift_gives_no_view_on_what_it_was_lent() {
    let part = |n: &str| format!("    let copy = self\n    let view: Span<UInt8> = unsafe copy._unsafeView(as: UInt8.self)\n    let {n}Copy = {n}\n    let {n}View: Span<UInt8> = unsafe {n}Copy._unsafeView(as: UInt8.self)\n");
    let of = |name: &str, n: &str| format!("  public func {name}(_ {n}: RawSpan) -> Bool {{\n{}    return view.{name}({n}View)\n  }}\n\n", part(n));
    let file = format!("extension RawSpan {{\n{}{}{}{}}}\n", of("contains", "pattern"), of("starts", "prefix"), of("ends", "suffix"), of("matches", "pattern"));
    if let Ok(new) = fixed(&[("a.swift", &file)]) {
        assert!(!new["a.swift"].contains("-> (Span<UInt8>"), "{}", new["a.swift"]);
    }
}

/// The halves of an `#if` have one name: one that calls the other calls itself.
#[test]
fn a_function_never_becomes_a_call_of_itself() {
    let level = |n: u32, a: &str, b: &str| format!("#elif LEVEL == {n}\n#define check_it(c) {a}_check(c, __FILE__, __LINE__)\n#define check_release(c) {b}_check(c, __FILE__, __LINE__)\n");
    let c = format!("#ifndef A_H\n#define A_H\n#if LEVEL == 0\n#define check_it(c) disabled_check(c, __FILE__, __LINE__)\n#define check_release(c) disabled_check(c, __FILE__, __LINE__)\n{}{}#endif\n#endif\n", level(1, "disabled", "enabled"), level(2, "enabled", "enabled"));
    let part = "    let all = names.filter { !$0.isEmpty }.sorted()\n    note(all, 1)\n    note(all, 2)\n    note(all, 3)\n    return all.joined(separator: \",\")\n";
    let swift = format!("#if os(Linux)\nfunc joined(_ names: [String]) -> String {{\n{part}}}\n#else\nfunc joined(_ names: [String]) -> String {{\n{part}}}\n#endif\n\nfunc note(_ a: [String], _ n: Int) {{}}\n");
    let python = "import sys\n\nif sys.platform == 'win32':\n    def joined(names, limit):\n        kept = sorted(n for n in names if n)\n        note(kept, 1)\n        note(kept, 2)\n        return ','.join(kept[:limit])\nelse:\n    def joined(names, limit):\n        kept = sorted(n for n in names if n)\n        note(kept, 1)\n        note(kept, 2)\n        return ','.join(kept[:limit])\n";
    let barrier = |system: &str, code: &str| format!("{system}\n#define Release()   __asm__ __volatile__ (\"{code}\" : : : \"memory\")\n#define Acquire()   __asm__ __volatile__ (\"{code}\" : : : \"memory\")\n");
    let barriers = format!("#ifndef B_H\n#define B_H\n{}{}{}#endif\n#endif\n", barrier("#if defined(__powerpc__)", "lwsync"), barrier("#elif defined(__aarch64__)", "dmb ish"), barrier("#elif defined(__arm__)", "dmb ish"));
    for (path, source) in [("b.h", barriers.as_str()), ("a.h", &c), ("a.swift", &swift), ("a.py", python)] {
        if let Ok(new) = fixed(&[(path, source)]) {
            let new = &new[path];
            assert!(!new.contains("(c) check_it(c)") && !new.contains("(c) check_release(c)") && !new.contains("Release()   Release()") && !new.contains("return joined("), "{new}");
        }
    }
}

/// A third function that has a part of what two repeat takes that part too.
#[test]
fn a_third_copy_is_taken_along() {
    let part = "    val container = LinearLayout(this).apply { orientation = VERTICAL }\n    val title = TextView(this)\n    title.textSize = 14f\n    title.setText(label)\n    title.setPadding(1, 2, 3, 4)\n    container.addView(title, params(WRAP, WRAP))\n";
    let file = format!("class A {{\n  private fun one(label: Int): Layout {{\n    start(1)\n{part}    container.setTag(1)\n    container.setAlpha(2)\n    show(container, 1)\n    return container\n  }}\n\n  private fun two(label: Int): Layout {{\n    start(2)\n    start(3)\n{part}    container.setTag(1)\n    container.setAlpha(2)\n    show(container, 2)\n    return container\n  }}\n\n  private fun three(label: Int): Layout {{\n    begin(7)\n{part}    container.addView(field(label))\n    return container\n  }}\n}}\n");
    let new = one("A.kt", &file);
    assert_eq!(new.matches("title.setPadding").count(), 1, "{new}");
}

/// A closure of PHP reads what its `use` lists: the new function is given it.
#[test]
fn what_a_closure_of_php_uses_is_given() {
    let part = "        $open = prepare($form, 'one', 1);\n        $sent = send($site, $path, $form);\n        $answer = answer($site, $sent, $open);\n        record($answer, $site, 'sent', 3);\n        close($open);\n";
    let file = format!("<?php\nsection('one', static function () use ($site): void {{\n    [$path, $form] = first($site);\n{part}    check($answer, 1);\n}});\n\nsection('two', static function () use ($site): void {{\n    [$path, $form] = second($site);\n    foreach (kinds() as $kind) {{\n{part}        check($answer, $kind);\n    }}\n}});\n");
    if let Ok(new) = fixed(&[("a.php", &file)]) {
        let new = &new["a.php"];
        let head = new.lines().find(|l| l.starts_with("function ")).unwrap_or("");
        assert!(["$site", "$path", "$form"].iter().all(|v| head.contains(v)), "{new}");
    }
}

/// `function` in a method of PHP would be declared again at each call.
#[test]
fn a_closure_in_a_method_of_php_gives_a_method() {
    let part = |v: &str| format!("            if (preg_match('/a/', $text, $m)) {{\n                $at = $m[0][1] + strlen($m[0][0]);\n                $text = substr_replace($text, {v}.\"\\n\", $at, 0);\n                $text = trim($text).'!';\n                note($text, $at);\n            }}\n");
    let file = format!("<?php\nclass A\n{{\n    public function update(): void\n    {{\n        $this->task('one', function () {{\n            $text = load();\n            $dark = 'dark';\n            $light = 'light';\n{}{}            save($text);\n        }});\n    }}\n}}\n", part("$dark"), part("$light"));
    if let Ok(new) = fixed(&[("a.php", &file)]) {
        let new = &new["a.php"];
        assert!(!new.lines().any(|l| l.trim_start().starts_with("function ")), "{new}");
        assert!(new.contains("preg_match('/a/', $text, $m)"), "{new}");
        assert!(new.matches("$m[0][1]").count() == 2 || new.contains("$m)\n") || new.contains("$m,") , "{new}");
    }
}

/// A `typedef` of the function around, and a parameter that is a function, stay there.
#[test]
fn what_only_the_function_around_declares_is_not_read_elsewhere() {
    let body = |n: &str, ty: &str| format!("static int cmp_{n}(const char *what, unsigned va, {ty} (*ours)(Engine *), int mid)\n{{\n    typedef {ty} (*fn)(Engine *);\n    int i, bad = 0, n = 0;\n    for (i = 0; i < 9; i++) {{\n        long ra, rb;\n        setup(i, mid);\n        ra = ORIG(fn, va)(g_a);\n        rb = ours(g_b);\n        n++;\n        bad += differ(what, i, ra, rb);\n    }}\n    fprintf(stderr, \"%s %d/%d identical\\n\", what, n - bad, n);\n    return bad != 0;\n}}\n\n");
    let file = format!("#include <stdio.h>\n\n{}{}", body("i", "int"), body("b", "char"));
    if let Ok(new) = fixed(&[("a.c", &file)]) {
        assert_eq!(new["a.c"].matches("ORIG(fn, va)").count(), 2, "{}", new["a.c"]);
    }
}

/// `finalize` takes the hasher away: it is given, not lent.
#[test]
fn what_a_method_consumes_is_given() {
    let part = "    let digest = hasher.finalize();\n    let mut hex = String::with_capacity(64);\n    for byte in digest {\n        hex.push_str(&two(byte));\n    }\n";
    let file = format!("use sha2::Sha256;\n\nfn of_bytes(bytes: &[u8]) -> String {{\n    let mut hasher: Sha256 = Sha256::new();\n    hasher.update(bytes);\n{part}    hex\n}}\n\nfn of_file(path: &str) -> Option<String> {{\n    let mut hasher: Sha256 = Sha256::new();\n    for line in lines(path) {{\n        hasher.update(line);\n    }}\n{part}    Some(hex)\n}}\n");
    if let Ok(new) = fixed(&[("src/a.rs", &file)]) {
        assert!(!new["src/a.rs"].contains("&mut hasher") && !new["src/a.rs"].contains("&hasher"), "{}", new["src/a.rs"]);
    }
}

/// `Any` in what it returns is imported, or Python stops at the `def`.
#[test]
fn any_is_imported_with_the_type_that_says_it() {
    let part = "    data = load(path)\n    result = {\"url\": data[\"url\"], \"id\": data[\"id\"]}\n    if data.get(\"kept\"):\n        result[\"kept\"] = True\n    note(path, result)\n";
    let file = format!("import os\n\n\ndef first(path: str) -> dict:\n    start(1)\n{part}    result[\"one\"] = 1\n    return result\n\n\ndef second(path: str) -> dict:\n    begin(2)\n    check(path)\n{part}    return done(result, 2)\n");
    if let Ok(new) = fixed(&[("a.py", &file)]) {
        let new = &new["a.py"];
        let says = new.lines().any(|l| l.starts_with("def ") && l.contains("Any"));
        assert!(!says || new.contains("from typing import Any"), "{new}");
    }
}

/// `"peer"` in a text is no use of the package.
#[test]
fn a_package_of_go_that_only_a_text_names_goes() {
    let part = "\taddr := \"unknown\"\n\tif p, ok := peer.FromContext(ctx); ok && p.Addr != nil {\n\t\taddr = p.Addr.String()\n\t}\n\tmark(addr, 1)\n";
    let file = |n: &str, last: &str| format!("package a\n\nimport (\n\t\"context\"\n\t\"google.golang.org/grpc/peer\"\n)\n\nfunc {n}(ctx context.Context) string {{\n\tstart(\"{n}\")\n{part}{last}}}\n");
    if let Ok(new) = fixed(&[("a.go", &file("First", "\treturn addr + \"!\"\n")), ("b.go", &file("Second", "\tlog(\"peer\", addr)\n\treturn addr\n"))]) {
        for source in new.values() {
            assert_eq!(source.contains("grpc/peer"), source.contains("peer.From"), "{source}");
        }
    }
}

/// `@Suite struct Tests {` is where they are, not a mark of the first function.
#[test]
fn swift_adds_a_method_inside_of_a_marked_type() {
    let of = |name: &str, end: &str| format!("    @Test func {name}() {{\n        let parser = Parser(\n            table: Table(),\n            decoder: Decoder()\n        )\n        let song = Song(name: \"a\")\n        note(song, 1)\n        note(song, 2)\n        note(song, 3)\n{end}    }}\n");
    let ends = ["        #expect(parser.parse(song: song, at: 10) == 1)\n", "        while parser.busy {\n            parser.wait(song)\n        }\n", "        let all = [song].filter { parser.takes($0) }\n        #expect(all.isEmpty)\n        stop()\n"];
    let file = format!("import Testing\n\nclass Parser {{\n    init(table: Table, decoder: Decoder) {{}}\n}}\n\nclass Song {{\n    init(name: String) {{}}\n}}\n\n@Suite struct Tests {{\n{}\n{}\n{}}}\n", of("one", ends[0]), of("two", ends[1]), of("three", ends[2]));
    let new = one("a.swift", &file);
    assert!(new.find("private func").unwrap() > new.find("@Suite struct").unwrap(), "{new}");
}

/// What is set again is no parameter, and what may cross threads says so.
#[test]
fn swift_keeps_a_variable_and_the_marks_of_a_closure() {
    let part = |start: &str| format!("            var result = {start}\n            switch relation.lhs {{\n            case .optional(let optional):\n                result = try evaluate(optional: optional)\n            case .condition(let condition):\n                result = try evaluate(condition: condition)\n            case .value(let value):\n                result = try evaluate(value: value)\n            }}\n");
    let file = format!("final class Env {{\n    func evaluate(relation: Relation) throws -> Bool {{\n        switch relation.term {{\n        case .all:\n{}            if !result {{\n                return result\n            }}\n            result = more(1)\n            return result\n        case .any:\n{}            if result {{\n                return result\n            }}\n            note(2)\n            result = more(2)\n            return result\n        }}\n    }}\n}}\n", part("true"), part("false"));
    if let Ok(new) = fixed(&[("a.swift", &file)]) {
        assert!(!new["a.swift"].contains("_ result: Bool"), "{}", new["a.swift"]);
    }
    let part = "        server.errors = errors\n        server.start { [weak self] value in\n            guard let self else { return }\n            self.note(value, 1)\n            self.note(value, 2)\n            answer(value)\n        }\n";
    let head = "errors: [Int], answer: @escaping @Sendable (Int) -> Void";
    let file = format!("final class Tests {{\n    let server = Server()\n\n    func one({head}) {{\n        begin(1)\n{part}        stop(1)\n    }}\n\n    func two(limit: Int, {head}) {{\n{part}        stop(limit)\n        begin(limit)\n    }}\n}}\n");
    if let Ok(new) = fixed(&[("a.swift", &file)]) {
        let new = &new["a.swift"];
        assert_eq!(new.matches("(Int) -> Void").count(), new.matches("@escaping @Sendable (Int) -> Void").count(), "{new}");
    }
}

#[test]
fn swift_never_calls_deinit() {
    let part = "        cancelled = true\n        task?.cancel()\n        task = nil\n        note(1)\n        note(2)\n";
    let file = format!("public actor Work {{\n    var cancelled = false\n    var task: Job?\n\n    deinit {{\n{part}    }}\n\n    public func cancel() {{\n{part}    }}\n}}\n");
    if let Ok(new) = fixed(&[("a.swift", &file)]) {
        // Nor does the `deinit` of an actor call what the actor protects.
        assert!(!new["a.swift"].contains("deinit()") && !new["a.swift"].contains("self.cancel()"), "{}", new["a.swift"]);
    }
}

/// A variable that each copy names in its way gets the name that is given.
#[test]
fn a_head_names_what_the_part_calls_its_own() {
    let part = |v: &str, k: &str| format!("  const {v} = first({k});\n  {v}.open(1);\n  {v}.sign({k}, 'a');\n  {v}.seal();\n  send({v}, {k});\n");
    let file = format!("function one(id) {{\n  begin(1);\n{}  done(1);\n  log(id);\n}}\n\nfunction two(id) {{\n  start(2, id);\n{}  finish(2);\n}}\n", part("lastKey", "id"), part("batchKey", "id"));
    let (open, new) = chosen(&[("a.js", &file)], "sendKey(lastKey as key)");
    assert!(open.values.contains(&"lastKey".to_owned()), "{open:?}");
    let new = &new.unwrap()["a.js"];
    assert!(new.contains("const key = first(id);") && new.contains("send(key, id);") && !new.contains("lastKey"), "{new}");
}

/// What the function answers is given back as it is.
#[test]
fn the_answer_of_the_new_function_is_returned() {
    let part = "  b.last = now;\n  note(b, now);\n  if (b.tokens < 1) return false;\n  b.tokens -= 1;\n  save(b);\n";
    let file = format!("function one(id, now) {{\n  const b = first(id);\n{part}  return true;\n}}\n\nfunction two(id, now) {{\n  const b = second(id, 2);\n  check(b);\n{part}  return true;\n}}\n");
    let new = one("a.js", &file);
    assert!(!new.contains("return false;\n  return true;"), "{new}");
    assert!(new.matches("return ").count() < 6, "{new}");
}

/// A type that somebody gives is known where the function goes, or is not written.
#[test]
fn a_type_that_the_file_does_not_know_is_refused() {
    let part = "  const found = tx.select(id);\n  if (!found) throw new Error('none');\n  tx.lock(found, id);\n  check(found, 1);\n  tx.close(id, found);\n";
    let file = format!("import {{ run }} from './run'\n\nexport function one(id: number) {{\n  const tx = run(id);\n{part}  first(id);\n}}\n\nexport function two(id: number) {{\n  begin(id);\n  const tx = run(id);\n  start(id);\n{part}  second(id, 2);\n}}\n");
    let (open, new) = chosen(&[("a.ts", &file)], "lockOne(tx: Transaction)");
    assert!(open.types.contains(&"tx".to_owned()), "{open:?}");
    assert!(new.unwrap_err().contains("`Transaction` is not known"));
    let (_, new) = chosen(&[("a.ts", &file)], "lockOne(tx: import('./run').Transaction)");
    assert!(new.unwrap()["a.ts"].contains("tx: import('./run').Transaction"));
}

/// Rust: what the list of a `use` keeps for nothing goes, and the rest stays.
#[test]
fn a_use_of_rust_loses_what_is_gone() {
    let part = "    let all = Builder::new(name);\n    let mut total = 0;\n    for one in all.items() {\n        total += weigh(one, name);\n        note(total);\n    }\n";
    let file = |n: &str, end: &str| format!("use crate::make::{{Builder, Other}};\n\npub fn {n}(name: &str) -> u32 {{\n    let other = Other::of(name);\n    other.{n}();\n{part}{end}}}\n");
    if let Ok(new) = fixed(&[("src/a.rs", &file("one", "    total\n")), ("src/b.rs", &file("two", "    total + 1\n"))]) {
        for source in new.values() {
            assert_eq!(source.split_once("\n\n").unwrap().0.contains("Builder"), source.contains("Builder::new"), "{source}");
        }
    }
}

/// `return ips, nil` gives more than what the new function does.
#[test]
fn a_go_function_that_returns_more_keeps_it() {
    let part = "\tips := make([]string, 0, len(all))\n\tfor _, a := range all {\n\t\tif a != \"\" {\n\t\t\tips = append(ips, a+\"!\")\n\t\t}\n\t}\n";
    let file = format!("package a\n\nfunc First(all []string, n int) ([]string, error) {{\n\tMark(n)\n{part}\treturn ips, nil\n}}\n\nfunc Second(all []string) int {{\n\tMark(2)\n\tMark(3)\n{part}\treturn len(ips)\n}}\n\nfunc Mark(n int) {{}}\n");
    let new = one("a.go", &file);
    assert!(new.contains("ips, nil") && new.contains("return len("), "{new}");
}

/// A function written in another one reads the variables of it.
#[test]
fn a_function_inside_another_reads_its_variables() {
    let part = "      if (picked && gone.has(picked.path)) {\n        setPicked(null);\n        setText(null);\n        setFiles([]);\n      }\n      setShown(false);\n      setMany(new Set());\n      setLast(null);\n";
    let file = format!("export function Home(props) {{\n  const [picked, setPicked] = useState(null);\n  const [text, setText] = useState(null);\n  const [files, setFiles] = useState([]);\n  const [shown, setShown] = useState(false);\n  const [many, setMany] = useState(null);\n  const [last, setLast] = useState(null);\n  const remove = useCallback(async () => {{\n      const gone = first(many);\n      await start(1);\n{part}      await load(1, text);\n  }}, [many]);\n  const drop = useCallback(async () => {{\n      const gone = second(many, 2);\n{part}      check(files, shown, last);\n  }}, [many]);\n  return view(remove, drop);\n}}\n");
    let new = one("a.js", &file);
    assert_eq!(new.matches("setText(null)").count(), 1, "{new}");
}

/// `import a, { b } from "x"` is two imports and one statement.
#[test]
fn a_statement_with_two_imports_is_read_once() {
    let part = "  const found = pick(id, 1);\n  found.open(1);\n  found.sign(id, 'a');\n  found.seal();\n  send(found, id);\n";
    for pad in ["", "a", "ab", "abc"] {
        let file = format!("import React, {{ pick }} from './pick';\n// {pad}{}\nimport {{ send }} from './send';\n\nexport function one(id) {{\n  begin(1);\n{part}  done(1);\n}}\n\nexport function two(id) {{\n  start(2, id);\n{part}  finish(2);\n}}\n", "é本".repeat(30));
        let _ = fixed(&[("a.js", &file)]);
    }
}

/// What a loop sets at each turn is not asked of who calls.
#[test]
fn the_variable_of_a_loop_is_not_given() {
    let part = |f: &str| format!("    add_hint({f})\n    note({f}, 1)\n    for key in ('one', 'two', 'three'):\n        watch(key).trace('write', show)\n        note(key, 2)\n");
    let file = format!("def first(a):\n    start(a)\n    b = make(a)\n    for key in ('x', 'y'):\n        add(key)\n{}    begin(b)\n    for key in ('z', 't'):\n        add(key, 1)\n\n\ndef second(a):\n    for key in ('u', 'v'):\n        add(key, 2)\n{}    show(a)\n", part("b"), part("a"));
    let new = one("a.py", &file);
    assert!(!new.contains("key = "), "{new}");
    assert!(!new.lines().any(|l| l.starts_with("def ") && l.contains("key")), "{new}");
}

/// In C the counter goes with its loop.
#[test]
fn the_counter_of_a_loop_goes_with_it() {
    let part = "    for (i = 0; i < 5; i++) {\n        state[i].flags &= 0xfc;\n        state[i].pending = -1;\n        state[i].owner = -1;\n        mark(state, i);\n    }\n";
    let file = format!("static void first(int p)\n{{\n    int i;\n    for (i = 0; i < 2; i++)\n        note(p, i);\n{part}}}\n\nstatic void second(int q)\n{{\n    int i;\n    begin(q);\n    for (i = 0; i < 3; i++)\n        show(q, i);\n{part}}}\n");
    if let Ok(new) = fixed(&[("a.c", &file)]) {
        assert!(!new["a.c"].contains("(int i)") && !new["a.c"].contains("(i);"), "{}", new["a.c"]);
    }
}

/// `sizeof` of an array is not that of what a function is given.
#[test]
fn the_size_of_an_array_is_not_measured_elsewhere() {
    let part = "    if (isnan(p->price))\n        snprintf(text, sizeof(text), \"none,\");\n    else\n        snprintf(text, sizeof(text), \"%.8g,\", p->price);\n    note(p, 1);\n    note(p, 2);\n";
    let file = format!("static int first(const item *p)\n{{\n    char text[96];\n    begin(text);\n{part}    return add(text);\n}}\n\nstatic int second(const item *p)\n{{\n    char text[96];\n    start(text, 2);\n    check(p);\n{part}    return put(text, 3);\n}}\n");
    let why = fixed(&[("a.c", &file)]);
    assert!(why.is_err() || !why.as_ref().unwrap()["a.c"].contains("text);\n    return"), "{why:?}");
}

/// After `if (!found) throw`, TypeScript knows that `found` is there.
#[test]
fn what_a_guard_assures_stays() {
    let part = "  if (!found) throw new Error('none');\n  if (found.state !== 'open') throw new Error(`it is ${found.state}`);\n  note(found.id, 1);\n  note(found.id, 2);\n";
    let file = format!("export async function one(id: string) {{\n  const found = await first(id);\n{part}  return found.name;\n}}\n\nexport async function two(id: string) {{\n  begin(id);\n  const found = await second(id, 2);\n{part}  save(found.name, 1);\n}}\n");
    if let Ok(new) = fixed(&[("a.ts", &file)]) {
        assert_eq!(new["a.ts"].matches("throw new Error('none')").count(), 2, "{}", new["a.ts"]);
    }
}

/// `guard let` declares for what follows it.
#[test]
fn what_guard_gives_is_declared() {
    let part = "    prepare(self.path)\n    note(self.path, 1)\n    note(self.path, 2)\n    guard let engine = self.engine else {\n      fatalError(\"none\")\n    }\n";
    let file = format!("final class A {{\n  var engine: Engine?\n  var path: String = \"\"\n\n  func one(_ a: Int) -> Int {{\n    begin(a)\n{part}    return engine.first(a)\n  }}\n\n  func two(_ a: Int) -> Int {{\n    start(a, 2)\n    check(a)\n{part}    return engine.second(a, 3)\n  }}\n}}\n");
    if let Ok(new) = fixed(&[("A.swift", &file)]) {
        let new = &new["A.swift"];
        assert!(!new.lines().any(|l| l.trim_start().starts_with("engine = ")), "{new}");
    }
}

/// `&mut` is written where it is called too.
#[test]
fn what_is_changed_is_lent_so() {
    let part = |u: &str| format!("    let page = fetch({u});\n    for name in links(&page) {{\n        if seen.contains(&name) {{\n            continue;\n        }}\n        seen.insert(name.clone());\n        out.push(name);\n    }}\n");
    let file = format!("fn all() -> Vec<String> {{\n    let mut out = Vec::new();\n    let mut seen = HashSet::new();\n{}    begin(1);\n{}    out.sort();\n    out\n}}\n", part("\"one\""), part("\"two\""));
    let (_, new) = chosen(&[("src/a.rs", &file)], "add_links(seen: &mut HashSet<String>, out: &mut Vec<String>)");
    if let Ok(new) = new {
        assert!(new["src/a.rs"].contains("&mut seen") && new["src/a.rs"].contains("&mut out"), "{}", new["src/a.rs"]);
    }
}

/// A change that would cut a letter in two is refused, not an error of ours.
#[test]
fn a_letter_is_never_cut() {
    let edit = |start, end| sci_fix::Edit { path: "a.py".into(), start, end, text: "x".into() };
    assert!(sci_fix::apply("é = 1\n", vec![&edit(1, 2)]).is_err());
    assert_eq!(sci_fix::apply("é = 1\n", vec![&edit(0, 2)]).unwrap(), "x = 1\n");
}

/// What is lent already is not lent again.
#[test]
fn what_is_lent_is_not_lent_again() {
    let part = "    popover.set_menu(Some(&menu));\n    popover.point(rect.x, rect.y);\n    popover.size(rect.w, rect.h);\n    popover.popup();\n    mark(popover, 1);\n";
    let file = format!("fn first(popover: &Popover) {{\n    let menu = build(1);\n    let rect = &bounds()[0];\n    begin(1);\n{part}}}\n\nfn second(popover: &Popover) {{\n    let rect = &bounds()[1];\n    let menu = other(2, 3);\n    start(2);\n    check(2);\n{part}}}\n");
    let (_, new) = chosen(&[("src/a.rs", &file)], "popup(menu: &Menu, rect: &Rect)");
    if let Ok(new) = new {
        let new = &new["src/a.rs"];
        assert!(new.contains("Some(menu)") && new.contains("&menu") && !new.contains("&rect"), "{new}");
    }
}

/// `hop, win = 110, 1024`: two numbers, not a tuple each.
#[test]
fn names_set_together_have_a_type_each() {
    let part = "    window = make(win)\n    parts = []\n    for first in range(0, frames, hop):\n        parts.append(window[first] * hop)\n        note(first, win)\n    flux = join(parts)\n";
    let file = format!("def one(frames: int) -> int:\n    hop, win = 110, 1024\n    begin(1)\n{part}    return flux + 1\n\n\ndef two(frames: int) -> int:\n    hop, win = 110, 1024\n    start(2)\n    check(frames)\n{part}    return done(flux, 2)\n");
    if let Ok(new) = fixed(&[("a.py", &file)]) {
        assert!(!new["a.py"].contains("tuple["), "{}", new["a.py"]);
    }
}

/// The two branches of one question are not called twice.
#[test]
fn two_branches_that_say_the_same_stay() {
    let part = "        if (speed[p] < 9) {\n            if (idle[p] > 5)\n                rev[p] = random() + 7;\n            else\n                idle[p]++;\n        } else {\n            idle[p] = 0;\n        }\n        note(p, 1);\n        note(p, 2);\n";
    let file = format!("static void update(int p)\n{{\n    begin(p);\n    if (mode(p) != 1) {{\n{part}    }} else {{\n{part}    }}\n    finish(p);\n}}\n");
    assert!(fixed(&[("a.c", &file)]).is_err());
}

/// What answers over the web does not go among the tables of a database.
#[test]
fn a_framework_does_not_enter_a_file_without_it() {
    let part = |detail: &str| format!("    found = db.scalar(select(Message).where(Message.id == wanted, Message.owner == owner.id))\n    if not found:\n        raise HTTPException(status_code=404, detail=\"{detail}\")\n    db.touch(found)\n    db.mark(found, 1)\n");
    let user = |n: &str, d: &str, end: &str| format!("from fastapi import HTTPException\nfrom sqlalchemy import select\n\nfrom .models import Message\n\n\ndef {n}(db, owner, wanted):\n    start(\"{n}\")\n{}    {end}\n", part(d));
    let files = [
        ("app/__init__.py", String::new()),
        ("app/models.py", "from sqlalchemy import Column, select\n\n\nclass Message:\n    id = Column(int)\n    owner = Column(int)\n\n\ndef latest(db):\n    return db.scalar(select(Message))\n".into()),
        ("app/react.py", user("react", "Message not found", "return found.id")),
        ("app/quote.py", user("quote", "No such message", "return found, 2")),
    ];
    let files: Vec<(&str, &str)> = files.iter().map(|(p, s)| (*p, s.as_str())).collect();
    if let Ok(new) = fixed(&files) {
        assert!(!new["app/models.py"].contains("fastapi"), "{}", new["app/models.py"]);
    }
}

/// `drop.contains(i)` asks for no `&mut Vec`.
#[test]
fn what_is_only_read_is_lent_to_read() {
    let part = |v: &str| format!("    let kept: Vec<String> = {v}\n        .into_iter()\n        .enumerate()\n        .filter(|(i, _)| !drop.contains(i))\n        .map(|(_, s)| s)\n        .collect();\n");
    let body = |n: &str, v: &str, end: &str| format!("pub fn {n}(wanted: &str) -> usize {{\n    let {v}: Vec<String> = load(wanted);\n    let mut drop: Vec<usize> = Vec::new();\n    drop.push({n}_at(wanted));\n{}    {end}\n}}\n\n", part(v));
    let file = body("one", "linked", "save(kept, 1)") + &body("two", "members", "send(kept)");
    if let Ok(new) = fixed(&[("src/a.rs", &file)]) {
        assert!(!new["src/a.rs"].contains("&mut Vec"), "{}", new["src/a.rs"]);
    }
}

/// What is given and what is done to another value: two things under one name.
#[test]
fn a_function_of_two_things_is_said() {
    let part = "    if (args.last) contact.last = clean(args.last);\n    if (args.firm) contact.firm = clean(args.firm);\n    if (args.phone) contact.phones = [label('main', args.phone)];\n    const request = newRequest(7);\n";
    let file = |part: &str| format!("export function create(args, contact) {{\n  open(contact);\n  log('create', args.id);\n{part}  for (const g of args.groups) request.add(contact, g);\n  return send(request);\n}}\n\nexport function update(args, contact) {{\n  if (!find(contact, 2)) throw new Error('none');\n{part}  request.update(contact);\n  while (busy(args)) wait(3);\n  return push(request, 3);\n}}\n");
    let doubt = |source: &str| {
        let fixes = proposed(&[("a.mjs", source)]);
        assert!(!fixes.is_empty());
        fixes.into_iter().any(|f| f.doubt.is_some_and(|d| d.contains("two things")))
    };
    assert!(doubt(&file(part)));
    assert!(!doubt(&file(&part.replace("newRequest(7)", "newRequest(contact)"))));
}

/// Every correction of these files, none written.
fn proposed(files: &[(&str, &str)]) -> Vec<sci_fix::Fix> {
    let dir = tempfile::tempdir().unwrap();
    for (path, source) in files {
        std::fs::write(dir.path().join(path), source).unwrap();
    }
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    let all = engine.copies(&state, &functions, true);
    all.iter().filter_map(|f| sci_fix::propose(&engine, &state, &functions, f).map_err(|why| println!("{why}")).ok()).collect()
}

/// `catch (Exception e)` around each place is no proof that anything is thrown.
#[test]
fn what_is_caught_for_safety_is_not_declared() {
    let part = "                if (hasText(user)) {\n                    query.eq(\"user\", user.trim());\n                }\n                if (hasText(role)) {\n                    query.eq(\"role\", role.trim());\n                }\n                if (hasText(kind)) {\n                    query.eq(\"kind\", kind.trim());\n                }\n";
    let of = |n: &str, end: &str| format!("    List<String> {n}(String user, String role, String kind) {{\n        try {{\n                Query query = start(\"{n}\");\n{part}                return query.{end};\n        }} catch (Exception e) {{\n            return List.of();\n        }}\n    }}\n\n");
    let class = |more: &str| format!("package shop;\n\nimport java.util.List;\n\nclass Events {{\n{}{}{more}}}\n", of("byUser", "all()"), of("byRole", "first(3)"));
    let elsewhere = "    boolean named(Query query, String user) {\n        query = start(user);\n        query.eq(\"a\", user.trim());\n        return hasText(user);\n    }\n";
    let fixes = proposed(&[("Events.java", &class(elsewhere))]);
    assert!(!fixes.is_empty() && fixes.iter().all(|f| !f.diff.contains("throws")));
    assert!(proposed(&[("Events.java", &class(""))]).iter().all(|f| f.doubt.as_ref().is_some_and(|d| d.contains("catches everything"))));
}

/// `{(() => { return f(a); })()}` says no more than `{f(a)}`.
#[test]
fn a_function_called_at_once_goes_with_its_code() {
    let part = |a: &str| format!("      {{(() => {{\n        const kept = {a}.filter((c) => c.open);\n        if (kept.length === 0) return null;\n        const names = kept.map((c) => c.name).sort();\n        note(names, 1);\n        note(kept, 2);\n        return <b>{{names.join(', ')}}</b>;\n      }})()}}\n");
    let file = format!("export function One({{ rows }}) {{\n  open(rows, 1);\n  return (\n    <div>\n{}    </div>\n  );\n}}\n\nexport function Two({{ lines }}) {{\n  return (\n    <p title=\"two\">\n      {{lines.length}}\n{}    </p>\n  );\n}}\n", part("rows"), part("lines"));
    let new = one("a.jsx", &file);
    assert!(!new.contains("(() =>") && new.contains("(rows)}\n") && new.contains("(lines)}\n"), "{new}");
}

/// What a reader asks of a new function: its types where the file says them, names
/// before the values of Swift, lines no longer than the others.
#[test]
fn a_new_function_is_written_as_the_others() {
    let php = |f: &str, more: &str| format!("    public function {f}(Request $request, int $id): string\n    {{\n        $this->log('{f}');\n        $user = $request->user();\n        if ($user === null) {{\n            $this->fail(404);\n        }}\n        $this->seen($user, $id);\n        $this->count($id, 2);\n        $this->tell($user, $id);\n{more}        return '{f}';\n    }}\n\n");
    let file = format!("<?php\n\nclass Pages\n{{\n{}{}}}\n", php("show", ""), php("edit", "        $this->log('more');\n        $this->log('done');\n"));
    let new = fixed(&[("Pages.php", &file)]);
    if let Ok(new) = &new {
        let head = new["Pages.php"].lines().find(|l| l.contains("private function")).unwrap();
        assert!(head.contains("Request $request, int $id") && head.ends_with("): void"), "{head}");
    } else {
        panic!("{new:?}");
    }
    let rust = |f: &str, n: u32| format!("pub fn {f}(first_long_name: &[i32], second_long_name: &[i32], third_long_name: usize) -> usize {{\n    begin({n});\n    let mut total = 0;\n    for (a, b) in first_long_name.iter().zip(second_long_name) {{\n        if a > b {{\n            total += third_long_name;\n        }}\n    }}\n    println!(\"{{total}}\");\n    println!(\"{{total}} {{third_long_name}}\");\n    note(total + {n})\n}}\n\n");
    if let Ok(new) = fixed(&[("Cargo.toml", "[package]\nname = \"demo\"\n"), ("src/lib.rs", &format!("{}{}", rust("one", 1), rust("two", 2)))]) {
        assert!(new["src/lib.rs"].lines().all(|l| l.len() <= 100), "{new:?}");
    }
}

/// What a line says before the work stays with the place, and so does a value it only takes.
#[test]
fn a_heading_is_not_part_of_the_work() {
    let part = |f: &str| format!("def {f}(rows, out):\n    print(\"== {f}\")\n    total = 0\n    for row in rows:\n        if row.price > 3:\n            total += row.price * row.count\n    total = round(total, 2)\n    out.write(str(total))\n    out.flush()\n    print(\"{f} ends\")\n    print(\"{f} ends again\")\n    return \"{f}\"\n\n\n");
    let new = one("a.py", &format!("{}{}", part("first"), part("second")));
    assert_eq!(new.matches("print(\"== ").count(), 2, "{new}");
}

/// A constant of each place, a total that goes in and out, a private name of another
/// module: a reader refuses them.
#[test]
fn what_a_reader_refuses_is_not_written() {
    let sort = |f: &str, more: &str| format!("function {f}(goals) {{\n{more}  var ORDER = ['L', 'R', 'G'];\n  return goals.slice().sort(function(a, b) {{\n    var ai = ORDER.indexOf(a.filter);\n    var bi = ORDER.indexOf(b.filter);\n    if (ai < 0) ai = ORDER.length;\n    if (bi < 0) bi = ORDER.length;\n    if (ai !== bi) return ai - bi;\n    return b.size - a.size;\n  }});\n}}\n\n");
    let new = fixed(&[("a.js", &format!("{}{}", sort("one", ""), sort("two", "  console.log(goals);\n  console.log(goals.length);\n")))]);
    assert!(new.as_ref().map_or_else(|why| why.contains("`ORDER` is a constant"), |n| !n["a.js"].contains(", ORDER)")), "{new:?}");
    let count = |f: &str, n: u32| format!("def {f}(items):\n    total = {n}\n    start({n})\n    for item in items:\n        if item.kind == \"text\":\n            total += len(item.text)\n        elif item.kind == \"image\":\n            total += 300\n        else:\n            raise ValueError(item)\n    return total * {n}\n\n\n");
    let new = fixed(&[("a.py", &format!("{}{}", count("first", 2), count("second", 5)))]);
    assert!(new.as_ref().map_or(true, |n| !n["a.py"].contains(", total)")), "{new:?}");
    let now = |f: &str, n: u32| format!("from clock import utc\n\n\ndef _now():\n    return utc()\n\n\ndef {f}(status, count):\n    begin({n})\n    payload = {{\"status\": status, \"at\": _now()}}\n    if count is not None:\n        payload[\"count\"] = count\n    if status == \"error\":\n        payload[\"stage\"] = \"ERROR\"\n    send(payload)\n    close(_now())\n    return {n}\n\n\ndef again():\n    return _now()\n");
    let new = fixed(&[("shop/__init__.py", ""), ("shop/clock.py", "def utc():\n    return 1\n"), ("shop/a.py", &now("one", 1)), ("shop/b.py", &now("two", 2))]);
    assert!(new.as_ref().map_or(true, |n| n.values().all(|s| !s.contains("import _now"))), "{new:?}");
}

/// Hooks are called by hooks.
#[test]
fn what_calls_hooks_is_named_as_one() {
    let list = |f: &str, url: &str| format!("import {{ useEffect, useState }} from 'react';\n\nexport function {f}({{ team }}) {{\n  const [rows, setRows] = useState([]);\n  useEffect(() => {{\n    load('{url}', team).then((d) => setRows(d.items));\n  }}, [team]);\n  report(rows);\n  report(team);\n  return rows.length;\n}}\n");
    if let Ok(new) = fixed(&[("a.js", &list("Users", "/users")), ("b.js", &list("Orders", "/orders"))]) {
        for l in new.values().flat_map(|s| s.lines()).filter(|l| l.contains("export function")) {
            assert!(["Users", "Orders", "use"].iter().any(|w| l.contains(&format!("function {w}"))), "{l}");
        }
    }
}

/// A date is no part of what the reader of transcripts is for.
#[test]
fn what_is_general_goes_to_a_file_of_its_own() {
    let read = "function readLines(path) {\n  const out = [];\n  for (const line of String(path).split('\\n')) {\n    if (!line.trim()) continue;\n    try {\n      out.push(JSON.parse(line));\n    } catch {\n      out.push(null);\n    }\n  }\n  return out;\n}\n";
    let user = |n: u32| format!("import {{ parseTranscript }} from './transcript.js';\n\n{read}\nexport function go{n}(p) {{\n  return parseTranscript(readLines(p));\n}}\n");
    let new = fixed(&[("a.js", &user(1)), ("b.js", &user(2)), ("transcript.js", "export function parseTranscript(lines) {\n  return lines.filter(Boolean).map((l) => l.text);\n}\n")]);
    assert!(new.as_ref().map_or(true, |n| !n["transcript.js"].contains("readLines")), "{new:?}");
}

/// The one that is left says what only one of the copies said, but not that it is a copy.
#[test]
fn the_documentation_is_kept() {
    let body = "const actorOf = (request) => {\n  const token = bearer(request);\n  if (token === null) {\n    return fail('missing');\n  }\n  const session = check(token);\n  report(session);\n  return session.role;\n};\n";
    let user = |n: u32, doc: &str| format!("import {{ bearer, check, fail, report }} from '../infra/http.js';\n\n{doc}{body}\nexport const go{n} = (r) => actorOf(r);\n");
    let new = fixed(&[("shop/a.js", &user(1, "")), ("shop/b.js", &user(2, "/** Who asks: a token, then a role (mirrors a). */\n")), ("infra/http.js", "export const bearer = (r) => r.token;\nexport const check = (t) => t;\nexport const fail = (m) => m;\nexport const report = (s) => s;\n")]).unwrap();
    let all = new.values().cloned().collect::<Vec<_>>().join("\n");
    assert_eq!((all.matches("const actorOf").count(), all.matches("/** Who asks: a token, then a role. */").count()), (1, 1), "{all}");
}

/// A name given with the values as they are; one that is refused says why.
#[test]
fn a_head_may_only_name_the_values() {
    let part = |f: &str, item: &str| format!("def {f}(items, limit):\n    begin(\"{f}\")\n    total = 0\n    for {item} in items:\n        if {item}.price > limit:\n            total += {item}.price * {item}.count\n    total = round(total, 2)\n    print(total)\n    return \"{f}\"\n\n\n");
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.py"), format!("{}{}", part("first", "item"), part("second", "row"))).unwrap();
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    let family = &engine.copies(&state, &functions, true)[0];
    for (head, fine) in [("spent(items, limit)", true), ("spent(items as rows, limit)", true), ("spent(items as limit)", false)] {
        let done = sci_fix::Project::new(&engine, &state).propose_as(family, head);
        assert_eq!(done.is_ok(), fine, "{head}: {:?}", done.map(|d| d.diff));
    }
}

/// What one file of a package of Go declares is the same in the others.
#[test]
fn a_package_of_go_shares_its_names() {
    let part = |n: u32| format!("\tdata := place(dir)\n\tif len(data) > {n} {{\n\t\tlog.Println(\"long\", data)\n\t\tdata = data[:LIMIT]\n\t}}\n\tfor _, r := range data {{\n\t\tif r == '/' {{\n\t\t\ttarget(LIMIT)\n\t\t}}\n\t}}\n\tlog.Println(\"done\", data)\n");
    let one = format!("package a\n\nimport \"log\"\n\nconst LIMIT = 3\n\nfunc SaveOne(dir string) {{\n\tstart(1)\n{}\tstart(9)\n}}\n\nfunc place(dir string) string {{\n\treturn dir + \"/x\"\n}}\n", part(20));
    let two = format!("package a\n\nimport \"log\"\n\nfunc SaveTwo(dir string) {{\n\tstart(2)\n\tstart(3)\n{}}}\n\nfunc target(n int) string {{\n\treturn \"y\"\n}}\n\nfunc start(n int) {{}}\n", part(20));
    let new = fixed(&[("a.go", &one), ("b.go", &two)]).unwrap();
    assert_eq!(new.values().map(|s| s.matches("log.Println(\"long\"").count()).sum::<usize>(), 1, "{new:?}");
    // Another package has its own.
    assert!(fixed(&[("a/a.go", &one), ("b/b.go", &two)]).is_err());
}

/// What deletes its file when it goes stays where the file is read.
#[test]
fn what_undoes_something_at_its_end_is_not_moved() {
    let source = |end: &str| format!("use std::path::PathBuf;\n\nstruct Kept {{ path: PathBuf }}\n\nimpl Kept {{\n    fn new(name: &str) -> Self {{\n        Kept {{ path: std::env::temp_dir().join(name) }}\n    }}\n}}\n\n{end}struct Store {{ path: PathBuf }}\n\nimpl Store {{\n    fn new(path: PathBuf) -> Self {{\n        Store {{ path }}\n    }}\n    fn read(&self) -> usize {{\n        self.path.components().count()\n    }}\n}}\n\nfn first() {{\n    let file = Kept::new(\"one\");\n    std::fs::write(&file.path, \"some text\").expect(\"written\");\n    std::fs::write(&file.path, \"other text\").expect(\"again\");\n    std::fs::copy(&file.path, \"kept\").expect(\"copied\");\n    std::fs::copy(\"kept\", &file.path).expect(\"back\");\n    std::fs::write(&file.path, \"last text\").expect(\"at last\");\n    let store = Store::new(file.path.clone());\n    assert_eq!(store.read(), 3);\n}}\n\nfn second() {{\n    let file = Kept::new(\"two\");\n    std::fs::write(&file.path, \"some text\").expect(\"written\");\n    std::fs::write(&file.path, \"other text\").expect(\"again\");\n    std::fs::copy(&file.path, \"kept\").expect(\"copied\");\n    std::fs::copy(\"kept\", &file.path).expect(\"back\");\n    std::fs::write(&file.path, \"last text\").expect(\"at last\");\n    let store = Store::new(file.path.clone());\n    println!(\"{{}}\", store.read());\n    println!(\"end\");\n}}\n");
    let drop = "impl Drop for Kept {\n    fn drop(&mut self) {\n        let _ = std::fs::remove_file(&self.path);\n    }\n}\n\n";
    let new = fixed(&[("a.rs", &source(""))]);
    assert!(new.is_ok(), "{new:?}");
    let why = fixed(&[("a.rs", &source(drop))]).unwrap_err();
    assert!(why.contains("`file` ends with its function"), "{why}");
}

/// A method belongs to one type: those of another do not have it.
#[test]
fn methods_of_two_types_share_a_function() {
    let part = |own: &str, list: &str| format!("\t{list} := make([]string, len({own}.Args))\n\tfor i, arg := range {own}.Args {{\n\t\tif arg != nil {{\n\t\t\t{list}[i] = arg.SQL()\n\t\t\tlog.Println(\"one more\", i)\n\t\t}}\n\t}}\n");
    let source = |list: &str| format!("package a\n\nimport \"log\"\n\ntype Expr interface {{ SQL() string }}\n\ntype Func struct {{\n\tName string\n\tArgs []Expr\n}}\n\ntype Side struct {{\n\tKey  string\n\tArgs []Expr\n}}\n\nfunc (f Func) SQL() string {{\n{}\treturn f.Name + join({list})\n}}\n\nfunc (s Side) Text() int {{\n\tlog.Println(s.Key)\n{}\treturn len({list}) + 1\n}}\n", part("f", list), part("s", list));
    let new = fixed(&[("a.go", &source("texts"))]);
    if let Ok(new) = &new {
        let new = &new["a.go"];
        assert!(!new.contains("f.make") && !new.contains("s.make") && new.contains("(f.Args)") && new.contains("(s.Args)"), "{new}");
    }
    // The name of what is read is taken.
    let why = fixed(&[("a.go", &source("args"))]).unwrap_err();
    assert!(why.contains("methods of two types"), "{why}");
    println!("{new:?}");
}

/// What the run leaves in a variable declared around its function is there at the next call.
#[test]
fn what_is_kept_between_two_calls_is_given_back() {
    let user = |n: u32| format!("import {{ on }} from './view.js';\n\nexport function go{n}(cy) {{\n  on({n}, () => {{\n    {}\n    let hidden = null;\n    const sync = () => {{\n      if (!cy.bounded) return;\n      const hide = cy.zoom() < 3;\n      if (hide === hidden) return;\n      hidden = hide;\n      cy.nodes('[isRoot = 0][count = 0]').toggleClass('label-hidden', hide);\n      cy.report('labels', hide);\n    }};\n    cy.on('zoom', sync);\n    {}\n  }});\n}}\n", ["first(cy);", "cy.reset(3, 4);"][n as usize - 1], ["sync();", "return () => cy.off(sync);"][n as usize - 1]);
    let new = fixed(&[("a.js", &user(1)), ("b.js", &user(2)), ("view.js", "export const on = (n, f) => f(n);\n")]);
    println!("{new:?}");
    for path in ["a.js", "b.js"] {
        assert!(new.as_ref().map_or(true, |new| new[path].contains("      hidden = ")), "{new:?}");
    }
}

/// A struct of Go is given as a copy: a field set there would be lost.
#[test]
fn a_struct_that_may_be_a_copy_is_not_changed_elsewhere() {
    let part = |n: u32| format!("func (m *Store) Get{n}(id string) (Made, error) {{\n\tf, ok := m.all[id]\n\tif !ok {{\n\t\treturn Made{{}}, none({n})\n\t}}\n\tfresh := make([]Part, 0, len(f.Parts))\n\tfor _, p := range f.Parts {{\n\t\tif now, ok := m.parts[p.ID]; ok {{\n\t\t\tfresh = append(fresh, now)\n\t\t}} else {{\n\t\t\tfresh = append(fresh, p)\n\t\t}}\n\t}}\n\tf.Parts = fresh\n\tlog.Println({n})\n\treturn f, nil\n}}\n\n");
    let why = fixed(&[("a.go", &format!("package a\n\nimport (\n\t\"log\"\n\n\t\"out/kit\"\n)\n\ntype Made = kit.Made\n\ntype Store struct {{\n\tall   kit.All\n\tparts map[string]Part\n}}\n\n{}{}", part(1), part(2).replace("log.Println(2)", "m.count++")))]).unwrap_err();
    assert!(why.contains("it changes `f`"), "{why}");
}

/// `return names, nil` stays at each place; a value is not given back as it came;
/// what ends a function with `return` leaves nothing to ask.
#[test]
fn what_is_given_back_is_what_was_made() {
    let part = |n: u32| format!("func List{n}(dir string) ([]string, error) {{\n\tout, err := run(dir, {n})\n\tif err != nil {{\n\t\treturn nil, err\n\t}}\n\tnames := []string{{}}\n\tfor _, line := range strings.Split(string(out), \"\\n\") {{\n\t\tn := strings.TrimSpace(line)\n\t\tif n != \"\" {{\n\t\t\tnames = append(names, n)\n\t\t}}\n\t}}\n\treturn names, nil\n}}\n\n");
    let new = fixed(&[("a.go", &format!("package a\n\nimport \"strings\"\n\nfunc run(dir string, n int) ([]byte, error) {{\n\treturn []byte(dir), nil\n}}\n\n{}{}", part(1), part(2).replace("err != nil", "err != nil && dir != \"\"")))]).unwrap();
    let new = &new["a.go"];
    assert!(new.matches(", nil\n").count() == 3 && !new.contains("([]string, error) {\n\tnames"), "{new}");

    let part = |n: u32| format!("function read{n}(text) {{\n  const re = /a{n}/g;\n  let match;\n  const found = [];\n  while ((match = re.exec(text)) !== null) {{\n    const at = match.index;\n    const inside = ranges.some((r) => at >= r.start && at < r.end && r.kind !== 'text' && r.open);\n    if (!inside) found.push(at + {n}, match[{n}]);\n  }}\n  return found;\n}}\n");
    let new = fixed(&[("a.js", &format!("const ranges = [];\n{}{}read1('a');\nread2('b');\n", part(1), part(2)))]);
    assert!(new.as_ref().map_or(true, |n| !n["a.js"].contains("[at, inside]")), "{new:?}");

    let part = |n: u32| format!("async function find{n}(id) {{\n  try {{\n    await ask{n}(id);\n  }} catch (e) {{\n    if (id !== last.id) return;\n    last.results = [];\n    last.busy = false;\n    last.asked = true;\n    last.error = 'none';\n    draw(last);\n  }}\n}}\n");
    let new = fixed(&[("a.js", &format!("import {{ ask1, ask2, draw, last }} from './b.js';\n{}{}find1(1);\nfind2(2);\n", part(1), part(2)))]).unwrap();
    let new = &new["a.js"];
    assert!(new.contains("if (id !== last.id) return;") && !new.contains("return false") && !new.contains("if (!"), "{new}");
}

/// `return` in a lambda of Kotlin leaves the function around it.
#[test]
fn a_return_in_a_lambda_leaves_the_function() {
    let part = |n: u32| format!("    fun find{n}(key: ByteArray): Made? {{\n        for (turn in 1..{n}) {{\n            val other = ByteArray(key.size)\n            System.arraycopy(key, 2, other, 0, key.size - 2)\n            System.arraycopy(key, 0, other, key.size - 2, 2)\n            check(key, other)?.let {{ return Made(it, true) }}\n            note({n})\n        }}\n        return null\n    }}\n\n");
    let new = fixed(&[("a.kt", &format!("class A {{\n{}{}    private fun check(a: ByteArray, b: ByteArray): String? = null\n}}\n", part(3), part(4).replace("note(4)", "note(4); note(5)")))]);
    assert!(new.as_ref().map_or(true, |n| n["a.kt"].matches("?.let { return").count() == 2), "{new:?}");
}

/// Two lists made one after the other are no function; one that was declared above is made and given.
#[test]
fn a_function_makes_one_thing() {
    let part = |n: u32| format!("func Go{n}(to []string) int {{\n\t{}\n\tif len(to) > {n} {{\n\t\toutcomes := []string{{\n\t\t\t\"one\",\n\t\t\t\"two\",\n\t\t\t\"three\",\n\t\t}}\n\t\tseen := map[string]bool{{\n\t\t\t\"four\": true,\n\t\t\t\"five\": len(to) > 3,\n\t\t\t\"six\":  false,\n\t\t}}\n\t\treturn use{n}(outcomes, seen)\n\t}}\n\treturn 0\n}}\n\n", ["log.Println(to)", "defer stop()", "to = to[1:]", "sort(to)", "for range to { stop() }", "if stopped { return 9 }", "go stop()"][n as usize - 1]);
    let why = fixed(&[("a.go", &format!("package a\n\nimport \"log\"\n\n{}", (1..8).map(part).collect::<String>()))]).unwrap_err();
    assert!(why.contains("nothing to do with each other"), "{why}");
    let part = |n: u32| format!("async function build{n}(ctx) {{\n  {}\n  if (!lock.mine) {{\n    {}\n    await new Promise(function (r) {{\n      setTimeout(r, 500);\n    }});\n    ctx.turns += 1;\n    ctx.report('waits', ctx.turns);\n    lock = take(ctx, 9);\n  }}\n  return lock.name + {n};\n}}\n", ["let lock = take(ctx, 1);", "for (const c of ctx.all) c.stop();\n  let lock = ctx.lock;"][n as usize - 1], ["note1(ctx);", "if (ctx.off) throw note2(ctx);"][n as usize - 1]);
    let new = fixed(&[("a.js", &format!("import {{ note1, note2, take }} from './b.js';\n{}{}build1({{}});\nbuild2({{}});\n", part(1), part(2)))]).unwrap();
    assert!(new["a.js"].contains("  return take(ctx, 9);\n"), "{new:?}");
}

/// A loop that is the same at each place goes with what it repeats.
#[test]
fn a_loop_goes_with_its_body() {
    let part = |n: u32| format!("function fill{n}(all) {{\n  note{n}(all);\n  names.clear();\n  others.clear();\n  for (let i = 0; i < all.length; i++) {{\n    names.add(all[i].name.trim());\n    others.add(all[i].other.trim());\n    names.sort();\n  }}\n  {}\n}}\n", ["draw(1, 2);", "if (all.open) close(all);"][n as usize - 1]);
    let new = fixed(&[("a.js", &format!("import {{ names, note1, note2, others }} from './b.js';\n{}{}fill1([]);\nfill2([]);\n", part(1), part(2)))]).unwrap();
    assert_eq!((new["a.js"].matches("for (let i").count(), new["a.js"].matches("names.clear()").count()), (1, 1), "{new:?}");
}

/// A file that says `Dict[…]` is not given a `dict[…]`.
#[test]
fn types_are_written_as_the_file_writes_them() {
    let part = |n: u32| format!("def go{n}(names: List[str]) -> int:\n    {}\n    made = {{\"kind\": \"a\", \"count\": 3}}\n    for name in names:\n        if name.strip():\n            made[name] = name.upper()\n    made[\"last\"] = names[-1]\n    print(made)\n    {}\n\n\n", ["names.sort()", "if len(names) > 9:\n        return 0"][n as usize - 1], ["return len(made)", "save(made)\n    return 4"][n as usize - 1]);
    let new = fixed(&[("a.py", &format!("from typing import Any, Dict, List\n\nBASE: Dict[str, Any] = {{}}\n\n\n{}{}", part(1), part(2)))]).unwrap();
    let new = &new["a.py"];
    assert!(!new.contains("dict[") && new.matches("Dict[").count() == 2, "{new}");
}

/// What the lines declare and what follows sets again must still be declared.
#[test]
fn what_is_set_again_later_keeps_its_declaration() {
    let part = |n: u32| format!("func Test{n}(t *testing.T) {{\n\ta := made({n})\n\tplan := BuildPlan(a, \"\", false, nil)\n\tblocks, err := BuildBlocks(plan)\n\tif err != nil {{\n\t\tt.Fatalf(\"BuildBlocks: %v\", err)\n\t}}\n\tgot, err := Render(plan, blocks)\n\tif err != nil {{\n\t\tt.Fatalf(\"Render: %v\", err)\n\t}}\n{}\tif len(got) < {n} {{\n\t\tt.Error(got)\n\t}}\n}}\n\n", ["", "\tgot = got[1:]\n", "\tplan = BuildPlan(a, \"x\", true, nil)\n\tblocks, err = BuildBlocks(plan)\n\tif err != nil {\n\t\tt.Fatal(err, blocks)\n\t}\n"][n as usize - 1]);
    let new = fixed(&[("a_test.go", &format!("package a\n\nimport \"testing\"\n\n{}{}{}", part(1), part(2), part(3)))]);
    let kept = |n: &BTreeMap<String, String>| n["a_test.go"].split("func Test3").nth(1).is_some_and(|f| f.contains("plan := BuildPlan"));
    assert!(new.as_ref().map_or(true, kept), "{new:?}");
}

/// Rust: what is lent cannot be taken apart, what is given may be changed, and
/// `"{} left"` is no value.
#[test]
fn rust_says_how_a_value_is_held() {
    let part = |n: u32| format!("fn read{n}(dir: &str) {{\n    note({n});\n    let made: Result<String, Failure> = open{n}(dir);\n    assert!(made.is_err());\n    let said = format!(\"{{}}!\", made.unwrap_err());\n    println!(\"{{}}\", said.len());\n    println!(\"{{}}\", said.trim());\n    assert!(said.contains(\"no file\"));\n    {}\n}}\n\n", ["close(1);", "if dir.is_empty() { close(2); }"][n as usize - 1]);
    let new = fixed(&[("src/lib.rs", &format!("{}{}", part(1), part(2)))]);
    assert!(new.as_ref().map_or(true, |n| !n["src/lib.rs"].contains("(&made")), "{new:?}");

    let part = |n: u32| format!("fn build{n}() -> usize {{\n    note({n});\n    let mut model = Model::new();\n    model.names.push(\"one\".to_string());\n    model.names.push(\"two\".to_string());\n    model.kinds.push(\"three\".to_string());\n    model.kinds.push(\"four\".to_string());\n    model.size = {n};\n    show(&model) + {}\n}}\n\n", if n == 1 { "3" } else { "model.names.len()" });
    let new = fixed(&[("src/lib.rs", &format!("pub struct Model {{ pub names: Vec<String>, pub kinds: Vec<String>, pub size: usize }}\n\nimpl Model {{\n    pub fn new() -> Model {{\n        Model {{ names: Vec::new(), kinds: Vec::new(), size: 0 }}\n    }}\n}}\n\nfn show(m: &Model) -> usize {{ m.size }}\n\n{}{}", part(1), part(2)))]);
    assert!(new.as_ref().map_or(true, |n| !n["src/lib.rs"].contains("let model =")), "{new:?}");

    let part = |n: u32, text: &str| format!("fn check{n}(dir: &str) {{\n    let out = run(dir, \"--all\");\n    assert!(out.status.success());\n    let said = String::from_utf8_lossy(&out.stdout);\n    let lines = said.lines().count();\n    assert!(lines > 3, \"{text}:\\n{{}}\", said);\n    assert!(said.contains(\"clean\"));\n}}\n\n");
    let why = fixed(&[("src/lib.rs", &format!("{}{}", part(1, "a line for one"), part(2, "two lines")))]).unwrap_err();
    assert!(why.contains("the text a macro is written with"), "{why}");
}

/// `const most = 200` meets an `int64` as it meets an `int`: given back it would be one of them.
#[test]
fn a_constant_of_go_keeps_its_place() {
    let part = |n: u32| format!("func Test{n}(t *testing.T) {{\n\tconst (\n\t\tfirst = {n}\n\t\tother = 4\n\t)\n\tnames := []string{{\"a\"}}\n\tuse(first, other)\n\tvar edges []edge\n\tconst most = 200\n\tfor i := 0; i < most; i++ {{\n\t\tnames = append(names, \"b\")\n\t\tedges = append(edges, edge{{i, i + 1}}, edge{{i + 1, i + 2}})\n\t}}\n\tsnap := build(names, edges)\n{}}}\n\n", ["\tif cost(snap) > most/2 {\n\t\tt.Fatal(snap)\n\t}\n", "\tif depth(snap) < 3 {\n\t\tt.Error(snap)\n\t}\n"][n as usize - 1]);
    let new = fixed(&[("a_test.go", &format!("package a\n\nimport \"testing\"\n\ntype edge struct{{ a, b int }}\n\nfunc build(names []string, edges []edge) int {{ return len(names) + len(edges) }}\n\n{}{}", part(1), part(2)))]);
    assert!(new.as_ref().map_or(true, |n| !n["a_test.go"].contains(", most")), "{new:?}");
    // Below `const ( … )` the function is indented once.
    let new = fixed(&[("a_test.go", &format!("package a\n\nimport \"testing\"\n\ntype edge struct{{ a, b int }}\n\nfunc build(names []string, edges []edge) int {{ return len(names) + len(edges) }}\n\n{}{}", part(1).replace("> most/2", "> 9"), part(2)))]).unwrap();
    assert!(new["a_test.go"].contains("\n\tvar edges []edge\n\tconst most = 200\n"), "{new:?}");
}

/// `beforeEach(() => { clock = 0; })` sets the `clock` of who calls it.
#[test]
fn what_is_set_later_is_not_set_elsewhere() {
    let part = |n: u32| format!("describe('part {n}', () => {{\n  let clock = {n};\n  const now = () => clock;\n\n  beforeEach(() => {{\n    fake.start('all', {{ now: true }});\n    fake.clear('all', {{ now: true }});\n    clock = 0;\n  }});\n  afterEach(() => {{\n    fake.stop('all');\n    fake.clear('all', {{ now: false }});\n  }});\n\n  it('goes {n}', () => {{\n    clock += {n};\n    check{n}(now());\n  }});\n}});\n");
    let why = fixed(&[("a.test.js", &format!("import {{ fake, check1, check2 }} from './b.js';\n{}{}", part(1), part(2)))]).unwrap_err();
    assert!(why.contains("keeps for later sets `clock`"), "{why}");
}

/// Python: the type of one place is not that of the other, `None` is no longer
/// there once the function asked, and a file loaded by its path finds no other.
#[test]
fn python_types_hold_at_each_place() {
    let part = |n: u32, given: &str, first: &str| format!("def go{n}(flags: {given}, seed: int) -> float:\n    {first}\n    made = random.Random(seed)\n    means = []\n    for _ in range(9):\n        means.append(sum(made.choice(flags) for _ in flags))\n    means.sort()\n    print(means[0], means[-1])\n    return {n}.5\n\n\n");
    let new = fixed(&[("a.py", &format!("import random\n\n\n{}{}", part(1, "list[bool]", "print(1)"), part(2, "list", "flags = [int(f) for f in flags]").replace("    return 2.5", "    return seed / 2")))]);
    assert!(new.as_ref().map_or(true, |n| n["a.py"].contains("flags: TYPE_flags")), "{new:?}");

    let part = |n: u32| format!("def show{n}(found: Match | None, parts: list[str]) -> int:\n    if not found:\n        return {n}\n    if found.kind == \"{n}\":\n        parts.append(\"kind\")\n        if found.changes:\n            text = \", \".join(found.changes)\n            parts.append(f\"   Changes: {{text}}\")\n            parts.append(found.name.strip())\n    return len(parts)\n\n\n");
    let new = fixed(&[("a.py", &format!("from b import Match\n\n\n{}{}", part(1), part(2).replace("return len", "parts.sort()\n    return 9 + len")))]).unwrap();
    assert!(new["a.py"].matches("Match | None").count() == 2 && new["a.py"].contains("found: Match,"), "{new:?}");

    let copy = "def harvest(text):\n    out = {}\n    for name, place in FOUND.findall(text):\n        out.setdefault(name, place.strip())\n    return out\n";
    let head = "import re\n\nFOUND = re.compile(\"(a)(b)\")\n\n\n";
    let files = [("tools/one.py", format!("{head}{copy}\n\nprint(1) if __name__ == \"__main__\" else None\n")), ("tools/two.py", format!("{head}{copy}\n\ndef other():\n    return harvest(\"a\")\n"))];
    let load = "import importlib.util\n\nfor name in [\"one\", \"two\"]:\n    spec = importlib.util.spec_from_file_location(name, f\"tools/{name}.py\")\n";
    let new = fixed(&[(files[0].0, &files[0].1), (files[1].0, &files[1].1), ("tests/test_all.py", load)]);
    assert!(new.as_ref().map_or(true, |n| !n.values().any(|s| s.contains("from one import") || s.contains("from two import"))), "{new:?}");
}

/// TypeScript: `t(key: Key)` takes no `string`.
#[test]
fn a_text_of_a_known_kind_keeps_its_type() {
    let part = |n: u32| format!("export function draw{n}(root: Box): Box {{\n  note({n});\n  const wrap = root.add({{ cls: 'field' }});\n  wrap.add({{ cls: 'label', text: t('plan.part{n}.title') }});\n  const area = wrap.add({{ cls: 'control' }}).make('textarea', {{ cls: 'area' }});\n  area.focus();\n  {}\n  return area;\n}}\n", ["root.last = area;", "if (root.off) area.hide();"][n as usize - 1]);
    let new = fixed(&[("i18n.ts", "export type Key = 'plan.part1.title' | 'plan.part2.title';\nexport function t(key: Key): string {\n  return key;\n}\n"), ("a.ts", &format!("import {{ t }} from './i18n';\nimport {{ note, Box }} from './b';\n{}{}", part(1), part(2)))]);
    assert!(new.as_ref().map_or(true, |n| !n["a.ts"].contains(": string)")), "{new:?}");
}

/// Rust: a `use` in its order, the last value given as it is, and no reference on one side only.
#[test]
fn what_rust_shares_reads_as_rust() {
    let copy = |n: &str, a: &str, end: &str| format!("pub fn {n}(a: {a}, b: &str) -> usize {{\n{end}    let mut sum = 0;\n    for (r, row) in a.iter().enumerate() {{\n        for (c, cell) in row.iter().enumerate() {{\n            sum += r * c + *cell;\n        }}\n    }}\n    sum += b.len();\n    sum\n}}\n");
    let files = |two: &str| [("Cargo.toml", "[package]\nname = \"x\"\n".to_owned()), ("src/lib.rs", "pub mod alpha;\npub mod one;\npub mod two;\npub mod zeta;\n".into()), ("src/alpha.rs", "pub fn a() {}\n".into()), ("src/zeta.rs", "pub fn z() {}\n".into()), ("src/one.rs", copy("one", "&Vec<Vec<usize>>", "    crate::alpha::a();\n")), ("src/two.rs", format!("use crate::alpha::a;\nuse crate::zeta::z;\nuse std::fmt::Debug;\n\n{two}"))];
    let new = fixed(&files(&copy("two", "&Vec<Vec<usize>>", "    a();\n    z();\n")).each_ref().map(|(p, s)| (*p, s.as_str()))).unwrap();
    assert!(new["src/two.rs"].starts_with("use crate::alpha::a;\nuse crate::one::") && !new["src/two.rs"].contains("let sum") && !new["src/two.rs"].contains("(a, b);"), "{new:?}");
}

/// What is around the lines was not read: they seem to be at the top of the file.
#[test]
fn a_file_read_in_part_is_left() {
    let part = |n: u32| format!("            $text{n} = 'one {n}';\n            if (! has($all, $text{n})) {{\n                $at = $m[0][1] + strlen($m[0][0]);\n                $all = put($all, $text{n} . \"\\n\", $at, 0);\n                note($at, $all);\n                keep($at);\n            }} else {{\n                other({n});\n            }}\n");
    let file = format!("<?php\n\nclass A extends Base\n{{\n    protected function put(): void\n    {{\n        $this->task('a', function () {{\n            $all = read();\n{}{}            $css = <<<'CSS'\n\n    /* \u{2500} Forge \u{2500}\n       o `:root` {{ */\n    --color: #5b21b6;\nCSS;\n            put($all . $css);\n        }});\n    }}\n}}\n", part(1), part(2));
    let new = fixed(&[("A.php", &file)]);
    assert!(new.as_ref().map_or(true, |n| !n["A.php"].contains("    {\n        function ")), "{new:?}");
}

/// What points into a variable of the lines cannot leave them; a closure has no name for its type;
/// two tables are of two types.
#[test]
fn what_has_no_type_or_no_owner_stays() {
    let part = |n: u32| format!("pub fn run{n}(args: &[String]) -> i32 {{\n    note({n});\n    let names: Vec<CString> = args.iter().filter_map(|a| CString::new(a.as_str()).ok()).collect();\n    let mut list: Vec<*mut c_char> = names.iter().map(|s| s.as_ptr() as *mut c_char).collect();\n    let main: Args = Args {{\n        count: list.len() as c_int,\n        values: list.as_mut_ptr(),\n    }};\n    {}\n}}\n\n", ["start(main)", "if args.is_empty() { 3 } else { other(main, 2) }"][n as usize - 1]);
    let new = fixed(&[("src/lib.rs", &format!("{}{}", part(1), part(2)))]);
    assert!(new.as_ref().is_err_and(|e| e.contains("points into")), "{new:?}");

    let part = |n: u32| format!("int fill{n}(struct request *r, int n)\n{{\n    note({n});\n    char name[64];\n    snprintf(name, sizeof name, \"part-%d\", n);\n    r->kind = 7;\n    r->size = strlen(name);\n    r->name = name;\n    r->flags |= 3;\n    return send{n}(r);\n}}\n\n");
    let new = fixed(&[("a.c", &format!("#include \"r.h\"\n\n{}{}", part(1), part(2)))]);
    assert!(new.as_ref().is_err_and(|e| e.contains("points into")), "{new:?}");

    let part = |n: u32| format!("int off{n}(Module &m) {{\n  note({n});\n  auto names = [&](long at, const char *text) {{\n    if (!m.has(at, 4))\n      return false;\n    const long name = m.at(at);\n    return name >= m.base && strcmp(m.text(name), text) == 0;\n  }};\n  return find{n}(m, names);\n}}\n\n");
    let new = fixed(&[("a.cpp", &format!("#include \"m.h\"\n\n{}{}", part(1), part(2)))]);
    assert!(new.as_ref().is_err_and(|e| e.contains("its type has no name")), "{new:?}");

    let part = |n: &str| format!("    public async Task<IActionResult> Delete{n}(int id, int item)\n    {{\n        var found = await _db.{n}s.FirstOrDefaultAsync(p => p.Id == item && p.OwnerId == id);\n        if (found == null) return NotFound();\n        await _files.DeleteAsync(found.Path);\n        _db.{n}s.Remove(found);\n        await _db.SaveChangesAsync();\n        return NoContent();\n    }}\n\n");
    let table = "public class Tables : DbContext\n{\n    public DbSet<Photo> Photos { get; set; }\n    public DbSet<Paper> Papers { get; set; }\n}\n";
    let new = fixed(&[("Tables.cs", table), ("Goats.cs", &format!("public class Goats\n{{\n    private readonly Tables _db;\n\n{}{}}}\n", part("Photo"), part("Paper")))]);
    assert!(new.as_ref().is_err_and(|e| e.contains("two types")), "{new:?}");
}

/// What a helper gives that is made from a reference to a variable of the
/// lines, or a pointer to an array of them, cannot be given: it ends with
/// the lines. A value of its own can.
#[test]
fn what_is_made_from_a_reference_to_a_local_stays() {
    let part = |n: u32| format!("pub fn run{n}(v: u64, kind: &str) -> String {{\n    let mut buf = [0_u8; 32];\n    let n = v + 1;\n    let n = n * 2;\n    let n = n + kind.len() as u64;\n    let n = n + 3;\n    let text = fmt_u64(n, &mut buf);\n    note(n, text.len());\n    {}\n}}\n\n", ["text.to_string()", "format!(\"{text}:{n}\")"][n as usize - 1]);
    let new = fixed(&[("src/lib.rs", &format!("{}{}", part(1), part(2)))]);
    assert!(new.as_ref().is_err_and(|e| e.contains("points into `buf`")), "{new:?}");

    let part = |n: u32| format!("pub fn own{n}(v: u64, kind: &str) -> String {{\n    let n: u64 = v + 1;\n    let n: u64 = n * 2;\n    let n: u64 = n + kind.len() as u64;\n    let n: u64 = n + 3;\n    let n: u64 = n * 5;\n    let label = kind.to_string();\n    let text = format!(\"{{label}}:{{n}}\");\n    note(n, text.len());\n    {}\n}}\n\n", ["text.to_string()", "format!(\"{text}:{n}\")"][n as usize - 1]);
    let new = fixed(&[("src/lib.rs", &format!("{}{}", part(1), part(2)))]);
    assert!(new.is_ok(), "{new:?}");

    let cpart = |n: u32| format!("char *fill{n}(struct request *r, int n)\n{{\n    note(n);\n    char buf[64];\n    snprintf(buf, sizeof buf, \"part-%d\", n);\n    r->kind = 7;\n    r->size = strlen(buf);\n    char *p = buf;\n    r->flags |= 3;\n    return send{n}(p);\n}}\n\n");
    let new = fixed(&[("a.c", &format!("#include \"r.h\"\n\n{}{}", cpart(1), cpart(2)))]);
    assert!(new.as_ref().is_err_and(|e| e.contains("points into `buf`")), "{new:?}");
}

/// What the lines change and what follows reads must come back, every name:
/// in C that is three values, which no helper there gives. A block that
/// changes one, and reads it after, may give that one.
#[test]
fn what_a_block_changes_in_c_must_come_back() {
    let copy = |name: &str, before: &str, after: &str| format!("void *{name}(void *dst, const void *src, size_t n) {{\n    uint8_t *d = (uint8_t *)dst;\n    const uint8_t *s = (const uint8_t *)src;\n{before}    if ((((uintptr_t)d | (uintptr_t)s) & 3u) == 0u) {{\n        uint32_t *dw = (uint32_t *)d;\n        const uint32_t *sw = (const uint32_t *)s;\n        for (size_t words = n >> 2; words != 0; --words) *dw++ = *sw++;\n        d = (uint8_t *)dw;\n        s = (const uint8_t *)sw;\n        n &= 3u;\n    }}\n{after}}}\n\n");
    let source = format!("#include <stddef.h>\n#include <stdint.h>\n\n{}{}", copy("copy_fwd", "    note_fwd(d);\n", "    while (n-- != 0) *d++ = *s++;\n    return dst;\n"), copy("copy_bwd", "    note_bwd(d);\n", "    for (size_t i = n; i != 0; --i) d[i - 1] = s[i - 1];\n    return dst;\n"));
    let new = fixed(&[("src/mem.c", &source)]);
    assert!(new.as_ref().is_err_and(|e| e.contains("it gives 3 values")), "{new:?}");

    // `void *MACRO(copy)(…)`: the name is `copy`, its parameters the second pair.
    let macroed = source.replace("void *copy_fwd", "#define COPY(name) name\nvoid *COPY(copy_fwd)").replace("void *copy_bwd", "void *COPY(copy_bwd)");
    let new = fixed(&[("src/mem.c", &macroed)]);
    assert!(new.as_ref().is_err_and(|e| e.contains("it gives 3 values")), "{new:?}");

    let block = |v: &str| format!("    for (size_t i = 0; i < n; i++) {{\n        d[i] = s[i] + (uint8_t){v};\n        total += d[i];\n        total += i;\n        total += i * 2;\n        note(total);\n        note(total + 1);\n        note(total + 2);\n    }}\n    total += n;\n");
    let faces = |name: &str, v: &str, before: &str, after: &str| format!("void *{name}(void *dst, const void *src, size_t n) {{\n    uint8_t *d = (uint8_t *)dst;\n    const uint8_t *s = (const uint8_t *)src;\n    size_t total = 0;\n{before}{part}{after}    return dst;\n}}\n\n", part = block(v));
    let plain = format!("#include <stddef.h>\n#include <stdint.h>\n\n{}{}", faces("copy_a", "1", "    start_a(d);\n", "    done_a(total);\n"), faces("copy_b", "2", "    start_b(d, s);\n", "    done_b(total, n);\n"));
    let new = fixed(&[("src/mem.c", &plain)]);
    assert!(new.is_ok(), "{new:?}");
    let macroed = plain.replace("void *copy_a", "void *COPY(copy_a)").replace("void *copy_b", "void *COPY(copy_b)").replace("#include <stdint.h>\n", "#include <stdint.h>\n#define COPY(name) name\n");
    let new = fixed(&[("src/mem.c", &macroed)]).unwrap();
    let text = &new["src/mem.c"];
    let helper = text.lines().find(|l| l.starts_with("static ") && !l.contains("COPY")).unwrap_or_else(|| panic!("{text}"));
    assert!(helper.contains("size_t n") && helper.contains("uint8_t *d") && text.matches("COPY(copy_a)").count() == 1 && text.matches("COPY(copy_b)").count() == 1, "{text}");
}

/// Rust: a number that the lines set again is given as `mut`; a pointer to a function kept by C is one a function.
#[test]
fn what_is_set_again_is_said() {
    let part = |n: u32| format!("pub fn step{n}(rate: f64, decay{n}: f64, start: f64) -> f64 {{\n    let mut result: f64 = {};\n    if decay{n} > 0.0 && result != 0.0 {{\n        let penalty = rate * decay{n};\n        if penalty >= result.abs() {{\n            result = 0.0;\n        }} else {{\n            result -= penalty * result.signum();\n        }}\n    }}\n    {}\n}}\n\n", ["start", "pick(start, 2)"][n as usize - 1], ["result", "result + 1.0"][n as usize - 1]);
    let new = fixed(&[("src/lib.rs", &format!("{}{}", part(1), part(2)))]).unwrap();
    assert!(new["src/lib.rs"].contains("mut result: f64"), "{new:?}");

    let part = |n: u32| format!("void send{n}(long a, long b) {{\n    note({n});\n    static void (*open)(long, long);\n    if (!open) {{\n        module *m = first();\n        while (m && strcmp(m->name, \"main\")) m = m->next;\n        open = (void (*)(long, long))(m->base + 16);\n    }}\n    open(a, b);\n    {}\n}}\n\n", ["done(a);", "if (b) close(a, b);"][n as usize - 1]);
    let new = fixed(&[("a.c", &format!("#include \"m.h\"\n\n{}{}", part(1), part(2)))]);
    assert!(new.as_ref().is_err_and(|e| e.contains("its own `static`")), "{new:?}");
}

/// Rust: what a file says of itself, `//!` and `#![…]`, comes before its first `use`.
#[test]
fn the_first_use_of_a_file_comes_below_its_head() {
    let copy = "/// What Java gives.\nfn java_hash(text: &str) -> i32 {\n    let mut sum = 0i32;\n    for unit in text.encode_utf16() {\n        sum = sum.wrapping_mul(31).wrapping_add(unit as i32);\n    }\n    sum\n}\n";
    let other = |n: &str| format!("\npub fn {n}(a: &str) -> i32 {{\n    java_hash(a) + 1\n}}\n");
    for head in ["//! One.\n//!\n//! Two.\n\n", "// Of nobody.\n\n#![allow(dead_code)]\n\n", "// Of nobody.\n\n"] {
        let new = fixed(&[("Cargo.toml", "[package]\nname = \"x\"\n"), ("src/lib.rs", "pub mod one;\npub mod two;\n"), ("src/one.rs", &format!("{head}{copy}{}", other("one"))), ("src/two.rs", &format!("{head}{copy}{}", other("two")))]).unwrap();
        let taker = new.values().find(|s| s.contains("\nuse crate::")).unwrap_or_else(|| panic!("{new:?}"));
        assert!(taker.starts_with(&format!("{head}use crate::")), "{taker}");
    }
}

/// Half of a pair, only checks, a comment about one place: right, and sent back.
#[test]
fn what_a_reader_sends_back_is_not_shown() {
    let held = |files: &[(&str, &str)], why: &str| {
        let all = doubts(files);
        assert!(all.iter().any(|d| d.contains(why)) && !all.iter().any(|d| d.starts_with("none")), "{why}: {all:?}");
    };
    let part = |n: u32| format!("    static void Write{n}(Writer writer, string[] all, string tenant)\n    {{\n        Note({n});\n        writer.WriteStartArray();\n        {}\n        writer.WriteNumber(all.Length);\n        if (tenant is null)\n        {{\n            writer.WriteNull();\n        }}\n        else\n        {{\n            writer.WriteString(tenant);\n        }}\n        writer.WriteBool(true);\n        writer.WriteEndArray();\n        {}\n    }}\n\n", ["writer.First(1);", "foreach (var a in all) { writer.WriteText(a, tenant); }"][n as usize - 1], ["Done(all);", "if (all.Length > 3) { Close(all); }"][n as usize - 1]);
    held(&[("A.cs", &format!("class A\n{{\n{}{}}}\n", part(1), part(2)))], "ends what `writer.WriteStartArray` starts");

    let part = |n: u32| format!("inline double over{n}(const double* vals, int n) {{\n    assert(vals != nullptr || n == 0);\n    assert(n >= 0);\n    assert(n < 4096);\n    assert(vals != other);\n    return sum{n}(vals, n) + {n};\n}}\n\n");
    held(&[("a.h", &format!("#pragma once\n{}{}{}{}", part(1), part(2), part(3), part(4)))], "only checks");

    let part = |n: u32| format!("func parse{n}(t *tokenizer) (*Stmt, error) {{\n\tnote({n})\n\tt.skip()\n\tif t.peek().kind == word && t.peek().val == \"then\" {{\n\t\tt.next()\n\t}}\n\tt.mark(3)\n\tbody := parseList(t, end) // stops at \"{}\"\n\t{}\n}}\n\n", ["done", "fi"][n as usize - 1], ["return body, nil", "if body == nil {\n\t\treturn nil, bad\n\t}\n\treturn body.last(), nil"][n as usize - 1]);
    held(&[("a.go", &format!("package a\n\n{}{}", part(1), part(2)))], "is about one of the places");
}

/// A hook lists what it reads; what reads nothing of the component stands beside it.
#[test]
fn a_component_keeps_its_hooks() {
    let memo = |n: &str, more: &str| format!("  const {n} = useMemo(() => {{\n    let items = alerts.filter(a => a.kind === '{n}');\n    if (!shown) items = items.filter(a => !a.done);\n    if (level) items = items.filter(a => a.level.toLowerCase() === level);\n    if (search) items = items.filter(a => a.{more}.includes(search));\n    return items;\n  }}, [alerts, shown, level, search]);\n");
    let page = format!("import {{ useMemo, useState }} from 'react';\n\nexport function Page({{ alerts }}) {{\n  const [shown, setShown] = useState(false);\n  const [level, setLevel] = useState('');\n  const [search, setSearch] = useState('');\n{}{}  return draw(users, signs, setShown, setLevel, setSearch);\n}}\n", memo("users", "name"), memo("signs", "title"));
    let all = doubts(&[("page.js", &page)]);
    assert!(all.iter().any(|d| d.contains("a hook lists what it reads")) && !all.iter().any(|d| d.starts_with("none")), "{all:?}");

    let part = |n: &str, more: &str| format!("  const {n} = async (next) => {{\n    const params = new URLSearchParams();\n    if (next.status !== 'all') {{\n      params.set('status', next.status);\n    }}\n    if (next.search) {{\n      params.set('search', next.search);\n    }}\n    {more}\n  }};\n");
    let page = format!("export function Page(all) {{\n{}{}  return [load, query, all];\n}}\n", part("load", "await get(params, all);"), part("query", "return params.toString() + all.length;"));
    let new = fixed(&[("page.js", &page)]).unwrap();
    assert!(new["page.js"].starts_with("function "), "{new:?}");
}

/// `const query = "…"`: the compiler must know it, a parameter cannot give it.
#[test]
fn a_constant_takes_no_parameter() {
    let part = |n: u32| format!("func Check{n}(t *Case, snap *View) {{\n\tnote({n})\n\tconst query = \"MATCH {n}\"\n\tif err := expect(t, snap, query, 3); err != nil {{\n\t\tt.Fatalf(\"query %q: err = %v\", query, err)\n\t}}\n\tif err := expect(t, snap, query, 4); err != nil {{\n\t\tt.Fatalf(\"again %q: err = %v\", query, err)\n\t}}\n\t{}\n}}\n\n", ["t.Done()", "if snap != nil {\n\t\tt.Close(snap)\n\t}"][n as usize - 1]);
    let new = fixed(&[("a.go", &format!("package a\n\n{}{}", part(1), part(2)))]);
    assert!(new.as_ref().map_or(true, |n| n["a.go"].matches("const query = \"MATCH").count() == 2), "{new:?}");
}

/// Go: a function written in a method is not what the helper is called on.
#[test]
fn a_helper_of_go_has_the_object_of_the_method() {
    let part = |n: &str| format!("func (s *Scan) Run{n}(all []string, id string) {{\n\tfor _, a := range all {{\n\t\tgo func(u string) {{\n\t\t\tlog{n}(u)\n\t\t\tif s.told != nil {{\n\t\t\t\ts.told(\"found\", map[string]any{{\n\t\t\t\t\t\"target\": id, \"url\": u, \"kind\": \"{n}\",\n\t\t\t\t}})\n\t\t\t\ts.count(u, id)\n\t\t\t\ts.last(u, id)\n\t\t\t}}\n\t\t}}(a)\n\t}}\n}}\n\n");
    let new = fixed(&[("a.go", &format!("package a\n\ntype Scan struct {{\n\ttold func(string, map[string]any)\n}}\n\n{}{}", part("Cors"), part("Cache")))]).unwrap();
    assert!(new["a.go"].matches("func (s *Scan) ").count() == 3 && !new["a.go"].contains("func (u"), "{new:?}");
}

/// `_` in a type is guessed inside of a function only; what nobody reads there is not named.
#[test]
fn a_type_is_written_in_full() {
    let part = |n: u32| format!("fn run{n}(dir: &str) -> usize {{\n    note({n});\n    let made: Case<_, _> = Case::new(dir, 1, 2);\n    made.add(\"one\", dir);\n    made.add(\"two\", dir);\n    made.add(\"three\", dir);\n    made.add(\"four\", dir);\n    {}\n}}\n\n", ["made.size()", "if dir.is_empty() { made.last() } else { 3 }"][n as usize - 1]);
    let new = fixed(&[("src/lib.rs", &format!("{}{}", part(1), part(2)))]);
    assert!(new.as_ref().map_or(true, |n| !n["src/lib.rs"].contains("-> Case<_")), "{new:?}");

    let part = |n: u32| format!("fn run{n}(all: &[u32]) -> u32 {{\n    note({n});\n    let mut most: u32 = 0;\n    let mut sum: u32 = 0;\n    for a in all.iter() {{\n        most = most.max(*a);\n        sum += *a;\n        if sum > 1000 {{ sum -= 1000; }}\n        if most > 90 {{ most = 90; }}\n    }}\n    {}\n}}\n\n", ["sum + most", "if sum > 3 { sum } else { 7 }"][n as usize - 1]);
    let new = fixed(&[("src/lib.rs", &format!("{}{}", part(1), part(2)))]).unwrap();
    assert!(new["src/lib.rs"].contains("let (_most, sum)") || new["src/lib.rs"].contains("let (sum, _most)"), "{new:?}");

    // `_` would delete the folder at once.
    let part = |n: u32| format!("fn run{n}() -> u32 {{\n    note({n});\n    let folder: TempDir = tempdir();\n    let store: Store = Store::open(folder.path(), 3, true);\n    store.add(\"one\", 1, false);\n    store.add(\"two\", 2, false);\n    store.add(\"three\", 3, false);\n    store.save(\"four\", 4, false);\n    {}\n}}\n\n", ["store.count()", "look(folder.path()) + store.last()"][n as usize - 1]);
    let new = fixed(&[("src/lib.rs", &format!("{}{}", part(1), part(2)))]);
    assert!(new.as_ref().is_ok_and(|n| n["src/lib.rs"].contains("_folder")), "{new:?}");

    let part = |n: u32| format!("def go{n}(names: list[str]) -> int:\n    note({n})\n    score = {{}}\n    {}\n    score[\"first\"] = {{\n        \"one\": names[0],\n        \"two\": names[1],\n        \"three\": names[2],\n        \"four\": names[3],\n        \"five\": names[4],\n    }}\n    {}\n\n\n", ["log(1)", "if not names:\n        return 3"][n as usize - 1], ["return len(score)", "return use(score)"][n as usize - 1]);
    let new = fixed(&[("a.py", &format!("{}{}", part(1), part(2)))]);
    assert!(new.is_err_and(|e| e.contains("only what is put there says its type")));
    let bare = format!("def size(name: str) -> int:\n    return len(name)\n\n\n{}{}", part(1), part(2)).replace("names: list[str]) -> int", "names)");
    assert!(fixed(&[("a.py", &bare)]).is_err_and(|e| e.contains("only what is put there says its type")));
}

/// A test that reads the text of a file, a page that lists its scripts, a method
/// called on a made-up object: nothing in the code says so.
#[test]
fn what_other_files_count_on_is_kept() {
    let copy = "function median(values) {\n  const s = [...values].sort((a, b) => a - b);\n  const m = s.length >> 1;\n  return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2;\n}\n";
    let (one, two) = (format!("export {copy}"), format!("{copy}\nexport const middle = (all) => median(all.map((a) => a.x));\n"));
    let test = "import { middle } from '../js/rest-point.js';\nconst text = readFileSync(new URL('js/rest-point.js', root), 'utf8');\nassert.doesNotMatch(text, /^import/m);\n";
    assert!(fixed(&[("js/measure.js", &one), ("js/rest-point.js", &two)]).is_ok());
    let why = fixed(&[("js/measure.js", &one), ("js/rest-point.js", &two), ("test/rest.test.js", test)]).unwrap_err();
    assert!(why.contains("reads the text of js/rest-point.js"), "{why}");
    let by = |test: &str| fixed(&[("js/measure.js", &one), ("js/rest-point.js", &two), ("test/rest.test.js", test)]).is_err();
    assert!(by("const page = join(root, 'js/rest-point.js');\nassert.match(readFileSync(page, 'utf8'), /m/);\n"));
    assert!(by("function source(name) {\n  return readFileSync(join(root, name), 'utf8');\n}\nassert.match(source('js/rest-point.js'), /m/);\n"));
    assert!(!by("const page = join(root, 'js/rest-point.js');\nspawnSync('node', [page]);\nassert.match(readFileSync(log, 'utf8'), /m/);\n"));

    let part = |n: u32| format!("  open{n}(name) {{\n    this.log.push({n});\n    const all = this.store.all().filter((p) => p.name.trim() !== '');\n    const active = this.store.active() ?? all.find((p) => p.name === name);\n    this.log.push(all.length, active);\n    this.last = {{ all, active }};\n    {}\n  }}\n", ["return active;", "if (active) this.draw(active);"][n as usize - 1]);
    let source = format!("export class Panel {{\n{}{}}}\n", part(1), part(2));
    assert!(fixed(&[("a.js", &source)]).is_ok());
    let why = fixed(&[("a.js", &source), ("test/a.test.js", "import { Panel } from '../a.js';\nPanel.prototype.open1.call({ log: [], store });\n")]).unwrap_err();
    assert!(why.contains("calls `open1` on an object of its own"), "{why}");

    let part = |n: u32| format!("async def go{n}(*a, **k):\n    return httpx.Response(\n        50{n},\n        text=\"<html>50{n}</html>\",\n        request=httpx.Request(\"POST\", \"https://a.b/c\"),\n        headers={{\"kind\": \"text\"}},\n    )\n\n\n");
    let new = fixed(&[("a.py", &format!("import httpx\n\n\n{}{}", part(1), part(2)))]).unwrap();
    assert!(!new["a.py"].contains("await ") && new["a.py"].matches("async def").count() == 2, "{new:?}");
}

/// `let Some(a) = b else { … }`: what follows sees `a`.
#[test]
fn what_a_let_else_binds_is_seen() {
    let part = |n: u32| format!("fn check{n}(source: &str) {{\n    let all = read{n}(source);\n    let Shape::Match {{ arms, .. }} = &all.shape else {{\n        panic!(\"no match\");\n    }};\n    note({n});\n    let Case::Made {{ name, args }} = &arms[0].case else {{\n        panic!(\"no case, got {{:?}}\", arms[0].case);\n    }};\n    assert_eq!(name.as_str(), \"Some\");\n    assert_eq!(name.len(), 4);\n    {}\n}}\n\n", ["assert_eq!(args.len(), 1);", "if args.is_empty() { note(9); }"][n as usize - 1]);
    let new = fixed(&[("src/lib.rs", &format!("{}{}", part(1), part(2)))]);
    let whole = |s: &String| s.split("fn ").skip(1).all(|f| ["arms", "args"].iter().all(|w| !f.contains(w) || f.contains(&format!("{w}:")) || f.contains(&format!("{w} }} =")) || f.contains(&format!("{w}, ..")) || f.contains(&format!("let {w} ="))));
    assert!(new.as_ref().map_or(true, |n| whole(&n["src/lib.rs"])), "{new:?}");
}

/// A promise that a function which waits gives back is waited for.
#[test]
fn a_promise_is_not_given_by_what_waits() {
    let part = |n: u32| format!("async function go{n}() {{\n  note({n});\n  thread(20);\n  hold('all', {{ now: true }});\n  hold('more', {{ now: true }});\n  const done = run('eml');\n  await until(() => held.size === 4);\n  {}\n  const result = await done;\n  {}\n}}\n", ["finish(1);", "if (held.off) finish(2, 3);"][n as usize - 1], ["return result.size;", "if (result.off) throw result;"][n as usize - 1]);
    let why = fixed(&[("a.js", &format!("import {{ note, thread, hold, run, until, held, finish }} from './b.js';\n{}{}go1();\ngo2();\n", part(1), part(2)))]).unwrap_err();
    assert!(why.contains("`done` may be a promise"), "{why}");
    let part = |n: u32| format!("async function go{n}() {{\n  note({n});\n  const {{ result, cancel }} = start('eml');\n  thread(20);\n  hold('all', {{ now: true }});\n  hold('more', {{ now: true }});\n  await until(() => held.size === 4);\n  cancel();\n  {}\n  return (await result).size;\n}}\n", ["finish(1);", "if (held.off) finish(2, 3);"][n as usize - 1]);
    let new = fixed(&[("a.js", &format!("import {{ note, thread, hold, start, until, held, finish }} from './b.js';\n{}{}go1();\ngo2();\n", part(1), part(2)))]);
    assert!(new.as_ref().map_or(true, |n| !n["a.js"].contains("return result;")), "{new:?}");
}

/// `with open(a) as f` sets `f`, as an assignment does.
#[test]
fn what_a_with_opens_is_not_asked_for() {
    let part = |n: u32| format!("def go{n}(version, name):\n    out = make{n}(version)\n{}    digest = summed(read(out))\n    with open(out + \".sum\", \"w\") as f:\n        f.write(digest + base(out))\n    note(\"made\", out, digest[:16])\n    event(result=\"ok\", path=out, version=version)\n    {}\n\n\n", ["    with open(name) as f:\n        note(f.read())\n", ""][n as usize - 1], ["return 1", "print(3)"][n as usize - 1]);
    let new = &fixed(&[("a.py", &format!("from b import make1, make2, summed, read, base, note, event\n\n\n{}{}", part(1), part(2)))]).unwrap()["a.py"];
    assert!(!new.contains("f)") && !new.contains("f,"), "{new}");
}

/// What a macro of C declares, an array of arrays, a type written in a macro.
#[test]
fn what_only_the_macros_of_c_say() {
    let part = |n: u32| format!("int run{n}(const int *in, int size, int shift)\n{{\n    VARDECL(int, energy);\n    other{n}(size);\n    ALLOC(energy, size);\n    int total = 0;\n    for (int i = 0; i < size; i++) {{\n        energy[i] = in[i] * 2 + shift;\n        total += energy[i];\n    }}\n    note(total, size);\n    keep(energy, size, total);\n    {}\n}}\n\n", ["return 0;", "return size + 3;"][n as usize - 1]);
    let why = fixed(&[("a.c", &format!("#include \"a.h\"\n\n{}{}", part(1), part(2)))]).unwrap_err();
    assert!(why.contains("`energy` is declared by a macro"), "{why}");

    let part = |n: u32| format!("CJSON_PUBLIC(cJSON *) cJSON_Add{n}(cJSON *list, const char *name)\n{{\n    other{n}(name);\n    cJSON *item = cJSON_New();\n    if (item != NULL) {{\n        item->type = 4;\n        item->name = copy(name);\n        item->next = list->first;\n        list->first = item;\n        list->count += 1;\n    }}\n    return item;\n}}\n\n");
    let new = &fixed(&[("a.c", &format!("#include \"a.h\"\n\n{}{}", part(1), part(2)))]).unwrap()["a.c"];
    assert!(new.contains("static cJSON *") && !new.contains("static CJSON"), "{new}");

    let part = |n: u32| format!("int start{n}(int count)\n{{\n    int pipes[8][2];\n    int total = {n};\n    other{n}(pipes);\n    for (int i = 0; i < count; i++) {{\n        if (pipe(pipes[i]) != 0) {{\n            perror(\"pipe\");\n            exit(1);\n        }}\n        close(pipes[i][0]);\n        note(i, pipes[i][1]);\n        total += pipes[i][1];\n    }}\n    note(total, count);\n    {}\n}}\n\n", ["return total;", "return total + again(pipes);"][n as usize - 1]);
    let why = fixed(&[("a.c", &format!("#include \"a.h\"\n\n{}{}", part(1), part(2)))]).unwrap_err();
    assert!(why.contains("`pipes` is an array of arrays"), "{why}");
}

/// Two things in one, a loop variable read after its loop, a list a closure fills.
#[test]
fn what_no_single_name_would_say() {
    let held = |files: &[(&str, &str)], why: &str| {
        let all = doubts(files);
        assert!(all.iter().any(|d| d.contains(why)), "{all:?}");
    };
    held(&[("a.js", "import { other1, paint, mark, picked } from './b.js';\nexport function draw1(node, event) {\n  const time = node.querySelector('[data-slot=\"time1\"]');\n  paint(node, event);\n  if (event.moved) node.dataset.id = event.id;\n  if (event.late) node.dataset.late = event.end;\n  node.dataset.kind = event.kind;\n  mark(node, 'picked', event.id === picked);\n  if (time) time.textContent = event.start;\n}\nexport function draw2(node, event) {\n  other1(node, 4);\n  const time = node.querySelector('[data-slot=\"time2\"]');\n  paint(node, event);\n  if (event.moved) node.dataset.id = event.id;\n  if (event.late) node.dataset.late = event.end;\n  node.dataset.kind = event.kind;\n  mark(node, 'picked', event.id === picked);\n  return time;\n}\n")], "nothing after its first line has to do with `time`");
    held(&[("a.py", "from b import note, log\n\n\ndef go1(entry, row):\n    note(1)\n    for argv in entry[\"clone\"]:\n        log(\"clone %s\" % \" \".join(str(a) for a in argv))\n    for row in entry[\"override\"]:\n        log(\"nuget %s -> [%s]\" % (row[\"package\"], row[\"version\"]))\n    return row\n\n\ndef go2(entry, row):\n    note(2)\n    for argv in entry[\"clone\"]:\n        log(\"clone %s\" % \" \".join(str(a) for a in argv))\n    for row in entry[\"override\"]:\n        log(\"nuget %s -> [%s]\" % (row[\"package\"], row[\"version\"]))\n    print(row)\n\n\n")], "a loop leaves at its last turn");

    let new = fixed(&[("main.rs", "fn one(all: &[u8]) -> Vec<u8> {\n    let mut data: Vec<u8> = Vec::new();\n    let mut bits: usize = 0;\n    let mut push = |bit: u8| {\n        if bits % 8 == 0 {\n            data.push(0);\n        }\n        let at = bits / 8;\n        let shift = 7 - (bits & 7);\n        data[at] |= (bit & 1) << shift;\n        bits += 1;\n    };\n    for b in all {\n        push(*b);\n    }\n    println!(\"one {bits}\");\n    data\n}\n\nfn two(all: &[u8], more: usize) -> usize {\n    let mut data: Vec<u8> = Vec::new();\n    let mut bits: usize = 0;\n    let mut push = |bit: u8| {\n        if bits % 8 == 0 {\n            data.push(0);\n        }\n        let at = bits / 8;\n        let shift = 7 - (bits & 7);\n        data[at] |= (bit & 1) << shift;\n        bits += 1;\n    };\n    for b in all.iter().rev() {\n        push(*b >> 1);\n    }\n    println!(\"two {data:?} {more}\");\n    data.len() + more\n}\n\nfn main() {\n    let all = [1u8, 2, 3, 0, 1, 1, 1, 0, 1, 3];\n    println!(\"{:?} {}\", one(&all), two(&all, 4));\n}\n")]);
    assert!(new.as_ref().map_or(true, |n| n["main.rs"].contains("data: &mut Vec<u8>)") && n["main.rs"].contains("mut bits: usize")), "{new:?}");

    held(&[("a.cpp", "#include \"a.h\"\n\nvoid draw1(int car, int i)\n{\n    other1(car);\n    bool own = false;\n    if (car < count()) {\n        own = true;\n        copy(text, record(car));\n    } else {\n        copy(text, named(car));\n    }\n    drawn(1, text, width() * 92 / 640, i * 52 / 480, 9);\n    line(text, 4);\n    finish(own);\n}\n\nvoid draw2(int car, int i)\n{\n    bool own = false;\n    other2(car);\n    if (car < count()) {\n        own = true;\n        copy(text, record(car));\n    } else {\n        copy(text, named(car));\n    }\n    drawn(1, text, width() * 92 / 640, i * 52 / 480, 9);\n    line(text, 4);\n    if (own) finish(4);\n}\n\n")], "only to give it back");
}

/// `resp, err := do(req)`, then `return resp, err`: Go gives both at once.
#[test]
fn two_values_of_go_are_given_at_once() {
    let part = |n: u32| format!("func (c *Client) get{n}(req *http.Request, name string) error {{\n\tnote({n})\n\tc.auth(req)\n\treq.Header.Set(\"Accept\", \"application/json\")\n\treq.Header.Set(\"Agent\", name)\n\tresp, err := c.HTTP.Do(req)\n\tif err != nil {{\n\t\treturn fail({n}, err)\n\t}}\n\treturn read{n}(resp)\n}}\n\n");
    let new = fixed(&[("a.go", &format!("package a\n\nimport \"net/http\"\n\ntype Client struct {{\n\tHTTP *http.Client\n}}\n\n{}{}", part(1), part(2)))]);
    let said = new.as_ref().map_or_else(String::clone, |n| n["a.go"].clone());
    assert!(!said.contains("return resp, err"), "{said}");
}

/// `char text[32]; … return text;` gives the address of what is gone.
#[test]
fn an_array_of_c_is_not_given_back() {
    let part = |n: u32| format!("int show{n}(int size, int i)\n{{\n    other{n}(size);\n    char text[32];\n    if (size > 16)\n        snprintf(text, sizeof(text), \"%.4s...%s\", names[i], names[i] + size - 4);\n    else\n        snprintf(text, sizeof(text), \"****\");\n    note(size, i);\n    {}\n}}\n\n", ["return written(text);", "if (i) print(text);\n    return 0;"][n as usize - 1]);
    let why = fixed(&[("a.c", &format!("#include \"a.h\"\nextern char *names[];\n\n{}{}", part(1), part(2)))]).unwrap_err();
    assert!(why.contains("`text` is an array"), "{why}");
}

/// PHP writes `return f();`, not `$x = f(); return $x;`.
#[test]
fn what_php_sets_last_is_given_at_once() {
    let part = |n: u32| format!("function go{n}($id)\n{{\n    note({n});\n    $all = rows($id, 'open');\n    ksort($all, SORT_STRING);\n    $first = head($all, 3, 'name');\n    {}\n}}\n\n", ["return $first;", "if ($first) { show($first); }"][n as usize - 1]);
    let new = fixed(&[("a.php", &format!("<?php\n\n{}{}", part(1), part(2)))]);
    assert!(new.as_ref().map_or(true, |n| n["a.php"].contains("return head(")), "{new:?}");
}

/// `for (i = 0; …)` sets `i`; `gc_var2(res, tmp);` declares two variables.
#[test]
fn what_a_loop_starts_and_a_quiet_macro_declares() {
    let new = &fixed(&[("a.c", "#include \"a.h\"\n\nstatic int stop(void *g)\n{\n\tint i;\n\n\tmark(g);\n\twritel(3, g + 0x18);\n\tfor (i = 0; i < 1000 && readl(g + 4); i++)\n\t\tudelay(1);\n\twritel(0, g + 0x18);\n\twritel(1, g + 0x1c);\n\twritel(7, g + 0x20);\n\twritel(8, g + 0x24);\n\treset(g, 4);\n\tmark(g);\n\treturn i;\n}\n\nstatic int start(void *g)\n{\n\tint i;\n\n\twritel(3, g + 0x18);\n\tfor (i = 0; i < 1000 && readl(g + 4); i++)\n\t\tudelay(1);\n\twritel(0, g + 0x18);\n\twritel(1, g + 0x1c);\n\twritel(7, g + 0x20);\n\twritel(8, g + 0x24);\n\treset(g, 4);\n\tmark(g);\n\tif (i == 1000)\n\t\treturn -5;\n\treturn 0;\n}\n")]).unwrap()["a.c"];
    assert!(!new.contains("(void *g, int i)") && new.matches("int i;").count() == 2 && new.contains("static int stop(void *g)\n{\n\tmark(g);\n\treturn "), "{new}");
    let why = fixed(&[("a.c", "#include \"a.h\"\n\nsexp walk(sexp ctx, int size)\n{\n  int i;\n  sexp_gc_var2(res, tmp);\n  sexp_gc_preserve2(ctx, res, tmp);\n  for (i = size; i > 0; i--) {\n    tmp = sexp_cons(ctx, sexp_make_fixnum(i), sexp_make_fixnum(total(i)));\n    res = sexp_cons(ctx, tmp, res);\n    note(ctx, i);\n    note(ctx, size);\n    if (i % 7 == 3) {\n      note(res, 3);\n      flush(ctx);\n    }\n    ready(ctx, i, size);\n  }\n  return res;\n}\n\nsexp turn(sexp ctx, int size)\n{\n  int i;\n  sexp_gc_var2(res, tmp);\n  sexp_gc_preserve2(ctx, res, tmp);\n  other(ctx);\n  for (i = 0; i < size; i++) {\n    tmp = sexp_cons(ctx, sexp_make_fixnum(i), sexp_make_fixnum(total(i)));\n    res = sexp_cons(ctx, tmp, res);\n    note(ctx, i);\n    note(ctx, size);\n    if (i % 7 == 3) {\n      note(res, 3);\n      flush(ctx);\n    }\n    ready(ctx, i, size);\n  }\n  return res;\n}\n")]).unwrap_err();
    assert!(why.contains("is declared by a macro"), "{why}");
}

/// Two functions of one expression in two files: each would only call a third.
#[test]
fn one_of_two_same_functions_is_enough() {
    let all = doubts(&[("Cargo.toml", "[package]\nname = \"g\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"), ("src/lib.rs", "mod app;\nmod table;\nmod styles;\nmod bars;\n"), ("src/app.rs", "use crate::bars::{Bar, Side};\nuse crate::styles;\n\npub fn run() -> u32 {\n    crate::table::draw(scrollbar(true)) + 1\n}\n\nfn scrollbar(active: bool) -> Bar {\n    Bar::new(Side::Right)\n        .begin_symbol(Some(\"a\"))\n        .end_symbol(Some(\"b\"))\n        .thumb_symbol(\"c\")\n        .track_symbol(Some(\"d\"))\n        .style(styles::bar(active))\n}\n"), ("src/table.rs", "use crate::bars::{Bar, Side};\nuse crate::styles;\n\npub fn draw(bar: Bar) -> u32 {\n    bar.size() + scrollbar(false).size()\n}\n\npub(crate) fn scrollbar(active: bool) -> Bar {\n    Bar::new(Side::Right)\n        .begin_symbol(Some(\"a\"))\n        .end_symbol(Some(\"b\"))\n        .thumb_symbol(\"c\")\n        .track_symbol(Some(\"d\"))\n        .style(styles::bar(active))\n}\n"), ("src/styles.rs", "pub fn bar(active: bool) -> u32 {\n    active as u32\n}\n"), ("src/bars.rs", "pub struct Bar(u32);\npub enum Side {\n    Right,\n}\n")]);
    assert!(!all.iter().any(|d| d.starts_with("none") && d.contains("get_scrollbar")), "{all:?}");
}

/// `fun day(s) = …`, `(s) => …`: the head stays, and what is given is the call.
#[test]
fn a_function_made_of_one_value_keeps_its_head() {
    let new = &fixed(&[("D.kt", "package a\n\nfun parse(s: String?): Long? = s?.toLongOrNull()\n\nfun asDay(s: String?): String? = parse(s)?.let {\n    java.time.format.DateTimeFormatter.ofPattern(\"d MMM\").format(java.time.Instant.ofEpochMilli(it).atZone(java.time.ZoneId.systemDefault()))\n}\n\nfun asMonth(s: String?): String? = parse(s)?.let {\n    java.time.format.DateTimeFormatter.ofPattern(\"MMM yy\").format(java.time.Instant.ofEpochMilli(it).atZone(java.time.ZoneId.systemDefault()))\n}\n\nfun asHour(s: String?): String? = parse(s)?.let {\n    java.time.format.DateTimeFormatter.ofPattern(\"HH:mm\").format(java.time.Instant.ofEpochMilli(it).atZone(java.time.ZoneId.systemDefault()))\n}\n")]).unwrap()["D.kt"];
    assert!(new.contains("return parse(s)?.let {") && new.matches("fun as").count() == 3 && new.matches("return").count() == 1, "{new}");
    let one = |d: &str| new.lines().any(|l| l.starts_with("fun as") && l.contains("? = ") && l.ends_with(&format!("(s, \"{d}\")")));
    assert!(one("d MMM") && one("MMM yy") && one("HH:mm"), "{new}");
    let new = &fixed(&[("a.js", "export const asDay = (s) => parse(s)\n  .map((v) => v.trim())\n  .filter((v) => v.length > 0)\n  .map((v) => v.replace('d MMM', ''))\n  .join(' ');\n\nexport const asMonth = (s) => parse(s)\n  .map((v) => v.trim())\n  .filter((v) => v.length > 0)\n  .map((v) => v.replace('MMM yy', ''))\n  .join(' ');\n\nexport const asHour = (s) => parse(s)\n  .map((v) => v.trim())\n  .filter((v) => v.length > 0)\n  .map((v) => v.replace('HH:mm', ''))\n  .join(' ');\n")]).unwrap()["a.js"];
    assert!(new.contains("  return parse(s)") && new.contains(".join(' ');\n}") && new.contains("export const asMonth = (s) => ") && new.matches("return").count() == 1 && new.contains("(s, 'HH:mm');\n"), "{new}");
    let new = fixed(&[("a.php", "<?php\n\n$asDay = fn(array $s): string => implode(' ', array_filter(\n    array_map(fn($v) => trim($v . 'd MMM'), $s),\n    fn($v) => $v !== '' && strlen($v) > 3,\n));\n\n$asMonth = fn(array $s): string => implode(' ', array_filter(\n    array_map(fn($v) => trim($v . 'MMM yy'), $s),\n    fn($v) => $v !== '' && strlen($v) > 3,\n));\n\n$asHour = fn(array $s): string => implode(' ', array_filter(\n    array_map(fn($v) => trim($v . 'HH:mm'), $s),\n    fn($v) => $v !== '' && strlen($v) > 3,\n));\n")]);
    assert!(new.as_ref().map_or(true, |n| n["a.php"].contains("$asDay = fn(array $s): string => ") && n["a.php"].matches("return").count() == 1), "{new:?}");
}

/// Steps of two files: sci proves them the same, and who reads the project says where they go.
#[test]
fn where_steps_of_two_files_go_is_asked() {
    let part = |n: u32, last: &str| format!("import {{ rows, head, show }} from './c.js';\nexport function go{n}(id) {{\n  const all = rows(id, 'open');\n  all.sort((a, b) => a.at - b.at);\n  const first = head(all, 3, 'name');\n  show(first, id);\n  show(all, id);\n  for (const one of all) {{\n    if (one.at > first.at) show(one, id);\n    else show(first, one.at);\n  }}\n  document.title = `${{id}} (${{all.length}})`;\n  document.body.dataset.first = first.name;\n  {last}\n}}\n");
    let (a, b) = (part(1, "return first.at;"), part(2, "if (id > 4) show(first, 0);\n  return 4;"));
    let files = [("a.js", a.as_str()), ("b.js", b.as_str()),
        ("c.js", "export const rows = (id, kind) => load(id, kind);\nexport const head = (all, n, by) => all[n][by];\nexport function show(a, b) {\n  console.log(a, b);\n}\n"),
        ("d.js", "import { go1 } from './a.js';\nexport const two = (n) => go1(n) * 2;\n"),
        ("main.js", "export const kept = 4;\nstart(kept);\n"),
        ("list.js", "export const size = (all) => all.length;\n"),
        ("a.test.js", "import { size } from './list.js';\nexport const right = () => size([1]) === 1;\n")];
    let (open, new) = placed(&files, &["openRows in list.js", "openRows in ./c.js", "openRows in b.js", "openRows in open/rows.js", "openRows", "openRows in d.js", "openRows in main.js", "openRows in a.test.js", "openRows in ../rows.js", "openRows in rows.py", "openRows in a.js // Shows what is open."]);
    assert!(!open.named && open.homes.len() > 1 && open.homes.iter().any(|h| h == "<name>.js"), "{open:?}");
    let held = |i: usize, path: &str| {
        let new = new[i].as_ref().unwrap_or_else(|why| panic!("{i}: {why}"));
        let holds = |p: &str| new.get(p).is_some_and(|s| s.contains("function openRows("));
        assert!(holds(path) && new.iter().filter(|(_, s)| s.contains("all.sort(")).count() == 1 && new["a.js"].contains("openRows(id)") && new["b.js"].contains("openRows(id)"), "{i}: {new:?}");
    };
    held(0, "list.js");
    held(1, "c.js");
    held(2, "b.js");
    held(3, "open/rows.js");
    // A new file has the name of what it holds.
    held(4, "openRows.js");
    held(10, "a.js");
    assert!(new[10].as_ref().unwrap()["a.js"].contains("Shows what is open."));
    for (i, why) in [(5, "would import each other"), (6, "does something when another file loads it"), (7, "is a file of tests"), (8, "cannot be a new file"), (9, "cannot be a new file")] {
        assert!(new[i].as_ref().is_err_and(|w| w.contains(why)), "{i}: {:?}", new[i]);
    }
}

/// The lines are the same and what they do is not: the names of the file that they read are told with their values.
#[test]
fn values_of_the_files_are_among_what_differs() {
    let dir = tempfile::tempdir().unwrap();
    let file = |tries: u32, name: &str| format!("import time\n\nRETRIES = {tries}\nPAUSE = 1\n\n\ndef {name}(store, key, owner):\n    for turn in range(RETRIES):\n        entry = store.get(key)\n        if entry is None:\n            store[key] = owner\n            return True\n        if entry == owner:\n            return True\n        time.sleep(PAUSE)\n    return False\n");
    std::fs::write(dir.path().join("a.py"), file(3, "take_slot")).unwrap();
    std::fs::write(dir.path().join("b.py"), file(9, "take_seat")).unwrap();
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let families = engine.copies(&state, &engine.functions(&state), true);
    let family = families.iter().find(|f| f.places[0].name == "take_slot").unwrap();
    let told = sci_fix::Project::new(&engine, &state).brief(family).unwrap().differs;
    assert_eq!(told, ["1: `RETRIES = 3` 2: `RETRIES = 9`", "1: `def take_slot(store, key, owner):` 2: `def take_seat(store, key, owner):`"]);
}

/// A long line that is quoted is cut at the end of a word, with `…` inside
/// the quotes; one that fits is quoted whole, with no mark.
#[test]
fn a_long_line_quoted_is_cut_at_a_word_with_a_mark() {
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, which: &str| format!("def {name}(status):\n    if status:\n        raise ValueError(\"{which} attempt failed because the status was not zero at all today\")\n    return status\n");
    std::fs::write(dir.path().join("a.py"), file("first_choice", "first")).unwrap();
    std::fs::write(dir.path().join("b.py"), file("second_choice", "second")).unwrap();
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let families = engine.copies(&state, &engine.functions(&state), true);
    let family = families.iter().find(|f| f.places[0].name == "first_choice").unwrap();
    let told = sci_fix::Project::new(&engine, &state).brief(family).unwrap().differs;
    assert!(told.iter().any(|d| d.contains("`raise ValueError(\"first attempt failed because the status was not zero at all…`")), "{told:?}");
    assert!(told.iter().any(|d| d.contains("`def first_choice(status):`") && !d.contains('…')), "{told:?}");
}

/// Scripts beside each other, in a folder that is no package: a new file does as well as one of them, when it is named.
#[test]
fn scripts_may_share_a_new_file() {
    let part = |name: &str, last: &str| format!("LOG = []\n\n\ndef {name}(path, fallback):\n    try:\n        with open(path) as f:\n            text = f.read()\n    except FileNotFoundError:\n        LOG.append(('missing', path))\n        return fallback\n    lines = []\n    for number, line in enumerate(text.splitlines()):\n        line = line.split('#')[0].rstrip()\n        if not line:\n            LOG.append(('skipped', number))\n            continue\n        lines.append(line)\n    if len(lines) > 1000:\n        LOG.append(('long', len(lines)))\n        lines = lines[:1000]\n    return '\\n'.join(lines)\n\n\n{last}\n");
    let (a, b) = (part("read_config", "def size(path):\n    return len(read_config(path, ''))"), "import json\nimport requests\n\n".to_owned() + &part("read_profile", "def profile(path):\n    return json.loads(requests.get(read_profile(path, '{}')))"));
    let (open, new) = placed(&[("py/a.py", a.as_str()), ("py/b.py", b.as_str())], &["read_lines(log as sink) in py/common.py", "read_lines(log as sink) in lib/common.py", "read_lines(log as sink) in py/requests.py"]);
    assert!(open.homes.iter().all(|h| h == "py/a.py" || h == "py/b.py"), "{open:?}");
    let done = new[0].as_ref().unwrap();
    assert!(done["py/common.py"].starts_with("def read_lines(") && done["py/a.py"].contains("from common import read_lines") && done["py/b.py"].contains("from common import read_lines"), "{done:?}");
    assert!(new[1].as_ref().is_err_and(|w| w.contains("a new file in lib cannot be imported by all of them")), "{:?}", new[1]);
    assert!(new[2].as_ref().is_err_and(|w| w.contains("`requests` is already another module")), "{:?}", new[2]);
}

/// The same function in two files that have nothing in common yet: its name is known, not its file.
#[test]
fn where_a_function_of_two_files_goes_is_asked() {
    let one = "import json\n\n\ndef read_rows(path, limit):\n    out = []\n    with open(path) as lines:\n        for line in lines:\n            if len(out) < limit and line.strip():\n                out.append(json.loads(line))\n    if not out:\n        raise ValueError(path)\n    return out\n\n\n";
    let files = [("pack/__init__.py", ""), ("pack/bills/__init__.py", ""), ("pack/mails/__init__.py", ""),
        ("pack/bills/send.py", &*format!("{one}def send(path):\n    return [r[\"to\"] for r in read_rows(path, 40)]\n")),
        ("pack/mails/sort.py", &*format!("{one}def sort(path):\n    return sorted(read_rows(path, 9), key=str)\n")),
        ("pack/store.py", "def keep(row):\n    return dict(row)\n")];
    let (open, new) = placed(&files, &["read_rows in pack/store.py", "read_rows in pack/bills/send.py", "read_rows in pack/rows.py", "load_rows in pack/store.py", "read_rows in pack/json.txt"]);
    assert!(open.named && open.name == "read_rows", "{open:?}");
    for (i, path) in [(0, "pack/store.py"), (1, "pack/bills/send.py"), (2, "pack/rows.py")] {
        let new = new[i].as_ref().unwrap_or_else(|why| panic!("{i}: {why}"));
        assert!(new[path].contains("def read_rows(") && new.values().filter(|s| s.contains("def read_rows(")).count() == 1 && new["pack/mails/sort.py"].contains("import read_rows"), "{i}: {new:?}");
    }
    assert!(new[3].is_err() && new[4].is_err(), "{new:?}");
}

/// Folders that are no package have no new file for it: one that is there may do, for who chooses.
#[test]
fn a_file_that_is_there_may_do_when_no_new_one_can() {
    let part = |n: u32, last: &str| format!("import json\n\n\ndef load{n}(path):\n    print({n}, path)\n    rows = []\n    with open(path) as lines:\n        for line in lines:\n            row = json.loads(line)\n            if row[\"kind\"] == \"gone\":\n                rows = [r for r in rows if r[\"id\"] != row[\"id\"]]\n            else:\n                rows.append(row)\n    rows.sort(key=lambda r: (r[\"kind\"], -r[\"id\"]))\n    {last}\n");
    let files = [("tools/one.py", part(1, "return rows")), ("tools/two.py", part(2, "return len(rows)")), ("tools/three.py", "from one import load1\nimport two\n\n\ndef both(path):\n    return load1(path), two.load2(path)\n".to_owned())];
    let files: Vec<(&str, &str)> = files.iter().map(|f| (f.0, f.1.as_str())).collect();
    let (open, new) = placed(&files, &["read_rows in tools/one.py", "read_rows in tools/two.py"]);
    println!("{open:?}");
    for (new, path, other) in [(&new[0], "tools/one.py", "tools/two.py"), (&new[1], "tools/two.py", "tools/one.py")] {
        let new = new.as_ref().unwrap_or_else(|why| panic!("{why}"));
        assert!(new[path].contains("def read_rows(") && new[other].contains("import read_rows") && new[other].contains("read_rows(path"), "{new:?}");
    }
}

/// A program finds the packages beside it, not those beside another program; and a file that others
/// load by its bare name does not find the package it is in.
#[test]
fn a_program_takes_from_a_package_it_finds() {
    let one = "import hashlib\nimport sys\n\n\ndef sha_of(path):\n    h = hashlib.sha256()\n    with open(path, 'rb') as fh:\n        while True:\n            chunk = fh.read(65536)\n            if not chunk:\n                break\n            h.update(chunk)\n    return h.hexdigest()\n\n\n";
    let program = |n: u32| format!("#!/usr/bin/env python3\n{one}if __name__ == '__main__':\n    print({n}, sha_of(sys.argv[1]))\n");
    let held = |other: &str, more: &[(&str, &str)]| {
        let (a, b) = (program(1), program(2));
        let mut files = vec![("bin/ai/lib/__init__.py", ""), ("bin/ai/lib/size.py", "def size(path):\n    return len(path)\n"), ("bin/ai/go", a.as_str()), (other, b.as_str())];
        files.extend(more);
        doubts(&files)
    };
    assert!(held("bin/ai/run", &[]).iter().any(|d| d.contains("from lib.sha_of import sha_of")), "{:?}", held("bin/ai/run", &[]));
    let apart = held("bin/safe/run", &[]);
    assert!(!apart.is_empty() && apart.iter().all(|d| !d.contains("from lib.")), "{apart:?}");
    let bare = held("bin/ai/lib/sums.py", &[("bin/other.py", "import sys\nsys.path.insert(0, 'bin/ai/lib')\nimport sums\nprint(sums.sha_of('a'))\n")]);
    assert!(!bare.is_empty() && bare.iter().all(|d| !d.contains("+from lib.")), "{bare:?}");
}

/// `sys.path.append(…)`: what is found only from there on is imported after it.
#[test]
fn an_import_comes_after_the_path_it_needs() {
    let part = |n: u32, more: &str| format!("import sys\nfrom pathlib import Path\n\nimport torch\n\nsys.path.append(str(Path(__file__).resolve().parents[1]))\n{more}\n\ndef draw{n}(rows):\n    shown = plot(rows, {n})\n    return tidy_rows(shown), torch.size(rows)\n\n\ndef tidy_rows(rows):\n    out = []\n    for row in rows:\n        if row.late or row.gone:\n            continue\n        name = row.name.strip().lower()\n        out.append((name, row.at, row.size * 2))\n    out.sort(key=lambda r: (r[1], r[0]))\n    return out\n");
    let shared = "def plot(rows, n):\n    return rows[n:]\n\n\ndef save(rows):\n    return list(rows)\n";
    for more in ["from _plots import plot  # noqa: E402\n", "from _plots import (plot,  # noqa: E402\n                    save)\nprint(save([]))\n", "import _plots\nplot = _plots.plot\n"] {
        let (a, b) = (part(1, more), part(2, more));
        let files = [("examples/_plots.py", shared), ("examples/one/a.py", a.as_str()), ("examples/two/b.py", b.as_str())];
        let said = doubts(&files);
        for diff in said.iter().filter(|d| d.starts_with("none")) {
            println!("{diff}");
        }
        let new = fixed(&files);
        let Ok(new) = new else { continue };
        for path in ["examples/one/a.py", "examples/two/b.py"] {
            let new = &new[path];
            assert!(!new.contains("def tidy_rows") && new.find("sys.path") < new.find("tidy_rows"), "{new}");
        }
    }
    let files = [("examples/_plots.py", shared), ("examples/one/a.py", &*part(1, "from _plots import (plot,  # noqa: E402\n                    save)\nprint(save([]))\n")), ("examples/two/b.py", &*part(2, "from _plots import plot  # noqa: E402\n"))];
    let all = doubts(&files).join("\n");
    assert!(all.contains("from _plots import (tidy_rows, plot,  # noqa: E402"), "{all}");
}

/// A script and its notebook say the same: to change one alone would part them.
#[test]
fn a_script_that_is_a_notebook_stays() {
    let part = |n: u32| format!("def draw{n}(rows, out):\n    note({n})\n    out.clear()\n    for row in rows:\n        if row.late or row.gone:\n            continue\n        name = row.name.strip().lower()\n        out.append((name, row.at, row.size * 2))\n    out.sort(key=lambda r: (r[1], r[0]))\n    show({n})\n\n\n");
    let file = format!("from b import note, show\n\n\n{}{}", part(1), part(2));
    assert!(fixed(&[("plot.py", &file)]).is_ok());
    assert!(fixed(&[("plot.py", &file), ("plot.ipynb", "{\"cells\": []}\n")]).unwrap_err().contains("the notebook beside plot.py"));
}

/// What `sci fix` gives for a file, or why it gives nothing: a fault of these is not one that a compiler of this machine would see.
fn first(path: &str, source: &str) -> String {
    fixed(&[(path, source)]).map_or_else(|why| format!("no: {why}"), |new| new[path].clone())
}

#[test]
fn a_default_is_what_the_language_lets_it_be() {
    let world = |last: &str, queued: &str, end: &str| format!("using System.Collections.Generic;\n\npublic class World\n{{\n    private readonly object _sync = new();\n    private readonly List<Sound> _last = new();\n    private readonly List<Sound> _queued = new();\n    private const int Few = 3;\n    private const int Many = 90;\n\n    public void TakeLastSounds(int zone, List<Sound> into)\n    {{\n        into.Clear();\n        lock (_sync)\n        {{\n            foreach (var request in {last})\n            {{\n                if (request.Zone == zone) into.Add(request);\n            }}\n            _queued.Clear();\n        }}{end}\n    }}\n\n    public void TakeSounds(int zone, List<Sound> into)\n    {{\n        into.Clear();\n        lock (_sync)\n        {{\n            foreach (var request in {queued})\n            {{\n                if (request.Zone == zone) into.Add(request);\n            }}\n            _queued.Clear();\n        }}{end}\n    }}\n}}\n");
    let new = first("World.cs", &world("_last", "_queued", ""));
    assert!(!new.contains("= _last)") && !new.contains("= _queued)"), "{new}");
    let python = |below: &str, above: &str| format!("{above}def take_last_sounds(zone, into):\n    into.open(zone)\n    for request in LAST:\n        if request.zone == zone:\n            into.add(request)\n            into.count += 1\n    into.close(zone)\n\n\ndef take_sounds(zone, into):\n    into.open(zone)\n    for request in QUEUED:\n        if request.zone == zone:\n            into.add(request)\n            into.count += 1\n    into.close(zone)\n{below}");
    for source in [python("\n\nLAST = ('a', 'b')\nQUEUED = ('c', 'd')\n", ""), python("\n\ndef reset():\n    global LAST, QUEUED\n    LAST = []\n    QUEUED = []\n", "LAST = []\nQUEUED = []\n\n\n")] {
        let new = first("world.py", &source);
        assert!(!new.contains("=LAST)") && !new.contains("=QUEUED)"), "{new}");
    }
}

#[test]
fn what_is_written_in_a_variable_of_somebody_else_comes_back() {
    // `Count` and `part` are not known: nothing can be executed.
    let draw = |name: &str, list: &str, head: &str, end: &str| format!("    private void Draw{name}(Scene scene, {head})\n    {{\n        foreach (var part in {list}.Parts(scene))\n        {{\n            if (part.Hidden(\"{name}\")) continue;\n            _commands.SetVertices(0, part.Vertices);\n            _commands.SetIndices(part.Indices, Format.Short);\n            _commands.DrawIndexed(part.Count, 1, part.Start, 0, 0);\n            {end}\n        }}\n    }}\n\n");
    let class = |head: &str, end: &str| format!("public class Renderer\n{{\n    private Commands _commands;\n    private Store _a, _b, _c;\n\n{}{}{}}}\n", draw("Doors", "_a", head, end), draw("Seats", "_b", head, end), draw("Walls", "_c", head, end));
    for (head, end) in [("ref int draws", "Count(ref draws);"), ("ref int draws, ref int visible", "draws++;\n            visible++;"), ("ref Totals totals", "totals.Add(1);"), ("out int draws", "draws = part.Count;")] {
        let new = first("Renderer.cs", &class(head, end));
        assert!(new.starts_with("no: "), "{head}: {new}");
    }
    let cpp = |name: &str| format!("void draw_{name}(Commands *commands, Store *store, int &draws) {{\n    for (int i = 0; i < store->{name}_count; i++) {{\n        Part *part = part_of(store, i, \"{name}\");\n        if (part_hidden(part, \"{name}\")) continue;\n        set_vertices(commands, 0, part->vertices);\n        set_indices(commands, part->indices, 2);\n        draw_indexed(commands, part->count, 1, part->start, 0, 0);\n        count_draw(draws);\n    }}\n}}\n\n");
    let new = first("renderer.cpp", &format!("#include \"store.h\"\n\n{}{}{}", cpp("doors"), cpp("seats"), cpp("walls")));
    assert!(new.starts_with("no: ") || new.contains("int &draws, Part") || new.contains("int &draws)"), "{new}");
    let php = |name: &str| format!("    private function draw{name}(Scene $scene): void\n    {{\n        static $draws = 0;\n        foreach ($scene->list{name}() as $part) {{\n            if ($part->hidden('{name}')) {{\n                continue;\n            }}\n            $this->commands->setVertices(0, $part->vertices);\n            $this->commands->setIndices($part->indices, 'short');\n            $this->commands->drawIndexed($part->count, 1, $part->start, 0, 0);\n            $draws++;\n        }}\n    }}\n\n");
    let new = first("Renderer.php", &format!("<?php\n\nclass Renderer\n{{\n    private Commands $commands;\n\n{}{}{}}}\n", php("Doors"), php("Seats"), php("Walls")));
    assert!(new.starts_with("no: "), "{new}");
}

#[test]
fn a_macro_that_may_leave_stays() {
    let of = |last: &str| {
        let one = |name: &str, first: &str, end: u8, tail: &str| format!("pub fn {name}(report: Report, name: &str) -> Result<usize> {{\n    {first}\n    if name.len() > {end} {{\n        let messages = report.issues.iter().map(|i| i.trim().to_string()).collect::<Vec<_>>().join(\"; \");\n        let shown = messages.trim().to_uppercase();\n        eprintln!(\"{{shown}}\");\n        {last}\n    }}\n    {tail}\n}}\n\n");
        first("src/lib.rs", &format!("pub struct Report {{\n    pub issues: Vec<String>,\n}}\n\n{}{}", one("login", "println!(\"login {}\", name);", 4, "Ok(3)"), one("preflight", "retry(name);", 9, "count(name, &report)")))
    };
    for last in ["bail!(\"check failed: {shown}\");", "ensure!(shown.is_empty(), \"{shown}\");", "give_up!(shown);", "return Err(shown.into());", "send(&shown)?;"] {
        let new = of(last);
        assert!(new.starts_with("no: "), "{last}: {new}");
    }
    let new = of("log::warn!(\"{shown}\");");
    assert!(new.contains("(report: &Report"), "{new}");
}

#[test]
fn one_value_is_of_one_type() {
    let source = "public record Mismatch(string Path, string Media, string Summary);\npublic record Picture(string Path, string Media, string Title);\npublic record Wire(string Name, Mismatch Difference);\n\npublic static class Shown\n{\n    public static List<string> Cell(Wire wire)\n    {\n        var entries = new List<string>();\n        entries.Add(wire.Name);\n        if (wire.Difference is { } d)\n        {\n            var parts = new List<string> { d.Summary };\n            if (d.Path is not null)\n            {\n                parts.Add(\"path \" + d.Path);\n            }\n\n            if (d.Media is not null)\n            {\n                parts.Add(\"media \" + d.Media);\n            }\n\n            entries.Add(string.Join(\",\", parts));\n        }\n\n        return entries;\n    }\n\n    public static List<string> Planned(Picture image)\n    {\n        var entries = new List<string> { \"picture\" };\n        if (image.Path is not null)\n        {\n            entries.Add(\"path \" + image.Path);\n        }\n\n        if (image.Media is not null)\n        {\n            entries.Add(\"media \" + image.Media);\n        }\n\n        if (image.Title is not null)\n        {\n            entries.Add(image.Title);\n        }\n\n        return entries;\n    }\n}\n";
    let new = first("Shown.cs", source);
    assert!(new.starts_with("no: ") && new.contains("two types"), "{new}");

    let list = |ty: &str| format!("package shop\n\ntype Plan struct {{\n\tid      int\n\treasons []string\n}}\n\ntype Result struct {{\n\tname    string\n\treasons {ty}\n}}\n\nfunc (o Plan) Reasons() int {{\n\tif len(o.reasons) == 0 {{\n\t\treturn -1\n\t}}\n\ttotal := 0\n\tfor _, one := range o.reasons {{\n\t\ttotal += len(one)\n\t}}\n\treturn total\n}}\n\nfunc (r Result) Reasons() int {{\n\tif len(r.reasons) == 0 {{\n\t\treturn -1\n\t}}\n\ttotal := 0\n\tfor _, one := range r.reasons {{\n\t\ttotal += len(one)\n\t}}\n\treturn total\n}}\n");
    let new = first("a.go", &list("[]string"));
    assert!(new.contains("(reasons []string) int"), "{new}");
    let new = first("a.go", &list("[][]byte"));
    assert!(new.starts_with("no: "), "{new}");
    // And what is given is not believed against what the code says.
    let (_, given) = chosen(&[("a.go", &list("[]string"))], "countReasons(reasons as words: string)");
    assert!(given.as_ref().is_err_and(|w| w.contains("is a `[]string` in the code, not a `string`")), "{given:?}");
}

#[test]
fn a_function_that_only_calls_another_removes_lines() {
    let a = "package core\n\n// tagsValue projects a tag list; nil projects as the empty list.\nfunc tagsValue(tags []string) Value {\n\tout := make([]Value, len(tags))\n\tfor i, t := range tags {\n\t\tout[i] = StrValue(t)\n\t}\n\treturn ListOf(out)\n}\n";
    let b = "package core\n\nfunc tableRows(table Table) Value {\n\trow := func(cells []string) Value {\n\t\tvs := make([]Value, len(cells))\n\t\tfor i, c := range cells {\n\t\t\tvs[i] = StrValue(c)\n\t\t}\n\t\treturn ListOf(vs)\n\t}\n\trows := []Value{row(table.Header.Cells)}\n\tfor _, r := range table.Rows {\n\t\trows = append(rows, row(r.Cells))\n\t}\n\treturn ListOf(rows)\n}\n";
    let new = fixed(&[("a.go", a), ("b.go", b)]);
    assert!(new.as_ref().map_or(true, |n| !n["a.go"].contains("return getTags(")), "{new:?}");
}

#[test]
fn a_module_built_for_some_is_not_taken_from_by_all() {
    let new = fixed(&[("Cargo.toml", "[package]\nname = \"shop\"\nversion = \"0.1.0\"\n"), ("src/fast.rs", "fn push_pair(out: &mut Vec<u8>, mut a: &[u8], mut b: &[u8]) -> usize {\n    let mut total = 0;\n    while !a.is_empty() || !b.is_empty() {\n        let n = take(out, a, b);\n        if n == 0 {\n            return total;\n        }\n        total += n;\n        let first = n.min(a.len());\n        a = &a[first..];\n        b = &b[n - first..];\n    }\n    total\n}\n\nfn take(out: &mut Vec<u8>, a: &[u8], b: &[u8]) -> usize {\n    out.extend_from_slice(a);\n    out.extend_from_slice(b);\n    a.len() + b.len()\n}\n\npub fn fast(out: &mut Vec<u8>, a: &[u8]) -> usize {\n    push_pair(out, a, b\"fast\")\n}\n"), ("src/lib.rs", "#[cfg(fast)]\n#[doc(hidden)]\npub mod fast;\n#[cfg(not(fast))]\n#[doc(hidden)]\npub mod slow;\n"), ("src/slow.rs", "fn push_pair(out: &mut Vec<u8>, mut a: &[u8], mut b: &[u8]) -> usize {\n    let mut total = 0;\n    while !a.is_empty() || !b.is_empty() {\n        let n = take(out, a, b);\n        if n == 0 {\n            return total;\n        }\n        total += n;\n        let first = n.min(a.len());\n        a = &a[first..];\n        b = &b[n - first..];\n    }\n    total\n}\n\nfn take(out: &mut Vec<u8>, a: &[u8], b: &[u8]) -> usize {\n    out.extend_from_slice(a);\n    out.extend_from_slice(b);\n    a.len() + b.len()\n}\n\npub fn slow(out: &mut Vec<u8>, a: &[u8]) -> usize {\n    push_pair(out, a, b\"slow\")\n}\n")]);
    assert!(new.as_ref().map_or(true, |n| !n["src/slow.rs"].contains("use crate::fast")), "{new:?}");
}

#[test]
fn a_head_says_what_its_language_asks_of_it() {
    // Of two borrowed values, which one is given back?
    let new = fixed(&[("src/lib.rs", "pub struct Operation {\n    pub kind: String,\n}\n\npub enum Resolution {\n    Exact { operations: Vec<Operation> },\n    None,\n}\n\nfn unique_store(resolution: &Resolution) -> Option<&Operation> {\n    let Resolution::Exact { operations } = resolution else {\n        return None;\n    };\n    let found = operations\n        .iter()\n        .filter(|operation| operation.kind == \"store\")\n        .collect::<Vec<_>>();\n    let [one] = found.as_slice() else {\n        return None;\n    };\n    Some(one)\n}\n\nfn unique_load(resolution: &Resolution) -> Option<&Operation> {\n    let Resolution::Exact { operations } = resolution else {\n        return None;\n    };\n    let found = operations\n        .iter()\n        .filter(|operation| operation.kind == \"load\")\n        .collect::<Vec<_>>();\n    let [one] = found.as_slice() else {\n        return None;\n    };\n    Some(one)\n}\n\n")]);
    assert!(new.as_ref().map_or(true, |n| !n["src/lib.rs"].contains("kind: &str) -> Option<&Operation>")), "{new:?}");
    // `chain(20)` takes a `u32`, `c[11..=20]` a `usize`.
    let new = fixed(&[("src/tests.rs", "pub fn chain(to: u32) -> Vec<Header> {\n    (0..=to).map(Header::new).collect()\n}\n\npub fn served(db: &Db, c: &[Header], to: u32) {\n    assert_eq!(db.tip(), c[to as usize].hash);\n}\n\n#[test]\nfn the_backfill_activates() {\n    let c = chain(20);\n    let db = linked_store(&c, 10);\n    for h in &c[11..=14] {\n        raw_row(&db, h, false);\n    }\n    insert_headers(&db, &c[11..=20]).unwrap();\n    for h in &c[11..=14] {\n        assert!(db.flags(&h.hash).0, \"{} active\", h.height);\n    }\n    served(&db, &c, 20);\n}\n\n#[test]\nfn the_stall_heals() {\n    let c = chain(30);\n    let db = linked_store(&c, 10);\n    for h in &c[11..=14] {\n        raw_row(&db, h, false);\n    }\n    insert_headers(&db, &c[11..=30]).unwrap();\n    for h in &c[11..=14] {\n        assert!(db.flags(&h.hash).0, \"{} active\", h.height);\n    }\n    served(&db, &c, 30);\n}\n\n")]);
    assert!(new.as_ref().map_or(true, |n| !n["src/tests.rs"].contains("..=to]")), "{new:?}");
    // What is kept is there until the end.
    let new = fixed(&[("src/lib.rs", "pub struct Left {\n    token: i64,\n    pool: Pool,\n}\n\nimpl Left {\n    async fn not_dropped(&self) -> Result<()> {\n        sqlx::query(\"UPDATE leftovers SET dropped_at = NULL WHERE lease = $1\")\n            .bind(self.token)\n            .execute(&self.pool)\n            .await\n            .context(\"cannot save that it was not dropped\")?;\n        Ok(())\n    }\n\n    async fn is_gone(&self) -> Result<()> {\n        sqlx::query(\"UPDATE leftovers SET is_gone = true WHERE lease = $1\")\n            .bind(self.token)\n            .execute(&self.pool)\n            .await\n            .context(\"cannot save that it is gone\")?;\n        Ok(())\n    }\n\n}\n")]).unwrap();
    assert!(new["src/lib.rs"].contains("text: &'static str, text2: &'static str)"), "{}", new["src/lib.rs"]);
    // `(void)` is no parameter.
    let new = fixed(&[("stage.cpp", "#include \"stage.h\"\n\nstatic File g_files[8];\n\nstatic void Stage_Free5(void)\n{\n    if (g_files[5].buffer != NULL)\n        Buffer_Free(g_files[5].buffer);\n    g_files[5].buffer = NULL;\n    g_files[5].loaded = false;\n    g_files[5].size = 0;\n}\n\nstatic void Stage_Free2(void)\n{\n    if (g_files[2].buffer != NULL)\n        Buffer_Free(g_files[2].buffer);\n    g_files[2].buffer = NULL;\n    g_files[2].loaded = false;\n    g_files[2].size = 0;\n}\n\nvoid Stage_Close()\n{\n    Stage_Free5();\n    Stage_Free2();\n}\n")]).unwrap();
    assert!(new["stage.cpp"].contains("(int key = 5)\n"), "{}", new["stage.cpp"]);
    // And what a header declares keeps its parameters.
    let new = fixed(&[("stage.cpp", "#include \"stage.h\"\n\nstatic File g_files[8];\n\nvoid Stage_Free5(void)\n{\n    if (g_files[5].buffer != NULL)\n        Buffer_Free(g_files[5].buffer);\n    g_files[5].buffer = NULL;\n    g_files[5].loaded = false;\n    g_files[5].size = 0;\n}\n\nvoid Stage_Free2(void)\n{\n    if (g_files[2].buffer != NULL)\n        Buffer_Free(g_files[2].buffer);\n    g_files[2].buffer = NULL;\n    g_files[2].loaded = false;\n    g_files[2].size = 0;\n}\n"), ("stage.h", "#pragma once\nclass File;\nvoid Stage_Free5(void);\nvoid Stage_Free2(void);\n")]);
    assert!(new.as_ref().map_or(true, |n| !n["stage.cpp"].contains("int key")), "{new:?}");
}

#[test]
fn what_a_pattern_names_is_seen_after_it() {
    let new = fixed(&[("Place.cs", "public static class Place\n{\n    private static void OnReady(object sender, Rect saved)\n    {\n        if (sender is not Window w || saved.Width < 1) return;\n        Log.Write(\"OnReady\");\n        w.Activate();\n        w.Left = saved.Left;\n        w.Top = saved.Top;\n        w.Width = saved.Width;\n        w.Height = saved.Height;\n        w.Title = saved.Name;\n        w.Opacity = 1;\n        w.Topmost = false;\n        w.Tag = sender;\n        w.ShowInTaskbar = true;\n        w.Cursor = null;\n    }\n\n    private static void OnMoved(object sender, Rect saved)\n    {\n        if (sender is not Window w || saved.Width < 1) return;\n        Log.Write(\"OnMoved\");\n        if (w.Owner == null) w.Show();\n        w.Left = saved.Left;\n        w.Top = saved.Top;\n        w.Width = saved.Width;\n        w.Height = saved.Height;\n        w.Title = saved.Name;\n        w.Opacity = 1;\n        w.Topmost = false;\n        w.Tag = sender;\n        w.ShowInTaskbar = true;\n        w.Cursor = null;\n    }\n\n}\n")]);
    assert!(new.as_ref().map_or(true, |n| n["Place.cs"].contains("Window w)") || n["Place.cs"].contains("Window w, ")), "{new:?}");
}

#[test]
fn what_is_matched_is_no_parameter() {
    let new = fixed(&[("Cargo.toml", "[package]\nname = \"shop\"\nversion = \"0.1.0\"\n"), ("src/backends.rs", "use uuid::Uuid;\n\n/// What a failed write of backend means.\nfn backend_refused(error: sqlx::Error, context: &'static str) -> ApiError {\n    let constraint = error.as_database_error().and_then(|e| e.constraint());\n    match constraint {\n        Some(\"backends_name_per_owner\") => {\n            ApiError::Conflict(\"there is already a backend with this name\".into())\n        }\n        _ => anyhow::Error::new(error).context(context).into(),\n    }\n}\n\npub async fn save_backend(pool: &Pool, name: &str) -> Result<(), ApiError> {\n    pool.insert_backend(name).await.map_err(|e| backend_refused(e, \"cannot save\"))\n}\n"), ("src/lib.rs", "pub mod backends;\npub mod secrets;\npub mod teams;\n"), ("src/secrets.rs", "use uuid::Uuid;\n\n/// What a failed write of secret means.\nfn secret_refused(error: sqlx::Error, context: &'static str) -> ApiError {\n    let constraint = error.as_database_error().and_then(|e| e.constraint());\n    match constraint {\n        Some(\"secrets_name_per_owner\") => {\n            ApiError::Conflict(\"there is already a secret with this name\".into())\n        }\n        _ => anyhow::Error::new(error).context(context).into(),\n    }\n}\n\npub async fn save_secret(pool: &Pool, name: &str) -> Result<(), ApiError> {\n    pool.insert_secret(name).await.map_err(|e| secret_refused(e, \"cannot save\"))\n}\n"), ("src/teams.rs", "use uuid::Uuid;\n\n/// What a failed write of team means.\nfn team_refused(error: sqlx::Error, context: &'static str) -> ApiError {\n    let constraint = error.as_database_error().and_then(|e| e.constraint());\n    match constraint {\n        Some(\"teams_name_per_owner\") => {\n            ApiError::Conflict(\"there is already a team with this name\".into())\n        }\n        _ => anyhow::Error::new(error).context(context).into(),\n    }\n}\n\npub async fn save_team(pool: &Pool, name: &str) -> Result<(), ApiError> {\n    pool.insert_team(name).await.map_err(|e| team_refused(e, \"cannot save\"))\n}\n")]);
    assert!(new.as_ref().map_or(true, |n| !n["src/backends.rs"].contains("Some(text)")), "{new:?}");
}

#[test]
fn what_is_read_once_is_read_for_each() {
    let new = fixed(&[("a.cpp", "#include \"log.h\"\n\nstatic bool traceOn(int level)\n{\n    static int lvl = [] { const char* e = getenv(\"APP_TRACE\"); return (e && *e) ? atoi(e) : 0; }();\n    if (lvl < 0) lvl = 0;\n    log_level(level, lvl);\n    return lvl >= level;\n}\n\nstatic bool timingOn(int level)\n{\n    static int lvl = [] { const char* e = getenv(\"APP_TIMING\"); return (e && *e) ? atoi(e) : 0; }();\n    if (lvl < 0) lvl = 0;\n    log_level(level, lvl);\n    return lvl >= level;\n}\n\n")]);
    assert!(new.as_ref().map_or(true, |n| !n["a.cpp"].contains("getenv(text)")), "{new:?}");
}

#[test]
fn what_a_call_gives_is_not_lent_further() {
    let new = fixed(&[("a.cpp", "#include \"row.h\"\n\nstatic std::string decode_data(const Row &input) {\n    const string &uri = input.text();\n\n    if (!starts(uri, \"data:\")) {\n        throw Invalid(\"must start with data:\");\n    }\n    log_it(uri);\n    return uri.substr(5) + \"decode_data\";\n}\n\nstatic std::string decode_blob(const Row &input) {\n    const string &uri = input.text();\n\n    if (!starts(uri, \"data+blob:\")) {\n        throw Invalid(\"must start with data+blob:\");\n    }\n    log_it(uri);\n    return uri.substr(10) + \"decode_blob\";\n}\n\nstatic std::string decode_text(const Row &input) {\n    const string &uri = input.text();\n\n    if (!starts(uri, \"data+text:\")) {\n        throw Invalid(\"must start with data+text:\");\n    }\n    log_it(uri);\n    return uri.substr(10) + \"decode_text\";\n}\n\n"), ("row.h", "#pragma once\n#include <string>\nusing std::string;\nclass Row {\npublic:\n    string text() const;\n};\n")]).unwrap();
    assert!(new["a.cpp"].contains("static string create_uri(const Row &input, "), "{}", new["a.cpp"]);
}

#[test]
fn a_function_that_gives_its_values_to_another_says_nothing() {
    let new = fixed(&[("src/lib.rs", "fn emit(app: &App, id: &str, message: &str) {\n    app.send(id, message);\n}\n\nfn install(app: &App, id: &str) -> usize {\n    let step = app.install(id);\n    emit(\n        app,\n        id,\n        \"checking what is there again after this long step of the install\",\n    );\n    step.len()\n}\n\nfn update(app: &App, id: &str) -> usize {\n    let step = app.update(id, 3);\n    emit(\n        app,\n        id,\n        \"checking what is there again after this long step of the update\",\n    );\n    step.len() + 1\n}\n\n")]);
    assert!(new.is_err(), "{new:?}");
}

#[test]
fn what_only_the_compiler_of_rust_sees_is_looked_at() {
    // Its module is declared by a macro: under which name?
    let new = fixed(&[("Cargo.toml", "[package]\nname = \"shop\"\nversion = \"0.1.0\"\n"), ("src/lib.rs", "pub mod rules;\n"), ("src/rules.rs", "modules::generated!();\n"), ("src/rules/layout.rs", "fn odd_lines(text: &str) -> Vec<(usize, usize)> {\n    let mut out = Vec::new();\n    for (i, line) in text.lines().enumerate() {\n        if line.trim().is_empty() {\n            continue;\n        }\n        let width = line.chars().take_while(|c| *c == ' ').count();\n        if width % 2 == 1 {\n            out.push((i, width));\n        }\n    }\n    out.sort();\n    out\n}\n\npub fn layout(text: &str) -> usize {\n    odd_lines(text).len()\n}\n"), ("src/rules/style.rs", "fn odd_lines(text: &str) -> Vec<(usize, usize)> {\n    let mut out = Vec::new();\n    for (i, line) in text.lines().enumerate() {\n        if line.trim().is_empty() {\n            continue;\n        }\n        let width = line.chars().take_while(|c| *c == ' ').count();\n        if width % 2 == 1 {\n            out.push((i, width));\n        }\n    }\n    out.sort();\n    out\n}\n\npub fn style(text: &str) -> usize {\n    odd_lines(text).len()\n}\n")]);
    assert!(new.is_err(), "{new:?}");
    // `Observed<'_>` borrows what the function would drop.
    let new = fixed(&[("src/lib.rs", "use std::collections::HashMap;\n\npub(super) struct Observed<'a> {\n    values: &'a HashMap<String, f32>,\n    inputs: &'a [f32],\n    flat: &'a HashMap<String, f32>,\n    corpus: bool,\n}\n\npub fn fold(c: &Creature, tags: u32) -> usize {\n    let empty = HashMap::new();\n    let flat = HashMap::new();\n    let observed = Observed {\n        values: &empty,\n        inputs: &[],\n        flat: &flat,\n        corpus: false,\n    };\n    c.fold(&observed, tags)\n}\n\npub fn probe(c: &Creature) -> bool {\n    let empty = HashMap::new();\n    let flat = HashMap::new();\n    let observed = Observed {\n        values: &empty,\n        inputs: &[],\n        flat: &flat,\n        corpus: false,\n    };\n    c.probe(&observed)\n}\n")]);
    assert!(new.is_err(), "{new:?}");
    // The module of the tests does not import the type of what is given.
    let new = fixed(&[("Cargo.toml", "[package]\nname = \"shop\"\nversion = \"0.1.0\"\n"), ("src/lib.rs", "pub mod zero;\n"), ("src/zero.rs", "pub struct Finalise {\n    pub changed: bool,\n    pub creature: Creature,\n}\n\npub fn finalise(c: &Creature, k: &[u8], tags: &mut Tags) -> Result<Finalise, String> {\n    tags.run(c, k)\n}\n\n#[cfg(test)]\nmod tests {\n    use crate::creature::{load, Creature};\n    use super::finalise;\n    use crate::tags::Tags;\n\n    #[test]\n    fn removes_zeros() {\n        let mut creature: Creature = load(\"a.json\");\n        let mut tags = Tags::default();\n        let result = finalise(&creature, &[], &mut tags).expect(\"finalises\");\n        assert!(result.changed);\n        assert_eq!(result.creature.synapses.len(), 2);\n        assert_eq!(result.creature.name, \"a\");\n    }\n\n    #[test]\n    fn keeps_memetic() {\n        let mut creature: Creature = load(\"memetic.json\");\n        let mut tags = Tags::default();\n        let result = finalise(&creature, &[], &mut tags).expect(\"finalises\");\n        assert!(result.changed);\n        assert_eq!(result.creature.synapses.len(), 2);\n        assert!(result.creature.memetic.is_some());\n    }\n\n    #[test]\n    fn keeps_tags() {\n        let mut creature: Creature = load(\"tags.json\");\n        let mut tags = Tags::default();\n        let result = finalise(&creature, &[], &mut tags).expect(\"finalises\");\n        assert!(result.changed);\n        assert_eq!(result.creature.synapses.len(), 2);\n        assert!(result.creature.tags.is_some());\n    }\n\n    #[test]\n    fn keeps_squash() {\n        let mut creature: Creature = load(\"squash.json\");\n        let mut tags = Tags::default();\n        let result = finalise(&creature, &[], &mut tags).expect(\"finalises\");\n        assert!(result.changed);\n        assert_eq!(result.creature.synapses.len(), 2);\n        assert!(result.creature.squash.is_some());\n    }\n}\n")]);
    assert!(new.is_err(), "{new:?}");
    // The mark is above the one of the test.
    let new = fixed(&[("Cargo.toml", "[package]\nname = \"shop\"\nversion = \"0.1.0\"\n"), ("src/lib.rs", "pub struct App {\n    steps: usize,\n}\n\nimpl App {\n    pub fn new(kind: EngineKind, flags: EngineFlags) -> App {\n        App { steps: kind.steps(flags) }\n    }\n}\n"), ("tests/ui.rs", "use shop::{App, EngineFlags, EngineKind};\n\n#[cfg(feature = \"pcre2\")]\n#[test]\nfn reopens() {\n    let mut app = App::new(EngineKind::Pcre2, EngineFlags::default());\n    app.set_pattern(r\"\\d+\");\n    app.set_test_string(\"foo 123 bar 456\");\n    app.start_debug(100_000);\n    app.close_debug();\n    app.selection.index = 1;\n    let second = app.matches[1].start;\n    app.start_debug(200);\n    let session = app.session.as_ref().expect(\"session\");\n    assert!(session.steps[0].offset >= second, \"trace starts there\");\n}\n\n#[cfg(feature = \"pcre2\")]\n#[test]\nfn keeps_step() {\n    let mut app = App::new(EngineKind::Pcre2, EngineFlags::default());\n    app.set_pattern(r\"\\d+\");\n    app.set_test_string(\"foo 123 bar 456\");\n    app.start_debug(100_000);\n    app.step_forward();\n    app.step_forward();\n    for _ in 0..3 {\n        app.render();\n    }\n    assert_eq!(app.step(), 1);\n}\n")]);
    assert!(new.is_err(), "{new:?}");
    // Another `node` than the one of the parameter.
    let new = fixed(&[("src/lib.rs", "pub fn move_spans(node: &mut Node<'_>, offset: u32, offsets: &[u32]) {\n    match node {\n        Node::Text(node) => move_span(&mut node.span, offset, offsets),\n        Node::Strong(node) => {\n            move_span(&mut node.span, offset, offsets);\n            node.seen += 1;\n            for child in &mut node.children {\n                move_spans(child, offset, offsets);\n            }\n        }\n        Node::Link(node) => {\n            move_span(&mut node.span, offset, offsets);\n            node.seen += 1;\n            for child in &mut node.children {\n                move_spans(child, offset, offsets);\n            }\n        }\n        Node::Delete(node) => {\n            move_span(&mut node.span, offset, offsets);\n            node.seen += 1;\n            for child in &mut node.children {\n                move_spans(child, offset, offsets);\n            }\n        }\n        Node::Emphasis(node) => {\n            move_span(&mut node.span, offset, offsets);\n            node.seen += 1;\n            for child in &mut node.children {\n                move_spans(child, offset, offsets);\n            }\n        }\n        Node::Superscript(node) => {\n            move_span(&mut node.span, offset, offsets);\n            node.seen += 1;\n            for child in &mut node.children {\n                move_spans(child, offset, offsets);\n            }\n        }\n        _ => {}\n    }\n}\n")]);
    assert!(new.as_ref().map_or(true, |n| !n["src/lib.rs"].contains("_to_node(node: &mut Node")), "{new:?}");
    // A parameter that changes stays one that may.
    let new = fixed(&[("Cargo.toml", "[package]\nname = \"shop\"\nversion = \"0.1.0\"\n"), ("src/esm.rs", "use crate::lines::{is_line_ending, line_end};\n\nfn after_space(bytes: &[u8], mut cursor: usize) -> usize {\n    while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\\t') {\n        cursor += 1;\n    }\n    if cursor < bytes.len() && is_line_ending(bytes[cursor]) {\n        line_end(bytes, cursor)\n    } else {\n        cursor\n    }\n}\n\npub fn esm(bytes: &[u8]) -> usize {\n    after_space(bytes, 0)\n}\n"), ("src/lib.rs", "pub mod esm;\npub mod scan;\npub mod lines;\n"), ("src/scan.rs", "use crate::lines::{is_line_ending, line_end};\n\npub fn skip_space(bytes: &[u8], mut cursor: usize) -> usize {\n    while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\\t') {\n        cursor += 1;\n    }\n    if cursor < bytes.len() && is_line_ending(bytes[cursor]) {\n        line_end(bytes, cursor)\n    } else {\n        cursor\n    }\n}\n")]).unwrap();
    assert!(new["src/esm.rs"].contains("mut cursor: usize) -> usize {\n    while"), "{}", new["src/esm.rs"]);
    // A variant is no type: its enum is.
    let new = fixed(&[("src/stops.rs", "pub enum StopEvent {\n    Signal { thread: u32, signal: u32 },\n    Done,\n}\n\npub fn held(mock: Mock) -> StopEvent {\n    let mut session = Session::open(&mock);\n    session.launch(\"/bin/prog\").expect(\"launch\");\n    let second = StopEvent::Signal {\n        thread: 7,\n        signal: 6,\n    };\n    mock.script(vec![Stop::new(second.clone())]);\n    session.resume().expect(\"run to both stops\");\n    mock.forget();\n    second\n}\n\npub fn carried(mock: Mock) -> bool {\n    let mut session = Session::open(&mock);\n    session.launch(\"/bin/prog\").expect(\"launch\");\n    let second = StopEvent::Signal {\n        thread: 7,\n        signal: 6,\n    };\n    mock.script(vec![Stop::new(second.clone())]);\n    session.resume().expect(\"run to both stops\");\n    mock.keep();\n    mock.saw(&second)\n}\n")]).unwrap();
    assert!(new["src/stops.rs"].contains("(mock: &Mock) -> StopEvent {"), "{}", new["src/stops.rs"]);
}

#[test]
fn as_many_as_one_wants_is_a_list() {
    // `...*Info` is a list of them.
    let new = fixed(&[("cli/wizard.go", "package cli\n\nimport \"os\"\n\ntype Info struct{ Name string }\n\nfunc Detect(dir string) *Info { return &Info{Name: dir} }\n\nfunc Init(path string, overrides ...*Info) string {\n\tvar info *Info\n\tif len(overrides) > 0 && overrides[0] != nil {\n\t\tinfo = overrides[0]\n\t} else {\n\t\tdir, _ := os.Getwd()\n\t\tinfo = Detect(dir)\n\t}\n\treturn path + info.Name\n}\n\nfunc Show(overrides ...*Info) int {\n\tvar info *Info\n\tif len(overrides) > 0 && overrides[0] != nil {\n\t\tinfo = overrides[0]\n\t} else {\n\t\tdir, _ := os.Getwd()\n\t\tinfo = Detect(dir)\n\t}\n\treturn len(info.Name)\n}\n")]).unwrap();
    assert!(new["cli/wizard.go"].contains("(overrides []*Info) *Info {"), "{}", new["cli/wizard.go"]);
    // `int...` too.
    let new = fixed(&[("Layers.java", "import java.util.Arrays;\n\npublic class Layers {\n    public int emissive(int light, int... layers) {\n        Checks.notNull(layers, \"Layers must not be null\");\n        Checks.argument(layers.length > 0, \"At least one layer must be specified\");\n        Checks.argument(Arrays.stream(layers).allMatch(i -> i >= 0), \"All layers must be >= 0\");\n        return this.light(light, layers);\n    }\n\n    public int color(int color, int... layers) {\n        Checks.notNull(layers, \"Layers must not be null\");\n        Checks.argument(layers.length > 0, \"At least one layer must be specified\");\n        Checks.argument(Arrays.stream(layers).allMatch(i -> i >= 0), \"All layers must be >= 0\");\n        return this.paint(color, layers) + 1;\n    }\n\n    public int clear(String why, int... layers) {\n        Checks.notNull(layers, \"Layers must not be null\");\n        Checks.argument(layers.length > 0, \"At least one layer must be specified\");\n        Checks.argument(Arrays.stream(layers).allMatch(i -> i >= 0), \"All layers must be >= 0\");\n        return why.length() + this.drop(layers);\n    }\n}\n")]).unwrap();
    assert!(new["Layers.java"].contains("(int[] layers) {"), "{}", new["Layers.java"]);
}

#[test]
fn a_method_says_what_a_lambda_may_keep_for_itself() {
    // `joinCleanly` throws: only the interface of the lambda says so.
    let new = fixed(&[("Checks.java", "public class Checks {\n    static void run() {\n        check(\"steps\", () -> {\n            Session s = new Session(\"steps\");\n            try {\n                s.steps();\n                s.awaitEvent(\"terminated\", 20_000);\n                s.body(s.request(\"disconnect\", null));\n                s.joinCleanly();\n                that(s.stepsDone(), \"steps\");\n            } finally {\n                s.close();\n            }\n        });\n        check(\"stops\", () -> {\n            Session s = new Session(\"stops\");\n            try {\n                s.stops();\n                s.awaitEvent(\"terminated\", 20_000);\n                s.body(s.request(\"disconnect\", null));\n                s.joinCleanly();\n                that(s.stopsDone(), \"stops\");\n            } finally {\n                s.close();\n            }\n        });\n        check(\"waits\", () -> {\n            Session s = new Session(\"waits\");\n            try {\n                s.waits();\n                s.awaitEvent(\"terminated\", 20_000);\n                s.body(s.request(\"disconnect\", null));\n                s.joinCleanly();\n                that(s.waitsDone(), \"waits\");\n            } finally {\n                s.close();\n            }\n        });\n    }\n}\n"), ("Session.java", "public class Session {\n    public void joinCleanly() throws Exception {\n        worker.join();\n    }\n}\n")]);
    assert!(new.is_err(), "{new:?}");
}

#[test]
fn a_new_function_of_rust_is_one_its_places_can_call() {
    // `f.run(request)` took it.
    let new = fixed(&[("src/install.rs", "pub struct Request {\n    pub force: bool,\n    pub wait: u32,\n}\n\npub struct Fixture {\n    n: u32,\n}\n\nimpl Fixture {\n    pub fn request(&self, offline: bool) -> Request {\n        Request { force: offline, wait: self.n }\n    }\n}\n\npub fn handoff(f: &Fixture, report: &Report) -> bool {\n        report.reset(0);\n        let mut request = f.request(false);\n        request.force = true;\n        request.wait = 3;\n        assert!(f.run(request).unwrap_err().to_string().contains(\"stale\"));\n        assert!(report.exports.keys().all(|p| p.exists()));\n        report.handoff();\n        request = f.request(false);\n        request.wait = 0;\n        f.run(request).is_err()\n}\n\npub fn disagree(f: &Fixture, report: &Report) -> bool {\n        report.reset(1);\n        let mut request = f.request(true);\n        request.force = true;\n        request.wait = 3;\n        assert!(f.run(request).unwrap_err().to_string().contains(\"disagree\"));\n        assert!(report.exports.keys().all(|p| p.exists()));\n        report.disagree();\n        request = f.request(true);\n        request.wait = 1;\n        f.run(request).is_err()\n}\n\npub fn broken(f: &Fixture, report: &Report) -> bool {\n        report.reset(2);\n        let mut request = f.request(true);\n        request.force = true;\n        request.wait = 3;\n        assert!(f.run(request).unwrap_err().to_string().contains(\"is broken\"));\n        assert!(report.exports.keys().all(|p| p.exists()));\n        report.broken();\n        request = f.request(true);\n        request.wait = 2;\n        f.run(request).is_err()\n}\n")]);
    assert!(new.is_err(), "{new:?}");
    // A constant function calls only others that are.
    let new = fixed(&[("src/highlight.rs", "pub struct Rule {\n    open: &'static str,\n    close: &'static str,\n    has_escapes: bool,\n    is_multiline: bool,\n    depth: usize,\n}\n\n/// A string, multiline.\nconst fn multiline(open: &'static str, close: &'static str) -> Rule {\n    Rule {\n        open,\n        close,\n        has_escapes: true,\n        is_multiline: true,\n        depth: 0,\n    }\n}\n\n/// A string, raw.\nconst fn raw(open: &'static str, close: &'static str) -> Rule {\n    Rule {\n        open,\n        close,\n        has_escapes: false,\n        is_multiline: true,\n        depth: 0,\n    }\n}\n\npub const RULES: [Rule; 2] = [multiline(\"a\", \"b\"), raw(\"c\", \"d\")];\n")]);
    assert!(new.is_err(), "{new:?}");
    // `T` is in nothing it is given.
    let new = fixed(&[("src/schema.rs", "pub fn response_schema<T: JsonSchema>() -> Value {\n    let schema = schema_for!(T);\n    let mut value = serde_json::to_value(schema).unwrap_or_default();\n    inline_refs(&mut value);\n    clean_schema(&mut value);\n    strip_unsupported(&mut value);\n    value\n}\n\npub fn to_parameters<T: JsonSchema>() -> Value {\n    let schema = schema_for!(T);\n    let mut value = serde_json::to_value(schema).unwrap_or_default();\n    inline_refs(&mut value);\n    clean_schema(&mut value);\n    strip_unsupported(&mut value);\n    value\n}\n")]);
    assert!(new.is_err(), "{new:?}");
    // What `Layout` borrows is said.
    let new = fixed(&[("src/list.rs", "pub struct Layout<'a> {\n    key: &'a str,\n    header: &'a [&'a str],\n    resolution: Option<u32>,\n    wide: bool,\n}\n\npub fn styles(out: &mut Out, key: &str, all: &[Item]) -> usize {\n    let layout = Layout {\n        key,\n        header: &[\"NAME\", \"ORIGIN\", \"PATH\"],\n        resolution: None,\n        wide: false,\n    };\n    out.table(&layout, all)\n}\n\npub fn images(out: &mut Out, key: &str, all: &[Item]) -> usize {\n    let layout = Layout {\n        key,\n        header: &[\"NAME\", \"ORIGIN\", \"PATH\"],\n        resolution: None,\n        wide: false,\n    };\n    out.title(3);\n    out.grid(&layout, all) + 1\n}\n")]).unwrap();
    assert!(new["src/list.rs"].contains("(key: &str) -> Layout<'_> {"), "{}", new["src/list.rs"]);
    // It changes only in the places.
    let new = fixed(&[("src/tests.rs", "pub struct Fake {\n    n: u32,\n}\n\nimpl Fake {\n    pub fn new() -> Fake {\n        Fake { n: 0 }\n    }\n}\n\npub fn with_bar(fake: &Fake, edge: Edge) -> State {\n    State::of(fake.n, edge)\n}\n\n#[test]\nfn toggles() {\n    let fake = Fake::new();\n    fake.expect(3);\n    fake.allow(\"bar\", 2);\n    let mut state = with_bar(&fake, Edge::Top);\n    state.toggles();\n    assert_eq!(fake.calls(), 0);\n}\n\n#[test]\nfn slides() {\n    let fake = Fake::new();\n    fake.expect(3);\n    fake.allow(\"bar\", 2);\n    let mut state = with_bar(&fake, Edge::Top);\n    state.slides();\n    assert_eq!(fake.calls(), 1);\n}\n\n#[test]\nfn closes() {\n    let fake = Fake::new();\n    fake.expect(3);\n    fake.allow(\"bar\", 2);\n    let mut state = with_bar(&fake, Edge::Top);\n    state.closes();\n    assert_eq!(fake.calls(), 2);\n}\n")]).unwrap();
    assert!(new["src/tests.rs"].contains("let state = with_bar("), "{}", new["src/tests.rs"]);
    // It changes there, as its pattern says.
    let new = fixed(&[("src/wait.rs", "pub struct Continue {\n    called: bool,\n    kind: &'static str,\n}\n\npub fn fixture() -> (Scheduler, String) {\n    (Scheduler::new(), String::new())\n}\n\n#[test]\nfn resumes() {\n    let (mut s, parent) = fixture();\n    let task = claim_work(&mut s, &parent);\n    let mut model = Continue {\n        called: false,\n        kind: \"deadline\",\n    };\n    execute(task, &mut model, 3).unwrap();\n    assert!(model.called);\n}\n\n#[test]\nfn waits() {\n    let (mut s, parent) = fixture();\n    s.sleep(3);\n    let task = claim_work(&mut s, &parent);\n    let mut model = Continue {\n        called: false,\n        kind: \"deadline\",\n    };\n    execute(task, &mut model, 3).unwrap();\n    assert!(!model.called);\n    assert_eq!(model.kind.len(), 8);\n}\n")]).unwrap();
    assert!(new["src/wait.rs"].contains("(mut s: Scheduler, "), "{}", new["src/wait.rs"]);
}

#[test]
fn a_number_of_java_is_not_always_an_int() {
    // `new byte[]{number}`
    let new = fixed(&[("ClipTest.java", "import java.util.List;\n\nclass ClipTest {\n    private static final int k0 = 1;\n\n    void oldest() {\n        Buf buf = Buf.ofTicks(2);\n        buf.setKeyframe(List.of(k0));\n        buf.onPacket(new byte[]{10});\n        buf.onTick();\n        buf.seal();\n        assertEquals(1, buf.ticks());\n    }\n\n    void newest() {\n        Buf buf = Buf.ofTicks(2);\n        buf.setKeyframe(List.of(k0));\n        buf.onPacket(new byte[]{9});\n        buf.onTick();\n        buf.seal();\n        buf.close();\n        assertEquals(2, buf.size());\n    }\n\n    void none() {\n        Buf buf = Buf.ofTicks(2);\n        buf.setKeyframe(List.of(k0));\n        buf.onPacket(new byte[]{7});\n        buf.onTick();\n        buf.seal();\n        assertEquals(0, buf.left() + buf.size());\n    }\n}\n")]);
    assert!(new.is_err(), "{new:?}");
}

#[test]
fn what_gives_nothing_is_not_returned() {
    // `return;` gives nothing.
    let new = fixed(&[("Recorder.java", "import java.util.List;\n\npublic class Recorder {\n    private static final String GAME = \"game\";\n    private static final String MOVE = \"move\";\n    private boolean stopped;\n    private List<Action> chunk;\n\n    public void onPacket(byte[] payload) {\n        lock.lock();\n        try {\n            if (stopped) return;\n            chunk.add(new Action(GAME, payload));\n            size += payload.length;\n            last = clock.now();\n        } finally {\n            lock.unlock();\n        }\n    }\n\n    public void onMove(byte[] payload) {\n        lock.lock();\n        try {\n            if (stopped) return;\n            chunk.add(new Action(MOVE, payload));\n            size += payload.length;\n            last = clock.now();\n        } finally {\n            lock.unlock();\n        }\n    }\n}\n")]).unwrap();
    assert!(new["Recorder.java"].contains("        computeRecorder(payload, GAME);"), "{}", new["Recorder.java"]);
}

#[test]
fn go_declares_only_what_is_new() {
    // `id` was there, and nobody reads the other.
    let new = fixed(&[("base_test.go", "package tix\n\nimport \"testing\"\n\nfunc Add(title, body string, n int, app string, tags []string) (string, error) {\n\treturn title, nil\n}\n\nfunc TestClaim(t *testing.T) {\n\tid := \"none\"\n\tt.Log(id)\n\tid, err := Add(\"scoped\", \"\", 1, \"app\", nil)\n\tif err != nil {\n\t\tt.Fatalf(\"Add: %v\", err)\n\t}\n\tt.Log(\"added\", id)\n\tif id == \"\" {\n\t\tt.Fatal(\"no id\")\n\t}\n}\n\nfunc TestChange(t *testing.T) {\n\tid, err := Add(\"change\", \"\", 1, \"app\", nil)\n\tif err != nil {\n\t\tt.Fatalf(\"Add: %v\", err)\n\t}\n\tt.Log(\"added\", id)\n\terr = Close(id)\n\tif err != nil {\n\t\tt.Fatal(err)\n\t}\n}\n\nfunc TestLast(t *testing.T) {\n\tid, err := Add(\"last\", \"\", 1, \"app\", nil)\n\tif err != nil {\n\t\tt.Fatalf(\"Add: %v\", err)\n\t}\n\tt.Log(\"added\", id)\n\tt.Log(id, 3)\n}\n")]).unwrap();
    assert!(new["base_test.go"].contains("id = makeId(t, \"scoped\")") && new["base_test.go"].contains("\terr := Close(id)"), "{}", new["base_test.go"]);
}

#[test]
fn a_new_method_of_csharp_is_built_without_a_warning() {
    // Nothing there needs the object: the namespace and the interface do not change it.
    let new = fixed(&[("ComposerTests.cs", "namespace Shop.Tests.Recap;\n\npublic class ComposerTests : IAsyncLifetime\n{\n    private static readonly Row[] Rows =\n    [\n        new(3),\n    ];\n\n    [Fact]\n    public void HasCover()\n    {\n        var epub = Composer.Compose(Rows, \"daily\");\n        using var stream = new MemoryStream(epub);\n        using var archive = new ZipArchive(stream);\n        var opf = ReadEntry(archive, \"content.opf\");\n        Assert.Contains(\"cover.png\", opf);\n        Assert.NotEmpty(opf);\n    }\n\n    [Fact]\n    public void HasTitle()\n    {\n        var epub = Composer.Compose(Rows, \"daily\");\n        using var stream = new MemoryStream(epub);\n        using var archive = new ZipArchive(stream);\n        var opf = ReadEntry(archive, \"content.opf\");\n        Assert.Contains(\"<title>\", opf);\n        Assert.NotEmpty(opf);\n    }\n\n    [Fact]\n    public void HasLang()\n    {\n        var epub = Composer.Compose(Rows, \"daily\");\n        using var stream = new MemoryStream(epub);\n        using var archive = new ZipArchive(stream);\n        var opf = ReadEntry(archive, \"content.opf\");\n        Assert.Contains(\"en-GB\", opf);\n        Assert.NotEmpty(opf);\n    }\n\n    private static string ReadEntry(ZipArchive archive, string name)\n    {\n        return archive.Read(name);\n    }\n}\n")]).unwrap();
    assert!(new["ComposerTests.cs"].contains("private static void Check"), "{}", new["ComposerTests.cs"]);
    // `Session` was looked at before.
    let new = fixed(&[("Shell.Session.cs", "#nullable enable\npublic partial class Shell\n{\n    private Session? _session;\n    public Session? Session => _session;\n}\n"), ("Shell.cs", "#nullable enable\npublic partial class Shell\n{\n    private bool _marked;\n    private readonly Metrics _metrics = new();\n    public Preferences Preferences { get; } = new();\n\n    public void Create()\n    {\n        _session ??= new Session(1);\n        if (!_marked)\n        {\n            _marked = true;\n            _metrics.Mark(3);\n        }\n        Session.Update(Preferences);\n        Session.SetStatus(string.Empty);\n    }\n\n    public bool Open(int id)\n    {\n        if (Session == null) return false;\n        Session.Load(id);\n        if (!_marked)\n        {\n            _marked = true;\n            _metrics.Mark(3);\n        }\n        Session.Update(Preferences);\n        Session.SetStatus(string.Empty);\n        return true;\n    }\n}\n")]);
    assert!(new.is_err(), "{new:?}");
    // `(MainView Model, Preset Preset)`
    let new = fixed(&[("EditTests.cs", "public class EditTests\n{\n    private static (MainView Model, Preset Preset) Open(int bands)\n    {\n        return (new MainView(bands), new Preset());\n    }\n\n    public void Edits()\n    {\n        var (model, preset) = Open(1);\n        preset.Apply(model);\n        model.Undo.Execute(null);\n        Assert.Equal(1, model.Bands[0].Gain);\n        Assert.Equal(-1, model.Preamp);\n        Assert.Empty(model.Errors);\n    }\n\n    public void Moves()\n    {\n        var (model, preset) = Open(2);\n        model.Undo.Execute(null);\n        Assert.Equal(12, model.Bands[0].Gain);\n        Assert.Equal(-1, model.Preamp);\n        Assert.Empty(model.Errors);\n        preset.Close();\n    }\n\n    public void Ends()\n    {\n        var (model, preset) = Open(3);\n        model.Stop();\n        model.Undo.Execute(null);\n        Assert.Equal(7, model.Bands[0].Gain);\n        Assert.Equal(-1, model.Preamp);\n        Assert.Empty(model.Errors);\n        preset.Drop();\n    }\n}\n")]).unwrap();
    assert!(new["EditTests.cs"].contains("(MainView model, "), "{}", new["EditTests.cs"]);
    // A `Named` written in a method of another file is not this one.
    let new = fixed(&[("Other.cs", "public class Other\n{\n    public int Count(int n)\n    {\n        string Named(int i, string s)\n        {\n            return s + i;\n        }\n        return Named(n, \"a\").Length;\n    }\n}\n"), ("PanelTests.cs", "public class PanelTests\n{\n    public void Opens(Window window, Viewer viewer)\n    {\n        window.Show();\n        Settle(window);\n        Open(viewer);\n        Settle(window);\n        var list = Named<Control>(viewer, \"List\");\n        Assert.True(list.IsVisible);\n    }\n\n    public void Closes(Window window, Viewer viewer)\n    {\n        viewer.Close();\n        window.Show();\n        Settle(window);\n        Open(viewer);\n        Settle(window);\n        var list = Named<Control>(viewer, \"List\");\n        Assert.False(list.IsVisible);\n    }\n\n    public void Waits(Window window, Viewer viewer)\n    {\n        viewer.Wait();\n        window.Show();\n        Settle(window);\n        Open(viewer);\n        Settle(window);\n        var list = Named<Control>(viewer, \"List\");\n        Assert.Equal(3, list.Count);\n    }\n\n    private static T Named<T>(Control root, string name) where T : Control\n    {\n        return root.Find<T>(name);\n    }\n}\n")]).unwrap();
    assert!(new["PanelTests.cs"].contains("private static TYPE_"), "{}", new["PanelTests.cs"]);
    // `(byte*, bool)` is no type.
    let new = fixed(&[("Libc.cs", "public static unsafe class Libc\n{\n    public static long Long(byte* nptr)\n    {\n        byte* p = nptr;\n        while (*p == 32 || (*p >= 9 && *p <= 13)) { p++; }\n        bool neg = false;\n        if (*p == 35) { p++; }\n        if (*p == 36) { p++; }\n        if (*p == 37) { p++; }\n        if (*p == 43 || *p == 45) { neg = *p == 45; p++; }\n        long v = 0;\n        while (*p >= 48) { v = v * 10 + *p; p++; }\n        return neg ? -v : v;\n    }\n\n    public static double Real(byte* nptr)\n    {\n        byte* p = nptr;\n        while (*p == 32 || (*p >= 9 && *p <= 13)) { p++; }\n        bool neg = false;\n        if (*p == 35) { p++; }\n        if (*p == 36) { p++; }\n        if (*p == 37) { p++; }\n        if (*p == 43 || *p == 45) { neg = *p == 45; p++; }\n        return neg ? -Parse(p) : Parse(p);\n    }\n}\n")]);
    assert!(new.is_err(), "{new:?}");
}

#[test]
fn what_one_place_throws_away_is_not_given() {
    // `return _` is no Go.
    let new = fixed(&[("args_test.go", "package cli\n\nimport \"testing\"\n\nfunc fakeDaemon(t *testing.T) (string, func() []string) {\n\treturn \"\", nil\n}\n\nfunc failCall(t *testing.T, a, b string) {}\n\nfunc TestOne(t *testing.T) {\n\tt.Setenv(\"CONFIG\", t.TempDir())\n\tsock, _ := fakeDaemon(t)\n\tt.Setenv(\"SOCKET\", sock)\n\tfailCall(t, \"state\", \"it is gone\")\n\tt.Log(1)\n}\n\nfunc TestTwo(t *testing.T) {\n\tt.Setenv(\"CONFIG\", t.TempDir())\n\tsock, calls := fakeDaemon(t)\n\tt.Setenv(\"SOCKET\", sock)\n\tfailCall(t, \"select\", \"it is gone\")\n\tif len(calls()) > 0 {\n\t\tt.Fatal(\"called\")\n\t}\n}\n\nfunc TestThree(t *testing.T) {\n\tt.Setenv(\"CONFIG\", t.TempDir())\n\tsock, _ := fakeDaemon(t)\n\tt.Setenv(\"SOCKET\", sock)\n\tfailCall(t, \"stop\", \"it is gone\")\n\tt.Log(3, sock)\n}\n")]);
    assert!(new.as_ref().map_or(true, |n| !n["args_test.go"].contains("return _")), "{new:?}");
}

#[test]
fn what_is_lent_in_rust_keeps_its_parts() {
    // `static` is made once: not for each call.
    let new = fixed(&[("src/clean.rs", "pub fn is_season(title: &str) -> bool {\n    static WORD: LazyLock<Regex> = LazyLock::new(|| {\n        Regex::new(\n            r\"[a-z]+-[0-9]+\",\n        )\n        .expect(\"a fine pattern\")\n    });\n    !title.is_empty() && title.len() < 90 && WORD.is_match(title)\n}\n\npub fn is_part(title: &str) -> bool {\n    static WORD: LazyLock<Regex> = LazyLock::new(|| {\n        Regex::new(\n            r\"part[0-9]+\",\n        )\n        .expect(\"a fine pattern\")\n    });\n    !title.is_empty() && title.len() < 90 && WORD.is_match(title)\n}\n")]);
    assert!(new.is_err(), "{new:?}");
    // It changes in the places only.
    let new = fixed(&[("src/hub.rs", "pub struct Player {\n    title: String,\n    rate: u32,\n}\n\npub struct Hub {\n    n: u32,\n}\n\nimpl Hub {\n    pub fn new(config: Config) -> Hub {\n        Hub { n: config.n }\n    }\n}\n\npub fn player() -> Player {\n    Player { title: String::new(), rate: 0 }\n}\n\npub fn titled() -> Hub {\n    let mut player = player();\n    player.title = \"a\".into();\n    let players = HashMap::from([(BUS.to_string(), player)]);\n    let hub = Hub::new(Config::default());\n    hub.tx()\n        .send(State::new(Some(Name::new(BUS)), players))\n        .unwrap();\n    hub\n}\n\npub fn fast() -> Hub {\n    let mut player = player();\n    player.rate = 3;\n    let players = HashMap::from([(BUS.to_string(), player)]);\n    let hub = Hub::new(Config::default());\n    hub.tx()\n        .send(State::new(Some(Name::new(BUS)), players))\n        .unwrap();\n    hub\n}\n\npub fn slow() -> Hub {\n    let mut player = player();\n    player.stop();\n    let players = HashMap::from([(BUS.to_string(), player)]);\n    let hub = Hub::new(Config::default());\n    hub.tx()\n        .send(State::new(Some(Name::new(BUS)), players))\n        .unwrap();\n    hub\n}\n")]).unwrap();
    assert!(new["src/hub.rs"].contains("(player: Player) -> Hub"), "{}", new["src/hub.rs"]);
    // `fixture.event_loop` would leave what is lent.
    let new = fixed(&[("src/app.rs", "pub struct Loop {\n    n: Vec<u8>,\n}\n\npub struct Fixture {\n    event_loop: Loop,\n    calls: Vec<u32>,\n}\n\npub fn fixture() -> Fixture {\n    Fixture { event_loop: Loop { n: Vec::new() }, calls: Vec::new() }\n}\n\npub fn len() -> usize {\n    let fixture = fixture();\n    fixture.calls.len_all();\n        let mut event_loop = fixture.event_loop;\n        let mut engines: HashMap<Id, Layout> = HashMap::new();\n        event_loop.render_all(&mut engines);\n        event_loop.close(3);\n    fixture.calls.len()\n}\n\npub fn count() -> usize {\n    let fixture = fixture();\n    fixture.calls.count_all();\n        let mut event_loop = fixture.event_loop;\n        let mut engines: HashMap<Id, Layout> = HashMap::new();\n        event_loop.render_all(&mut engines);\n        event_loop.close(3);\n    fixture.calls.count()\n}\n\npub fn capacity() -> usize {\n    let fixture = fixture();\n    fixture.calls.capacity_all();\n        let mut event_loop = fixture.event_loop;\n        let mut engines: HashMap<Id, Layout> = HashMap::new();\n        event_loop.render_all(&mut engines);\n        event_loop.close(3);\n    fixture.calls.capacity()\n}\n")]);
    assert!(new.is_err(), "{new:?}");
    // The `Layout` of its own file.
    let new = fixed(&[("src/list.rs", "pub(super) struct Layout<'a> {\n    key: &'a str,\n    header: &'a [&'a str],\n    resolution: Option<u32>,\n    wide: bool,\n}\n\npub fn styles(out: &mut Out, key: &str, all: &[Item]) -> usize {\n    let layout = Layout {\n        key,\n        header: &[\"NAME\", \"ORIGIN\", \"PATH\"],\n        resolution: None,\n        wide: false,\n    };\n    out.table(&layout, all)\n}\n\npub fn images(out: &mut Out, key: &str, all: &[Item]) -> usize {\n    let layout = Layout {\n        key,\n        header: &[\"NAME\", \"ORIGIN\", \"PATH\"],\n        resolution: None,\n        wide: false,\n    };\n    out.title(3);\n    out.grid(&layout, all) + 1\n}\n"), ("src/tree.rs", "pub struct Layout {\n    depth: u32,\n}\n")]).unwrap();
    assert!(new["src/list.rs"].contains("(key: &str) -> Layout<'_> {"), "{}", new["src/list.rs"]);
}

/// A variable does not hide the method it is named as, and every object has `getClass`.
#[test]
fn what_calls_a_method_of_its_object_is_not_static() {
    let source = |first: &str| {
        let part = |n: u32| format!("    void seen{n}() {{\n        {first}\n        check(view, \"a\", {n});\n        check(view, \"b\", 3);\n        check(view, \"c\", 4);\n        check(view, \"d\", 5);\n        last{n}(view);\n    }}\n\n");
        format!("package a;\n\nclass ViewTest {{\n    private Object view(String command) {{\n        return command + this.root;\n    }}\n\n{}{}{}}}\n", part(1), part(2), part(6))
    };
    for first in ["Object view = view(\"git\");", "Object view = getClass().getResource(\"git\");", "Object view = View.of(\"git\");"] {
        let new = one("ViewTest.java", &source(first));
        assert_eq!(new.contains("private static "), first.contains("View.of"), "{new}");
    }
}

/// `float a = f(), b = 0;`: with `b` alone, `a` would go too.
#[test]
fn half_of_a_declaration_does_not_move() {
    if let Ok(new) = fixed(&[("A.cs", r##"public class Report
{
    public void Near(Vector4[] bent, Vector4[] before, int n)
    {
        if (before != null)
        {
            float d = 0f;
            for (int i = 0; i < n; i++)
                if (bent[i].w > 0.5f && before[i].w > 0.5f) d = Mathf.Max(d, Vector3.Distance(bent[i], before[i]));
            if (d > jump) { jump = d; }
        }
    }

    public void Fine(Vector4[] bent, Vector4[] last, int n)
    {
        if (last != null)
        {
            float d = 0f;
            for (int i = 0; i < n; i++)
                if (bent[i].w > 0.5f && last[i].w > 0.5f) d = Mathf.Max(d, Vector3.Distance(bent[i], last[i]));
            if (d > fineJump) { fineJump = d; fineAt = n; }
        }
    }

    public void Socket(Vector4[] bent, Vector4[] last, int n, Vector3 at, Vector3 lastAt)
    {
        if (last != null)
        {
            float socketMove = Vector3.Distance(at, lastAt), meshMove = 0f;
            for (int i = 0; i < n; i++)
                if (bent[i].w > 0.5f && last[i].w > 0.5f) meshMove = Mathf.Max(meshMove, Vector3.Distance(bent[i], last[i]));
            if (socketMove > 1e-6f && meshMove > 10f * socketMove)
                faults.Add($"the mesh jumped {meshMove} for {socketMove}");
        }
    }

    public void Far(Vector4[] bent, Vector4[] before, int n)
    {
        if (before != null)
        {
            float d = 0f;
            for (int i = 0; i < n; i++)
                if (bent[i].w > 0.5f && before[i].w > 0.5f) d = Mathf.Max(d, Vector3.Distance(bent[i], before[i]));
            if (d > 3f) Say(d, n);
            Say(n, n);
        }
    }

    public void Hole(Vector4[] bent, Vector4[] last, int n, Vector3 at, Vector3 lastAt)
    {
        if (last != null)
        {
            float socketMove = Vector3.Distance(at, lastAt), meshMove = 0f;
            for (int i = 0; i < n; i++)
                if (bent[i].w > 0.5f && last[i].w > 0.5f) meshMove = Mathf.Max(meshMove, Vector3.Distance(bent[i], last[i]));
            if (socketMove > 1e-6f && meshMove > 20f * socketMove)
                faults.Add($"{n}: the hole moved {meshMove} for {socketMove}");
        }
    }

    private float jump, fineJump;
    private int fineAt;
}
"##)]) {
        let new = &new.get("A.cs").cloned().unwrap_or_default();
        assert!(new.matches("socketMove = Vector3.Distance(at, lastAt)").count() == 2, "{new}");
    }
}

/// The exception of a caller says the name that this caller knows.
#[test]
fn an_exception_keeps_the_name_of_its_parameter() {
    if let Ok(new) = fixed(&[("A.cs", r##"using System;

public class Accounts
{
    private readonly Store store;

    public void Register(string email, int age)
    {
        if (string.IsNullOrWhiteSpace(email))
        {
            throw new ArgumentException("The value is required", nameof(email));
        }
        var known = store.Find(email);
        store.Log(known, email.Length);
        store.Touch(known);
        store.Create(age);
    }

    public void Reset(string password, int age)
    {
        if (string.IsNullOrWhiteSpace(password))
        {
            throw new ArgumentException("The value is required", nameof(password));
        }
        var known = store.Find(password);
        store.Log(known, password.Length);
        store.Touch(known);
        store.Drop(age, 3);
    }
}
"##)]) {
        let new = &new.get("A.cs").cloned().unwrap_or_default();
        assert!(new.matches("nameof(email)").count() == 1 && new.matches("nameof(password)").count() == 1, "{new}");
    }
    let new = &fixed(&[("A.cs", r##"using System;

public class Accounts
{
    private readonly Store store;

    public void Register(string email, int age)
    {
        if (string.IsNullOrWhiteSpace(email))
        {
            throw new ArgumentException("The value is required", nameof(email));
        }
        var known = store.Find(email);
        store.Log(known, email.Length);
        store.Touch(known);
        store.Create(age);
    }

    public void Reset(string email, int age)
    {
        if (string.IsNullOrWhiteSpace(email))
        {
            throw new ArgumentException("The value is required", nameof(email));
        }
        var known = store.Find(email);
        store.Log(known, email.Length);
        store.Touch(known);
        store.Drop(age, 3);
    }
}
"##)]).unwrap()["A.cs"];
    assert!(new.contains("nameof(email)"), "{new}");
    assert_eq!(new.matches("nameof(email)").count(), 1, "{new}");
}

/// `KeyDown="Type_KeyDown"`: the page is not code, and would not build.
#[test]
fn what_a_page_calls_by_its_name_stays() {
    if let Ok(new) = fixed(&[("Page.cs", r##"public class Page
{
    private void Name_KeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Enter)
        {
            e.Handled = true;
            model.Search(box.Text);
            box.Focus();
        }
    }

    private void Type_KeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Enter)
        {
            e.Handled = true;
            model.Search(box.Text);
            box.Focus();
        }
    }
}
"##), ("Page.xaml", r##"<Page><TextBox KeyDown="Name_KeyDown"/><TextBox KeyDown="Type_KeyDown"/></Page>
"##)]) {
        let new = &new.get("Page.cs").cloned().unwrap_or_default();
        assert!(new.matches("void Name_KeyDown(").count() == 1 && new.matches("void Type_KeyDown(").count() == 1, "{new}");
    }
}

#[test]
fn what_helps_a_test_of_go_says_it() {
    // The test ended on the error: there is none to give back.
    let new = &fixed(&[("a_test.go", r##"package srv

import "testing"

func TestOne(t *testing.T) {
	store, err := Open(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	store.Add("one")
	store.Sync()
	srv, err := New(store)
	if err != nil {
		t.Fatal(err)
	}
	srv.Close()
}

func TestTwo(t *testing.T) {
	store, err := Open(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	store.Add("one")
	store.Sync()
	n, err := store.Count()
	if err != nil || n != 1 {
		t.Fatalf("count %d %v", n, err)
	}
}
"##), ("store.go", r##"package srv

type Store struct{}

type Server struct{}

func Open(dir string) (*Store, error) { return nil, nil }
func New(s *Store) (*Server, error) { return nil, nil }
func (s *Store) Add(name string) {}
func (s *Store) Sync() {}
func (s *Store) Count() (int, error) { return 0, nil }
func (s *Server) Close() {}
func (s *Server) ServeHTTP(w http.ResponseWriter, r *http.Request) {}
"##)]).unwrap()["a_test.go"];
    assert!(new.contains("\n\tt.Helper()\n\tstore, err := Open") && new.contains("(t *testing.T) *Store {") && new.contains("\n\treturn store\n") && new.contains("\tsrv, err := New(store)") && new.contains("\tstore := "), "{new}");
    // `n, err = …` after it needs the one that is not given.
    if let Ok(new) = fixed(&[("a_test.go", r##"package srv

import "testing"

func TestOne(t *testing.T) {
	store, err := Open(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	store.Add("one")
	store.Sync()
	srv, err := New(store)
	if err != nil {
		t.Fatal(err)
	}
	srv.Close()
}

func TestTwo(t *testing.T) {
	store, err := Open(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	store.Add("one")
	store.Sync()
	n := 1
	n, err = store.Count()
	if err != nil || n != 1 {
		t.Fatalf("count %d %v", n, err)
	}
}
"##), ("store.go", r##"package srv

type Store struct{}

type Server struct{}

func Open(dir string) (*Store, error) { return nil, nil }
func New(s *Store) (*Server, error) { return nil, nil }
func (s *Store) Add(name string) {}
func (s *Store) Sync() {}
func (s *Store) Count() (int, error) { return 0, nil }
func (s *Server) Close() {}
func (s *Server) ServeHTTP(w http.ResponseWriter, r *http.Request) {}
func (s *Store) Flush() error { return nil }
"##)]) {
        let new = &new.get("a_test.go").cloned().unwrap_or_default();
        assert!(new.matches("store, err := Open(").count() == 2, "{new}");
    }
    // The closure is still passed over.
    let new = &fixed(&[("a_test.go", r##"package srv

import (
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

func TestPush(t *testing.T) {
	srv := New()
	defer srv.Close()
	push := func(body string) *httptest.ResponseRecorder {
		t.Helper()
		rec := httptest.NewRecorder()
		req := httptest.NewRequest(http.MethodPost, "/push", strings.NewReader(body))
		req.Header.Set("Authorization", "Bearer x")
		srv.ServeHTTP(rec, req)
		return rec
	}
	if push("a").Code != 200 {
		t.Fatal("a")
	}
}

func TestPull(t *testing.T) {
	srv := New()
	defer srv.Close()
	push := func(body string) *httptest.ResponseRecorder {
		t.Helper()
		rec := httptest.NewRecorder()
		req := httptest.NewRequest(http.MethodPost, "/push", strings.NewReader(body))
		req.Header.Set("Authorization", "Bearer x")
		srv.ServeHTTP(rec, req)
		t.Log(rec.Code, srv)
		srv.Close()
		return rec
	}
	for _, name := range []string{"b", "c", "d"} {
		rec := push(name)
		t.Log(name, rec.Body.String())
		if strings.Contains(rec.Body.String(), name) {
			t.Error(name)
		}
	}
}
"##), ("store.go", r##"package srv

import "net/http"

type Server struct{}

func New() *Server { return nil }
func (s *Server) ServeHTTP(w http.ResponseWriter, r *http.Request) {}
func (s *Server) Close() {}
"##)]).unwrap()["a_test.go"];
    assert_eq!(new.matches("t.Helper()\n").count(), 3, "{new}");
}

/// Filled by the first who calls, for both.
#[test]
fn a_static_filled_with_what_differs_stays() {
    if let Ok(new) = fixed(&[("src/lib.rs", r##"use std::sync::OnceLock;

pub fn media(doc: &Html) -> Vec<String> {
    static CELL: OnceLock<Selector> = OnceLock::new();
    let chosen = CELL.get_or_init(|| Selector::parse("a.media").expect("a selector"));
    let mut out = Vec::new();
    for e in doc.select(chosen) {
        out.push(e.text().trim().to_owned());
    }
    out.sort();
    out
}

pub fn links(doc: &Html) -> Vec<String> {
    static CELL: OnceLock<Selector> = OnceLock::new();
    let chosen = CELL.get_or_init(|| Selector::parse("a.link").expect("a selector"));
    let mut out = Vec::new();
    for e in doc.select(chosen) {
        out.push(e.text().trim().to_owned());
    }
    out.sort();
    out
}
"##)]) {
        let new = &new.get("src/lib.rs").cloned().unwrap_or_default();
        assert!(new.matches("parse(\"a.media\")").count() == 1 && new.matches("parse(\"a.link\")").count() == 1, "{new}");
    }
    let new = &fixed(&[("src/lib.rs", r##"use std::sync::OnceLock;

pub fn media(doc: &Html) -> Vec<String> {
    static CELL: OnceLock<Selector> = OnceLock::new();
    let chosen = CELL.get_or_init(|| Selector::parse("a.media").expect("a selector"));
    let mut out = Vec::new();
    for e in doc.select(chosen) {
        out.push(e.text().trim().to_owned());
    }
    out.dedup();
    out
}

pub fn links(doc: &Html) -> Vec<String> {
    static CELL: OnceLock<Selector> = OnceLock::new();
    let chosen = CELL.get_or_init(|| Selector::parse("a.media").expect("a selector"));
    let mut out = Vec::new();
    for e in doc.select(chosen) {
        out.push(e.text().trim().to_owned());
    }
    out.sort();
    out
}
"##)]).unwrap()["src/lib.rs"];
    assert_eq!(new.matches("static CELL").count(), 1, "{new}");
    // In a macro too; and what says its line is doubted, not refused: one line for all places.
    if let Ok(new) = fixed(&[("a.cc", r##"#include <cstdio>
#define REAL(name) static fn_t real_##name = (fn_t)dlsym(RTLD_NEXT, #name)
#define CHECK_AT(x) report(x, __FILE__, __LINE__)

int first(int a, int b) {
    REAL(open);
    int n = a * 3 + b;
    log_it("open", n);
    n += count(a, b);
    n -= spare(b);
    return real_open(n);
}

int second(int a, int b) {
    REAL(open);
    int n = a * 3 + b;
    log_it("open", n);
    n += count(a, b);
    n -= spare(b);
    return real_open(n) + 1;
}

void third(int a, int b) {
    int n = a * 5 + b;
    CHECK_AT(n > 4);
    n += weigh(a, b);
    store(n, a);
    store(n, b);
    finish(a);
}

void fourth(int a, int b) {
    int n = a * 5 + b;
    CHECK_AT(n > 4);
    n += weigh(a, b);
    store(n, a);
    store(n, b);
    start(b);
}
"##)]) {
        let new = &new.get("a.cc").cloned().unwrap_or_default();
        assert!(new.matches("    REAL(open);").count() == 2 && new.matches("    CHECK_AT(n > 4);").count() == 1, "{new}");
    }
}

/// `ASSERT_TRUE` only leaves the function it is written in.
#[test]
fn a_check_that_ends_the_test_stays_in_it() {
    if let Ok(new) = fixed(&[("a_test.cc", r##"#include <gtest/gtest.h>

TEST(Shell, Opens) {
    open_shell();
    ASSERT_TRUE(ready("ls"));
    ASSERT_FALSE(failed("ls"));
    write_to("ls", 3);
    flush_all("ls");
    EXPECT_EQ(lines("ls"), 3);
    wait_for("end");
    EXPECT_EQ(count(), 3);
}

TEST(Shell, Closes) {
    ASSERT_TRUE(ready("ls"));
    ASSERT_FALSE(failed("ls"));
    write_to("ls", 3);
    flush_all("ls");
    EXPECT_EQ(lines("ls"), 3);
    wait_for("end");
    close_shell();
    EXPECT_TRUE(closed());
}
"##)]) {
        let new = &new.get("a_test.cc").cloned().unwrap_or_default();
        assert!(new.matches("ASSERT_TRUE(").count() == 2, "{new}");
    }
    // Nothing follows: the test ends as before.
    let new = &fixed(&[("a_test.cc", r##"#include <gtest/gtest.h>

TEST(Shell, Opens) {
    open_shell();
    write_to("ls", 3);
    flush_all("ls");
    wait_for("end");
    EXPECT_EQ(lines("ls"), 3);
    ASSERT_TRUE(ready("ls"));
    ASSERT_FALSE(failed("ls"));
}

TEST(Shell, Closes) {
    close_shell();
    write_to("ls", 3);
    flush_all("ls");
    wait_for("end");
    EXPECT_EQ(lines("ls"), 3);
    ASSERT_TRUE(ready("ls"));
    ASSERT_FALSE(failed("ls"));
}
"##)]).unwrap()["a_test.cc"];
    assert_eq!(new.matches("ASSERT_TRUE(").count(), 1, "{new}");
}

#[test]
fn what_the_compiler_is_told_of_a_function_is_not_lost() {
    if let Ok(new) = fixed(&[("a.cc", r##"#include <cmath>
#define VOLT_INLINE_FUNCTION inline __attribute__((always_inline))

VOLT_INLINE_FUNCTION int orient(const double* a, const double* b) {
    double x = a[0] * b[1] - a[1] * b[0];
    double y = a[1] * b[2] - a[2] * b[1];
    double z = a[2] * b[0] - a[0] * b[2];
    double n = x * x + y * y + z * z;
    double w = std::sqrt(n) * 0.5;
    if (w > 1.0) return 1;
    return 0;
}

VOLT_INLINE_FUNCTION int turned(const double* a, const double* b) {
    double x = a[0] * b[1] - a[1] * b[0];
    double y = a[1] * b[2] - a[2] * b[1];
    double z = a[2] * b[0] - a[0] * b[2];
    double n = x * x + y * y + z * z;
    double w = std::sqrt(n) * 0.5;
    if (w < 0.1) return 5;
    return 4;
}
"##)]) {
        let new = &new.get("a.cc").cloned().unwrap_or_default();
        assert!(new.matches("VOLT_INLINE_FUNCTION int").count() == 2 && new.contains("VOLT_INLINE_FUNCTION static double"), "{new}");
    }
    // The macro names `c`, that no word of the code says.
    if let Ok(new) = fixed(&[("a.cc", r##"#define Split(a, hi, lo) c = 3.0 * (a); hi = c - (c - (a)); lo = (a) - hi

double one(double a, double b) {
    record(a, b);
    record(b, a);
    record(a, a);
    record(b, b);
    double c = 0;
    double hi, lo;
    Split(a, hi, lo);
    return hi * 2;
}

double two(double a, double b) {
    record(a, b);
    record(b, a);
    record(a, a);
    record(b, b);
    double c = 0;
    double hi, lo;
    Split(b, hi, lo);
    return lo * 3;
}
"##)]) {
        let new = &new.get("a.cc").cloned().unwrap_or_default();
        assert!(new.matches("double c = 0;").count() == 2, "{new}");
    }
}

/// A `static` of its own at each place, filled from what differs: one state for all.
#[test]
fn a_static_filled_differently_stays() {
    let why = fixed(&[("a.rs", r##"
use std::sync::OnceLock;
struct Sel;
impl Sel { fn parse(s: &str) -> Result<Sel, String> { Ok(Sel) } }
fn visible(html: &str) -> bool {
    let document = html.len();
    static MEDIA: OnceLock<Sel> = OnceLock::new();
    let make = || Sel::parse("img, table, hr").expect("visible");
    let media = MEDIA.get_or_init(make);
    media_count(&document, media) > 0
}
fn quoted(html: &str) -> bool {
    let document = html.len();
    static MEDIA: OnceLock<Sel> = OnceLock::new();
    let make = || Sel::parse("img, table").expect("quoted");
    let media = MEDIA.get_or_init(make);
    media_count(&document, media) > 0
}
fn media_count(n: &usize, s: &Sel) -> usize { *n }
"##)]).unwrap_err();
    assert!(why.contains("fills a `static`"), "{why}");
    // The same values at every place are one value.
    let new = one("a.rs", r##"
use std::sync::OnceLock;
struct Sel;
impl Sel { fn parse(s: &str) -> Result<Sel, String> { Ok(Sel) } }
fn visible(html: &str) -> bool {
    let document = html.len();
    static MEDIA: OnceLock<Sel> = OnceLock::new();
    let make = || Sel::parse("img, table, hr").expect("visible");
    let media = MEDIA.get_or_init(make);
    media_count(&document, media) > 0
}
fn quoted(html: &str) -> bool {
    let document = html.len();
    static MEDIA: OnceLock<Sel> = OnceLock::new();
    let make = || Sel::parse("img, table, hr").expect("visible");
    let media = MEDIA.get_or_init(make);
    media_count(&document, media) > 0
}
fn media_count(n: &usize, s: &Sel) -> usize { *n }
"##);
    assert_eq!(new.matches("static MEDIA").count(), 1, "{new}");
}

/// `REAL("cuCtxDetach", …)` keeps a `static` function of its own at each place.
#[test]
fn a_macro_that_keeps_a_static_stays() {
    let why = fixed(&[("a.cpp", r##"
#define REAL(name, T) static T (*fn)(T) = lookup(name)
using Ctx = int;
int lookup(const char *name);
void forget(Ctx ctx);
CUresult w_destroy(Ctx ctx) {
  REAL("cuCtxDestroy", Ctx);
  CUresult r = fn(ctx);
  if (r == 0) {
    forget(ctx);
    cleanup(ctx);
  }
  return r;
}
CUresult w_detach(Ctx ctx) {
  REAL("cuCtxDetach", Ctx);
  CUresult r = fn(ctx);
  if (r == 0) {
    forget(ctx);
    cleanup(ctx);
  }
  return r;
}
"##)]).unwrap_err();
    assert!(why.contains("keeps a `static`"), "{why}");
    // The same value at every place: the two are one function.
    let new = one("a.cpp", r##"
#define REAL(name, T) static T (*fn)(T) = lookup(name)
using Ctx = int;
int lookup(const char *name);
void forget(Ctx ctx);
CUresult w_destroy(Ctx ctx) {
  REAL("cuCtxDestroy", Ctx);
  CUresult r = fn(ctx);
  if (r == 0) {
    forget(ctx);
    cleanup(ctx);
  }
  return r;
}
CUresult w_destroy_again(Ctx ctx) {
  REAL("cuCtxDestroy", Ctx);
  CUresult r = fn(ctx);
  if (r == 0) {
    forget(ctx);
    cleanup(ctx);
  }
  return r;
}
"##);
    assert_eq!(new.matches("REAL(\"cuCtxDestroy\", Ctx);").count(), 1, "{new}");
}

/// `ASSERT_*` followed by more of the test: in a helper it would only leave the helper.
#[test]
fn an_assert_followed_by_more_of_the_test_stays() {
    let why = fixed(&[("a.cpp", r##"
#include <optional>
void step_one() {}
void test_a() {
    auto app = make_app();
    app->start();
    std::optional<int> answered;
    ASSERT_TRUE(answered);
    ASSERT_FALSE(*answered);
    EXPECT_EQ(answered->value(), 3);
    auto step = app->press("fail");
    step_one();
}
void test_b() {
    auto app = make_app();
    app->start();
    app->press("cancel");
    app->press("again");
    std::optional<int> after;
    ASSERT_TRUE(after);
    ASSERT_FALSE(*after);
    EXPECT_EQ(after->value(), 3);
    auto step = app->run_for(50);
    step_one();
}
"##)]).unwrap_err();
    assert!(why.contains("would end the new function"), "{why}");
    // At the end of the test, leaving the helper leaves the test.
    let new = one("a.cpp", r##"
#include <optional>
void test_a() {
    auto app = make_app();
    app->start();
    app->press("cancel");
    app->press("again");
    std::optional<int> answered;
    ASSERT_TRUE(answered);
    EXPECT_EQ(answered->value(), 3);
}
void test_b() {
    auto app = make_app();
    app->start();
    app->press("cancel");
    app->press("again");
    std::optional<int> after;
    ASSERT_TRUE(after);
    EXPECT_EQ(after->value(), 3);
}
"##);
    assert_eq!(new.matches("ASSERT_TRUE(").count(), 1, "{new}");
}

/// `EXPECT_TRUE(sent(3))`: every place would tell the line of the new function.
#[test]
fn an_expect_that_says_the_line_is_doubted() {
    let test = |name: &str, frame: u32| format!("void {name}() {{\n    EXPECT_TRUE(sent({frame}));\n    expect_answer(4);\n    close_it();\n    step_one();\n    step_one();\n    step_one();\n}}\n\n");
    let rest = "bool sent(int frame) { return frame > 1; }\nvoid expect_answer(int n) {}\nvoid close_it() {}\nvoid step_one() {}\n";
    let said = doubts(&[("a.cpp", &format!("{rest}{}{}", test("first", 3), test("second", 5)))]);
    assert!(said.iter().any(|d| d.contains("tells a failure by its line")), "{said:?}");
    let said = doubts(&[("a.cpp", &format!("{rest}{}{}", test("first", 3), test("second", 3)))]);
    assert!(!said.iter().any(|d| d.contains("tells a failure by its line")), "{said:?}");
}

/// A helper for a test begins with `t.Helper()`, or failures name the helper.
#[test]
fn a_helper_for_a_test_marks_itself_helper() {
    let source = r##"package example

import (
	"path/filepath"
	"testing"
)

func TestOne(t *testing.T) {
	store, err := OpenStore(filepath.Join(t.TempDir(), "hub.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = store.Close() })
	h := New(Config{}, store)
	srv, err := store.CreateServer("edge")
	if err != nil {
		t.Fatal(err)
	}
	_ = h
	_ = srv
}

func TestTwo(t *testing.T) {
	store, err := OpenStore(filepath.Join(t.TempDir(), "hub.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = store.Close() })
	cases := []string{"parked", "full"}
	for _, name := range cases {
		t.Run(name, func(t *testing.T) {
			h := New(Config{SampleEvery: 1}, store)
			_ = h
		})
	}
}

type Store struct{ Path string }

func OpenStore(path string) (*Store, error) { return &Store{Path: path}, nil }
func (s *Store) Close() error { return nil }
func (s *Store) CreateServer(name string) (string, error) { return name, nil }

type Config struct{ SampleEvery int }

func New(c Config, s *Store) int { return c.SampleEvery }
"##;
    let new = one("a_test.go", source);
    assert_eq!(new.matches("t.Helper()").count(), 1, "{new}");
}

/// A private method of an interface needs Java 9: before, it is only `static`.
#[test]
fn a_private_interface_method_needs_java_9() {
    let pom = |level: &str| format!("<project><properties><maven.compiler.release>{level}</maven.compiler.release></properties></project>\n");
    let names = |name: &str| format!("    static String {name}() {{\n        StringBuilder out = new StringBuilder();\n        out.append(\"a\");\n        out.append(\"b\");\n        out.append(\"c\");\n        out.append(\"d\");\n        out.append(\"e\");\n        return out.append(\"{name}\").toString();\n    }}\n\n");
    let code = format!("interface Base {{\n{}{}    String all();\n}}\n", names("pyramids"), names("nested"));
    let new = fixed(&[("pom.xml", &pom("8")), ("Base.java", &code)]).unwrap();
    assert!(!new["Base.java"].contains("private") && new["Base.java"].matches("append(\"c\")").count() == 1, "{}", new["Base.java"]);
    let new = fixed(&[("pom.xml", &pom("17")), ("Base.java", &code)]).unwrap();
    assert!(new["Base.java"].contains("private static String"), "{}", new["Base.java"]);
}

/// A method a page calls by its name cannot be removed for another that does the same work.
#[test]
fn a_method_a_page_calls_by_name_stays() {
    let xaml = "<Window><TextBox KeyDown=\"SearchType_KeyDown\" /></Window>\n";
    let code = r##"using System.Windows;
class W {
    private void Keywords_KeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key != Key.Enter) return;
        Search_Click(SearchButton, new RoutedEventArgs());
        e.Handled = true;
        Log();
    }
    private void SearchType_KeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key != Key.Enter) return;
        Search_Click(SearchButton, new RoutedEventArgs());
        e.Handled = true;
        Log();
    }
    void Search_Click(object s, RoutedEventArgs e) {}
    void Log() {}
    object SearchButton;
}
"##;
    let new = fixed(&[("Views/A.xaml", xaml), ("Views/A.xaml.cs", code)]).unwrap();
    assert!(new["Views/A.xaml.cs"].contains("void SearchType_KeyDown(object sender, KeyEventArgs e)"), "{}", new["Views/A.xaml.cs"]);
    // Without the page, one of the two goes.
    let new = fixed(&[("Views/A.xaml.cs", code)]).unwrap();
    assert_eq!(new["Views/A.xaml.cs"].matches("KeyDown(object sender, KeyEventArgs e)").count(), 1, "{}", new["Views/A.xaml.cs"]);
}

/// `ArgumentException(…, nameof(email))` where the helper's parameter is called `password`.
#[test]
fn an_exception_name_that_differs_stays() {
    let code = r##"using System;
using System.Threading.Tasks;
class Conn {
    static string T(string s) { return s; }
    public async Task LoginAsync(string username, string password)
    {
        if (string.IsNullOrWhiteSpace(username)) throw new ArgumentException(T("user required"), nameof(username));
        if (string.IsNullOrWhiteSpace(password)) throw new ArgumentException(T("password required"), nameof(password));
        using var client = Create(password);
        await client.PostAsync("/api/login", username);
        Log(username);
    }
    public async Task SignupAsync(string username, string email, string password)
    {
        if (string.IsNullOrWhiteSpace(username)) throw new ArgumentException(T("user required"), nameof(username));
        if (string.IsNullOrWhiteSpace(email)) throw new ArgumentException(T("email required"), nameof(email));
        if (string.IsNullOrWhiteSpace(password)) throw new ArgumentException(T("password required"), nameof(password));
        using var client = Create(password);
        await client.PostAsync("/api/signup", username);
        Log(email);
    }
    static object Create(string p) { return new object(); }
    static void Send(string u, string p) {}
    static void Log(string s) {}
}
"##;
    let why = fixed(&[("a.cs", code)]).unwrap_err();
    assert!(why.contains("an exception names"), "{why}");
    // The same name at every place: the new function may name it.
    let method = |name: &str| format!("    public void {name}(string username, string password)\n    {{\n        if (string.IsNullOrWhiteSpace(username)) throw new ArgumentException(\"user required\", nameof(username));\n        if (string.IsNullOrWhiteSpace(password)) throw new ArgumentException(\"password required\", nameof(password));\n        Log(username.Trim());\n        Log(password.Trim());\n        Log(username + password);\n        {name}Now();\n    }}\n\n");
    match fixed(&[("a.cs", &format!("using System;\n\nclass Conn {{\n{}{}    static void Log(string s) {{}}\n    void LoginNow() {{}}\n    void SignupNow() {{}}\n}}\n", method("Login"), method("Signup")))]) {
        Ok(new) => assert_eq!(new["a.cs"].matches("nameof(password)").count(), 1, "{}", new["a.cs"]),
        Err(why) => assert!(!why.contains("exception"), "{why}"),
    }
}

/// `body.messages.into_iter()` where the helper is given `&body`.
#[test]
fn into_iter_on_a_field_of_a_borrow_stays() {
    let why = fixed(&[("a.rs", r##"
struct Msg { id: String }
struct Resp { messages: Vec<Msg>, next: Option<String> }
fn fetch_a(label: &str) -> Vec<String> {
    let body: Resp = load(label);
    let ids: Vec<String> = body
        .messages
        .into_iter()
        .map(|message| message.id)
        .collect();
    let next = body.next.map(|t| format!("{label}|{t}"));
    finish(ids, next)
}
fn fetch_b(label: &str) -> Vec<String> {
    let body: Resp = load(label);
    let ids: Vec<String> = body
        .messages
        .into_iter()
        .map(|message| message.id)
        .collect();
    finish(ids, None)
}
fn fetch_c(q: &str) -> Vec<String> {
    let resp: Resp = fetch2(q);
    let ids: Vec<String> = resp
        .messages
        .into_iter()
        .map(|message| message.id)
        .collect();
    finish(ids, None)
}
fn load(s: &str) -> Resp { Resp { messages: vec![], next: None } }
fn fetch2(s: &str) -> Resp { Resp { messages: vec![], next: None } }
fn finish(ids: Vec<String>, next: Option<String>) -> Vec<String> { let _ = next; ids }
"##)]).unwrap_err();
    assert!(why.contains("moves a field"), "{why}");
    // Made by the new function itself, it may be taken apart there.
    let fetch = |name: &str| format!("fn fetch_{name}(label: &str) -> Vec<String> {{\n    let body: Resp = load(label);\n    let ids: Vec<String> = body\n        .messages\n        .into_iter()\n        .map(|m| m.id)\n        .collect();\n    finish_{name}(ids)\n}}\n\n");
    let rest = "struct Msg { id: String }\n\nstruct Resp { messages: Vec<Msg> }\n\nfn load(s: &str) -> Resp {\n    Resp { messages: vec![Msg { id: s.into() }] }\n}\n\nfn finish_a(ids: Vec<String>) -> Vec<String> {\n    ids\n}\n\nfn finish_b(ids: Vec<String>) -> Vec<String> {\n    ids[1..].to_vec()\n}\n\n";
    match fixed(&[("a.rs", &format!("{rest}{}{}", fetch("a"), fetch("b")))]) {
        Ok(new) => assert_eq!(new["a.rs"].matches(".into_iter()").count(), 1, "{}", new["a.rs"]),
        Err(why) => assert!(!why.contains("moves a field"), "{why}"),
    }
}

/// `&mut EscalatingPolicy`: the type wants its arguments written.
#[test]
fn a_bare_generic_type_stays() {
    let why = fixed(&[("a.rs", r##"
struct Stub(u32);
struct EscalatingPolicy<A, B> { a: A, b: Option<B>, calls: u32 }
impl<A, B> EscalatingPolicy<A, B> {
    fn new(a: A, b: Option<B>) -> Self { EscalatingPolicy { a, b, calls: 0 } }
    fn decide(&mut self, s: &str) -> u32 { self.calls += 1; s.len() as u32 }
    fn calls(&self) -> u32 { self.calls }
}
fn case_a() {
    let space = space();
    let fallback = Stub::new(1);
    let mut policy = EscalatingPolicy::new(Stub::new(2), Some(fallback));
    let outcome = policy.decide(&space, "anything");
    assert!(outcome > 0);
    assert_eq!(policy.calls(), 0);
    log_space(&space);
}
fn case_b() {
    let space = space();
    let note = "other tail";
    let mut policy = EscalatingPolicy::<Stub, Stub>::new(Stub::new(2), None);
    let outcome = policy.decide(&space, "anything");
    assert!(outcome > 0);
    assert_eq!(policy.calls(), 1);
    log_space(&space);
    log_note(note);
}
impl Stub { fn new(v: u32) -> Stub { Stub(v) } }
fn space() -> String { String::new() }
fn log_space(s: &String) {}
fn log_note(s: &str) {}
"##)]).unwrap_err();
    assert!(why.contains("needs its type arguments"), "{why}");
    // A type with no arguments to write.
    let new = one("a.rs", r##"
struct Policy { calls: u32 }
impl Policy {
    fn new() -> Self { Policy { calls: 0 } }
    fn decide(&mut self, s: &str) -> u32 { self.calls += 1; s.len() as u32 }
    fn calls(&self) -> u32 { self.calls }
}
fn case_a() {
    let space = space();
    let mut policy = Policy::new();
    let outcome = policy.decide(&space, "anything");
    assert!(outcome > 0);
    assert_eq!(policy.calls(), 0);
    log_space(&space);
}
fn case_b() {
    let space = space();
    let note = "other tail";
    let mut policy = Policy::new();
    let outcome = policy.decide(&space, "anything");
    assert!(outcome > 0);
    assert_eq!(policy.calls(), 1);
    log_space(&space);
    log_note(note);
}
fn space() -> String { String::new() }
fn log_space(s: &String) {}
fn log_note(s: &str) {}
"##);
    assert_eq!(new.matches("fn decide").count(), 1, "{new}");
}

/// A closure borrowing what differs, given to what wants `'static`.
#[test]
fn a_closure_borrowing_for_a_static_stays() {
    let why = fixed(&[("a.rs", r##"
struct Server;
impl Server { fn start<F: Fn() -> u32 + 'static>(f: F) -> u32 { f() } }
fn case_a() {
    let fixture = Fixture::new();
    let digest = fixture.digest();
    let basic = Server::start(|| header("Basic realm"));
    assert_eq!(basic, 3);
    deploy(&basic, &digest);
    announce(&basic);
}
fn case_b() {
    let fixture = Fixture::new();
    let other = fixture.other();
    let digest = fixture.digest();
    let file_realm = Server::start(|| header("Bearer file"));
    assert_eq!(file_realm, 3);
    deploy(&file_realm, &digest);
    announce(&file_realm);
    log_other(&other);
}
struct Fixture;
impl Fixture { fn new() -> Fixture { Fixture } fn digest(&self) -> u32 { 1 } fn other(&self) -> u32 { 2 } }
fn header(s: &str) -> u32 { s.len() as u32 }
fn deploy(x: &u32, d: &u32) {}
fn announce(x: &u32) {}
fn log_other(x: &u32) {}
"##)]).unwrap_err();
    assert!(why.contains("lives for ever"), "{why}");
    // Given to one that calls it there and then: borrowing is enough.
    let new = one("a.rs", r##"
struct Server;
impl Server { fn start<F: Fn() -> u32>(f: F) -> u32 { f() } }
fn case_a() {
    let fixture = Fixture::new();
    let digest = fixture.digest();
    let basic = Server::start(|| header("Basic realm"));
    assert_eq!(basic, 3);
    deploy(&basic, &digest);
    announce(&basic);
}
fn case_b() {
    let fixture = Fixture::new();
    let other = fixture.other();
    let digest = fixture.digest();
    let file_realm = Server::start(|| header("Bearer file"));
    assert_eq!(file_realm, 3);
    deploy(&file_realm, &digest);
    announce(&file_realm);
    log_other(&other);
}
struct Fixture;
impl Fixture { fn new() -> Fixture { Fixture } fn digest(&self) -> u32 { 1 } fn other(&self) -> u32 { 2 } }
fn header(s: &str) -> u32 { s.len() as u32 }
fn deploy(x: &u32, d: &u32) {}
fn announce(x: &u32) {}
fn log_other(x: &u32) {}
"##);
    assert_eq!(new.matches("Server::start(").count(), 1, "{new}");
}

/// `let tags = …entry(…).or_default()` still borrowed where the new function is called.
#[test]
fn a_borrowed_entry_across_a_call_stays() {
    let why = fixed(&[("a.rs", r##"
use std::collections::HashMap;
struct Settings { cols: Vec<u32> }
impl Settings { fn cols_for(&self, id: &u32) -> Vec<u32> { self.cols.clone() } }
struct Kanban;
impl Kanban {
    fn ensure(&mut self, id: &u32, cols: &Vec<u32>) {}
    fn set_tags(&mut self, id: &u32, tags: &Vec<u32>) {}
    fn add_column(&mut self, id: &u32, tag: &u32) {}
    fn mark_loading(&mut self, id: &u32) {}
}
struct App { settings: Settings, kanban: Kanban, tags_by_account: HashMap<u32, Vec<u32>>, loading: Vec<u32> }
impl App {
    fn on_tags(&mut self, account_id: u32, tags: Vec<u32>) {
        self.loading.retain(|a| *a != account_id);
        self.tags_by_account.insert(account_id.clone(), tags.clone());
        let columns = self
            .settings
            .cols_for(&account_id);
        self.kanban.ensure(&account_id, &columns);
        self.kanban.set_tags(&account_id, &tags);
        self.kanban.add_column(&account_id, &0);
        self.kanban.mark_loading(&account_id);
    }
    fn on_tag_created(&mut self, account_id: u32, tag: u32) {
        let tags = self.tags_by_account.entry(account_id.clone()).or_default();
        tags.push(tag.clone());
        let configured_columns = self
            .settings
            .cols_for(&account_id);
        self.kanban.ensure(&account_id, &configured_columns);
        self.kanban.set_tags(&account_id, &tags.clone());
        self.kanban.add_column(&account_id, &tag);
        self.kanban.mark_loading(&account_id);
    }
}
"##)]).unwrap_err();
    assert!(why.contains("borrows `self` until after the call"), "{why}");
    // The borrow is given to the new function and ends there.
    let why = fixed(&[("a.rs", r##"
use std::collections::HashMap;
struct Settings { cols: Vec<u32> }
impl Settings { fn cols_for(&self, id: &u32) -> Vec<u32> { self.cols.clone() } }
struct Kanban;
impl Kanban {
    fn ensure(&mut self, id: &u32, cols: &Vec<u32>) {}
    fn set_tags(&mut self, id: &u32, tags: &Vec<u32>) {}
    fn add_column(&mut self, id: &u32, tag: &u32) {}
    fn mark_loading(&mut self, id: &u32) {}
}
struct App { settings: Settings, kanban: Kanban, tags_by_account: HashMap<u32, Vec<u32>>, loading: Vec<u32> }
impl App {
    fn on_tags(&mut self, account_id: u32, tags: Vec<u32>) {
        self.loading.retain(|a| *a != account_id);
        self.tags_by_account.insert(account_id.clone(), tags.clone());
        let columns = self
            .settings
            .cols_for(&account_id);
        self.kanban.ensure(&account_id, &columns);
        self.kanban.set_tags(&account_id, &tags);
        self.kanban.add_column(&account_id, &0);
        self.kanban.mark_loading(&account_id);
    }
    fn on_tag_created(&mut self, account_id: u32, tag: u32) {
        let tags = self.tags_by_account.entry(account_id.clone()).or_default();
        tags.push(tag.clone());
        let configured_columns = self
            .settings
            .cols_for(&account_id);
        self.kanban.ensure(&account_id, &configured_columns);
        self.kanban.set_tags(&account_id, &tags.clone());
        self.kanban.add_column(&account_id, &tag);
        self.kanban.mark_loading(&account_id);
    }
    fn on_tag_deleted(&mut self, account_id: u32, tag: u32) {
        let tags = self.tags_by_account.entry(account_id.clone()).or_default();
        tags.retain(|t| *t != tag);
        let configured_columns = self
            .settings
            .cols_for(&account_id);
        self.kanban.ensure(&account_id, &configured_columns);
        self.kanban.set_tags(&account_id, &tags.clone());
        self.kanban.mark_loading(&account_id);
    }
    fn on_tag_renamed(&mut self, account_id: u32, tag: u32) {
        let tags = self.tags_by_account.entry(account_id.clone()).or_default();
        tags.push(tag * 2);
        let configured_columns = self
            .settings
            .cols_for(&account_id);
        self.kanban.ensure(&account_id, &configured_columns);
        self.kanban.set_tags(&account_id, &tags.clone());
        self.kanban.add_column(&account_id, &tag);
    }
}
"##)]).unwrap_err();
    assert!(why.contains("borrows `self`"), "{why}");
}

/// `template <…>` above a function is that function's, not the new one's.
#[test]
fn a_template_stays_with_its_function() {
    let new = one("a.hpp", r##"#pragma once
#define Two_Product(a, b, x, y) { double t = a * b; x = t; y = a - b; }
template <typename PointT>
ATTRIBUTE_NO_SANITIZE_ADDRESS
double orientadapt(std::array<PointT, 4> const& points, double permanent)
{
    double pa[3], pb[3];
    double _i, _j;
    Two_Product(pa[0], pb[0], _i, _j);
    Two_Product(_i, _j, _i, _j);
    return permanent + _i + points[0].x;
}
template <typename PointT>
ATTRIBUTE_NO_SANITIZE_ADDRESS
double insphereadapt(std::array<PointT, 4> const& points, double permanent)
{
    double pa[3], pb[3];
    double _i, _j;
    Two_Product(pa[0], pb[0], _i, _j);
    Two_Product(_i, _j, _i, _j);
    return permanent + _i + points[1].x;
}
"##);
    assert!(["orientadapt", "insphereadapt"].iter().all(|f| new.contains(&format!("template <typename PointT>\nATTRIBUTE_NO_SANITIZE_ADDRESS\ndouble {f}("))), "{new}");
    let marked = |name: &str| format!("template <typename PointT>\nATTRIBUTE_NO_SANITIZE_ADDRESS\ndouble {name}(PointT const& p, double w)\n{{\n    record(w);\n    record(w * 2);\n    record(w * 3);\n    record(w * 4);\n    record(w * 5);\n    return p.{name};\n}}\n");
    if let Ok(new) = fixed(&[("b.hpp", &format!("#pragma once\nvoid record(double w);\n{}{}", marked("one"), marked("two")))]) {
        let new = &new["b.hpp"];
        assert!(["one", "two"].iter().all(|f| new.contains(&format!("template <typename PointT>\nATTRIBUTE_NO_SANITIZE_ADDRESS\ndouble {f}("))), "{new}");
    }
}

/// A macro that names caller variables after the cut.
#[test]
fn a_macro_naming_caller_variables_stays() {
    let why = fixed(&[("a.hpp", r##"#pragma once
#define Two_Product(a, b, x, y) { x = a * b; bvirt = x; avirt = a; bround = b; around = y; err1 = avirt; err2 = bround; err3 = around; bvirt = err1; }
template <typename PointT>
ATTRIBUTE_NO_SANITIZE_ADDRESS
double orientadapt(std::array<PointT, 4> const& points, double permanent)
{
    double pa[3], pb[3];
    double bvirt;
    double avirt, bround, around;
    double err1, err2, err3;
    double _i, _j, _k;
    Two_Product(pa[0], pb[0], _i, _j);
    Two_Product(_i, _j, _k, _i);
    return permanent + _k + points[0].x;
}
template <typename PointT>
ATTRIBUTE_NO_SANITIZE_ADDRESS
double insphereadapt(std::array<PointT, 4> const& points, double permanent)
{
    double bvirt;
    double avirt, bround, around;
    double err1, err2, err3;
    double _i, _j;
    Two_Product(points[0].x, points[1].x, _i, _j);
    Two_Product(_i, _j, _i, _j);
    return permanent + _j + points[1].x;
}
"##)]).unwrap_err();
    assert!(why.contains("names `around` after it"), "{why}");
}

/// A statement before the cut, on its line, is not part of the cut.
#[test]
fn a_statement_before_the_cut_on_its_line_stays() {
    let new = one("a.cs", r##"using System;
class T {
    static float Max(float a, float b) { return Math.Max(a, b); }
    static float Dist(float a, float b) { return a - b; }
    static void RunA() {
        var bent = Capture(1);
        float at = 1f, lastAt = 0f;
        if (bent != null)
        {
            float socketMove = Dist(at, lastAt), meshMove = 0f;
            for (int i = 0; i < 3; i++)
                if (bent[i] > 0.5f) meshMove = Max(meshMove, bent[i]);
            if (socketMove > 1e-6f && meshMove > 0.5e-3f)
                Log(meshMove);
        }
    }
    static void RunB() {
        PrepareB(); var bent = Capture(2);
        float at = 2f, lastAt = 1f;
        if (bent != null)
        {
            float socketMove = Dist(at, lastAt), meshMove = 0f;
            for (int i = 0; i < 3; i++)
                if (bent[i] > 0.5f) meshMove = Max(meshMove, bent[i]);
            if (socketMove > 1e-6f && meshMove > 0.5e-3f)
                Log(meshMove);
        }
    }
    static float[] Capture(int r) { return new float[3]; }
    static void PrepareB() {}
    static void Log(float x) {}
}
"##);
    assert_eq!(new.matches("PrepareB();").count(), 1, "{new}");
}

/// A local declared in the cut and read after it: never.
#[test]
fn a_local_read_after_the_cut_stays() {
    let why = fixed(&[("a.cs", r##"using System;
class T {
    static float Max(float a, float b) { return Math.Max(a, b); }
    static float Dist(float a, float b) { return a - b; }
    static void Run() {
        int n = 3;
        float Moved(float[] got, float[] rest)
        {
            float worst = 0f;
            for (int i = 0; i < n; i++)
                if (got[i] > 0.5f && rest[i] > 0.5f) worst = Max(worst, got[i] - rest[i]);
            return worst;
        }
        var moved = Moved(new float[3], new float[3]);
        Log(moved);
        float jump = 0f;
        for (int r = 0; r < 2; r++)
        {
            var bent = Capture(r);
            if (r > 0)
            {
                float d = 0f;
                for (int i = 0; i < n; i++)
                    if (bent[i] > 0.5f) d = Max(d, bent[i]);
                if (d > jump) { jump = d; }
            }
            float socketMove = Dist(r, r + 1), meshMove = 0f;
            for (int i = 0; i < n; i++)
                if (bent[i] > 0.5f) meshMove = Max(meshMove, bent[i]);
            if (socketMove > 1e-6f && meshMove > 0.5e-3f)
                Log(meshMove);
        }
    }
    static float[] Capture(int r) { return new float[3]; }
    static void Log(float x) {}
}
"##)]);
    assert!(why.is_err(), "{why:?}");
    // Used only inside: the whole body is the new function's.
    let new = one("a.cs", r##"using System;
class T {
    static float Max(float a, float b) { return Math.Max(a, b); }
    static float Dist(float a, float b) { return a - b; }
    static void RunA() {
        var bent = Capture(1);
        float at = 1f, lastAt = 0f;
        if (bent != null)
        {
            float socketMove = Dist(at, lastAt), meshMove = 0f;
            for (int i = 0; i < 3; i++)
                if (bent[i] > 0.5f) meshMove = Max(meshMove, bent[i]);
            if (socketMove > 1e-6f && meshMove > 0.5e-3f)
                Log(meshMove);
        }
    }
    static void RunB() {
        var bent = Capture(2);
        float at = 2f, lastAt = 1f;
        if (bent != null)
        {
            float socketMove = Dist(at, lastAt), meshMove = 0f;
            for (int i = 0; i < 3; i++)
                if (bent[i] > 0.5f) meshMove = Max(meshMove, bent[i]);
            if (socketMove > 1e-6f && meshMove > 0.5e-3f)
                Log(meshMove);
        }
    }
    static float[] Capture(int r) { return new float[3]; }
    static void Log(float x) {}
}
"##);
    assert!(new.contains("socketMove"), "{new}");
}

/// Each file's own helper of the same name is not the same helper.
#[test]
fn two_files_helpers_of_one_name_that_differ_stay() {
    let a = r##"pub fn scan(text: &str, name: &str, from: usize) -> Option<usize> {
    let start_tag = find_tag(text, name, from)?;
    let close = format!("</{}>", name);
    let at = text[start_tag.end..].find(&close).map(|o| start_tag.end + o)?;
    Some(at + text.len() * 0)
}
struct Tag { end: usize }
fn find_tag(text: &str, name: &str, from: usize) -> Option<Tag> {
    let pos = text[from..].find("Signature")? + from;
    Some(Tag { end: pos + name.len() })
}
"##;
    let b = r##"pub fn scan(text: &str, name: &str, from: usize) -> Option<usize> {
    let start_tag = find_tag(text, name, from)?;
    let close = format!("</{}>", name);
    let at = text[start_tag.end..].find(&close).map(|o| start_tag.end + o)?;
    Some(at + text.len() * 0)
}
struct Tag { end: usize }
fn find_tag(text: &str, name: &str, from: usize) -> Option<Tag> {
    let pos = skip(text, from) + text[from..].find(name)? + from;
    Some(Tag { end: pos + name.len() })
}
fn skip(text: &str, from: usize) -> usize {
    let mut at = from;
    while let Some(i) = text[at..].find("<!--") {
        at += i + 4;
        if let Some(j) = text[at..].find("-->") { at += j + 3; } else { return text.len(); }
    }
    at - from
}
"##;
    let why = fixed(&[("src/lib.rs", "pub mod a;\npub mod b;\n"), ("src/a.rs", a), ("src/b.rs", b)]).unwrap_err();
    assert!(why.contains("is not the same in both files"), "{why}");
    // The same helper in both files: the same-work claim stands or falls on other grounds.
    let same = fixed(&[("src/lib.rs", "pub mod a;\npub mod b;\n"), ("src/a.rs", a), ("src/b.rs", &a.replace("pub fn scan", "pub fn scan"))]);
    if let Err(why) = &same {
        assert!(!why.contains("`find_tag` is not the same"), "{why}");
    }
}

/// `SHADER_SPV("mm-naive")` joins its argument between two texts.
#[test]
fn a_macro_that_joins_a_text_stays() {
    let why = fixed(&[("a.cpp", r##"#define SHADER_SPV(name) ("shaders/" name ".spv")
int getPipeline(const char *s) { return s[0]; }
void run_pipe(int p, int i) {}
void eval_a(int iter) {
    int pipeline = getPipeline(SHADER_SPV("mm-naive"));
    use_it(pipeline);
    bind_it(pipeline);
    run_pipe(pipeline, iter);
    run_pipe(pipeline, iter);
    run_pipe(pipeline, iter);
    run_pipe(pipeline, iter);
    run_pipe(pipeline, iter);
    run_pipe(pipeline, iter);
    wait_idle();
}
void eval_b(int iter) {
    int pipeline = getPipeline(SHADER_SPV("mm-naive-t"));
    use_it(pipeline);
    bind_it(pipeline);
    run_pipe(pipeline, iter);
    run_pipe(pipeline, iter);
    run_pipe(pipeline, iter);
    run_pipe(pipeline, iter);
    run_pipe(pipeline, iter);
    run_pipe(pipeline, iter);
    wait_idle();
}
void use_it(int p) {}
void bind_it(int p) {}
void wait_idle() {}
"##)]).unwrap_err();
    assert!(why.contains("a macro joins what differs"), "{why}");
    // A macro that only hands its argument on: a parameter will do.
    let new = one("a.cpp", r##"#define SHADER_SPV(name) lookup_shader(name)
int getPipeline(const char *s) { return s[0]; }
int lookup_shader(const char *s) { return s[0]; }
void run_pipe(int p, int i) {}
void eval_a(int iter) {
    int pipeline = getPipeline(SHADER_SPV("mm-naive"));
    use_it(pipeline);
    bind_it(pipeline);
    run_pipe(pipeline, iter);
    run_pipe(pipeline, iter);
    run_pipe(pipeline, iter);
    run_pipe(pipeline, iter);
    run_pipe(pipeline, iter);
    run_pipe(pipeline, iter);
    wait_idle();
}
void eval_b(int iter) {
    int pipeline = getPipeline(SHADER_SPV("mm-naive-t"));
    use_it(pipeline);
    bind_it(pipeline);
    run_pipe(pipeline, iter);
    run_pipe(pipeline, iter);
    run_pipe(pipeline, iter);
    run_pipe(pipeline, iter);
    run_pipe(pipeline, iter);
    run_pipe(pipeline, iter);
    wait_idle();
}
void use_it(int p) {}
void bind_it(int p) {}
void wait_idle() {}
"##);
    assert_eq!(new.matches("getPipeline(SHADER_SPV(").count(), 1, "{new}");
}

/// Rust: a value the body takes away is given by value, and lent only when
/// every use of it is by reference.
#[test]
fn a_value_the_body_takes_is_given_by_value() {
    let body = |name: &str, n: u32| format!("pub fn {name}(resp: Resp) -> u32 {{\n    if !resp.ok() {{\n        panic!(\"bad\");\n    }}\n    let got = resp.json();\n    let first = got + 1;\n    let second = first * 2;\n    let third = second - 1;\n    println!(\"{{}} {{}}\", third, first);\n    third + {n}\n}}\n");
    let go = |how: &str| format!("pub struct Resp;\nimpl Resp {{\n    pub fn ok(&self) -> bool {{ true }}\n    pub fn json({how}) -> u32 {{ 7 }}\n}}\n{}{}", body("exchange", 1), body("refresh", 2));
    let new = one("src/lib.rs", &go("self"));
    assert!(new.contains("resp: Resp"), "{new}");
    assert!(!new.contains("resp: &Resp"), "{new}");
    assert!(new.contains("(resp,") && !new.contains("(&resp,"), "{new}");
    // Lent in both: a reference does as well, as before.
    let new = one("src/lib.rs", &go("&self"));
    assert!(new.contains("resp: &Resp"), "{new}");
    assert!(new.contains("(&resp,"), "{new}");
}

/// Ruby: an instance helper never goes inside `class << self`, and a
/// singleton's helper never outside it.
#[test]
fn a_helper_goes_where_its_callers_call_it() {
    let body = |key: &str, who: &str| format!("    donation = @context[:donation]\n    {who} = @context[:{key}]\n    return nil unless donation&.topic && {who}\n    {{\n      topic_id: donation.topic_id,\n      post_number: 1,\n      data: {{\n        display_username: {who}.username,\n        topic_title: donation.topic.title,\n      }},\n    }}\n");
    let source = format!("class Service\n  class << self\n    def notify_all\n      1\n    end\n\n    private\n\n    def build_merch_packet_email(to_a, subject, body)\n      [to_a, subject, body]\n    end\n  end\n\n  def initialize(context)\n    @context = context\n  end\n\n  private\n\n  def build_new_pickup_offer_data\n{}  end\n\n  def build_new_lottery_interest_data\n{}  end\nend\n", body("offerer", "offerer"), body("interested_user", "interested_user"));
    let new = fixed(&[("lib/service.rb", &source)]).unwrap()["lib/service.rb"].clone();
    let open = new.find("class << self").unwrap();
    let close = new[open..].find("\n  end\n").map(|i| open + i).unwrap();
    let helper = new.find("def build_new_data").unwrap_or_else(|| panic!("{new}"));
    assert!(helper > close, "{new}");
    // Callers that are themselves of the singleton: the helper is one too.
    let single = |name: &str, key: &str, who: &str| format!("  def self.{name}\n{}  end\n", body(key, who));
    let source2 = format!("class Service\n  def initialize(context)\n    @context = context\n  end\n\n{}{}end\n", single("build_a", "offerer", "offerer"), single("build_b", "interested_user", "interested_user"));
    let new2 = fixed(&[("lib/service.rb", &source2)]).unwrap()["lib/service.rb"].clone();
    assert!(!new2.contains("class << self"), "{new2}");
    assert!(new2.matches("def self.").count() >= 3, "{new2}");
}

/// A type is read at its own place, or not at all: the other place's type is
/// neither taken for it nor held against what was given for it.
#[test]
fn a_type_is_of_its_own_place() {
    // Go: `defaults` is a `core.Levels` at its place, `obj` another map at its.
    let go_files = |obj: &str| -> Vec<(&str, String)> {
        vec![
            ("go.mod", "module example.com/demo\n\ngo 1.21\n".to_owned()),
            ("core/levels.go", "package core\n\ntype Level struct {\n\tName string\n}\n\ntype Levels map[string]Level\n\nfunc DefaultLevels() Levels {\n\treturn Levels{\"error\": {Name: \"error\"}}\n}\n".to_owned()),
            ("cfg/cfg.go", format!("package cfg\n\nimport (\n\t\"encoding/json\"\n\t\"fmt\"\n\t\"sort\"\n\n\t\"example.com/demo/core\"\n)\n\nfunc parseA(path string, raw json.RawMessage) ([]string, error) {{\n\tvar obj {obj}\n\tif err := json.Unmarshal(raw, &obj); err != nil {{\n\t\treturn nil, fmt.Errorf(\"%s: bad A\", path)\n\t}}\n\tdefaults := core.DefaultLevels()\n\tknown := make([]string, 0, len(defaults))\n\tfor code := range defaults {{\n\t\tknown = append(known, code)\n\t}}\n\tsort.Strings(known)\n\tcodes := make([]string, 0, len(obj))\n\tfor code := range obj {{\n\t\tcodes = append(codes, code)\n\t}}\n\tsort.Strings(codes)\n\t_ = known\n\t_ = codes\n\treturn nil, nil\n}}\n\nfunc parseB(path string, raw json.RawMessage) ([]string, error) {{\n\tvar obj {obj}\n\tif err := json.Unmarshal(raw, &obj); err != nil {{\n\t\treturn nil, fmt.Errorf(\"%s: bad B\", path)\n\t}}\n\tnames := make([]string, 0, len(obj))\n\tfor name := range obj {{\n\t\tnames = append(names, name)\n\t}}\n\tsort.Strings(names)\n\treturn names, nil\n}}\n")),
        ]
    };
    let ask = |files: &[(&str, String)], name: &str| -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        for (path, source) in files {
            let at = dir.path().join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, source).unwrap();
        }
        let cache = tempfile::tempdir().unwrap();
        let engine = sci_engine::Engine::open(dir.path(), Some(cache.path())).unwrap();
        let state = engine.refresh(|_, _| {}).unwrap();
        let functions = engine.functions(&state);
        let project = sci_fix::Project::new(&engine, &state);
        engine.copies(&state, &functions, true).into_iter().map(|family| match project.propose_as(&family, name) {
            Ok(fix) => fix.diff,
            Err(why) => why,
        }).collect()
    };
    let said = ask(&go_files("map[string]json.RawMessage"), "sortedKeys(defaults as values: map[string]core.Level)");
    assert!(said.iter().all(|s| !s.contains("is a `map[string]json.RawMessage` in the code, not a `map[string]core.Level`")), "{said:?}");
    assert!(said.iter().any(|s| s.contains("has two types")), "{said:?}");
    let said = ask(&go_files("map[string]json.RawMessage"), "sortedKeys(defaults as values: map[string]json.RawMessage)");
    assert!(said.iter().all(|s| !s.contains("defs map[string]json.RawMessage") && !s.contains("values map[string]json.RawMessage")), "{said:?}");
    // Both places say `core.Levels`: the extraction is written with it.
    let said = ask(&go_files("core.Levels"), "sortedKeys(defaults as values: core.Levels)");
    assert!(said.iter().any(|s| s.contains("core.Levels")), "{said:?}");

    // C#: `diff` is the `DiffInfo` of its own place, `img` an `ImgInfo` at its.
    let cs_files = |_img: &str| -> Vec<(&str, String)> {
        vec![
            ("Types.cs", "public sealed record WireInfo(DiffInfo? Difference);\npublic sealed class DiffInfo\n{\n    public string Path { get; init; } = \"\";\n    public string MediaType { get; init; } = \"\";\n    public string Summary { get; init; } = \"\";\n}\npublic sealed class ImgInfo\n{\n    public string Path { get; init; } = \"\";\n    public string MediaType { get; init; } = \"\";\n    public string Alt { get; init; } = \"\";\n}\npublic static class Factory\n{\n    public static WireInfo From(string s) => new WireInfo(null);\n}\n".to_owned()),
            ("Mapper.cs", r##"using System;
using System.Collections.Generic;
public static class Mapper
{
    public static List<string[]> MapDiff(string s)
    {
        var wire = Factory.From(s);
        var outRows = new List<string[]>();
        if (wire.Difference is { } item)
        {
            var path = item.Path.Trim();
            var media = item.MediaType.Trim();
            var summary = item.Summary.Trim();
            Console.WriteLine(path);
            Console.WriteLine(media);
            outRows.Add(new string[] { path, media, summary });
        }
        outRows.Sort((a, b) => string.Compare(a[0], b[0], StringComparison.Ordinal));
        foreach (var row in outRows) { Console.WriteLine(row.Length); }
        Console.WriteLine(outRows.Count);
        return outRows;
    }
    public static List<string[]> MapImg(string s)
    {
        var img = new ImgInfo();
        var outRows = new List<string[]>();
        if (img is { } item)
        {
            var path = item.Path.Trim();
            var media = item.MediaType.Trim();
            var summary = item.Summary.Trim();
            Console.WriteLine(path);
            Console.WriteLine(media);
            outRows.Add(new string[] { path, media, summary });
        }
        outRows.Sort((a, b) => string.Compare(a[0], b[0], StringComparison.Ordinal));
        foreach (var row in outRows) { Console.WriteLine(row.Length); }
        Console.WriteLine(outRows.Count);
        return outRows;
    }
}
"##.to_owned()),
        ]
    };
    let cs = |ty: &str, name: &str| ask(&cs_files(ty), name);
    let said = cs("ImgInfo", "addMedia(item as diff: DiffInfo, target as outRows: System.Collections.Generic.List<System.Collections.Generic.KeyValuePair<string, string>>)");
    assert!(said.iter().all(|s| !s.contains("is a `ImgInfo` in the code, not a `DiffInfo`")), "{said:?}");
    assert!(said.iter().any(|s| s.contains("has two types")), "{said:?}");
    let said = cs("ImgInfo", "addMedia(item as img: ImgInfo, target as outRows: System.Collections.Generic.List<System.Collections.Generic.KeyValuePair<string, string>>)");
    assert!(said.iter().all(|s| !s.contains("(ImgInfo item") && !s.contains("item: ImgInfo")), "{said:?}");
}

/// What is printed as the way to name a correction that only calls a function
/// it keeps is accepted back, name without a file.
#[test]
fn what_is_asked_for_a_kept_function_is_accepted() {
    let dir = tempfile::tempdir().unwrap();
    for (path, source) in [
        ("a.py", "def send(invitation):\n    subject = invitation.subject\n    body = invitation.body\n    return subject + body\n"),
        ("b.py", "def send_copy(invitation):\n    line = invitation.subject\n    text = invitation.body\n    return line + text\n"),
    ] {
        std::fs::write(dir.path().join(path), source).unwrap();
    }
    let cache = tempfile::tempdir().unwrap();
    let engine = sci_engine::Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    let project = sci_fix::Project::new(&engine, &state);
    let family = engine.copies(&state, &functions, true).into_iter().find(|f| f.places.iter().any(|p| p.name == "send")).expect("the family of send");
    let fix = project.propose_as(&family, "send(invitation: str)").unwrap_or_else(|why| panic!("{why}"));
    assert!(fix.diff.contains("-def send_copy(invitation):") && !fix.diff.contains("-def send(invitation):"), "{}", fix.diff);
    // Another name is refused, saying the name it keeps.
    let why = project.propose_as(&family, "other_name(invitation: str)").err().unwrap();
    assert!(why.contains("keeps its name"), "{why}");
}

/// Swift files of one Xcode project, with no package, see each other, and
/// their `Int` is one `Int`.
#[test]
fn swift_files_of_one_project_see_each_other() {
    let body = |name: &str| format!("func {name}(values: [String], limit: Int) -> Int {{\n    var total = 0\n    for value in values {{\n        if value.count > limit {{\n            total += value.count\n        }}\n    }}\n    return total\n}}\n");
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("App.xcodeproj")).unwrap();
    std::fs::write(dir.path().join("App.xcodeproj/project.pbxproj"), "// !$*UTF8*$!\n").unwrap();
    std::fs::write(dir.path().join("a.swift"), body("countA")).unwrap();
    std::fs::write(dir.path().join("b.swift"), body("countB")).unwrap();
    let cache = tempfile::tempdir().unwrap();
    let engine = sci_engine::Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    let project = sci_fix::Project::new(&engine, &state);
    let mut said = Vec::new();
    for family in engine.copies(&state, &functions, true) {
        match project.propose(&family) {
            Ok(fix) => said.push(fix.diff),
            Err(why) => said.push(why),
        }
    }
    assert!(said.iter().any(|s| s.contains("countA(")), "{said:?}");
    assert!(said.iter().all(|s| !s.contains("is not the same in both files") && !s.contains("two modules")), "{said:?}");
}

/// `exists` is already exported by shared.mjs, doing the same work another
/// way and not proven the same: no second `exists` is written.
#[test]
fn an_exported_helper_that_is_not_the_same_is_not_written_twice() {
    let shared = "import { lstat } from \"node:fs/promises\";\nexport async function exists(inputPath) {\n  try {\n    await lstat(inputPath);\n    return true;\n  } catch {\n    return false;\n  }\n}\nexport async function readSize(path) {\n  return 1;\n}\n";
    let copy = |name: &str, param: &str| format!("import {{ lstat }} from \"node:fs/promises\";\nimport {{ readSize }} from \"./shared.mjs\";\nasync function exists({param}) {{\n  return Boolean(await lstat({param}).catch(() => null));\n}}\nexport async function {name}(path) {{\n  if (!(await exists(path))) return null;\n  return readSize(path);\n}}\n");
    let a = copy("sizeIfThere", "target");
    let b = copy("sizeElsewhere", "inputPath");
    let files: [(&str, &str); 4] = [("shared.mjs", &shared), ("a.mjs", &a), ("b.mjs", &b), ("main.mjs", "import { sizeIfThere } from \"./a.mjs\";\nimport { sizeElsewhere } from \"./b.mjs\";\nconsole.log(await sizeIfThere(\"x\"), await sizeElsewhere(\"y\"));\n")];
    let dir = tempfile::tempdir().unwrap();
    for (path, source) in &files {
        std::fs::write(dir.path().join(path), source).unwrap();
    }
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    let family = engine.copies(&state, &functions, true).into_iter().find(|f| f.places.iter().any(|p| p.path == "a.mjs" && p.name == "exists")).expect("the family of exists");
    let why = sci_fix::propose(&engine, &state, &functions, &family).err().expect("no correction");
    assert!(why.contains("`exists` is already exported by shared.mjs:2, and is not the same"), "{why}");
}

/// The same `exists`, already exported by shared.mjs in the same words: the
/// copies call that one, and no new file is made for it.
#[test]
fn an_exported_helper_that_does_the_same_is_called_instead() {
    let shared = "import { lstat } from \"node:fs/promises\";\nexport async function exists(path) {\n  return Boolean(await lstat(path).catch(() => null));\n}\nexport async function readSize(path) {\n  return 1;\n}\n";
    let copy = |name: &str, param: &str| format!("import {{ lstat }} from \"node:fs/promises\";\nimport {{ readSize }} from \"./shared.mjs\";\nasync function exists({param}) {{\n  return Boolean(await lstat({param}).catch(() => null));\n}}\nexport async function {name}(path) {{\n  if (!(await exists(path))) return null;\n  return readSize(path);\n}}\n");
    let a = copy("sizeIfThere", "target");
    let b = copy("sizeElsewhere", "inputPath");
    let files: [(&str, &str); 4] = [("shared.mjs", &shared), ("a.mjs", &a), ("b.mjs", &b), ("main.mjs", "import { sizeIfThere } from \"./a.mjs\";\nimport { sizeElsewhere } from \"./b.mjs\";\nconsole.log(await sizeIfThere(\"x\"), await sizeElsewhere(\"y\"));\n")];
    let dir = tempfile::tempdir().unwrap();
    for (path, source) in &files {
        std::fs::write(dir.path().join(path), source).unwrap();
    }
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    let family = engine.copies(&state, &functions, true).into_iter().find(|f| f.places.iter().any(|p| p.path == "a.mjs" && p.name == "exists")).expect("the family of exists");
    let fix = sci_fix::propose(&engine, &state, &functions, &family).unwrap_or_else(|why| panic!("{why}"));
    let new_a = sci_fix::apply(&a, fix.edits.iter().filter(|e| e.path == "a.mjs").collect()).unwrap();
    assert!(new_a.contains("./shared.mjs") && new_a.contains("exists") && !new_a.contains("function exists"), "{new_a}");
    assert!(fix.edits.iter().all(|e| e.path != "exists.mjs"), "{}", fix.diff);
}

/// The exported `exists` says its parameter `entry`, the copies `item` and
/// `target`: they are the same function, and the copies call the exported one.
#[test]
fn an_exported_helper_with_another_parameter_name_is_called() {
    let shared = "export function exists(entry) {\n  return entry != null && entry.ready && entry.valid && entry.id > 0;\n}\n";
    let copy = |name: &str, param: &str| format!("function exists({param}) {{\n  return {param} != null && {param}.ready && {param}.valid && {param}.id > 0;\n}}\nexport function {name}(value) {{\n  return exists(value);\n}}\n");
    let a = copy("checkA", "item");
    let b = copy("checkB", "target");
    let files: [(&str, &str); 3] = [("shared.mjs", &shared), ("a.mjs", &a), ("b.mjs", &b)];
    let dir = tempfile::tempdir().unwrap();
    for (path, source) in &files {
        std::fs::write(dir.path().join(path), source).unwrap();
    }
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    let family = engine.copies(&state, &functions, true).into_iter().find(|f| f.places.iter().any(|p| p.path == "a.mjs" && p.name == "exists")).expect("the family of exists");
    let fix = sci_fix::propose(&engine, &state, &functions, &family).unwrap_or_else(|why| panic!("{why}"));
    let new_a = sci_fix::apply(&a, fix.edits.iter().filter(|e| e.path == "a.mjs").collect()).unwrap();
    assert!(new_a.contains("./shared.mjs") && new_a.contains("exists") && !new_a.contains("function exists"), "{new_a}");
    assert!(fix.edits.iter().all(|e| e.path != "exists.mjs"), "{}", fix.diff);
}

/// A helper that nothing here can take from the file that exports its name
/// still moves: the new file is written with the quotes of its files.
#[test]
fn a_new_file_is_written_in_the_quotes_of_its_files() {
    let shared = "import { lstat } from \"node:fs/promises\";\nexport async function exists(inputPath) {\n  try {\n    await lstat(inputPath);\n    return true;\n  } catch {\n    return false;\n  }\n}\nconsole.log(\"shared\");\n";
    let copy = |name: &str, param: &str| format!("import {{ lstat }} from \"node:fs/promises\";\nasync function exists({param}) {{\n  return Boolean(await lstat({param}).catch(() => null));\n}}\nexport async function {name}(path) {{\n  if (!(await exists(path))) return null;\n  return path;\n}}\n");
    let a = copy("sizeIfThere", "target");
    let b = copy("sizeElsewhere", "inputPath");
    let files: [(&str, &str); 3] = [("elsewhere/shared.mjs", &shared), ("a.mjs", &a), ("b.mjs", &b)];
    let dir = tempfile::tempdir().unwrap();
    for (path, source) in &files {
        let at = dir.path().join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, source).unwrap();
    }
    let cache = tempfile::tempdir().unwrap();
    let engine = Engine::open(dir.path(), Some(cache.path())).unwrap();
    let state = engine.refresh(|_, _| {}).unwrap();
    let functions = engine.functions(&state);
    let family = engine.copies(&state, &functions, true).into_iter().find(|f| f.places.iter().any(|p| p.path == "a.mjs" && p.name == "exists")).expect("the family of exists");
    let fix = sci_fix::propose(&engine, &state, &functions, &family).unwrap_or_else(|why| panic!("{why}"));
    let made = fix.edits.iter().find(|e| e.path == "exists.mjs").expect("a new file");
    assert!(made.text.contains("from \"node:fs/promises\";") && !made.text.contains("'node:fs/promises'"), "{}", made.text);
}
