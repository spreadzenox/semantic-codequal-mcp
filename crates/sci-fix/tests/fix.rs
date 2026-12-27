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
    for family in engine.copies(&state, &functions) {
        match sci_fix::propose(&engine, &state, &functions, &family) {
            Ok(fix) => {
                let mut out: BTreeMap<String, String> = files.iter().map(|(p, s)| ((*p).into(), (*s).into())).collect();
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

#[test]
fn a_private_copy_goes_and_its_callers_follow() {
    let copy = TOTAL.replace("total", "result");
    let source = format!("def cost(items, limit):{TOTAL}\n\ndef _cost_again(items, limit):{copy}\n\ndef show(items):\n    return _cost_again(items, 3)\n");
    let new = one("a.py", &source);
    assert!(!new.contains("_cost_again"), "{new}");
    assert!(new.contains("return cost(items, 3)"), "{new}");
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
    let test = |n: &str| format!("  it('{n}', async () => {{\n    const page = await open('/home')\n    await page.click('button')\n    await page.wait(3)\n    await page.fill('name', 'x')\n    await page.fill('mail', 'y')\n    await page.fill('city', 'z')\n    await page.click('send')\n    await page.wait(1)\n    expect(page.title).toBe('{n}')\n  }})\n\n");
    let new = one("a.test.js", &format!("import {{ open }} from './open'\n\ndescribe('home page', () => {{\n{}{}}})\n", test("one"), test("two")));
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
        assert_eq!(new.matches("started := ").count(), 2, "{new}");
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
    assert!(new.contains("string rest = Read(1);") && new.contains(" rest = MakeRest("), "{new}");
    let js = |n: &str, test: &str, last: &str| format!("export function {n}(a) {{\n  let rest;\n  {last};\n  if ({test}) {{\n{set}  }}\n  {last};\n}}\n\n");
    let new = one("a.js", &format!("{}{}", js("one", "a > 1", "use(rest)"), js("two", "Open(a, 1) && Seen(a)", other)));
    assert!(new.contains("let rest = Read(1);") && new.contains(" rest = makeRest("), "{new}");
}

#[test]
fn typescript_receives_the_words_it_knows() {
    let body = |n: &str, v: &str| format!("export function {n}(dir: string): void {{\n  watch(dir, {{ backend: '{v}' }});\n  note(dir, 1);\n  note(dir, 2);\n  note(dir, 3);\n  note(dir, 4);\n  note(dir, 5);\n  note(dir, 6);\n  note(dir, 7);\n}}\n\n");
    let new = one("a.ts", &format!("{}{}", body("one", "poll"), body("two", "native")));
    assert!(new.contains(": 'native' | 'poll'") , "{new}");
}

#[test]
fn a_file_that_exports_one_thing_stays_so() {
    let has = "function has(item, list) {\n  let i = 0;\n  while (i < list.length) {\n    if (list[i] === item) {\n      return true;\n    }\n    i += 1;\n  }\n  return false;\n}\n\n";
    let file = |n: &str| format!("import other from './other.js';\n\n{has}export default function {n}(x) {{\n  return has(x, other(x, '{n}'));\n}}\n");
    let why = fixed(&[("a.js", &file("one")), ("b.js", &file("two")), ("other.js", "export default function other(x) {\n  return [x];\n}\n")]);
    assert!(why.as_ref().is_err_and(|w| w.contains("exports one thing")), "{why:?}");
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
