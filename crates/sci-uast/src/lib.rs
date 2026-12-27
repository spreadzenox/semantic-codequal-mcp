//! One syntax tree, one vocabulary, for every language sci reads.
//!
//! A language is an [`Adapter`]: it walks its tree-sitter tree and speaks the
//! words of [`vocab`]. Everything above (names, calls, duplicates, cost,
//! models, execution) is written once, on [`Tree`]. See `docs/UAST.md`.
pub mod fuel;
pub mod tree;
pub mod vocab;

pub use fuel::parse;
pub use tree::{Builder, Children, Coverage, Fault, Node, NodeId, Sym, Tree, NONE};
pub use tree_sitter as ts;
pub use vocab::{flag, Kind, Lang, Op, Role};

pub trait Adapter {
    fn grammar(&self) -> ts::Language;
    fn lang(&self) -> Lang;
    /// Emit the children of the grammar root into `cx`.
    fn module(&self, cx: &mut Cx<'_>, root: ts::Node<'_>);

    /// Never fails: what cannot be read becomes `Unread`, and the rest stays.
    fn read(&self, source: &str) -> Tree {
        let mut parser = ts::Parser::new();
        let parsed = parser
            .set_language(&self.grammar())
            .ok()
            .and_then(|()| parse(&mut parser, source.as_bytes()));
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
