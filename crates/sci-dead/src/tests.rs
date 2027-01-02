use super::*;

pub fn run(files: &[(&str, &str)]) -> Report {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    analyze(dir.path(), "").unwrap()
}

pub fn names(report: &Report, group: &str) -> Vec<String> {
    // What the last gate holds back was found all the same.
    let is = |f: &&Finding| f.group == group || group == "unused" && f.kind != "export" && matches!(f.group, "small" | "chain" | "doubtful");
    let mut out: Vec<_> = report.found.iter().filter(is).map(|f| f.name.clone()).collect();
    if group == "unused" {
        out.extend(report.found.iter().flat_map(|f| &f.falls_with).filter_map(|f| f.split_once(' ')).map(|(_, name)| name.to_owned()));
    }
    out.sort();
    out.dedup();
    out
}

#[test]
fn what_text_and_tests_reach() {
    let report = run(&[
        ("module.py", "def abandoned():\n    return 1\n\ndef via_config():\n    return 2\n\ndef tested_only():\n    return 3\n\ndef dead_parent():\n    return dead_child()\n\ndef dead_child():\n    return 4\n\ndef live_parent():\n    return live_child()\n\ndef live_child():\n    return 5\n\nlive_parent()\n\nclass Forgotten:\n    def method(self):\n        return live_child()\n"),
        ("config.yaml", "handler: via_config\n"),
        ("test_app.py", "from module import tested_only\n\ndef test_it():\n    assert tested_only()\n"),
    ]);
    assert_eq!(names(&report, "unused"), ["Forgotten", "abandoned", "dead_child", "dead_parent"]);
    assert_eq!(names(&report, "test_only"), ["tested_only"]);
    let parent = report.found.iter().find(|f| f.name == "dead_parent").unwrap();
    assert!(parent.check.is_empty() && !parent.risky && parent.falls_with[0].ends_with("dead_child"));
    assert_eq!((parent.line, parent.end, parent.lines, parent.total), (10, 11, 2, 4));
    assert_eq!(report.found.iter().find(|f| f.name == "Forgotten").unwrap().falls_with, ["Forgotten.method"]);
}

/// A test that reads a file as text and cuts one named function out of it
/// reaches that one, not every function of the file.
#[test]
fn a_test_reading_a_file_as_text_reaches_only_the_function_it_names() {
    let app = "(function () {\n  'use strict';\n  function invConv(v, dim) { return v * dim; }\n  function stepLabels(st) { return st + 1; }\n})();\n";
    let harness = "var fs = require('fs');\nfunction cut(src, n) { var i = src.indexOf('function ' + n); return src.slice(i); }\nexports.cue = function (src) {\n  src = src || fs.readFileSync(__dirname + '/../ui/app.js', 'utf8');\n  return new Function(cut(src, 'stepLabels') + 'return stepLabels;')();\n};\n";
    let report = run(&[
        ("ui/app.js", app),
        ("test/harness.js", harness),
        ("test/run_main.js", "var R = require('./harness.js');\nconsole.log(R.cue()(41));\n"),
    ]);
    let lost = report.found.iter().find(|f| f.name == "invConv").expect("invConv told");
    assert!(lost.why.starts_with("nothing in its file names it"), "{lost:?}");
    assert!(lost.check.iter().any(|c| c == "test/harness.js:4 reads this file as text"), "{:?}", lost.check);
    assert!(!lost.safe && lost.group != "test_only", "{lost:?}");
    let named = report.found.iter().find(|f| f.name == "stepLabels").expect("stepLabels told");
    assert!(named.why.starts_with("only tests reach it"), "{named:?}");
}

/// A word is followed once for all the files that say it, but for what each means by it.
#[test]
fn a_word_that_two_files_say_is_not_the_same_for_both() {
    let own = "def save(rows):\n    rows.sort()\n    rows.write()\n    return rows\n\ndef go(x):\n    x.save(1)\n\ngo(2)\n";
    assert_eq!(names(&run(&[("a.py", own)]), "unused"), ["save"]);
    assert!(names(&run(&[("a.py", own), ("b.py", "import a\na.save([])\n")]), "unused").is_empty());
    let go = |kept: &str| format!("package {kept}\n\nfunc trim(x int) int {{\n\treturn x + 1\n}}\n\nfunc Use(x int) int {{\n\treturn trim(x)\n}}\n");
    let dead = go("two").replace("return trim(x)", "return x");
    let report = run(&[("one/a.go", &go("one")), ("two/a.go", &dead), ("main.go", "package main\n\nfunc main() {\n\tone.Use(1)\n\ttwo.Use(2)\n}\n")]);
    assert_eq!(report.found.iter().filter(|f| f.name == "trim").map(|f| f.path.as_str()).collect::<Vec<_>>(), ["two/a.go"]);
}

/// What was read of a file is kept: the second run says the same, and an edit is seen.
#[test]
fn what_is_kept_says_the_same() {
    let (dir, cache) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let write = |path: &str, text: &str| std::fs::write(dir.path().join(path), text).unwrap();
    write("a.py", "import os\n\nLIMIT = 3\n\ndef load(path):\n    return os.environ['SHOP_HOME'] + path\n\nclass Shop:\n    def open(self):\n        return load('a')\n\n    def shut(self, hard):\n        return LIMIT\n");
    write("b.ts", "export const enum Kind { One, Two }\nexport function sell(n: number) { return Kind.One + n; }\nexport function lost() { return 1; }\nsell(2);\n");
    write("c.go", "package main\n\nimport \"fmt\"\n\ntype Cart struct{}\n\nfunc (c Cart) Total() int { return 1 }\n\nfunc main() { fmt.Println(Cart{}) }\n");
    let said = |cache| serde_json::to_string(&analyze(At { root: dir.path(), cache }, "").unwrap()).unwrap();
    let first = said(None);
    assert_eq!(said(Some(cache.path())), first);
    assert_eq!(said(Some(cache.path())), first);
    write("b.ts", "export function sell(n: number) { return n; }\nexport function lost() { return sell(1); }\nlost();\n");
    assert_ne!(said(None), first);
    assert_eq!(said(Some(cache.path())), said(None));
}

/// An accent of an older encoding in a comment: what the file calls is used all the same.
#[test]
fn a_byte_that_is_not_utf8_hides_nothing() {
    let python = "def area(w, h):\n    a = w * h\n    b = a + 1\n    c = b * 2\n    return c\n";
    let curly = |head: &str| format!("{head} {{\n    a = w;\n    b = a;\n    c = b;\n    return c;\n}}\n");
    let pairs = [
        ("py", python.to_owned(), "# caf~\nfrom one import area\nprint(area(1, 2))\n"),
        ("rb", "def area(w, h)\n  a = w * h\n  b = a + 1\n  c = b * 2\n  c\nend\n".into(), "# caf~\nputs area(1, 2)\n"),
        ("js", curly("export function area(w, h)"), "// caf~\nimport { area } from './one';\nconsole.log(area(1, 2));\n"),
        ("ts", curly("export function area(w: number, h: number)"), "// caf~\nimport { area } from './one';\nconsole.log(area(1, 2));\n"),
        ("php", format!("<?php\n{}", curly("function area($w, $h)")), "<?php\n// caf~\necho area(1, 2);\n"),
        ("go", format!("package main\n\n{}", curly("func area(w int, h int) int")), "package main\n\n// caf~\nfunc main() {\n\tprintln(area(1, 2))\n}\n"),
        ("rs", curly("pub fn area(w: u8, h: u8) -> u8"), "// caf~\nmod one;\nfn main() {\n    one::area(1, 2);\n}\n"),
        ("c", curly("int area(int w, int h)"), "// caf~\nint area(int w, int h);\nint main(void) {\n    return area(1, 2);\n}\n"),
        ("cpp", curly("int area(int w, int h)"), "// caf~\nint area(int w, int h);\nint main() {\n    return area(1, 2);\n}\n"),
        ("cs", format!("static class One {{\n{}}}\n", curly("internal static int area(int w, int h)")), "// caf~\nclass Two {\n    static void Main() {\n        One.area(1, 2);\n    }\n}\n"),
        ("java", format!("class One {{\n{}}}\n", curly("static int area(int w, int h)")), "// caf~\nclass Two {\n    public static void main(String[] a) {\n        One.area(1, 2);\n    }\n}\n"),
        ("kt", curly("fun area(w: Int, h: Int): Int"), "// caf~\nfun main() {\n    area(1, 2)\n}\n"),
        ("swift", curly("func area(w: Int, h: Int) -> Int"), "// caf~\n@main struct Two {\n    static func main() {\n        area(w: 1, h: 2)\n    }\n}\n"),
    ];
    for (kind, one, two) in pairs {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(format!("one.{kind}")), one).unwrap();
        let bytes: Vec<u8> = two.bytes().map(|b| if b == b'~' { 0xe9 } else { b }).collect();
        std::fs::write(dir.path().join(format!("main.{kind}")), bytes).unwrap();
        let report = analyze(dir.path(), "").unwrap();
        assert_eq!((report.files_read, report.files_unread), (2, 0), "{kind}");
        assert!(!report.found.iter().any(|f| f.name.contains("area")), "{kind}: {:?}", report.found.iter().map(|f| &f.name).collect::<Vec<_>>());
    }
}

#[test]
fn a_file_that_nobody_loads() {
    let report = run(&[
        ("src/main.jsx", "import { Page } from './Page';\nimport Chart from './Chart';\nstart(<Page/>, Chart);\n"),
        ("src/Page.jsx", "export function Page() { const unusedHandler = () => 1; return <p/>; }\nexport function Old() { return <p/>; }\n"),
        ("src/Chart.jsx", "function Chart() { return <p/>; }\nexport default Chart;\n"),
        ("src/Legacy.jsx", "import { helper } from './helper';\nexport default function Legacy() { return helper(); }\n"),
        ("src/helper.js", "export function helper() { return 1; }\nexport const LIMIT = 3;\nexport const twice = () => LIMIT * 2;\n"),
    ]);
    assert_eq!(names(&report, "unused"), ["Legacy.jsx", "Old", "Page.unusedHandler", "helper.js"]);
    let legacy = report.found.iter().find(|f| f.name == "Legacy.jsx").unwrap();
    assert_eq!((legacy.falls_with.last().unwrap().as_str(), legacy.total), ("src/helper.js:1 helper.js", 5));
}

/// A template uses what its script brings, whatever is written around it.
#[test]
fn what_a_page_uses_is_used() {
    let report = run(&[
        ("src/App.vue", "<template>\n  <a href=\"https://a.b\" @click=\"openPanel\">it's</a> // {{ totalOf(rows) }}\n</template>\n<script setup lang=\"ts\">\nimport { openPanel, totalOf } from './use';\nconst rows = [1];\n</script>\n"),
        ("src/use.ts", "export function openPanel() { return 1; }\nexport function totalOf(r: number[]) { return r.length; }\nexport function closePanel() { return 2; }\n"),
        ("src/main.ts", "import App from './App.vue';\nstart(App);\n"),
    ]);
    assert_eq!(names(&report, "unused"), ["closePanel"]);
}

#[test]
fn an_export_used_at_home() {
    let report = run(&[
        ("a.js", "export const LIMIT = 3;\nexport function f() { return LIMIT; }\n"),
        ("b.js", "import { f } from './a';\nf();\n"),
    ]);
    assert_eq!(names(&report, "small"), ["LIMIT"]);
    assert!(report.found.iter().all(|f| f.kind == "export"));
}

#[test]
fn a_library_keeps_what_it_offers() {
    let library = |manifest: &str| run(&[("Cargo.toml", manifest), ("src/lib.rs", "pub fn offered() -> u32 { 1 }\nfn hidden() -> u32 { 2 }\npub(crate) fn inner() {}\n")]);
    let report = library("[package]\nname='a'\ndescription='d'\nlicense='MIT'\n");
    assert_eq!(names(&report, "unused"), ["hidden", "inner"]);
    assert_eq!((report.libraries.len(), report.offered), (1, 1));
    let report = library("[package]\nname='a'\npublish=false\n");
    assert_eq!(names(&report, "unused"), ["hidden", "inner", "offered"]);
}

#[test]
fn what_a_framework_calls() {
    let report = run(&[
        ("web.py", "from flask import Flask\napp = Flask(__name__)\n\n@app.route('/')\ndef index():\n    return 'x'\n\nclass Job(Base):\n    def on_start(self):\n        return 1\n\nclass Plain(Exception):\n    pass\n\nclass Router:\n    def get_a(self):\n        return 1\n    def go(self, kind):\n        return getattr(self, 'get_' + kind)()\n\nRouter().go('a')\n"),
        ("a.go", "package main\n\nimport \"fmt\"\n\ntype T struct{}\n\nfunc (t T) String() string { return \"x\" }\n\nfunc (t T) Lost() {}\n\nfunc main() { fmt.Println(T{}) }\n"),
    ]);
    assert_eq!(names(&report, "unused"), ["Plain", "T.Lost"]);
}

#[test]
fn parameters_settings_and_dependencies() {
    let report = run(&[
        ("package.json", "{\"private\": true, \"dependencies\": {\n\"axios\": \"1\",\n\"left-pad\": \"1\"\n}}\n"),
        ("a.js", "import axios from 'axios';\nfunction f(a, extra) { return axios(a, process.env.LOST_NAME, process.env.TOLD_NAME); }\nf(1, 2);\nfunction g(a, event) { return a; }\nlisten(g);\n"),
        ("README.md", "Set TOLD_NAME.\n"),
    ]);
    assert_eq!(names(&report, "parameter"), ["f(extra)"]);
    assert_eq!(names(&report, "setting"), ["LOST_NAME"]);
    assert_eq!(names(&report, "dependency"), ["left-pad"]);
    assert_eq!(report.found.iter().find(|f| f.name == "left-pad").unwrap().line, 3);
}

#[test]
fn a_crate_imported_by_another_name_is_used() {
    let vendor = [
        ("Cargo.toml", "[package]\nname='exa'\nversion='0.1.0'\nedition='2021'\n\n[dev-dependencies]\nfoo-bar={path='vendor/foo'}\n"),
        ("src/lib.rs", "pub fn own() -> i32 { 1 }\n"),
        ("tests/t.rs", "use bar::thing;\n#[test]\nfn uses_it() { assert_eq!(thing(), 42); }\n"),
        ("vendor/foo/Cargo.toml", "[package]\nname='foo-bar'\nversion='0.1.0'\nedition='2021'\n\n[lib]\nname='bar'\npath='src/lib.rs'\n"),
        ("vendor/foo/src/lib.rs", "pub fn thing() -> i32 { 42 }\n"),
    ];
    assert!(names(&run(&vendor), "dependency").is_empty(), "{:?}", run(&vendor).found);
    let stray = |import: &str| {
        run(&[
            ("Cargo.toml", "[package]\nname='exa'\nversion='0.1.0'\nedition='2021'\n\n[dev-dependencies]\nlaputa-ptytest='1'\n"),
            ("src/lib.rs", "pub fn own() -> i32 { 1 }\n"),
            ("tests/t.rs", &format!("use {import}::thing;\n#[test]\nfn uses_it() {{ assert_eq!(thing(), 42); }}\n")),
        ])
    };
    assert!(names(&stray("ptytest"), "dependency").is_empty(), "{:?}", stray("ptytest").found);
    assert_eq!(names(&stray("othercrate"), "dependency"), ["laputa-ptytest"]);
}

/// What uses a name re-exported under another uses the function, through
/// one or several files; without the production call, only tests reach it.
#[test]
fn a_call_through_a_renamed_re_export_reaches_the_function() {
    fn files(notify: &str) -> Vec<(&str, &str)> {
        vec![
            ("Cargo.toml", "[package]\nname = \"aliasx\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
            ("src/main.rs", "mod agents;\nmod bg;\nmod mid;\nmod notify;\n\nfn main() {\n    println!(\"{}\", notify::check(\"agent_id=1\"));\n}\n"),
            ("src/bg/mod.rs", "pub(crate) fn relevant(raw: &str) -> bool {\n    raw.contains(\"agent_id\")\n}\n\n#[cfg(test)]\nmod tests {\n    use super::relevant;\n\n    #[test]\n    fn it_filters() {\n        assert!(relevant(\"agent_id=1\"));\n    }\n}\n"),
            ("src/agents.rs", "pub(crate) use crate::bg::relevant as renamed_relevant;\n"),
            ("src/mid.rs", "pub(crate) use crate::agents::renamed_relevant as bg_relevant;\n"),
            ("src/notify.rs", notify),
        ]
    }
    let called = "use crate::mid::bg_relevant;\n\npub(crate) fn check(raw: &str) -> bool {\n    bg_relevant(raw)\n}\n";
    let report = run(&files(called));
    assert!(names(&report, "unused").is_empty(), "{:?}", report.found.iter().map(|f| &f.name).collect::<Vec<_>>());
    assert!(names(&report, "test_only").is_empty(), "{:?}", report.found.iter().map(|f| &f.name).collect::<Vec<_>>());
    let halted = "pub(crate) fn check(_raw: &str) -> bool {\n    false\n}\n";
    let report = run(&files(halted));
    // Held back, not test_only: the re-export in agents.rs names it,
    // though only tests reach it. The pairs above are recorded, and the
    // last alias reaches it when check calls it.
    let f = report.found.iter().find(|f| f.name == "relevant").expect("relevant told");
    assert_eq!(f.group, "doubtful", "{f:?}");
    assert!(f.why.starts_with("only tests reach it"), "{f:?}");
    assert!(f.check.iter().any(|c| c.contains("src/agents.rs:1 names it")), "{f:?}");
}

/// `endpointCount: _countEndpoints`, `exports.endpointCount = _countEndpoints` and
/// `export { _count as count }` are uses of the function under its other name.
#[test]
fn a_function_exported_under_another_name_is_used_by_that_name() {
    let app = "const service = require(\"./service\");\nconst { endpointCount } = require(\"./service\");\n\nfunction main(items) {\n  return service.endpointCount(items) + endpointCount(items) + require(\"./service\").endpointCount(items);\n}\n\nmain([]);\n";
    for service in [
        "function _countEndpoints(list) {\n  return list.length;\n}\n\nmodule.exports = {\n  endpointCount: _countEndpoints,\n};\n",
        "function _countEndpoints(list) {\n  return list.length;\n}\n\nexports.endpointCount = _countEndpoints;\n",
        "function _countEndpoints(list) {\n  return list.length;\n}\n\nmodule.exports.endpointCount = _countEndpoints;\n",
    ] {
        let report = run(&[("package.json", "{\"name\": \"demo\", \"private\": true, \"main\": \"app.js\"}\n"), ("service.js", service), ("app.js", app)]);
        assert!(names(&report, "unused").is_empty(), "{:?}", report.found.iter().map(|f| &f.name).collect::<Vec<_>>());
    }
    let report = run(&[
        ("package.json", "{\"name\": \"demo\", \"private\": true, \"main\": \"app.js\"}\n"),
        ("service.js", "function _count(list) {\n  return list.length;\n}\n\nexport { _count as count };\n"),
        ("app.js", "import { count } from \"./service.js\";\n\ncount([]);\n"),
    ]);
    assert!(names(&report, "unused").is_empty(), "{:?}", report.found.iter().map(|f| &f.name).collect::<Vec<_>>());
}

/// With no `own`, no definition was read: the defining line and the imports
/// are told. With one, only a plain naming is.
#[test]
fn a_name_without_a_read_definition_is_told_wherever_it_stands() {
    let dir = tempfile::tempdir().unwrap();
    let a = "def lift(x):\n    return x\n\ndef run():\n    return lift(1)\n\ns = \"lift\"\nrun()\n";
    std::fs::write(dir.path().join("a.py"), a).unwrap();
    std::fs::write(dir.path().join("b.py"), "from a import lift\ny = lift\n").unwrap();
    let none = std::collections::HashSet::new();
    let told = named(dir.path(), "lift", "", "", (0, 0), &none, false, &[]).unwrap();
    let places: Vec<(String, u32)> = told.places.iter().map(|p| (p.path.clone(), p.line)).collect();
    assert_eq!(places, [("a.py".to_owned(), 1), ("a.py".to_owned(), 5), ("a.py".to_owned(), 7), ("b.py".to_owned(), 1), ("b.py".to_owned(), 2)], "{places:?}");
    let at = a.find("def lift").unwrap() as u32;
    let told = named(dir.path(), "lift", "lift", "a.py", (at, at + 3), &none, false, &[]).unwrap();
    let places: Vec<(String, u32)> = told.places.iter().map(|p| (p.path.clone(), p.line)).collect();
    assert_eq!(places, [("a.py".to_owned(), 7), ("b.py".to_owned(), 2)], "{places:?}");
}

/// A word in a string names it only when the string is the word, or a path
/// ending in it: a sentence, a URL path, markup and a comment do not.
#[test]
fn a_word_in_a_string_names_it_only_whole_or_at_the_end_of_a_path() {
    let dir = tempfile::tempdir().unwrap();
    let hooks = "class Registry:\n    def register(self, name):\n        self.name = name\n";
    let other = "def meta(origin):\n    a = f\"{origin}/register\"\n    b = \"register\"\n    c = \"app.tasks.register\"\n    d = \"please register now\"\n    e = \"<register\"\n    # register in a comment\n    return a\n";
    std::fs::write(dir.path().join("hooks.py"), hooks).unwrap();
    std::fs::write(dir.path().join("other.py"), other).unwrap();
    let none = std::collections::HashSet::new();
    let at = hooks.find("def register").unwrap() as u32;
    let told = named(dir.path(), "register", "Registry.register", "hooks.py", (at, at + 3), &none, false, &[]).unwrap();
    let places: Vec<(String, u32)> = told.places.iter().map(|p| (p.path.clone(), p.line)).collect();
    assert_eq!(places, [("other.py".to_owned(), 3)], "{places:?}");
    // The same in Rust, in the strings of a macro and in a comment.
    let main = "macro_rules! tr {\n    ($k:expr) => { $k };\n}\npub fn use_macro() -> &'static str {\n    tr!(\"hello\")\n}\n";
    let other_rs = "pub fn html_test() {\n    let out = \"<html><tr><td>row</td></tr></html>\";\n    assert!(!out.contains(\"<tr\"), \"tr tag should be rewritten: {out}\");\n}\n\n// table tr element stays here\n";
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/main.rs"), main).unwrap();
    std::fs::write(dir.path().join("src/other.rs"), other_rs).unwrap();
    let at = main.find("macro_rules! tr").unwrap() as u32;
    let told = named(dir.path(), "tr", "tr", "src/main.rs", (at, at + 3), &none, false, &[]).unwrap();
    assert!(told.places.is_empty() && told.more == 0, "{told:?}");
}

#[test]
fn an_enumeration_of_c_lives_by_its_values() {
    let report = run(&[("a.c", "enum mode { OFF, ON };\nenum lost { L1 };\nstatic int help(int a) { return a; }\nint main(void) { return ON; }\n")]);
    assert_eq!(names(&report, "unused"), ["help", "lost"]);
}

#[test]
fn the_same_answer_every_time() {
    let files = [("a.py", "def a():\n    b()\n\ndef b():\n    c()\n\ndef c():\n    pass\n"), ("b.py", "import a\nprint(a)\n")];
    let once = serde_json::to_string(&run(&files)).unwrap();
    assert_eq!(once, serde_json::to_string(&run(&files)).unwrap());
}

#[test]
fn names_with_a_dollar() {
    let report = run(&[("a.ts", "function $make(a: number) { return $size(a); }\nfunction $size(a: number) { return a; }\nfunction $lost() { return 1; }\nexport const go = () => $make(1);\n"), ("b.ts", "import { go } from './a';\ngo();\n")]);
    assert_eq!(names(&report, "unused"), ["$lost"]);
}

/// `onPluggableAuthUserAuthorization` with `PluggableAuthUserAuthorization` in `extension.json`: a framework calls it for that word.
#[test]
fn a_handler_named_in_a_setting_is_not_only_for_tests() {
    let handler = "<?php\nnamespace App;\nclass Handler {\n    public function onPluggableAuthUserAuthorization($user, &$authorized): bool {\n        if ($user === null) { $authorized = false; return false; }\n        return true;\n    }\n}\n";
    let test = "<?php\nnamespace App\\Tests;\nuse App\\Handler;\nclass HandlerTest {\n    public function testX() {\n        $h = new Handler();\n        $a = true;\n        $h->onPluggableAuthUserAuthorization(null, $a);\n    }\n}\n";
    let setting = "{\n \"Hooks\": {\n  \"PluggableAuthUserAuthorization\": \"sso\"\n }\n}\n";
    // The method folds into its class's answer (its only caller is in tests,
    // with the class), so the class carries it: doubtful, not test_only.
    let report = run(&[("src/Handler.php", handler), ("tests/HandlerTest.php", test), ("extension.json", setting)]);
    let found = report.found.iter().find(|f| f.kind == "class" && f.name.ends_with("Handler")).expect("handler class told");
    assert_eq!(found.group, "doubtful", "{found:?}");
    assert!(!found.safe && found.check.iter().any(|c| c.starts_with("extension.json:3")), "{:?}", found.check);
    assert!(found.falls_with.iter().any(|f| f.ends_with("onPluggableAuthUserAuthorization")), "{:?}", found.falls_with);
    // Without the setting, only tests reach it, as before.
    let report = run(&[("src/Handler.php", handler), ("tests/HandlerTest.php", test)]);
    let found = report.found.iter().find(|f| f.kind == "class" && f.name.ends_with("Handler")).expect("handler class told");
    assert_eq!(found.group, "test_only", "{found:?}");
    // The class itself used in production: the method stands on its own.
    let main = "<?php\nuse App\\Handler;\n$h = new Handler();\n$h->renderAll();\n";
    let report = run(&[("src/Handler.php", handler), ("tests/HandlerTest.php", test), ("extension.json", setting), ("src/main.php", main)]);
    let found = report.found.iter().find(|f| f.name.ends_with("onPluggableAuthUserAuthorization")).expect("handler told");
    assert_eq!(found.group, "doubtful", "{found:?}");
    assert!(!found.safe && found.check.iter().any(|c| c.starts_with("extension.json:3")), "{:?}", found.check);
}

/// A Python file of nothing but assignments, that no file imports: a tool executes it and reads its names.
#[test]
fn a_python_file_of_assignments_no_file_imports_is_read_by_a_tool() {
    let settings = "\"\"\"Settings a tool reads.\"\"\"\nimport os.path\n\napp_name = os.path.basename(\"App.app\")\nwindow_rect = ((app_name, 140), (640, 448))\nlost_rect = ((0, 0), (10, 10))\n";
    let report = run(&[("Scripts/dmg/toolconf.py", settings)]);
    assert!(report.found.iter().all(|f| !f.path.ends_with("toolconf.py")), "{:?}", report.found);
    // Imported by another file, it is judged as before.
    let report = run(&[("toolconf.py", settings), ("main.py", "from toolconf import window_rect\n\nprint(window_rect)\n")]);
    assert_eq!(names(&report, "unused"), ["lost_rect"], "{:?}", report.found);
}

#[test]
fn settings_of_a_tool_use_what_they_hold() {
    let report = run(&[
        ("webpack.config.js", "const live = true;\nconst lost = 1;\nmodule.exports = { mode: live ? 'a' : 'b', on: live };\n"),
        ("a.js", "const one = 1;\nfunction two() {}\nmodule.exports = { deep: { one }, two };\n"),
        ("b.js", "const a = require('./a');\na.deep();\n"),
    ]);
    assert_eq!(names(&report, "unused"), ["lost", "two"]);
}

#[test]
fn classes_found_by_their_base() {
    let shop = |main: &str| run(&[("A.cs", "namespace N;\npublic abstract class Effect { public abstract void Go(); }\npublic class Blur : Effect { public override void Go() {} public bool ShouldSerializeGo() => true; }\npublic class Alone { public int Go2() { return 1; } }\n"), ("Program.cs", main)]);
    let report = shop("class P { static void Main() { foreach (var t in typeof(Effect).Assembly.GetTypes()) System.Console.WriteLine(t); } }");
    assert_eq!(names(&report, "unused"), ["Alone"]);
    let report = shop("class P { static void Main() { Effect e = null; } }");
    assert_eq!(names(&report, "unused"), ["Alone", "Blur"]);
}

#[test]
fn a_program_file_is_judged_like_any_other() {
    let report = run(&[("Program.cs", "using System;\npublic class Foo {\n    public int Used() { return PrivateUsed(); }\n    private int PrivateUsed() { return 7; }\n    private int PrivateOrphan(int x) { return x + 4242; }\n    public int PublicOrphan() { return 3; }\n}\nclass Program { static void Main() { Console.WriteLine(new Foo().Used()); } }\n")]);
    assert_eq!(names(&report, "unused"), ["Foo.PrivateOrphan", "Foo.PublicOrphan"]);
    let report = run(&[("Program.cs", "using System;\nConsole.WriteLine(Used());\nint Used() { return Helper(); }\nint Helper() { return 7; }\nint OrphanLocal(int x) { return x + 4242; }\n")]);
    assert_eq!(names(&report, "unused"), ["OrphanLocal"]);
}

#[test]
fn current_is_called_by_the_enumerator() {
    let report = run(&[("Program.cs", "using System;\npublic class Cursor {\n    public int Current() { return 0; }\n    public int LostOne() { return 1; }\n    public int LostTwo() { return 2; }\n}\nclass Program { static void Main() { Console.WriteLine(new Cursor().LostOne()); } }\n")]);
    assert_eq!(names(&report, "unused"), ["Cursor.LostTwo"]);
}

#[test]
fn files_that_only_tests_build() {
    let report = run(&[
        ("src/main.rs", "mod cases;\n#[cfg(any(unix, test))]\nmod wide;\nfn main() { wide::live(); }\n"),
        ("src/cases/mod.rs", "#[cfg(all(test, feature = \"x\"))]\nmod years;\n"),
        ("src/cases/years.rs", "fn one() {}\nfn two() { one(); }\n"),
        ("src/wide.rs", "pub fn live() {}\n#[cfg(any(unix, test))]\npub fn lost() {}\n#[derive(Debug)]\nenum Bad { Io(#[from] E), Other(u32) }\n"),
    ]);
    assert!(report.found.iter().all(|f| f.path == "src/wide.rs" && matches!(f.group, "unused" | "small") && f.name != "Bad.Io"), "{:?}", report.found);
    assert!(names(&report, "unused").contains(&"lost".to_owned()));
}

#[test]
fn methods_that_another_package_asks_for() {
    let report = run(&[
        ("go.mod", "module example.com/me/app\n"),
        ("main.go", "package main\n\nimport (\n\t\"github.com/x/markdown\"\n\t\"example.com/me/app/store\"\n)\n\ntype ext struct{}\n\nfunc (ext) Extend(m markdown.Markdown) {}\n\ntype own struct{}\n\nfunc (own) Lost(s store.Store) {}\n\nfunc main() { markdown.New(ext{}, own{}) }\n"),
        ("store/store.go", "package store\n\ntype Store struct{}\n"),
    ]);
    assert_eq!(names(&report, "unused"), ["Store", "own.Lost"]);
}

#[test]
fn what_goes_on_with_a_base() {
    let report = run(&[
        ("a.rb", "ips = [1]\nputs ips\nclass Net::HTTP\n  def conn_address\n    1\n  end\nend\nclass Plug < Liquid::Tag\n  MSG = 'x'\n  def go\n    super\n  end\nend\nclass Own\n  def lost\n    1\n  end\nend\nputs Own.new\nputs Plug\n"),
        ("a.php", "<?php\nclass Sorts {\n  static function byName() { return 1; }\n}\nclass Lone { static function never() { return 1; } }\nfunction pick($v) { return Sorts::$v(1); }\necho pick('x'); echo new Lone;\n"),
    ]);
    assert_eq!(names(&report, "unused"), ["Lone.never", "Own.lost"]);
}

#[test]
fn what_the_preprocessor_reads() {
    let report = run(&[
        ("a.c", "#define TUNE 1\n#include \"other.h\"\n#define LOST 2\n#define VIEW(gd) grid(1)\nstatic int f(__unused int abc, int def) { return VIEW(1); }\nint main(void) { return f(1, 2); }\n"),
        ("lib/fmt/LICENSE", "MIT\n"),
        ("lib/fmt/fmt.h", "int never_called(int a) { return a; }\n"),
        ("b.c", "int gone(void) { return 1; }\nint gone_too(void) { return gone(); }\n"),
        ("CMakeLists.txt", "add_library(inner OBJECT a.c)\ninstall(TARGETS app RUNTIME)\ninclude(x)\n"),
    ]);
    assert_eq!(names(&report, "unused"), ["LOST", "gone", "gone_too"]);
    assert_eq!(names(&report, "parameter"), ["f(def)"]);
    assert!(report.libraries.is_empty());
}

#[test]
fn a_variable_holds_in_its_block() {
    let report = run(&[
        ("a.js", "const list = (o) => o;\nconst made = new Map();\nexport const go = () => { made.set(1, list(2)); for (const [k, list] of made) { print(k, list); } };\n"),
        ("b.js", "import { go } from './a';\ngo();\n"),
        ("a.cpp", "namespace N {\n  int height, lost;\n  void draw() { height = 1; int lost = 2; use(lost); }\n}\nint main() { N::draw(); }\n"),
        ("m.ts", "type Known = Map<string, string>;\nexport type Node = { exports: Known };\nlet n: Node; print(n);\n"),
    ]);
    assert_eq!(names(&report, "unused"), ["lost"]);
}

#[test]
fn places_that_count() {
    let report = run(&[
        ("a.go", "package main\n\nconst (\n\tOne = iota\n\tTwo\n)\n\nconst Three = 3\n\nfunc main() { println(One) }\n"),
        ("b.rs", "macro_rules! make { ($t:ty) => { impl P for $t { fn eq(&self) -> bool { true } } }; }\nmake!(u8);\n#[cfg(test)]\nstruct Fake;\n#[cfg(test)]\nimpl Fake { fn help() {} }\nfn main() {}\n"),
    ]);
    assert_eq!(names(&report, "unused"), ["Three"]);
}

#[test]
fn folders_opened_at_run_time() {
    let report = run(&[
        ("src/main.ts", "export const open = (n: string) => import(`./pages/${n}`);\nopen('a');\n"),
        ("src/pages/home.ts", "export function home() { return 1; }\n"),
        ("src/ui/pages/lost.ts", "export function lost() { return 1; }\n"),
        ("docs/a.mdx", "import { told } from '../src/told';\n"),
        ("src/told.ts", "export const told = 1;\n"),
    ]);
    assert_eq!(names(&report, "unused"), ["lost.ts"]);
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.py"), "def low():\n    pass\n\ndef high():\n    low()\n\nhigh()\n").unwrap();
    assert_eq!(why(dir.path(), "low").unwrap(), ["a.py:1 low: used", "  a.py:1 low ", "  a.py:4 high ", "  a.py runs or is loaded"]);
}

#[test]
fn a_pattern_in_settings_opens_nothing() {
    let report = run(&[
        ("vitest.config.ts", "export default { test: { include: ['src/**/*.ts'] } };\n"),
        ("src/lost.ts", "export const lost = 1;\n"),
        ("src/main.ts", "print(glob('src/plugins/*.ts'));\n"),
        ("src/plugins/kept.ts", "export const kept = 1;\n"),
    ]);
    assert_eq!(names(&report, "unused"), ["lost.ts"]);
}

#[test]
fn a_file_carried_by_another_language() {
    let report = run(&[
        ("src/main.rs", "const PLUGIN: &str = include_str!(\"../res/pi/plugin.ts\");\nfn main() { println!(\"{PLUGIN}\"); }\n"),
        ("res/pi/plugin.ts", "function help() { return 1; }\nfunction lost() { return 2; }\nexport default function start() { return help(); }\n"),
    ]);
    assert_eq!(names(&report, "unused"), ["lost"]);
}

/// What a short report shows, and why the rest is held back.
fn shown(files: &[(&str, &str)]) -> (Vec<String>, Vec<String>) {
    let report = run(files);
    let held = report.found.iter().filter(|f| f.group == "doubtful").map(|f| format!("{}: {}", f.name, f.check[0])).collect();
    // The functions of these examples are short: what is told is asked here, not its worth.
    let told = |f: &&Finding| gate::SHOWN.contains(&f.group) || f.group == "small" && matches!(f.kind, "function" | "class" | "struct" | "enum" | "protocol" | "actor" | "property");
    let mut kept: Vec<_> = report.found.iter().filter(told).map(|f| f.name.clone()).collect();
    kept.sort();
    (kept, held)
}

#[test]
fn the_word_in_the_text_has_the_last_say() {
    // Only dead code names `child`: it is told with its parent, not by itself.
    let files = [("a.c", "static int child(void) { return 1; }\n/* gone() was here */\nint gone(void) { return child(); }\nint main(void) { return 0; }\n"), ("a.h", "int gone(void);\n")];
    let report = run(&files);
    assert_eq!(report.found.iter().map(|f| (f.name.as_str(), f.group, f.safe)).collect::<Vec<_>>(), [("gone", "small", false)]);
    assert_eq!(report.found[0].falls_with, ["a.c:1 child"]);
    // A script, a string, another language: any mention holds it back.
    let (kept, held) = shown(&[("a.py", "class A:\n    def reload_all(self):\n        return 1\n    def lost_all(self):\n        return 1\n\nA()\n"), ("run.go", "package main\n\nfunc main() { reload_all() }\n")]);
    assert_eq!((kept.as_slice(), held.as_slice()), (&["A.lost_all".to_owned()][..], &["A.reload_all: run.go:3 names it".to_owned()][..]));
}

/// A name written as another declaration of its name does not name this one:
/// it stays doubtful, with no place to point at. One that truly names it is told.
#[test]
fn a_name_written_elsewhere_as_another_declaration_is_no_reason() {
    let report = run(&[
        ("a.ts", "export function Metric() {\n  return 1;\n}\nexport function used() {\n  return 3;\n}\n"),
        ("b.ts", "import { used } from './a';\nconst Metric = () => 2;\nexport function show() {\n  return Metric() + used();\n}\nshow();\n"),
    ]);
    let f = report.found.iter().find(|f| f.path == "a.ts" && f.name == "Metric").expect("Metric told");
    assert_eq!(f.group, "doubtful", "{f:?}");
    assert!(!f.safe, "{f:?}");
    assert!(f.check.iter().any(|c| c == "its name is written elsewhere too: it may be this one"), "{f:?}");
    assert!(f.check.iter().all(|c| !c.contains("b.ts")), "{f:?}");

    let report = run(&[
        ("a.py", "class A:\n    def reload_all(self):\n        return 1\n\nA()\n"),
        ("run.go", "package main\n\nfunc main() { reload_all() }\n"),
    ]);
    let f = report.found.iter().find(|f| f.name == "A.reload_all").expect("reload_all told");
    assert!(f.check.iter().any(|c| c == "run.go:3 names it"), "{f:?}");
}

#[test]
fn a_same_name_elsewhere_does_not_keep_a_file() {
    // `helper` in live_mod.py is its own declaration, and its use
    // leads to it: neither keeps dead_mod.py.
    let files = [
        ("pkg/dead_mod.py", "def helper():\n    a = 1\n    b = 2\n    c = 3\n    d = 4\n    return a + b + c + d\n"),
        ("pkg/live_mod.py", "def helper():\n    return 2\n\ndef use_it():\n    return helper()\n"),
        ("pkg/entry.py", "from .live_mod import use_it\nprint(use_it())\n"),
        ("pkg/__init__.py", ""),
    ];
    let report = run(&files);
    let f = report.found.iter().find(|f| f.kind == "file" && f.path == "pkg/dead_mod.py").expect("file told");
    assert!(f.safe && f.group == "unused", "{f:?}");
    assert!(f.check.iter().all(|c| !c.contains("names helper")), "{f:?}");
    // A use that names it from a file with no declaration of its own still keeps it.
    let mut files = files.to_vec();
    files.push(("pkg/main.go", "package main\n\nfunc main() { helper() }\n"));
    let report = run(&files);
    let f = report.found.iter().find(|f| f.kind == "file" && f.path == "pkg/dead_mod.py").expect("file told");
    assert_eq!(f.group, "doubtful", "{f:?}");
    assert!(f.check.iter().any(|c| c.contains("pkg/main.go") && c.contains("names helper")), "{f:?}");
}

#[test]
fn a_test_takes_all_of_the_file_its_import_leads_to() {
    // `from pkg_b import sources` never holds the sources of pkg_a.
    let report = run(&[
        ("pkg_a/src/pkg_a/main.py", "from pkg_a.sources import used_in_a\nprint(used_in_a())\n"),
        ("pkg_a/src/pkg_a/sources.py", "def used_in_a():\n    return 1\n\ndef unused_in_a():\n    x = 1\n    y = 2\n    z = 3\n    w = 4\n    return x + y + z + w\n"),
        ("pkg_b/src/pkg_b/sources.py", "VALUE = 10\n"),
        ("pkg_b/tests/test_sources.py", "from pkg_b import sources\n\ndef test_value(monkeypatch):\n    monkeypatch.setattr(sources, \"VALUE\", 20)\n    assert sources.VALUE == 20\n"),
    ]);
    let lost = report.found.iter().find(|f| f.name == "unused_in_a").expect("lost told");
    assert!(lost.check.iter().all(|c| !c.contains("takes all")), "{lost:?}");
    let value = report.found.iter().find(|f| f.name == "VALUE").expect("value told");
    assert!(value.check.iter().any(|c| c == "pkg_b/tests/test_sources.py:1 test_value takes all of its file"), "{value:?}");
}

#[test]
fn a_dependency_whose_bin_is_used_is_used() {
    let manifest = ("tools/package.json", "{\"name\":\"tools\",\"private\":true,\"devDependencies\":{\"@acme/foo-cli\":\"1.0.0\"}}\n");
    let lock = ("tools/package-lock.json", "{\"name\":\"tools\",\"lockfileVersion\":3,\"packages\":{\"\":{\"devDependencies\":{\"@acme/foo-cli\":\"1.0.0\"}},\"node_modules/@acme/foo-cli\":{\"version\":\"1.0.0\",\"bin\":{\"foo\":\"bin/cli.js\"}}}}\n");
    let run_rs = "use std::process::Command;\npub fn run_foo() {\n    Command::new(\"tools/node_modules/.bin/foo\").status().unwrap();\n}\n";
    let report = run(&[manifest, lock, ("tests/run.rs", run_rs)]);
    assert!(report.found.iter().all(|f| f.name != "@acme/foo-cli"), "{:?}", report.found);
    let report = run(&[manifest, lock, ("ci/run.sh", "#!/bin/sh\nnpx foo --check\n")]);
    assert!(report.found.iter().all(|f| f.name != "@acme/foo-cli"), "{:?}", report.found);
    // The word alone in code is no use of its `bin`.
    let report = run(&[manifest, lock, ("tests/run.rs", "pub fn foo() -> i32 { 1 }\nfn main() { println!(\"{}\", foo()); }\n")]);
    let f = report.found.iter().find(|f| f.name == "@acme/foo-cli").expect("dependency told");
    assert_eq!(f.check, ["remove it, then install, build and run the tests"]);
    // pnpm says it has a command of its own, whose name is not known here.
    let report = run(&[
        ("package.json", "{\"private\":true,\"devDependencies\":{\"@acme/foo-cli\":\"1.0.0\"}}\n"),
        ("pnpm-lock.yaml", "lockfileVersion: '9.0'\n\npackages:\n  '@acme/foo-cli@1.0.0':\n    resolution: {integrity: sha512-x}\n    hasBin: true\n"),
        ("main.rs", "fn main() { println!(\"hi\"); }\n"),
    ]);
    let f = report.found.iter().find(|f| f.name == "@acme/foo-cli").expect("dependency told");
    assert_eq!(f.check, ["it has a command of its own, whose name is not known here"]);
}

/// An environment name is read from code, not from a comment or a text,
/// and a prefix holds the names that begin with it.
#[test]
fn environment_reads_stand_in_code() {
    let report = run(&[
        ("api.mjs", "/** Only referenced through `process.env.MYAPP_…`, inlined at build time. */\nexport function apiBase() {\n  return process.env.MYAPP_API_BASE;\n}\n"),
        ("main.mjs", "import { apiBase } from \"./api.mjs\";\nconsole.log(apiBase());\n"),
        ("scripts/dev.mjs", "export const env = { MYAPP_API_BASE: \"http://127.0.0.1:9\" };\n"),
    ]);
    assert!(report.found.iter().all(|f| f.kind != "environment"), "{:?}", report.found.iter().map(|f| &f.name).collect::<Vec<_>>());

    let report = run(&[("app.py", "import os\n\ndef base():\n    return os.getenv(\"MYAPI_\" + suffix()), os.getenv(\"MYAPI_TOKEN\"), os.getenv(\"OTHER_TOKEN\")\n\nprint(base())\n")]);
    let names: Vec<&str> = report.found.iter().filter(|f| f.kind == "environment").map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["OTHER_TOKEN"], "{names:?}");
}

#[test]
fn signs_that_something_comes_for_it() {
    let (kept, held) = shown(&[
        ("addons/dim.py", "LEVEL = 3\n\ndef dim_lights(room):\n    return room\n"),
        ("addons/dimmer.py", "import json\nLEVELS = json.loads('[]')\nprint(1)\n"),
        ("a.rs", "#[allow(dead_code)]\nfn kept() {}\nfn lost() {}\nfn main() {}\n"),
        ("b.c", "void *malloc(unsigned long n) { return 0; }\n"),
        ("T.cs", "public class Checks { [Fact] public void Adds() { } }\n"),
        ("c.js", "export let one, two;\nexport const three = 3;\nprint(three);\n"),
        ("d.js", "import { one, two } from './c';\nprint(one, two);\n"),
    ]);
    assert_eq!(kept, ["lost"]);
    let small = run(&[("a.ts", "export type Own = { a: number };\nexport const go = (x: Own) => x;\n"), ("b.ts", "import { go } from './a';\nimport 'x';\ngo({ a: 1 });\ndeclare module 'x' {\n  interface Kept { a: number }\n}\nconst once = 1;\n")]);
    assert_eq!(small.found.iter().map(|f| (f.name.as_str(), f.group)).collect::<Vec<_>>(), [("once", "small"), ("Own", "small")]);
    assert_eq!(held.len(), 3, "{held:?}");
}

#[test]
fn what_names_without_being_seen() {
    let (kept, held) = shown(&[
        ("a.cpp", "#define SEND(name) msg##name(1)\nint msgHello(int a) { return a; }\nvoid Win::on_ok_clicked() {}\nstatic int sharedOne(void) { return 1; }\nstatic int lost_one(void) { return 1; }\n#include \"b.cpp\"\nint main() { return SEND(Hello); }\n"),
        ("b.cpp", "int hold() { return sharedOne(); }\n"),
        ("fr.ts", "<?xml version=\"1.0\"?><TS><source>x</source></TS>\n"),
        ("Tools.cs", "static class Tools { public static int Twice(this int a) => a * 2; public static int Never(this int a) => a; }\nclass Setup { static void Main() { 2.Twice(); } }\n"),
        ("mail.py", "import smtplib\nclass Shared:\n    def _print_debug(self):\n        pass\nclass Mail(Shared, smtplib.SMTP):\n    pass\nMail()\n"),
        ("Ext.php", "<?php\nabstract class Ext { public function getThing() { return 1; } }\nclass Own extends Ext { }\necho new Own;\nclass Mode { function setTitle() {} }\necho new Mode;\n"),
        ("docs/ext.md", "Extend `Ext`, call `setTitle()`.\n"),
        ("web/js/lib/copy.js", "function copied() {}\n"),
    ]);
    assert_eq!(kept, ["Tools.Never", "lost_one"]);
    assert_eq!(held.len(), 5, "{held:?}");
}

/// Code in `docs/` that no build file names and nothing outside imports is a
/// sketch for people: held back, with that reason, never safe to remove.
#[test]
fn code_in_the_documentation_is_not_told_safe_to_remove() {
    let sketch = "// Sketch written against a description, not compiled here.\n\nclass SampleGraph {\n    private val edges = HashMap<String, MutableList<String>>()\n    fun add(from: String, to: String) {\n        edges.getOrPut(from) { mutableListOf() }.add(to)\n    }\n    fun neighbors(id: String): List<String> = edges[id].orEmpty()\n    fun clear() {\n        edges.clear()\n    }\n}\n";
    let main = "fun main() {\n    println(\"app running\")\n}\n";
    let report = run(&[("docs/design/Sketch.kt", sketch), ("src/Main.kt", main)]);
    let f = report.found.iter().find(|f| f.name == "SampleGraph").expect("SampleGraph told");
    assert!(!f.safe, "{f:?}");
    assert!(f.check.iter().any(|c| c == "it stands in the documentation"), "{f:?}");
    // The same class in `src/` is told as before.
    let report = run(&[("src/Sketch.kt", sketch), ("src/Main.kt", main)]);
    let f = report.found.iter().find(|f| f.name == "SampleGraph").expect("SampleGraph told");
    assert!(f.safe, "{f:?}");
    // Named by a build file, or imported from outside, it is no sketch.
    let report = run(&[("docs/design/Sketch.kt", sketch), ("src/Main.kt", main), ("build.gradle.kts", "// docs/design/Sketch.kt\n")]);
    let f = report.found.iter().find(|f| f.name == "SampleGraph").expect("SampleGraph told");
    assert!(!f.check.iter().any(|c| c == "it stands in the documentation"), "{f:?}");
    let report = run(&[("docs/design/Sketch.kt", sketch), ("src/Main.kt", "import docs.design.SampleGraph\n\nfun helper() {\n    SampleGraph().clear()\n}\n\nfun main() {\n    println(\"app running\")\n}\n")]);
    assert!(!report.found.iter().any(|f| f.name == "SampleGraph" && f.check.iter().any(|c| c == "it stands in the documentation")), "{:?}", report.found);
}

#[test]
fn a_name_pasted_through_another_macro_is_named() {
    let (kept, _) = shown(&[("a.cpp", "#define CAT_(a, b) a##b\n#define CAT(a, b) CAT_(a, b)\nstatic int tokenPasted(int x) { return x + 31; }\nstatic int tokenLost(int x) { return x + 1; }\nint entry(int x) { return CAT(token, Pasted)(x); }\nint main() { return entry(1); }\n")]);
    assert_eq!(kept, ["tokenLost"]);
}

#[test]
fn a_type_a_macro_defines_keeps_what_it_calls() {
    let (kept, _) = shown(&[
        ("widget.c", "typedef struct _Widget Widget;\ntypedef struct { void *parent; gboolean (*draw)(Widget *w, void *cr); } WidgetClass;\nstatic gboolean widget_draw(Widget *w, void *cr) { return changed(w); }\nstatic void on_button_press(Widget *w) { handle_press(w); }\nstatic void widget_init(Widget *w) { connect_signal(w, \"button-press-event\", on_button_press); }\nstatic void widget_class_init(WidgetClass *k) { k->draw = widget_draw; }\nstatic int lost_one(void) { return 1; }\nG_DEFINE_TYPE(Widget, widget, 0)\nWidget *widget_new(void) { return g_object_new(WIDGET_TYPE, NULL); }\n"),
        ("widget.h", "#define WIDGET_TYPE (widget_get_type ())\ntypedef struct _Widget Widget;\nWidget *widget_new(void);\n"),
        ("main.c", "int main(void) { Widget *w = widget_new(); return w != 0; }\n"),
        ("box.c", "static void *box_copy(void *p) { return p; }\nstatic void box_free(void *p) { (void)p; }\nstatic int box_lost(void) { return 1; }\nG_DEFINE_BOXED_TYPE(Box, box, box_copy, box_free)\n"),
        ("iface.c", "static void iface_default_init(void *k) { (void)k; }\nstatic int iface_lost(void) { return 1; }\nG_DEFINE_INTERFACE(Iface, iface, 0)\n"),
        ("auto.c", "static void thing_free(void *p) { (void)p; }\nG_DEFINE_AUTOPTR_CLEANUP_FUNC(Thing, thing_free)\n"),
    ]);
    assert_eq!(kept, ["box_lost", "iface_lost", "lost_one"]);
}

#[test]
fn names_that_a_script_writes() {
    let (kept, _) = shown(&[
        ("gen.py", "def line(kind, name):\n    return 'bind(&impl_' + kind + '_' + name + ')'\nprint(line('a', 'b'))\n"),
        ("a.cpp", "#define MIX(n) \\\n  static int mix(int a) { \\\n    return a; }\nMIX(1)\nstatic void impl_Server_stop() {}\nstatic void lost_one() {}\nint main() { return 0; }\n"),
        ("a.rb", "module Safe\n  def dig_one\n    1\n  end\n  def self.lost_two\n    1\n  end\nend\nOther.prepend(Safe)\n"),
        ("a.php", "<?php\nclass Dates { function date_one() {} function all() { return get_class_methods($this); } }\necho (new Dates)->all();\n"),
        ("lib/x/LICENSES/MIT.txt", "MIT\n"),
        ("lib/x/src/b.php", "<?php\nclass Copied { function never() {} }\n"),
    ]);
    assert_eq!(kept, ["lost_one", "lost_two"]);
}

#[test]
fn what_libraries_of_cpp_call() {
    let (kept, held) = shown(&[
        ("a.h", "class Q_API Win : public QMain {\n  bool nativeEvent(int a) Q_DECL_OVERRIDE;\n  int plain_one();\n};\nclass Own {\n  virtual int may_be();\n  int never_one();\n};\n"),
        ("a.cpp", "#define HOOK(x) my##x\nstatic int mywglSwap(void) { return 1; }\nbool Win::nativeEvent(int a) { return a; }\nint Own::may_be() { return 1; }\nint Own::never_one() { return 1; }\nnamespace boost { void throw_exception(int) {} }\nint main() { Own o; HOOK(wglSwap)(); }\n"),
        ("a.rb", "class ::MatchData\n  def to_liquid\n    1\n  end\nend\n"),
    ]);
    assert_eq!(kept, ["Own.never_one"], "{held:?}");
}

#[test]
fn iterators_in_a_header_are_called_by_the_language() {
    let (kept, _) = shown(&[
        ("probe.h", "#pragma once\nstruct Iter {\n    int* p;\n    int* begin() { return p; }\n    int* end() { return p + 3; }\n    int lostOne() { return 1; }\n};\nint countIters(Iter it);\n"),
        ("probe.cpp", "#include \"probe.h\"\nint countIters(Iter it) { int s = 0; for (int x : it) { s += x; } return s; }\n"),
        ("main.cpp", "#include \"probe.h\"\nint main() { int arr[3] = {1, 2, 3}; return countIters(Iter{arr}); }\n"),
    ]);
    assert_eq!(kept, ["Iter.lostOne"]);
}

#[test]
fn a_chain_is_said_once_under_its_top() {
    let report = run(&[(
        "a.py",
        "def top_one(a):\n    b = a + 1\n    c = b + 1\n    return mid_one(b, c)\n\n\ndef mid_one(b, c):\n    d = b * c\n    return low_one(d)\n\n\ndef low_one(d):\n    return d\n\n\ndef ring_one(n):\n    if n:\n        return ring_two(n - 1)\n    return 0\n\n\ndef ring_two(n):\n    if n:\n        return ring_one(n - 1)\n    return 1\n\n\ndef tiny_one():\n    return 1\n\n\nprint(1)\n",
    )]);
    let of = |group: &str| report.found.iter().filter(|f| f.group == group).map(|f| (f.name.as_str(), f.total, f.falls_with.len())).collect::<Vec<_>>();
    assert_eq!(of("unused"), [("top_one", 9, 2), ("ring_one", 8, 1)]);
    assert_eq!(of("small"), [("tiny_one", 2, 0)]);
    assert!(of("chain").is_empty());
}

/// What falls with a dead top is counted only when it would itself be safe:
/// a constant made by a call stays, and the top says so.
#[test]
fn what_would_not_itself_be_safe_does_not_fall_with_it() {
    let report = run(&[("a.py", "def _unused():\n    return _ONLY\n\n_ONLY = make_thing()\n\ndef _safe_unused():\n    return _PLAIN\n\n_PLAIN = 3\n\ndef live():\n    return 1\n\nlive()\n")]);
    let top = report.found.iter().find(|f| f.name == "_unused").expect("top told");
    assert!(top.falls_with.is_empty() && top.total == top.lines, "{top:?}");
    assert!(top.check.iter().any(|c| c == "_ONLY stays: look first"), "{:?}", top.check);
    let safe = report.found.iter().find(|f| f.name == "_safe_unused").expect("safe top told");
    assert!(safe.falls_with.iter().any(|w| w.ends_with("_PLAIN")), "{safe:?}");
}

/// What falls with a listed top is only what nothing else calls once the
/// listed ones are gone: a callee a short dead caller still calls stays.
#[test]
fn what_a_short_dead_caller_still_calls_does_not_fall_with_a_listed_one() {
    let header = "#ifndef DEMO_H\n#define DEMO_H\nvoid l1(void); void l2(void); void l3(void); void l4(void);\nvoid l5(void); void l6(void); void l7(void); void l8(void);\nvoid shared_callee(void);\nvoid dead_caller_long(void);\nvoid alive_caller_short(void);\n#endif\n";
    let source = "#include \"demo.h\"\n#include <stdio.h>\nvoid l1(void) { puts(\"1\"); }\nvoid l2(void) { puts(\"2\"); }\nvoid l3(void) { puts(\"3\"); }\nvoid l4(void) { puts(\"4\"); }\nvoid l5(void) { puts(\"5\"); }\nvoid l6(void) { puts(\"6\"); }\nvoid l7(void) { puts(\"7\"); }\nvoid l8(void) { puts(\"8\"); }\n\nvoid shared_callee(void) {\n    puts(\"shared 1\");\n    puts(\"shared 2\");\n    puts(\"shared 3\");\n    puts(\"shared 4\");\n}\n\nvoid dead_caller_long(void) {\n    puts(\"dead 1\");\n    puts(\"dead 2\");\n    puts(\"dead 3\");\n    shared_callee();\n}\n\nvoid alive_caller_short(void) {\n    shared_callee();\n}\n";
    let main = "#include \"demo.h\"\nint main(void) {\n    l1(); l2(); l3(); l4(); l5(); l6(); l7(); l8();\n    return 0;\n}\n";
    let report = run(&[("demo.c", source), ("demo.h", header), ("main.c", main)]);
    let dead = report.found.iter().find(|f| f.name == "dead_caller_long").expect("long caller told");
    assert_eq!((dead.group, dead.lines, dead.total), ("unused", 6, 6), "{dead:?}");
    assert!(dead.falls_with.is_empty(), "{dead:?}");
    let alive = report.found.iter().find(|f| f.name == "alive_caller_short").expect("short caller told");
    assert_eq!(alive.group, "small", "{alive:?}");
    let shared = report.found.iter().find(|f| f.name == "shared_callee").expect("shared told");
    assert_eq!(shared.group, "chain", "{shared:?}");
    assert!(shared.used_by.as_deref().is_some_and(|u| u.ends_with("alive_caller_short")), "{shared:?}");
    assert_eq!(shared.why, "only called by alive_caller_short, which nothing names", "{shared:?}");
}

/// A function in `#if 0` is never compiled: told with `--all`, never as safe.
#[test]
fn what_is_never_compiled_is_not_safe_to_remove() {
    let header = "#ifndef CMDS_H\n#define CMDS_H\nvoid disabled_cmd(void);\nvoid compiled_dead(void);\nvoid live_cmd(void);\n#endif\n";
    let source = "#include \"cmds.h\"\n#include <stdio.h>\nvoid live_cmd(void) {\n    puts(\"live\");\n}\n#if 0\nvoid disabled_cmd(void) {\n    puts(\"disabled 1\");\n    puts(\"disabled 2\");\n    puts(\"disabled 3\");\n    puts(\"disabled 4\");\n    puts(\"disabled 5\");\n}\n#endif\n#if 1\nvoid compiled_dead(void) {\n    puts(\"compiled 1\");\n    puts(\"compiled 2\");\n    puts(\"compiled 3\");\n    puts(\"compiled 4\");\n    puts(\"compiled 5\");\n}\n#endif\n";
    let main = "#include \"cmds.h\"\nint main(void) {\n    live_cmd();\n    return 0;\n}\n";
    let report = run(&[("cmds.c", source), ("cmds.h", header), ("main.c", main)]);
    let disabled = report.found.iter().find(|f| f.name == "disabled_cmd").expect("disabled told");
    assert_eq!(disabled.group, "doubtful", "{disabled:?}");
    assert!(!disabled.safe, "{disabled:?}");
    assert_eq!(disabled.why, "never compiled (`#if 0`)", "{disabled:?}");
    let compiled = report.found.iter().find(|f| f.name == "compiled_dead").expect("compiled told");
    assert_eq!(compiled.group, "unused", "{compiled:?}");
    assert!(compiled.safe, "{compiled:?}");
}

/// A name a macro may put together is not told as safe to remove.
#[test]
fn what_a_macro_may_put_together_is_not_safe_to_remove() {
    let handlers = "#include <stdio.h>\nvoid handle_alpha(void) {\n    puts(\"a1\");\n    puts(\"a2\");\n    puts(\"a3\");\n    puts(\"a4\");\n}\n\nvoid reset_beta(void) {\n    puts(\"b1\");\n    puts(\"b2\");\n    puts(\"b3\");\n    puts(\"b4\");\n}\n";
    let main = "#define CALL_FN(name) handle_##name()\nextern void handle_alpha(void);\nint main(void) {\n    CALL_FN(alpha);\n    return 0;\n}\n";
    let header = "void handle_alpha(void);\nvoid reset_beta(void);\n";
    let report = run(&[("handlers.c", handlers), ("handlers.h", header), ("main.c", main)]);
    assert!(!report.found.iter().any(|f| f.name == "handle_alpha" && f.safe), "{:?}", report.found);
    let beta = report.found.iter().find(|f| f.name == "reset_beta").expect("beta told");
    assert_eq!(beta.group, "unused", "{beta:?}");
}

/// A call reaches whichever variant is compiled: no variant is told unused
/// while another is called.
#[test]
fn no_variant_is_unused_while_another_is_called() {
    let c = "#include <stdio.h>\n#ifdef USE_FAST\nvoid platform_init(void) {\n    puts(\"fast 1\");\n    puts(\"fast 2\");\n    puts(\"fast 3\");\n}\n#else\nvoid platform_init(void) {\n    puts(\"slow 1\");\n    puts(\"slow 2\");\n    puts(\"slow 3\");\n}\n#endif\nint main(void) {\n    platform_init();\n    return 0;\n}\n";
    let report = run(&[("mode.c", c)]);
    assert!(!report.found.iter().any(|f| f.name == "platform_init"), "{:?}", report.found);
    let swift = "#if DEBUG\nfunc modeName() -> String {\n    print(\"debug 1\")\n    print(\"debug 2\")\n    return \"debug\"\n}\n#else\nfunc modeName() -> String {\n    print(\"release 1\")\n    print(\"release 2\")\n    return \"release\"\n}\n#endif\nfunc showMode() {\n    print(modeName())\n}\nshowMode()\n";
    let report = run(&[("mode.swift", swift)]);
    assert!(!report.found.iter().any(|f| f.name == "modeName"), "{:?}", report.found);
}

#[test]
fn a_file_that_a_dead_file_loads_falls_with_it() {
    let report = run(&[
        ("src/a.js", "import { used } from './b.js';\nused();\n"),
        ("src/b.js", "export function used() { return 1; }\n"),
        ("src/old.js", "import { part } from './piece.js';\nexport function oldOne() {\n  const a = part();\n  return a;\n}\n"),
        ("src/piece.js", "export function part() {\n  return 2;\n}\n"),
    ]);
    let found: Vec<_> = report.found.iter().map(|f| (f.name.as_str(), f.group, f.lines, f.total)).collect();
    assert_eq!(found, [("old.js", "unused", 5, 8)], "{:?}", report.found);
}

#[test]
fn what_a_private_method_or_a_known_base_cannot_hide() {
    let (kept, held) = shown(&[
        ("Win.cs", "public class Win : Form {\n    private string Title_One() {\n        var a = 1;\n        var b = 2;\n        return \"\" + a + b;\n    }\n    static void Main() { new Win(); }\n}\n"),
        ("a.php", "<?php\nclass Base_One { function used() { return 1; } }\nclass Own extends Base_One {\n    function lost_one() {\n        $a = 1;\n        $b = 2;\n        return $a + $b;\n    }\n}\necho (new Own)->used();\n"),
        ("a.rb", "module Find\n  included do\n    def self.find_one\n      a = 1\n      b = 2\n      a + b\n    end\n  end\nend\nputs Entry.find_one\n"),
        ("ui/index.js", "export * from './DocLink';\nexport * from './Used';\n"),
        ("ui/DocLink.js", "export const DocLink = () => {\n  const a = 1;\n  const b = 2;\n  return a + b;\n};\n"),
        ("ui/Used.js", "export const Used = () => 1;\n"),
        ("main.js", "import { Used } from './ui';\nUsed();\n"),
    ]);
    assert_eq!(kept, ["DocLink", "Own.lost_one", "Win.Title_One"], "{held:?}");
}

/// In C# a `private` method is out of reach of a base that is not here, yet
/// frameworks may call it by its name, so it stays doubtful; `internal` and
/// `protected` the base may find by its name. In C++ `private:` is sealed.
#[test]
fn a_private_method_is_out_of_reach_of_its_base() {
    let body = "        var a = 1;\n        var b = 2;\n        var c = a + b;\n        System.Console.WriteLine(c);\n        System.Console.WriteLine(a);\n        System.Console.WriteLine(b);\n";
    let report = run(&[("Win.cs", &format!("public class Win : Window {{\n    private void Lost_One()\n    {{\n{body}    }}\n    protected void Prot_One()\n    {{\n{body}    }}\n    internal void Kept_One()\n    {{\n{body}    }}\n}}\nclass P {{ static void Main() {{ new Win(); }} }}\n"))]);
    let lost = report.found.iter().find(|f| f.name == "Win.Lost_One").expect("private method told");
    assert!(lost.check.iter().any(|c| c.contains("Window, the base of its class, is not here: some frameworks call even a private method by its name")), "{:?}", lost.check);
    assert!(!lost.safe, "{lost:?}");
    // `protected` is open to who follows the class, and the base is not here: nothing is said.
    assert!(report.found.iter().all(|f| f.name != "Win.Prot_One"), "{:?}", report.found.iter().map(|f| &f.name).collect::<Vec<_>>());
    let kept = report.found.iter().find(|f| f.name == "Win.Kept_One").expect("internal method told");
    assert!(kept.check.iter().any(|c| c.contains("Window, the base of its class, is not here")), "{:?}", kept.check);
    let cpp = "class Win : Window {\n  private:\n    int lost_one() {\n        int a = 1;\n        int b = 2;\n        int c = a + b;\n        return c;\n    }\n  protected:\n    int kept_one() {\n        int a = 1;\n        int b = 2;\n        int c = a + b;\n        return c;\n    }\n  public:\n    int entry() { return 1; }\n};\nint main() { Win w; return w.entry(); }\n";
    let report = run(&[("a.cpp", cpp)]);
    let lost = report.found.iter().find(|f| f.name.ends_with("lost_one")).expect("cpp private told");
    assert!(lost.check.iter().all(|c| !c.contains("may call it")), "{:?}", lost.check);
    let kept = report.found.iter().find(|f| f.name.ends_with("kept_one")).expect("cpp protected told");
    assert!(kept.check.iter().any(|c| c.contains("its class follows Window, which may call it")), "{:?}", kept.check);
}

/// A method of a class whose parent is not here may be called by that parent, tests or not.
#[test]
fn a_method_whose_parent_is_not_here_is_not_only_for_tests() {
    let spec = "require_relative \"../lib/store\"\nRSpec.describe MyStore do\n  it \"uses its own hooks\" do\n    expect(described_class.instance_method(:get_cookie).owner).to eq(described_class)\n  end\nend\n";
    let main = "require_relative \"lib/store\"\nputs MyStore.new\n";
    let method = "  private\n\n  def get_cookie(request)\n    raw = request.cookie_jar[@key]\n    return nil if raw.nil?\n    raw\n  end\n";
    let foreign = format!("class MyStore < ParentStore\n{method}end\n");
    let report = run(&[("lib/store.rb", &foreign), ("spec/store_spec.rb", spec), ("main.rb", main), ("docs/NOTES.md", "# Notes\n`MyStore` reads (`get_cookie`) by trying keys in order.\n")]);
    let found = report.found.iter().find(|f| f.name == "MyStore.get_cookie").expect("get_cookie told");
    assert_eq!(found.why, "its class follows ParentStore, which is not here and may call it", "{found:?}");
    assert_eq!(found.group, "doubtful", "{found:?}");
    assert!(!found.safe, "{found:?}");
    // A module taken in that is not here may call it too.
    let mixed = format!("class MyStore\n  include ExternalHooks\n{method}end\n");
    let report = run(&[("lib/store.rb", &mixed), ("spec/store_spec.rb", spec), ("main.rb", main)]);
    let found = report.found.iter().find(|f| f.name == "MyStore.get_cookie").expect("get_cookie told");
    assert_eq!(found.why, "its class takes in ExternalHooks, which is not here and may call it", "{found:?}");
    assert_eq!(found.group, "doubtful", "{found:?}");
    // A parent in the project is judged as before.
    let ours = format!("class ParentStore\nend\n\nclass MyStore < ParentStore\n{method}end\n");
    let report = run(&[("lib/store.rb", &ours), ("spec/store_spec.rb", spec), ("main.rb", main)]);
    let found = report.found.iter().find(|f| f.name == "MyStore.get_cookie").expect("get_cookie told");
    assert_eq!(found.group, "test_only", "{found:?}");
    assert!(found.why.starts_with("only tests reach it"), "{found:?}");
    // A base known to call nothing by this name too: `Base` under `models/`.
    let report = run(&[("app/models/store.rb", &format!("class MyStore < Base\n{method}end\n")), ("spec/store_spec.rb", spec)]);
    let found = report.found.iter().find(|f| f.name == "MyStore.get_cookie").expect("get_cookie told");
    assert_eq!(found.group, "test_only", "{found:?}");
}

/// What a doubtful callback alone names takes its certainty, not the dead chain's.
#[test]
fn what_only_a_doubtful_callback_names_is_doubtful() {
    let report = run(&[
        ("main.c", "extern const char *tud_descriptor_string_cb(unsigned char);\nint main(void){ return tud_descriptor_string_cb(0)!=0; }\n"),
        ("usb.c", "#include <stdint.h>\nstatic const uint8_t desc_device[18] = {18,1,4,0,0x41,0x56};\nuint8_t const *tud_descriptor_device_cb(void) { return desc_device; }\nstatic const char *string_desc_arr[3] = {\"a\",\"b\",\"c\"};\nconst char *tud_descriptor_string_cb(uint8_t index) { return string_desc_arr[index]; }\n"),
    ]);
    let desc = report.found.iter().find(|f| f.name == "desc_device").expect("desc_device told");
    assert_eq!(desc.group, "doubtful", "{desc:?}");
    assert_eq!(desc.why, "only usb.c:3 tud_descriptor_device_cb names it, which is itself doubtful: a library or a loader may ask for it", "{desc:?}");
    assert!(desc.used_by.is_none() && !desc.safe, "{desc:?}");
    assert!(report.found.iter().all(|f| f.name != "string_desc_arr" && f.name != "tud_descriptor_string_cb"), "{:?}", report.found.iter().map(|f| &f.name).collect::<Vec<_>>());
}

#[test]
fn a_go_package_at_the_root_is_offered() {
    let body = "func Never_One() int {\n\ta := 1\n\tb := 2\n\treturn a + b\n}\n";
    let library = [("go.mod", "module a.b/c\n"), ("own.go", &format!("package own\n\n{body}")), ("cmd/x/main.go", "package main\n\nfunc main() {}\n")];
    assert!(shown(&library).0.is_empty());
    let program = [("go.mod", "module a.b/c\n"), ("own/own.go", &format!("package own\n\n{body}")), ("cmd/x/main.go", "package main\n\nfunc main() {}\n")];
    assert_eq!(shown(&program).0, ["Never_One"]);
}

#[test]
fn the_forms_of_one_name_are_one_answer() {
    let report = run(&[("A.cs", "public static class Tools {
    public static int Snap(int a) {
        return Snap(a, 1);
    }
    public static int Snap(int a, int b) {
        return a * b;
    }
    static void Main() { }
}\n")]);
    assert_eq!(report.found.iter().map(|f| (f.name.as_str(), f.group, f.total, f.falls_with.len())).collect::<Vec<_>>(), [("Tools.Snap", "unused", 6, 1)]);
}

#[test]
fn what_another_language_or_a_library_calls() {
    let (kept, held) = shown(&[
        ("a.c", "#include \"a.h\"\nJNIEXPORT void JNICALL Java_com_shop_Cart_total(void *e) {}\nint shop_lost(void) { return 1; }\nvoid otShopRead(int a) {}\nG_DEFINE_TYPE(Shelf, shelf, G_TYPE_OBJECT)\nstatic void shelf_class_init(void *k) {}\nstatic int read_part(void) { return 1; }\nstatic int never_part(void) { return 1; }\nint main(void) { return 0; }\n"),
        ("a.h", "int shop_lost(void);\n"),
        ("all/one.c", "#include \"../a.c\"\nint other(void) { return read_part(); }\n"),
        ("serve.py", "from http.server import BaseHTTPRequestHandler, HTTPServer\nfrom watch.core import start\nfrom marshmallow import fields\n\n\ndef serve():\n    class Here(BaseHTTPRequestHandler):\n        def do_GET(self):\n            pass\n    HTTPServer(('', 1), Here)\n\n\nclass Hooks:\n    def on_chain_error(self):\n        pass\n\n\nstart(callbacks=[Hooks()])\n\n\nclass Shape:\n    total = fields.MethodField()\n    def get_total(self):\n        return 1\n    def get_lost(self):\n        return 1\n\n\nprint(Shape(), serve())\n"),
        ("back.py", "try:\n    from chains.core import BaseHandler\nexcept ImportError:\n    class BaseHandler:\n        pass\n\n\nclass Mine(BaseHandler):\n    def on_llm_start(self):\n        pass\n\n\nprint(Mine())\n"),
        ("view.ts", "import { ViewPlugin } from '@codemirror/view';\nclass Tips { docViewUpdate() { return 1; } }\nexport const tips = ViewPlugin.fromClass(Tips);\n"),
        ("run.ts", "import { tips } from './view';\nstart(tips);\n"),
        ("User.php", "<?php\nclass User extends Model { function getRateLimit() { return 1; } function getLostOne() { return 1; } function all() { return $this->rateLimit; } }\necho (new User)->all();\n"),
        ("shop.rb", "class Shop\n  def total_sum = 3\n  def lost_sum = 4\nend\n"),
        ("use.rb", "puts Shop.new.total_sum\n"),
        ("k.rs", "#[derive(Deserialize)]\nenum Kind { OldOne, NewOne }\nfn main() { let k: Kind = read(); }\n"),
        ("ui/generated/api.js", "export function neverCalled() {}\n"),
        ("web/package.json", "{\"dependencies\": {}}"),
        ("web/src/pages/Home.jsx", "export default function Home() { return 1; }\n"),
    ]);
    assert_eq!(kept, ["Shape.get_lost", "Shop.lost_sum", "User.getLostOne", "never_part", "shop_lost"], "{held:?}");
}

#[test]
fn what_is_installed_or_loaded() {
    let source = "#include \"lib.h\"\nint lib_open(void) { return 1; }\nint lib_lost(void) { return 1; }\nvoid shop_core_init(void) {}\nint main(void) { dlsym(0, name); return 0; }\n";
    let (kept, held) = shown(&[
        ("src/lib.c", source),
        ("src/lib.h", "int lib_open(void);\n"),
        ("src/own.h", "int lib_lost(void);\nvoid shop_core_init(void);\n"),
        ("Makefile.am", "include_HEADERS = \\\n  src/lib.h\nlib_SOURCES = src/lib.c src/own.h\n"),
        ("src/lexer.c", "#define FLEX_SCANNER\nstatic int yy_top(void) { return 1; }\n"),
        (".semgrep/a.py", "def sample_one():\n    pass\n"),
        ("client/a.go", "package client\n\nfunc WithSince() {}\n"),
        ("form.py", "class Form(BaseModel):\n    def model_post_init(self, a):\n        pass\n\n\nprint(Form())\n"),
    ]);
    assert_eq!(kept, ["lib_lost"], "{held:?}");
}

#[test]
fn a_header_named_through_a_list_is_installed() {
    let (kept, held) = shown(&[
        ("lib/Makefile.am", "lib_LTLIBRARIES = libwidget.la\nwidget_core_headers = \\\n\twidget.h\nwidget_gui_headers = gui.h\npipnodeinclude_HEADERS = $(widget_core_headers) $(widget_gui_headers)\nwidget_core_headers += extra.h\n"),
        ("lib/widget.h", "Widget *widget_new(void);\n"),
        ("lib/gui.h", "Widget *gui_new(void);\n"),
        ("lib/extra.h", "Widget *extra_new(void);\n"),
        ("lib/own.h", "int lost_new(void);\n"),
        ("lib/widget.c", "#include \"widget.h\"\nWidget *widget_new(void) { return 0; }\nWidget *gui_new(void) { return 0; }\nWidget *extra_new(void) { return 0; }\nint lost_new(void) { return 1; }\n"),
        ("main.c", "int main(void) { return 0; }\n"),
    ]);
    assert_eq!(kept, ["lost_new"], "{held:?}");
    let (kept, held) = shown(&[
        ("CMakeLists.txt", "set(widget_headers widget.h)\nlist(APPEND widget_headers extra.h)\nset(public_headers public.h)\ninstall(FILES ${widget_headers} DESTINATION include)\nset_target_properties(widget PROPERTIES PUBLIC_HEADER ${public_headers})\n"),
        ("widget.h", "int cmake_new(void);\n"),
        ("extra.h", "int extra_new(void);\n"),
        ("public.h", "int public_new(void);\n"),
        ("own.h", "int cmake_lost(void);\n"),
        ("lib.c", "int cmake_new(void) { return 0; }\nint extra_new(void) { return 0; }\nint public_new(void) { return 0; }\nint cmake_lost(void) { return 1; }\n"),
    ]);
    assert_eq!(kept, ["cmake_lost"], "{held:?}");
    let (kept, held) = shown(&[
        ("meson.build", "headers = [\n  'plugin.h',\n]\nheaders += 'extra.h'\ninstall_headers(headers)\nsingle_headers = files('single.h')\ninstall_headers(single_headers)\nplain = 'plain.h'\ninstall_headers(plain)\n"),
        ("plugin.h", "int meson_new(void);\n"),
        ("extra.h", "int meson_extra(void);\n"),
        ("single.h", "int meson_single(void);\n"),
        ("plain.h", "int meson_plain(void);\n"),
        ("own.h", "int meson_lost(void);\n"),
        ("lib.c", "int meson_new(void) { return 0; }\nint meson_extra(void) { return 0; }\nint meson_single(void) { return 0; }\nint meson_plain(void) { return 0; }\nint meson_lost(void) { return 1; }\n"),
    ]);
    assert_eq!(kept, ["meson_lost"], "{held:?}");
}

#[test]
fn an_installed_library_keeps_its_headers_through_a_list() {
    let (kept, held) = shown(&[
        ("CMakeLists.txt", "cmake_minimum_required(VERSION 3.14)\nproject(DemoLib VERSION 1.0.0 LANGUAGES CXX)\n\nadd_library(demolib math.cpp)\n\nset(_demo_targets demolib)\nlist(APPEND _demo_targets extra_lib)\ninstall(TARGETS ${_demo_targets} LIBRARY DESTINATION lib)\ninstall(DIRECTORY ${CMAKE_CURRENT_SOURCE_DIR}/ DESTINATION include FILES_MATCHING PATTERN \"*.hpp\")\n"),
        ("math.hpp", "#pragma once\n#include <vector>\nnamespace DemoLib {\ninline double publicNorm(const std::vector<double>& v) { return 1.0; }\nstd::vector<double> publicScale(const std::vector<double>& v, double k);\n}\n"),
        ("math.cpp", "#include \"math.hpp\"\nnamespace DemoLib {\nstd::vector<double> publicScale(const std::vector<double>& v, double k) { return v; }\n}\n"),
        ("extra.hpp", "#pragma once\nnamespace DemoLib {\ninline double headerOnlyHelper() { return 2.0; }\n}\n"),
        ("own.cpp", "static double lostNorm() { return 3.0; }\n"),
    ]);
    assert_eq!(kept, ["lostNorm"], "{held:?}");
    // The list is made above, and the install below it is in what it adds.
    let (kept, held) = shown(&[
        ("CMakeLists.txt", "set(MYLIB mylib)\nadd_subdirectory(sub)\n"),
        ("sub/CMakeLists.txt", "add_library(mylib sub.c)\ninstall(TARGETS ${MYLIB} DESTINATION lib)\n"),
        ("sub/sub.h", "int sub_new(void);\n"),
        ("sub/sub.c", "#include \"sub.h\"\nint sub_new(void) { return 1; }\nstatic int helper_lost(void) { return 2; }\n"),
    ]);
    assert_eq!(kept, ["helper_lost"], "{held:?}");
    // A name that cannot be read counts as installing the libraries of its file.
    let (kept, held) = shown(&[
        ("CMakeLists.txt", "add_library(mylib sub/sub.c)\ninstall(TARGETS ${WHATEVER} DESTINATION lib)\n"),
        ("sub/sub.h", "int sub_new(void);\n"),
        ("sub/sub.c", "#include \"sub.h\"\nint sub_new(void) { return 1; }\nstatic int helper_lost(void) { return 2; }\n"),
    ]);
    assert_eq!(kept, ["helper_lost"], "{held:?}");
    // Nothing installed: what the library makes is told as before.
    let (kept, held) = shown(&[
        ("CMakeLists.txt", "add_library(mylib sub/sub.c)\n"),
        ("sub/sub.h", "int sub_new(void);\n"),
        ("sub/sub.c", "#include \"sub.h\"\nint sub_new(void) { return 1; }\n"),
    ]);
    assert_eq!(kept, ["sub_new"], "{held:?}");
}

#[test]
fn a_vendored_module_is_left_out_but_counted() {
    let report = run(&[
        ("src/main.rs", "mod proto;\nfn main() { let _e = proto::api::event::EventType::TabUpdate as i32; }\nfn own_lost() {}\n"),
        ("src/proto/mod.rs", "//! Vendored verbatim from `upstream` (MIT).\n#![allow(dead_code)]\npub mod api { pub mod event { include!(\"event.rs\"); } }\n"),
        ("src/proto/event.rs", "pub enum EventType { TabUpdate }\nimpl EventType {\n    pub fn as_str_name(&self) -> i32 { 1 }\n    pub fn from_str_name(v: &str) -> i32 { 2 }\n}\n"),
        ("src/proto/orphan.rs", "pub fn orphan_lost() {}\n"),
        ("src/other.rs", "pub fn other_lost() {}\n"),
    ]);
    assert_eq!(names(&report, "unused"), ["orphan_lost", "other_lost", "own_lost"]);
    assert!(report.theirs.contains(&"src/proto/event.rs".to_owned()), "{:?}", report.theirs);
    assert!(report.theirs.contains(&"src/proto/mod.rs".to_owned()), "{:?}", report.theirs);
    // The words in a text of code, not in a comment at the head, give nothing.
    let report = run(&[("a.rs", "fn main() {}\nfn lost() { let s = \"vendored, generated by x\"; }\n")]);
    assert_eq!(names(&report, "unused"), ["lost"]);
}

#[test]
fn exports_for_nobody_are_said_once_a_file() {
    let report = run(&[
        ("a.js", "export const LIMIT = 3;\nexport function part() { return LIMIT; }\nexport function other() { return part(); }\nexport function f() { return other(); }\n"),
        ("b.js", "import { f } from './a';\nf();\n"),
        ("c.js", "import './b';\nexport const ONLY = 3;\nconsole.log(ONLY);\n"),
        ("d.js", "import './c';\n"),
    ]);
    let found: Vec<_> = report.found.iter().map(|f| (f.name.as_str(), f.group, f.falls_with.len())).collect();
    assert_eq!(found, [("part", "local_export", 2), ("ONLY", "small", 0)]);
}

#[test]
fn what_an_interface_of_another_module_asks_for() {
    let (kept, held) = shown(&[
        ("go.mod", "module a.b/c\n"),
        ("main.go", "package main\n\nimport (\n\t\"context\"\n\tsdktrace \"go.opentelemetry.io/otel/sdk/trace\"\n)\n\ntype store struct{}\n\nfunc (s *store) OnStart(_ context.Context, sp sdktrace.ReadWriteSpan) {}\n\n// ParamsFilter implements gorm.ParamsFilter.\nfunc (s *store) ParamsFilter(_ context.Context) {}\n\nfunc (s *store) Lost(_ context.Context) {}\n\nfunc main() { run(&store{}) }\n"),
        ("page.hxx", "static int AlignTo(int a) { return a; }\nstatic int NeverTo(int a) { return a; }\n"),
        ("huge.cxx", "#include \"page.hxx\"\nstatic int AlignTo(char *a) { return AlignTo(1); }\nint main() { return AlignTo(\"\"); }\n"),
    ]);
    assert_eq!(kept, ["NeverTo"], "{held:?}");
}

#[test]
fn what_is_told_in_spite_of_a_doubt() {
    let (kept, held) = shown(&[
        ("app/helpers/shop_helper.rb", "module ShopHelper\n  def lost_link(a)\n    a\n  end\nend\n"),
        ("app/models/maker.rb", "class NoticeMaker\n  def one\n    1\n  end\nend\nclass NeverMade\n  def two\n    1\n  end\nend\n"),
        ("app/models/notice.rb", "class Notice < ApplicationRecord\n  has_many :notice_makers\nend\nNotice.first\n"),
        ("ext.php", "<?php\nfunction IsJsonString($a) { return 1; }\n"),
        ("ext.js", "function IsJsonString(a) { return 1; }\nprint(IsJsonString(1));\n"),
        ("auth.go", "package main\n\nimport \"github.com/x/request\"\n\ntype extractor struct{}\n\nfunc (e extractor) ExtractToken() string { return \"\" }\n\nfunc main() { request.Parse(&extractor{}) }\n"),
    ]);
    assert_eq!(kept, ["IsJsonString", "NeverMade", "lost_link"], "{held:?}");
    let report = run(&[("a.py", "def tried():\n    return 1\n\n\nprint(1)\n"), ("test_a.py", "import a\n\nassert mock('tried')\n")]);
    assert_eq!(report.found.iter().map(|f| (f.name.as_str(), f.group)).collect::<Vec<_>>(), [("tried", "doubtful")]);
}

/// `[Item].self` names `Item` in its own file, as deleting it would not compile.
#[test]
fn a_bracketed_type_used_as_self_is_named() {
    let swift = "import Foundation\n\nstruct ErrorDetail: Decodable {\n  let message: String?\n\n  private struct Item: Decodable { let msg: String? }\n  private struct Lost: Decodable { let msg: String? }\n\n  init(from decoder: any Decoder) throws {\n    let c = try decoder.container(keyedBy: CodingKeys.self)\n    if let items = try? c.decode([Item].self, forKey: .detail) {\n      message = items.lazy.compactMap(\\.msg).first\n    } else {\n      message = nil\n    }\n  }\n\n  private enum CodingKeys: String, CodingKey { case detail }\n}\n\nfunc message(from data: Data) -> String? {\n  (try? JSONDecoder().decode(ErrorDetail.self, from: data))?.message\n}\n";
    let report = run(&[("Sources/App/ErrorDetail.swift", swift), ("Sources/App/API.swift", "import Foundation\n\npublic func handle(_ data: Data) -> String? {\n  message(from: data)\n}\n"), ("Package.swift", "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(name: \"App\", products: [.library(name: \"App\", targets: [\"App\"])], targets: [.target(name: \"App\", path: \"Sources/App\")])\n")]);
    assert!(report.found.iter().all(|f| f.name != "ErrorDetail.Item"), "{:?}", report.found.iter().map(|f| &f.name).collect::<Vec<_>>());
    let lost = report.found.iter().find(|f| f.name == "ErrorDetail.Lost").expect("Lost told");
    assert!(!lost.safe, "{lost:?}");
}

#[test]
fn swift_answers_its_protocols() {
    let report = run(&[
        ("Shop.xcodeproj/project.pbxproj", "/* OldView.swift in Sources */\n"),
        ("Shop/ShopApp.swift", "import SwiftUI\n\n@main\nstruct ShopApp: App {\n    var body: some Scene {\n        WindowGroup { CartView() }\n    }\n}\n"),
        ("Shop/CartView.swift", "import SwiftUI\n\nstruct CartView: View {\n    var body: some View {\n        Text(\"a \\(shown())\").onTapGesture { Model().start() }\n    }\n\n    private var header: some View {\n        VStack {\n            Text(\"b\")\n            Text(\"c\")\n        }\n    }\n\n    func shown() -> Int { 1 }\n}\n\n#Preview {\n    OldView()\n}\n"),
        ("Shop/OldView.swift", "import SwiftUI\n\nstruct OldView: View {\n    var body: some View {\n        Text(\"old\")\n    }\n}\n\nstruct OldView_Previews: PreviewProvider {\n    static var previews: some View {\n        OldView()\n    }\n}\n"),
        ("Shop/Model.swift", "import CoreLocation\n\nfinal class Model: NSObject, Codable {\n    private enum CodingKeys: String, CodingKey { case a }\n    func start() {}\n    @objc func tapped() {}\n    func locationManager(_ m: CLLocationManager, didFailWithError error: Error) {\n        print(error)\n    }\n    func forgotten(a: Int) -> Int {\n        let b = a + 1\n        let c = b * 2\n        return c\n    }\n    override func observe() {}\n}\n\nenum Step { case one(Int) }\n"),
        ("Shop/Model+Place.swift", "extension Model: CLLocationManagerDelegate {}\n"),
        ("Shop/Lone.swift", "struct Lone {\n    func forgotten2(a: Int) -> Int {\n        let b = a + 1\n        let c = b * 2\n        return c\n    }\n}\nlet lone = Lone()\nprint(lone, Step.self)\n"),
    ]);
    assert_eq!(names(&report, "unused"), ["CartView.header", "Lone.forgotten2", "OldView"]);
    assert_eq!(names(&report, "doubtful"), ["OldView"]);
    let old = report.found.iter().find(|f| f.name == "OldView").unwrap();
    assert!(old.why.starts_with("only a preview reaches it"), "{old:?}");
    assert!(!old.safe);
}

#[test]
fn a_preview_in_its_file_is_not_a_test_and_types_say_their_word() {
    let view = "import SwiftUI\n\nstruct CardView: View {\n    var body: some View { Text(\"x\") }\n}\n\n#Preview {\n    CardView(title: CardFixture.title)\n}\n";
    let fixture = "import Foundation\n\nenum CardFixture {\n    static let title = \"t\"\n}\n";
    let test = "import Testing\n@testable import Demo\n\n@Test func rendersCard() {\n    _ = CardView(title: CardFixture.title)\n}\n";
    let report = run(&[("Sources/CardView.swift", view), ("Sources/CardFixture.swift", fixture), ("Tests/CardViewTests.swift", test)]);
    let card = report.found.iter().find(|f| f.name == "CardView").expect("CardView told");
    assert_eq!((card.kind, card.group), ("struct", "doubtful"), "{card:?}");
    assert!(card.why.starts_with("only a preview reaches it"), "{card:?}");
    let fixture_found = report.found.iter().find(|f| f.name == "CardFixture").expect("CardFixture told");
    assert_eq!((fixture_found.kind, fixture_found.group), ("enum", "doubtful"), "{fixture_found:?}");
    assert!(names(&report, "test_only").is_empty(), "{:?}", report.found.iter().map(|f| &f.name).collect::<Vec<_>>());
    // Without the preview, only tests reach them.
    let bare = "import SwiftUI\n\nstruct CardView: View {\n    var body: some View { Text(\"x\") }\n}\n";
    let report = run(&[("Sources/CardView.swift", bare), ("Sources/CardFixture.swift", fixture), ("Tests/CardViewTests.swift", test)]);
    let card = report.found.iter().find(|f| f.name == "CardView").expect("CardView told");
    assert_eq!((card.kind, card.group), ("struct", "test_only"), "{card:?}");
    assert!(card.why.starts_with("only tests reach it"), "{card:?}");
}

#[test]
fn a_computed_property_of_swift_is_a_property() {
    let client = "import Foundation\n\npublic struct Client {\n    public init(configuration: Int) {}\n    var effectiveConfiguration: Int { 3 }\n    func method1() -> Int { 1 }\n}\n";
    let app = "import Foundation\n\n@main struct App {\n    static func main() {\n        _ = Client(configuration: 0)\n    }\n}\n";
    let test = "import Testing\n@testable import Demo\n\n@Test func checksConfig() {\n    _ = Client(configuration: 0).effectiveConfiguration\n}\n";
    let report = run(&[("Sources/Client.swift", client), ("Sources/App.swift", app), ("Tests/ClientTests.swift", test)]);
    let property = report.found.iter().find(|f| f.name == "Client.effectiveConfiguration").expect("property told");
    assert_eq!((property.kind, property.group), ("property", "test_only"), "{property:?}");
    let method = report.found.iter().find(|f| f.name == "Client.method1").expect("method told");
    assert_eq!(method.kind, "function", "{method:?}");
}

#[test]
fn a_free_function_in_a_namespace_is_no_method_without_its_class() {
    let report = run(&[
        ("error.hpp", "#pragma once\n#include <string>\n\nnamespace Outer {\nnamespace Inner {\nclass MyError {\npublic:\n    explicit MyError(const std::string& msg);\n    void append(const std::string& extra);\n    const std::string& message() const;\n    friend void printError(const MyError& e);\nprivate:\n    std::string msg_;\n};\n\nvoid printError(const MyError& e);\n}\n}\n"),
        ("error.cpp", "#include \"error.hpp\"\n\nOuter::Inner::MyError::MyError(const std::string& msg) : msg_(msg) {}\n\nvoid Outer::Inner::MyError::append(const std::string& extra) {\n    msg_ += extra;\n}\n\nconst std::string& Outer::Inner::MyError::message() const {\n    return msg_;\n}\n\nvoid Outer::Inner::printError(const MyError& e) {\n    print(e.message());\n}\n"),
        ("main.cpp", "#include \"error.hpp\"\n\nint main() {\n    Outer::Inner::MyError err(\"boom\");\n    return err.message().empty() ? 1 : 0;\n}\n"),
    ]);
    let printed = report.found.iter().find(|f| f.name == "Outer.Inner.printError").expect("printError told");
    assert_eq!(printed.group, "small", "{printed:?}");
    assert!(!printed.check.iter().any(|c| c == "its class was not found"), "{printed:?}");
    // A method whose class is nowhere here keeps that reason.
    let report = run(&[("a.cpp", "void Missing::meth1() {}\n")]);
    let meth = report.found.iter().find(|f| f.name == "Missing.meth1").expect("meth told");
    assert!(meth.check.iter().any(|c| c == "its class was not found"), "{meth:?}");
}

/// A private class that only dead code uses falls with it, though a foreign
/// base and an `@objc` method would each keep a public one: its file keeps it,
/// so nothing outside can look for it or register it.
#[test]
fn a_private_class_used_only_by_dead_code_falls_with_it() {
    let dead = "import AppKit\n\n@MainActor\nenum DeadMenu {\n    static func menu(handler: @escaping (Int) -> Void) -> NSMenu {\n        let menu = NSMenu(title: \"t\")\n        let target = OptionTarget(handler: handler)\n        menu.delegate = target\n        let item = NSMenuItem(title: \"x\", action: #selector(OptionTarget.trigger(_:)), keyEquivalent: \"\")\n        item.target = target\n        menu.addItem(item)\n        return menu\n    }\n}\n\n@MainActor\nprivate final class OptionTarget: NSObject, NSMenuDelegate {\n    private let handler: (Int) -> Void\n    init(handler: @escaping (Int) -> Void) { self.handler = handler }\n    @objc func trigger(_ sender: Any?) { handler(1) }\n}\n\nfunc usedHere(_ x: Int) -> Int { x + 1 }\n";
    let package = ("Package.swift", "// swift-tools-version: 6.0\nimport PackageDescription\nlet package = Package(name: \"Mini\", targets: [.executableTarget(name: \"Mini\", path: \"src\")])\n");
    let report = run(&[package, ("src/a.swift", dead)]);
    let menu = report.found.iter().find(|f| f.name == "DeadMenu").expect("DeadMenu told");
    assert!(menu.falls_with.iter().any(|f| f.ends_with("OptionTarget")), "{menu:?}");
    assert!(names(&report, "unused").iter().any(|n| n == "OptionTarget"), "{:?}", report.found);
    // The same class, made by living code, is not told.
    let mut live = dead.replace("DeadMenu", "LiveMenu");
    live.push_str("print(LiveMenu.menu(handler: { _ in }))\n");
    let report = run(&[package, ("src/a.swift", &live)]);
    assert!(!report.found.iter().any(|f| f.name.contains("OptionTarget") || f.falls_with.iter().any(|w| w.ends_with("OptionTarget"))), "{:?}", report.found);
    // Not private, it is kept as before.
    let open = dead.replace("private final class OptionTarget", "final class OptionTarget");
    let report = run(&[package, ("src/a.swift", &open)]);
    assert!(!report.found.iter().any(|f| f.name.contains("OptionTarget")), "{:?}", report.found);
}

/// An enumeration case is not a method of another class that shares its last
/// word: `RepairState.Pressing` does not take `Planner.Pressing` with it.
#[test]
fn an_enum_case_does_not_take_a_method_of_that_name_with_it() {
    let a = "namespace Exi;\n\npublic enum RepairState { Idle, Pressing, Done }\n\npublic sealed class RepairThing\n{\n    public RepairState State { get; private set; } = RepairState.Idle;\n    public bool Busy => State is RepairState.Pressing or RepairState.Done;\n    public void Begin() { State = RepairState.Pressing; }\n    public void Tick() { State = RepairState.Done; }\n}\n";
    let b = "namespace Exi;\n\npublic sealed class Planner\n{\n    public int Pressing() => 7;\n    public int Use() => 1;\n}\n\npublic static class Program\n{\n    public static void Main()\n    {\n        var planner = new Planner();\n        System.Console.WriteLine(planner.Use());\n    }\n}\n";
    let t = "namespace Exi.Tests;\n\npublic static class T\n{\n    public static void Check()\n    {\n        var thing = new RepairThing();\n        thing.Begin();\n        _ = thing.Busy;\n        thing.Tick();\n    }\n}\n";
    let csproj = ("exi.csproj", "<Project Sdk=\"Microsoft.NET.Sdk\">\n  <PropertyGroup>\n    <TargetFramework>net8.0</TargetFramework>\n    <ImplicitUsings>enable</ImplicitUsings>\n    <Nullable>enable</Nullable>\n    <OutputType>Exe</OutputType>\n  </PropertyGroup>\n</Project>\n");
    let report = run(&[("A.cs", &a), ("B.cs", &b), csproj, ("tests/T.cs", &t)]);
    let thing = report.found.iter().find(|f| f.name == "RepairThing").expect("RepairThing told");
    assert!(thing.falls_with.iter().any(|f| f.ends_with("RepairState")), "{thing:?}");
    assert!(!thing.falls_with.iter().any(|f| f.contains("Planner")), "{thing:?}");
    let pressing = report.found.iter().find(|f| f.name == "Planner.Pressing").expect("Planner.Pressing told alone");
    assert!(pressing.falls_with.is_empty(), "{pressing:?}");
}

/// A Swift caller reaches the Kotlin definition it calls, as a use by the
/// program, when Swift declares no name like it.
#[test]
fn a_bridged_call_counts_as_a_use_by_the_program() {
    let report = run(&[
        ("Bridge.kt", "class BridgeClient {\n    fun observe(query: String): Int = 0\n}\n"),
        ("Probe.swift", "struct Probe {\n    func snapshots() -> Int { BridgeClient().observe(query: \"q\") }\n}\n"),
        ("App.swift", "import SwiftUI\n\n@main\nstruct ShopApp: App {\n    var body: some Scene {\n        WindowGroup { Probe().snapshots() }\n    }\n}\n"),
    ]);
    assert!(!names(&report, "unused").iter().any(|n| n.starts_with("BridgeClient")), "{:?}", report.found.iter().map(|f| &f.name).collect::<Vec<_>>());
    assert!(!names(&report, "test_only").iter().any(|n| n.starts_with("BridgeClient")), "{:?}", report.found.iter().map(|f| &f.name).collect::<Vec<_>>());
}

#[test]
fn a_module_of_go_with_a_digit_in_its_name() {
    let (kept, held) = shown(&[
        ("go.mod", "module a.b/c\n"),
        ("_model.go", "package main\n\nfunc NewModel() int {\n\ta := 1\n\tb := a\n\treturn b\n}\n"),
        ("main.go", "package main\n\nimport \"github.com/x/fakes3\"\n\ntype store struct{}\n\nfunc (s *store) ListBuckets() ([]fakes3.Bucket, error) {\n\ta := 1\n\tprintln(a)\n\treturn nil, nil\n}\n\nfunc lost() int {\n\ta := 1\n\tb := a\n\treturn b\n}\n\nfunc main() { run(&store{}) }\n"),
    ]);
    assert_eq!(kept, ["lost"], "{held:?}");
}

#[test]
fn what_another_program_comes_for() {
    let body = "{\n    int b = a + 1;\n    int c = b * 2;\n    return c;\n}\n";
    let glue: String = ["one", "two", "three", "four"].iter().map(|n| format!("int glue_{n}(int a) {body}")).collect();
    let (kept, held) = shown(&[
        ("inc/a.h", "int glue_one(int a);\nint glue_two(int a);\nint glue_three(int a);\nint glue_four(int a);\nint lone(int a);\nint used(int a);\nint shim(int a);\n"),
        ("src/glue.c", glue.as_str()),
        ("src/lone.c", &format!("int lone(int a) {body}int used(int a) {body}HOOK(\"update\")\nint on_update(int a) {body}static int never(int a) {body}")),
        ("src/shim.c", &format!("int shim(int a) {body}")),
        ("tool/shim.c", &format!("int shim(int a) {body}int main() {{ return used(1); }}\n")),
        ("src/seen.cpp", &format!("extern \"C\" int asked_82C5(int a) {body}static const bool known = [] {{\n    learn();\n    learn();\n    learn();\n    return true;\n}}();\n")),
        ("src/menu.rs", "struct Menu;\n#[interface(name = \"a.b\")]\nimpl Menu {\n    fn get_layout(&self) -> u8 {\n        let a = 1;\n        let b = a;\n        b\n    }\n}\nfn main() { serve(Menu); }\n"),
    ]);
    assert_eq!(kept, ["lone", "never"], "{held:?}");
}

#[test]
fn a_base_of_another_module_keeps_its_name() {
    let (kept, held) = shown(&[
        ("app/models/document.rb", "class Document\n  def lost\n    a = 1\n    b = a\n    b\n  end\nend\nDocument.new\n"),
        ("app/models/book.rb", "module Preview\n  class Text < Nokogiri::XML::SAX::Document\n    def start_element_namespace(name)\n      a = 1\n      b = a\n      b\n    end\n  end\n  Text.new\nend\n"),
        ("changelog.go", "package main\n\nfunc main() { entries() }\n"),
        ("pending.go", "package main\n\nfunc entries() int {\n\ta := 1\n\tb := a\n\treturn b\n}\n"),
        ("phone.go", "package main\n\nfunc PendingRect() int {\n\ta := 1\n\tb := a\n\treturn b\n}\n"),
        ("app/Main.kt", "fun main() { println(Demo.pendingRect()) }\n"),
    ]);
    assert_eq!(kept, ["Document.lost"], "{held:?}");
}

#[test]
fn a_class_of_a_gem_and_a_name_of_several_classes() {
    let report = run(&[
        ("Gemfile", "source \"https://rubygems.org\"\ngem \"fast-image\"\n"),
        ("lib/patches/fast_image.rb", "class FastImage\n  def setup_http\n    @http = Safe.new(@uri)\n    @http.open\n    @http.start\n  end\nend\n"),
        ("lib/safe.rb", "class Safe\n  def initialize(uri)\n    @uri = uri\n  end\n  def open; end\n  def start; end\n\n  def forgotten(uri)\n    @uri = uri\n    @uri.open\n    @uri.host\n  end\nend\n"),
        ("lib/c.rb", "class C < Outer\n  def closing\n    @a = 1\n    @b = 2\n    super\n  end\nend\n"),
        ("lib/a.rb", "class A\n  def on_send(node)\n    node.a\n    node.b\n    node.c\n  end\nend\n"),
        ("lib/b.rb", "class B\n  def on_send(node)\n    node.d\n    node.e\n    node.f\n  end\nend\n"),
        ("main.rb", "require_relative 'lib/safe'\nSafe.new(1).open\nSafe.new(1).start\nkeep(A.new, B.new, C.new, FastImage.new)\n"),
    ]);
    let told: Vec<_> = report.found.iter().filter(|f| f.group == "unused").map(|f| f.name.as_str()).collect();
    assert_eq!(told, ["Safe.forgotten"]);
}

#[test]
fn modules_of_ruby_and_what_runs_when_a_class_is_read() {
    let filler = "    @a = 1\n    @b = 2\n    @c = 3\n";
    let report = run(&[
        ("a.rb", &format!("class Job\n  include Queue::Iterable\n  def one_step\n{filler}  end\nend\n")),
        ("b.rb", &format!("class Count\n  include Comparable\n  include Priced\n  def lost\n{filler}  end\nend\n")),
        ("c.rb", &format!("module Priced\n  extend ActiveSupport::Concern\n  included do\n    def self.lent\n{filler}    end\n  end\nend\n")),
        ("d.rb", &format!("module Web\n  class Ip\n    module More\n      def guess\n{filler}      end\n    end\n  end\nend\n")),
        ("e.rb", &format!("class Script\n  def self.parse(args)\n{filler}  end\n  begin\n    options = Script.parse(ARGV)\n  end\nend\n")),
        ("main.rb", "keep(Job.new, Count.new, Web::Ip.new)\n"),
    ]);
    let told: Vec<_> = report.found.iter().filter(|f| f.group == "unused").map(|f| f.name.as_str()).collect();
    assert_eq!(told, ["Count.lost"]);
}

#[test]
fn what_php_reaches_without_the_whole_name() {
    let body = "{\n        $a = 1;\n        $b = 2;\n        $c = 3;\n        return $a;\n    }\n";
    let class = |space: &str, name: &str| format!("<?php\nnamespace {space};\n\nclass {name}\n{{\n    public $one;\n    public $two;\n    public $three;\n    public $four;\n}}\n");
    let report = run(&[
        ("composer.json", "{\"type\": \"project\"}"),
        ("app/Sensors/Heat.php", &class("App\\Sensors", "Heat")),
        ("app/Old/Cold.php", &class("App\\Old", "Cold")),
        ("app/View/Components/Link/Hover.php", &class("App\\View\\Components\\Link", "Hover")),
        ("app/View/Components/Link/Lost.php", &class("App\\View\\Components\\Link", "Lost")),
        ("lib/Stacks.php", &class("Illuminate\\View", "Stacks")),
        ("app/Names.php", &format!("<?php\nnamespace App;\n\ntrait Names\n{{\n    public function prepareNameRule()\n    {body}}}\n")),
        ("app/Plain.php", &format!("<?php\nnamespace App;\n\ntrait Plain\n{{\n    public function nobody()\n    {body}}}\n")),
        ("app/User.php", "<?php\nnamespace App;\n\nuse Other\\Validating;\n\nclass User\n{\n    use Names, Validating;\n}\n"),
        ("app/Shop.php", "<?php\nnamespace App;\n\nclass Shop\n{\n    use Plain;\n}\n"),
        ("resources/views/a.blade.php", "<x-link.hover>a</x-link.hover>\n"),
        ("index.php", "<?php\n$name = 'App\\\\Sensors\\\\' . $argv[1];\nkeep(new $name, new App\\User, new App\\Shop);\n"),
    ]);
    let told: Vec<_> = report.found.iter().filter(|f| f.group == "unused").map(|f| f.name.as_str()).collect();
    assert_eq!(told, ["Cold", "Plain.nobody", "Lost"]);
}

#[test]
fn names_made_on_the_way() {
    let body = "\n    @a = 1\n    @b = 2\n    @c = 3\n    @a\n  end\n";
    let ruby = run(&[
        ("listener.rb", &format!("class Listener\n  def order_created(event){body}\n  def order_lost(event){body}end\n")),
        ("events.rb", "CREATED = 'order.created'\nkeep(Listener.new, CREATED)\n"),
        ("kind.rb", &format!("class Kind < Graph::Enum\n  def values_of(a){body}end\nkeep(Kind)\n")),
    ]);
    let told = |r: &Report| r.found.iter().filter(|f| f.group == "unused").map(|f| f.name.clone()).collect::<Vec<_>>();
    assert_eq!(told(&ruby), ["Listener.order_lost"]);
    let php = |name: &str| format!("    private function {name}()\n    {{\n        $a = 1;\n        $b = 2;\n        $c = 3;\n        return $a;\n    }}\n");
    let report = run(&[
        ("bot.php", &format!("<?php\nclass Bot\n{{\n    public function run($order)\n    {{\n        return $this->{{'_' . $order}}();\n    }}\n{}{}}}\n(new Bot())->run($argv[1]);\n", php("_join"), php("leave"))),
        ("box.php", &format!("<?php\nclass Box\n{{\n    public function run($order)\n    {{\n        return $this->$order();\n    }}\n{}}}\n(new Box())->run($argv[1]);\n", php("open"))),
    ]);
    assert_eq!(told(&report), ["Bot.leave"]);
}

#[test]
fn what_php_finds_on_the_way() {
    let method = |name: &str| format!("    public static function {name}()\n    {{\n        $a = 1;\n        $b = 2;\n        $c = 3;\n        return $a;\n    }}\n");
    let report = run(&[
        ("Api.php", &format!("<?php\nclass Api\n{{\n{}}}\n", method("info"))),
        ("Other.php", &format!("<?php\nclass Other\n{{\n{}}}\n", method("nobody"))),
        ("ShopController.php", &format!("<?php\nclass ShopController extends Controller\n{{\n{}}}\n", method("actionPay"))),
        ("Up.php", "<?php\nclass Up\n{\n    public static function run()\n    {\n        if (!function_exists('mb_x')) {\n            function mb_x($a)\n            {\n                $b = $a;\n                $c = $b;\n                return $c;\n            }\n        }\n    }\n}\n"),
        ("index.php", "<?php\nforeach (get_class_methods(Api::class) as $m) { echo $m; }\nUp::run();\necho mb_x(new Other(), new ShopController());\n"),
    ]);
    let told: Vec<_> = report.found.iter().filter(|f| f.group == "unused").map(|f| f.name.as_str()).collect();
    assert_eq!(told, ["Other.nobody"]);
}

#[test]
fn what_macros_of_c_make() {
    let body = "\n{\n    a = 1;\n    b = 2;\n    c = 3;\n}\n";
    let report = run(&[
        ("op.h", "#define OPT(prefix, name) { #name, prefix ## _set_ ## name, \\\n    prefix ## _get_ ## name }\n"),
        ("ao.c", &format!("#include \"op.h\"\nstatic void ao_set_rate(void){body}static void ao_get_rate(void){body}static void ao_set_lost(void){body}struct opt opts[] = {{ OPT(ao, rate) }};\nint main(void) {{ return use(opts); }}\n")),
        ("list-fake.h", "void wattr(int a);\n"),
        ("list-fake.c", &format!("#include \"list-fake.h\"\nvoid wattr(int a){body}")),
        ("win.cpp", "inline namespace States\n{\n    Q_NAMESPACE\n    enum class State { A, B, C };\n}\nvoid Win::show(List all)\n{\n    foreach (Item *i, all)\n    {\n        i->one();\n        i->two();\n        i->three();\n    }\n}\nint run(Win *w) { w->show(1); return 0; }\nint x = run(0);\n"),
    ]);
    let told: Vec<_> = report.found.iter().filter(|f| f.group == "unused").map(|f| f.name.as_str()).collect();
    assert_eq!(told, ["ao_set_lost"]);
}

#[test]
fn what_macros_of_rust_write() {
    let body = "{\n        let a = 1;\n        let b = a + 1;\n        let c = b * 2;\n        c\n    }";
    let report = run(&[
        ("Cargo.toml", "[package]\nname = \"a\"\n"),
        ("src/main.rs", &format!("macro_rules! parts {{\n    ($t:ty) => {{\n        impl Part for $t {{\n            fn piece(&self) -> u8 {body}\n        }}\n    }};\n}}\nparts!(Cart);\nfn made() -> Tokens {{\n    quote! {{\n        impl Shop {{ fn quoted(&self) -> u8 {body} }}\n    }}\n}}\nfn lost() -> u8 {body}\nfn main() {{\n    made();\n}}\n")),
    ]);
    let told: Vec<_> = report.found.iter().filter(|f| f.group == "unused").map(|f| f.name.as_str()).collect();
    assert_eq!(told, ["lost"]);
}

#[test]
fn what_the_build_of_c_brings() {
    let body = "\n{\n    a = 1;\n    b = 2;\n    c = 3;\n}\n";
    let report = run(&[
        ("src/meson.build", "headers = [\n  'plugin.h',\n]\ninstall_headers(headers, subdir: 'a')\n"),
        ("src/plugin.h", &format!("inline int with_kinds(int a){body}")),
        ("src/own.h", &format!("inline int with_nobody(int a){body}")),
        ("src/dbus.c", &format!("static int remote_strip(int a);\n#include \"remote-glue.h\"\nstatic int remote_strip(int a){body}")),
        ("src/plain.c", &format!("#include \"own.h\"\nstatic int plain_strip(int a){body}")),
        ("src/walk.c", "static void walk(int a)\n{\n    a = 1;\n    b = 2;\n    visit(&walk, a);\n}\n"),
        ("src/marked.c", &format!("SOME_ATTR_UNUSED\nstatic void dump_it(int a){body}")),
        ("src/known.c", &format!("static void known_idle(int a) __attribute__ ((unused));\nstatic void known_idle(int a){body}")),
        ("src/page.c", "struct _ShopPage\n{\n    int a;\n    int b;\n    int c;\n    int d;\n};\nG_DEFINE_FINAL(ShopPage, shop_page)\n"),
        ("src/main.c", "#include \"plugin.h\"\n#include \"own.h\"\nint main(void) { return 0; }\n"),
    ]);
    let told: Vec<_> = report.found.iter().filter(|f| f.group == "unused").map(|f| f.name.as_str()).collect();
    assert_eq!(told, ["with_nobody", "plain_strip"]);
}

#[test]
fn a_global_of_cpp_works_when_it_is_made() {
    let report = run(&[
        ("src/null.cpp", "#include \"base.h\"\nstatic FactoryOfNull made_null;\nstatic int left_alone;\nstatic const Timer<Clock> made_timer = {30, [](int a) {\n    tick(a);\n    tick(a + 1);\n    tick(a + 2);\n}};\n"),
        ("src/base.h", "struct FactoryOfNull {\n    FactoryOfNull() { all.push_back(this); }\n};\n"),
        ("src/main.cpp", "#include \"base.h\"\nint main() { return 0; }\n"),
    ]);
    let told: Vec<_> = report.found.iter().map(|f| f.name.as_str()).filter(|n| n.contains("made_")).collect();
    assert!(told.is_empty(), "{told:?}");
}

/// A namespace object whose constructor registers handlers lives for its constructor.
#[test]
fn a_cpp_object_made_for_its_constructor_is_doubtful() {
    let report = run(&[("src/app.cpp", "#include <vector>\n#include <functional>\nstatic std::vector<std::function<void()>> handlers;\nstatic void start(void) { for (auto &f : handlers) f(); }\nnamespace plug {\n    void init(void) { handlers.push_back(init); }\n    struct Adapter {\n        Adapter() { handlers.push_back(init); }\n    } adapter;\n    struct Empty {\n        Empty() {}\n    } empty_one;\n    struct Plain { int x; } plain_one;\n}\nint main(void) { start(); return 0; }\n")]);
    let adapter = report.found.iter().find(|f| f.name == "adapter").expect("adapter told");
    assert_eq!(adapter.group, "doubtful", "{adapter:?}");
    assert!(!adapter.safe, "{adapter:?}");
    assert!(adapter.check.iter().any(|c| c.starts_with("its constructor runs work when the program starts (src/app.cpp:")), "{:?}", adapter.check);
    // An empty constructor, or a plain structure: told as before.
    for name in ["empty_one", "plain_one"] {
        let found = report.found.iter().find(|f| f.name == name).expect("told as before");
        assert!(!found.check.iter().any(|c| c.contains("constructor runs work")), "{found:?}");
    }
}

/// `<case>CodingKeys` of a Codable enum is read by the compiler; one with no case is judged as before.
#[test]
fn coding_keys_of_a_case_are_read_by_the_compiler() {
    let manifest = "// swift-tools-version:5.9\nimport PackageDescription\nlet package = Package(name: \"P\", products: [.library(name: \"P\", targets: [\"P\"])], targets: [.target(name: \"P\")])\n";
    let photo = "import Foundation\npublic struct Photo: Codable {\n    enum State: Codable {\n        case waiting\n        case failed(reason: String, isRetryable: Bool)\n        enum FailedCodingKeys: String, CodingKey {\n            case reason\n            case isRetryable = \"retryable\"\n        }\n        enum BogusCodingKeys: String, CodingKey {\n            case reason\n        }\n    }\n    public var state: State = .waiting\n}\npublic enum Plain {\n    case alpha\n    enum AlphaCodingKeys: String, CodingKey {\n        case alpha\n    }\n}\n";
    let report = run(&[("Package.swift", manifest), ("Sources/P/A.swift", photo)]);
    assert!(report.found.iter().all(|f| !f.name.ends_with("FailedCodingKeys")), "{:?}", report.found.iter().map(|f| &f.name).collect::<Vec<_>>());
    assert!(report.found.iter().any(|f| f.name.ends_with("BogusCodingKeys")), "{:?}", report.found.iter().map(|f| &f.name).collect::<Vec<_>>());
    assert!(report.found.iter().any(|f| f.name.ends_with("AlphaCodingKeys")), "{:?}", report.found.iter().map(|f| &f.name).collect::<Vec<_>>());
    // The conformance may come from an extension in another file.
    let plain = "import Foundation\npublic enum State {\n    case failed(reason: String)\n    enum FailedCodingKeys: String, CodingKey {\n        case reason\n    }\n    enum BogusCodingKeys: String, CodingKey {\n        case reason\n    }\n}\npublic var state: State = .waiting\n";
    let report = run(&[("Package.swift", manifest), ("Sources/P/A.swift", plain), ("Sources/P/Ext.swift", "import Foundation\nextension State: Codable {}\n")]);
    assert!(report.found.iter().all(|f| !f.name.ends_with("FailedCodingKeys")), "{:?}", report.found.iter().map(|f| &f.name).collect::<Vec<_>>());
    assert!(report.found.iter().any(|f| f.name.ends_with("BogusCodingKeys")), "{:?}", report.found.iter().map(|f| &f.name).collect::<Vec<_>>());
}

/// What only a story shows is doubtful, not used by tests only.
#[test]
fn what_only_a_story_shows_is_doubtful() {
    let button = "export const Button = () => { const a = 1; const b = 2; return a + b; };\n";
    let story = "import { Button } from './button';\nexport default { component: Button };\nexport const Primary = { args: {} };\n";
    let report = run(&[("src/button.tsx", button), ("src/button.stories.tsx", story), ("src/main.ts", "console.log(1);\n")]);
    let found = report.found.iter().find(|f| f.name == "Button").expect("Button told");
    assert_eq!(found.group, "doubtful", "{found:?}");
    assert!(found.why.starts_with("only a preview reaches it"), "{found:?}");
    assert!(!found.safe, "{found:?}");
    // Shown by the program itself: not told.
    let shown = run(&[("src/button.tsx", button), ("src/button.stories.tsx", story), ("src/main.ts", "import { Button } from './button';\nconsole.log(Button);\n")]);
    assert!(shown.found.iter().all(|f| f.name != "Button"), "{:?}", shown.found.iter().map(|f| &f.name).collect::<Vec<_>>());
}

#[test]
fn names_that_a_program_goes_through() {
    let body = "\n    a = 1\n    b = 2\n    c = 3\n    return a + b + c\n\n";
    let report = run(&[
        ("e2e.py", &format!("def test_login():{body}def open_shop():{body}TESTS = [v for k, v in list(globals().items()) if k.startswith('test_')]\nfor t in TESTS:\n    t()\n")),
        ("cases.py", &format!("def test_paid():{body}def check_sent():{body}")),
        ("jobs.py", &format!("def nightly():{body}")),
        ("run.py", "import jobs\nfor name in dir(jobs):\n    getattr(jobs, name)()\n"),
        ("alone.py", &format!("import run\nimport e2e\nimport cases\ndef lonely():{body}if __name__ == '__main__':\n    print(cases.LIMIT)\n")),
    ]);
    let told: Vec<_> = report.found.iter().filter(|f| f.group == "unused").map(|f| f.name.as_str()).collect();
    assert_eq!(told, ["lonely", "check_sent"]);
}

#[test]
fn what_is_kept_on_purpose_and_what_goes() {
    let body = "{\n    $a = 1;\n    $b = 2;\n    return $a + $b;\n}\n";
    let report = run(&[
        ("a.php", &format!("<?php\n/**\n * This function is never called, but holds texts to translate.\n */\nfunction dummy_texts()\n{body}\nfunction left_there()\n{body}\necho 1;\n")),
        ("b.js", "export function used_here(a) {\n  const b = a + 1;\n  const c = b + 1;\n  return c;\n}\nconsole.log(used_here(1));\n"),
        ("c.js", "import './b.js';\n"),
    ]);
    let told: Vec<_> = report.found.iter().filter(|f| gate::SHOWN.contains(&f.group)).map(|f| (f.name.as_str(), f.kind, f.safe)).collect();
    assert_eq!(told, [("left_there", "function", true), ("used_here", "export", false)]);
    assert!(report.found.iter().any(|f| f.kind == "export" && f.why.starts_with("only the word `export` can go")));
}

#[test]
fn a_type_alias_is_a_type_not_a_constant() {
    let report = run(&[("src/lib.rs", "use std::sync::Arc;\npub struct Client;\npub type SharedClient = Arc<Client>;\npub const LIMIT: u32 = 1;\n")]);
    let kind = |name: &str| report.found.iter().find(|f| f.name == name).map(|f| f.kind);
    assert_eq!(kind("SharedClient"), Some("type"));
    assert_eq!(kind("LIMIT"), Some("constant"));
}

#[test]
fn what_the_build_and_the_slots_call() {
    let body = " {\n    let a = 1;\n    let b = 2;\n    let c = 3;\n    a + b + c\n}\n";
    let cpp = "\n{\n    a = 1;\n    b = 2;\n    c = 3;\n}\n";
    let report = run(&[
        ("core/Cargo.toml", "[package]\nname = \"core\"\n"),
        ("core/src/lib.rs", "mod natives;\ninclude!(concat!(env!(\"OUT_DIR\"), \"/table.rs\"));\n"),
        ("core/src/natives.rs", &format!("pub fn from_table() -> i32{body}")),
        ("app/Cargo.toml", "[package]\nname = \"app\"\n"),
        ("app/src/main.rs", "mod own;\nfn main() {}\n"),
        ("app/src/own.rs", &format!("pub fn from_nobody() -> i32{body}")),
        ("qt/view.h", "class View {\npublic slots:\n    void handleTopic(int a);\npublic:\n    void leftAlone(int a);\n    void wheel(int a);\n};\n"),
        ("qt/view.cpp", &format!("#include \"view.h\"\nvoid View::handleTopic(int a){cpp}void View::leftAlone(int a){cpp}void View::wheel(int a)\n{{\n    a = 1;\n    b = 2;\n    c = 3;\n    QView::wheel(a);\n}}\nint main() {{\n    View v;\n    v.metaObject()->method(1);\n}}\n")),
    ]);
    let mut told: Vec<_> = report.found.iter().filter(|f| f.group == "unused").map(|f| f.name.as_str()).collect();
    told.sort_unstable();
    assert_eq!(told, ["View.leftAlone", "from_nobody"]);
}

#[test]
fn a_file_named_in_several_words() {
    let body = "export function made(a) {\n  const b = a + 1;\n  const c = b + 1;\n  return c;\n}\n";
    let report = run(&[
        ("src/index.js", "import { one } from './one.js';\none();\n"),
        ("src/one.js", "export function one() {\n  return 1;\n}\n"),
        ("src/pristine-globals.js", body),
        ("src/left-behind.js", &body.replace("made", "other_made")),
        ("build.mjs", "bundle({ inject: ['dist/pristine-globals.js'] });\n"),
        ("package.json", "{\"main\": \"src/index.js\", \"scripts\": {\"build\": \"node build.mjs\"}}"),
    ]);
    let told: Vec<_> = report.found.iter().filter(|f| f.group == "unused").map(|f| f.name.as_str()).collect();
    assert_eq!(told, ["left-behind.js"]);
}

#[test]
fn a_base_that_goes_through_its_methods() {
    let body = "\n    {\n        $a = 1;\n        $b = 2;\n        return $a + $b;\n    }\n";
    let report = run(&[
        ("Remote.php", "<?php\nabstract class Remote\n{\n    public function all()\n    {\n        $r = new ReflectionClass($this);\n        return $r->getMethods();\n    }\n}\n"),
        ("Acl.php", &format!("<?php\nclass Acl extends Remote\n{{\n    public function addAcl(){body}}}\n")),
        ("Own.php", &format!("<?php\nclass Own\n{{\n    public function addOwn(){body}}}\n")),
        ("index.php", "<?php\n$a = new Acl();\n$a->all();\nstart(new Own());\n"),
    ]);
    let told: Vec<_> = report.found.iter().filter(|f| f.group == "unused").map(|f| f.name.as_str()).collect();
    assert_eq!(told, ["Own.addOwn"]);
}

/// Each of these broke the build or the tests of a real project once it was taken out.
#[test]
fn what_only_the_compiler_calls() {
    let report = run(&[
        ("a.cs", "using System;\npublic record Row(int Seconds)\n{\n    private bool PrintMembers(System.Text.StringBuilder to)\n    {\n        to.Append(Seconds);\n        return true;\n    }\n\n    void IDone.Finished(Action then)\n    {\n        then();\n    }\n}\nclass Two { static void Main() { new Row(1); } }\n"),
        ("b.cpp", "#include <shared_mutex>\nclass Gate {\npublic:\n    void lock_shared() {\n        n++;\n    }\n    void forgotten() {\n        n--;\n    }\n    int n;\n};\nint main() {\n    Gate g;\n    std::shared_lock<Gate> l(g);\n}\n"),
        ("c.rs", "fn _is_an_object(_: &dyn Send) {}\n\nfn main() {}\n"),
        ("TestAssemblies/One/Slice.cs", "namespace One;\npublic class Slice\n{\n    public int A;\n}\n"),
    ]);
    assert_eq!(names(&report, "unused"), ["Gate.forgotten"]);
}

/// Files without an extension whose first line says their language.
#[test]
fn scripts_that_a_person_runs() {
    let report = run(&[
        ("bin/rails", "#!/usr/bin/env ruby\nAPP_PATH = File.expand_path('../config/application', __dir__)\nrequire 'rails/commands'\n"),
        ("bin/count", "#!/usr/bin/env -S uv run --script\nimport sys\n\ndef lost_sum(a):\n    b = a + 1\n    c = b * 2\n    return c\n\nprint(len(sys.argv))\n"),
        ("bin/ship", "#!/bin/sh\necho ship\n"),
        ("NOTES", "lost_things\n"),
    ]);
    let told: Vec<_> = report.found.iter().map(|f| (f.name.as_str(), f.group)).collect();
    // The constant is held back: what the script loads may read it.
    assert_eq!(told, [("lost_sum", "small"), ("APP_PATH", "doubtful")]);
    assert_eq!((report.files_read, report.not_read.as_deref()), (2, Some("1 file in Shell")));
}

#[test]
fn a_constant_in_a_pattern_is_used() {
    let report = run(&[("lib.rs", "const AWAY: usize = 5;\nconst OTHER: usize = 6;\nconst LOST: usize = 7;\nstruct Unit;\npub fn check(count: usize) -> bool {\n    let away = (Some(\"x\"), count);\n    if let (Some(code), AWAY) = &away {\n        let _ = code;\n        return true;\n    }\n    matches!(count, OTHER) || matches!(count, Unit)\n}\nfn main() { println!(\"{}\", check(5)); }\n")]);
    assert_eq!(names(&report, "unused"), ["LOST"]);
    // A binding of the same name, in a file holding no such constant, uses nothing.
    let report = run(&[
        ("a.rs", "pub fn check(count: usize) -> usize {\n    let AWAY = count;\n    AWAY\n}\nfn main() { println!(\"{}\", check(5)); }\n"),
        ("b.rs", "pub const AWAY: usize = 5;\n"),
    ]);
    assert_eq!(names(&report, "unused"), ["AWAY"]);
}

#[test]
fn a_test_named_file_its_declaration_decides() {
    let run_with = |mods: &str| {
        run(&[
            ("src/lib.rs", "pub mod commands;\npub mod output;\n"),
            ("src/main.rs", "fn main() { commands::dispatch(); }\n"),
            ("src/commands/mod.rs", mods),
            ("src/commands/connect_test.rs", "use crate::output::Connected;\npub fn command() {\n    let c = Connected;\n    println!(\"{}\", c.text());\n}\n"),
            ("src/output.rs", "pub struct Connected;\nimpl Connected {\n    pub fn text(&self) -> String { thousands(1234) }\n}\nfn thousands(number: u64) -> String { number.to_string() }\n"),
        ])
    };
    let report = run_with("pub mod connect_test;\npub fn dispatch() { connect_test::command(); }\n");
    assert!(names(&report, "test_only").is_empty(), "{:?}", report.found.iter().map(|f| (f.name.as_str(), f.group)).collect::<Vec<_>>());
    assert!(!names(&report, "unused").iter().any(|n| n == "Connected" || n == "thousands"));
    let report = run_with("#[cfg(test)]\npub mod connect_test;\npub fn dispatch() { connect_test::command(); }\n");
    // The program is right here, not this expectation as first written: `Connected`
    // is doubtful, as it was before the repair, because its own file names it again
    // at `impl Connected` (output.rs:2), outside the span of `struct Connected;`.
    // What the declaration decides is that only tests reach it, and `thousands`,
    // which only `Connected.text` calls, is test-only.
    assert_eq!(names(&report, "test_only"), ["thousands"]);
    let connected = report.found.iter().find(|f| f.name == "Connected").unwrap();
    assert_eq!(connected.group, "doubtful");
    assert!(connected.why.starts_with("only tests reach it"), "{}", connected.why);
    // What such a file marks as a test itself stays one: nobody calls a `#[test]`.
    let report = run(&[
        ("src/main.rs", "mod pki_test;\nfn main() { pki_test::make(); }\n"),
        ("src/pki_test.rs", "pub fn make() { println!(\"a\"); }\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn it_makes() { make(); }\n}\n"),
    ]);
    assert!(report.found.is_empty(), "{:?}", report.found.iter().map(|f| f.name.as_str()).collect::<Vec<_>>());
    // `mod service;` says nothing of what is below `service/`.
    let report = run(&[
        ("src/main.rs", "mod service;\nfn main() { service::go(); }\n"),
        ("src/service.rs", "pub fn go() { println!(\"a\"); }\n\n#[cfg(test)]\n#[path = \"service/go_tests.rs\"]\nmod checks;\n"),
        ("src/service/go_tests.rs", "fn held() -> u32 { 1 }\n\n#[test]\nfn goes() { assert_eq!(held(), 1); super::go(); }\n"),
    ]);
    assert!(report.found.is_empty(), "{:?}", report.found.iter().map(|f| f.name.as_str()).collect::<Vec<_>>());
    // Under a crate's `tests/` folder, no declaration is needed.
    let report = run(&[
        ("src/lib.rs", "pub mod output;\n"),
        ("src/output.rs", "pub struct Connected;\nimpl Connected {\n    pub fn text(&self) -> String { thousands(1234) }\n}\nfn thousands(number: u64) -> String { number.to_string() }\n"),
        ("tests/connect_test.rs", "use probe::output::Connected;\nfn main() {\n    let c = Connected;\n    println!(\"{}\", c.text());\n}\n"),
    ]);
    assert_eq!(names(&report, "test_only"), ["thousands"], "{:?}", report.found.iter().map(|f| (f.name.as_str(), f.group)).collect::<Vec<_>>());
    let connected = report.found.iter().find(|f| f.name == "Connected").unwrap();
    assert_eq!(connected.group, "doubtful");
    assert!(connected.why.starts_with("only tests reach it"), "{}", connected.why);
}

#[test]
fn a_name_in_a_string_is_doubtful() {
    let worker = "package ex;\npublic class Worker {\n    private String greet(String name) {\n        StringBuilder sb = new StringBuilder();\n        sb.append(\"hello \");\n        sb.append(name);\n        return sb.toString();\n    }\n    public String run() {\n        return greetCached();\n    }\n    private String greetCached() {\n        return \"cached\";\n    }\n}\n";
    let app = "package ex;\npublic class App {\n    public static void main(String[] args) {\n        System.out.println(new Worker().run());\n    }\n}\n";
    let named = |name: &str| format!("package ex;\nimport java.lang.reflect.Method;\npublic class WorkerTest {{\n    public void testGreet() throws Exception {{\n        Method m = Worker.class.getDeclaredMethod(\"{name}\", String.class);\n        m.invoke(new Worker(), \"bob\");\n    }}\n}}\n");
    let shown_with = |name: &str| {
        shown(&[
            ("src/main/java/ex/App.java", app),
            ("src/main/java/ex/Worker.java", worker),
            ("src/test/java/ex/WorkerTest.java", &named(name)),
        ])
    };
    let (kept, held) = shown_with("greet");
    assert_eq!(held, ["Worker.greet: look: src/test/java/ex/WorkerTest.java:5 writes its name in a string"]);
    assert!(!kept.iter().any(|n| n == "Worker.greet"));
    let (kept, held) = shown_with("ex.Worker.greet");
    assert_eq!(held, ["Worker.greet: look: src/test/java/ex/WorkerTest.java:5 writes its name in a string"]);
    assert!(!kept.iter().any(|n| n == "Worker.greet"));
    let (kept, _) = shown_with("other");
    assert!(kept.iter().any(|n| n == "Worker.greet"), "{kept:?}");
}

/// A name written whole in a string counts only where it can call the code:
/// a call argument, or a handler value. A log line and a plain print do not.
#[test]
fn a_name_in_a_string_counts_only_where_it_can_call() {
    let worker = "package ex;\npublic class Worker {\n    private String greet(String name) {\n        StringBuilder sb = new StringBuilder();\n        sb.append(\"hello \");\n        sb.append(name);\n        return sb.toString();\n    }\n    public String run() {\n        return greetCached();\n    }\n    private String greetCached() {\n        return \"cached\";\n    }\n}\n";
    let app = "package ex;\npublic class App {\n    public static void main(String[] args) {\n        System.out.println(new Worker().run());\n    }\n}\n";
    let shown_with_line = |line: &str| {
        shown(&[
            ("src/main/java/ex/App.java", app),
            ("src/main/java/ex/Worker.java", worker),
            ("src/test/java/ex/WorkerTest.java", &format!("package ex;\npublic class WorkerTest {{\n    public void testGreet() {{\n        {line}\n    }}\n}}\n")),
        ])
    };
    // A handler value counts, as a call argument does.
    let (kept, held) = shown_with_line("String handler = \"greet\";");
    assert!(held.iter().any(|h| h.starts_with("Worker.greet: look: src/test/java/ex/WorkerTest.java:")), "{held:?}");
    assert!(!kept.iter().any(|n| n == "Worker.greet"), "{kept:?}");
    // A log line does not.
    let (kept, held) = shown_with_line("System.out.println(\"greet\");");
    assert!(kept.iter().any(|n| n == "Worker.greet"), "{kept:?} {held:?}");
    assert!(!held.iter().any(|h| h.starts_with("Worker.greet:")), "{held:?}");
    // The same in Python, for a name that only its own function could reach.
    let py = |other: &str| {
        shown(&[
            ("main.py", "def outer():\n    def greeted():\n        return 1\n    return 2\n\nouter()\n"),
            ("other.py", other),
        ])
    };
    let (kept, held) = py("value = getattr(x, \"greeted\")\n");
    assert!(held.iter().any(|h| h.starts_with("outer.greeted: look:")), "{held:?} {kept:?}");
    let (kept, held) = py("print(\"greeted\")\n");
    assert!(kept.iter().any(|n| n == "outer.greeted"), "{kept:?} {held:?}");
    assert!(!held.iter().any(|h| h.starts_with("outer.greeted:")), "{held:?}");
}

/// `OtherState.Error` is not `UiState.Error`, and `"Error"` in a test is a
/// provider's name, not the class: neither names it. The same words with
/// their own holder do.
#[test]
fn another_types_error_and_a_strings_error_name_nothing() {
    let main_vm = "package demo\n\nclass MainVm {\n    sealed class UiState {\n        object Ready : UiState()\n        class Error(val message: String) : UiState()\n    }\n    fun show(state: UiState): String {\n        return when (state) {\n            is UiState.Ready -> \"ready\"\n            else -> \"other\"\n        }\n    }\n}\n\nfun main() {\n    println(MainVm().show(MainVm.UiState.Ready))\n}\n";
    let other_vm = "package demo\n\nclass OtherVm {\n    sealed class OtherState {\n        object Ready : OtherState()\n        class Error(val message: String) : OtherState()\n    }\n    fun load(): OtherState {\n        return OtherState.Error(\"x\")\n    }\n}\n";
    let dead = |state: &str| format!("package demo\n\nclass DeadScreen {{\n    fun renderDead(state: OtherVm.OtherState): String {{\n        return when (state) {{\n            is OtherVm.OtherState.Ready -> \"ready\"\n            is {state} -> \"error\"\n            else -> \"other\"\n        }}\n    }}\n}}\n");
    let test = "package demo\n\ninterface Provider {\n    val name: String\n    fun given(): String\n}\n\nclass AgentTest {\n    val errorProvider = object : Provider {\n        override val name = \"Error\"\n        override fun given(): String {\n            return \"given\"\n        }\n    }\n}\n";
    fn error_in(report: &Report) -> &Finding {
        report.found.iter().find(|f| f.name == "MainVm.UiState.Error").expect("UiState.Error told")
    }
    let report = run(&[("src/main/kotlin/demo/MainVm.kt", main_vm), ("src/main/kotlin/demo/OtherVm.kt", other_vm), ("src/main/kotlin/demo/DeadScreen.kt", &dead("OtherVm.OtherState.Error")), ("src/test/kotlin/demo/AgentTest.kt", test)]);
    let f = error_in(&report);
    // One line: small, not unused. Nothing names it: the other holder
    // and the string are not counted, and its constructor is not told.
    assert_eq!(f.group, "small", "{f:?}");
    assert!(f.why.starts_with("nothing") && !f.why.contains("also at"), "{f:?}");
    assert!(f.check.iter().all(|c| !c.contains("dead code names it too")), "{f:?}");
    assert!(f.falls_with.is_empty(), "{f:?}");
    // The same state, named by its own holder, in dead code and in a test.
    // In dead code it falls with the dead screen that names it.
    let report = run(&[("src/main/kotlin/demo/MainVm.kt", main_vm), ("src/main/kotlin/demo/DeadScreen.kt", &dead("MainVm.UiState.Error").replace("OtherVm.OtherState", "MainVm.UiState"))]);
    let dead_top = report.found.iter().find(|f| f.name == "DeadScreen").expect("DeadScreen told");
    assert!(dead_top.falls_with.iter().any(|w| w.ends_with("MainVm.UiState.Error")), "{dead_top:?}");
    assert!(report.found.iter().all(|f| f.name != "MainVm.UiState.Error"), "{:?}", report.found.iter().map(|f| &f.name).collect::<Vec<_>>());
    let checked = "package demo\n\nclass AgentTest {\n    fun check(): String {\n        return MainVm.UiState.Error(\"x\").message\n    }\n}\n";
    let report = run(&[("src/main/kotlin/demo/MainVm.kt", main_vm), ("src/test/kotlin/demo/AgentTest.kt", checked)]);
    let f = error_in(&report);
    assert!(f.why.starts_with("only tests reach it"), "{f:?}");
}

/// `#[serde(default = "x")]` and `GetMethod("X")` name what they say.
#[test]
fn a_function_named_in_an_attribute_or_by_reflection_is_used() {
    let rust = run(&[
        ("Cargo.toml", "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n"),
        ("src/main.rs", "#[derive(serde::Deserialize, Debug)]\nstruct Conf {\n    #[serde(default = \"default_ttl\")]\n    ttl: u32,\n}\n\nfn default_ttl() -> u32 {\n    let base = 10;\n    base * 6\n}\n\nfn main() {\n    let conf: Conf = serde_json::from_str(\"{}\").unwrap();\n    println!(\"{conf:?}\");\n}\n"),
    ]);
    assert!(rust.found.iter().all(|f| f.name != "default_ttl"), "{:?}", rust.found);
    let sharp = run(&[("Program.cs", "using System;\nusing System.Reflection;\n\nclass Shown\n{\n    internal int Scanned()\n    {\n        var x = 4;\n        return x * 2;\n    }\n}\n\nclass Program\n{\n    static void Main()\n    {\n        var m = typeof(Shown).GetMethod(\"Scanned\", BindingFlags.NonPublic | BindingFlags.Instance);\n        Console.WriteLine(m.Invoke(new Shown(), null));\n    }\n}\n")]);
    assert!(sharp.found.iter().all(|f| !f.name.ends_with("Scanned")), "{:?}", sharp.found);
}

#[test]
fn a_global_assignment_is_no_second_function() {
    let report = run(&[("probe.py", "PRED = lambda s: \"default\" in s\n\ndef poll(pred):\n    return pred(\"default text\")\n\ndef main():\n    global PRED\n    import sys\n    if len(sys.argv) > 1:\n        PRED = lambda s: sys.argv[1] in s\n    return poll(PRED)\n")]);
    let told: Vec<_> = report.found.iter().map(|f| f.name.as_str()).collect();
    assert!(!told.iter().any(|n| *n == "main.PRED" || *n == "PRED"), "{told:?}");
    // Without `global`, a lambda that nothing reads is told.
    let report = run(&[("probe.py", "def main():\n    pred = lambda s: True\n    return 1\n\nmain()\n")]);
    assert!(names(&report, "unused").iter().any(|n| n == "main.pred"), "{:?}", names(&report, "unused"));
    // `nonlocal` assigns the enclosing function's variable too.
    let report = run(&[("probe.py", "def poll(pred):\n    return pred(\"x\")\n\ndef outer():\n    pred = lambda s: \"a\" in s\n    def setter():\n        nonlocal pred\n        pred = lambda s: \"b\" in s\n    setter()\n    return poll(pred)\n\nouter()\n")]);
    let told: Vec<_> = report.found.iter().map(|f| f.name.as_str()).collect();
    assert!(!told.iter().any(|n| *n == "setter.pred" || *n == "outer.pred"), "{told:?}");
}

/// A function called by its name in a string is never told without a caller.
#[test]
fn a_name_in_a_string_may_be_a_call() {
    let body = "{\n    const a = x + 1;\n    const b = a * 2;\n    console.log(a, b);\n    return b;\n}\n";
    let report = run(&[("package.json", "{\"name\": \"shop\", \"private\": true, \"main\": \"main.js\"}"), ("main.js", "const tools = require('./tools');\nconst asked = { name: 'createUser' };\ntools[asked.name](1);\nconst other = ['dropUser'];\nother.forEach((n) => tools[n](2));\n"), ("tools.js", &format!("function createUser(x) {body}function dropUser(x) {body}module.exports = {{ createUser, dropUser }};\n"))]);
    assert!(names(&report, "unused").is_empty(), "{:?}", names(&report, "unused"));
}

/// `Self.slug(…)`, `Self::slug(…)` and a call through a subclass or an alias reach the function, even beside another type with the same name.
#[test]
fn a_call_on_self_or_on_a_subclass_names_the_function() {
    let body = "{\n        let a = x + 1\n        let b = a * 2\n        let c = b * 3\n        return c\n    }\n";
    let report = run(&[
        ("Sources/App/main.swift", "print(Overlay().go(1))\nprint(Child.plain(2))\n"),
        ("Sources/App/Overlay.swift", &format!("struct Overlay {{\n    func go(_ x: Int) -> Int {{ Self.slug(x) }}\n    private static func slug(_ x: Int) -> Int {body}}}\nclass Base {{\n    static func plain(_ x: Int) -> Int {body}}}\nclass Child: Base {{}}\n")),
        ("Sources/App/Other.swift", &format!("enum Other {{\n    static func slug(_ x: Int) -> Int {body}    static func plain(_ x: Int) -> Int {body}}}\n")),
    ]);
    let told: Vec<&str> = report.found.iter().map(|f| f.name.as_str()).collect();
    assert!(!told.iter().any(|n| ["Overlay.slug", "Base.plain"].contains(n)), "{told:?}");
    let rust = "{\n        let a = x + 1;\n        let b = a * 2;\n        let c = b * 3;\n        c\n    }\n";
    let report = run(&[("Cargo.toml", "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"), ("src/main.rs", &format!("struct Rate;\nimpl Rate {{\n    fn go(x: u32) -> u32 {{ Self::gain(x) }}\n    fn gain(x: u32) -> u32 {rust}}}\nstruct Cost;\nimpl Cost {{\n    fn gain(x: u32) -> u32 {rust}}}\nfn main() {{ println!(\"{{}}\", Rate::go(1)); }}\n"))]);
    let told: Vec<&str> = report.found.iter().map(|f| f.name.as_str()).collect();
    assert!(!told.contains(&"Rate.gain"), "{told:?}");
}

/// `self._after` names the `_after` of its own class, and a call on a variable of known type
/// names only that type's method, even beside another class with methods of the same names.
/// A receiver of unknown type may be any of them.
#[test]
fn self_and_a_typed_variable_name_only_their_class() {
    let guard = "class RepeatGuard:\n    def register_hooks(self, registry):\n        registry.add_callback(AfterEvent, self._after)\n\n    def _after(self, event):\n        return event\n";
    let sink = "class MediaSink:\n    def register_hooks(self, registry):\n        registry.add_callback(AfterEvent, self._after)\n\n    def _after(self, event):\n        return event\n";
    let app = "from guard import RepeatGuard\nfrom sink import MediaSink\n\ndef main():\n    return (RepeatGuard(), MediaSink())\n\nmain()\n";
    let report = run(&[
        ("guard.py", guard),
        ("sink.py", sink),
        ("app.py", app),
        ("test_hooks.py", "from guard import RepeatGuard\n\ndef test_hooks(reg):\n    g = RepeatGuard()\n    g.register_hooks(reg)\n"),
    ]);
    let find = |name: &str| report.found.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("{name} told: {:?}", report.found.iter().map(|f| f.name.as_str()).collect::<Vec<_>>()));
    let guard_reg = find("RepeatGuard.register_hooks");
    assert!(guard_reg.why.starts_with("only tests reach it"), "{guard_reg:?}");
    assert_eq!(guard_reg.group, "test_only", "{guard_reg:?}");
    assert!(!guard_reg.check.iter().any(|c| c.contains("classes have a method")), "{:?}", guard_reg.check);
    let sink_reg = find("MediaSink.register_hooks");
    assert!(sink_reg.why.starts_with("nothing in"), "{sink_reg:?}");
    assert!(sink_reg.check.iter().any(|c| c.contains("classes have a method")), "{:?}", sink_reg.check);
    let guard_after = find("RepeatGuard._after");
    assert!(guard_after.why.contains("guard.py:2 RepeatGuard.register_hooks"), "{guard_after:?}");
    assert!(!guard_after.why.contains("sink.py"), "{guard_after:?}");
    let sink_after = find("MediaSink._after");
    assert!(sink_after.why.contains("sink.py:2 MediaSink.register_hooks"), "{sink_after:?}");

    // The receiver's type is not known here: either class may be the one the tests reach.
    let other = run(&[
        ("guard.py", guard),
        ("sink.py", sink),
        ("app.py", app),
        ("test_hooks.py", "def test_hooks(obj, reg):\n    obj.register_hooks(reg)\n"),
    ]);
    for name in ["RepeatGuard.register_hooks", "MediaSink.register_hooks"] {
        let found = other.found.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("{name} told"));
        assert!(found.why.starts_with("only tests reach it"), "{name}: {found:?}");
        assert!(found.check.iter().any(|c| c.contains("classes have a method")), "{name}: {:?}", found.check);
    }
    let guard_after = other.found.iter().find(|f| f.name == "RepeatGuard._after").unwrap();
    assert!(guard_after.why.contains("guard.py:2 RepeatGuard.register_hooks"), "{guard_after:?}");
}
