//! One syntax tree, one vocabulary, for every language sci reads.
//!
//! A language is an [`Adapter`]: it walks its tree-sitter tree and speaks the
//! words of [`vocab`]. Everything above (names, calls, duplicates, cost,
//! models, execution) is written once, on [`Tree`]. See `docs/UAST.md`.
pub mod fuel;
pub mod tied;
pub mod tree;
pub mod vocab;

pub use fuel::parse;
pub use tied::{callers, spoken, tied, Tie, Within};
pub use tree::{Builder, Children, Coverage, Fault, Node, NodeId, Sym, Tree, NONE};
pub use tree_sitter as ts;
pub use vocab::{flag, Kind, Lang, Op, Role};

/// `text` shortened to at most `most` characters, cut at the end of a word
/// with `…` after it when something is left out, so that a quoted line is
/// never cut in the middle of a word without a mark. A first word longer
/// than the room is cut as it stands.
pub fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_owned();
    }
    let head: String = text.chars().take(most.saturating_sub(1)).collect();
    let next = text[head.len()..].chars().next();
    let kept = if next.is_some_and(char::is_whitespace) || head.ends_with(char::is_whitespace) {
        head.trim_end()
    } else {
        match head.rfind(char::is_whitespace) {
            Some(at) if at > 0 => &head[..at],
            _ => &head,
        }
    };
    format!("{kept}…")
}

pub trait Adapter {
    fn grammar(&self) -> ts::Language;
    fn lang(&self) -> Lang;
    /// Emit the children of the grammar root into `cx`.
    fn module(&self, cx: &mut Cx<'_>, root: ts::Node<'_>);

    /// Never fails: what cannot be read becomes `Unread`, and the rest stays.
    fn read(&self, source: &str) -> Tree {
        self.read_as(source, source)
    }

    /// `code`: `source` byte for byte as long, written so that the grammar
    /// reads it. The names are those of `source`.
    fn read_as(&self, source: &str, code: &str) -> Tree {
        let mut parser = ts::Parser::new();
        let parsed = parser
            .set_language(&self.grammar())
            .ok()
            .and_then(|()| parse(&mut parser, code.as_bytes()));
        let mut cx = Cx {
            b: Builder::new(self.lang(), source),
            source,
            depth: 0,
        };
        match &parsed {
            Some(tree) => {
                self.module(&mut cx, tree.root_node());
                unread(&mut cx.b, tree.root_node());
            }
            None => {
                cx.b.unread(0, source.len());
                cx.b.open(Kind::Unread, Role::Child, 0, source.len());
                cx.b.close();
            }
        }
        if fuel::left() == 0 {
            cx.b.set_limit(fuel::limit());
        }
        let mut out = cx.b.finish();
        out.fit(source);
        out
    }
}

/// Record the topmost regions under `ERROR` and `MISSING` nodes.
fn unread(b: &mut Builder, root: ts::Node<'_>) {
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        let bad = node.is_error() || node.is_missing();
        if bad {
            b.unread(node.start_byte(), node.end_byte());
        }
        if !bad && node.has_error() && cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

/// Deepest nesting an adapter follows before it answers `Opaque`: generated
/// code nests thousands of levels and must not overflow the stack.
pub const MAX_DEPTH: usize = 400;

/// What an adapter writes with.
pub struct Cx<'a> {
    pub b: Builder,
    pub source: &'a str,
    pub depth: usize,
}

impl<'a> Cx<'a> {
    pub fn text(&self, node: ts::Node<'_>) -> &'a str {
        self.source
            .get(node.start_byte()..node.end_byte())
            .unwrap_or("")
    }

    pub fn open(&mut self, kind: Kind, role: Role, at: ts::Node<'_>) -> NodeId {
        self.b.open(kind, role, at.start_byte(), at.end_byte())
    }

    pub fn close(&mut self) {
        self.b.close();
    }

    pub fn leaf(&mut self, kind: Kind, role: Role, at: ts::Node<'_>, text: &str) -> NodeId {
        self.b.leaf(kind, role, at.start_byte(), at.end_byte(), text)
    }

    /// A literal of class `op`, as written.
    pub fn literal(&mut self, role: Role, at: ts::Node<'_>, op: Op) -> NodeId {
        let text = self.text(at);
        let id = self.leaf(Kind::Literal, role, at, text);
        self.b.edit(id).op = op;
        id
    }

    /// `text` without white space: how a type is spelled in the tree.
    pub fn spelled(&self, node: ts::Node<'_>) -> String {
        self.text(node).split_whitespace().collect()
    }

    pub fn op(&mut self, id: NodeId, op: Op) {
        self.b.edit(id).op = op;
    }

    pub fn flag(&mut self, id: NodeId, flags: u16) {
        self.b.edit(id).flags |= flags;
    }

    pub fn name(&mut self, id: NodeId, text: &str) {
        let sym = self.b.sym(text);
        self.b.edit(id).sym = sym;
    }

    /// Understood by the grammar, not by the adapter. The children are still
    /// visited by `each`, so that calls and names inside are not lost.
    pub fn opaque(&mut self, role: Role, at: ts::Node<'_>, each: impl FnOnce(&mut Self)) {
        let kind = if at.is_error() || at.is_missing() {
            Kind::Unread
        } else {
            Kind::Opaque
        };
        let id = self.open(kind, role, at);
        if kind == Kind::Opaque {
            self.name(id, at.kind());
        }
        each(self);
        self.close();
    }

    /// Run `body` one level deeper, or answer `Opaque` past [`MAX_DEPTH`].
    pub fn nested(&mut self, role: Role, at: ts::Node<'_>, body: impl FnOnce(&mut Self)) {
        if self.depth >= MAX_DEPTH {
            self.b.unread(at.start_byte(), at.end_byte());
            return self.opaque(role, at, |_| {});
        }
        if !fuel::burn(1) {
            self.b.unread(at.start_byte(), at.end_byte());
            self.open(Kind::Unread, role, at);
            return self.close();
        }
        self.depth += 1;
        // Rust frames are large in debug builds: grow instead of guessing.
        stacker::maybe_grow(128 * 1024, 2 * 1024 * 1024, || body(self));
        self.depth -= 1;
    }
}

/// Named children, comments left out.
pub fn named<'t>(node: ts::Node<'t>) -> Vec<ts::Node<'t>> {
    fuel::burn(node.child_count() as u64 / 16);
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|n| !n.kind().contains("comment") && n.kind() != "line_continuation")
        .collect()
}

/// Children held by the grammar field `field`.
pub fn fields<'t>(node: ts::Node<'t>, field: &str) -> Vec<ts::Node<'t>> {
    fuel::burn(node.child_count() as u64 / 16);
    let mut cursor = node.walk();
    node.children_by_field_name(field, &mut cursor)
        .filter(|n| n.is_named())
        .collect()
}

/// Does `node` hold the token `word`, directly?
pub fn has_token(node: ts::Node<'_>, word: &str) -> bool {
    let mut cursor = node.walk();
    let found = node.children(&mut cursor).any(|n| n.kind() == word);
    found
}

/// Where a file is, without the folders that only spell its package:
/// `app/src/main/java/com/example/User.java` is no example.
pub fn place(path: &str) -> std::borrow::Cow<'_, str> {
    if !path.ends_with(".java") && !path.ends_with(".kt") {
        return path.into();
    }
    let (mut at, mut above, mut source) = (0, "", false);
    for part in path.split_inclusive(['/', '\\']) {
        let name = part.trim_end_matches(['/', '\\']);
        // `src/main/java`, `src/commonMain/kotlin`, or `src/com` of older projects.
        let first = above == "src" && matches!(name, "com" | "org" | "net" | "io" | "dev" | "edu");
        if first || source && matches!(name, "java" | "kotlin") {
            let end = if first { at } else { at + part.len() };
            let file = path.rfind(['/', '\\']).map_or(0, |i| i + 1);
            return if end < file { format!("{}{}", &path[..end], &path[file..]).into() } else { path.into() };
        }
        source |= name == "src";
        above = name;
        at += part.len();
    }
    path.into()
}

/// Whether the path alone says test code: by its folder (`tests`, `src/test`,
/// `__tests__`, `spec`...), or by its own name (`test_x.py`, `x_test.go`,
/// `x.spec.ts`, `conftest.py`). A folder named for a tool the project makes
/// (`pytest`, `unittest`, `jest`, `junit`) says nothing: that code is the tool.
pub fn is_test(path: &str) -> bool {
    fn folder_of(p: &str) -> &str {
        p.rsplit_once(['/', '\\']).map_or("", |(d, _)| d)
    }
    // `TestAssemblies/`, what tests of C# look at.
    if path.ends_with(".cs") && folder_of(path).split(['/', '\\']).any(|d| d.strip_prefix("Test").is_some_and(|r| r.starts_with(char::is_uppercase)) || d.strip_suffix('s').unwrap_or(d).strip_suffix("Test").is_some_and(|r| r.ends_with(char::is_lowercase))) {
        return true;
    }
    let placed = place(path);
    let lower = placed.to_ascii_lowercase().replace('\\', "/");
    let (dirs, file) = lower.rsplit_once('/').unwrap_or(("", &lower));
    let stem = file.split('.').next().unwrap_or(file);
    let ext = lower.rsplit('.').next().unwrap_or("");
    let segs: Vec<&str> = dirs.split('/').filter(|s| !s.is_empty()).collect();
    let osegs: Vec<&str> = folder_of(&placed).split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    let test_folder = segs.iter().any(|d| {
        matches!(
            *d,
            "test" | "tests" | "__tests__" | "spec" | "specs" | "e2e" | "testing" | "testdata" | "fixtures" | "__fixtures__" | "__snapshots__"
                | "mocks" | "__mocks__" | "cypress" | "playwright" | "benches" | "fuzz" | "regress" | "jmh" | "test-utils" | "testutils"
                | "testutil" | "testfixtures" | "unittests" | "androidtest" | "sharedtest" | "commontest" | "jvmtest" | "jstest" | "nativetest"
                | "integrationtest"
        ) || [".tests", ".test", "_test", "_tests", "-tests", "-test"].iter().any(|e| d.ends_with(e))
            || *d == "unit" && ext == "rs"
            || ext == "go" && d.ends_with("test") && d.len() > 4
            || (ext == "kt" || ext == "java") && d.ends_with("test") && d.len() > 4 && lower.contains("src/") && osegs.iter().any(|p| p.ends_with("Test"))
    });
    // `src/desktopTest/kotlin`, `ShopUITests/Cart.swift`: the sources of a
    // build, or its target, that only tests have.
    let ends = |d: &str, e: &str| d.strip_suffix(e).is_some_and(|b| b.ends_with(|c: char| c.is_ascii_alphanumeric()));
    let (mut above, mut test_place) = ("", false);
    for part in &osegs {
        test_place |= match ext {
            "java" | "kt" => above == "src" && ends(part, "Test"),
            "swift" => ends(part, "Tests") || ends(part, "TestSupport"),
            _ => false,
        };
        above = part;
    }
    let name = placed.rsplit(['/', '\\']).next().unwrap_or("");
    test_folder
        || test_place
        || stem.starts_with("test_")
        || stem.starts_with("test-")
        || stem.ends_with("_test")
        || stem.ends_with("_tests")
        || stem.ends_with("-test")
        || stem.ends_with("_spec")
        || matches!(stem, "conftest" | "tests" | "test" | "testutil" | "testutils")
        || [".test.", ".spec.", ".cy.", ".stories.", ".story.", ".e2e.", ".bench."].iter().any(|m| file.contains(m))
        // `UserTest.php`, `UserTests.cs`: by case, or `latest` would be one.
        || name.split('.').next().is_some_and(|s| s.ends_with("Test") || s.ends_with("Tests"))
        || [("tests.cs", "Tests.cs"), ("test.php", "Test.php"), ("test.cs", "Test.cs"), ("test.java", "Test.java"), ("tests.java", "Tests.java"), ("it.java", "IT.java"), ("test.kt", "Test.kt"), ("tests.kt", "Tests.kt"), ("tests.swift", "Tests.swift")].iter().any(|(l, u)| file.ends_with(l) && name.ends_with(u))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_package_is_no_place() {
        for (path, place) in [
            ("app/src/main/java/com/example/User.java", "app/src/main/java/User.java"),
            ("src/test/kotlin/org/samples/A.kt", "src/test/kotlin/A.kt"),
            ("src/com/demo/A.java", "src/A.java"),
            ("bindings/java/tests/A.java", "bindings/java/tests/A.java"),
            ("src/main/java/A.java", "src/main/java/A.java"),
            ("src/example/a.py", "src/example/a.py"),
        ] {
            assert_eq!(super::place(path), place);
        }
    }

    #[test]
    fn a_tool_folder_is_no_test_folder() {
        for path in ["packages/pytest/src/demo_pytest/plugin.py", "unittest/src/demo_unittest/__init__.py", "jest/src/run.js", "junit/src/Run.java"] {
            assert!(!super::is_test(path), "{path}");
        }
        for path in ["a/tests/b.py", "a/test_x.py", "a/x_test.go", "a/x.spec.ts", "a/conftest.py", "src/test/java/A.java", "a/__tests__/b.ts", "app/src/desktopTest/kotlin/a/Cart.kt", "ShopUITests/Cart.swift"] {
            assert!(super::is_test(path), "{path}");
        }
        assert!(!super::is_test("a/latest.py") && !super::is_test("Contests/Cart.swift") && !super::is_test("contest.php"));
    }

    #[test]
    fn a_cut_ends_a_word_and_says_so() {
        // The first word that fits is kept whole, the rest is marked.
        assert_eq!(super::cut("one two three four", 10), "one two…");
        assert_eq!(super::cut("unless status.zero?", 13), "unless…");
        // What fits is left as it is, with no mark.
        assert_eq!(super::cut("one two", 10), "one two");
        assert_eq!(super::cut("one two", 7), "one two");
        // A first word longer than the room is cut as it stands.
        assert_eq!(super::cut("abcdefghij kl", 6), "abcde…");
    }
}
