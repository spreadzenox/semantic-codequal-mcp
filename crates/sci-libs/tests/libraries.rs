//! Packages as the package managers of each language lay them out.
use sci_libs::api::{full, shown_signature, Entry};
use sci_libs::installed::Places;
use sci_libs::Libraries;
use sci_uast::Lang;
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

fn put(root: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

/// Signatures of the packages, without those of the standard library.
fn sigs(libs: &Libraries) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = libs.packages.iter().filter(|h| h.package.is_some()).flat_map(|h| (0..h.shelf.len()).map(|i| (full(&h.shelf.entry(i)), h.shelf.entry(i).signature))).collect();
    out.sort();
    out
}

/// Functions of the packages, without those of the standard library.
fn names(libs: &Libraries) -> Vec<String> {
    let mut out: Vec<String> = libs.packages.iter().filter(|h| h.package.is_some()).flat_map(|h| (0..h.shelf.len()).map(|i| full(&h.shelf.entry(i)))).collect();
    out.sort();
    out
}

struct Box_ {
    project: tempfile::TempDir,
    cache: tempfile::TempDir,
    places: Places,
}

fn project(files: &[(&str, &str)]) -> Box_ {
    let project = tempfile::tempdir().unwrap();
    put(project.path(), files);
    let home = |p: &str| vec![project.path().join("home").join(p)];
    let places = Places { python: home("site-packages"), go: home("go"), rust: home("crates"), ruby: home("gems"), csharp: home("nuget"), ..Places::default() };
    Box_ { project, cache: tempfile::tempdir().unwrap(), places }
}

impl Box_ {
    fn open(&self, lang: Lang, patience: Duration) -> Libraries {
        Libraries::open(self.project.path(), &BTreeSet::from([lang]), &[], &self.places, self.cache.path(), patience).unwrap()
    }

    fn names(&self, lang: Lang) -> Vec<String> {
        names(&self.open(lang, Duration::from_secs(60)))
    }
}

const PYTHON: &[(&str, &str)] = &[
    ("pyproject.toml", "[project]\nname = \"x\"\ndependencies = [\"Bolt_Lib>=1\", \"gone\"]\n"),
    ("home/site-packages/bolt_lib-1.2.dist-info/RECORD", "bolt/__init__.py,,\nbolt/_impl.py,,\nbolt/tools.py,,\nbolt/tests/test_a.py,,\n"),
    ("home/site-packages/bolt/__init__.py", "from ._impl import chunked\nfrom os import getcwd\n"),
    ("home/site-packages/bolt/_impl.py", "def chunked(items, size):\n    '''Lists of size items.'''\n    return [items[i:i + size] for i in range(0, len(items), size)]\ndef helper():\n    pass\n"),
    ("home/site-packages/bolt/tools.py", "from ._impl import helper\nclass Wrench:\n    def turn(self, by):\n        '''Turn it.'''\n        return by + 1\n    def _slip(self):\n        pass\n"),
    ("home/site-packages/bolt/tests/test_a.py", "def test_a(): pass\n"),
    ("home/site-packages/nut-3.dist-info/RECORD", "nut.py,,\n"),
    ("home/site-packages/nut.py", "def indirect(): pass\n"),
];

#[test]
fn only_what_direct_dependencies_show_is_read() {
    let p = project(PYTHON);
    assert_eq!(p.names(Lang::Python), ["bolt.chunked", "bolt.tools.Wrench.turn"]);
}

#[test]
fn the_widest_form_is_shown_and_the_stars_stay() {
    let impl_ = "from typing import Iterable, Literal, overload\n\n\
        @overload\ndef chunked(items: Iterable[int], n: Literal[1]) -> list: ...\n\
        @overload\ndef chunked(items: Iterable[int], n: int = 1) -> list: ...\n\
        def chunked(items, n=1):\n    '''Chunk it.'''\n    return []\n\n\
        def gather(*args: int, **kwargs: str) -> list:\n    '''Gather them.'''\n    return list(args)\n\n\
        @overload\ndef pick(mode: Literal[\"a\"]) -> int: ...\n\
        @overload\ndef pick(mode: str, extra: int) -> int: ...\n\n\
        class Zip2:\n    '''Zip things.'''\n    def __init__(self, one: Iterable[int], /, *, strict: bool = False):\n        pass\n    def __init__(self, *iterables: Iterable[int], strict: bool = False):\n        pass\n";
    let p = project(&[
        ("pyproject.toml", "[project]\nname = \"x\"\ndependencies = [\"Bolt_Lib\"]\n"),
        ("home/site-packages/bolt_lib-1.2.dist-info/RECORD", "bolt/__init__.py,,\nbolt/_impl.py,,\n"),
        ("home/site-packages/bolt/__init__.py", "from ._impl import chunked, gather, pick, Zip2\n"),
        ("home/site-packages/bolt/_impl.py", impl_),
    ]);
    let shown_sigs = sigs(&p.open(Lang::Python, Duration::from_secs(60)));
    let one = |name: &str| shown_sigs.iter().find(|(n, _)| n == name).map(|(_, s)| s.as_str()).unwrap_or("");
    assert_eq!(one("bolt.chunked"), "chunked(items: Iterable[int], n: int = 1) -> list", "{shown_sigs:?}");
    assert_eq!(one("bolt.gather"), "gather(*args: int, **kwargs: str) -> list", "{shown_sigs:?}");
    assert_eq!(one("bolt.pick"), "pick(mode: str, extra: int) -> int (+1 form)", "{shown_sigs:?}");
    assert_eq!(one("bolt.Zip2"), "Zip2(*iterables: Iterable[int], strict: bool = False)", "{shown_sigs:?}");
    // A shipped pack keeps the first form: its literals are shown as their type.
    let packed = Entry { signature: "batched(iterable: Iterable[_T], n: Literal[1], *, strict: Literal[True]) -> batched[tuple[_T]]".into(), ..Entry::default() };
    assert_eq!(shown_signature(&packed), "batched(iterable: Iterable[_T], n: int, *, strict: bool) -> batched[tuple[_T]] (one of its forms)");
    // A form read here is shown as written, narrow or not.
    let read = Entry { signature: "f(mode: Literal[\"a\"])".into(), file: "m.py".into(), ..Entry::default() };
    assert_eq!(shown_signature(&read), "f(mode: Literal[\"a\"])");
}

#[test]
fn script_packages_are_entered_by_their_manifest() {
    let p = project(&[
        ("package.json", r#"{"dependencies": {"pick": "1", "@s/typed": "1"}}"#),
        ("node_modules/pick/package.json", r#"{"name": "pick", "version": "1.0.0", "main": "lib/index.js", "types": "lib/index.d.ts"}"#),
        ("node_modules/pick/lib/index.d.ts", "export { take as first } from './inner';\nexport declare function pick(o: object, keys: string[]): object;\n"),
        ("node_modules/pick/lib/inner.d.ts", "/** The first items. */\nexport declare function take(list: number[]): number;\nexport declare function unseen(): void;\n"),
        ("node_modules/@s/typed/package.json", r#"{"name": "@s/typed", "version": "1.0.0", "main": "index.js"}"#),
        ("node_modules/@s/typed/index.js", "module.exports = 1;\n"),
        ("node_modules/@types/s__typed/package.json", r#"{"name": "@types/s__typed", "version": "1.0.0", "types": "index.d.ts"}"#),
        ("node_modules/@types/s__typed/index.d.ts", "export function shout(text: string): string;\n"),
        ("node_modules/indirect/package.json", r#"{"name": "indirect", "main": "i.js"}"#),
        ("node_modules/indirect/i.js", "exports.f = function () { return 1; };\n"),
    ]);
    assert_eq!(p.names(Lang::TypeScript), ["@s.typed.shout", "pick.first", "pick.pick"]);
}

#[test]
fn compiled_languages_are_found_in_their_caches() {
    let p = project(&[
        ("go.mod", "module x\nrequire (\n\tgithub.com/Acme/kit v1.2.0\n\tgithub.com/acme/far v1.0.0 // indirect\n)\n"),
        ("home/go/github.com/!acme/kit@v1.2.0/go.mod", "module github.com/Acme/kit\n"),
        ("home/go/github.com/!acme/kit@v1.2.0/list/list.go", "package list\n\n// Uniq drops what is repeated.\nfunc Uniq(a []int) []int { return a }\nfunc hidden() {}\ntype set struct{}\nfunc (s set) Add() {}\n"),
        ("home/go/github.com/!acme/kit@v1.2.0/internal/x.go", "package internal\nfunc Secret() {}\n"),
        ("home/go/github.com/acme/far@v1.0.0/far.go", "package far\nfunc Far() {}\n"),
        ("Cargo.toml", "[package]\nname = \"x\"\n[dependencies]\nsplit-it = \"0.3\"\n"),
        ("Cargo.lock", "[[package]]\nname = \"split-it\"\nversion = \"0.3.1\"\n"),
        ("home/crates/split-it-0.3.1/Cargo.toml", ""),
        ("home/crates/split-it-0.3.1/src/lib.rs", "mod inner;\npub use inner::halves;\npub struct Cut;\nimpl Cut {\n    /// Where.\n    pub fn at(&self) -> usize { 0 }\n    fn no(&self) {}\n}\n"),
        ("home/crates/split-it-0.3.1/src/inner.rs", "/// Two halves.\npub fn halves(x: &str) -> (&str, &str) { x.split_at(1) }\npub fn other() {}\n"),
        ("a.csproj", "<Project><ItemGroup><PackageReference Include=\"Acme.Text\" Version=\"2.0.0\" /></ItemGroup></Project>"),
        ("home/nuget/acme.text/2.0.0/lib/net8.0/Acme.Text.xml", "<doc><members><member name=\"M:Acme.Text.Words.Plural(System.String)\"><summary>The plural of a word.</summary><param name=\"word\">x</param></member></members></doc>"),
    ]);
    assert_eq!(p.names(Lang::Go), ["github.com.Acme.kit.list.Uniq"]);
    assert_eq!(p.names(Lang::Rust), ["split_it.Cut.at", "split_it.halves"]);
    assert_eq!(p.names(Lang::CSharp), ["Acme.Text.Words.Plural"]);
}

#[test]
fn gems_and_composer_packages_are_found() {
    let p = project(&[
        ("Gemfile", "source 'https://rubygems.org'\ngem 'tally'\n"),
        ("Gemfile.lock", "GEM\n  specs:\n    tally (1.0.0)\n      deep (2.0)\n    deep (2.0)\n"),
        ("home/gems/tally-1.0.0/lib/tally.rb", "module Tally\n  # Count what is equal.\n  def self.count(items)\n    items.tally\n  end\n  def self.inner; end # :nodoc:\n  private_class_method :hidden\nend\n"),
        ("home/gems/deep-2.0/lib/deep.rb", "def deep; end\n"),
        ("composer.json", r#"{"require": {"php": ">=8", "acme/slug": "^1"}}"#),
        ("vendor/composer/installed.json", r#"{"packages": [{"name": "acme/slug", "version": "1.0", "install-path": "../acme/slug"}, {"name": "acme/other", "version": "1.0", "install-path": "../acme/other"}]}"#),
        ("vendor/acme/slug/src/Slug.php", "<?php\nnamespace Acme;\nclass Slug {\n  /** A slug. */\n  public static function of(string $t): string { return $t; }\n  private function no() {}\n}\n"),
        ("vendor/acme/other/src/Other.php", "<?php\nfunction other() {}\n"),
    ]);
    assert_eq!(p.names(Lang::Ruby), ["tally.Tally.count"]);
    assert_eq!(p.names(Lang::Php), ["Acme.Slug.of"]);
}

#[test]
fn an_index_is_made_once_and_never_waited_for() {
    let p = project(PYTHON);
    let none = p.open(Lang::Python, Duration::ZERO);
    assert_eq!((names(&none).len(), none.silent.len()), (0, 1), "no time: said, not read");
    assert!(none.late && none.packages.is_empty(), "nor is the standard library waited for");
    assert_eq!(p.names(Lang::Python).len(), 2);
    let kept = p.open(Lang::Python, Duration::ZERO);
    assert_eq!((names(&kept).len(), kept.packages.len(), kept.late), (2, 2, false), "kept from the last time");
    // A package that is broken is a package without functions.
    put(p.project.path(), &[("home/site-packages/bolt_lib-1.2.dist-info/RECORD", "../../../etc/passwd,,\nbolt/none.py,,\n")]);
    let broken = p.open(Lang::Python, Duration::from_secs(60));
    assert_eq!((names(&broken).len(), broken.silent.len()), (0, 1));
}

/// What is suggested for a question in a project of these files.
fn asked(lang: Lang, files: &[(&str, &str)], request: &str) -> Vec<(String, f32)> {
    let p = project(files);
    let libs = p.open(lang.family(), Duration::from_secs(60));
    let found = libs.suggest(&sci_engine::helpers::Ask { side: None, request, path: "" }, Some(lang), None, "", 10);
    assert!(!found.is_empty(), "{request}");
    found.iter().map(|f| (full(&f.entry), f.chance)).collect()
}

fn has(found: &[(String, f32)], start: &str) -> bool {
    found.iter().any(|f| f.0.starts_with(start))
}

#[test]
fn a_module_that_left_python_is_for_the_old_ones_only() {
    let question = "parse the multipart form of a cgi script";
    let old = [("pyproject.toml", "[project]\nname = \"x\"\nrequires-python = \">=3.8,<3.13\"\n")];
    assert!(has(&asked(Lang::Python, &old, question), "cgi."));
    for files in [&[][..], &[(".python-version", "3.13\n")], &[("pyproject.toml", "[project]\nname = \"x\"\nrequires-python = \">=3.8\"\n")]] {
        assert!(!has(&asked(Lang::Python, files, question), "cgi."));
    }
}

#[test]
fn an_option_is_not_a_function_to_call() {
    let found = asked(Lang::JavaScript, &[], "encode a value for the query string of a url, encodeURIComponent");
    assert!(has(&found, "encodeURIComponent") && !has(&found, "querystring.StringifyOptions") && !has(&found, "querystring.ParseOptions"), "{found:?}");
}

#[test]
fn chances_are_shown_from_the_highest() {
    for request in ["split a list into chunks", "read a json file", "bytes to integer", "remove duplicates and keep the order", "send a http request"] {
        let found = asked(Lang::Python, &[], request);
        assert!(found.windows(2).all(|w| w[0].1 >= w[1].1), "{request}: {found:?}");
    }
}

#[test]
fn a_conversion_goes_the_way_that_is_asked() {
    for request in ["bytes to integer", "convert bytes to an integer"] {
        let found = asked(Lang::Python, &[], request);
        assert!(has(&found, "builtins.int.from_bytes") && !found.iter().any(|f| f.0.ends_with(".to_bytes")), "{found:?}");
    }
    assert!(has(&asked(Lang::Python, &[], "integer to bytes"), "builtins.int.to_bytes"));
}

#[test]
fn what_nobody_could_ask_for_yet_is_still_found() {
    // `itertools.batched` is younger than the questions the vectors were taught with.
    let found = asked(Lang::Python, &[], "split a list into chunks");
    assert!(has(&found[..5.min(found.len())], "itertools.batched"), "{found:?}");
}

#[test]
fn a_function_is_named_as_its_language_writes_it() {
    let named = |lang: Lang, name: &str| {
        let libs = project(&[]).open(lang.family(), Duration::from_secs(60));
        let mut all = libs.packages.iter().flat_map(|h| (0..h.shelf.len()).map(|i| sci_libs::api::written(&h.shelf.entry(i))));
        assert!(all.any(|n| n == name), "{name}");
    };
    named(Lang::Rust, "std::path::Path::is_dir");
    named(Lang::Cpp, "std::max_element (<algorithm>)");
    named(Lang::Go, "path/filepath.Join");
    named(Lang::Python, "math.sqrt");
    named(Lang::C, "memcpy");
}

#[test]
fn swift_package_sources() {
    let p = project(&[
        ("Package.swift", r#".package(url: "https://example.org/Tools.git", from: "1.0.0")"#),
        (".build/checkouts/Tools/Package.swift", ""),
        (".build/checkouts/Tools/Sources/Tools/Core.swift", "public func clean(_ s: String) -> String { s }\nfunc internalOnly() {}\nextension Bag: Sequence {\n    public func pick() -> Int { 1 }\n    func kept() -> Int { 2 }\n}"),
    ]);
    assert_eq!(p.names(Lang::Swift), ["Tools.Bag.pick", "Tools.clean"]);
}

#[test]
fn java_and_kotlin_have_their_own_words() {
    let found = asked(Lang::Java, &[], "split a string on a separator");
    assert!(has(&found, "java.lang.String.split"), "{found:?}");
    let found = asked(Lang::Kotlin, &[], "split a list into chunks of equal size");
    assert!(has(&found, "kotlin.collections.chunked"), "{found:?}");
    // What only Kotlin has is not for Java.
    let found = asked(Lang::Java, &[], "split a list into chunks of equal size");
    assert!(!has(&found, "kotlin."), "{found:?}");
}
